//! The hub owns the out-of-process hook. Each candidate stays on one
//! short-lived STA. A stuck Shell extension cannot block the hub or shutdown.
use super::*;
use crate::window;
use std::{
    cell::{Cell, RefCell},
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    sync::atomic::AtomicUsize,
    thread,
};
use windows::{
    core::{IUnknown, Interface, HSTRING, PWSTR, VARIANT},
    Win32::{
        Foundation::{CloseHandle, BOOL, HMODULE, HWND, LPARAM, POINT},
        Storage::FileSystem::GetDriveTypeW,
        System::{
            Com::{
                CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IServiceProvider,
                CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED,
            },
            SystemInformation::{GetTickCount, GetWindowsDirectoryW},
            Threading::{
                OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
                PROCESS_QUERY_LIMITED_INFORMATION,
            },
        },
        UI::{
            Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK},
            Input::KeyboardAndMouse::{
                GetAsyncKeyState, GetLastInputInfo, GetMouseMovePointsEx, GMMP_USE_DISPLAY_POINTS,
                LASTINPUTINFO, MOUSEMOVEPOINT, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON, VK_XBUTTON1,
                VK_XBUTTON2,
            },
            Shell::*,
            WindowsAndMessaging::*,
        },
    },
};

struct Listener {
    hook: HWINEVENTHOOK,
    events: Events,
}
thread_local! {
    static LISTENER:RefCell<Option<Listener>>=const {RefCell::new(None)};
}

fn class(hwnd: HWND, name: &str) -> bool {
    let mut buf = [0; 64];
    // SAFETY: writes at most buf.len() characters; no messaging of the target.
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    n > 0 && buf[..n as usize].iter().copied().eq(name.encode_utf16())
}

unsafe extern "system" fn existing(hwnd: HWND, data: LPARAM) -> BOOL {
    if class(hwnd, "CabinetWClass") {
        // SAFETY: synchronous EnumWindows supplies this exclusive stack pointer.
        unsafe {
            let events = &mut *(data.0 as *mut Events);
            let id = hwnd.0 as isize;
            let mut pid = 0;
            let tid = GetWindowThreadProcessId(hwnd, Some(&mut pid));
            let visible = IsWindowVisible(hwnd).as_bool();
            let iconic = IsIconic(hwnd).as_bool();
            let tab = (!visible && !iconic && GetAncestor(hwnd, GA_ROOTOWNER) == hwnd)
                .then(|| single_tab(hwnd).ok())
                .flatten();
            events.initial(id, (pid, tid), visible, iconic, tab);
        }
    }
    BOOL(1)
}

pub(in crate::window) fn listen(enable: bool) {
    LISTENER.with(|cell| {
        if cell.borrow().is_some() == enable {
            return;
        }
        if let Some(old) = cell.take() {
            cancel_pending();
            // SAFETY: the hub is the same thread that installed this hook.
            unsafe {
                let _ = UnhookWinEvent(old.hook);
            }
        }
        if !enable {
            return;
        }
        let mut events = Events::default();
        // SAFETY: static callback, no DLL or injection. Events queue to the hub
        // loop. Record every initial frame before dispatching the first SHOW.
        unsafe {
            let hook = SetWinEventHook(
                EVENT_OBJECT_CREATE,
                EVENT_OBJECT_HIDE,
                HMODULE::default(),
                Some(event),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            );
            if hook.0.is_null() {
                return;
            }
            if EnumWindows(Some(existing), LPARAM(&mut events as *mut _ as isize)).is_err() {
                let _ = UnhookWinEvent(hook);
                return;
            }
            check_initial(&events);
            cell.replace(Some(Listener { hook, events }));
        }
    });
}

#[derive(Clone, Copy)]
struct Input {
    tick: u32,
    pos: (i32, i32),
}

impl Input {
    fn at(self, p: &MOUSEMOVEPOINT) -> bool {
        p.x & 0xffff == self.pos.0 & 0xffff && p.y & 0xffff == self.pos.1 & 0xffff
    }

    fn permits(self, next: Self, history: &[MOUSEMOVEPOINT], pressed: bool) -> bool {
        if pressed || self.tick == next.tick {
            return !pressed;
        }
        // The cursor anchors the history, not the input clock. Newer moves
        // can precede the event we're checking in this newest-first buffer.
        let elapsed = next.tick.wrapping_sub(self.tick);
        elapsed <= i32::MAX as u32
            && history.first().is_some_and(|p| next.at(p))
            && history.iter().enumerate().any(|(i, p)| {
                p.time == next.tick
                    && (!self.at(p)
                        || history
                            .get(i + 1)
                            .is_some_and(|prior| prior.time.wrapping_sub(self.tick) <= elapsed))
            })
    }

    fn sample(
        mut position: impl FnMut() -> Option<(i32, i32)>,
        mut tick: impl FnMut() -> Option<u32>,
    ) -> Option<(Self, u32)> {
        // Bracket the physical point with the input clock. On a torn read
        // re-read that point once, never chase an unbounded stream of input.
        let first = tick()?;
        let mut pos = position()?;
        let last = tick()?;
        if first != last {
            pos = position()?;
            if tick()? != last {
                return None;
            }
        }
        Some((Self { tick: last, pos }, first))
    }

    fn last_tick() -> Option<u32> {
        let mut info = LASTINPUTINFO {
            cbSize: size_of::<LASTINPUTINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: stack record has the size expected by user32.
        unsafe { GetLastInputInfo(&mut info).as_bool().then_some(info.dwTime) }
    }

    fn position() -> Option<(i32, i32)> {
        let mut p = POINT::default();
        // SAFETY: caller-owned output point in the history's display units.
        unsafe { GetPhysicalCursorPos(&mut p).ok()? };
        Some((p.x, p.y))
    }

    fn read() -> Option<(Self, u32)> {
        Self::sample(Self::position, Self::last_tick)
    }

    fn check(&self) -> Result<Self, &'static str> {
        let (next, first) = Self::read().ok_or("input_unavailable")?;
        // SAFETY: read-only user32 queries, no buffers or callbacks.
        let pressed = [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON, VK_XBUTTON1, VK_XBUTTON2]
            .iter()
            .any(|k| unsafe { GetAsyncKeyState(k.0 as i32) < 0 });
        self.check_history(next, first, pressed, Self::position, |point, history| {
            // SAFETY: both the query and the bounded output slice live on this stack.
            unsafe {
                GetMouseMovePointsEx(
                    size_of::<MOUSEMOVEPOINT>() as u32,
                    point,
                    history,
                    GMMP_USE_DISPLAY_POINTS,
                )
            }
        })
    }

