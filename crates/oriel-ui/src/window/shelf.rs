//! Per-main-window Shelf. Workers return owned results; only the window thread edits items.
use super::*;
use crate::{command::ShelfAction, strings::shelf::Label, workspace::PaneId};
use oriel_core::{
    settings::{
        KEY_ANIMATIONS_ENABLED, KEY_ANIMATIONS_ENABLED_LEGACY, KEY_SHELF_AUTO_COLLAPSE,
        KEY_SHELF_ENABLED, KEY_SHELF_ITEMS_JSON, KEY_SHELF_SAVE_ENABLED,
    },
    shelf::{self as model, ShelfItem},
};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    time::Instant,
};

mod input;
mod paint;
#[cfg(not(feature = "release"))]
mod test_hook;
#[cfg(test)]
mod tests;
pub(super) fn keyboard_menu(index: usize, point: POINT) {
    if let Some((hwnd, mut popup)) =
        with_app(|a| a.shelf_menu(index, point).map(|p| (a.hwnd, p))).flatten()
    {
        popup.keyboard = true;
        client::show_menu(hwnd, popup, Instant::now());
    }
}

pub(crate) const WM_SHELF_CHANGED: u32 = WM_APP + 73;
const WM_READY: u32 = WM_APP + 74;
pub(super) const VISIBILITY: usize = 0;
pub(super) const SAVE: usize = 1;
pub(super) const AUTO_COLLAPSE: usize = 3;
// Timer 36 was the A7–A10 frame timer: since M9.13 the window animation clock
// (timer 52) drives the Shelf frames. It stays the base of `active_timers`.
const ANIM: usize = 36;
const POLL: usize = 37;
// Timer 38 was the former 500 ms collapse delay; timers 36..=39 stay reserved for Shelf.
const LEAVE: usize = 39;
#[derive(Default, Debug, PartialEq, Eq, Clone, Copy)]
enum Mode {
    #[default]
    Hidden,
    Collapsed,
    Full,
}
impl Mode {
    fn width(self) -> f32 {
        match self {
            Self::Hidden => 0.,
            Self::Collapsed => 36.,
            Self::Full => 270.,
        }
    }
}
struct Animation {
    slide: bool,
    width: f32,
    opacity: f32,
    start: Instant,
}
enum Ready {
    Restore(Vec<ShelfItem>, Instant),
    Add(Vec<ShelfItem>, bool, u64, &'static str, Instant),
    Validate(Vec<ShelfItem>, Vec<ShelfItem>, AfterValidation),
    Metadata(Vec<ShelfItem>),
    Icons(
        oriel_shell::IconSize,
        Vec<(PathBuf, Option<oriel_shell::IconBitmap>)>,
    ),
}
enum AfterValidation {
    Show,
    Open(String),
    Submit(Operation),
}
struct Operation {
    pane: PaneId,
    dest: PathBuf,
    moving: bool,
    start: Instant,
}
#[derive(Default)]
pub(super) struct ShelfState {
    items: Vec<ShelfItem>,
    selected: HashSet<String>,
    anchor: Option<String>,
    mode: Mode,
    width: f32,
    opacity: f32,
    animation: Option<Animation>,
    cooldown: Option<Instant>,
    active_timers: [bool; 4],
    blocked: bool,
    tray: bool,
    started: bool,
    restoring: bool,
    clear_serial: u64,
    drag_over: bool,
    pane_drag: bool,
    manual: bool,
    entered: bool,
    focus: bool,
    menu: bool,
    hover: Option<input::Hit>,
    press: Option<([f32; 2], String, bool)>,
    marquee: Option<([f32; 2], [f32; 2])>,
    scroll: f32,
    scroll_drag: Option<f32>,
    rect: [f32; 4],
    last_toast: String,
    channel: Option<(mpsc::Sender<Ready>, mpsc::Receiver<Ready>)>,
    jobs: HashMap<u64, (Operation, Vec<ShelfItem>)>,
    paint: paint::Panel,
    icons: HashMap<PathBuf, Option<oriel_shell::IconBitmap>>,
    anim_max_ms: f64,
    frame_pending: bool,
}
impl ShelfState {
    pub(super) fn relocalize(&mut self) {
        self.paint = Default::default();
    }
    pub(super) fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
    pub(super) fn painted(&mut self, diag: &SharedDiagnostics, cpu: Duration) {
        if std::mem::take(&mut self.frame_pending) {
            let ms = cpu.as_secs_f64() * 1000.;
            self.anim_max_ms = self.anim_max_ms.max(ms);
            record(
                diag,
                "shelf_anim_frame",
                &[
                    ("ms", &format!("{ms:.3}")),
                    ("state", &format!("{:?}", self.mode)),
                ],
            );
        }
    }
    fn resting(&self) -> Mode {
        if self.items.is_empty() {
            Mode::Hidden
        } else {
            Mode::Collapsed
        }
    }
    fn cooling(&self, now: Instant) -> bool {
        self.cooldown.is_some_and(|end| now < end)
    }
    fn auto_collapse(&self, enabled: bool) -> bool {
        enabled
            && self.mode == Mode::Full
            && !self.items.is_empty()
            && !self.drag_over
            && !self.pane_drag
            && !self.menu
            && self.marquee.is_none()
            && self.scroll_drag.is_none()
            && self.press.is_none()
    }
    fn transition(&mut self, target: Mode, animate: bool, now: Instant) {
        let old = self.mode;
        self.mode = target;
        if target != Mode::Full {
            self.entered = false;
            self.focus = false;
            self.press = None;
            self.marquee = None;
            self.scroll_drag = None;
            self.hover = None;
        }
        if old == Mode::Full && target != old {
            self.cooldown = Some(now + Duration::from_millis(600))
        }
        if animate && old != target {
            self.animation = Some(Animation {
                slide: old == Mode::Hidden || target == Mode::Hidden,
                width: self.width,
                opacity: self.opacity,
                start: now,
            });
        } else if !animate {
            self.animation = None;
            self.width = target.width();
            self.opacity = f32::from(target == Mode::Full);
        }
    }
    fn tick(&mut self, now: Instant) {
        let Some(a) = &self.animation else { return };
        let ms = now.saturating_duration_since(a.start).as_secs_f32() * 1000.;
        let slide = a.slide;
        let t = (ms / if slide { 200. } else { 250. }).min(1.);
        let out = |t: f32| crate::anim::ease(crate::anim::Easing::CubicOut, t);
        let eased = if self.mode == Mode::Full {
            out(t)
        } else if slide {
            crate::anim::ease(crate::anim::Easing::CubicIn, t)
        } else {
            crate::anim::ease(crate::anim::Easing::CubicInOut, t)
        };
        let end_width = if slide && self.mode != Mode::Full {
            0.
        } else {
            self.mode.width()
        };
        self.width = a.width + (end_width - a.width) * eased;
        self.opacity = if slide {
            if self.mode == Mode::Full {
                1.
            } else {
                a.opacity
            }
        } else if self.mode == Mode::Full {
            a.opacity + (1. - a.opacity) * out(((ms - 50.) / 200.).clamp(0., 1.))
        } else {
            a.opacity * (1. - crate::anim::ease(crate::anim::Easing::CubicIn, ms / 150.))
        };
        if t >= 1. {
            self.transition(self.mode, false, now)
        }
    }
    fn click(&mut self, i: usize, ctrl: bool, shift: bool) {
        uia::chrome::invalidate_surface(uia::chrome::Surface::Shelf);
        let Some(id) = self.items.get(i).map(|v| v.id.clone()) else {
            return;
        };
        self.focus = true;
        if !ctrl {
            self.selected.clear()
        }
        if shift {
            let anchor = self
                .items
                .iter()
                .position(|v| Some(&v.id) == self.anchor.as_ref())
                .unwrap_or(i);
            self.selected.extend(
                self.items[i.min(anchor)..=i.max(anchor)]
                    .iter()
                    .map(|v| v.id.clone()),
            );
        } else {
            if !ctrl || !self.selected.remove(&id) {
                self.selected.insert(id.clone());
            }
            self.anchor = Some(id);
        }
    }
    fn delete_selection(&mut self) {
        self.items.retain(|i| !self.selected.contains(&i.id));
        self.selected.clear();
    }
    fn timer(&mut self, hwnd: HWND, id: usize, ms: u32, on: bool) {
        let active = &mut self.active_timers[id - ANIM];
        if *active != on {
            if on {
                *active = platform::set_timer(hwnd, id, ms) != 0
            } else {
                platform::kill_timer(hwnd, id);
                *active = false
            }
        }
    }
    fn cancel_timers(&mut self, mut kill: impl FnMut(usize)) {
        for (offset, active) in self.active_timers.iter_mut().enumerate() {
            if std::mem::take(active) {
                kill(ANIM + offset)
            }
        }
    }
    fn stop(&mut self, hwnd: HWND) {
        self.cancel_timers(|id| platform::kill_timer(hwnd, id));
        self.pane_drag = false;
        self.drag_over = false;
        self.entered = false;
        self.frame_pending = false;
    }
}
impl App {
    pub(super) fn shelf_keyboard_visible(&self) -> bool {
        self.shelf_allowed() && self.shelf.mode == Mode::Full && self.shelf.width > 0.
    }
    pub(super) fn shelf_keyboard_focused(&self) -> bool {
        self.shelf.focus
    }
    pub(super) fn blur_shelf_keyboard(&mut self) {
        self.shelf.focus = false;
    }
    pub(super) fn focus_shelf_keyboard(&mut self) {
        self.shelf.focus = true;
    }
    pub(super) fn shelf_elements(&self) -> Vec<uia::chrome::ElementInfo> {
        use uia::chrome::{ElementInfo, Surface};
        use windows::Win32::UI::Accessibility::*;
        if !self.shelf_keyboard_visible() {
            return Vec::new();
        }
        let s = self.win.active().model.strings;
        let panel = &self.shelf;
        let [l, t, r, b] = panel.rect;
        let mut root = ElementInfo::new(
            Surface::Shelf,
            0,
            0,
            UIA_ListControlTypeId,
            s.shelf(Label::Title),
            panel.rect,
        );
        root.selection = true;
        root.selection_multiple = true;
        let mut out = vec![root];
        for (i, item) in panel.items.iter().enumerate() {
            let top = t + paint::HEADER + i as f32 * paint::ROW - panel.scroll;
            let bottom = (top + paint::ROW).min(b - paint::FOOT);
            if bottom <= t + paint::HEADER || top >= b - paint::FOOT {
                continue;
            }
            let mut e = ElementInfo::new(
                Surface::Shelf,
                i as u32 + 1,
                0,
                UIA_ListItemControlTypeId,
                item.name.clone(),
                [l, top.max(t + paint::HEADER), r, bottom],
            )
            .parent(Surface::Shelf, 0, 0);
            e.set_generation(uia::chrome::path_identity(&item.path));
            e.help = item
                .path
                .parent()
                .map(|p| p.display().to_string())
                .unwrap_or_default();
            e.selected = Some(panel.selected.contains(&item.id));
            e.focusable = true;
            e.invoke = true;
            out.push(e);
            for (sub, label, x) in [
                (
                    1,
                    if item.is_pinned {
                        Label::Unpin
                    } else {
                        Label::Pin
                    },
                    l + 208.,
                ),
                (2, Label::Remove, l + 234.),
            ] {
                let mut e = ElementInfo::new(
                    Surface::Shelf,
                    i as u32 + 1,
                    sub,
                    UIA_ButtonControlTypeId,
                    s.shelf(label),
                    [x, top, x + 24., bottom],
                )
                .parent(Surface::Shelf, i as u32 + 1, 0);
                e.set_generation(uia::chrome::path_identity(&item.path));
                e.set_parent_generation(uia::chrome::path_identity(&item.path));
                e.focusable = true;
                e.invoke = true;
                out.push(e);
            }
        }
        for (sub, label, rect) in [
            (
                1,
                Label::AutoCollapse,
                [l + 176., t, l + 204., t + paint::HEADER],
            ),
            (2, Label::Clear, [l + 206., t, l + 234., t + paint::HEADER]),
            (3, Label::Close, [l + 236., t, r, t + paint::HEADER]),
            (4, Label::Move, [l + 8., b - 74., l + 262., b - 42.]),
            (5, Label::Copy, [l + 8., b - 38., l + 262., b - 6.]),
        ] {
            let mut e = ElementInfo::new(
                Surface::Shelf,
                0,
                sub,
                UIA_ButtonControlTypeId,
                s.shelf(label),
                rect,
            )
            .parent(Surface::Shelf, 0, 0);
            e.focusable = true;
            e.invoke = true;
            if sub >= 4 {
                e.enabled = panel.paint.writable;
            }
            out.push(e);
        }
        out
    }
    pub(super) fn activate_shelf_element(&mut self, index: u32, sub: u32) {
        if index == 0 {
            match sub {
                1 => {
                    let value = !self.settings.shelf_auto_collapse();
                    self.set_shelf_auto_collapse(value);
                }
                2 => {
                    self.shelf_command(ShelfAction::Clear);
                }
                3 => self.set_shelf_mode(Mode::Hidden, true),
                4 => self.shelf_command(ShelfAction::MoveHere),
                5 => self.shelf_command(ShelfAction::CopyHere),
                _ => {}
            }
        } else if let Some(item) = self.shelf.items.get(index as usize - 1).cloned() {
            use crate::pane::context_menu::Cmd;
            self.shelf_row_action(
                &item.id,
                match sub {
                    1 => Cmd::Favorite(!item.is_pinned),
                    2 => Cmd::Delete,
                    _ => Cmd::Open,
                },
            );
        }
        uia::chrome::invalidate_surface(uia::chrome::Surface::Shelf);
    }
    pub(super) fn select_shelf_element(&mut self, index: u32, add: bool, remove: bool) -> bool {
        let Some(item) = index
            .checked_sub(1)
            .and_then(|i| self.shelf.items.get(i as usize))
        else {
            return false;
        };
        let id = item.id.clone();
        if !add && !remove {
            self.shelf.selected.clear();
        }
        if remove {
            self.shelf.selected.remove(&id);
        } else {
            self.shelf.selected.insert(id.clone());
            self.shelf.anchor = Some(id);
        }
        self.shelf.focus = true;
        uia::chrome::invalidate_surface(uia::chrome::Surface::Shelf);
        changed(self, true);
        true
    }
    pub(super) fn apply_shelf_preferences(&mut self, keys: &[String]) {
        if keys.iter().any(|k| k == KEY_SHELF_ENABLED) {
            self.shelf_settings(VISIBILITY);
        }
        if keys.iter().any(|k| k == KEY_SHELF_SAVE_ENABLED) {
            self.shelf_settings(SAVE);
        }
        if keys.iter().any(|k| k == KEY_SHELF_AUTO_COLLAPSE) {
            self.shelf_settings(AUTO_COLLAPSE);
        }
        if keys.iter().any(|k| k == KEY_ANIMATIONS_ENABLED) {
            self.shelf_settings(2);
        }
    }
    pub(super) fn start_shelf(&mut self) {
        if !self.first_frame || self.shelf.started {
            return;
        }
        self.shelf.started = true;
        self.store.refresh_merge_keys(
            &mut self.settings,
            &[
                KEY_SHELF_ENABLED,
                KEY_SHELF_SAVE_ENABLED,
                KEY_SHELF_AUTO_COLLAPSE,
                KEY_ANIMATIONS_ENABLED,
                KEY_ANIMATIONS_ENABLED_LEGACY,
            ],
        );
        self.shelf.channel = Some(mpsc::channel());
        if hub::is_session_owner(self.no) {
            self.shelf.restoring = true;
            let store = self.store.clone();
            self.shelf_worker(move || {
                let start = Instant::now();
                let settings = store.snapshot();
                Ready::Restore(
                    model::validate_saved_items(model::parse_items_json(
                        settings.shelf_items_json(),
                    )),
                    start,
                )
            });
        }
    }
    fn shelf_worker(&self, f: impl FnOnce() -> Ready + Send + 'static) {
        let Some((sender, _)) = &self.shelf.channel else {
            return;
        };
        let tx = sender.clone();
        let slot = self.window_slot.clone();
        if let Err(e) = std::thread::Builder::new()
            .name("oriel-shelf".into())
            .spawn(move || {
                let result = f();
                if tx.send(result).is_ok() {
                    let hwnd = slot.load(Ordering::Acquire);
                    if hwnd != 0 {
                        let _ = platform::post(HWND(hwnd as _), WM_READY);
                    }
                }
            })
        {
            error(&self.diag, &format!("Shelf worker: {e}"))
        }
    }
    pub(super) fn capture_shelf(&mut self) {
        if !self.shelf.started {
            return;
        }
        let save = self.store.snapshot().shelf_save_enabled();
        if save && self.shelf.restoring {
            // A share can still be validating when the user hides or closes the
            // window. Preserve unresolved paths as well as already accepted edits.
            let json = model::serialize_pending_restore(
                &self.shelf.items,
                self.settings.shelf_items_json(),
                self.shelf.clear_serial != 0,
            );
            self.settings.set_string(KEY_SHELF_ITEMS_JSON, &json);
        } else {
            self.settings.set_string(
                KEY_SHELF_ITEMS_JSON,
                &model::serialize_items_json(&self.shelf.items, save),
            );
        }
    }
    pub(super) fn shelf_allowed(&self) -> bool {
        use oriel_core::view_mode::ViewMode;
        self.shelf.started
            && self.settings.shelf_enabled()
            && self.tool.is_none()
            && !self.win.active().log_page.open
            && !matches!(
                self.win.active().views.mode,
                ViewMode::Settings | ViewMode::ActionLog
            )
            && !self.closing
            && !self.shelf.tray
    }
    fn set_shelf_mode(&mut self, mode: Mode, animate: bool) {
        uia::chrome::invalidate_surface(uia::chrome::Surface::Shelf);
        if mode == Mode::Full && self.shelf.mode != Mode::Full {
            self.validate_shelf(AfterValidation::Show);
            self.shelf.entered = self.shelf_cursor_inside_full();
        }
        self.shelf.transition(
            mode,
            animate && self.settings.animations_enabled() && crate::anim::enabled(),
            Instant::now(),
        );
        self.shelf.timer(
            self.hwnd,
            POLL,
            50,
            self.shelf
                .auto_collapse(self.settings.shelf_auto_collapse()),
        );
        if self.shelf.mode == Mode::Hidden && self.shelf.animation.is_none() {
            self.shelf.stop(self.hwnd)
        }
        changed(self, true);
    }
    fn close_shelf(&mut self) {
        self.shelf.manual = false;
        self.set_shelf_mode(self.shelf.resting(), true);
        if let Some(anim) = &mut self.shelf.animation {
            anim.slide = true;
        }
    }
    /// M9.13: the Shelf has a transition for the window animation clock.
    pub(super) fn shelf_animating(&self) -> bool {
        self.shelf.animation.is_some()
    }
    /// Clock frame (A7–A10): advance; the last frame writes the end state.
    pub(super) fn shelf_anim_frame(&mut self) {
        if self.shelf.animation.is_none() {
            return;
        }
        self.shelf.tick(Instant::now());
        self.shelf.frame_pending = true;
        if self.shelf.mode == Mode::Hidden && self.shelf.animation.is_none() {
            self.shelf.stop(self.hwnd)
        }
        changed(self, true);
    }
    /// Cancel (animations off): jump to the current mode's end state.
    pub(super) fn finish_shelf_animation(&mut self) {
        if self.shelf.animation.is_some() {
            self.set_shelf_mode(self.shelf.mode, false);
        }
    }
    pub(super) fn suspend_shelf(&mut self) {
        self.shelf.stop(self.hwnd);
        self.shelf.transition(Mode::Hidden, false, Instant::now());
    }
    pub(super) fn shelf_tray(&mut self, hidden: bool) {
        if self.shelf.tray == hidden {
            return;
        }
        self.shelf.tray = hidden;
        if hidden {
            self.suspend_shelf()
        } else if self.shelf_allowed() {
            self.set_shelf_mode(self.shelf.resting(), false)
        }
    }
    pub(super) fn set_shelf_auto_collapse(&mut self, value: bool) {
        if let Err(e) = self.store.set(KEY_SHELF_AUTO_COLLAPSE, value.into()) {
            error(&self.diag, &e.to_string());
        }
    }
    fn shelf_settings(&mut self, preference: usize) {
        if !self.shelf.started {
            return;
        }
        self.store.refresh_merge_keys(
            &mut self.settings,
            &[
                KEY_SHELF_ENABLED,
                KEY_SHELF_SAVE_ENABLED,
                KEY_SHELF_AUTO_COLLAPSE,
                KEY_ANIMATIONS_ENABLED,
                KEY_ANIMATIONS_ENABLED_LEGACY,
            ],
        );
        if !self.shelf_allowed() {
            self.set_shelf_mode(Mode::Hidden, false)
        } else if preference == VISIBILITY {
            self.set_shelf_mode(self.shelf.resting(), false)
        } else if !self.settings.animations_enabled() || !crate::anim::enabled() {
            self.set_shelf_mode(self.shelf.mode, false)
        } else if preference == AUTO_COLLAPSE {
            let allow = self
                .shelf
                .auto_collapse(self.settings.shelf_auto_collapse());
            self.shelf.timer(self.hwnd, POLL, 50, allow);
            if allow && self.shelf.entered && !self.shelf_cursor_inside_full() {
                self.set_shelf_mode(Mode::Collapsed, true);
            } else {
                changed(self, true);
            }
        }
        if preference == SAVE && hub::is_session_owner(self.no) {
            self.capture_shelf();
            let json = self.settings.shelf_items_json().to_owned();
            self.store
                .edit_shortcut_preference(|s| s.set_string(KEY_SHELF_ITEMS_JSON, &json));
            let store = self.store.clone();
            let _ = std::thread::Builder::new()
                .name("oriel-shelf-save".into())
                .spawn(move || {
                    if let Err(e) =
                        store.save_merged(&mut store.snapshot(), session::WINDOW_PREFS_SKIP)
                    {
                        hub::hub_event("shelf_save_error", &[("error", &e.to_string())]);
                    }
                });
        }
    }
    fn shelf_notice(&mut self, label: Label) {
        let text = self.win.active().model.strings.shelf(label).to_owned();
        self.shelf.last_toast = text.clone();
        self.with_pane(|p, ctx| p.toast(ctx, text, crate::pane::toast::ToastKind::Success, None));
    }
    fn shelf_destination(&mut self) -> Option<PathBuf> {
        self.win.active_pane().shelf_destination()
    }
    pub(super) fn shelf_command(&mut self, action: ShelfAction) {
        if !self.shelf.started
            || self.closing
            || (action != ShelfAction::Clear && !self.shelf_allowed())
        {
            return;
        }
        match action {
            ShelfAction::Add => {
                if let Some(t) = self.win.active_pane().toolbar_target() {
                    self.add_shelf_paths(t.paths(), "add");
                }
            }
            ShelfAction::Toggle => {
                self.shelf.manual = self.shelf.mode != Mode::Full;
                if self.shelf.manual {
                    self.set_shelf_mode(Mode::Full, true);
                } else {
                    self.close_shelf()
                }
            }
            ShelfAction::Clear => {
                self.shelf.clear_serial += 1;
                self.shelf.items.retain(|i| i.is_pinned);
                if !self.shelf.items.is_empty() {
                    self.shelf_notice(Label::Kept)
                }
                self.shelf_mutated();
            }
            ShelfAction::MoveHere | ShelfAction::CopyHere => {
                if let Some(dest) = self
                    .shelf_destination()
                    .filter(|_| !self.shelf.items.is_empty())
                {
                    self.validate_shelf(AfterValidation::Submit(Operation {
                        pane: self.win.panes.active_id(),
                        dest,
                        moving: action == ShelfAction::MoveHere,
                        start: Instant::now(),
                    }));
                }
            }
        }
    }
    fn validate_shelf(&self, op: AfterValidation) {
        let original = self.shelf.items.clone();
        if original.is_empty() {
            return;
        }
        self.shelf_worker(move || {
            let mut valid = original.clone();
            model::validate_existing_items(&mut valid);
            Ready::Validate(original, valid, op)
        });
    }
    pub(super) fn add_shelf_paths(&mut self, paths: Vec<PathBuf>, kind: &'static str) {
        if paths.is_empty() || !self.shelf_allowed() {
            return;
        }
        if self.shelf.items.len() >= model::MAX_SHELF_ITEMS {
            self.shelf_notice(Label::Cap);
            return;
        }
        let serial = self.shelf.clear_serial;
        let start = Instant::now();
        self.shelf_worker(move || {
            let mut items = vec![];
            let r = model::add_items(&mut items, &paths);
            Ready::Add(items, r.hit_cap, serial, kind, start)
        });
    }
    fn shelf_mutated(&mut self) {
        uia::chrome::invalidate_surface(uia::chrome::Surface::Shelf);
        let s = &mut self.shelf;
        s.selected.retain(|id| s.items.iter().any(|i| i.id == *id));
        if s.items.is_empty() {
            self.set_shelf_mode(Mode::Hidden, true)
        } else {
            changed(self, true)
        }
    }
    fn shelf_ready(&mut self) {
        while let Some(r) = self
            .shelf
            .channel
            .as_ref()
            .and_then(|(_, rx)| rx.try_recv().ok())
        {
            match r {
                Ready::Icons(size, results) => {
                    if self.shelf.paint.icon_size != Some(size) {
                        continue;
                    }
                    for (path, bitmap) in results {
                        if let Some(slot) = self.shelf.icons.get_mut(&path) {
                            *slot = bitmap;
                        }
                    }
                    changed(self, true);
                }
                Ready::Restore(mut items, start) => {
                    if self.shelf.clear_serial != 0 {
                        items.retain(|i| i.is_pinned);
                    }
                    self.shelf.restoring = false;
                    if hub::is_session_owner(self.no) {
                        let count = items.len();
                        model::merge_items(&mut self.shelf.items, items);
                        if self.shelf_allowed() && self.shelf.mode == Mode::Hidden {
                            self.set_shelf_mode(self.shelf.resting(), false)
                        }
                        record(
                            &self.diag,
                            "shelf_restore",
                            &[
                                ("ms", &start.elapsed().as_millis().to_string()),
                                ("count", &count.to_string()),
                            ],
                        );
                    }
                }
                Ready::Add(items, cap, serial, kind, start) => {
                    if self.shelf.clear_serial != serial {
                        continue;
                    }
                    let r = model::merge_items(&mut self.shelf.items, items);
                    if cap || r.hit_cap {
                        self.shelf_notice(Label::Cap)
                    }
                    if r.added > 0 && self.shelf_allowed() {
                        self.set_shelf_mode(Mode::Full, true)
                    }
                    record(
                        &self.diag,
                        "shelf_op",
                        &[
                            ("kind", kind),
                            ("count", &r.added.to_string()),
                            ("ms", &start.elapsed().as_millis().to_string()),
                        ],
                    );
                }
                Ready::Validate(original, valid, op) => {
                    self.shelf.items.retain_mut(|i| {
                        if let Some(v) = valid.iter().find(|v| v.id == i.id && v.path == i.path) {
                            i.file_size = v.file_size;
                            i.is_dir = v.is_dir;
                            i.name.clone_from(&v.name);
                            i.source_folder.clone_from(&v.source_folder);
                            return true;
                        }
                        !original
                            .iter()
                            .any(|old| old.id == i.id && old.path == i.path)
                            || self.shelf.jobs.values().any(|(job, items)| {
                                job.moving && items.iter().any(|v| v.id == i.id && v.path == i.path)
                            })
                    });
                    let op = match op {
                        AfterValidation::Show => {
                            changed(self, true);
                            continue;
                        }
                        AfterValidation::Open(id) => {
                            if self.shelf_allowed() {
                                if let Some(item) = valid.iter().find(|v| {
                                    v.id == id
                                        && self
                                            .shelf
                                            .items
                                            .iter()
                                            .any(|i| i.id == id && i.path == v.path)
                                }) {
                                    self.with_pane(|p, ctx| {
                                        p.open_file(ctx, item.name.clone(), item.path.clone())
                                    });
                                }
                            }
                            self.shelf_mutated();
                            continue;
                        }
                        AfterValidation::Submit(operation) => operation,
                    };
                    if self.shelf_allowed()
                        && self.win.panes.active_id() == op.pane
                        && self.shelf_destination().as_ref() == Some(&op.dest)
                    {
                        let items: Vec<_> = valid
                            .into_iter()
                            .filter(|v| {
                                self.shelf
                                    .items
                                    .iter()
                                    .any(|i| i.id == v.id && i.path == v.path)
                            })
                            .collect();
                        if !items.is_empty() {
                            use oriel_ops::jobs::JobSpec;
                            let sources = items.iter().map(|v| v.path.clone()).collect();
                            let dest = op.dest.clone();
                            let spec = if op.moving {
                                JobSpec::Move { sources, dest }
                            } else {
                                JobSpec::Copy { sources, dest }
                            };
                            if let Some(job) = self.with_pane(|p, ctx| p.start_job(ctx, spec)) {
                                self.win.services.ops.shelf_jobs.insert(job);
                                self.shelf.jobs.insert(job, (op, items));
                            }
                        }
                    }
                    self.shelf_mutated();
                }
                Ready::Metadata(updated) => {
                    for item in updated {
                        if let Some(current) = self
                            .shelf
                            .items
                            .iter_mut()
                            .find(|i| i.id == item.id && i.path == item.path)
                        {
                            current.is_dir = item.is_dir;
                            current.file_size = item.file_size;
                        }
                    }
                    changed(self, true);
                }
            }
        }
    }
    pub(super) fn finish_shelf_jobs(&mut self) {
        for (id, pairs) in std::mem::take(&mut self.win.services.ops.shelf_done) {
            let Some((op, items)) = self.shelf.jobs.remove(&id) else {
                continue;
            };
            record(
                &self.diag,
                "shelf_op",
                &[
                    ("kind", if op.moving { "move_here" } else { "copy_here" }),
                    ("count", &items.len().to_string()),
                    ("ms", &op.start.elapsed().as_millis().to_string()),
                ],
            );
            if op.moving && !pairs.is_empty() {
                // A user may have removed an item and added the same path again.
                let submitted: HashSet<_> = items.iter().map(|i| (&i.id, &i.path)).collect();
                let paths: HashSet<_> = self
                    .shelf
                    .items
                    .iter()
                    .filter(|i| submitted.contains(&(&i.id, &i.path)))
                    .map(|i| oriel_core::favorites::path_key(&i.path))
                    .collect();
                let pairs: Vec<_> = pairs
                    .into_iter()
                    .filter(|(p, _)| paths.contains(&oriel_core::favorites::path_key(p)))
                    .collect();
                let mut pinned_ids = HashSet::new();
                let outcome = model::apply_move_paths(&mut self.shelf.items, &pairs, |item| {
                    pinned_ids.insert(item.id.clone());
                });
                if outcome.pinned_updated > 0 {
                    self.shelf_notice(Label::Kept);
                    self.shelf_worker(move || {
                        let mut pinned: Vec<_> = items
                            .into_iter()
                            .filter(|i| pinned_ids.contains(&i.id))
                            .collect();
                        for item in &mut pinned {
                            item.is_pinned = true;
                        }
                        model::apply_move_results(&mut pinned, &pairs);
                        Ready::Metadata(pinned)
                    });
                }
                self.shelf_mutated();
            }
        }
    }
}
pub(super) use input::message;
