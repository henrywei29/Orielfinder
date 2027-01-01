//! WM_APP + 70: WPARAM 0 = drain owned latest Snapshot from the window mailbox;
//! 1 = sync lazy EDIT, 2 = read latest EDIT text, 3 = release native EDIT focus;
//! 13/27/40/113 = box keys.
//! LPARAM is always 0. No heap pointer crosses HWND destruction. Timer 35 tooltip.
mod computer;
mod directory_path;
pub(crate) mod scope;
pub(crate) mod worker;
use super::*;
use crate::{theme, workspace::PaneId};
use oriel_render::{TextLayout, TextStyle};
pub(crate) use scope::SearchScope;
use std::time::Instant;
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass};

pub(crate) const WM_SEARCH: u32 = WM_APP + 70;
const EDIT_ID: usize = 104;
const FONT_DIP: f32 = 12.0;
const TEXT_LEFT: f32 =
    theme::metrics::FIELD_PADDING + theme::metrics::SEARCH_ICON_SIZE + theme::metrics::ICON_GAP;
pub(super) const TIMER_TOOLTIP: usize = 35;
const SYNC: usize = 1;
const CHANGE: usize = 2;
const BLUR: usize = 3;
fn label_color(enabled: bool, query: &str) -> u32 {
    if !enabled {
        crate::theme::palette().text_disabled.rgb
    } else if query.is_empty() {
        crate::theme::palette().text_secondary.rgb
    } else {
        theme::palette().text_primary.rgb
    }
}
#[derive(Default)]
pub(super) struct State {
    edit: Option<edit::EditHost>,
    owner: Option<PaneId>,
    pub focus: bool,
    /// The next focus puts the caret after the text instead of selecting it.
    caret_to_end: bool,
    focused: bool,
    pub(super) syncing: bool,
    text_posted: bool,
    text_change: Option<(PaneId, String, Instant)>,
    sync_posted: bool,
    synced_text: String,
    synced_rect: [f32; 4],
    synced_dpi: u32,
    synced_enabled: bool,
    synced_focused: bool,
    pub(super) rect: [f32; 4],
    enabled: bool,
    label: Option<TextLayout>,
    label_color: u32,
    label_key: String,
    tooltip: Option<TextLayout>,
    tooltip_key: &'static str,
    hover: bool,
    show_tooltip: bool,
    tooltip_pending: bool,
    paint: Option<Paint>,
    cancel_paint: Option<Instant>,
    #[cfg(not(feature = "release"))]
    pub pending_test: Option<String>,
}
struct Paint {
    pane: PaneId,
    generation: u64,
    started: Instant,
    names: usize,
    refined: bool,
    entries: usize,
    distinct: usize,
    done: bool,
    capped: bool,
    walk_ms: f64,
    bytes: usize,
    heap_bytes: usize,
    update_ms: f64,
    snapshot_ms: f64,
    ui_apply_ms: f64,
    ready: Instant,
    applied: Instant,
}
impl State {
    pub(super) fn expanded(&self, query: &str) -> bool {
        self.focus || self.focused || !query.is_empty()
    }
    pub(super) fn invalidate_appearance(&mut self) {
        self.label = None;
        self.label_key.clear();
        self.tooltip = None;
        self.synced_dpi = 0;
    }
}
pub(crate) fn post_sync(hwnd: HWND) {
    let _ = platform::post_with(hwnd, WM_SEARCH, SYNC);
}

