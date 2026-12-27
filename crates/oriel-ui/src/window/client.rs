use super::*;

impl App {
    pub(super) fn over_progress(&self, point: POINT) -> bool {
        let scale = self.g.dpi().max(96.) / 96.;
        self.win
            .services
            .ops
            .panel
            .hit(point.x as f32 / scale, point.y as f32 / scale)
            .is_some()
    }
}

pub(super) fn wheel(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    with_app(|a| a.with_pane(|p, ctx| p.clear_rename_error(ctx)));
    rename::finish(false, false);
    let mut point = screen_point(lp);
    // SAFETY: the wheel position is a screen point and the HWND is live.
    let client_point = unsafe { windows::Win32::Graphics::Gdi::ScreenToClient(hwnd, &mut point) }
        .as_bool()
        .then_some(point);
    // SAFETY: plain key-state query on this UI thread.
    let shift_down = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
    let input = wheel_input(msg, wp.0, shift_down);
    with_app(|a| {
        let over_progress = client_point.is_some_and(|p| a.over_progress(p));
        if let Some(point) = client_point.filter(|_| !over_progress) {
            let scale = a.g.dpi().max(96.) / 96.;
            let target = a.pointer_pane(point);
            if state::routed(target, || {
                a.with_pane(|p, ctx| {
                    let used = p.s.git_bar.wheel(
                        [point.x as f32 / scale, point.y as f32 / scale],
                        input.delta as f32 / 120.,
                    );
                    ctx.changed(used);
                    used
                })
            }) {
                return;
            }
        }
        if client_point.is_some_and(|point| a.preview_wheel(point, input)) {
            return;
        }
        // The pane under the pointer scrolls (M5.7); it does not become active.
        let target = if over_progress {
            None // Shared overlay, including the gaps between floating panes.
        } else if a.ui.is_floating() && !a.win.active().menu.is_open() {
            let Some(id) = client_point.and_then(|p| a.pane_at(p.x, p.y)) else {
                return;
            };
            Some(id)
        } else {
            client_point.and_then(|p| a.pointer_pane(p))
        };
        state::routed(target, || {
            a.with_pane(|p, ctx| {
                p.hide_tooltip(ctx);
                p.wheel(ctx, input.delta, input.horizontal, input.ctrl, client_point);
            })
        })
    });
    LRESULT(0)
}
/// A wheel message as the panes see it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct WheelInput {
    /// Wheel delta, positive = up / left (tilt deltas are negated: tilt right
    /// = positive `WM_MOUSEHWHEEL` = scroll right, like a vertical notch down).
    pub delta: i16,
    /// Tilt wheel / touchpad sideways swipe, or Shift + vertical wheel.
    pub horizontal: bool,
    /// Native horizontal wheel message rather than Shift + vertical wheel.
    pub tilt: bool,
    pub ctrl: bool,
}