    fn check_history(
        self,
        mut next: Self,
        first: u32,
        pressed: bool,
        position: impl FnOnce() -> Option<(i32, i32)>,
        mut query: impl FnMut(&MOUSEMOVEPOINT, &mut [MOUSEMOVEPOINT]) -> i32,
    ) -> Result<Self, &'static str> {
        if pressed || next.tick == self.tick {
            return self.verify(next, first, &[], pressed);
        }
        // time=0 starts at the latest visit to this pixel. If the cursor
        // raced ahead, refresh only the anchor once, keeping both input times.
        let mut history = [MOUSEMOVEPOINT::default(); 64];
        let mut lookup = |pos: (i32, i32), buf: &mut [MOUSEMOVEPOINT]| {
            let point = MOUSEMOVEPOINT {
                x: pos.0 & 0xffff,
                y: pos.1 & 0xffff,
                time: 0,
                ..Default::default()
            };
            query(&point, buf).max(0) as usize
        };
        let mut count = lookup(next.pos, &mut history);
        if !history[..count].iter().any(|p| p.time == next.tick) {
            // Only the candidate STA calls check_history. The history can
            // lag both the physical cursor and the last-input clock.
            thread::sleep(Duration::from_millis(3));
            next.pos = position().ok_or("input_unavailable")?;
            count = lookup(next.pos, &mut history);
        }
        self.verify(next, first, &history[..count], pressed)
    }

    fn verify(
        self,
        next: Self,
        first: u32,
        history: &[MOUSEMOVEPOINT],
        pressed: bool,
    ) -> Result<Self, &'static str> {
        // A resample must not silently skip an unexplained intermediate tick.
        let accounted = first.wrapping_sub(self.tick) <= next.tick.wrapping_sub(self.tick)
            && (first == self.tick
                || first == next.tick
                || history.iter().any(|p| p.time == first));
        if accounted && self.permits(next, history, pressed) {
            return Ok(next);
        }
        Err("input_changed")
    }
}

unsafe extern "system" fn event(
    hook: HWINEVENTHOOK,
    kind: u32,
    hwnd: HWND,
    object: i32,
    child: i32,
    tid: u32,
    tick: u32,
) {
    if object != OBJID_WINDOW.0 || child != 0 || hwnd.0.is_null() {
        return;
    }
    let id = hwnd.0 as isize;
    let candidate = LISTENER.with(|cell| {
        let mut state = cell.try_borrow_mut().map_err(|_| "reentrant")?;
        let listener = state.as_mut().filter(|l| l.hook == hook).ok_or("hook")?;
        let events = &mut listener.events;
        if kind == EVENT_OBJECT_DESTROY {
            events.destroyed(id);
            return Err("destroy");
        }
        if kind == EVENT_OBJECT_HIDE {
            if events.births.contains_key(&id) || class(hwnd, "CabinetWClass") {
                events.hidden(id, tid);
                return Err("hidden");
            }
            return Err("class");
        }
        if kind == EVENT_OBJECT_CREATE && !events.births.is_empty() {
            let tab = class(hwnd, "ShellTabWindowClass");
            if tab || class(hwnd, "SHELLDLL_DefView") {
                // SAFETY: query ancestry only. Children never start a takeover.
                let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
                events.child_created(root.0 as isize, id, tab);
                #[cfg(all(test, not(feature = "release")))]
                probe::child(root.0 as isize, tab);
                return Err("child");
            }
        }
        if !class(hwnd, "CabinetWClass") {
            return Err("class");
        }
        let mut pid = 0;
        // SAFETY: read-only window metadata, pid points to live stack storage.
        let (visible, iconic, late) = unsafe {
            if GetWindowThreadProcessId(hwnd, Some(&mut pid)) != tid || pid == 0 || tid == 0 {
                events.block(id);
                return Err("pid_tid");
            }
            if kind == EVENT_OBJECT_SHOW {
                if let Some(expect_hide) = events.opened_again(id, (pid, tid)) {
                    cover::opened_again(id, expect_hide);
                    return Err("opened_again");
                }
            }
            if GetAncestor(hwnd, GA_ROOTOWNER) != hwnd {
                events.block(id);
                return Err("owner");
            }
            (
                IsWindowVisible(hwnd).as_bool(),
                IsIconic(hwnd).as_bool(),
                GetTickCount().wrapping_sub(tick) > 1000,
            )
        };
        if kind == EVENT_OBJECT_CREATE && events.births.get(&id).is_some_and(|b| b.shown) {
            events.created(id, pid, tid, tick);
            return Err("late_create");
        }
        if late || iconic || (kind == EVENT_OBJECT_SHOW && !visible) {
            events.block(id);
            return Err(if late { "event_late" } else { "not_visible" });
        }
        if kind == EVENT_OBJECT_CREATE {
            events.created(id, pid, tid, tick);
            if let Some(b) = events.births.get_mut(&id) {
                b.hidden |= !visible;
            }
            return Err("created");
        }
        let live = events.shown(id, pid, tid, tick).ok_or("show_rejected")?;
        // Seed children that were already present before the first root event.
        let layout = children(hwnd);
        if layout.ambiguous || layout.second_view.is_some() {
            events.block(id);
            return Err("multiple_children");
        }
        if let Some(tab) = layout.tab {
            events.child_created(id, tab, true);
        }
        if let Some(view) = layout.view {
            events.child_created(id, view, false);
        }
        let birth = &events.births[&id];
        let lease = Lease {
            live,
            destroyed: birth.destroyed.clone(),
            epoch: birth.epoch,
            deadline: Instant::now() + Duration::from_secs(4),
            displayed: birth.displayed.clone(),
        };
        // SAFETY: same wrapping tick clock as the WinEvent timestamp.
        let age = unsafe { GetTickCount().wrapping_sub(tick) } as u64;
        Ok(Candidate {
            id,
            pid,
            tid,
            input: Cell::new(Input::read().ok_or("input_unavailable")?.0),
            front: RefCell::default(),
            age: Duration::from_millis(age),
            placeholder: birth.placeholder.clone(),
            had_view: birth.view.is_some(),
            // CREATE can consume the one allowed replacement before the old
            // DefView disappears. Keep the SHOW identity until the first read.
            preloaded_view: layout.view.filter(|_| birth.hidden),
            reshow: birth.reshow.clone(),
            expect_hide: birth.expect_hide.clone(),
            tab: birth.tab,
            covered: None,
            #[cfg(all(test, not(feature = "release")))]
            probe: None,
            lease,
        })
    });
    // The desktop test consumes every event on its hook thread, including
    // unrelated windows. No test observation may launch a takeover worker.
    #[cfg(all(test, not(feature = "release")))]
    if probe::active() {
        probe::record(id, kind, candidate);
        return;
    }
    match candidate {
        Ok(c) => c.start(),
        Err(reason) if kind == EVENT_OBJECT_SHOW && reason != "class" => {
            trace("skipped", reason, 0, None);
        }
        Err(_) => (),
    }
}

