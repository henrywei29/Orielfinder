//! Recycle Bin confirmations (M3.7): the pane posts `WM_RECYCLE_CONFIRM` with a
//! serial; the modal dialog runs here, outside the App borrow, then the pane gets
//! (serial, confirmed). Default button = Cancel (04 § 还原、永久删除、清空).
use super::*;
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows::Win32::UI::Controls::{
    TASKDIALOGCONFIG, TASKDIALOGCONFIG_0, TASKDIALOG_BUTTON, TDCBF_CANCEL_BUTTON,
    TDF_ALLOW_DIALOG_CANCELLATION, TDF_POSITION_RELATIVE_TO_WINDOW, TD_WARNING_ICON,
};

/// The primary (destructive) button's id.
const PRIMARY: i32 = 100;

pub(super) const WM_BIN_CHANGED: u32 = WM_APP + 121;
const STARTED: usize = 0;
const EMPTIED: usize = 1;
const FAILED: usize = 2;

pub(crate) fn defer_close(
    job: Option<&mut crate::pane::recycle_view::Emptying>,
    reason: usize,
) -> bool {
    let Some(job) = job else { return false };
    if job.close != Some(CLOSE_FORCED) {
        job.close = Some(reason);
    }
    true
}

impl App {
    pub(super) fn poll_recycle(&mut self, wp: WPARAM) {
        let result = match self.with_wake(wp, |p, ctx| p.poll_recycle(ctx)) {
            Some(result) => result,
            None => {
                let services = &mut self.win.services;
                if let Some(check) = services
                    .empty_check
                    .as_ref()
                    .filter(|c| c.pane.wparam() == wp.0)
                {
                    if let Some(complete) = check.poll_closed_pane() {
                        services.empty_check = None;
                        self.with_pane(|p, ctx| p.empty_notice(ctx, (!complete).then_some(-1)));
                    }
                    return;
                }
                services
                    .emptying
                    .as_ref()
                    .filter(|job| job.pane.wparam() == wp.0)
                    .and_then(|job| job.poll_closed_pane())
            }
        };
        let Some(result) = result else { return };
        let Some(mut job) = self.win.services.emptying.take() else {
            return;
        };
        let close = job.close;
        record(
            &self.diag,
            "recycle_empty",
            &[
                ("items_before", &job.before.len().to_string()),
                ("ms", &format!("{:.3}", job.elapsed().as_secs_f64() * 1000.)),
            ],
        );
        let verify = result.is_ok() && close.is_none();
        self.win.services.empty_check = verify.then(|| job.verify());
        drop(job);

        let error = match result {
            Ok(()) => None,
            Err(oriel_shell::BinError::Failed(code) | oriel_shell::BinError::Unavailable(code)) => {
                Some(code)
            }
            Err(_) => Some(-1),
        };
        self.each_pane(|p, ctx| p.refresh_after_empty(ctx, error.is_none()));
        self.with_pane(|p, ctx| {
            p.sync_panel();
            if verify {
                p.schedule_feedback(ctx);
                ctx.changed(true);
            } else {
                p.empty_notice(ctx, error);
            }
        });
        hub::bin_changed(self.hwnd, if error.is_none() { EMPTIED } else { FAILED });
        if let Some(reason) = close {
            let _ = platform::post_with(self.hwnd, WM_CLOSE, reason);
        } else {
            self.request_sidebar_totals();
        }
    }

    pub(super) fn other_window_bin_changed(&mut self, change: usize) {
        if change == STARTED {
            self.sync_toolbar_state();
            return;
        }
        self.win.services.empty_check = None;
        self.each_pane(|p, ctx| p.refresh_after_empty(ctx, change == EMPTIED));
        self.request_sidebar_totals();
    }
}

pub(super) fn confirm(hwnd: HWND, wp: WPARAM) -> LRESULT {
    let serial = wp.0 as u64;
    let pending = with_app(|a| {
        if a.win.active_mut().bin.dialog_open {
            return None;
        }
        let texts = a
            .win
            .active_mut()
            .bin
            .confirm
            .as_ref()
            .filter(|c| c.serial == serial)?
            .texts
            .clone();
        a.win.active_mut().bin.dialog_open = true;
        Some(texts)
    })
    .flatten();
    let Some(texts) = pending else {
        return LRESULT(0);
    };
    let ok = confirm_dialog(hwnd, &texts);
    with_app(|a| {
        let was_emptying = a.win.services.emptying.is_some();
        a.with_pane(|p, ctx| p.bin_confirmed(ctx, serial, ok));
        if !was_emptying && a.win.services.emptying.is_some() {
            hub::bin_changed(hwnd, STARTED);
        }
    });
    LRESULT(0)
}

