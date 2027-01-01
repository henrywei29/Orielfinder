//! Starts OLE on a disposable STA while a browser owns the mouse press.
use super::{download_data, drag_download_data, ActiveDrag, SOURCE_ACTIVE};
use crate::clipboard::Ole;
use std::{
    cell::Cell,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};
use windows::{
    core::{implement, Result, HRESULT},
    Win32::{
        Foundation::{
            BOOL, DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, LPARAM, POINT,
            S_OK, WPARAM,
        },
        System::{
            Ole::{IDropSource, IDropSource_Impl, DROPEFFECT},
            SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS},
            Threading::{AttachThreadInput, GetCurrentThreadId},
        },
        UI::{
            Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON},
            WindowsAndMessaging::{
                GetCursorPos, GetGUIThreadInfo, GetWindowThreadProcessId, PeekMessageW,
                PostMessageW, WindowFromPoint, GUITHREADINFO, MSG, PM_NOREMOVE, WM_MOUSEMOVE,
            },
        },
    },
};

pub const BROWSER_DRAG_TIMEOUT: Duration = Duration::from_millis(300);
const RELEASE_TIMEOUT: Duration = Duration::from_millis(400);

/// `browser_thread` has been identified by the caller as the Chrome or Edge window
/// under the cursor. OLE objects are created, used and released on the new STA.
pub fn start_browser_drag(
    path: PathBuf,
    browser_thread: u32,
    received: Instant,
    report: impl FnOnce(Option<Instant>, Result<Option<u32>>) + Send + 'static,
) -> bool {
    if !ready(
        browser_thread,
        cursor_thread(),
        left_down(),
        received.elapsed(),
    ) {
        return false;
    }
    let Some(active) = ActiveDrag::claim(&SOURCE_ACTIVE) else {
        return false;
    };
    thread::Builder::new()
        .name("oriel-browser-drag".into())
        .spawn(move || {
            let started = Cell::new(None);
            let result = browser_drag(path, browser_thread, received, &started);
            drop(active);
            report(started.get(), result);
        })
        .is_ok()
}

fn browser_drag(
    path: PathBuf,
    browser_thread: u32,
    received: Instant,
    started: &Cell<Option<Instant>>,
) -> Result<Option<u32>> {
    if !ready(
        browser_thread,
        cursor_thread(),
        left_down(),
        received.elapsed(),
    ) || !path.is_file()
    {
        return Ok(None);
    }
    let _ole = Ole::new()?;
    // SAFETY: queries this STA's id and ensures it has a message queue before attaching.
    let own_thread = unsafe {
        let _ = PeekMessageW(&mut MSG::default(), None, 0, 0, PM_NOREMOVE);
        GetCurrentThreadId()
    };
    run_attached(
        || {
            let data = download_data(&path)?;
            let watch = ButtonWatch::start(own_thread)?;
            let source: IDropSource = DropSource(watch.0.clone()).into();
            Ok((data, source, watch))
        },
        || {
            ready(
                browser_thread,
                cursor_thread(),
                left_down(),
                received.elapsed(),
            )
        },
        || {
            started.set(Some(Instant::now()));
            InputAttachment::attach(own_thread, browser_thread)
        },
        |(data, source, _watch)| drag_download_data(0, data, Some(source)),
    )
}

fn run_attached<Data, Attachment>(
    prepare: impl FnOnce() -> Result<Data>,
    ready: impl FnOnce() -> bool,
    attach: impl FnOnce() -> Option<Attachment>,
    drag: impl FnOnce(&Data) -> Result<u32>,
) -> Result<Option<u32>> {
    let data = prepare()?;
    if !ready() {
        return Ok(None);
    }
    let effect = {
        let Some(_attached) = attach() else {
            return Ok(None);
        };
        drag(&data)
    };
    effect.map(Some)
}

