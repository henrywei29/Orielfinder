use super::*;
use crate::{
    pane::PaneState,
    workspace::{PaneId, Workspace},
};

fn path_to_reload(
    owner: &mut Option<PaneId>,
    focused: Option<PaneId>,
    select_all: bool,
) -> Option<PaneId> {
    let previous = std::mem::replace(owner, focused);
    if previous != focused || select_all {
        focused.or(previous)
    } else {
        None
    }
}

fn path_submit_target(owner: Option<PaneId>, workspace: &Workspace) -> Option<PaneId> {
    owner.filter(|&id| state::slot_in(workspace, id).is_some())
}

pub(super) fn update_edit_layout() {
    let snapshot = with_app(|a| {
        (
            a.edit.take(),
            a.ui.rects.get(a.ui.path),
            a.g.dpi() as u32,
            a.diag.clone(),
            if a.ui.current().multi.is_some() {
                crate::demo::MULTI_PATH_FONT_DIP
            } else {
                crate::demo::EDIT_FONT_DIP
            },
        )
    });
    if let Some((Some(mut edit), rect, dpi, diag, font)) = snapshot {
        if let Some(rect) = rect {
            if let Err(e) = edit.update_sized(rect, dpi, font) {
                error(&diag, &format!("EDIT layout/font: {e}"));
            }
        }
        with_app(|a| a.edit = Some(edit));
    }
}

pub(super) fn sync_focus(select_all: bool) {
    let snapshot = with_app(|a| {
        let edit = a.edit.as_ref()?.hwnd;
        let focused = (a.ui.input.focused == Some(a.ui.path)).then(|| a.win.panes.active_id());
        let previous = a.edit_owner;
        let reload = path_to_reload(&mut a.edit_owner, focused, select_all);
        let text = reload.map(|id| {
            a.win
                .panes
                .get(id)
                .map_or_else(|| vec![0], PaneState::edit_path)
        });
        Some((a.hwnd, edit, previous, focused, text, a.diag.clone()))
    })
    .flatten();
    let Some((main, edit, previous, focused, text, diag)) = snapshot else {
        return;
    };

    if previous.is_some() && previous != focused {
        edit::cancel_composition(edit);
    }
    if focused.is_some() && previous != focused {
        update_edit_layout();
    }
    // SAFETY: all native visibility/text/focus calls are outside APP; they may
    // synchronously send focus and paint messages to these own live HWNDs.
    unsafe {
        if focused.is_none() {
            if GetFocus() == edit {
                edit::focus(main, false);
            }
            let _ = ShowWindow(edit, SW_HIDE);
        }
        if let Some(text) = &text {
            if let Err(e) = SetWindowTextW(edit, PCWSTR(text.as_ptr())) {
                error(&diag, &format!("edit path: {e}"));
                if focused.is_some() {
                    execute(Command::FocusContent);
                }
                return;
            }
        }
        if focused.is_some() {
            let _ = ShowWindow(edit, SW_SHOW);
            edit::focus(edit, text.is_some());
        }
    }
}

pub(super) fn set_active(active: bool) {
    let release = with_app(|a| {
        let release = !active && a.win.active_pane().marquee_pending();
        a.with_pane(|p, ctx| p.set_active(ctx, active));
        release.then_some(a.hwnd)
    })
    .flatten();
    if let Some(hwnd) = release {
        // SAFETY: release only this window's marquee capture, outside APP so
        // WM_CAPTURECHANGED may re-enter and finalize native input state.
        unsafe {
            if GetCapture() == hwnd {
                let _ = ReleaseCapture();
            }
        }
    }
}

pub(super) fn edit_focus(mouse: bool) {
    with_app(|a| {
        let keyboard = !mouse && a.ui.input.keyboard_cues;
        let dirty = a.ui.input.focus(&a.ui.tree, Some(a.ui.path), keyboard)
            || (!a.ui.input.active && keyboard);
        a.ui.input.active = true;
        changed(a, dirty);
    });
}