// Fixed step and stage names only. Diagnostics must not reveal Shell data.
fn trace(step: &str, reason: &str, code: i32, started: Option<Instant>) {
    let ms = started.map_or(0, |at| at.elapsed().as_millis());
    hub::hub_event(
        "explorer_takeover",
        &[
            ("step", step),
            ("reason", reason),
            ("code", &format!("{code:#x}")),
            ("ms", &ms.to_string()),
        ],
    );
}

struct Candidate {
    id: isize,
    pid: u32,
    tid: u32,
    input: Cell<Input>,
    front: RefCell<front::Front>,
    age: Duration,
    placeholder: Arc<AtomicBool>,
    had_view: bool,
    preloaded_view: Option<isize>,
    reshow: Option<Arc<Reshow>>,
    expect_hide: Arc<AtomicBool>,
    tab: Option<isize>,
    covered: Option<Arc<cover::Cover>>,
    #[cfg(all(test, not(feature = "release")))]
    probe: Option<probe::Fixture>,
    lease: Lease,
}

// Fixed stage names and HRESULT only. Never format Shell data or error messages.
type Check<T> = Result<T, (&'static str, i32)>;
macro_rules! checked {
    ($stage:literal, $call:expr) => {
        $call.map_err(|e| ($stage, e.code().0))?
    };
}

mod cover;
mod front;
mod recorded;
pub(super) use cover::restore_cancelled;
use recorded::Recorded;
#[cfg(all(test, not(feature = "release")))]
mod probe;

fn check_initial(events: &Events) {
    let pending: Vec<_> = events
        .births
        .iter()
        .filter_map(|(&id, b)| Some((id, b.pid, b.tid, b.tab?, b.initial_check.clone()?)))
        .collect();
    if pending.is_empty() {
        return;
    }
    start_sta(move || {
        // SAFETY: created, used and released on this worker STA only.
        let windows: windows::core::Result<IShellWindows> =
            unsafe { CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER) };
        for (id, pid, tid, tab, check) in pending {
            let hwnd = HWND(id as _);
            let hidden = || {
                Candidate::same_frame(hwnd, pid, tid, false) && single_tab(hwnd).ok() == Some(tab)
            };
            let result = (|| {
                if !hidden() || system_explorer(pid) != Some(true) {
                    return Err("initial_frame");
                }
                let windows = windows.as_ref().map_err(|_| "ShellWindows")?;
                match unique_browser(windows, hwnd) {
                    Err(("no_browser", 0)) => (),
                    Ok(_) => return Err("registered"),
                    Err((reason, _)) => return Err(reason),
                }
                if !hidden() {
                    return Err("initial_changed");
                }
                // SAFETY: same wrapping tick clock as the WinEvent timestamp.
                Ok(unsafe { GetTickCount() })
            })();
            let _ = check.set(result);
        }
    });
}

// Keep the previous empty-folder grace period. A late /select may arrive
// during it, in which case verify the selection without waiting out the timer.
const EMPTY_GRACE: Duration = Duration::from_millis(460);
const QUICK_CHECK: Duration = Duration::from_millis(16);
const MAX_POLL: Duration = Duration::from_millis(64);

fn empty_ready(preloaded: bool, elapsed: Duration, stable: Duration) -> bool {
    // Keep polling a warm folder through the one possible automatic SHOW.
    // A selection arriving during that time takes the normal fast path.
    let grace = if preloaded {
        Duration::from_secs(1)
    } else {
        EMPTY_GRACE
    };
    elapsed >= grace && stable >= Duration::from_millis(280)
}

pub(super) fn initial_ready(
    old: Option<isize>,
    snapshot: &Snapshot,
    elapsed: Duration,
    matches_browser: impl FnOnce(&Path) -> bool,
) -> Check<()> {
    // CREATE can see a new frame hidden even when SHOW already has its
    // final view. Leave the placeholder replaceable through automatic SHOW.
    if old == Some(snapshot.view) && snapshot.target.selected.is_empty() {
        // A placeholder never shows an archive, and no selection can follow.
        if snapshot.target.archive_file.is_none() && elapsed < Duration::from_secs(1) {
            return Err(("same_view_grace", 0));
        }
        if !matches_browser(snapshot.target.shell_path()) {
            return Err(("same_view_location", 0));
        }
    }
    Ok(())
}

pub(super) fn location_matches(url: &str, folder: &Path) -> bool {
    if !url
        .get(..8)
        .is_some_and(|s| s.eq_ignore_ascii_case("file:///"))
        || url.contains(['\0', '?', '#'])
    {
        return false;
    }
    let mut path = vec![0u16; url.len() + 1];
    let mut len = path.len() as u32;
    // SAFETY: NUL-terminated URL, writable buffer sized in UTF-16 units.
    let result =
        unsafe { PathCreateFromUrlW(&HSTRING::from(url), PWSTR(path.as_mut_ptr()), &mut len, 0) };
    result.is_ok() && Path::new(&OsString::from_wide(&path[..len as usize])) == folder
}

fn browser_matches(browser: &IWebBrowser2, folder: &Path) -> bool {
    // SAFETY: the bound browser stays on its original STA.
    unsafe { browser.LocationURL() }.is_ok_and(|url| location_matches(&url.to_string(), folder))
}

impl Reshow {
    fn sampled(&self, empty: bool) {
        if !empty {
            self.advance(Self::ARMED, Self::CLOSED);
        }
    }
}

fn selection_delay(selected: bool, elapsed: Duration, wait: &mut Duration) -> Duration {
    if selected {
        return QUICK_CHECK;
    }
    let delay = *wait;
    *wait = (delay * 2).min(MAX_POLL);
    match EMPTY_GRACE.checked_sub(elapsed) {
        Some(left) if !left.is_zero() => delay.min(left),
        _ => delay,
    }
}