/// Decodes `WM_MOUSEWHEEL` / `WM_MOUSEHWHEEL` as Windows delivers them: the
/// signed delta in the high word of `wParam` (possibly sign-extended on x64),
/// `MK_SHIFT` (0x4) / `MK_CONTROL` (0x8) in the low word. `shift_down` is the
/// keyboard state, for drivers that synthesize wheel messages without MK flags.
pub(super) fn wheel_input(msg: u32, wp: usize, shift_down: bool) -> WheelInput {
    let delta = ((wp >> 16) as u16) as i16;
    let tilt = msg == WM_MOUSEHWHEEL;
    WheelInput {
        delta: if tilt { delta.saturating_neg() } else { delta },
        horizontal: tilt || wp & 0x0004 != 0 || shift_down,
        tilt,
        ctrl: wp & 0x0008 != 0,
    }
}
pub(super) fn mouse_move(hwnd: HWND, lp: LPARAM) -> LRESULT {
    let point = screen_point(lp);
    let (track, width) = with_app(|a| {
        // Hover goes to the pane under the pointer; a captured drag stays with
        // the active pane, where its press started (M5.7).
        let target = if a.ui.is_floating() && a.win.active().menu.is_open() {
            None
        } else {
            a.pointer_pane(point)
        };
        a.hover_pane(target);
        state::routed(target, || {
            a.with_pane(|p, ctx| {
                let track = p.mouse_move(ctx, point);
                (track, p.s.views.miller.take_outer_resize())
            })
        })
    })
    .unwrap_or_default();
    if let Some(width) = width {
        if let Err(e) = placement::resize_miller_window(hwnd, width) {
            with_app(|a| error(&a.diag, &format!("Miller window resize: {e}")));
        }
    }
    // Past the drag threshold: SHDoDragDrop outside the App borrow (M4.6).
    drag::start_if_requested(hwnd);
    if track {
        // SAFETY: client-only tracking, independent of default NC tracking.
        let tracked = unsafe {
            TrackMouseEvent(&mut TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            })
        };
        if let Err(e) = tracked {
            with_app(|a| {
                a.win.active_pane().tracking_failed();
                error(&a.diag, &format!("TrackMouseEvent: {e}"));
            });
        }
    }
    LRESULT(0)
}
/// Resize cursor over Miller grips and Details header dividers.
pub(super) fn miller_cursor(hwnd: HWND, lp: LPARAM) -> bool {
    use crate::views::ViewMode::{Details, MillerColumns};
    if lp.0 as u16 != HTCLIENT as u16
        || !with_app(|a| a.tool.is_none() && !a.win.active().menu.is_open()).unwrap_or(false)
    {
        return false;
    }
    let mut p = POINT::default();
    // SAFETY: read-only cursor position; the point output lives through both calls.
    if unsafe { GetCursorPos(&mut p) }.is_err()
        || !unsafe { ScreenToClient(hwnd, &mut p) }.as_bool()
    {
        return false;
    }
    let grip = with_app(|a| {
        if a.over_progress(p) {
            return false;
        }
        let (x, y) = (p.x as f32, p.y as f32);
        // The pane under the cursor (M5.7), else the active one.
        let target = a.pointer_pane(p);
        if a.ui.is_floating() && target.is_none() {
            return false;
        }
        let id = target.unwrap_or_else(|| a.win.panes.active_id());
        let scale = a.g.dpi().max(96.0) / 96.0;
        let Some(pane) = a.win.panes.get_mut(id) else {
            return false;
        };
        match pane.location {
            crate::pane::special::Location::RecycleBin => {
                pane.recycle.over_divider(x / scale, y / scale)
            }
            crate::pane::special::Location::Home | crate::pane::special::Location::DiskUsage => {
                false
            }
            crate::pane::special::Location::Folder => match pane.views.mode {
                Details => pane.views.details.resize_cursor(x, y),
                MillerColumns => pane.views.miller.grip_at([x, y]).is_some(),
                _ => false,
            },
        }
    })
    .unwrap_or(false);
    if grip {
        // SAFETY: shared system cursor; no ownership transfer or pointer movement.
        if let Ok(cursor) = unsafe { LoadCursorW(None, IDC_SIZEWE) } {
            unsafe {
                SetCursor(cursor);
            }
            return true;
        }
    }
    false
}

