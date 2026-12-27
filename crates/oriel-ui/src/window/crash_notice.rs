//! M9.9 WM_APP+91: wParam=0 drains owned notices/folder actions; 1 is the
//! watchdog ping. No HWND timer and no work before the primary first_frame.
use super::*;
use crate::pane::toast::{ToastAction, ToastButton};
use oriel_core::{
    catalogue::Key,
    crash_session::{self, Notice, Reason},
};
use std::{path::PathBuf, time::Instant};
use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};

pub(super) const WM_CRASH_NOTICE: u32 = WM_APP + 91;
pub(super) enum Message {
    Notice(Notice),
    UpdateChanged,
    Open {
        path: PathBuf,
        target: &'static str,
        started: Instant,
    },
}

/// The existing post-first-frame retention worker calls this first. Serializing
/// the check and retention prevents an old previous log/dump disappearing mid-check.
pub(super) fn check(no: registry::WindowNo, shared: hub::Shared) {
    let started = Instant::now();
    let result = crash_session::inspect_previous(&shared.paths, shared.log.path(), live_pid);
    let mut diag = Diagnostics::new(shared.log, shared.perf, shared.clock);
    let unclean = result.as_ref().is_ok_and(|notice| notice.is_some());
    diag.event(
        "crash_check",
        &[
            (
                "ms",
                &format!("{:.3}", started.elapsed().as_secs_f64() * 1000.),
            ),
            ("unclean", &unclean.to_string()),
        ],
    );
    match result {
        Ok(Some(notice)) => {
            hub::crash_message(no, Message::Notice(notice));
        }
        Ok(None) => {}
        Err(e) => {
            let _ = diag.log.warn(&format!("previous session check: {e}"));
        }
    }
}

fn live_pid(pid: u32) -> bool {
    // SAFETY: query-only process handle, closed once. An inaccessible process is
    // conservatively live; ERROR_INVALID_PARAMETER means the PID does not exist.
    unsafe {
        match OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            Ok(process) => {
                let live = WaitForSingleObject(process, 0) != WAIT_OBJECT_0;
                let _ = CloseHandle(process);
                live
            }
            Err(e) => e.code() != windows::core::HRESULT::from_win32(ERROR_INVALID_PARAMETER.0),
        }
    }
}

pub(super) fn receive(hwnd: HWND, _wp: WPARAM) {
    let handled = with_app(|a| {
        if !a.first_frame || a.closing {
            return;
        }
        for message in hub::take_crash_messages(a.no) {
            match message {
                Message::UpdateChanged => updater::sync_toast(a),
                Message::Notice(notice) => {
                    let folder = if notice.dump.is_some() {
                        a.paths.dumps()
                    } else {
                        a.paths.logs()
                    };
                    let key = if notice.reason == Reason::Dump {
                        Key::Crash_PreviousUncleanDumps
                    } else {
                        Key::Crash_PreviousUncleanLogs
                    };
                    let text = language::strings().t(key);
                    a.with_pane(|p, ctx| {
                        p.toast(
                            ctx,
                            text,
                            crate::pane::toast::ToastKind::Info,
                            Some(Duration::from_secs(10)),
                        );
                        p.w.ops.toast.action = Some(ToastAction::OpenFolder(folder));
                    });
                    let log = notice.log.to_string_lossy();
                    let dump = notice.dump.as_ref().map(|p| p.to_string_lossy());
                    let mut fields = vec![("reason", notice.reason.name()), ("log", log.as_ref())];
                    if let Some(dump) = &dump {
                        fields.push(("dump", dump.as_ref()));
                    }
                    record(&a.diag, "crash_notice", &fields);
                }
                Message::Open {
                    path,
                    target,
                    started,
                } => {
                    if hub::deliver(a.no, hub::Forward::Folder(path)) {
                        record(
                            &a.diag,
                            "advanced_open",
                            &[
                                ("target", target),
                                (
                                    "ms",
                                    &format!("{:.3}", started.elapsed().as_secs_f64() * 1000.),
                                ),
                            ],
                        );
                    }
                }
            }
        }
    })
    .is_some();
    if !handled {
        let _ = platform::post(hwnd, WM_CRASH_NOTICE);
    }
}

