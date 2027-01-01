//! Each active read has a private message thread. A slow query-remove must not stall the hub.

use crate::window::platform;
use oriel_fs::index::{
    drives::{open_for_notification, Volume},
    ProtectRead, StopReading,
};
use std::{
    cell::RefCell,
    fs::File,
    os::windows::io::AsRawHandle,
    sync::{mpsc, Arc, OnceLock},
    thread,
    time::Duration,
};
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{HANDLE, HWND, LPARAM, LRESULT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::*,
    },
};

pub(super) fn protect(drive: &Volume) -> Option<ProtectRead> {
    let root = drive.root.clone();
    let serial = drive.serial;
    Some(Arc::new(move |stop| {
        let file = open_for_notification(&root, serial)?;
        Some(Box::new(Listener::start(file, stop)?))
    }))
}

pub(in crate::window) fn download(
    root: &std::path::Path,
    stop: StopReading,
) -> Option<Box<dyn Send>> {
    let serial = oriel_fs::index::drives::volume_serial(root)?;
    let file = open_for_notification(root, serial)?;
    Some(Box::new(Listener::start(file, stop)?))
}

struct Listener {
    window: isize,
    thread: Option<thread::JoinHandle<()>>,
}

impl Listener {
    fn start(file: File, stop: StopReading) -> Option<Self> {
        let (send, ready) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("oriel-index-eject".into())
            .spawn(move || listen(file, stop, send))
            .ok()?;
        let window = ready.recv().ok()?;
        Some(Self {
            window,
            thread: Some(thread),
        })
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        // The worker has already signalled that all folders are closed. Only it waits here.
        if platform::post(HWND(self.window as _), WM_CLOSE).is_ok() {
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }
}

struct Reading {
    file: Option<File>,
    stop: StopReading,
}

thread_local! {
    static READING: RefCell<Option<Reading>> = const { RefCell::new(None) };
}

/// SAFETY: for a custom event, Windows supplies a live notification of the advertised size.
unsafe fn device_change(event: u32, lp: LPARAM, reading: &mut Reading) -> LRESULT {
    let query = event == DBT_DEVICEQUERYREMOVE;
    // SAFETY: only custom events carry the notification inspected here.
    let locking = event == DBT_CUSTOMEVENT && unsafe { volume_is_closing(lp) };
    if query || locking {
        drop(reading.file.take());
        let stopped = (reading.stop)(Duration::from_secs(2));
        // Lock and dismount are notifications, not requests for permission.
        if query && !stopped {
            return LRESULT(BROADCAST_QUERY_DENY as isize);
        }
    }
    // QUERYREMOVEFAILED leaves the reader stopped until the next requested refresh.
    LRESULT(1)
}

unsafe fn volume_is_closing(lp: LPARAM) -> bool {
    let data = lp.0 as *const DEV_BROADCAST_HDR;
    if data.is_null() {
        return false;
    }
    // SAFETY: all notifications begin with the common header. Check it before reading the GUID.
    let header = unsafe { data.read_unaligned() };
    if header.dbch_devicetype != DBT_DEVTYP_HANDLE
        || header.dbch_size < size_of::<DEV_BROADCAST_HANDLE>() as u32
    {
        return false;
    }
    // SAFETY: the checked payload includes the complete handle notification.
    let guid = unsafe {
        data.cast::<DEV_BROADCAST_HANDLE>()
            .read_unaligned()
            .dbch_eventguid
    };
    guid == GUID_IO_VOLUME_LOCK || guid == GUID_IO_VOLUME_DISMOUNT
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_DEVICECHANGE {
        return READING.with_borrow_mut(|current| {
            // SAFETY: the device change payload is borrowed only during this dispatch.
            current.as_mut().map_or(LRESULT(1), |reading| unsafe {
                device_change(wp.0 as u32, lp, reading)
            })
        });
    }
    // SAFETY: forward the unchanged arguments of this window procedure.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

fn message_window() -> Option<HWND> {
    static REGISTERED: OnceLock<bool> = OnceLock::new();
    let class = w!("OrielIndexRemoval");
    // SAFETY: the class name and procedure are static. The window is message-only and owned
    // by this thread, with no pointer passed through its creation parameters.
    unsafe {
        let module = GetModuleHandleW(None).ok()?;
        let registered = REGISTERED.get_or_init(|| {
            let definition = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(procedure),
                hInstance: module.into(),
                lpszClassName: class,
                ..Default::default()
            };
            RegisterClassExW(&definition) != 0
        });
        if !registered {
            return None;
        }
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class,
            PCWSTR::null(),
            WINDOW_STYLE::default(),
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            HMENU::default(),
            module,
            None,
        )
        .ok()
    }
}

