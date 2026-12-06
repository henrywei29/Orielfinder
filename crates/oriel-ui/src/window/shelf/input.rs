use super::*;
use crate::pane::{
    context_menu::{Check, Cmd, Node},
    menus::{Origin, Popup},
};
use paint::{HEADER, ROW};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Hit {
    Badge,
    AutoCollapse,
    Clear,
    Close,
    Row(usize),
    Pin(usize),
    Remove(usize),
    Move,
    Copy,
    Margin,
    Scroll,
    Background,
}
impl Hit {
    pub(super) fn row(self) -> Option<usize> {
        match self {
            Self::Row(i) | Self::Pin(i) | Self::Remove(i) => Some(i),
            _ => None,
        }
    }
    pub(super) fn tooltip(self, items: &[ShelfItem], auto_collapse: bool) -> Option<Label> {
        Some(match self {
            Self::AutoCollapse => {
                if auto_collapse {
                    Label::KeepOpen
                } else {
                    Label::AutoCollapse
                }
            }
            Self::Clear => Label::Clear,
            Self::Close => Label::Close,
            Self::Remove(_) => Label::Remove,
            Self::Pin(i) => {
                if items.get(i)?.is_pinned {
                    Label::Unpin
                } else {
                    Label::Pin
                }
            }
            _ => return None,
        })
    }
}
fn inside(r: [f32; 4], p: [f32; 2]) -> bool {
    crate::command_bar::contains(r, p[0], p[1])
}
impl ShelfState {
    pub(super) fn hit(&self, p: [f32; 2]) -> Option<Hit> {
        if self.mode == Mode::Hidden || self.width <= 0. || !inside(self.rect, p) {
            return None;
        }
        if self.mode == Mode::Collapsed {
            return Some(Hit::Badge);
        }
        let [l, t, _, b] = self.rect;
        let [x, y] = p;
        let x = x - l;
        Some(if y < t + HEADER {
            if x >= 236. {
                Hit::Close
            } else if x >= 206. {
                Hit::Clear
            } else if x >= 176. {
                Hit::AutoCollapse
            } else {
                Hit::Background
            }
        } else if y >= self.list_rect()[3] {
            if y < b - 38. {
                Hit::Move
            } else {
                Hit::Copy
            }
        } else if self.scroll_thumb().is_some() && x >= 263. {
            Hit::Scroll
        } else {
            let i = ((y - self.list_rect()[1] + self.scroll) / ROW).floor() as usize;
            if i >= self.items.len() || x < 6. {
                Hit::Margin
            } else if x >= 234. {
                Hit::Remove(i)
            } else if x >= 208. {
                Hit::Pin(i)
            } else {
                Hit::Row(i)
            }
        })
    }
}
impl App {
    fn shelf_dip(&self, p: [f32; 2]) -> [f32; 2] {
        p.map(|v| v * 96. / self.g.dpi())
    }
    pub(in crate::window) fn over_shelf(&self, p: [f32; 2]) -> bool {
        self.shelf_allowed() && self.shelf.hit(self.shelf_dip(p)).is_some()
    }
    pub(in crate::window) fn shelf_drag_hover(&mut self, on_panel: bool, on_pane: bool) {
        if !self.shelf_allowed() {
            return;
        }
        let was = self.shelf.drag_over || self.shelf.pane_drag;
        let active = on_panel || on_pane;
        if (on_panel, on_pane) == (self.shelf.drag_over, self.shelf.pane_drag) {
            return;
        }
        self.shelf.drag_over = on_panel;
        self.shelf.pane_drag = on_pane;
        if active {
            self.shelf.timer(self.hwnd, LEAVE, 1, false);
            self.set_shelf_mode(Mode::Full, true);
        } else if was {
            self.shelf.timer(self.hwnd, LEAVE, 1, true);
        }
        changed(self, true);
    }
    fn shelf_full_rect(&self) -> [f32; 4] {
        let scale = self.g.dpi() / 96.;
        let right = self.geometry.width as f32 / scale;
        [
            right - Mode::Full.width(),
            self.bar_layout().viewport[3],
            right,
            self.geometry.height as f32 / scale,
        ]
    }
    pub(super) fn shelf_cursor_inside_full(&self) -> bool {
        let mut pt = POINT::default();
        // SAFETY: current window's client coordinate conversion using a stack point.
        unsafe {
            if GetCursorPos(&mut pt).is_err() || !ScreenToClient(self.hwnd, &mut pt).as_bool() {
                return false;
            }
        }
        inside(
            self.shelf_full_rect(),
            self.shelf_dip([pt.x as f32, pt.y as f32]),
        )
    }
    fn shelf_cursor_inside(&self) -> bool {
        let mut pt = POINT::default();
        // SAFETY: current window's client coordinate conversion using a stack point.
        unsafe {
            if GetCursorPos(&mut pt).is_err() || !ScreenToClient(self.hwnd, &mut pt).as_bool() {
                return true;
            }
        }
        let rect = if self.shelf.mode == Mode::Full {
            self.shelf_full_rect()
        } else {
            self.shelf.rect
        };
        inside(rect, self.shelf_dip([pt.x as f32, pt.y as f32]))
    }
    fn shelf_timer(&mut self, id: usize) {
        if !self.shelf.active_timers[id - ANIM] {
            return;
        }
        match id {
            ANIM => {
                self.shelf.tick(Instant::now());
                self.shelf.frame_pending = true;
                self.shelf
                    .timer(self.hwnd, ANIM, 16, self.shelf.animation.is_some());
                if self.shelf.mode == Mode::Hidden && self.shelf.animation.is_none() {
                    self.shelf.stop(self.hwnd)
                }
                changed(self, true);
            }
            POLL => {
                if self
                    .shelf
                    .auto_collapse(self.settings.shelf_auto_collapse())
                    && self.shelf.entered
                    && !self.shelf_cursor_inside()
                {
                    self.set_shelf_mode(Mode::Collapsed, true);
                }
            }
            LEAVE => {
                self.shelf.timer(self.hwnd, LEAVE, 1, false);
                let allow = self
                    .shelf
                    .auto_collapse(self.settings.shelf_auto_collapse());
                if self.shelf.items.is_empty() && !self.shelf.manual && !self.shelf_cursor_inside()
                {
                    self.set_shelf_mode(Mode::Hidden, true)
                } else if allow && !self.shelf_cursor_inside() {
                    self.set_shelf_mode(Mode::Collapsed, true)
                } else {
                    self.shelf.timer(self.hwnd, POLL, 50, allow);
                }
            }
            _ => {}
        }
    }
    pub(in crate::window) fn shelf_key(&mut self, key: KeyChord) -> bool {
        if !self.shelf.focus
            || !self.shelf_allowed()
            || self.shelf.mode != Mode::Full
            || self.strip_blocked()
            || self.help.is_some()
        {
            return false;
        }
        match (key.vk, key.ctrl, key.shift, key.alt) {
            (65, true, false, false) => {
                self.shelf.selected = self.shelf.items.iter().map(|v| v.id.clone()).collect()
            }
            (46, false, false, false) => {
                self.shelf.delete_selection();
                self.shelf_mutated();
            }
            _ => return false,
        }
        changed(self, true);
        true
    }
    pub(super) fn shelf_row_action(&mut self, id: &str, cmd: Cmd) {
        let Some(i) = self.shelf.items.iter().position(|v| v.id == id) else {
            return;
        };
        let item = &self.shelf.items[i];
        let path = item.path.clone();
        let name = item.name.clone();
        match cmd {
            Cmd::Open => {
                self.validate_shelf(AfterValidation::Open(id.to_owned()));
            }
            Cmd::OpenContainingFolder => {
                if let Some(parent) = path.parent() {
                    self.with_pane(|p, ctx| p.navigate_input(ctx, &parent.to_string_lossy()));
                    self.select_when_listed(self.win.panes.active_id(), parent.to_owned(), &name);
                    self.with_pane(|p, ctx| p.apply_pending_select(ctx));
                }
            }
            Cmd::Favorite(pin) => self.shelf.items[i].is_pinned = pin,
            Cmd::Delete => {
                self.shelf.items.remove(i);
                self.shelf_mutated();
            }
            _ => {}
        }
        changed(self, true);
    }
    pub(super) fn shelf_menu(&self, i: usize, p: POINT) -> Option<Popup> {
        let item = self.shelf.items.get(i)?;
        let s = self.win.active().model.strings;
        let nodes = [
            (Cmd::Open, Label::Open),
            (Cmd::OpenContainingFolder, Label::Source),
            (
                Cmd::Favorite(!item.is_pinned),
                if item.is_pinned {
                    Label::Unpin
                } else {
                    Label::Pin
                },
            ),
            (Cmd::Delete, Label::Remove),
        ]
        .into_iter()
        .map(|(cmd, label)| Node::Item {
            cmd,
            label: s.shelf(label).into(),
            key: None,
            shortcut: None,
            glyph: None,
            icon: None,
            enabled: true,
            check: Check::None,
        })
        .collect();
        Some(Popup {
            nodes,
            point: [p.x, p.y],
            origin: Origin::Toolbar {
                pane: self.win.panes.active_id(),
                folder: None,
            },
            kind: "shelf",
            keyboard: false,
            lang: s.lang(),
            icons: vec![],
        })
    }
}