/// File delete confirmation (M4.3, `WM_APP+32`): same task dialog, default 取消.
pub(super) fn confirm_delete(hwnd: HWND, wp: WPARAM) -> LRESULT {
    let serial = wp.0 as u64;
    let pending = with_app(|a| {
        if a.win.services.edit.dialog_open {
            return None;
        }
        let confirm = a
            .win
            .services
            .edit
            .confirm
            .as_ref()
            .filter(|c| c.serial == serial)?;
        let pane = confirm.search.is_none().then_some(confirm.target.pane);
        let texts = confirm.texts.clone();
        a.win.services.edit.dialog_open = true;
        Some((texts, pane))
    })
    .flatten();
    let Some((texts, pane)) = pending else {
        return LRESULT(0);
    };
    let Some(pane) = pane else {
        confirm_search_retry(hwnd, serial, &texts);
        return LRESULT(0);
    };
    // Delete from Quick Look (M6.5): the dialog belongs to the Quick Look window.
    let owner = with_app(|a| a.quick_look_owner()).flatten().unwrap_or(hwnd);
    let ok = confirm_dialog(owner, &texts);
    // The captured pane decides (M5.1); a pane closed meanwhile drops the delete.
    with_app(|a| {
        if a.with_pane_id(pane, |p, ctx| p.delete_confirmed(ctx, serial, ok))
            .is_none()
        {
            a.win.services.edit.take_confirm(hwnd, serial);
        }
    });
    LRESULT(0)
}

fn confirm_search_retry(hwnd: HWND, serial: u64, texts: &[String; 5]) {
    // The main window may be in the tray. Never restore or activate it for a retry.
    let ok = match search_window::visible_window() {
        Some(owner) => confirm_dialog(owner, texts),
        None => message_box(HWND::default(), texts),
    };
    with_app(|a| {
        let pending = a.win.services.edit.take_confirm(hwnd, serial)?;
        let request = pending.search?;
        if ok {
            a.with_pane(|p, ctx| p.delete_from_search(ctx, request));
        }
        Some(())
    });
}

pub(super) fn confirm_dialog(owner: HWND, texts: &[String; 5]) -> bool {
    task_dialog(owner, texts).unwrap_or_else(|| message_box(owner, texts))
}

fn dialog_body(instruction: &str, content: &str) -> String {
    if content.is_empty() {
        instruction.to_owned()
    } else {
        format!("{instruction}\n\n{content}")
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

type TaskDialogIndirect = unsafe extern "system" fn(
    *const TASKDIALOGCONFIG,
    *mut i32,
    *mut i32,
    *mut windows::Win32::Foundation::BOOL,
) -> windows::core::HRESULT;

/// `TaskDialogIndirect` exists only in comctl32 v6 (the app manifest selects it);
/// resolved at run time so unmanifested test binaries still load. None = unavailable.
fn task_dialog(owner: HWND, texts: &[String; 5]) -> Option<bool> {
    let [title, instruction, content, primary, _cancel] = texts.each_ref().map(|t| wide(t));
    // SAFETY: the module handle is owned by the process; the exported symbol has
    // exactly this documented signature; every string and the button array live on
    // this stack frame through the synchronous modal call.
    unsafe {
        let module = GetModuleHandleW(w!("comctl32.dll"))
            .or_else(|_| LoadLibraryW(w!("comctl32.dll")))
            .ok()?;
        let proc = GetProcAddress(module, s!("TaskDialogIndirect"))?;
        let call: TaskDialogIndirect = std::mem::transmute(proc);
        let buttons = [TASKDIALOG_BUTTON {
            nButtonID: PRIMARY,
            pszButtonText: PCWSTR(primary.as_ptr()),
        }];
        let config = TASKDIALOGCONFIG {
            cbSize: std::mem::size_of::<TASKDIALOGCONFIG>() as u32,
            hwndParent: owner,
            dwFlags: TDF_POSITION_RELATIVE_TO_WINDOW | TDF_ALLOW_DIALOG_CANCELLATION,
            dwCommonButtons: TDCBF_CANCEL_BUTTON,
            pszWindowTitle: PCWSTR(title.as_ptr()),
            Anonymous1: TASKDIALOGCONFIG_0 {
                pszMainIcon: TD_WARNING_ICON,
            },
            pszMainInstruction: PCWSTR(instruction.as_ptr()),
            pszContent: if texts[2].is_empty() {
                PCWSTR::null()
            } else {
                PCWSTR(content.as_ptr())
            },
            cButtons: buttons.len() as u32,
            pButtons: buttons.as_ptr(),
            nDefaultButton: IDCANCEL.0,
            ..Default::default()
        };
        let mut pressed = 0;
        if call(
            &config,
            &mut pressed,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
        .is_err()
        {
            return None;
        }
        Some(pressed == PRIMARY)
    }
}

fn message_box(owner: HWND, texts: &[String; 5]) -> bool {
    let mut flags = MB_OKCANCEL | MB_ICONWARNING | MB_DEFBUTTON2;
    if owner.is_invalid() {
        flags |= MB_SETFOREGROUND | MB_TOPMOST;
    }
    let title = wide(&texts[0]);
    let body = wide(&dialog_body(&texts[1], &texts[2]));
    // SAFETY: synchronous modal call; both strings outlive it.
    let answer =
        unsafe { MessageBoxW(owner, PCWSTR(body.as_ptr()), PCWSTR(title.as_ptr()), flags) };
    answer == IDOK
}

#[cfg(test)]
mod tests {
    use super::dialog_body;

    #[test]
    fn single_paragraph_dialog_body_has_no_trailing_blank_lines() {
        assert_eq!(dialog_body("Only one sentence.", ""), "Only one sentence.");
        assert_eq!(dialog_body("Heading?", "Details."), "Heading?\n\nDetails.");
    }
}