struct Registration(HDEVNOTIFY);

impl Registration {
    fn new(window: HWND, file: &File) -> Option<Self> {
        let filter = DEV_BROADCAST_HANDLE {
            dbch_size: size_of::<DEV_BROADCAST_HANDLE>() as u32,
            dbch_devicetype: DBT_DEVTYP_HANDLE.0,
            dbch_handle: HANDLE(file.as_raw_handle()),
            ..Default::default()
        };
        // SAFETY: the registration copies the live filter for our own message window.
        unsafe {
            RegisterDeviceNotificationW(
                HANDLE(window.0),
                std::ptr::from_ref(&filter).cast(),
                DEVICE_NOTIFY_WINDOW_HANDLE,
            )
        }
        .ok()
        .map(Self)
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        // SAFETY: this thread owns the single successful registration.
        let _ = unsafe { UnregisterDeviceNotification(self.0) };
    }
}

fn listen(file: File, stop: StopReading, ready: mpsc::Sender<isize>) {
    let Some(hwnd) = message_window() else { return };
    if let Some(registration) = Registration::new(hwnd, &file) {
        READING.set(Some(Reading {
            file: Some(file),
            stop,
        }));
        if ready.send(hwnd.0 as isize).is_ok() {
            let mut msg = MSG::default();
            // SAFETY: GetMessage also dispatches synchronous query-remove messages.
            unsafe {
                while GetMessageW(&mut msg, hwnd, 0, 0).0 > 0 && msg.message != WM_CLOSE {
                    DispatchMessageW(&msg);
                }
            }
        }
        drop(registration);
        READING.set(None);
    }
    // SAFETY: only this thread owns and destroys the message window.
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oriel_core::test_root::TestDir;
    use std::{os::windows::fs::OpenOptionsExt, time::Instant};
    use windows::core::GUID;

    const HANG: Duration = Duration::from_secs(120);

    fn removal(event: u32, reading: &mut Reading) -> LRESULT {
        // SAFETY: removal queries and failures need no custom event data.
        unsafe { device_change(event, LPARAM(0), reading) }
    }

    fn custom_event(guid: GUID) -> DEV_BROADCAST_HANDLE {
        DEV_BROADCAST_HANDLE {
            dbch_size: size_of::<DEV_BROADCAST_HANDLE>() as u32,
            dbch_devicetype: DBT_DEVTYP_HANDLE.0,
            dbch_eventguid: guid,
            ..Default::default()
        }
    }

    fn custom_change(data: &DEV_BROADCAST_HANDLE, reading: &mut Reading) -> LRESULT {
        let lp = LPARAM(std::ptr::from_ref(data) as isize);
        // SAFETY: the entire notification lives through this synchronous call.
        unsafe { device_change(DBT_CUSTOMEVENT, lp, reading) }
    }

    #[test]
    fn locking_and_dismounting_close_the_handle_even_when_stopping_times_out() {
        let dir = TestDir::new("imp019-indexes", "lock");
        for guid in [GUID_IO_VOLUME_LOCK, GUID_IO_VOLUME_DISMOUNT] {
            let (send, calls) = mpsc::channel();
            let mut reading = Reading {
                file: Some(File::create(dir.path().join("handle")).unwrap()),
                stop: Box::new(move |limit| {
                    let _ = send.send(limit);
                    false
                }),
            };
            assert_eq!(custom_change(&custom_event(guid), &mut reading), LRESULT(1));
            assert!(reading.file.is_none());
            assert_eq!(calls.try_recv().unwrap(), Duration::from_secs(2));
        }
    }

    #[test]
    fn unrelated_or_incomplete_custom_events_leave_the_reader_alone() {
        let dir = TestDir::new("imp019-indexes", "ignored-event");
        let mut reading = Reading {
            file: Some(File::create(dir.path().join("handle")).unwrap()),
            stop: Box::new(|_| panic!("unexpected stop")),
        };
        // SAFETY: a missing custom event payload must be ignored.
        let missing = unsafe { device_change(DBT_CUSTOMEVENT, LPARAM(0), &mut reading) };
        assert_eq!(missing, LRESULT(1));
        let mut other = custom_event(GUID_IO_VOLUME_LOCK);
        other.dbch_devicetype = DBT_DEVTYP_VOLUME.0;
        let mut short = custom_event(GUID_IO_VOLUME_LOCK);
        short.dbch_size = size_of::<DEV_BROADCAST_HDR>() as u32;
        for data in [other, short, custom_event(GUID::zeroed())] {
            assert_eq!(custom_change(&data, &mut reading), LRESULT(1));
            assert!(reading.file.is_some());
        }
    }

    fn close_is_queued() -> bool {
        // Wait until the other thread is actually in Listener::drop. Leave its close
        // message for the normal loop to consume after this reply.
        let until = Instant::now() + HANG;
        let mut msg = MSG::default();
        while Instant::now() < until {
            // SAFETY: the private thread owns this queue and the output buffer.
            if unsafe { PeekMessageW(&mut msg, HWND::default(), WM_CLOSE, WM_CLOSE, PM_NOREMOVE) }
                .as_bool()
            {
                return true;
            }
            thread::yield_now();
        }
        false
    }

    fn query_our_window(window: isize, handle: isize) -> LRESULT {
        let data = DEV_BROADCAST_HANDLE {
            dbch_handle: HANDLE(handle as _),
            ..custom_event(GUID::zeroed())
        };
        let lp = LPARAM(std::ptr::from_ref(&data) as isize);
        // SAFETY: target only our own message-only window with a live handle notification.
        unsafe {
            SendMessageW(
                HWND(window as _),
                WM_DEVICECHANGE,
                WPARAM(DBT_DEVICEQUERYREMOVE as usize),
                lp,
            )
        }
    }

    #[test]
    fn registered_listener_finishes_while_answering_its_own_removal_query() {
        let dir = TestDir::new("imp019-indexes", "registered");
        let path = dir.path().join("handle");
        let file = File::options()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .open(&path)
            .unwrap();
        let handle = file.as_raw_handle() as isize;
        let (started, stopping) = mpsc::channel();
        let returned = started.clone();
        let stop = Box::new(move |limit| {
            let _ = started.send(Some(limit));
            close_is_queued()
        });
        let listener = Listener::start(file, stop).expect("register the temporary file");
        let window = listener.window;
        let (reply, result) = mpsc::channel();
        let sender = thread::spawn(move || {
            let answer = query_our_window(window, handle);
            let _ = returned.send(None);
            let _ = reply.send(answer.0);
        });
        assert_eq!(
            stopping.recv_timeout(HANG).unwrap(),
            Some(Duration::from_secs(2))
        );
        let (done, finished) = mpsc::channel();
        let closer = thread::spawn(move || {
            drop(listener);
            let _ = done.send(());
        });
        assert_eq!(result.recv_timeout(HANG).unwrap(), 1);
        finished.recv_timeout(HANG).unwrap();
        sender.join().unwrap();
        closer.join().unwrap();
        // SAFETY: IsWindow accepts an expired handle.
        assert!(!unsafe { IsWindow(HWND(window as _)) }.as_bool());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn query_remove_releases_the_handle_and_failure_does_not_restart() {
        let dir = TestDir::new("imp019-indexes", "query-remove");
        let path = dir.path().join("handle");
        let (send, calls) = mpsc::channel();
        let mut reading = Reading {
            file: Some(File::create(path).unwrap()),
            stop: Box::new(move |limit| send.send(limit).is_ok()),
        };
        assert_eq!(removal(DBT_DEVICEQUERYREMOVE, &mut reading), LRESULT(1));
        assert!(reading.file.is_none());
        assert_eq!(calls.try_recv().unwrap(), Duration::from_secs(2));
        removal(DBT_DEVICEQUERYREMOVEFAILED, &mut reading);
        assert!(calls.try_recv().is_err());
        assert!(reading.file.is_none());
    }

    #[test]
    fn an_unfinished_read_cannot_confirm_removal() {
        let mut reading = Reading {
            file: None,
            stop: Box::new(|_| false),
        };
        let result = removal(DBT_DEVICEQUERYREMOVE, &mut reading);
        assert_eq!(result, LRESULT(BROADCAST_QUERY_DENY as isize));
    }
}
