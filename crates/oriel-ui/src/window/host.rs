use super::*;
pub(super) fn update_edit_layout() {
    let snapshot = with_app(|a| {
        (
            a.edit.take(),
            a.ui.rects.get(a.ui.path),
            a.g.dpi() as u32,
            a.diag.clone(),
        )
    });
    if let Some((Some(mut edit), rect, dpi, diag)) = snapshot {
        if let Some(rect) = rect {
            if let Err(e) = edit.update(rect, dpi) {
                error(&diag, &format!("EDIT layout/font: {e}"));
            }
        }
        with_app(|a| a.edit = Some(edit));
    }
}

pub(super) fn sync_focus(select_all: bool) {
    let snapshot = with_app(|a| {
        (
            a.hwnd,
            a.edit.as_ref().map(|e| e.hwnd),
            a.ui.input.focused == Some(a.ui.path),
            a.win.active_pane().edit_path(),
            a.diag.clone(),
        )
    });
    if let Some((main, edit, path_focus, text, diag)) = snapshot {
        // SAFETY: all native visibility/text/focus calls are outside APP; they may
        // synchronously send focus and paint messages to these own live HWNDs.
        unsafe {
            if let Some(edit) = edit.filter(|_| path_focus) {
                let entering = !IsWindowVisible(edit).as_bool();
                if entering || select_all {
                    if let Err(e) = SetWindowTextW(edit, PCWSTR(text.as_ptr())) {
                        error(&diag, &format!("edit path: {e}"));
                    }
                }
                let _ = ShowWindow(edit, SW_SHOW);
                edit::focus(edit, entering || select_all);
            } else {
                let focused = GetFocus();
                if focused == main || edit == Some(focused) {
                    edit::focus(main, false);
                }
                if let Some(edit) = edit {
                    let _ = ShowWindow(edit, SW_HIDE);
                    if let Err(e) = SetWindowTextW(edit, PCWSTR(text.as_ptr())) {
                        error(&diag, &format!("restore edit path: {e}"));
                    }
                }
            }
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
        Command::ToggleSplit => {
            with_app(|a| a.toggle_split());
            return;
        }
        Command::CycleRegion(reverse) => {
            if with_app(|a| a.cycle_pane(reverse)).unwrap_or(false) {
                return;
            }
        }
        Command::PaneCopyPath => {
            with_app(|a| a.with_pane(|p, ctx| p.copy_pane_path(ctx)));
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
        let edit = with_app(|a| a.edit.as_ref().map(|e| e.hwnd)).flatten();
        if let Some(edit) = edit {
            let text = edit::text(edit);
            if with_app(|a| a.with_pane(|p, ctx| p.navigate_input(ctx, &text))).unwrap_or(false) {
                execute(Command::FocusContent);
            }
        }
        return;
    }
    let focus = matches!(
        command,
        Command::FocusPath | Command::FocusContent | Command::Tab(_) | Command::CycleRegion(_)
    );
    with_app(|a| a.with_pane(|p, ctx| p.execute(ctx, &command, focus)));
    if focus {
        sync_focus(command == Command::FocusPath);
    }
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
    let decision = with_app(|a| {
        let fullscreen =
            chord.vk == VK_F11.0 && a.ui.command(chord) == Some(Command::ToggleFullscreen);
        let handled = !fullscreen && a.with_pane(|p, ctx| p.browse_key(ctx, chord));
        let command = if handled { None } else { a.ui.command(chord) };
        a.suppressed_char.key_down(
            hwnd.0 as usize,
            msg == WM_SYSKEYDOWN,
            (lp.0 as u32) & 0x01FF0000,
            chord,
            handled || command.is_some(),
        );
        (handled, command)
    });
    let Some((handled, command)) = decision else {
        return false;
    };
    if command == Some(Command::ToggleFullscreen) && lp.0 & (1 << 30) != 0 {
        return true; // One toggle per physical F11 press.
    }
    // An EDIT (address bar, filter) keeps its own Ctrl+C / X / V / Z / Y and Delete.
    let main = with_app(|a| a.hwnd);
    if command.as_ref().is_some_and(Command::text_sensitive) && main.is_some_and(|m| m != hwnd) {
        return false;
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
