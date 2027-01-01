use super::*;
use crate::{
    pane::PaneState,
    workspace::{PaneId, Workspace},
};

pub(super) fn mouse_down(msg: u32) -> bool {
    matches!(
        msg,
        WM_LBUTTONDOWN
            | WM_LBUTTONDBLCLK
            | WM_RBUTTONDOWN
            | WM_RBUTTONDBLCLK
            | WM_MBUTTONDOWN
            | WM_MBUTTONDBLCLK
            | WM_XBUTTONDOWN
            | WM_XBUTTONDBLCLK
            | WM_NCLBUTTONDOWN
            | WM_NCLBUTTONDBLCLK
            | WM_NCRBUTTONDOWN
            | WM_NCRBUTTONDBLCLK
            | WM_NCMBUTTONDOWN
            | WM_NCMBUTTONDBLCLK
            | WM_NCXBUTTONDOWN
            | WM_NCXBUTTONDBLCLK
    )
}
/// Copy HWNDs/state first; SetFocus can synchronously re-enter the window.
/// Parent mouse messages are outside the hosted EDITs. Child clicks keep their
/// normal native focus and never pass through this top-level dispatch path.
pub(super) fn release_native_edit_focus(hwnd: HWND) {
    // SAFETY: read-only current UI-thread focus query, no APP borrow.
    let focused = unsafe { GetFocus() };
    let release = with_app(|a| {
        let release = [
            a.edit.as_ref().map(|e| e.hwnd),
            a.filter_edit.as_ref().map(|e| e.hwnd),
            a.password.hwnd(),
            a.search.edit_hwnd(),
        ]
        .into_iter()
        .flatten()
        .any(|edit| edit == focused);
        a.search.release_focus();
        a.hide_search_tooltip();
        a.schedule_search_sync();
        a.win.active_mut().filter_bar.focus = None;
        // Prevent WM_SETFOCUS from re-opening the address EDIT before the
        // clicked control has had a chance to set the app's internal focus.
        if a.ui.input.focused == Some(a.ui.path) {
            let dirty = a.ui.input.focus(&a.ui.tree, Some(a.ui.content), false);
            changed(a, dirty);
        }
        release
    })
    .unwrap_or(false);
    if release {
        edit::focus(hwnd, false);
    }
}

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
            appearance_assets::metrics().address_font(),
            a.edit_owner.is_some(),
        )
    });
    if let Some((Some(mut edit), rect, dpi, diag, font, active)) = snapshot {
        if let Some(rect) = rect {
            if active {
                edit.follow_ui_font();
            }
            if let Err(e) = edit.update_line(rect, dpi, font, crate::pane::address::text_inset()) {
                error(&diag, &format!("EDIT layout/font: {e}"));
            }
        }
        with_app(|a| a.edit = Some(edit));
    }
}

