//! Temporary ShellWindows target for a folder handed to us by the Shell.
use std::{
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering},
        Arc, Mutex, OnceLock, Weak,
    },
    time::{Duration, Instant},
};
use windows::{
    core::{Error, Interface, HSTRING, VARIANT},
    Win32::{
        Foundation::{E_FAIL, HWND, LPARAM, WAIT_FAILED, WPARAM},
        System::{Com::*, Threading::GetCurrentThreadId, Variant::InitVariantFromBuffer},
        UI::{
            Shell::{Common::ITEMIDLIST, *},
            WindowsAndMessaging::*,
        },
    },
};

#[cfg(test)]
mod test_client;
#[cfg(test)]
mod tests;
mod view;

pub enum Event {
    Registered,
    Contacted(Duration),
    Selected { count: usize, elapsed: Duration },
    Timeout,
    Failed(&'static str, i32),
}

type Failure = (&'static str, Error);
type Trace = fn(Event);

#[derive(Default)]
struct Batch {
    children: Vec<Vec<u8>>,
    last: Option<Instant>,
    #[cfg(test)]
    client_selecting: bool,
}

impl Batch {
    fn quiet_remaining(&self) -> Option<Duration> {
        const QUIET: Duration = Duration::from_millis(30);
        #[cfg(test)]
        if self.client_selecting {
            return None;
        }
        self.last.map(|last| QUIET.saturating_sub(last.elapsed()))
    }
}

#[derive(Default)]
struct Listener {
    thread: AtomicU32,
    cancelled: AtomicBool,
    contacted: OnceLock<Instant>,
    batch: Mutex<Batch>,
}

impl Listener {
    fn wake(&self) {
        let thread = self.thread.load(Ordering::Acquire);
        if thread != 0 {
            // SAFETY: payload-free wake for the STA's private message loop.
            unsafe {
                let _ = PostThreadMessageW(thread, WM_NULL, WPARAM(0), LPARAM(0));
            }
        }
    }
}

static ACTIVE: Mutex<Weak<Listener>> = Mutex::new(Weak::new());

/// Replace the previous registration. Only owned paths leave the STA.
pub fn listen(
    folder: PathBuf,
    limit: Duration,
    trace: Trace,
    contacted: impl FnOnce() + Send + 'static,
    deliver: impl FnOnce(Vec<PathBuf>) + Send + 'static,
) {
    let listener = Arc::new(Listener::default());
    {
        let mut active = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(old) = active.upgrade() {
            old.cancelled.store(true, Ordering::Release);
            old.wake();
        }
        *active = Arc::downgrade(&listener);
    }
    let start = Instant::now();
    let result = std::thread::Builder::new()
        .name("oriel-folder-window".into())
        .spawn(move || {
            let result = run(&folder, start, limit, &listener, trace, |elapsed| {
                contacted();
                trace(Event::Contacted(elapsed));
            });
            listener.thread.store(0, Ordering::Release);
            if listener.cancelled.load(Ordering::Acquire) {
                return;
            }
            match result {
                Ok(paths) if !paths.is_empty() => {
                    trace(Event::Selected {
                        count: paths.len(),
                        elapsed: start.elapsed(),
                    });
                    deliver(paths);
                }
                Ok(_) => trace(Event::Timeout),
                Err((step, error)) => trace(Event::Failed(step, error.code().0)),
            }
        });
    if let Err(e) = result {
        trace(Event::Failed("spawn", e.raw_os_error().unwrap_or_default()));
    }
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: created only after successful initialization, dropped last on this STA.
        unsafe { CoUninitialize() };
    }
}

struct Pidl(*mut ITEMIDLIST);
impl Drop for Pidl {
    fn drop(&mut self) {
        // SAFETY: SHParseDisplayName and ILCombine return owned task allocator memory.
        unsafe { CoTaskMemFree(Some(self.0.cast())) };
    }
}

struct Window(HWND);
impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: this thread created the hidden top-level window.
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

fn run(
    folder: &Path,
    start: Instant,
    limit: Duration,
    listener: &Arc<Listener>,
    trace: Trace,
    on_contact: impl FnOnce(Duration),
) -> Result<Vec<PathBuf>, Failure> {
    // SAFETY: fresh worker, paired with Apartment below.
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok() }
        .map_err(|e| ("initialize", e))?;
    let _apartment = Apartment;
    let mut root = std::ptr::null_mut();
    // SAFETY: live terminated path, output receives an owned absolute PIDL.
    unsafe { SHParseDisplayName(&HSTRING::from(folder), None, &mut root, 0, None) }
        .map_err(|e| ("parse", e))?;
    let root = Pidl(root);
    // SAFETY: the variant copies the complete PIDL, including its terminator.
    let loc = unsafe { InitVariantFromBuffer(root.0.cast(), ILGetSize(Some(root.0))) }
        .map_err(|e| ("location", e))?;
    // SAFETY: the ShellWindows proxy stays on its creating STA.
    let windows: IShellWindows = unsafe { CoCreateInstance(&ShellWindows, None, CLSCTX_ALL) }
        .map_err(|e| ("shell_windows", e))?;
    // SAFETY: built-in class, no parent, no visibility and no callback data.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            windows::core::w!("STATIC"),
            None,
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            None,
            None,
        )
    }
    .map_err(|e| ("window", e))?;
    let window = Window(hwnd);
    // SAFETY: this thread now has a message queue.
    let tid = unsafe { GetCurrentThreadId() };
    listener.thread.store(tid, Ordering::Release);
    let browser: IWebBrowserApp = view::View(listener.clone()).into();
    let dispatch: IDispatch = browser.cast().map_err(|e| ("dispatch", e))?;

    // Only serialize the registered lifetime, never parsing or the caller.
    static REGISTERED: Mutex<()> = Mutex::new(());
    let guard = REGISTERED.lock().unwrap_or_else(|e| e.into_inner());
    if listener.cancelled.load(Ordering::Acquire) || start.elapsed() >= limit {
        return Ok(Vec::new());
    }
    // SAFETY: the registration, variants and object all belong to this live STA.
    let pending =
        unsafe { windows.RegisterPending(tid as i32, &loc, &VARIANT::default(), SWC_BROWSER) }
            .map_err(|e| ("pending", e))?;
    let mut cookie = pending;
    let result = (|| {
        // SAFETY: the hidden window and dispatch outlive both registrations.
        unsafe {
            cookie = windows
                .Register(&dispatch, hwnd.0 as i32, SWC_BROWSER)
                .map_err(|e| ("register", e))?;
            windows
                .OnNavigate(cookie, &loc)
                .map_err(|e| ("navigate", e))?;
        }
        trace(Event::Registered);
        pump(listener, start, limit, on_contact)
    })();
    // SAFETY: revoke every successful cookie, including on partial failure, before teardown.
    unsafe {
        let _ = windows.Revoke(cookie);
        if pending != cookie {
            let _ = windows.Revoke(pending);
        }
        let _ = CoDisconnectObject(&dispatch, 0);
    }
    drop(window);
    drop(guard);
    Ok(resolve_children(folder, &root, listener, result?))
}

