//! Bind a receiver to the process we verified, even if its PID is recycled.
use crate::protocol::{Action, CHANNEL};
use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::Path,
};
use windows::{
    core::{HSTRING, PCWSTR, PWSTR},
    Win32::{
        Foundation::{HANDLE, HWND, LPARAM, WAIT_TIMEOUT, WPARAM},
        Security::{
            GetLengthSid, GetTokenInformation, TokenElevation, TokenSessionId, TokenUser,
            TOKEN_ELEVATION, TOKEN_QUERY, TOKEN_USER,
        },
        System::{
            SystemInformation::GetTickCount64,
            Threading::{
                GetCurrentProcess, OpenProcess, OpenProcessToken, QueryFullProcessImageNameW,
                WaitForSingleObject, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
                PROCESS_SYNCHRONIZE,
            },
        },
        UI::{
            Input::KeyboardAndMouse::{SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEINPUT},
            WindowsAndMessaging::{
                AllowSetForegroundWindow, FindWindowExW, GetForegroundWindow,
                GetWindowThreadProcessId, PostMessageW, HWND_MESSAGE,
            },
        },
    },
};

#[derive(PartialEq, Eq)]
pub struct Owner {
    sid: Vec<u8>,
    session: u32,
}

impl Owner {
    pub fn elevated() -> Option<Self> {
        // SAFETY: borrowed process pseudo-handle, valid throughout the query.
        Self::read(unsafe { GetCurrentProcess() })
            .and_then(|(owner, elevated)| elevated.then_some(owner))
    }

    fn read(process: HANDLE) -> Option<(Self, bool)> {
        let mut raw = HANDLE::default();
        // SAFETY: the query-only token gets one owner. All output buffers are
        // aligned, sized for the requested class and live through the calls.
        unsafe {
            OpenProcessToken(process, TOKEN_QUERY, &mut raw).ok()?;
            let token = OwnedHandle::from_raw_handle(raw.0);
            let handle = HANDLE(token.as_raw_handle());
            let mut size = 0;
            let mut session = 0u32;
            let mut elevation = TOKEN_ELEVATION::default();
            GetTokenInformation(
                handle,
                TokenSessionId,
                Some((&raw mut session).cast()),
                size_of::<u32>() as u32,
                &mut size,
            )
            .ok()?;
            GetTokenInformation(
                handle,
                TokenElevation,
                Some((&raw mut elevation).cast()),
                size_of::<TOKEN_ELEVATION>() as u32,
                &mut size,
            )
            .ok()?;
            let _ = GetTokenInformation(handle, TokenUser, None, 0, &mut size);
            if (size as usize) < size_of::<TOKEN_USER>() {
                return None;
            }
            let mut data = vec![0u64; (size as usize).div_ceil(8)];
            GetTokenInformation(
                handle,
                TokenUser,
                Some(data.as_mut_ptr().cast()),
                size,
                &mut size,
            )
            .ok()?;
            // The system supplies a valid SID inside data. Copy before dropping it.
            let user = (*data.as_ptr().cast::<TOKEN_USER>()).User.Sid;
            let sid =
                std::slice::from_raw_parts(user.0.cast(), GetLengthSid(user) as usize).to_vec();
            Some((Self { sid, session }, elevation.TokenIsElevated != 0))
        }
    }

    fn accepts(&self, peer: &Self, image: &str, elevated: bool) -> bool {
        let expected = if cfg!(feature = "release") {
            "OrielFolder.exe"
        } else {
            "OrielFolderDev.exe"
        };
        !elevated
            && self == peer
            && Path::new(image)
                .file_name()
                .is_some_and(|name| name.eq_ignore_ascii_case(expected))
    }