pub(super) fn sync_focus(select_all: bool) {
    let snapshot = with_app(|a| {
        if a.overlay_open() {
            return None;
        }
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
            nav_completion::replacing(true);
            let result = SetWindowTextW(edit, PCWSTR(text.as_ptr()));
            nav_completion::replacing(false);
            if let Err(e) = result {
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
    if let Some(pane) = focused {
        if text.is_some() {
            nav_completion::edit_entered(pane, edit::text(edit));
        }
    } else {
        nav_completion::edit_left();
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
    execute_source(command, false);
}
pub(super) fn execute_toolbar(command: Command) {
    execute_source(command, true);
}
fn execute_source(command: Command, toolbar: bool) {
    if !matches!(command, Command::CycleRegion(_)) {
        uia::chrome::clear_focus();
    }
    if toolbar && command == Command::CopyPath {
        with_app(|a| a.with_pane(|p, ctx| p.copy_path_command(ctx, true)));
        return;
    }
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
    if let Command::Shelf(action) = command {
        with_app(|a| a.shelf_command(action));
        return;
    }
    let tab = match command {
        Command::NewTab => Some(tabs::TabRequest::NewHome),
        Command::CloseTab => Some(tabs::TabRequest::Close(None)),
        Command::CycleTab(reverse) => Some(tabs::TabRequest::Cycle(reverse)),
        Command::NewWindow => Some(tabs::TabRequest::NewWindow),
        _ => None,
    };
    if let Some(request) = tab {
        rename::finish(false, false);
        with_app(|a| a.tab_request(request));
        return;
    }
    match command {
        Command::SaveWorkspace | Command::OpenWorkspace => {
            let entry = if command == Command::SaveWorkspace {
                workspaces::Entry::Save
            } else {
                workspaces::Entry::Keyboard
            };
            if let Some(owner) = with_app(|a| a.hwnd) {
                workspaces::request(owner, entry);
            }
            return;
        }
        Command::OpenSettings(section) => {
            if let Some(hwnd) = with_app(|a| a.hwnd) {
                hub::open_settings(hwnd, section);
            }
            return;
        }
        Command::ToggleHelp => {
            help::toggle();
            return;
        }
        Command::ToggleCommandPalette => {
            palette::toggle();
            return;
        }
        Command::DownloadLink => {
            with_app(|a| a.with_pane(|p, ctx| p.download_link(ctx, String::new())));
            return;
        }
        Command::OpenSelectedTabs => {
            with_app(|a| a.with_pane(|p, ctx| p.open_selected_tabs(ctx)));
            return;
        }
        Command::FocusPath => {
            with_app(|a| a.with_pane(|p, ctx| p.leave_home_for_address(ctx)));
        }
        _ => {}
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
        Command::ToggleSidebar => {
            with_app(App::toggle_sidebar);
            return;
        }
        Command::TogglePreview => {
            with_app(|a| a.toggle_preview(a.win.panes.active_id()));
            return;
        }
        Command::ToggleSplit => {
            with_app(|a| a.toggle_split());
            return;
        }
        Command::FocusSearch => {
            search::focus();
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
            let text = with_app(|a| a.suggestion_commit(&text)).unwrap_or(text);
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

pub(super) fn native_chord(wp: WPARAM) -> KeyChord {
    // SAFETY: only reads the current thread's modifier state, never injects input.
    unsafe {
        KeyChord {
            vk: wp.0 as u16,
            ctrl: GetKeyState(VK_CONTROL.0 as i32) < 0,
            alt: GetKeyState(VK_MENU.0 as i32) < 0,
            shift: GetKeyState(VK_SHIFT.0 as i32) < 0,
        }
    }
}
/// The recorder uses the same native modifier construction and the M7.1 IME map.
pub(super) fn recording_chord(wp: WPARAM, lp: LPARAM) -> KeyChord {
    let chord = native_chord(wp);
    if chord.to_string().parse::<KeyChord>().is_ok() {
        return chord;
    }
    chord
        .ime_fallback(((lp.0 as u32 >> 16) & 255) as u8)
        .unwrap_or(chord)
}
pub(super) fn handle_key(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> bool {
    if wp.0 == VK_APPS.0 as usize {
        // VK_APPS: DefWindowProc sends WM_CONTEXTMENU (lParam == -1), the app menu.
        return uia::chrome::context();
    }
    let chord = native_chord(wp);
    #[cfg(not(feature = "release"))]
    let chord = edit::test_chord_override(hwnd, msg, wp).unwrap_or(chord);
    dispatch_chord(hwnd, chord, Some((msg, lp)))
}

pub(super) fn dispatch_chord(hwnd: HWND, chord: KeyChord, native: Option<(u32, LPARAM)>) -> bool {
    let region_trapped = with_app(|a| {
        (a.help.is_some() || a.nav_popup.popup.is_open() || a.overflow_panel().is_some())
            && a.resolve_shortcut(
                chord,
                native.map_or(0, |(_, lp)| ((lp.0 as u32 >> 16) & 255) as u8),
            )
            .is_some_and(|e| matches!(e.command, Command::CycleRegion(_)))
    })
    .unwrap_or(false);
    if region_trapped {
        return true;
    }
    if nav_completion::key(hwnd, chord) || command_bar::overflow_key(hwnd, chord) {
        with_app(|a| {
            if let Some((msg, lp)) = native {
                a.suppressed_char.key_down(
                    hwnd.0 as usize,
                    msg == WM_SYSKEYDOWN,
                    (lp.0 as u32) & 0x01FF0000, // non-colour: key scan-code/extended flags
                    chord,
                    true,
                );
            }
        });
        return true;
    }
    if help::dismiss() {
        return true;
    }
    let lp = native.map_or(LPARAM(0), |(_, lp)| lp);
    let queue_char = |a: &mut App, suppress| {
        if let Some((msg, lp)) = native {
            a.suppressed_char.key_down(
                hwnd.0 as usize,
                msg == WM_SYSKEYDOWN,
                (lp.0 as u32) & 0x01FF0000, // non-colour: key scan-code and extended-key flags
                chord,
                suppress,
            );
        }
    };
    let repeat = lp.0 & (1 << 30) != 0;
    let recording = hub::recording_shortcut();
    let scan = ((lp.0 as u32 >> 16) & 0xff) as u8;
    if palette::is_open() {
        let toggle_palette = !repeat
            && with_app(|a| {
                (!recording && !a.strip_blocked() && !workspaces::modal_open() && !popup::is_open())
                    .then(|| a.resolve_shortcut(chord, scan))
                    .flatten()
                    .is_some_and(|entry| entry.command == Command::ToggleCommandPalette)
            })
            .unwrap_or(false);
        if toggle_palette {
            with_app(|a| queue_char(a, true));
            palette::close_and_focus_main();
            return true;
        }
        let is_palette_edit = with_app(|a| a.palette.edit_hwnd() == Some(hwnd)).unwrap_or(false);
        if is_palette_edit {
            if chord.ctrl
                && !chord.alt
                && !chord.shift
                && chord.vk == u16::from(b'A')
                && edit::can_select_all(hwnd)
            {
                with_app(|a| queue_char(a, true));
                edit::select(hwnd, 0, -1);
                return true;
            }
            if native.is_none()
                && !edit::composing(hwnd)
                && !chord.ctrl
                && !chord.alt
                && matches!(chord.vk, 13 | 27 | 38 | 40)
            {
                palette::handle_key_code(usize::from(chord.vk));
                return true;
            }
            with_app(|a| queue_char(a, false));
            return false;
        }
        if !chord.ctrl && !chord.alt && matches!(chord.vk, 13 | 27 | 38 | 40) {
            palette::handle_key_code(usize::from(chord.vk));
        }
        with_app(|a| queue_char(a, true));
        return true;
    }
    if let Some(handled) = icon_picker::key(hwnd, chord) {
        with_app(|a| queue_char(a, handled));
        return handled;
    }
    if password::key(hwnd, chord) {
        with_app(|a| queue_char(a, true));
        return true;
    }
    if chord.bare(27) && with_app(|a| a.hwnd == hwnd && a.escape_sidebar()).unwrap_or(false) {
        with_app(|a| queue_char(a, true));
        sync_focus(false);
        return true;
    }
    if uia::chrome::keyboard(chord) {
        with_app(|a| queue_char(a, true));
        return true;
    }
    if with_app(|a| hwnd == a.hwnd && a.shelf_key(chord)).unwrap_or(false) {
        return true;
    }
    let from_edit = with_app(|a| hwnd != a.hwnd).unwrap_or(false);
    if from_edit && chord.shift_slash() {
        with_app(|a| queue_char(a, true));
        edit::insert_question_mark(hwnd);
        return true;
    }
    if from_edit
        && chord.ctrl
        && !chord.alt
        && !chord.shift
        && chord.vk == u16::from(b'A')
        && edit::can_select_all(hwnd)
    {
        with_app(|a| queue_char(a, true));
        edit::select(hwnd, 0, -1);
        return true;
    }
    if chord.bare(27) && with_app(|a| a.drag_escape(false)).unwrap_or(false) {
        tear::run_effects();
        return true;
    }
    #[cfg(not(feature = "release"))]
    if native.is_some() && chord.ctrl && chord.shift && matches!(chord.vk, 0x7a | 0x7b) {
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
    if native.is_some() && chord.ctrl && chord.vk == VK_F9.0 {
        with_app(|a| {
            if a.g.is_gpu() {
                a.inject_loss = true;
                changed(a, true);
                record(&a.diag, "inject_device_removed", &[]);
            }
        });
        return true;
    }
    let resolved = with_app(|a| {
        (!recording
            && !a.palette.is_open()
            && !a.strip_blocked()
            && !workspaces::modal_open()
            && !popup::is_open())
        .then(|| a.resolve_shortcut(chord, scan))
        .flatten()
    })
    .flatten();
    if let Some(handled) = tool::key(hwnd, chord, resolved) {
        return handled;
    }
    if !from_edit && rename::intercept_key(WPARAM(usize::from(chord.vk))) {
        return true;
    }
    let decision = with_app(|a| {
        if from_edit
            && crate::command::protected_in_edit(chord, resolved.map(|entry| &entry.command))
        {
            queue_char(a, false);
            return (false, None, None);
        }
        let menu_or_overlay = a.with_pane(|p, _| p.overlay_modal() || p.s.menu.is_open());
        let entry = resolved.filter(|_| !menu_or_overlay);
        if !from_edit && a.preview_key(chord, entry.map(|entry| &entry.command)) {
            queue_char(a, true);
            return (true, None, None);
        }
        let entry =
            if let Some(shortcut) = entry.filter(|entry| entry.command == Command::QuickLook) {
                if a.quick_look_key(hwnd, chord, repeat, true) {
                    if !repeat {
                        shortcuts::record_dispatch(a, shortcut, chord);
                    }
                    queue_char(a, true);
                    return (true, None, None);
                }
                None
            } else {
                entry
            };
        if !from_edit {
            if a.quick_look_key(hwnd, chord, repeat, false) {
                queue_char(a, true);
                return (true, None, None);
            }
            if entry.is_none() && a.with_pane(|p, ctx| p.browse_key(ctx, chord)) {
                queue_char(a, true);
                return (true, None, None);
            }
        }
        let address_window = a.edit.as_ref().is_some_and(|edit| edit.hwnd == hwnd);
        let local = if entry.is_none() && !menu_or_overlay && (!from_edit || address_window) {
            a.ui.command(chord).or_else(|| {
                (chord.vk == 9 && !chord.ctrl && !chord.alt).then_some(Command::Tab(chord.shift))
            })
        } else {
            None
        };
        let handled = entry.is_some() || local.is_some();
        queue_char(a, handled);
        (handled, entry, local)
    });
    let Some((handled, entry, local)) = decision else {
        return false;
    };
    if let Some(entry) = entry {
        if !(repeat
            && matches!(
                entry.command,
                Command::ToggleFullscreen
                    | Command::TogglePreview
                    | Command::ToggleSidebar
                    | Command::ToggleHelp
                    | Command::ToggleCommandPalette
                    | Command::Setting(_)
            ))
        {
            with_app(|a| shortcuts::record_dispatch(a, entry, chord));
            shortcuts::execute_entry(entry);
        }
    } else if let Some(command) = local {
        execute_toolbar(command);
    }
    handled
}

pub(super) fn suppress_char(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> bool {
    if with_app(|a| a.win.active().rename.editor.is_some()).unwrap_or(false) {
        return true;
    }
    if with_app(|a| a.win.active_mut().rename.enter.character(wp.0)).unwrap_or(false) {
        return true;
    }
    suppress_translated_char(hwnd, msg, wp, lp)
}

pub(super) fn suppress_translated_char(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> bool {
    with_app(|a| {
        a.suppressed_char.take_char(
            hwnd.0 as usize,
            msg == WM_SYSCHAR,
            (lp.0 as u32) & 0x01FF0000, // non-colour: key scan-code and extended-key flags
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
            let _ = platform::post(hwnd, appearance_assets::WM_APPEARANCE_ASSET_READY);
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
            if with_app(|a| a.tool.is_none()).unwrap_or(false) {
                setup_current_folder_query(hwnd, &diag);
            }
            // Do not activate a background/automated window just because its child is ready.
            // SAFETY: query only, on this window's UI thread.
            if unsafe { GetFocus() } == hwnd {
                sync_focus(false);
            }
        }
        Err(e) => {
            error(&diag, &format!("create EDIT: {e}"));
            // A failed path EDIT must not suppress configured appearance or
            // archive initialization for the rest of the window lifetime.
            with_app(|a| a.post_edit_startup());
        }
    }
}

#[cfg(test)]
mod path_edit_tests {
    use super::*;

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