pub(super) fn mouse_leave() -> LRESULT {
    with_app(|a| {
        if let Some(hover) = a.split.hover_pane.take() {
            a.on_pane(hover, |p, ctx| p.mouse_leave(ctx));
        }
        a.with_pane(|p, ctx| p.mouse_leave(ctx))
    });
    LRESULT(0)
}
pub(super) fn pointer_down(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    rename::finish(false, false);
    let point = screen_point(lp);
    // A second-press notification outside the list keeps default processing.
    let decision = with_app(|a| {
        a.blur_preview();
        // A press anywhere in a pane (blank area too) activates it (M5.7).
        a.press_activates(point);
        a.with_pane(|p, ctx| {
            ctx.changed(p.s.address.clear_error());
            p.pointer_down(ctx, point, wp.0, msg == WM_LBUTTONDBLCLK)
        })
    });
    if msg == WM_LBUTTONDBLCLK && !decision.is_some_and(|v| v.is_some()) {
        return default_proc(hwnd, msg, wp, lp);
    }
    let capture = decision.flatten().unwrap_or(false);
    sync_focus(false);
    if capture {
        // SAFETY: capture may re-enter; APP borrow has been released.
        unsafe {
            let _ = SetCapture(hwnd);
        }
    }
    LRESULT(0)
}
pub(super) fn pointer_up(hwnd: HWND, lp: LPARAM) -> LRESULT {
    if tool::TOOL_THREAD.get() {
        return LRESULT(0);
    }
    let point = screen_point(lp);
    let command = with_app(|a| a.with_pane(|p, ctx| p.pointer_up(ctx, point))).flatten();
    // SAFETY: release only our capture, outside APP to permit CAPTURECHANGED.
    unsafe {
        if GetCapture() == hwnd {
            let _ = ReleaseCapture();
        }
    }
    if let Some(command) = command {
        execute_toolbar(command);
    }
    LRESULT(0)
}
/// Right button up in the client (handled here so one action never opens two
/// menus): the Details header overlay, an app menu (native popup, shown outside the
/// App borrow), the Shell menu (Shift), else default handling.
pub(super) fn right_up(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let started = std::time::Instant::now();
    let point = screen_point(lp);
    if with_app(|a| a.ui.multi_divider_hit(point.x, point.y).is_some()).unwrap_or(false) {
        return LRESULT(0);
    }
    // MK_SHIFT in the message's own key state.
    let shift = wp.0 & 0x0004 != 0;
    // A right click in another pane commits an open rename like a blur, then
    // activates that pane (its menu acts on it, M5.7).
    if with_app(|a| {
        a.ui.has_headers() && a.pane_at(point.x, point.y) != Some(a.win.panes.active_id())
    })
    .unwrap_or(false)
    {
        rename::finish(false, false);
    }
    let decision = with_app(|a| {
        a.blur_preview();
        if !a.ui.is_floating() || a.pane_at(point.x, point.y) != Some(a.win.panes.active_id()) {
            a.press_activates(point);
        }
        a.with_pane(|p, ctx| p.right_up(ctx, point, shift))
    });
    match decision {
        Some(crate::pane::menus::RightUp::Menu(popup)) => {
            rename::finish(false, false);
            show_menu(hwnd, popup, started);
            LRESULT(0)
        }
        Some(crate::pane::menus::RightUp::Handled) => LRESULT(0),
        _ => default_proc(hwnd, msg, wp, lp),
    }
}
/// `WM_CONTEXTMENU` with `lParam == -1` (Apps key, Shift+F10) and the list focused.
pub(super) fn keyboard_menu(hwnd: HWND) -> LRESULT {
    let started = std::time::Instant::now();
    rename::finish(false, false);
    if let Some(popup) = with_app(|a| a.with_pane(|p, ctx| p.keyboard_menu(ctx))).flatten() {
        show_menu(hwnd, popup, started);
    }
    LRESULT(0)
}
pub(super) fn show_menu(
    hwnd: HWND,
    mut popup: crate::pane::menus::Popup,
    started: std::time::Instant,
) {
    use crate::pane::{
        context_menu::{with_change_icon, Cmd},
        menus::Origin,
    };
    if !popup.origin.places_with_icons().is_empty() {
        popup.nodes = with_change_icon(popup.nodes, platform::strings());
    }
    let owner = with_app(|a| {
        let pane = match &popup.origin {
            Origin::Toolbar { pane, .. } => *pane,
            _ => a.win.panes.active_id(),
        };
        (a.win.panes.active_tab().id, pane)
    });
    let (cmd, shown) = popup::track(hwnd, &popup, started);
    let crate::pane::menus::Popup {
        origin,
        point,
        kind,
        keyboard,
        ..
    } = popup;
    let mut restore_prompt = None;
    with_app(|a| {
        if let Some(shown) = shown {
            record(
                &a.diag,
                "context_menu_app",
                &[
                    ("kind", kind),
                    ("ms", &format!("{:.3}", shown.as_secs_f64() * 1000.0)),
                    ("keyboard", &keyboard.to_string()),
                    ("x", &point[0].to_string()),
                    ("y", &point[1].to_string()),
                ],
            );
        }
        if cmd == Some(Cmd::RestoreSidebarOrder) {
            restore_prompt = Some(a.restore_sidebar_order_dialog());
            return;
        }
        if cmd == Some(Cmd::ChangeIcon) {
            a.open_icon_picker(origin.places_with_icons().to_vec());
            return;
        }
        if a.network_menu(&origin, cmd.as_ref())
            || a.remote_menu(&origin, cmd.as_ref())
            || a.sidebar_menu(cmd.as_ref())
        {
            return;
        }
        if let Some((tab, pane)) = owner {
            if let Some(Cmd::Arrange(value)) = cmd {
                if a.win.panes.active_tab().id == tab {
                    a.arrange_multi(value);
                }
            } else {
                a.with_pane_id(pane, |p, ctx| p.menu_command(ctx, origin, point, cmd));
            }
        }
    });
    if let Some(texts) = restore_prompt {
        if recycle::confirm_dialog(hwnd, &texts) {
            with_app(App::restore_sidebar_order);
        }
    }
}
/// `WM_APP+36` Shell menu events / `+37` ShellNew results (an open 新建 submenu gets
/// them at once). The wakes are coalesced: when the App is busy (a nested loop
/// inside a borrow), the message is posted again so no wake is ever lost.
pub(super) fn shell_menu_events(hwnd: HWND, msg: u32) -> LRESULT {
    let handled = if msg == crate::pane::menus::WM_SHELL_MENU {
        with_app(|a| a.with_pane(|p, ctx| p.poll_shell_menus(ctx))).is_some()
    } else {
        match with_app(|a| a.with_pane(|p, ctx| p.poll_shellnew(ctx))) {
            Some(got) => {
                if got && popup::is_open() {
                    let data = with_app(|a| {
                        (
                            a.win.services.menus.new_entries(),
                            a.win.services.menus.icons.clone(),
                        )
                    });
                    if let Some((Some(entries), icons)) = data {
                        popup::update_new(hwnd, &entries, &icons);
                    }
                }
                true
            }
            None => false,
        }
    };
    if !handled {
        let _ = platform::post(hwnd, msg);
    }
    LRESULT(0)
}
pub(super) fn capture_changed() -> LRESULT {
    with_app(|a| a.with_pane(|p, ctx| p.capture_changed(ctx)));
    LRESULT(0)
}
pub(super) fn content_focused() -> bool {
    with_app(|a| a.ui.input.focused == Some(a.ui.content)).unwrap_or(false)
}
pub(super) fn edit_blur() -> LRESULT {
    if with_app(|a| a.overlay_open()).unwrap_or(false) {
        return LRESULT(0);
    }
    let session = with_app(|a| Some((a.edit.as_ref()?.hwnd, a.edit_owner?))).flatten();
    // SAFETY: same-thread query after the subclass's posted blur.
    let focused = unsafe { GetFocus() };
    if let Some((edit, owner)) = session {
        if focused != edit {
            nav_completion::edit_left();
            with_app(|a| a.with_pane_id(owner, |p, ctx| p.edit_blur(ctx, focused)));
            sync_focus(false);
        }
    }
    LRESULT(0)
}
pub(super) fn xbutton(wp: WPARAM) -> LRESULT {
    if let Some(command) = Pane::xbutton_command(wp) {
        execute(command);
    }
    LRESULT(1)
}
pub(super) fn app_command(lp: LPARAM) -> bool {
    if let Some(command) = Pane::app_command(lp) {
        execute(command);
        true
    } else {
        false
    }
}

