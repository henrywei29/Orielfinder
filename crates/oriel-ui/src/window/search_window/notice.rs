//! Another program already uses the shortcut, so pressing it does nothing. The user has
//! to be told, because they would only see that the window does not open.

use super::shortcut::Shortcut;
use crate::{
    controls::Page,
    pane::toast::{ToastAction, ToastKind},
    window::{
        hub::{self, Forward},
        platform::strings,
        registry::ToolKind,
        settings_window::Message,
        tray::{self, Balloon},
        with_app,
    },
};
use oriel_core::{catalogue::Key, identity::CURRENT};
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use windows::Win32::Foundation::HWND;

/// Long enough to read it and to click on it.
const SHOWN_FOR: Duration = Duration::from_secs(10);

static SAID: AtomicBool = AtomicBool::new(false);

/// Runs on the thread of the hub, which owns the icon in the tray.
pub(super) fn shortcut_is_taken(shortcut: Shortcut) {
    // The settings window says it beside the shortcut.
    if hub::tool_entry(ToolKind::Settings).is_some() || SAID.swap(true, Ordering::AcqRel) {
        return;
    }
    let strings = strings();
    let text = strings.fmt(Key::SearchWindow_ShortcutTaken, &[&shortcut.shown(strings)]);
    let shown_in_window = hub::visible_main()
        .is_some_and(|window| hub::deliver(window, Forward::ShortcutTaken(text.clone())));
    if !shown_in_window {
        tray::show_balloon(Balloon::SearchShortcutTaken, CURRENT.display_name, &text);
    }
}

/// In the main window that got the message.
pub(in crate::window) fn show_toast(text: String) {
    with_app(|app| {
        app.with_pane(|pane, context| {
            pane.toast(context, text, ToastKind::Info, Some(SHOWN_FOR));
            pane.w.ops.toast.action = Some(ToastAction::ChangeSearchShortcut);
        })
    });
}

/// The page with everything about this window.
pub(in crate::window) const SETTINGS_PAGE: Page = Page::Search;

/// After a click on the notice.
pub(in crate::window) fn open_setting(opener: HWND) {
    hub::open_settings(opener, Some(SETTINGS_PAGE));
    hub::settings_message(Message::ShowSearchShortcut);
}