fn retry_initial(stage: &str) -> bool {
    matches!(
        stage,
        "marker_not_ready"
            | "placeholder"
            | "same_view_grace"
            | "same_view_location"
            | "view_not_ready"
            | "ShellWindows"
            | "IShellWindows.Count"
            | "IShellWindows.Item"
            | "IShellWindows.HWND"
            | "IShellWindows.recount"
            | "collection_changed"
            | "no_browser"
            | "no_ShellTabWindowClass"
            | "Busy"
            | "busy"
            | "SID_STopLevelBrowser"
            | "QueryActiveShellView"
            | "GetWindow"
            | "view_hidden"
            | "IFolderView2"
            | "IPersistFolder2"
            | "GetCurFolder"
            | "null_pidl"
    )
}

// Oriel already shows the archive, so a half-loaded Explorer may take a little
// longer. A window that turns out to be something else must come back soon.
fn still_loading(stage: &str, answered: Option<Instant>, now: Instant) -> bool {
    let limit = Duration::from_secs(if retry_initial(stage) { 10 } else { 2 });
    stage != "identity_changed" && answered.is_none_or(|at| now.duration_since(at) < limit)
}

#[test]
fn bug068_recorded_archive_does_not_hide_another_explorer_window_for_long() {
    let at = Instant::now();
    let later = |ms| at + Duration::from_millis(ms);
    assert!(still_loading("folder_path", None, later(9000)));
    assert!(still_loading("folder_path", Some(at), later(1999)));
    assert!(!still_loading("folder_path", Some(at), later(2000)));
    assert!(still_loading("busy", Some(at), later(9999)));
    assert!(!still_loading("busy", Some(at), later(10000)));
    assert!(!still_loading("identity_changed", Some(at), at));
}

fn start_sta(work: impl FnOnce() + Send + 'static) {
    static BUSY: AtomicUsize = AtomicUsize::new(0);
    if BUSY
        .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
            (n < 4).then_some(n + 1)
        })
        .is_err()
    {
        return;
    }
    if thread::Builder::new()
        .name("oriel-explorer".into())
        .spawn(move || {
            // SAFETY: new STA; all interfaces drop before uninitialization.
            unsafe {
                if CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() {
                    work();
                    CoUninitialize();
                }
            }
            BUSY.fetch_sub(1, Ordering::Release);
        })
        .is_err()
    {
        BUSY.fetch_sub(1, Ordering::Release);
    }
}

#[derive(Debug)]
pub(crate) struct AfterQuit {
    visual: Visual,
    shell: isize,
    candidate: Option<ReturnWindow>,
    serial: u64,
    epoch: u64,
    deadline: Instant,
    tick: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct ReturnWindow {
    id: isize,
    pid: u32,
    tid: u32,
}

impl ReturnWindow {
    fn read(hwnd: HWND) -> Option<Self> {
        let mut pid = 0;
        let mut cloaked = 0u32;
        // SAFETY: read-only queries. Exclude our entire process and owned
        // popups, including those belonging to the target or the Shell.
        unsafe {
            let tid = GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if tid == 0
                || pid == std::process::id()
                || GetAncestor(hwnd, GA_ROOTOWNER) != hwnd
                || !IsWindowVisible(hwnd).as_bool()
                || IsIconic(hwnd).as_bool()
                || !window::IsWindowEnabled(hwnd).as_bool()
                || hwnd == GetShellWindow()
            {
                return None;
            }
            window::SetLastError(window::ERROR_SUCCESS);
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            if (ex == 0 && window::GetLastError() != window::ERROR_SUCCESS)
                || ex & (WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW).0 as isize != 0
            {
                return None;
            }
            window::DwmGetWindowAttribute(
                hwnd,
                window::DWMWA_CLOAKED,
                (&mut cloaked as *mut u32).cast(),
                size_of::<u32>() as u32,
            )
            .ok()?;
            (cloaked == 0).then_some(Self {
                id: hwnd.0 as isize,
                pid,
                tid,
            })
        }
    }

    fn first(shell: HWND) -> Option<Self> {
        unsafe extern "system" fn visit(hwnd: HWND, data: LPARAM) -> BOOL {
            // SAFETY: EnumWindows calls synchronously with our stack context.
            let (shell, found) = unsafe { &mut *(data.0 as *mut (HWND, Option<ReturnWindow>)) };
            if hwnd != *shell {
                *found = ReturnWindow::read(hwnd);
            }
            BOOL(found.is_none() as i32)
        }
        let mut scan = (shell, None::<Self>);
        // SAFETY: scan outlives every callback.
        unsafe {
            let _ = EnumWindows(Some(visit), LPARAM(&mut scan as *mut _ as isize));
        }
        scan.1
    }
}

// None cancels, false waits. A null foreground never authorizes delivery.
fn quit_foreground(
    source: isize,
    shell: isize,
    candidate: Option<isize>,
    active: isize,
    gone: bool,
) -> Option<bool> {
    if source != shell {
        return (source == active).then_some(gone);
    }
    let expected = candidate?;
    if active == 0 || (!gone && active == shell) {
        return Some(false);
    }
    (active == expected).then_some(gone)
}

#[test]
fn bug054_shell_quit_returns_directly_to_the_previous_window() {
    assert_eq!(quit_foreground(1, 1, Some(2), 1, false), Some(false));
    assert_eq!(quit_foreground(1, 1, Some(2), 2, true), Some(true));
}

#[test]
fn bug054_shell_quit_can_pass_through_no_foreground() {
    for gone in [false, true] {
        assert_eq!(quit_foreground(1, 1, Some(2), 0, gone), Some(false));
    }
    assert_eq!(quit_foreground(1, 1, Some(2), 2, false), Some(false));
}

#[test]
fn bug054_quit_rejects_a_switch_or_reused_shell_and_keeps_non_shell_strict() {
    assert_eq!(quit_foreground(1, 1, Some(2), 3, true), None);
    assert_eq!(quit_foreground(1, 1, None, 2, true), None);
    assert_eq!(quit_foreground(1, 1, Some(2), 1, true), None);
    assert_eq!(quit_foreground(3, 1, Some(2), 2, true), None);
    assert_eq!(quit_foreground(3, 1, None, 0, false), None);
    assert_eq!(quit_foreground(3, 1, None, 3, true), Some(true));
}

#[test]
fn bug054_shell_return_tracks_only_verified_motion_until_delivery() {
    let old = Input {
        tick: 90,
        pos: (10, 10),
    };
    let moved = Input {
        tick: 92,
        pos: (12, 10),
    };
    let history = [MOUSEMOVEPOINT {
        x: 12,
        y: 10,
        time: 92,
        ..Default::default()
    }];
    let mut receipt = AfterQuit {
        visual: Visual {
            no: 1,
            pane: PaneId(1),
            target: Target::new(r"D:\folder".into(), vec![]).unwrap(),
            source: 1,
        },
        shell: 1,
        candidate: Some(ReturnWindow {
            id: 2,
            pid: 3,
            tid: 4,
        }),
        serial: 1,
        epoch: 0,
        deadline: Instant::now() + Duration::from_secs(1),
        tick: old.tick,
    };
    for denied in [
        old.verify(moved, 90, &history, true),
        old.verify(moved, 91, &history, false),
        old.verify(moved, 90, &[], false),
        Err("input_unavailable"),
    ] {
        assert!(receipt.advance_input(denied).is_none());
        assert_eq!(receipt.tick, old.tick);
    }
    let checked = old.verify(moved, 90, &history, false);
    assert!(checked.is_ok());
    assert!(receipt.advance_input(checked).is_some());
    assert_eq!(receipt.tick, moved.tick);
}

impl AfterQuit {
    fn advance_input(&mut self, checked: Result<Input, &'static str>) -> Option<Input> {
        let input = checked.ok()?;
        // Only the STA checks motion history. The UI must see this exact tick.
        self.tick = input.tick;
        Some(input)
    }

