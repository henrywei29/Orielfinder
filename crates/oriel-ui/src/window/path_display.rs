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
        a.publish_folder();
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
            a.folder_text,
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
    if let Some((main, folder_text, text, title, diag)) = snapshot {
        for (hwnd, text) in [(main, &title), (folder_text, &text)] {
            if hwnd.is_invalid() {
                continue;
            }
            // SAFETY: own live child HWND, NUL-terminated buffer, no APP borrow.
            let result = unsafe { SetWindowTextW(hwnd, PCWSTR(text.as_ptr())) };
            if hwnd == folder_text {
                // Cache exactly what the child received. The synchronous query
                // still rechecks the active pane, including Miller and search.
                let last = result
                    .as_ref()
                    .ok()
                    .and_then(|_| String::from_utf16(&text[..text.len() - 1]).ok());
                with_app(|a| a.folder_text_last = last);
            }
            if let Err(e) = result {
                error(&diag, &format!("path display: {e}"));
            }
        }
    }
}