    fn verify(&self, pid: u32) -> Option<OwnedHandle> {
        // SAFETY: both image and token refer to the same owned process handle.
        unsafe {
            let access = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE;
            let raw = OpenProcess(access, false, pid).ok()?;
            let process = OwnedHandle::from_raw_handle(raw.0);
            let handle = HANDLE(process.as_raw_handle());
            let mut image = [0u16; 1024];
            let mut len = image.len() as u32;
            QueryFullProcessImageNameW(
                handle,
                PROCESS_NAME_WIN32,
                PWSTR(image.as_mut_ptr()),
                &mut len,
            )
            .ok()?;
            let image = String::from_utf16(&image[..len as usize]).ok()?;
            let (peer, elevated) = Self::read(handle)?;
            self.accepts(&peer, &image, elevated).then_some(process)
        }
    }

    pub fn find(&self, action: Action) -> Option<Target> {
        let class = HSTRING::from(CHANNEL.class(action));
        let mut after = HWND::default();
        // SAFETY: class lives throughout enumeration. Recheck ownership at delivery.
        while let Ok(hwnd) = unsafe { FindWindowExW(HWND_MESSAGE, after, &class, PCWSTR::null()) } {
            after = hwnd;
            let pid = Windows.pid(hwnd);
            if pid != 0 {
                if let Some(process) = self.verify(pid) {
                    return Some(Target { hwnd, pid, process });
                }
            }
        }
        None
    }
}

pub fn desktop_user() -> Option<(bool, bool)> {
    use windows::Win32::System::RemoteDesktop::*;
    use windows::Win32::UI::WindowsAndMessaging::GetShellWindow;
    // SAFETY: query the system's shell window for this interactive session.
    // Retain the process handle until both SID/session and HWND are rechecked.
    unsafe {
        let (owner, elevated) = Owner::read(GetCurrentProcess())?;
        let mut state = PWSTR::null();
        let mut length = 0;
        WTSQuerySessionInformationW(
            WTS_CURRENT_SERVER_HANDLE,
            owner.session,
            WTSConnectState,
            &mut state,
            &mut length,
        )
        .ok()?;
        // The WTS buffer contains a connection state, not a string.
        let active = !state.is_null()
            && length as usize == size_of::<WTS_CONNECTSTATE_CLASS>()
            && state.0.cast::<WTS_CONNECTSTATE_CLASS>().read_unaligned() == WTSActive;
        WTSFreeMemory(state.0.cast());
        if !active {
            return None;
        }
        let shell = GetShellWindow();
        let mut pid = 0;
        if shell.0.is_null() || GetWindowThreadProcessId(shell, Some(&mut pid)) == 0 {
            return None;
        }
        let raw = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let _handle = OwnedHandle::from_raw_handle(raw.0);
        let (desktop, _) = Owner::read(raw)?;
        let mut again = 0;
        GetWindowThreadProcessId(shell, Some(&mut again));
        Some((
            elevated,
            owner == desktop && shell == GetShellWindow() && pid == again,
        ))
    }
}

pub trait Desktop<P> {
    fn now(&self) -> u64;
    fn foreground(&self) -> HWND;
    fn pid(&self, hwnd: HWND) -> u32;
    fn running(&self, process: &P) -> bool;
    fn mouse(&self);
    fn grant(&self, pid: u32);
    fn post(&self, hwnd: HWND, msg: u32) -> bool;
    fn mask(&self);
}

pub struct Windows;

impl Desktop<OwnedHandle> for Windows {
    fn now(&self) -> u64 {
        // SAFETY: monotonic system tick.
        unsafe { GetTickCount64() }
    }

    fn foreground(&self) -> HWND {
        // SAFETY: borrowed window identifier, checked again before renewal.
        unsafe { GetForegroundWindow() }
    }

    fn pid(&self, hwnd: HWND) -> u32 {
        let mut pid = 0;
        // SAFETY: a vanished window leaves the zero fallback.
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        pid
    }

    fn running(&self, process: &OwnedHandle) -> bool {
        // SAFETY: poll the original synchronizable process without blocking.
        unsafe { WaitForSingleObject(HANDLE(process.as_raw_handle()), 0) == WAIT_TIMEOUT }
    }