    // DESTROY normally revokes the original lease. Only the session, deadline
    // and request identity survive it, never the right to operate on Explorer.
    fn valid(&self) -> bool {
        self.serial == LATEST_OPEN.load(Ordering::Acquire)
            && self.epoch == EPOCH.load(Ordering::Acquire)
            && Instant::now() < self.deadline
            && hub::takeover_live()
    }

    fn foreground(&self, gone: bool) -> Option<bool> {
        let active = window::foreground_id();
        let ready = quit_foreground(
            self.visual.source,
            self.shell,
            self.candidate.map(|w| w.id),
            active,
            gone,
        )?;
        if let Some(expected) = self.candidate {
            if active == expected.id && ReturnWindow::read(HWND(active as _)) != Some(expected) {
                return None;
            }
        }
        Some(ready)
    }

    pub(in crate::window) fn current(&self, hwnd: HWND) -> bool {
        // SAFETY: read-only checks on the window receiving WM_FORWARD.
        let own_window = unsafe {
            IsWindowVisible(hwnd).as_bool()
                && !IsIconic(hwnd).as_bool()
                && GetWindowThreadProcessId(hwnd, None)
                    == windows::Win32::System::Threading::GetCurrentThreadId()
        };
        own_window
            && self.valid()
            && self.foreground(true) == Some(true)
            && window::with_app(|a| {
                a.no == self.visual.no
                    && a.hwnd == hwnd
                    && !a.closing
                    && a.tool.is_none()
                    && self.visual.matches_pane(a.win.active())
            }) == Some(true)
            && Input::last_tick() == Some(self.tick)
    }
}

impl Candidate {
    fn start(mut self) {
        let serial = next_open();
        start_sta(move || {
            let started = Instant::now();
            let result = self.run(started, serial).map(|receipt| {
                trace("closed", "", 0, Some(started));
                if let Some(receipt) = receipt {
                    self.after_quit(receipt);
                }
            });
            if let Err((reason, code)) = result {
                trace("kept", reason, code, Some(started));
                self.lease.live.store(false, Ordering::Release);
                if self.covered.is_some() {
                    restore_cancelled();
                }
            }
            #[cfg(all(test, not(feature = "release")))]
            if let Some(fixture) = &self.probe {
                let _ = fixture.done.send(result);
            }
        });
    }

    fn hwnd(&self) -> HWND {
        HWND(self.id as _)
    }

    // Quit can return before the frame dies. Wait only on this candidate's STA,
    // after releasing its Shell objects. Never treat loss of a marker as destruction.
    fn after_quit(&self, mut receipt: AfterQuit) {
        let Some(cover) = &self.covered else {
            return;
        };
        let mut input = self.input.get();
        let mut gone_at = None;
        while receipt.valid() {
            let Some(next) = receipt.advance_input(input.check()) else {
                return;
            };
            input = next;
            // SAFETY: read-only existence check. A reused handle cancels the request.
            let exists = unsafe { IsWindow(self.hwnd()).as_bool() };
            if (gone_at.is_some() && exists) || cover.returned(!exists) {
                return;
            }
            let Some(ready) = receipt.foreground(!exists) else {
                return;
            };
            if let Some(at) = gone_at {
                if ready {
                    hub::deliver(receipt.visual.no, hub::Forward::ExplorerClosed(receipt));
                    return;
                }
                if Instant::now().duration_since(at) >= Duration::from_millis(96) {
                    return;
                }
            } else if !exists {
                gone_at = Some(Instant::now());
            }
            // Let the shell finish restoring its previous foreground's order.
            thread::sleep(Duration::from_millis(16));
        }
    }

    fn guard(&self) -> Check<()> {
        // Only the candidate STA waits. Revalidate the lease, marker, input
        // and original tab on every poll, including immediately after HIDE.
        let mut detached = None;
        while !self.guard_ready(&mut detached)? {
            thread::sleep(Duration::from_millis(8));
        }
        Ok(())
    }

    fn guard_ready(&self, detached: &mut Option<cover::Detached>) -> Check<bool> {
        self.lease.native_guard().map_err(|reason| (reason, 0))?;
        // Reading a huge archive can stall Explorer. Do not call into it now, and
        // do not take the stall for a different window while Oriel shows it.
        // SAFETY: read-only window state.
        let displayed = self.lease.displayed.get().is_some();
        if displayed && unsafe { IsHungAppWindow(self.hwnd()).as_bool() } {
            return Ok(false);
        }
        let (ready, visible) = match &self.covered {
            Some(cover) => cover.current(self.preloaded_view, detached)?,
            None if Self::same_window(self.hwnd(), self.pid, self.tid) => (true, false),
            None => return Err(("window_changed", 0)),
        };
        self.check_input()?;
        // The isolated desktop probe has no Oriel hub and cannot deliver or quit.
        #[cfg(all(test, not(feature = "release")))]
        if self.probe.is_some() {
            return Ok(ready);
        }
        if !hub::takeover_live() {
            return Err(("hub", 0));
        }
        if displayed && visible {
            // opened_again() is hiding it.
            return Ok(false);
        }
        if let (true, true, Some(cover)) = (ready, visible, &self.covered) {
            let r = self.reshow.as_ref().ok_or(("window_changed", 0))?;
            // SAFETY: same wrapping millisecond clock as the first SHOW.
            let tick = unsafe { GetTickCount() };
            let hidden = match r.take(tick) {
                Ok(false) => return Ok(false),
                Ok(true) => self.rehide(cover, r),
                Err(reason) => Err((reason, 0)),
            };
            return match hidden {
                Ok(()) => self.guard_ready(detached),
                // The page got ready just now, opened_again() hides the window.
                Err(_) if self.lease.displayed.get().is_some() => Ok(false),
                Err(error) => Err(error),
            };
        }
        Ok(ready)
    }