fn ready(browser_thread: u32, cursor_thread: u32, left: bool, age: Duration) -> bool {
    browser_thread != 0 && cursor_thread == browser_thread && left && age <= BROWSER_DRAG_TIMEOUT
}

fn left_down() -> bool {
    // SAFETY: read-only physical button query, independent of the attached queue's key state.
    unsafe { GetAsyncKeyState(VK_LBUTTON.0.into()) < 0 }
}

fn cursor_thread() -> u32 {
    let mut point = POINT::default();
    // SAFETY: bounded cursor output; no HWND is retained beyond the owner query.
    unsafe {
        if GetCursorPos(&mut point).is_err() {
            return 0;
        }
        GetWindowThreadProcessId(WindowFromPoint(point), None)
    }
}

struct InputAttachment {
    own: u32,
    browser: u32,
}

impl InputAttachment {
    fn attach(own: u32, browser: u32) -> Option<Self> {
        // SAFETY: own is this STA and both queues exist. A successful call is paired in Drop.
        unsafe { AttachThreadInput(own, browser, true) }
            .as_bool()
            .then_some(())?;
        Some(Self { own, browser })
    }
}

impl Drop for InputAttachment {
    fn drop(&mut self) {
        // SAFETY: this STA successfully attached the same pair. The browser may have exited.
        let _ = unsafe { AttachThreadInput(self.own, self.browser, false) };
    }
}

#[derive(Default)]
struct ButtonState {
    finished: AtomicBool,
    timed_out: AtomicBool,
}

struct ButtonWatch(Arc<ButtonState>);

impl ButtonWatch {
    fn start(drag_thread: u32) -> Result<Self> {
        let watch = Self(Arc::default());
        let state = watch.0.clone();
        thread::Builder::new()
            .name("oriel-drag-button".into())
            .spawn(move || watch_button(&state, drag_thread))
            .map_err(|_| windows::core::Error::from(windows::Win32::Foundation::E_FAIL))?;
        Ok(watch)
    }
}

impl Drop for ButtonWatch {
    fn drop(&mut self) {
        self.0.finished.store(true, Ordering::Release);
    }
}

fn watch_button(state: &ButtonState, drag_thread: u32) {
    let mut released = None;
    while !state.finished.load(Ordering::Acquire) {
        if release_timed_out(&mut released, left_down(), Instant::now()) {
            state.timed_out.store(true, Ordering::Release);
            wake_drag(drag_thread);
        }
        thread::sleep(Duration::from_millis(20));
    }
}

fn release_timed_out(released: &mut Option<Instant>, left: bool, now: Instant) -> bool {
    if left {
        *released = None;
        return false;
    }
    now.duration_since(*released.get_or_insert(now)) >= RELEASE_TIMEOUT
}

fn wake_drag(drag_thread: u32) {
    let mut info = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: the record lives through the query. Nudge only the STA's own OLE
    // capture window so its loop asks QueryContinueDrag. No input is synthesized.
    unsafe {
        if GetGUIThreadInfo(drag_thread, &mut info).is_ok()
            && GetWindowThreadProcessId(info.hwndCapture, None) == drag_thread
        {
            let _ = PostMessageW(info.hwndCapture, WM_MOUSEMOVE, WPARAM(0), LPARAM(0));
        }
    }
}

#[implement(IDropSource)]
struct DropSource(Arc<ButtonState>);

impl IDropSource_Impl for DropSource_Impl {
    fn QueryContinueDrag(&self, escape: BOOL, keys: MODIFIERKEYS_FLAGS) -> HRESULT {
        if escape.as_bool() || self.0.timed_out.load(Ordering::Acquire) {
            DRAGDROP_S_CANCEL
        } else if keys.0 & MK_LBUTTON.0 == 0 {
            DRAGDROP_S_DROP
        } else {
            S_OK
        }
    }

    fn GiveFeedback(&self, _effect: DROPEFFECT) -> HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

#[cfg(test)]
mod tests;
