use super::*;
pub(super) fn apply_path(path: Vec<u16>, activate: bool) {
    let edit = with_app(|a| {
        if let Some(edit) = &a.edit {
            Some(edit.hwnd)
        } else {
            a.pending_path = Some(path.clone());
            a.pending_activate = activate;
            None
        }
    })
    .flatten();
    if edit.is_some() {
        let path = String::from_utf16_lossy(&path);
        execute(Command::NavigatePath(path.clone()));
        with_app(|a| record(&a.diag, "forwarded_path_applied", &[("path", &path)]));
        if activate {
            let special = oriel_core::location::parse_address(&path).is_some();
            execute(if special {
                Command::FocusContent
            } else {
                Command::FocusPath
            });
        }
    }
}

pub(super) fn drain_forwarded(hwnd: HWND) {
    let paths = FORWARDED
        .with(|q| q.try_borrow_mut().ok().map(|mut q| std::mem::take(&mut *q)))
        .unwrap_or_default();
    for path in paths {
        // SAFETY: activation is deferred out of SendMessage and no APP borrow is held.
        unsafe {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            let _ = SetForegroundWindow(hwnd);
        }
        if !path.is_empty() {
            apply_path(path, true);
        } else {
            sync_focus(false);
        }
    }
}

pub(super) fn setup_listary(hwnd: HWND, diag: &SharedDiagnostics) {
    let mut messages = Vec::new();
    for name in CURRENT.registered_messages {
        let name = HSTRING::from(*name);
        // SAFETY: identity string lives through synchronous registration.
        let message = unsafe { RegisterWindowMessageW(&name) };
        if message == 0 {
            error(diag, &format!("register Listary: {}", Error::from_win32()));
            return;
        }
        messages.push(message);
    }
    // SAFETY: hidden zero-size child has no WS_VISIBLE/WS_TABSTOP, ID or focus;
    // parent owns its destruction. Created only after first_frame.
    match unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("STATIC"),
            w!(""),
            WS_CHILD,
            0,
            0,
            0,
            0,
            hwnd,
            HMENU::default(),
            GetModuleHandleW(None).unwrap_or_default(),
            None,
        )
    } {
        Ok(text) => {
            with_app(|a| {
                a.listary_text = text;
                a.listary_messages = messages;
                a.with_pane(|p, ctx| p.post_path_display(ctx));
            });
        }
        Err(e) => error(diag, &format!("Listary text child: {e}")),
    }
}

pub(super) fn listary_reply(msg: u32) -> Option<LRESULT> {
    let snapshot = with_app(|a| {
        a.listary_messages.contains(&msg).then(|| {
            (
                a.listary_text,
                a.win
                    .active_pane()
                    .current_path()
                    .to_string_lossy()
                    .into_owned(),
            )
        })
    })
    .flatten()?;
    let (child, path) = snapshot;
    let text: Vec<_> = ipc::normalize(&path)
        .encode_utf16()
        .chain(Some(0))
        .collect();
    // SAFETY: same-thread own hidden child; no OLE/COM, no state borrow, no focus/layout.
    Some(unsafe {
        if SetWindowTextW(child, PCWSTR(text.as_ptr())).is_ok() {
            LRESULT(child.0 as isize)
        } else {
            LRESULT(0)
        }
    })
}