    fn same_window(hwnd: HWND, owner: u32, tid: u32) -> bool {
        Self::same_frame(hwnd, owner, tid, true)
    }

    fn same_frame(hwnd: HWND, owner: u32, tid: u32, visible: bool) -> bool {
        let mut pid = 0;
        // SAFETY: query the original standalone top-level window only.
        class(hwnd, "CabinetWClass")
            && unsafe {
                GetWindowThreadProcessId(hwnd, Some(&mut pid)) == tid
                    && pid == owner
                    && GetAncestor(hwnd, GA_ROOTOWNER) == hwnd
                    && IsWindowVisible(hwnd).as_bool() == visible
                    && !IsIconic(hwnd).as_bool()
                    && !IsHungAppWindow(hwnd).as_bool()
            }
    }

    fn run(&mut self, started: Instant, serial: u64) -> Check<Option<AfterQuit>> {
        self.guard()?;
        if system_explorer(self.pid) != Some(true) {
            return Err(("image", 0));
        }
        self.hide_for_takeover()?;
        self.guard()?;
        // Retry only initial Shell readiness. Once bound, never switch COM
        // identity or restart observation after a failed or changed snapshot.
        let mut collection: Option<IShellWindows> = None;
        let mut bound: Option<IWebBrowser2> = None;
        let mut retry = QUICK_CHECK;
        let show_view = self.preloaded_view;
        let recorded = Recorded::watch(self, started);
        let mut answered = None;
        let mut first = loop {
            self.guard()?;
            let attempt = (|| {
                #[cfg(all(test, not(feature = "release")))]
                if let Some(fixture) = &self.probe {
                    if !fixture.marked(self.hwnd()) {
                        return Err((
                            if bound.is_none() {
                                "marker_not_ready"
                            } else {
                                "outside_fixture"
                            },
                            0,
                        ));
                    }
                }
                if collection.is_none() {
                    // SAFETY: Shell interfaces stay on this STA until run returns.
                    collection = Some(unsafe {
                        checked!(
                            "ShellWindows",
                            CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER)
                        )
                    });
                }
                // Open the Shell collection while a preloaded placeholder is
                // being replaced. Never bind a stale placeholder browser.
                if self.had_view
                    && self.placeholder.load(Ordering::Acquire)
                    && started.elapsed() < Duration::from_millis(180)
                {
                    return Err(("placeholder", 0));
                }
                let browser =
                    unique_browser(collection.as_ref().ok_or(("collection", 0))?, self.hwnd())?;
                if let Some(old) = &bound {
                    if checked!("identity", old.cast::<IUnknown>())
                        != checked!("identity", browser.cast::<IUnknown>())
                    {
                        return Err(("identity_changed", 0));
                    }
                } else {
                    bound = Some(browser.clone());
                    answered = Some(Instant::now());
                }
                let snapshot = self.snapshot(&browser)?;
                initial_ready(show_view, &snapshot, started.elapsed(), |folder| {
                    browser_matches(&browser, folder)
                })?;
                Ok(snapshot)
            })();
            match attempt {
                Ok(snapshot) => {
                    if let Some(r) = &self.reshow {
                        // A SHOW queued during the last COM call may already
                        // have won. Resolve it before accepting this snapshot.
                        self.guard()?;
                        r.sampled(snapshot.target.selected.is_empty());
                    }
                    self.preloaded_view = None;
                    self.placeholder.store(false, Ordering::Release);
                    break snapshot;
                }
                Err((stage, code)) => {
                    let wait_more = if self.lease.displayed.get().is_some() {
                        still_loading(stage, answered, Instant::now())
                    } else {
                        retry_initial(stage)
                            || (stage == "folder_path" && self.preloaded_view.is_some())
                    };
                    if !wait_more {
                        return Err((stage, code));
                    }
                    self.guard()?;
                    thread::sleep(retry);
                    if stage != "placeholder" {
                        retry = (retry * 2).min(MAX_POLL);
                    }
                }
            }
        };
        let page = recorded.finish(|| self.guard())?;
        let windows = collection.ok_or(("collection", 0))?;
        let browser = bound.ok_or(("browser", 0))?;
        let identity = checked!("identity", browser.cast::<IUnknown>());
        // Windows never selects anything inside an archive it opens.
        let archive = first.target.archive_file.is_some();
        let empty_start = Instant::now();
        let mut wait = QUICK_CHECK;
        let stable = loop {
            thread::sleep(selection_delay(
                archive || !first.target.selected.is_empty(),
                started.elapsed(),
                &mut wait,
            ));
            let next = self.snapshot(&browser)?;
            if let Some(r) = &self.reshow {
                r.sampled(next.target.selected.is_empty());
            }
            let allow_empty = archive
                || empty_ready(
                    self.reshow.as_ref().is_some_and(|r| r.preloaded),
                    started.elapsed(),
                    empty_start.elapsed(),
                );
            if settled(&first, &next, !allow_empty).map_err(|reason| (reason, 0))? {
                initial_ready(show_view, &next, started.elapsed(), |folder| {
                    browser_matches(&browser, folder)
                })?;
                break next;
            }
            first = next;
        };
        // Without that wait, the automatic SHOW may still be ahead of us.
        if let Some(r) = self.reshow.as_ref().filter(|_| !archive) {
            r.advance(Reshow::ARMED, Reshow::CLOSED);
        }
        self.guard()?;
        #[cfg(all(test, not(feature = "release")))]
        if let Some(fixture) = &self.probe {
            fixture.confirm(self.hwnd(), &stable.target)?;
            thread::sleep(Duration::from_millis(120));
            let after = self.recheck(&windows, &identity)?;
            if after != stable {
                return Err(("recheck_changed", 0));
            }
            self.guard()?;
            println!("046 production=rechecked exact=true");
            return Ok(None);
        }
        trace("ready", "", 0, Some(started));
        let visual = match page.filter(|(target, _)| target.same_archive(&stable.target)) {
            Some((_, visual)) => visual,
            None => {
                let visual = recorded::deliver(&stable.target, &self.lease, || self.guard())?;
                if archive {
                    let _ = self.lease.displayed.set(stable.target.clone());
                }
                visual
            }
        };
        // Snapshot once, before the final Shell identity and input checks.
        // Never learn a new foreground from the post-Quit desktop.
        let candidate = if visual.as_ref().is_some_and(|v| v.source == self.id) {
            ReturnWindow::first(self.hwnd())
        } else {
            None
        };
        let after = self.recheck(&windows, &identity)?;
        self.guard()?;
        if !can_close(&stable, &after, true, self.lease.current()) {
            return Err(("recheck_changed", 0));
        }
        let receipt = visual.and_then(|visual| {
            if window::foreground_id() != visual.source
                || (visual.source == self.id && candidate.is_none())
            {
                return None;
            }
            Some(AfterQuit {
                visual,
                shell: self.id,
                candidate,
                serial,
                epoch: self.lease.epoch,
                deadline: self
                    .lease
                    .limit()
                    .min(Instant::now() + Duration::from_secs(4)),
                tick: self.input.get().tick,
            })
        });
        // SAFETY: ask only the same COM object to quit after a real receipt.
        // Never close by title, kill a process, or fall back to a recycled HWND.
        unsafe { checked!("Quit", browser.Quit()) };
        Ok(receipt)
    }