    fn mouse(&self) {
        let nothing = INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT::default(),
            },
        };
        // SAFETY: Windows copies one input with no movement or buttons.
        unsafe { SendInput(&[nothing], size_of::<INPUT>() as i32) };
    }

    fn grant(&self, pid: u32) {
        // SAFETY: only the verified live process. Refusal must not lose the shortcut.
        let _ = unsafe { AllowSetForegroundWindow(pid) };
    }

    fn post(&self, hwnd: HWND, msg: u32) -> bool {
        // SAFETY: asynchronous notification only, no pointers or payload.
        unsafe { PostMessageW(hwnd, msg, WPARAM(0), LPARAM(0)) }.is_ok()
    }

    fn mask(&self) {
        crate::window::keys::mask_start_menu();
    }
}

pub struct Target<P = OwnedHandle> {
    pub hwnd: HWND,
    pub pid: u32,
    process: P,
}

pub fn refresh<P>(
    cached: &mut Option<Target<P>>,
    desktop: &impl Desktop<P>,
    find: impl FnOnce() -> Option<Target<P>>,
) -> bool {
    if cached.as_ref().is_some_and(|t| t.live(desktop)) {
        return false;
    }
    let had_target = cached.is_some();
    *cached = find();
    had_target || cached.is_some()
}

pub const RETRY_MS: u32 = 50;
const RETRY_LIMIT_MS: u64 = 500;

pub struct Retry {
    pub action: Action,
    original: HWND,
    started: u64,
    last_slot: u64,
}

impl<P> Target<P> {
    fn live(&self, desktop: &impl Desktop<P>) -> bool {
        desktop.pid(self.hwnd) == self.pid && desktop.running(&self.process)
    }

    pub fn post(&self, desktop: &impl Desktop<P>, message: u32) -> bool {
        self.live(desktop) && desktop.post(self.hwnd, message)
    }

    fn grant(&self, desktop: &impl Desktop<P>, original: HWND, deadline: u64) -> bool {
        if original.0.is_null() || desktop.foreground() != original || !self.live(desktop) {
            return false;
        }
        let pid = desktop.pid(original);
        if pid == 0 || pid == self.pid {
            return false;
        }
        desktop.mouse();
        // Sending input may run hooks. Recheck before handing off the foreground.
        if desktop.foreground() != original || !self.live(desktop) || desktop.now() >= deadline {
            return false;
        }
        desktop.grant(self.pid);
        true
    }

    pub fn notify(
        &self,
        desktop: &impl Desktop<P>,
        action: Action,
        original: HWND,
    ) -> Option<Retry> {
        let attempted = self.grant(desktop, original, u64::MAX);
        if !self.post(desktop, CHANNEL.message(action)) {
            return None;
        }
        let started = desktop.now();
        if action == Action::WinE {
            desktop.mask();
        }
        attempted.then_some(Retry {
            action,
            original,
            started,
            last_slot: 0,
        })
    }

    pub fn renew(&self, desktop: &impl Desktop<P>, retry: &mut Retry) -> bool {
        let elapsed = desktop.now() - retry.started;
        if elapsed >= RETRY_LIMIT_MS {
            return false;
        }
        // KillTimer does not remove already queued ticks. Do not grant twice
        // in one interval, or catch up on missed ticks after a stall.
        let slot = elapsed / u64::from(RETRY_MS);
        if slot == retry.last_slot {
            return true;
        }
        retry.last_slot = slot;
        self.grant(desktop, retry.original, retry.started + RETRY_LIMIT_MS)
    }
}

#[cfg(test)]
pub(crate) mod fake {
    use super::*;
    use std::cell::{Cell, RefCell};

    #[derive(Debug, PartialEq)]
    pub enum Event {
        Mouse,
        Grant(u32),
        Post(u32),
        Mask,
    }