pub(super) fn execute(command: Command) {
    use crate::command_bar::BarHit;
    if matches!(
        command,
        Command::FocusPath | Command::FocusContent | Command::Tab(_) | Command::CycleRegion(_)
    ) {
        with_app(|a| a.blur_preview());
    }
    if let Some(hwnd) = with_app(|a| a.tool.map(|_| a.hwnd)).flatten() {
        match command {
            Command::Back => post_close(hwnd),
            Command::Refresh => {
                with_app(|a| a.with_pane(|p, ctx| p.reload_action_log(ctx)));
            }
            _ => {}
        }
        return;
    }
    let dropdown = match command {
        Command::ViewMenu => Some(BarHit::ViewDropdown),
        Command::NewMenu => Some(BarHit::NewDropdown),
        Command::SortMenu => Some(BarHit::SortDropdown),
        _ => None,
    };
    if let Some(hit) = dropdown {
        if let Some(hwnd) = with_app(|a| a.hwnd) {
            command_bar::activate(hwnd, hit, true);
        }
        return;
    }
    if command != Command::Rename {
        rename::finish(false, false);
    }
    if command == Command::ToggleFullscreen {
        if let Some(hwnd) = with_app(|a| a.hwnd) {
            fullscreen::toggle_fullscreen(hwnd);
        }
        return;
    }
    // Classic split (M5.7): toggle, F6 / Shift+F6 between panes, pane headers.
    match command {
        Command::TogglePreview => {
            with_app(|a| a.toggle_preview(a.win.panes.active_id()));
            return;
        }
        Command::ToggleSplit => {
            with_app(|a| a.toggle_split());
            return;
        }
        Command::CycleRegion(reverse) => {
            if with_app(|a| a.cycle_pane(reverse)).unwrap_or(false) {
                sync_focus(false);
                return;
            }
        }
        Command::PaneCopyPath => {
            with_app(|a| a.with_pane(|p, ctx| p.copy_pane_path(ctx)));
            return;
        }
        Command::ClosePane => {
            with_app(|a| a.close_multi_pane(a.win.panes.active_id()));
            return;
        }
        Command::PaneSortMenu | Command::PaneViewMenu => {
            let started = std::time::Instant::now();
            let sort = command == Command::PaneSortMenu;
            let popup = with_app(|a| {
                let keyboard = a.ui.input.keyboard_cues;
                let hwnd = a.hwnd;
                a.with_pane(|p, ctx| p.header_popup(ctx, sort, keyboard))
                    .map(|popup| (hwnd, popup))
            })
            .flatten();
            if let Some((hwnd, popup)) = popup {
                client::show_menu(hwnd, popup, started);
            }
            return;
        }
        _ => {}
    }
    if command == Command::Rename {
        let main = with_app(|a| a.hwnd);
        // SAFETY: read-only focus query; F2 never renames from another EDIT/menu.
        if main.is_none_or(|h| unsafe { GetFocus() } != h) {
            return;
        }
    }
    if command == Command::SubmitPath {
        let session = with_app(|a| {
            let owner = path_submit_target(a.edit_owner, &a.win.panes.active_tab().workspace)?;
            Some((a.edit.as_ref()?.hwnd, owner))
        })
        .flatten();
        if let Some((edit, owner)) = session {
            let text = edit::text(edit);
            let submitted = with_app(|a| {
                a.with_pane_id(owner, |p, ctx| {
                    if !p.submit_path(ctx, &text) {
                        return false;
                    }
                    p.execute(ctx, &Command::FocusContent, true);
                    true
                })
            })
            .flatten()
            .unwrap_or(false);
            if submitted {
                sync_focus(false);
            }
        }
        return;
    }
    let focus = matches!(
        command,
        Command::FocusPath | Command::FocusContent | Command::Tab(_) | Command::CycleRegion(_)
    );
    with_app(|a| {
        a.with_pane(|p, ctx| {
            if command == Command::FocusPath {
                ctx.changed(p.s.address.clear_error());
            }
            p.execute(ctx, &command, focus);
        })
    });
    if focus {
        sync_focus(command == Command::FocusPath);
    }
}

fn key_dispatch(
    from_edit: bool,
    handled: bool,
    command: Option<Command>,
) -> (bool, Option<Command>) {
    // The native EDIT implements clipboard shortcuts on the translated character.
    let command = command.filter(|command| !(from_edit && command.text_sensitive()));
    (handled || command.is_some(), command)
}