    fn recheck(&self, windows: &IShellWindows, identity: &IUnknown) -> Check<Snapshot> {
        self.guard()?;
        let final_browser = unique_browser(windows, self.hwnd())?;
        if &checked!("identity", final_browser.cast::<IUnknown>()) != identity
            || system_explorer(self.pid) != Some(true)
        {
            return Err(("identity_changed", 0));
        }
        let after = self.snapshot(&final_browser)?;
        if single_tab(self.hwnd())? != after.tab {
            return Err(("recheck_changed", 0));
        }
        Ok(after)
    }

    fn snapshot(&self, browser: &IWebBrowser2) -> Check<Snapshot> {
        self.guard()?;
        Self::read_snapshot(
            self.hwnd(),
            browser,
            self.covered.is_some(),
            |selected| {
                // Stop accepting new SHOWs as soon as a fresh frame yields
                // a selection. A SHOW already notified still predates it.
                if let Some(r) = self.reshow.as_ref().filter(|r| !r.preloaded) {
                    r.sampled(!selected);
                }
                self.guard()
            },
            |_path| {
                #[cfg(all(test, not(feature = "release")))]
                if let Some(fixture) = &self.probe {
                    return fixture.marked(self.hwnd()) && fixture.dir == _path;
                }
                true
            },
        )
    }

    fn read_snapshot(
        hwnd: HWND,
        browser: &IWebBrowser2,
        covered: bool,
        current: impl Fn(bool) -> Check<()>,
        in_scope: impl Fn(&Path) -> bool,
    ) -> Check<Snapshot> {
        current(false)?;
        let tab = single_tab(hwnd)?;
        // SAFETY: system Shell interfaces queried on their creating STA. Copy
        // allocated strings and free every task-allocated PIDL on this thread.
        unsafe {
            if checked!("HWND", browser.HWND()).0 != hwnd.0 as isize {
                return Err(("hwnd_changed", 0));
            }
            if checked!("Busy", browser.Busy()).as_bool() {
                return Err(("busy", 0));
            }
            let provider = checked!("IServiceProvider", browser.cast::<IServiceProvider>());
            let shell: IShellBrowser = checked!(
                "SID_STopLevelBrowser",
                provider.QueryService(&SID_STopLevelBrowser)
            );
            let view = checked!("QueryActiveShellView", shell.QueryActiveShellView());
            let handle = checked!("GetWindow", view.GetWindow());
            if !IsChild(HWND(tab as _), handle).as_bool() {
                return Err(("view_outside_tab", 0));
            }
            if !view_visible(hwnd, handle, covered) {
                return Err(("view_hidden", 0));
            }
            let folder_view = checked!("IFolderView2", view.cast::<IFolderView2>());
            let persist: IPersistFolder2 = checked!("IPersistFolder2", folder_view.GetFolder());
            let pidl = checked!("GetCurFolder", persist.GetCurFolder());
            if pidl.is_null() {
                return Err(("null_pidl", 0));
            }
            let item = SHCreateItemFromIDList::<IShellItem>(pidl);
            CoTaskMemFree(Some(pidl.cast()));
            let item = checked!("SHCreateItemFromIDList", item);
            let folder = take_path(checked!(
                "folder_path",
                item.GetDisplayName(SIGDN_FILESYSPATH)
            ))
            .ok_or(("null_folder", 0))?;
            if !in_scope(&folder) {
                return Err(("outside_fixture", 0));
            }
            if !local_path(&folder)
                || take_path(checked!(
                    "parsing_name",
                    item.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING)
                ))
                .as_ref()
                    != Some(&folder)
            {
                return Err(("folder_alias", 0));
            }
            let is_dir = local_kind(&folder)?;
            for known in [FOLDERID_Desktop, FOLDERID_PublicDesktop] {
                let desktop = take_path(checked!(
                    "desktop_path",
                    SHGetKnownFolderPath(&known, KF_FLAG_DONT_VERIFY, None)
                ))
                .ok_or(("null_desktop", 0))?;
                if crate::pane::model::same_folder(&folder, &desktop) {
                    return Err(("desktop", 0));
                }
            }
            let count = checked!("ItemCount", folder_view.ItemCount(SVGIO_SELECTION));
            if !(0..=4096).contains(&count) {
                return Err(("selection_limit", 0));
            }
            let archive = if !is_dir {
                Some(Target::archive(folder.clone(), count).ok_or(("invalid_archive", 0))?)
            } else {
                None
            };
            let mut paths = Vec::new();
            if count > 0 {
                let items = checked!("GetSelection", folder_view.GetSelection(false));
                if checked!("GetCount", items.GetCount()) != count as u32 {
                    return Err(("selection_changed", 0));
                }
                for i in 0..count as u32 {
                    let item = checked!("GetItemAt", items.GetItemAt(i));
                    paths.push(
                        take_path(checked!(
                            "item_path",
                            item.GetDisplayName(SIGDN_FILESYSPATH)
                        ))
                        .ok_or(("null_item", 0))?,
                    );
                }
            }
            current(count > 0)?;
            let layout = children(hwnd);
            if layout.single_tab()? != tab
                || !view_visible(hwnd, handle, covered)
                || checked!("Busy_again", browser.Busy()).as_bool()
                || checked!(
                    "GetWindow_again",
                    checked!("active_view_again", shell.QueryActiveShellView()).GetWindow()
                ) != handle
            {
                return Err(("snapshot_changed", 0));
            }
            if count == 0 && layout.view != Some(handle.0 as isize) {
                return Err(("view_not_ready", 0));
            }
            Ok(Snapshot {
                tab,
                view: handle.0 as isize,
                target: archive
                    .or_else(|| Target::new(folder, paths))
                    .ok_or(("invalid_selection", 0))?,
            })
        }
    }
}