    pub struct Fake {
        pub now: Cell<u64>,
        pub front: Cell<HWND>,
        pub owner: Cell<u32>,
        pub process: Cell<u32>,
        pub exit_on_mouse: bool,
        pub mouse_delay: u64,
        pub delivered: bool,
        pub events: RefCell<Vec<Event>>,
    }

    pub fn setup() -> (Target<u32>, Fake) {
        let target = Target {
            hwnd: HWND(1 as _),
            pid: 7,
            process: 10,
        };
        let desktop = Fake {
            now: Cell::new(100),
            front: Cell::new(HWND(2 as _)),
            owner: Cell::new(7),
            process: Cell::new(10),
            exit_on_mouse: false,
            mouse_delay: 0,
            delivered: true,
            events: RefCell::default(),
        };
        (target, desktop)
    }

    impl Desktop<u32> for Fake {
        fn now(&self) -> u64 {
            self.now.get()
        }
        fn foreground(&self) -> HWND {
            self.front.get()
        }
        fn pid(&self, hwnd: HWND) -> u32 {
            match hwnd.0 as usize {
                1 => self.owner.get(),
                4 => 7,
                _ => 8,
            }
        }
        fn running(&self, process: &u32) -> bool {
            *process == self.process.get()
        }
        fn mouse(&self) {
            self.events.borrow_mut().push(Event::Mouse);
            self.now.set(self.now.get() + self.mouse_delay);
            if self.exit_on_mouse {
                self.process.set(11);
            }
        }
        fn grant(&self, pid: u32) {
            self.events.borrow_mut().push(Event::Grant(pid));
        }
        fn post(&self, hwnd: HWND, msg: u32) -> bool {
            assert_eq!(
                hwnd,
                HWND(if msg == crate::window::WM_WIN_E { 9 } else { 1 } as _)
            );
            self.events.borrow_mut().push(Event::Post(msg));
            self.delivered
        }
        fn mask(&self) {
            self.events.borrow_mut().push(Event::Mask);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fake::{setup, Event};
    use super::*;

    #[test]
    fn heartbeat_only_posts_and_does_not_reopen_a_live_process() {
        let (target, desktop) = setup();
        let mut cached = Some(target);
        for _ in 0..2 {
            assert!(!refresh(&mut cached, &desktop, || panic!("reopened")));
            assert!(cached.as_ref().unwrap().post(&desktop, CHANNEL.heartbeat));
            assert_eq!(desktop.events.take(), [Event::Post(CHANNEL.heartbeat)]);
        }
        desktop.process.set(11);
        assert!(refresh(&mut cached, &desktop, || None));
        assert!(cached.is_none());
    }

    #[test]
    fn one_notice_per_gesture_and_mask_only_on_delivered_win_e() {
        for action in [Action::Ctrl, Action::WinE] {
            for delivered in [true, false] {
                let (target, mut desktop) = setup();
                desktop.delivered = delivered;
                let retry = target.notify(&desktop, action, desktop.foreground());
                assert_eq!(retry.is_some(), delivered);
                let mut expected = vec![
                    Event::Mouse,
                    Event::Grant(7),
                    Event::Post(CHANNEL.message(action)),
                ];
                if delivered && action == Action::WinE {
                    expected.push(Event::Mask);
                }
                assert_eq!(desktop.events.take(), expected);
                if let Some(mut retry) = retry {
                    desktop.now.set(150);
                    assert!(target.renew(&desktop, &mut retry));
                    assert_eq!(desktop.events.take(), [Event::Mouse, Event::Grant(7)]);
                }
            }
        }
    }

    #[test]
    fn reused_hwnd_or_pid_cannot_receive_the_old_grant() {
        for (owner, process) in [(8, 10), (7, 11), (0, 10)] {
            let (target, desktop) = setup();
            desktop.owner.set(owner);
            desktop.process.set(process);
            assert!(target
                .notify(&desktop, Action::WinE, desktop.foreground())
                .is_none());
            assert!(desktop.events.take().is_empty());
        }
        let (target, mut desktop) = setup();
        desktop.exit_on_mouse = true;
        assert!(target
            .notify(&desktop, Action::Ctrl, desktop.foreground())
            .is_none());
        assert_eq!(desktop.events.take(), [Event::Mouse]);
    }

    #[test]
    fn only_the_original_foreground_can_renew_before_half_a_second() {
        for (front, process, owner, elapsed) in [
            (3, 10, 7, 50), // another window in the same foreground process
            (4, 10, 7, 50), // OrielFolder
            (0, 10, 7, 50),
            (2, 11, 7, 50),
            (2, 10, 9, 50),
            (2, 10, 7, 500),
        ] {
            let (target, desktop) = setup();
            let mut retry = target
                .notify(&desktop, Action::Ctrl, desktop.foreground())
                .unwrap();
            desktop.events.take();
            desktop.front.set(HWND(front as _));
            desktop.process.set(process);
            desktop.owner.set(owner);
            desktop.now.set(100 + elapsed);
            assert!(!target.renew(&desktop, &mut retry));
            assert!(desktop.events.take().is_empty());
        }
    }

    #[test]
    fn slow_input_cannot_grant_after_the_deadline() {
        let (target, mut desktop) = setup();
        let mut retry = target
            .notify(&desktop, Action::Ctrl, desktop.foreground())
            .unwrap();
        desktop.events.take();
        desktop.now.set(550);
        desktop.mouse_delay = 50;
        assert!(!target.renew(&desktop, &mut retry));
        assert_eq!(desktop.events.take(), [Event::Mouse]);
    }

    #[test]
    fn renewal_is_limited_to_once_per_fifty_ms() {
        let (target, desktop) = setup();
        let mut retry = target
            .notify(&desktop, Action::Ctrl, desktop.foreground())
            .unwrap();
        desktop.events.take();
        for elapsed in 0..500 {
            desktop.now.set(100 + elapsed);
            assert!(target.renew(&desktop, &mut retry));
            if elapsed > 0 && elapsed % 50 == 0 {
                assert_eq!(desktop.events.take(), [Event::Mouse, Event::Grant(7)]);
            } else {
                assert!(desktop.events.take().is_empty());
            }
        }
        desktop.now.set(600);
        assert!(!target.renew(&desktop, &mut retry));
        assert!(desktop.events.take().is_empty());
    }

    #[test]
    fn already_foreground_or_changed_before_dispatch_never_starts_a_retry() {
        for front in [3, 4] {
            let (target, desktop) = setup();
            desktop.front.set(HWND(front as _));
            let original = if front == 4 { 4 } else { 2 };
            assert!(target
                .notify(&desktop, Action::Ctrl, HWND(original as _))
                .is_none());
            assert_eq!(
                desktop.events.take(),
                [Event::Post(CHANNEL.message(Action::Ctrl))]
            );
        }
    }

    #[test]
    fn only_the_same_user_session_and_channel_can_receive() {
        let us = Owner {
            sid: vec![1],
            session: 7,
        };
        let other = Owner {
            sid: vec![2],
            session: 7,
        };
        let remote = Owner {
            sid: vec![1],
            session: 8,
        };
        let dev = r"D:\Dev\OrielFolderDev.exe";
        let release = r"D:\Apps\OrielFolder.exe";
        let (image, wrong_channel) = if cfg!(feature = "release") {
            (release, dev)
        } else {
            (dev, release)
        };
        assert!(us.accepts(&us, image, false));
        assert!(!us.accepts(&other, image, false));
        assert!(!us.accepts(&remote, image, false));
        assert!(!us.accepts(&us, image, true));
        assert!(!us.accepts(&us, r"D:\Dev\OtherOrielFolderDev.exe", false));
        assert!(!us.accepts(&us, wrong_channel, false));
    }
}