#[cfg(test)]
mod wheel_tests {
    use super::*;

    /// `wParam` as Windows builds it: delta in the high word, MK_* flags low.
    fn wp(delta: i16, flags: u16) -> usize {
        (((delta as u16 as u32) << 16) | flags as u32) as usize
    }

    #[test]
    fn wheel_messages_decode_like_real_input() {
        // Vertical notch down / up, no modifiers.
        let down = wheel_input(WM_MOUSEWHEEL, wp(-120, 0), false);
        assert_eq!(
            down,
            WheelInput {
                delta: -120,
                horizontal: false,
                tilt: false,
                ctrl: false
            }
        );
        assert_eq!(wheel_input(WM_MOUSEWHEEL, wp(120, 0), false).delta, 120);
        // x64 may sign-extend wParam; the high word still decodes.
        let extended = 0xFFFF_FFFF_0000_0000usize | wp(-120, 0);
        assert_eq!(wheel_input(WM_MOUSEWHEEL, extended, false).delta, -120);
        // Smooth / touchpad deltas pass through unchanged.
        for d in [-15, 15, -30, 8] {
            assert_eq!(wheel_input(WM_MOUSEWHEEL, wp(d, 0), false).delta, d);
        }
        // Shift: MK_SHIFT in wParam, or only the keyboard state.
        assert!(wheel_input(WM_MOUSEWHEEL, wp(-120, 0x0004), false).horizontal);
        assert!(wheel_input(WM_MOUSEWHEEL, wp(-120, 0), true).horizontal);
        // Ctrl: MK_CONTROL.
        assert!(wheel_input(WM_MOUSEWHEEL, wp(120, 0x0008), false).ctrl);
        // Tilt right (+120) scrolls right like a notch down (-120); tilt left the opposite.
        let right = wheel_input(WM_MOUSEHWHEEL, wp(120, 0), false);
        assert_eq!((right.delta, right.horizontal), (-120, true));
        let left = wheel_input(WM_MOUSEHWHEEL, wp(-30, 0), false);
        assert_eq!((left.delta, left.horizontal), (30, true));
        // i16::MIN does not overflow when negated.
        assert_eq!(
            wheel_input(WM_MOUSEHWHEEL, wp(i16::MIN, 0), false).delta,
            i16::MAX
        );
    }
}
