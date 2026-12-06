use super::*;
pub(super) fn sync_path_display() {
    if tool::TOOL_THREAD.get() {
        if let Some((hwnd, kind)) = with_app(|app| app.tool.map(|kind| (app.hwnd, kind))).flatten()
        {
            // SAFETY: own live tool HWND; no App borrow survives this call.
            let _ = unsafe { SetWindowTextW(hwnd, &HSTRING::from(kind.title())) };
        }
        return;
    }
    let snapshot = with_app(|a| {
        let text: Vec<_> = a
            .win
            .active_mut()
            .navigation
            .current
            .as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect();
        a.initial_path = text.clone();
        (
            a.hwnd,
            a.listary_text,
            text,
            a.win
                .active()
                .location
                .mode()
                .map(|mode| {
                    format!(
                        "{} - {}",
                        browse::strings().view_name(mode),
                        CURRENT.display_name
                    )
                })
                .unwrap_or_else(|| {
                    crate::details::breadcrumb::title(
                        &a.win.active_mut().navigation.current,
                        CURRENT.display_name,
                    )
                })
                .encode_utf16()
                .chain(Some(0))
                .collect::<Vec<_>>(),
            a.diag.clone(),
        )
    });
    if let Some((main, listary, text, title, diag)) = snapshot {
        for (hwnd, text) in [(main, &title), (listary, &text)] {
            if hwnd.is_invalid() {
                continue;
            }
            if hwnd == listary {
                with_app(|a| a.listary_last = None);
            }
            // SAFETY: own live child HWND, NUL-terminated buffer, no APP borrow.
            if let Err(e) = unsafe { SetWindowTextW(hwnd, PCWSTR(text.as_ptr())) } {
                error(&diag, &format!("path display: {e}"));
            }
        }
    }
}
