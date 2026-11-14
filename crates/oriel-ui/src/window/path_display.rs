use super::*;
pub(super) fn sync_path_display() {
    let snapshot = with_app(|a| {
        let text: Vec<_> = a
            .pane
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
            a.pane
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
                        &a.pane.navigation.current,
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
            // SAFETY: own live child HWND, NUL-terminated buffer, no APP borrow.
            if let Err(e) = unsafe { SetWindowTextW(hwnd, PCWSTR(text.as_ptr())) } {
                error(&diag, &format!("path display: {e}"));
            }
        }
    }
}