pub(super) fn handle_key(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> bool {
    if wp.0 == VK_PROCESSKEY.0 as usize || wp.0 == VK_APPS.0 as usize {
        // VK_APPS: DefWindowProc sends WM_CONTEXTMENU (lParam == -1), the app menu.
        return false;
    }
    // SAFETY: only reads the current thread's modifier state, never injects input.
    let chord = unsafe {
        KeyChord {
            vk: wp.0 as u16,
            ctrl: GetKeyState(VK_CONTROL.0 as i32) < 0,
            alt: GetKeyState(VK_MENU.0 as i32) < 0,
            shift: GetKeyState(VK_SHIFT.0 as i32) < 0,
        }
    };
    #[cfg(not(feature = "release"))]
    let chord = edit::test_chord_override(hwnd, msg, wp).unwrap_or(chord);
    if let Some(handled) = tool::key(hwnd, chord) {
        return handled;
    }
    if tab_strip::key(hwnd, chord) {
        return true;
    }
    if rename::intercept_key(wp) {
        return true;
    }
    #[cfg(not(feature = "release"))]
    if chord.ctrl && chord.shift && matches!(chord.vk, 0x7a | 0x7b) {
        // SAFETY: defer intentional crash until outside the input callback/EDIT subclass.
        unsafe {
            let _ = PostMessageW(
                crash_target(hwnd),
                WM_CRASH,
                WPARAM(usize::from(chord.vk == 0x7b)),
                LPARAM(0),
            );
        }
        return true;
    }
    #[cfg(not(feature = "release"))]
    if chord.ctrl && chord.vk == VK_F9.0 {
        with_app(|a| {
            if a.g.is_gpu() {
                a.inject_loss = true;
                changed(a, true);
                record(&a.diag, "inject_device_removed", &[]);
            }
        });
        return true;
    }
    let queue_char = |a: &mut App, suppress| {
        a.suppressed_char.key_down(
            hwnd.0 as usize,
            msg == WM_SYSKEYDOWN,
            (lp.0 as u32) & 0x01FF0000,
            chord,
            suppress,
        );
    };
    // Use explicit select-all like the other single-line editors.
    if chord.vk == b'A' as u16
        && chord.ctrl
        && !chord.alt
        && !chord.shift
        && with_app(|a| a.edit.as_ref().is_some_and(|edit| edit.hwnd == hwnd)).unwrap_or(false)
        && edit::can_select_all(hwnd)
    {
        with_app(|a| queue_char(a, true));
        edit::select(hwnd, 0, -1);
        return true;
    }
    let decision = with_app(|a| {
        if a.quick_look_key(hwnd, chord, lp.0 & (1 << 30) != 0) {
            queue_char(a, true);
            return (true, None);
        }
        if hwnd == a.hwnd && a.preview_key(chord) {
            queue_char(a, true);
            return (true, None);
        }
        let fullscreen =
            chord.vk == VK_F11.0 && a.ui.command(chord) == Some(Command::ToggleFullscreen);
        let handled = !fullscreen && a.with_pane(|p, ctx| p.browse_key(ctx, chord));
        let command = if handled { None } else { a.ui.command(chord) };
        let (suppress, command) = key_dispatch(hwnd != a.hwnd, handled, command);
        queue_char(a, suppress);
        (handled, command)
    });
    let Some((handled, command)) = decision else {
        return false;
    };
    if matches!(
        command,
        Some(Command::ToggleFullscreen | Command::TogglePreview)
    ) && lp.0 & (1 << 30) != 0
    {
        return true; // One toggle per physical press.
    }
    if let Some(command) = command {
        execute(command);
        true
    } else {
        handled
    }
}

pub(super) fn suppress_char(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> bool {
    if with_app(|a| a.win.active().rename.editor.is_some()).unwrap_or(false) {
        return true;
    }
    if with_app(|a| a.win.active_mut().rename.enter.character(wp.0)).unwrap_or(false) {
        return true;
    }
    with_app(|a| {
        a.suppressed_char.take_char(
            hwnd.0 as usize,
            msg == WM_SYSCHAR,
            (lp.0 as u32) & 0x01FF0000,
            wp.0,
        )
    })
    .unwrap_or(false)
}

#[cfg(not(feature = "release"))]
pub(super) fn crash_target(hwnd: HWND) -> HWND {
    // SAFETY: key dispatch provides our live main or EDIT HWND; query only,
    // so both paths post the intentional crash to the main wndproc.
    unsafe { GetAncestor(hwnd, GA_ROOT) }
}

pub(super) fn create_edit() {
    let snapshot = with_app(|a| {
        if a.edit.is_some() || a.closing {
            return None;
        }
        Some((
            a.hwnd,
            a.ui.rects.get(a.ui.path)?,
            a.g.dpi() as u32,
            a.initial_path.clone(),
            a.diag.clone(),
        ))
    })
    .flatten();
    let Some((hwnd, rect, dpi, text, diag)) = snapshot else {
        return;
    };
    match edit::EditHost::create(hwnd, rect, dpi, &text) {
        Ok(edit) => {
            with_app(|a| a.edit = Some(edit));
            record(&diag, "edit_ready", &[]);
            let initial = with_app(|a| {
                a.pending_path
                    .take()
                    .map(|p| (p, std::mem::take(&mut a.pending_activate)))
            })
            .flatten();
            if let Some((path, activate)) = initial {
                apply_path(path, activate);
            }
            // The primary consumed its startup arguments: replay the requests
            // queued by the hub meanwhile, in order (activation queue).
            if with_app(|a| a.primary).unwrap_or(false) {
                hub::mark_ready();
            }
            setup_listary(hwnd, &diag);
            // Do not activate a background/automated window just because its child is ready.
            // SAFETY: query only, on this window's UI thread.
            if unsafe { GetFocus() } == hwnd {
                sync_focus(false);
            }
        }
        Err(e) => error(&diag, &format!("create EDIT: {e}")),
    }
}

#[cfg(test)]
mod path_edit_tests {
    use super::*;

    #[test]
    fn text_shortcuts_route_both_messages_to_the_same_owner() {
        let ui = crate::demo::Demo::new((1200, 800), 96);
        for (shortcut, character, command) in [
            ("Ctrl+C", 0x03, Command::Copy),
            ("Ctrl+V", 0x16, Command::Paste),
            ("Ctrl+X", 0x18, Command::Cut),
            ("Ctrl+Z", 0x1a, Command::Undo),
            ("Ctrl+Y", 0x19, Command::Redo),
        ] {
            let chord = shortcut.parse().unwrap();
            assert_eq!(ui.command(chord), Some(command.clone()));
            for from_edit in [true, false] {
                let (suppress, dispatched) = key_dispatch(from_edit, false, ui.command(chord));
                assert_eq!(dispatched, (!from_edit).then_some(command.clone()));
                let mut pending = input::CharSuppression::default();
                pending.key_down(1, false, 0, chord, suppress);
                assert_eq!(
                    pending.take_char(1, false, 0, character),
                    !from_edit,
                    "{shortcut}, from_edit={from_edit}"
                );
            }
        }
    }

    #[test]
    fn non_text_edit_shortcuts_keep_existing_routes() {
        let ui = crate::demo::Demo::new((1200, 800), 96);
        for (shortcut, expected, char_suppressed) in [
            ("F6", Command::CycleRegion(false), false),
            ("Ctrl+Shift+E", Command::ToggleSplit, true),
        ] {
            let chord = shortcut.parse().unwrap();
            let (suppress, command) = key_dispatch(true, false, ui.command(chord));
            assert_eq!(command, Some(expected));
            let mut pending = input::CharSuppression::default();
            pending.key_down(1, false, 0, chord, suppress);
            assert_eq!(pending.take_char(1, false, 0, 5), char_suppressed);
        }
        assert_eq!(key_dispatch(true, true, None), (true, None));
        assert_eq!(key_dispatch(true, false, None), (false, None));
        let delete = ui.command("Delete".parse().unwrap());
        assert_eq!(delete, Some(Command::Delete));
        assert_eq!(key_dispatch(true, false, delete), (false, None));
        let backspace = ui.command("Backspace".parse().unwrap());
        assert_eq!(backspace, None);
    }

    #[test]
    fn moving_a_visible_edit_reloads_the_new_panes_path() {
        let a = PaneId(1);
        let b = PaneId(2);
        let mut owner = None;
        assert_eq!(path_to_reload(&mut owner, Some(a), false), Some(a));
        assert_eq!(path_to_reload(&mut owner, Some(b), false), Some(b));
        assert_eq!(owner, Some(b));
    }

    #[test]
    fn same_pane_keeps_draft_until_explicit_reentry_or_blur() {
        let pane = PaneId(2);
        let mut owner = Some(pane);
        assert_eq!(path_to_reload(&mut owner, Some(pane), false), None);
        assert_eq!(path_to_reload(&mut owner, Some(pane), true), Some(pane));
        assert_eq!(path_to_reload(&mut owner, None, false), Some(pane));
        assert_eq!(owner, None);
        assert_eq!(path_to_reload(&mut owner, None, false), None);
        assert_eq!(path_to_reload(&mut owner, Some(pane), false), Some(pane));
    }

    #[test]
    fn submit_uses_the_edit_owner_and_ignores_owners_from_other_tabs() {
        let left = PaneId(1);
        let right = PaneId(2);
        let mut owner = Some(left);
        let split = Workspace::Classic {
            left,
            right,
            ratio: 0.5,
            active: crate::workspace::Side::Right,
        };
        assert_eq!(path_submit_target(owner, &split), Some(left));
        assert_eq!(path_submit_target(owner, &Workspace::Single(right)), None);
        assert_eq!(path_to_reload(&mut owner, Some(right), false), Some(right));
        assert_eq!(
            path_submit_target(owner, &Workspace::Single(right)),
            Some(right)
        );
        path_to_reload(&mut owner, None, false);
        assert_eq!(path_submit_target(owner, &Workspace::Single(right)), None);
    }
}