impl App {
    pub(super) fn search_elements(&self) -> Vec<uia::chrome::ElementInfo> {
        use uia::chrome::{ElementInfo, Surface};
        use windows::Win32::UI::Accessibility::*;
        let pane = self.win.active();
        let s = pane.model.strings;
        let mut search = ElementInfo::new(
            Surface::Search,
            0,
            0,
            UIA_GroupControlTypeId,
            s.search_placeholder(
                pane.location == crate::pane::special::Location::Home
                    || pane.search.is_whole_computer(),
                pane.log_page.open,
            ),
            self.search.rect,
        );
        search.value = Some(pane.search.text.clone());
        search.enabled = self.search.enabled;
        search.invoke = true;
        search.focusable = true;
        search.accel = uia::chrome::accelerator(&hub::bindings(), "span.navigate.search");
        let mut out = Vec::new();
        if self.search.rect[2] > self.search.rect[0] {
            out.push(search);
        }
        let scale = self.ui.dpi().max(96) as f32 / 96.;
        for id in self.win.panes.visible() {
            let Some(p) = self.win.panes.get(id) else {
                continue;
            };
            if let Some(rect) = p.filter_bar.rect {
                let root = ElementInfo::new(
                    Surface::Search,
                    1,
                    0,
                    UIA_GroupControlTypeId,
                    s.t(oriel_core::catalogue::Key::Text_ToggleFilterBar),
                    rect.map(|v| v / scale),
                )
                .scoped(id, p.model.uia_generation);
                let mut text = ElementInfo::new(
                    Surface::Search,
                    1,
                    1,
                    UIA_TextControlTypeId,
                    p.filter_bar.accessibility_count().unwrap_or_default(),
                    rect.map(|v| v / scale),
                )
                .parent(Surface::Search, 1, 0)
                .scoped(id, p.model.uia_generation);
                text.value = Some(
                    if p.location == crate::pane::special::Location::RecycleBin {
                        p.recycle.filter_text.clone()
                    } else {
                        p.model.filter_text().into()
                    },
                );
                out.extend([root, text]);
            }
        }
        out
    }
}
pub(crate) fn post_blur(hwnd: HWND) {
    let _ = platform::post_with(hwnd, WM_SEARCH, BLUR);
}
impl App {
    pub(super) fn hide_search_tooltip(&mut self) {
        platform::kill_timer(self.hwnd, TIMER_TOOLTIP);
        let dirty = self.search.dismiss_tooltip();
        changed(self, dirty);
    }
    fn search_enabled(&self) -> bool {
        self.tool.is_none()
            && !self.overlay_open()
            && !self.closing
            && self.win.active().can_search()
    }
    /// Shows the results of the whole computer in a new tab. The user can go on typing there.
    pub(super) fn search_computer(&mut self, text: &str, started: Instant) {
        if text.trim().is_empty() {
            return;
        }
        let previous_pane = self.win.panes.active_id();
        self.tab_request(tabs::TabRequest::NewHome);
        if self.win.panes.active_id() == previous_pane {
            return;
        }
        self.with_pane(|p, ctx| p.search_computer(ctx, text, started));
        // The new tab would move the focus to its list after the search box has taken it.
        self.tabs.focus_after_sync = false;
        self.search.focus = true;
        self.search.caret_to_end = true;
        self.schedule_search_sync();
        self.tabs.paint_events.push(("forward_tab", started));
    }
    pub(super) fn schedule_search_sync(&mut self) {
        if !self.first_frame || self.search.sync_posted {
            return;
        }
        if !self.search.focus
            && self.search.owner == Some(self.win.panes.active_id())
            && self.search.synced_text == self.win.active().search.text
            && self.search.synced_enabled == self.search_enabled()
            && self.search.synced_focused == self.search.focused
            && self.search.synced_rect == self.search.rect
            && self.search.synced_dpi == self.g.dpi() as u32
        {
            return;
        }
        self.search.sync_posted = true;
        post_sync(self.hwnd);
    }
    pub(super) fn prepare_search(&mut self, rect: [f32; 4]) {
        if self.search.rect != rect {
            if self.search.rect[2] - self.search.rect[0] != rect[2] - rect[0] {
                self.search.label = None;
            }
            self.search.rect = rect;
            if self.search.hover {
                self.search.hover = false;
                self.hide_search_tooltip();
            }
            self.clear_bar_hover();
            uia::search_changed();
        }
        self.search.enabled = self.search_enabled();
        let pane = self.win.active();
        let strings = pane.model.strings;
        self.search.label_color = label_color(self.search.enabled, &pane.search.text);
        let text = if pane.search.text.is_empty() {
            strings.search_placeholder(
                pane.location == crate::pane::special::Location::Home,
                pane.log_page.open || self.tool.is_some(),
            )
        } else {
            &pane.search.text
        };
        let width = rect[2] - rect[0] - TEXT_LEFT - theme::metrics::FIELD_PADDING;
        if width > 0. && (text != self.search.label_key || self.search.label.is_none()) {
            uia::search_changed();
            if let Some(engine) = &self.text {
                self.search.label = engine
                    .layout_sized(
                        &text.encode_utf16().collect::<Vec<_>>(),
                        width,
                        self.search.rect[3] - self.search.rect[1],
                        TextStyle::Name,
                        false,
                        Some(appearance_assets::chrome_font(FONT_DIP)),
                    )
                    .ok();
                self.search.label_key.clear();
                self.search.label_key.push_str(text);
            }
        }
        if self.search.show_tooltip {
            let text = if pane.location == crate::pane::special::Location::Home
                || pane.search.is_whole_computer()
            {
                strings.t(oriel_core::catalogue::Key::HomeSearch)
            } else {
                strings.search_tooltip()
            };
            if self.search.tooltip_key != text || self.search.tooltip.is_none() {
                self.search.tooltip = self.text.as_ref().and_then(|engine| {
                    engine
                        .layout_sized(
                            &text.encode_utf16().collect::<Vec<_>>(),
                            400.0,
                            100.0,
                            TextStyle::Name,
                            false,
                            Some(appearance_assets::chrome_font(FONT_DIP)),
                        )
                        .ok()
                });
                self.search.tooltip_key = text;
            }
        }
        self.schedule_search_sync();
    }
    pub(super) fn search_painted(&mut self) {
        if let Some(started) = self.search.cancel_paint.take() {
            record(
                &self.diag,
                "search_cancel",
                &[(
                    "ms",
                    &format!("{:.3}", started.elapsed().as_secs_f64() * 1000.0),
                )],
            );
            record(
                &self.diag,
                "search_mem",
                &[
                    ("bytes", &worker::working_set().to_string()),
                    ("phase", "after_cancel"),
                ],
            );
        }
        let Some(paint) = self.search.paint.take() else {
            return;
        };
        let visible = self.win.panes.visible().contains(&paint.pane);
        let Some(pane) = self.win.panes.get_mut(paint.pane) else {
            return;
        };
        if !visible {
            self.search.paint = Some(paint);
            return;
        }
        if pane.search.generation != paint.generation || !pane.search.active() {
            return;
        }
        let ms = format!("{:.3}", paint.started.elapsed().as_secs_f64() * 1000.0);
        if !pane.search.first_painted && !pane.model.indices.is_empty() {
            pane.search.first_painted = true;
            record(
                &self.diag,
                "search_first_batch",
                &[
                    ("ms", &ms),
                    ("entries", &paint.entries.to_string()),
                    ("distinct", &paint.distinct.to_string()),
                    ("bytes", &paint.bytes.to_string()),
                    ("update_ms", &format!("{:.3}", paint.update_ms)),
                    ("snapshot_ms", &format!("{:.3}", paint.snapshot_ms)),
                    ("ui_apply_ms", &format!("{:.3}", paint.ui_apply_ms)),
                    (
                        "delivery_ms",
                        &format!(
                            "{:.3}",
                            (paint.applied - paint.ready).as_secs_f64() * 1000.0
                                - paint.ui_apply_ms
                        ),
                    ),
                    (
                        "paint_ms",
                        &format!("{:.3}", paint.applied.elapsed().as_secs_f64() * 1000.0),
                    ),
                    ("total_ms", &ms),
                ],
            );
        }
        if pane.search.painted_generation != paint.generation {
            pane.search.painted_generation = paint.generation;
            record(
                &self.diag,
                "search_keystroke",
                &[
                    ("ms", &ms),
                    ("names", &paint.names.to_string()),
                    ("refined", &paint.refined.to_string()),
                    ("entries", &paint.entries.to_string()),
                    ("distinct", &paint.distinct.to_string()),
                    ("bytes", &paint.bytes.to_string()),
                    ("update_ms", &format!("{:.3}", paint.update_ms)),
                    ("snapshot_ms", &format!("{:.3}", paint.snapshot_ms)),
                    ("ui_apply_ms", &format!("{:.3}", paint.ui_apply_ms)),
                    (
                        "owner_queue_ms",
                        &format!(
                            "{:.3}",
                            ((paint.ready - paint.started).as_secs_f64() * 1000.0
                                - paint.update_ms
                                - paint.snapshot_ms)
                                .max(0.0)
                        ),
                    ),
                    (
                        "delivery_ms",
                        &format!(
                            "{:.3}",
                            ((paint.applied - paint.ready).as_secs_f64() * 1000.0
                                - paint.ui_apply_ms)
                                .max(0.0)
                        ),
                    ),
                    (
                        "paint_ms",
                        &format!("{:.3}", paint.applied.elapsed().as_secs_f64() * 1000.0),
                    ),
                    ("total_ms", &ms),
                ],
            );
        }
        if paint.done && !pane.search.walk_reported {
            pane.search.walk_reported = true;
            record(
                &self.diag,
                "search_walk_done",
                &[
                    ("entries", &paint.entries.to_string()),
                    ("distinct", &paint.distinct.to_string()),
                    ("ms", &format!("{:.3}", paint.walk_ms)),
                    ("capped", &paint.capped.to_string()),
                    ("bytes", &paint.bytes.to_string()),
                ],
            );
            record(
                &self.diag,
                "search_mem",
                &[
                    ("bytes", &paint.bytes.to_string()),
                    ("heap_bytes", &paint.heap_bytes.to_string()),
                    ("entries", &paint.entries.to_string()),
                    ("distinct", &paint.distinct.to_string()),
                    ("phase", "walk_done"),
                ],
            );
        }
    }
}
impl State {
    pub(super) fn edit_hwnd(&self) -> Option<HWND> {
        self.edit.as_ref().map(|e| e.hwnd)
    }
    pub(super) fn release_focus(&mut self) {
        self.focus = false;
        self.focused = false;
    }
    fn dismiss_tooltip(&mut self) -> bool {
        self.tooltip_pending = false;
        std::mem::take(&mut self.show_tooltip)
    }
    fn fire_tooltip(&mut self) {
        self.show_tooltip = std::mem::take(&mut self.tooltip_pending) && self.hover;
    }
    pub fn draw(&self, frame: &Frame<'_>) {
        if self.rect[2] <= self.rect[0] {
            return;
        }
        let p = theme::palette();
        let radius = theme::metrics::CONTROL_RADIUS;
        frame.rounded_fill(
            self.rect,
            radius,
            if self.enabled { p.content } else { p.bg_layer3 },
        );
        frame.rounded_outline(self.rect, radius, 1., p.border_control);
        let [l, t, r, b] = self.rect;
        let x = l + theme::metrics::FIELD_PADDING;
        let size = theme::metrics::SEARCH_ICON_SIZE;
        let y = (t + b - size) * 0.5;
        let lens = size * 0.75;
        let ink = if self.enabled {
            p.text_secondary
        } else {
            p.text_disabled
        };
        frame.rounded_outline([x, y, x + lens, y + lens], lens * 0.5, 1., ink);
        frame.line(
            [x + lens * 0.85, y + lens * 0.85],
            [x + size, y + size],
            ink,
        );
        if self.focused {
            frame.rounded_outline(
                self.rect,
                radius,
                p.focus_stroke_width,
                p.textbox_focus_border,
            );
        } else if let Some(label) = &self.label {
            let line = [l + TEXT_LEFT, t, r - theme::metrics::FIELD_PADDING, b];
            frame.clip(line);
            frame.text_layout(label, line, self.label_color, 1.);
            frame.unclip();
        }
    }
    pub fn draw_tooltip(&self, frame: &Frame<'_>, client: [f32; 2]) {
        if self.show_tooltip {
            if let Some(text) = &self.tooltip {
                super::tooltip::draw(frame, text, self.rect, client, true);
            }
        }
    }
}
pub(super) fn focus() {
    with_app(|a| {
        if a.search_enabled() && a.first_frame {
            a.hide_search_tooltip();
            a.search.focus = true;
            a.schedule_search_sync();
        }
    });
}
pub(super) fn is_change(wp: WPARAM) -> bool {
    wp.0 & 0xffff == EDIT_ID && (wp.0 >> 16) & 0xffff == 0x300
}
pub(super) fn changed_text() -> LRESULT {
    let started = Instant::now();
    let source = with_app(|a| {
        a.hide_search_tooltip();
        if a.search.syncing {
            return None;
        }
        Some((a.search.owner?, a.search.edit.as_ref()?.hwnd))
    })
    .flatten();
    let Some((pane, hwnd)) = source else {
        return LRESULT(0);
    };
    let text = edit::text(hwnd);
    with_app(|a| {
        a.search.text_change = Some((pane, text, started));
        if !a.search.text_posted {
            a.search.text_posted = true;
            let _ = platform::post_with(a.hwnd, WM_SEARCH, CHANGE);
        }
    });
    LRESULT(0)
}
/// Keep the results in place while an input method replaces the selected text.
fn is_replacing_text(pane: PaneId) -> bool {
    let edit = with_app(|a| {
        let is_whole_computer = a.win.panes.get(pane)?.search.is_whole_computer();
        a.search.edit_hwnd().filter(|_| is_whole_computer)
    });
    edit.flatten().is_some_and(edit::composing)
}
fn apply_text() {
    let pending = with_app(|a| {
        a.search.text_posted = false;
        a.search.text_change.take()
    })
    .flatten();
    let pending = pending.or_else(|| {
        let source =
            with_app(|a| Some((a.search.owner?, a.search.edit.as_ref()?.hwnd))).flatten()?;
        Some((source.0, edit::text(source.1), Instant::now()))
    });
    if let Some((pane, text, started)) = pending {
        if text.is_empty() && is_replacing_text(pane) {
            return;
        }
        with_app(|a| {
            a.with_pane_id(pane, |p, ctx| {
                if p.s.search.text != text {
                    p.search_text(ctx, &text, false, started);
                }
            })
        });
    }
}
pub(super) fn message(wp: WPARAM) -> LRESULT {
    match wp.0 {
        SYNC => sync(),
        CHANGE => {
            apply_text();
            LRESULT(0)
        }
        BLUR => {
            if let Some(hwnd) = with_app(|a| a.hwnd) {
                host::release_native_edit_focus(hwnd);
            }
            LRESULT(0)
        }
        13 | 27 | 40 | 113 => {
            apply_text();
            key(wp.0);
            LRESULT(0)
        }
        _ => {
            with_app(|a| {
                // Clear the posted flag before draining either owned payload.
                let snapshot = a.win.services.search.take();
                for stopped in a.win.services.search.take_stopped() {
                    record(
                        &a.diag,
                        "search_walk_stopped",
                        &[
                            ("ms", &format!("{:.3}", stopped.ms)),
                            ("pane", &stopped.pane.0.to_string()),
                            ("run", &stopped.run.to_string()),
                        ],
                    );
                }
                if let Some(snapshot) = snapshot {
                    // Keep even a stale incoming payload alive until the owner
                    // reclaims it; no 10000-row destructors on the UI thread.
                    let incoming = snapshot.rows.clone();
                    let pane = snapshot.pane;
                    let mut metrics = Paint {
                        pane,
                        generation: snapshot.generation,
                        started: snapshot.started,
                        names: snapshot.names,
                        refined: snapshot.refined,
                        entries: snapshot.entries,
                        distinct: snapshot.distinct,
                        done: snapshot.done,
                        capped: snapshot.capped,
                        walk_ms: snapshot.walk_ms,
                        bytes: snapshot.bytes,
                        heap_bytes: snapshot.heap_bytes,
                        update_ms: snapshot.update_ms,
                        snapshot_ms: snapshot.snapshot_ms,
                        ui_apply_ms: 0.0,
                        ready: snapshot.ready,
                        applied: Instant::now(),
                    };
                    let apply_started = Instant::now();
                    if a.on_pane(pane, |p, ctx| p.accept_search(ctx, snapshot)) == Some(true) {
                        metrics.ui_apply_ms = apply_started.elapsed().as_secs_f64() * 1000.0;
                        metrics.applied = Instant::now();
                        a.search.paint = Some(metrics);
                    }
                    a.win.services.search.recycle(incoming);
                }
            });
            LRESULT(0)
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Cancel,
    Root,
    List,
}
fn key_action(key: usize, empty: bool) -> Action {
    if key == 27 || (matches!(key, 13 | 113) && empty) {
        Action::Cancel
    } else if key == 113 {
        Action::Root
    } else {
        Action::List
    }
}
fn key(key: usize) {
    with_app(|a| {
        let text = a.win.active().search.text.clone();
        match key_action(key, text.trim().is_empty()) {
            Action::Cancel => {
                a.search.cancel_paint = Some(Instant::now());
                a.with_pane(|p, ctx| {
                    p.cancel_search(ctx, true);
                    if p.in_bin() {
                        p.s.recycle.set_search_filter("");
                    }
                    ctx.ui.input.focus(&ctx.ui.tree, Some(ctx.ui.content), true);
                    p.ensure_focus_visible();
                    ctx.changed(true);
                });
                a.search.focus = false;
                a.search.focused = false;
                a.schedule_search_sync();
            }
            Action::Root => a.with_pane(|p, ctx| p.search_text(ctx, &text, true, Instant::now())),
            Action::List => {
                a.with_pane(|p, ctx| p.search_focus_list(ctx));
                a.search.focus = false;
                a.search.focused = false;
                a.schedule_search_sync();
            }
        }
    });
    let main = with_app(|a| a.hwnd);
    if key != 113 || with_app(|a| a.win.active().search.text.trim().is_empty()).unwrap_or(false) {
        if let Some(main) = main {
            edit::focus(main, false);
        }
    }
}
fn sync() -> LRESULT {
    if with_app(|a| a.search.text_change.is_some()).unwrap_or(false) {
        apply_text();
    }
    let state = with_app(|a| {
        a.search.sync_posted = false;
        if !a.first_frame {
            return None;
        }
        let owner = a.win.panes.active_id();
        let text = a.win.active().search.text.clone();
        let enabled = a.search_enabled();
        let changed_owner = a.search.owner != Some(owner);
        if changed_owner {
            a.search.focused = false;
        }
        a.search.owner = Some(owner);
        a.search.synced_text = text.clone();
        let dpi = a.g.dpi() as u32;
        a.search.synced_dpi = dpi;
        // Ctrl+F and clicks can request focus before the next paint. Position
        // the native child in the expanded field from its very first frame.
        let outer = if a.search.focus {
            a.bar_layout().search
        } else {
            a.search.rect
        };
        a.search.synced_rect = outer;
        a.search.synced_enabled = enabled;
        let focus = std::mem::take(&mut a.search.focus) && enabled;
        let caret_to_end = std::mem::take(&mut a.search.caret_to_end);
        a.search.synced_focused = enabled && (focus || a.search.focused);
        a.search.syncing = true;
        Some((
            a.hwnd,
            a.search.edit.take(),
            text,
            enabled,
            focus,
            caret_to_end,
            changed_owner,
            a.search.focused,
            outer,
            dpi,
            a.diag.clone(),
        ))
    })
    .flatten();
    let Some((
        main,
        mut edit,
        text,
        enabled,
        focus,
        caret_to_end,
        changed_owner,
        focused,
        outer,
        dpi,
        diag,
    )) = state
    else {
        return LRESULT(0);
    };
    let scale = dpi as f32 / 96.0;
    let [left, top, right, bottom] = outer.map(|v| (v * scale).round() as i32);
    let rect = Rect {
        left,
        top,
        right,
        bottom,
    };
    if edit.is_none() && focus {
        let wide: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
        match edit::EditHost::create_borderless(main, rect, dpi, &wide, EDIT_ID, subclass, FONT_DIP)
        {
            Ok(host) => edit = Some(host),
            Err(err) => error(&diag, &format!("search EDIT: {err}")),
        }
    }
    if let Some(host) = edit.as_mut() {
        if let Err(err) = host.update_line(
            rect,
            dpi,
            appearance_assets::chrome_font(FONT_DIP),
            TEXT_LEFT,
        ) {
            error(&diag, &format!("search EDIT layout: {err}"));
        }
        // A resize can arrive mid-composition, before EN_CHANGE commits the text.
        if changed_owner || (edit::text(host.hwnd) != text && !edit::composing(host.hwnd)) {
            edit::cancel_composition(host.hwnd);
            let wide: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
            // SAFETY: live child and terminated string; APP borrow is released.
            unsafe {
                let _ = SetWindowTextW(host.hwnd, PCWSTR(wide.as_ptr()));
            }
        }
        // SAFETY: own UI child; calls run outside APP to permit native re-entry.
        unsafe {
            let _ = ShowWindow(
                host.hwnd,
                if enabled && (focus || focused) {
                    SW_SHOW
                } else {
                    SW_HIDE
                },
            );
            if focus {
                edit::focus(host.hwnd, !caret_to_end);
                if caret_to_end {
                    let end = text.encode_utf16().count() as i32;
                    edit::select(host.hwnd, end, end);
                }
            } else if (!enabled || changed_owner || !focused) && GetFocus() == host.hwnd {
                edit::focus(main, false);
            }
        }
    }
    with_app(|a| {
        a.search.edit = edit;
        a.search.syncing = false;
        a.search.focused = enabled && (focus || focused);
        changed(a, true);
    });
    LRESULT(0)
}
fn hit_search(a: &App, point: POINT) -> bool {
    let scale = a.g.dpi().max(96.0) / 96.0;
    crate::command_bar::contains(
        a.search.rect,
        point.x as f32 / scale,
        point.y as f32 / scale,
    )
}
pub(super) fn keep_edit_focus(point: POINT) -> bool {
    with_app(|a| a.search.focused && hit_search(a, point)).unwrap_or(false)
}
pub(super) fn pointer(msg: u32, lp: LPARAM) -> bool {
    let point = screen_point(lp);
    let mut clicked = false;
    with_app(|a| {
        let hit = msg != WM_MOUSELEAVE && hit_search(a, point);
        if matches!(msg, WM_MOUSEMOVE | WM_MOUSELEAVE) && a.search.hover != hit {
            a.search.hover = hit;
            a.hide_search_tooltip();
            if hit {
                a.search.tooltip_pending = true;
                platform::set_timer(a.hwnd, TIMER_TOOLTIP, 600);
            }
            changed(a, true);
        }
        if msg == WM_LBUTTONDOWN && hit {
            clicked = true;
        }
    });
    if clicked {
        focus();
    }
    clicked
}
pub(super) fn tooltip() {
    with_app(|a| {
        platform::kill_timer(a.hwnd, TIMER_TOOLTIP);
        a.search.fire_tooltip();
        changed(a, true);
    });
}
unsafe extern "system" fn subclass(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    if matches!(
        msg,
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_KEYDOWN | WM_SYSKEYDOWN | WM_CHAR
    ) {
        with_app(App::hide_search_tooltip);
    }
    match msg {
        WM_KEYDOWN | WM_SYSKEYDOWN if handle_key(hwnd, msg, wp, lp) => return LRESULT(0),
        WM_KEYDOWN if !edit::composing(hwnd) && matches!(wp.0, 13 | 27 | 40) => {
            // SAFETY: current-thread key-state and live EDIT parent; asynchronous key.
            unsafe {
                let key = if wp.0 == 13 && GetKeyState(VK_CONTROL.0 as i32) < 0 {
                    113
                } else {
                    wp.0
                };
                let _ = PostMessageW(
                    GetParent(hwnd).unwrap_or_default(),
                    WM_SEARCH,
                    WPARAM(key),
                    LPARAM(0),
                );
            }
            return LRESULT(0);
        }
        WM_CHAR | WM_SYSCHAR if suppress_char(hwnd, msg, wp, lp) => return LRESULT(0),
        WM_CHAR if matches!(wp.0, 13 | 27) => return LRESULT(0),
        WM_KILLFOCUS => {
            with_app(|a| {
                a.search.focused = false;
                a.schedule_search_sync();
            });
        }
        WM_NCDESTROY => {
            // SAFETY: remove our exact subclass at final child destruction.
            unsafe {
                let _ = RemoveWindowSubclass(hwnd, Some(subclass), 1);
            }
        }
        _ => {}
    }
    // SAFETY: unchanged message on the EDIT thread; native IME stays with EDIT.
    unsafe { DefSubclassProc(hwnd, msg, wp, lp) }
}
#[cfg(not(feature = "release"))]
pub(super) fn run_pending_test() {
    let step = with_app(|a| a.search.pending_test.take()).flatten();
    let Some(step) = step else { return };
    if let Some(target) = step.strip_prefix("click:") {
        let point = with_app(|a| {
            let scale = a.g.dpi().max(96.0) / 96.0;
            let r = match target {
                "box" => a.search.rect.map(|v| v * scale),
                "content" | "empty" => a.win.active().views.active().body(),
                "tab" => a
                    .tabs
                    .layout
                    .tabs
                    .get(a.win.panes.active_tab)?
                    .map(|v| v * scale),
                "preview" => a.win.active().preview.test_rect()?.map(|v| v * scale),
                "sidebar" | "breadcrumb" => {
                    let r = if target == "sidebar" {
                        a.sidebar_columns().sidebar
                    } else {
                        a.ui.rects.get(a.ui.path)?
                    };
                    [r.left as f32, r.top as f32, r.right as f32, r.bottom as f32]
                }
                _ => return None,
            };
            if r[0] >= r[2] || r[1] >= r[3] {
                return None;
            }
            let point = match target {
                "empty" => [r[2] - 4.0, r[3] - 4.0],
                "sidebar" => [(r[0] + r[2]) * 0.5, r[3] - 4.0],
                "tab" => [r[0] + 16.0 * scale, (r[1] + r[3]) * 0.5],
                _ => [(r[0] + r[2]) * 0.5, (r[1] + r[3]) * 0.5],
            };
            Some((a.hwnd, point))
        })
        .flatten();
        if let Some((hwnd, [x, y])) = point {
            let lp = LPARAM(
                (((y.round() as i16 as u16 as u32) << 16) | x.round() as i16 as u16 as u32)
                    as isize,
            );
            // SAFETY: synthetic mouse messages only to our own Dev HWND; same
            // WndProc path as real clicks, no cursor movement / real input.
            unsafe {
                let _ = PostMessageW(hwnd, WM_LBUTTONDOWN, WPARAM(1), lp);
                let _ = PostMessageW(hwnd, WM_LBUTTONUP, WPARAM(0), lp);
            }
        }
    } else if step == "hover" {
        if let Some(lp) = with_app(|a| {
            let s = a.g.dpi().max(96.0) / 96.0;
            let x = ((a.search.rect[0] + a.search.rect[2]) * s * 0.5).round() as u16;
            let y = ((a.search.rect[1] + a.search.rect[3]) * s * 0.5).round() as u16;
            LPARAM(((u32::from(y) << 16) | u32::from(x)) as isize)
        }) {
            pointer(WM_MOUSEMOVE, lp);
        }
    } else if step == "leave" {
        pointer(WM_MOUSELEAVE, LPARAM(0));
    } else if let Some(text) = step.strip_prefix("computer:") {
        if let Some(window) = with_app(|a| a.no) {
            hub::deliver(window, hub::Forward::SearchComputer(text.to_owned()));
        }
    } else if let Some(text) = step.strip_prefix("type:") {
        focus();
        sync();
        let host = with_app(|a| a.search.edit.as_ref().map(|e| e.hwnd)).flatten();
        if let Some(host) = host {
            let text: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
            // SAFETY: own test EDIT, terminated string; no real input injected.
            unsafe {
                let _ = SetWindowTextW(host, PCWSTR(text.as_ptr()));
            }
            apply_text();
        }
    } else if let Some(name) = step.strip_prefix("key:") {
        let code = match name {
            "Enter" => 13,
            "Esc" => 27,
            "Down" => 40,
            "CtrlEnter" => 113,
            _ => return,
        };
        apply_text();
        key(code);
    } else if step == "state" {
        // SAFETY: read-only focus query on the owning UI thread.
        let native = unsafe { GetFocus() };
        with_app(|a| {
            let pane = a.win.active();
            record(
                &a.diag,
                "search_state",
                &[
                    ("pane", &pane.id.0.to_string()),
                    ("generation", &pane.search.generation.to_string()),
                    ("query", &pane.search.text),
                    ("source", pane.search.source),
                    ("root", &pane.search.scope.diagnostic_label()),
                    ("active", &pane.search.active().to_string()),
                    ("rows", &pane.model.indices.len().to_string()),
                    ("snapshots", &pane.search.snapshots_received.to_string()),
                    ("row_applies", &pane.search.rows_applied.to_string()),
                    ("entries", &pane.search.entries.to_string()),
                    ("distinct", &pane.search.distinct.to_string()),
                    ("done", &pane.search.done.to_string()),
                    ("capped", &pane.search.capped.to_string()),
                    ("status", &pane.search.status),
                    ("bytes", &worker::working_set().to_string()),
                    ("edit_created", &a.search.edit.is_some().to_string()),
                    ("edit_focused", &a.search.focused.to_string()),
                    (
                        "native_search_focused",
                        &(a.search.edit_hwnd() == Some(native)).to_string(),
                    ),
                    (
                        "native_address_focused",
                        &a.edit
                            .as_ref()
                            .is_some_and(|e| e.hwnd == native)
                            .to_string(),
                    ),
                    (
                        "native_filter_focused",
                        &a.filter_edit
                            .as_ref()
                            .is_some_and(|e| e.hwnd == native)
                            .to_string(),
                    ),
                    ("native_main_focused", &(native == a.hwnd).to_string()),
                    (
                        "content_focused",
                        &(a.ui.input.focused == Some(a.ui.content)).to_string(),
                    ),
                    ("tooltip_visible", &a.search.show_tooltip.to_string()),
                    ("selection", &format!("{:?}", pane.model.selection)),
                ],
            );
        });
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compact_controls_fit_text_and_icons_at_maximum_zoom() {
        use oriel_core::view_mode::{Density, Metrics, MAX_ZOOM};
        let engine = oriel_render::TextEngine::new().unwrap();
        for density in Density::ALL {
            let m = Metrics::new(density.spacing(), MAX_ZOOM);
            for (label, style, size) in [
                ("Folder \u{6587}\u{4ef6}", TextStyle::Name, m.address_font()),
                (
                    "Search \u{641c}\u{7d22}",
                    TextStyle::Name,
                    m.chrome_font(FONT_DIP),
                ),
                ("\u{e80f}", TextStyle::Icon, m.address_icon_font()),
                ("\u{e8f4}", TextStyle::Icon, m.chrome_font(16.)),
            ] {
                let text = label.encode_utf16().collect::<Vec<_>>();
                let layout = engine
                    .layout_sized(&text, 180., 28., style, false, Some(size))
                    .unwrap();
                let [_, top, _, bottom] = layout.bounds();
                assert!(
                    top >= 0. && bottom <= 28.,
                    "{label} {size}: {top}..{bottom}"
                );
            }
        }
    }
    #[test]
    fn narrow_search_label_and_edit_fit_at_three_font_sizes() {
        use crate::command_bar::{BarLayout, BarMode};
        use oriel_core::view_mode::{Metrics, MAX_ZOOM};
        let engine = oriel_render::TextEngine::new().unwrap();
        let label = "搜索 Search".encode_utf16().collect::<Vec<_>>();
        for zoom in [0., 2., MAX_ZOOM] {
            let font = Metrics::new(0., zoom).chrome_font(FONT_DIP);
            for dpi in [96, 120, 144, 192] {
                let scale = dpi as f32 / 96.;
                for (row_width, expanded, expected) in
                    [(500., false, 60.), (700., false, 110.), (500., true, 220.)]
                {
                    let bar = BarLayout::for_row(
                        [206., 76., 206. + row_width, 110.],
                        BarMode::FolderOrHome,
                        false,
                        None,
                        expanded,
                    );
                    let [l, t, r, b] = bar.search;
                    assert_eq!(r - l, expected);
                    let lens_end =
                        l + theme::metrics::FIELD_PADDING + theme::metrics::SEARCH_ICON_SIZE;
                    assert!(lens_end < l + TEXT_LEFT);
                    let width = r - l - TEXT_LEFT - theme::metrics::FIELD_PADDING;
                    let layout = engine
                        .layout_sized(&label, width, b - t, TextStyle::Name, false, Some(font))
                        .unwrap();
                    assert!(layout.width() > 0. && layout.width() <= width);
                    let [_, top, _, bottom] = layout.bounds();
                    assert!(top >= 0. && bottom <= b - t);
                    let [left, top, right, bottom] = bar.search.map(|v| (v * scale).round() as i32);
                    let outer = Rect {
                        left,
                        top,
                        right,
                        bottom,
                    };
                    let line = edit::line_rect(outer, dpi, (font * scale).ceil() as i32, TEXT_LEFT);
                    assert!(
                        line.left > (lens_end * scale).round() as i32
                            && line.right < right
                            && line.top > top
                            && line.bottom < bottom
                    );
                    assert!(((line.right - line.left) as f32 - width * scale).abs() <= 1.);
                }
            }
        }
    }

    #[test]
    fn search_aligns_with_command_buttons_in_both_layouts() {
        for (top, bottom, split) in [(76., 110., false), (40., 74., true)] {
            let row = [206., top, 1000., bottom];
            let bar = crate::command_bar::BarLayout::for_row(
                row,
                crate::command_bar::BarMode::FolderOrHome,
                split,
                None,
                false,
            );
            let [left, y, right, end] = bar.search;
            assert_eq!((left, right), (882., 992.));
            let button = bar.rect(crate::command_bar::BarHit::DirectMiller).unwrap();
            assert_eq!((y, end), (button[1], button[3]));
        }
    }
    #[test]
    fn search_expands_over_buttons_for_focus_or_text_only() {
        use crate::command_bar::{BarHit, BarLayout, BarMode};
        for width in [72., 164., 500., 700.] {
            let row = [100., 0., 100. + width, 34.];
            let layout = |state: &State, query: &str| {
                BarLayout::for_row(
                    row,
                    BarMode::FolderOrHome,
                    false,
                    None,
                    state.expanded(query),
                )
            };
            let mut state = State::default();
            let idle = layout(&state, "");
            let last = if width >= 585. {
                BarHit::Preview
            } else {
                BarHit::Overflow
            };
            let [x, y, ..] = idle.rect(last).unwrap();
            assert_eq!(idle.hit(x + 15., y + 12.), Some(last));
            state.focus = true;
            let active = layout(&state, "");
            assert_eq!(active.search[2] - active.search[0], (width - 16.).min(220.));
            assert_eq!(active.viewport, idle.viewport);
            assert_eq!(active.overflow, idle.overflow);
            assert_eq!(active.rect(last), idle.rect(last));
            assert_eq!(active.hit(x + 15., y + 12.), None);
            state.focus = false;
            state.focused = true;
            assert_eq!(layout(&state, "").search, active.search);
            state.release_focus();
            assert_eq!(layout(&state, "中文").search, active.search);
            assert_eq!(layout(&state, "").search, idle.search);
        }
    }

    #[test]
    fn unfocused_label_color_distinguishes_query_placeholder_and_disabled() {
        assert_eq!(
            label_color(true, ""),
            crate::theme::palette().text_secondary.rgb
        );
        assert_eq!(
            label_color(true, "report"),
            crate::theme::palette().text_primary.rgb
        );
        assert_eq!(
            label_color(false, ""),
            crate::theme::palette().text_disabled.rgb
        );
        assert_eq!(
            label_color(false, "report"),
            crate::theme::palette().text_disabled.rgb
        );
    }
    #[test]
    fn outside_click_releases_pending_focus_and_dismissed_tooltip_ignores_queued_timer() {
        let mut state = State {
            focus: true,
            focused: true,
            synced_text: "report".into(),
            hover: true,
            tooltip_pending: true,
            ..Default::default()
        };
        state.fire_tooltip();
        assert!(state.show_tooltip);
        state.release_focus();
        state.dismiss_tooltip();
        state.fire_tooltip(); // A WM_TIMER can already be queued when killed.
        assert!(!state.focus && !state.focused && !state.show_tooltip);
        assert_eq!(state.synced_text, "report");
    }
    #[test]
    fn box_keys() {
        for (key, empty, expected) in [
            (13, false, Action::List),
            (13, true, Action::Cancel),
            (27, false, Action::Cancel),
            (27, true, Action::Cancel),
            (40, false, Action::List),
            (40, true, Action::List),
            (113, false, Action::Root),
            (113, true, Action::Cancel),
        ] {
            assert_eq!(key_action(key, empty), expected);
        }
    }
}