/// Folder creation is worker-only; the owner inbox opens a new tab, as labels:// does.
pub(super) fn open_folder(owner: registry::WindowNo, path: PathBuf, target: &'static str) {
    let started = Instant::now();
    if let Err(e) = std::thread::Builder::new()
        .name("oriel-open-diagnostics".into())
        .spawn(move || match std::fs::create_dir_all(&path) {
            Ok(()) => {
                hub::crash_message(
                    owner,
                    Message::Open {
                        path,
                        target,
                        started,
                    },
                );
            }
            Err(e) => hub::hub_event(
                "advanced_open_error",
                &[("target", target), ("error", &e.to_string())],
            ),
        })
    {
        hub::hub_event(
            "advanced_open_error",
            &[("target", target), ("error", &e.to_string())],
        );
    }
}

pub(super) fn toast_pointer(hwnd: HWND, msg: u32, lp: LPARAM) -> bool {
    let mut action = None;
    let used = with_app(|a| {
        let scale = a.g.dpi().max(96.) / 96.;
        let p = screen_point(lp);
        let toast = &mut a.win.services.ops.toast;
        let hit = toast.action_hit([p.x as f32 / scale, p.y as f32 / scale], Instant::now());
        if msg == WM_LBUTTONDOWN && hit.is_some() {
            toast.action_pressed = hit;
            return true;
        }
        if msg == WM_LBUTTONUP {
            if let Some(pressed) = toast.action_pressed.take() {
                if hit == Some(pressed) {
                    action = take_action(a).map(|pair| (pair, pressed));
                }
                return true;
            }
        }
        false
    })
    .unwrap_or(false);
    if used {
        // SAFETY: capture transitions run after releasing the App borrow.
        unsafe {
            if msg == WM_LBUTTONDOWN {
                SetCapture(hwnd);
            } else {
                let _ = ReleaseCapture();
            }
        }
        invalidate(hwnd);
    }
    if let Some(((owner, action), button)) = action {
        run_action(hwnd, owner, action, button);
    }
    used
}

pub(super) fn activate_toast(button: ToastButton) {
    let action = with_app(|a| {
        if button == ToastButton::Close
            && !matches!(
                a.win.services.ops.toast.action,
                Some(ToastAction::Update(_))
            )
        {
            return None;
        }
        let action = take_action(a)?;
        changed(a, true);
        Some((a.hwnd, action))
    })
    .flatten();
    if let Some((hwnd, (owner, action))) = action {
        run_action(hwnd, owner, action, button);
    }
}

/// The toast has done its work, so it goes away.
fn take_action(a: &mut App) -> Option<(registry::WindowNo, ToastAction)> {
    let toast = &mut a.win.services.ops.toast;
    let action = toast.action.clone()?;
    if matches!(action, ToastAction::Update(_)) {
        toast.set_update(None);
    } else {
        toast.clear();
    }
    if matches!(
        uia::chrome::focused(),
        Some((uia::chrome::Surface::Toast, ..))
    ) {
        uia::chrome::clear_focus();
    }
    Some((a.no, action))
}

fn run_action(hwnd: HWND, owner: registry::WindowNo, action: ToastAction, button: ToastButton) {
    match action {
        ToastAction::Update(notice) => {
            updater::activate_notice(hwnd, notice, button == ToastButton::Close)
        }
        ToastAction::OpenFolder(path) => open_folder(owner, path, "crash_notice"),
        ToastAction::ChangeSearchShortcut => search_window::notice::open_setting(hwnd),
    }
}

#[cfg(not(feature = "release"))]
pub(super) fn test_hook(a: &mut App, op: &str) -> bool {
    if op == "crash:simulate-unclean" {
        a.diag.borrow().log.mark_unclean();
        record(&a.diag, "crash_simulate_unclean", &[("armed", "true")]);
        return true;
    }
    if op == "crash:open" {
        if let Some((owner, action)) = take_action(a) {
            run_action(a.hwnd, owner, action, ToastButton::Action);
        }
        return true;
    }
    false
}