fn resolve_children(
    folder: &Path,
    root: &Pidl,
    listener: &Listener,
    children: Vec<Vec<u8>>,
) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    for child in children {
        if listener.cancelled.load(Ordering::Acquire) {
            break;
        }
        if let Some(path) = direct_child(folder, root, &child) {
            if !paths.contains(&path) {
                paths.push(path);
            }
        }
    }
    paths
}

fn pump(
    listener: &Listener,
    start: Instant,
    limit: Duration,
    on_contact: impl FnOnce(Duration),
) -> Result<Vec<Vec<u8>>, Failure> {
    let mut notify = Some(on_contact);
    while !listener.cancelled.load(Ordering::Acquire) {
        if let Some(at) = listener.contacted.get() {
            if let Some(send) = notify.take() {
                send(at.duration_since(start));
            }
        }
        let mut left = limit.saturating_sub(start.elapsed());
        {
            let mut batch = listener.batch.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(quiet) = batch.quiet_remaining() {
                left = left.min(quiet);
            }
            if left.is_zero() {
                return Ok(std::mem::take(&mut batch.children));
            }
        }
        let ms = left.as_millis().clamp(1, u32::MAX as u128 - 1) as u32;
        // SAFETY: no locks held across COM dispatch. Recheck deadlines after each message.
        unsafe {
            if MsgWaitForMultipleObjectsEx(None, ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE)
                == WAIT_FAILED
            {
                return Err(("wait", Error::from_win32()));
            }
            let mut msg = MSG::default();
            if PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    return Err(("quit", E_FAIL.into()));
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
    Ok(Vec::new())
}

fn direct_child(folder: &Path, root: &Pidl, child: &[u8]) -> Option<PathBuf> {
    // SAFETY: child is a complete copy of a packed PIDL received by SelectItem.
    let absolute = Pidl(unsafe { ILCombine(Some(root.0), Some(child.as_ptr().cast())) });
    if absolute.0.is_null() {
        return None;
    }
    // SAFETY: the absolute PIDL lives through parsing. Copy and free the returned string.
    let path = unsafe {
        let name = SHGetNameFromIDList(absolute.0, SIGDN_DESKTOPABSOLUTEPARSING).ok()?;
        let path = PathBuf::from(OsString::from_wide(name.as_wide()));
        CoTaskMemFree(Some(name.0.cast()));
        path
    };
    let parent = path.parent()?;
    (parent == folder || parent.as_os_str().eq_ignore_ascii_case(folder.as_os_str()))
        .then_some(path)
}