enum After {
    None,
    Capture,
    Release,
    Menu(String, Popup),
    Drag(Vec<(String, PathBuf)>),
}
fn pointer(a: &mut App, msg: u32, wp: WPARAM, pt: POINT) -> Option<After> {
    if !a.shelf_allowed() || a.help.is_some() || a.strip_blocked() {
        return None;
    }
    let p = a.shelf_dip([pt.x as f32, pt.y as f32]);
    if a.win
        .services
        .ops
        .panel
        .rect()
        .is_some_and(|rect| inside(rect, p))
        && a.shelf.press.is_none()
        && a.shelf.marquee.is_none()
    {
        return None;
    }
    let hit = a.shelf.hit(p);
    let allow_collapse = a.shelf.auto_collapse(a.settings.shelf_auto_collapse());
    let full_rect = a.shelf_full_rect();
    if msg == WM_CAPTURECHANGED {
        let s = &mut a.shelf;
        s.press = None;
        s.marquee = None;
        s.scroll_drag = None;
        return None;
    }
    if msg == WM_MOUSELEAVE {
        if a.shelf.hover.take().is_some() {
            changed(a, true)
        }
        if allow_collapse && a.shelf.entered && !a.shelf_cursor_inside() {
            a.set_shelf_mode(Mode::Collapsed, true);
        }
        return None;
    }
    if msg == WM_LBUTTONUP {
        let s = &mut a.shelf;
        let pressed = s.press.take();
        if let Some((_, id, true)) = &pressed {
            if let Some(i) = s.items.iter().position(|v| &v.id == id) {
                s.click(i, false, false)
            }
        }
        let own = pressed.is_some() | s.marquee.take().is_some() | s.scroll_drag.take().is_some();
        if own {
            changed(a, true);
            return Some(After::Release);
        }
    }
    if msg == WM_MOUSEMOVE {
        let s = &mut a.shelf;
        if let Some((start, id, _)) = &s.press {
            if (start[0] - p[0]).abs().max((start[1] - p[1]).abs()) >= 4. {
                let id = id.clone();
                s.press = None;
                if !s.selected.contains(&id) {
                    s.selected.clear();
                    s.selected.insert(id);
                }
                let paths = s
                    .items
                    .iter()
                    .filter(|v| s.selected.contains(&v.id))
                    .map(|v| (v.id.clone(), v.path.clone()))
                    .collect();
                return Some(After::Drag(paths));
            }
        }
        if let Some(offset) = s.scroll_drag {
            if let Some(thumb) = s.scroll_thumb() {
                let [_, t, _, b] = s.list_rect();
                let travel = (b - t - (thumb[3] - thumb[1])).max(1.);
                s.scroll = ((p[1] - offset - t) / travel).clamp(0., 1.) * s.max_scroll();
                changed(a, true);
            }
            return Some(After::None);
        }
        if let Some((start, _)) = s.marquee {
            let y = s.list_rect()[1] - s.scroll;
            s.selected = s
                .items
                .iter()
                .enumerate()
                .filter(|(i, _)| {
                    let top = y + *i as f32 * ROW;
                    p[1].max(start[1]) >= top
                        && p[1].min(start[1]) < top + ROW
                        && p[0].max(start[0]) >= s.rect[0] + 6.
                })
                .map(|(_, v)| v.id.clone())
                .collect();
            s.marquee = Some((start, p));
            changed(a, true);
            return Some(After::None);
        }
        if s.mode == Mode::Full {
            if inside(full_rect, p) {
                s.entered = true;
            } else if allow_collapse && s.entered {
                a.set_shelf_mode(Mode::Collapsed, true);
                return None;
            }
        }
        let s = &mut a.shelf;
        if s.hover != hit {
            s.hover = hit;
            changed(a, true)
        }
    }
    if hit.is_none() && matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN) {
        a.shelf.focus = false;
        if allow_collapse {
            a.set_shelf_mode(Mode::Collapsed, true);
        }
    }
    let hit = hit?;
    match msg {
        WM_MOUSEMOVE => {
            if hit == Hit::Badge && !a.shelf.cooling(Instant::now()) {
                a.set_shelf_mode(Mode::Full, true)
            }
        }
        WM_MOUSEWHEEL => {
            let s = &mut a.shelf;
            let ticks = ((wp.0 >> 16) as i16) as f32 / 120.;
            s.scroll = (s.scroll - ticks * ROW * 3.).clamp(0., s.max_scroll());
            changed(a, true);
        }
        WM_RBUTTONUP => {
            if let Some(i) = hit.row() {
                let s = &mut a.shelf;
                if !s.selected.contains(&s.items[i].id) {
                    s.click(i, false, false)
                }
                s.menu = true;
                let id = s.items[i].id.clone();
                return Some(After::Menu(id, a.shelf_menu(i, pt)?));
            }
        }
        WM_LBUTTONDBLCLK if hit.row().is_some() => {
            let id = a.shelf.items[hit.row()?].id.clone();
            a.shelf_row_action(&id, Cmd::Open);
        }
        WM_LBUTTONDOWN => {
            a.shelf.focus = true;
            match hit {
                Hit::Badge => a.set_shelf_mode(Mode::Full, true),
                Hit::AutoCollapse => {
                    a.set_shelf_auto_collapse(!a.settings.shelf_auto_collapse());
                }
                Hit::Clear => a.shelf_command(ShelfAction::Clear),
                Hit::Close => a.close_shelf(),
                Hit::Move => a.shelf_command(ShelfAction::MoveHere),
                Hit::Copy => a.shelf_command(ShelfAction::CopyHere),
                Hit::Row(i) => {
                    let s = &mut a.shelf;
                    let id = s.items[i].id.clone();
                    let ctrl = wp.0 & 8 != 0;
                    let shift = wp.0 & 4 != 0;
                    if ctrl || shift || !s.selected.contains(&id) {
                        s.click(i, ctrl, shift);
                    }
                    s.press = Some((p, id, !ctrl && !shift));
                    changed(a, true);
                    return Some(After::Capture);
                }
                Hit::Pin(i) => {
                    a.shelf.items[i].is_pinned = !a.shelf.items[i].is_pinned;
                    changed(a, true);
                }
                Hit::Remove(i) => {
                    a.shelf.items.remove(i);
                    a.shelf_mutated();
                }
                Hit::Margin => {
                    let s = &mut a.shelf;
                    s.marquee = Some((p, p));
                    s.selected.clear();
                    changed(a, true);
                    return Some(After::Capture);
                }
                Hit::Scroll => {
                    let s = &mut a.shelf;
                    if let Some(thumb) = s.scroll_thumb() {
                        s.scroll_drag = Some(if inside(thumb, p) {
                            p[1] - thumb[1]
                        } else {
                            (thumb[3] - thumb[1]) * 0.5
                        });
                        return Some(After::Capture);
                    }
                }
                Hit::Background => {}
            }
        }
        _ => {}
    }
    Some(After::None)
}
pub(in crate::window) fn message(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> bool {
    match msg {
        WM_SHELF_CHANGED => {
            if with_app(|a| a.shelf_settings(wp.0)).is_none() {
                let _ = platform::post_with(hwnd, msg, wp.0);
            }
            true
        }
        WM_READY => {
            if with_app(App::shelf_ready).is_none() {
                let _ = platform::post(hwnd, msg);
            }
            true
        }
        WM_TIMER if (ANIM..=LEAVE).contains(&wp.0) => {
            with_app(|a| a.shelf_timer(wp.0));
            true
        }
        WM_MOUSEMOVE | WM_MOUSELEAVE | WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP
        | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_MOUSEWHEEL | WM_CAPTURECHANGED => {
            let mut pt = screen_point(lp);
            // SAFETY: wheel coordinates are screen pixels; conversion writes a stack point.
            if msg == WM_MOUSEWHEEL {
                unsafe {
                    let _ = ScreenToClient(hwnd, &mut pt);
                }
            }
            let Some(after) = with_app(|a| pointer(a, msg, wp, pt)).flatten() else {
                return false;
            };
            match after {
                After::None => {}
                // SAFETY: mouse capture is owned by the current UI thread. Outside App borrow.
                After::Capture => unsafe {
                    let _ = SetCapture(hwnd);
                },
                After::Release => unsafe {
                    if GetCapture() == hwnd {
                        let _ = ReleaseCapture();
                    }
                },
                After::Menu(id, popup) => {
                    let (cmd, _) = popup::track(hwnd, &popup, Instant::now());
                    with_app(|a| {
                        a.shelf.menu = false;
                        if let Some(cmd) = cmd {
                            a.shelf_row_action(&id, cmd)
                        }
                    });
                }
                After::Drag(rows) => {
                    // SAFETY: release this window's capture before the modal OLE loop.
                    unsafe {
                        if GetCapture() == hwnd {
                            let _ = ReleaseCapture();
                        }
                    }
                    let paths = rows.iter().map(|(_, p)| p.clone()).collect::<Vec<_>>();
                    let result = oriel_shell::dragdrop::drag_shelf(hwnd.0 as isize, &paths);
                    with_app(|a| {
                        if result.is_ok_and(|e| e == oriel_shell::clipboard::DROPEFFECT_MOVE) {
                            a.shelf.items.retain(|i| {
                                i.is_pinned
                                    || !rows.iter().any(|(id, p)| id == &i.id && p == &i.path)
                            });
                            a.shelf_mutated();
                        }
                        if a.shelf.auto_collapse(a.settings.shelf_auto_collapse())
                            && !a.shelf_cursor_inside()
                        {
                            a.set_shelf_mode(Mode::Collapsed, true);
                        }
                    });
                }
            }
            true
        }
        _ => false,
    }
}
