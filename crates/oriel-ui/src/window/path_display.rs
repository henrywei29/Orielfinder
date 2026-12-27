use super::*;
use crate::pane::PaneState;

fn window_title(pane: &PaneState) -> String {
    let strings = browse::strings();
    if pane.search.is_whole_computer() {
        let scope = pane.search.scope.label(strings);
        return format!("{scope} - {}", CURRENT.display_name);
    }
    match pane.location.mode() {
        Some(mode) => format!("{} - {}", strings.view_name(mode), CURRENT.display_name),
        None => crate::details::breadcrumb::title(&pane.navigation.current, CURRENT.display_name),
    }
}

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
        let pane = a.win.active();
        let folder = if pane.search.is_whole_computer() {
            std::ffi::OsStr::new("")
        } else {
            pane.navigation.current.as_os_str()
        };
        let text: Vec<_> = folder.encode_wide().chain(Some(0)).collect();
        let title: Vec<_> = window_title(pane).encode_utf16().chain(Some(0)).collect();
        a.initial_path = text.clone();
        (a.hwnd, a.folder_text, text, title, a.diag.clone())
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn the_title_never_shows_the_stand_in_for_a_folder() {
        crate::window::marquee_tests::with_pane(|owned, ctx| {
            assert!(window_title(&owned.s).starts_with("test - "));
            let mut pane = owned.as_pane();
            pane.search_computer(ctx, "report", Instant::now());
            let title = window_title(&owned.s);
            let scope = title.strip_suffix(&format!(" - {}", CURRENT.display_name));
            assert!(scope.is_some_and(|scope| !scope.is_empty() && !scope.contains("computer:")));
        });
    }
}