/// Whether an ordinary local path is a folder. Files are archives at most.
fn local_kind(path: &Path) -> Check<bool> {
    let root = path.to_str().and_then(|p| p.get(..3)).ok_or(("drive", 0))?;
    // SAFETY: classify a drive letter from a live NUL-terminated string.
    if !matches!(unsafe { GetDriveTypeW(&HSTRING::from(root)) }, 2 | 3) {
        return Err(("drive_or_directory", 0));
    }
    let meta = path.metadata().map_err(|_| ("drive_or_directory", 0))?;
    if !meta.is_dir() && !meta.is_file() {
        return Err(("drive_or_directory", 0));
    }
    // A local drive letter can traverse a junction into a remote share.
    let resolved = path.canonicalize().map_err(|_| ("canonicalize", 0))?;
    let resolved = Path::new(
        resolved
            .to_str()
            .and_then(|p| p.strip_prefix(r"\\?\"))
            .ok_or(("canonical_path", 0))?,
    );
    if !local_path(resolved) || !crate::pane::model::same_folder(path, resolved) {
        return Err(("redirected", 0));
    }
    Ok(meta.is_dir())
}

fn view_visible(root: HWND, mut view: HWND, covered: bool) -> bool {
    // SAFETY: user32 metadata only. IsWindowVisible includes every ancestor.
    // Exempt only our tagged root, never an inactive tab or a hidden child.
    unsafe {
        if !covered {
            return IsWindowVisible(view).as_bool();
        }
        for _ in 0..64 {
            if view == root {
                return true;
            }
            if view.0.is_null() || GetWindowLongW(view, GWL_STYLE) as u32 & WS_VISIBLE.0 == 0 {
                return false;
            }
            view = GetAncestor(view, GA_PARENT);
        }
        false
    }
}

fn system_explorer(pid: u32) -> Option<bool> {
    let mut image = [0u16; 1024];
    let mut dir = [0u16; 1024];
    let mut n = image.len() as u32;
    // SAFETY: limited read access only. Bound both output buffers and close
    // our own process query handle even on lookup failure.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let result = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(image.as_mut_ptr()),
            &mut n,
        );
        let _ = CloseHandle(handle);
        result.ok()?;
        let len = GetWindowsDirectoryW(Some(&mut dir)) as usize;
        if len == 0 || len >= dir.len() {
            return None;
        }
        let windows = PathBuf::from(OsString::from_wide(&dir[..len]));
        let exe = PathBuf::from(OsString::from_wide(image.get(..n as usize)?));
        Some(crate::pane::model::same_folder(
            &exe,
            &windows.join("explorer.exe"),
        ))
    }
}

fn take_path(raw: PWSTR) -> Option<PathBuf> {
    if raw.is_null() {
        return None;
    }
    // SAFETY: only called with successful, owned Shell task strings.
    unsafe {
        let path = PathBuf::from(OsString::from_wide(raw.as_wide()));
        CoTaskMemFree(Some(raw.0.cast()));
        Some(path)
    }
}

fn unique_browser(windows: &IShellWindows, hwnd: HWND) -> Check<IWebBrowser2> {
    // SAFETY: read-only enumeration in the worker STA. Incomplete or changing
    // collections and multiple automation entries for one window are ambiguous.
    unsafe {
        let count = checked!("IShellWindows.Count", windows.Count());
        if count < 0 {
            return Err(("invalid_count", 0));
        }
        let mut found = None;
        for i in 0..count {
            let entry = checked!("IShellWindows.Item", windows.Item(&VARIANT::from(i)));
            let b = checked!("IWebBrowser2", entry.cast::<IWebBrowser2>());
            let handle = checked!("IShellWindows.HWND", b.HWND()).0;
            if handle == 0 {
                return Err(("invalid_hwnd", 0));
            }
            if handle == hwnd.0 as isize && found.replace(b).is_some() {
                return Err(("multiple_browsers", 0));
            }
        }
        if checked!("IShellWindows.recount", windows.Count()) != count {
            return Err(("collection_changed", 0));
        }
        found.ok_or(("no_browser", 0))
    }
}

#[derive(Default)]
struct Children {
    tab: Option<isize>,
    view: Option<isize>,
    second_view: Option<isize>,
    ambiguous: bool,
}

impl Children {
    fn record(&mut self, child: isize, tab: bool) {
        let slot = if tab {
            &mut self.tab
        } else if self.view.is_none() {
            &mut self.view
        } else {
            &mut self.second_view
        };
        if slot.replace(child).is_some() {
            self.ambiguous = true;
        }
    }

    fn single_tab(&self) -> Check<isize> {
        if self.ambiguous || self.second_view.is_some() {
            return Err(("multiple_tabs", 0));
        }
        self.tab.ok_or(("no_ShellTabWindowClass", 0))
    }

    fn covered_ready(&self, tab: isize, placeholder: Option<isize>) -> Check<bool> {
        if self.ambiguous || self.tab != Some(tab) {
            return Err(("window_changed", 0));
        }
        match (placeholder, self.second_view) {
            (None, None) => Ok(true),
            (Some(_), None) => Ok(self.view.is_some()),
            (Some(old), Some(other)) if self.view == Some(old) || other == old => Ok(false),
            _ => Err(("window_changed", 0)),
        }
    }
}

fn children(hwnd: HWND) -> Children {
    unsafe extern "system" fn visit(child: HWND, data: LPARAM) -> BOOL {
        // SAFETY: synchronous enumeration, unique pointer to the stack record.
        let layout = unsafe { &mut *(data.0 as *mut Children) };
        let tab = class(child, "ShellTabWindowClass");
        if tab || class(child, "SHELLDLL_DefView") {
            layout.record(child.0 as isize, tab);
        }
        BOOL(1)
    }
    let mut layout = Children::default();
    // SAFETY: stack storage lives until enumeration returns.
    unsafe {
        let _ = EnumChildWindows(hwnd, Some(visit), LPARAM(&mut layout as *mut _ as isize));
    }
    layout
}

fn single_tab(hwnd: HWND) -> Check<isize> {
    children(hwnd).single_tab()
}
