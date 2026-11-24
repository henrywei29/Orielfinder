//! Window-wide preview worker wake: WM_APP+61. Window-wide debounce/progress timer: 30.
use super::*;
use crate::{
    demo::Slot,
    pane::special::Location,
    views::ViewMode,
    workspace::{PaneId, Workspace},
};
use oriel_preview::{Debounce, Selection, Surface, Visibility};
use std::{path::PathBuf, sync::atomic::AtomicBool, time::Instant};

mod panel;
pub(super) use panel::{message, Drag};
#[cfg(not(feature = "release"))]
mod test_hook;
mod worker;
pub(crate) use worker::Worker;
pub(super) const WM_PREVIEW_READY: u32 = WM_APP + 61;
pub(super) const TIMER_PREVIEW: usize = 30;
pub(super) const PREVIEW_GLYPH: u16 = 0xE8A0;

const LEFT_WIDTH: &str = "LeftPreviewWidth";
const RIGHT_WIDTH: &str = "RightPreviewWidth";

fn width_key(slot: Slot) -> &'static str {
    if slot == Slot::Right {
        RIGHT_WIDTH
    } else {
        LEFT_WIDTH
    }
}

pub(super) fn default_enabled(settings: &Settings) -> bool {
    #[cfg(not(feature = "release"))]
    match std::env::var("ORIEL_DEV_PREVIEW").as_deref() {
        Ok("0") => return false,
        Ok("1") => return true,
        _ => (),
    }
    settings.bool_value("DefaultPreviewEnabled").unwrap_or(true)
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Source {
    column: Option<usize>,
    row: Option<u32>,
    listing: u64,
    text: u64,
    show_hidden: bool,
    show_hex: bool,
}

pub(crate) struct State {
    pub enabled: bool,
    visibility: Visibility,
    source: Option<Source>,
    root: PathBuf,
    target: Option<worker::Target>,
    debounce: Debounce,
    cancel: Option<Arc<AtomicBool>>,
    result: Option<worker::PreviewResult>,
    pending_paint: bool,
    toggle_at: Option<Instant>,
    rect: Option<[f32; 4]>,
    scroll: f32,
    focused: bool,
    focused_row: Option<usize>,
    layouts: Option<panel::Layouts>,
}

impl State {
    pub fn new(settings: &Settings) -> Self {
        Self {
            enabled: default_enabled(settings),
            visibility: Visibility::Collapsed,
            source: None,
            root: PathBuf::new(),
            target: None,
            debounce: Debounce::default(),
            cancel: None,
            result: None,
            pending_paint: false,
            toggle_at: None,
            rect: None,
            scroll: 0.0,
            focused: false,
            focused_row: None,
            layouts: None,
        }
    }

    pub fn clear(&mut self) {
        self.clear_content();
        self.debounce.change(0, false);
    }

    fn clear_content(&mut self) {
        if let Some(cancel) = self.cancel.take() {
            cancel.store(true, Ordering::Release);
        }
        self.source = None;
        self.target = None;
        if self.result.take().is_some() {
            self.layouts = None;
        }
        self.pending_paint = false;
        self.scroll = 0.0;
        self.blur();
    }

    pub fn blur(&mut self) {
        self.focused = false;
        self.focused_row = None;
    }

    pub fn visible(&self) -> bool {
        !matches!(self.visibility, Visibility::Collapsed | Visibility::Inert)
    }

    pub fn split_rect(&mut self, mut rect: [f32; 4], scale: f32, saved: Option<f64>) -> [f32; 4] {
        if !self.visible() {
            self.rect = None;
            return rect;
        }
        // Keep the saved width independent of the space available in a small pane.
        let width = oriel_preview::width(saved.map(|value| value as f32));
        let total = rect[2] - rect[0];
        let available = (total - 2.0 * scale).max(0.0);
        let panel_width = (width * scale).min(available);
        let x = rect[2] - panel_width;
        self.rect = Some([x, rect[1], rect[2], rect[3]].map(|v| v / scale));
        self.clamp_scroll();
        rect[2] = (x - 2.0 * scale).max(rect[0]);
        rect
    }

    #[cfg(not(feature = "release"))]
    fn busy(&self) -> bool {
        self.debounce.deadline().is_some() || self.cancel.is_some() || self.pending_paint
    }
}

impl Drop for State {
    fn drop(&mut self) {
        if let Some(cancel) = &self.cancel {
            cancel.store(true, Ordering::Release);
        }
    }
}

impl Pane<'_> {
    pub(crate) fn preview_list_rect(
        &mut self,
        ctx: &PaneContext<'_>,
        rect: [f32; 4],
        scale: f32,
    ) -> [f32; 4] {
        let slot = ctx.ui.slot_of(ctx.ui.content).unwrap_or(Slot::Single);
        if matches!(slot, Slot::Multi(_)) {
            self.s.preview.rect = None;
            return rect;
        }
        self.s
            .preview
            .split_rect(rect, scale, ctx.settings.number_value(width_key(slot)))
    }

    fn sync_preview(&mut self, ctx: &mut PaneContext<'_>, surface: Surface, now: u64) -> bool {
        let state = &mut self.s.preview;
        let column = matches!(surface, Surface::Miller)
            .then(|| self.s.views.miller.column_count().checked_sub(1))
            .flatten();
        let model = if matches!(surface, Surface::Miller) {
            column.and_then(|index| self.s.views.miller.model_at(&self.s.model, index))
        } else {
            Some(&self.s.model)
        }
        .filter(|_| self.s.navigation.loading.is_none());
        let row = model.and_then(|model| {
            model
                .selection
                .focus
                .filter(|id| model.selection.selected.contains(id))
                .or_else(|| model.selected_items().next())
        });
        let selection = match row.and_then(|id| model?.entry(id)) {
            Some(entry) if entry.is_dir() => Selection::Folder,
            Some(_) => Selection::File,
            None => Selection::Empty,
        };
        let folder_info = ctx
            .settings
            .bool_value("PreviewShowFolderInfo")
            .unwrap_or(false);
        let visibility = oriel_preview::visibility(surface, selection, state.enabled, folder_info);
        let was_visible = state.visible();
        state.visibility = visibility;
        let resized = was_visible != state.visible();
        if !state.visible() {
            state.rect = None;
        }
        let request_model = model.filter(|m| m.listing.is_some()).filter(|_| {
            matches!(visibility, Visibility::Item | Visibility::CurrentFolder) && ctx.first_frame
        });
        let source = request_model.map(|m| Source {
            column,
            row,
            listing: m.listing_generation,
            text: m.text_generation,
            show_hidden: m.show_hidden,
            show_hex: ctx.settings.bool_value("ShowHexPreview").unwrap_or(false),
        });
        if state.source != source || request_model.is_some_and(|m| state.root != m.root) {
            state.clear_content();
            state.source = source;
            if let Some(m) = request_model {
                state.root.clone_from(&m.root);
                let path = match visibility {
                    Visibility::CurrentFolder => Some(m.root.clone()),
                    _ => row.and_then(|id| m.path_of(id)),
                };
                state.target = path.map(|path| worker::Target {
                    path,
                    folder: selection != Selection::File,
                    show_hidden: m.show_hidden,
                });
            }
            state.debounce.change(now, state.target.is_some());
            ctx.changed(true);
        }
        resized
    }
}

impl App {
    pub(super) fn preview_surface(&self, id: PaneId) -> Surface {
        let Some(pane) = self.win.panes.get(id) else {
            return Surface::Multi;
        };
        if self.tool.is_some() || pane.log_page.open {
            return Surface::Log;
        }
        if matches!(
            self.win.panes.active_tab().workspace,
            Workspace::Multi { .. }
        ) {
            return Surface::Multi;
        }
        match pane.location {
            Location::RecycleBin => Surface::Bin,
            Location::Home => Surface::Home,
            Location::Folder => match pane.views.mode {
                ViewMode::MillerColumns => Surface::Miller,
                ViewMode::Details => Surface::Details,
                ViewMode::List => Surface::List,
                ViewMode::Settings => Surface::Settings,
                ViewMode::ActionLog => Surface::Log,
                ViewMode::Home => Surface::Home,
                ViewMode::RecycleBin => Surface::Bin,
                _ => Surface::Icon,
            },
        }
    }

    fn preview_slots(&self) -> [Option<PaneId>; 2] {
        let workspace = &self.win.panes.active_tab().workspace;
        if self.tool.is_some() || matches!(workspace, Workspace::Multi { .. }) {
            return [None, None];
        }
        std::array::from_fn(|index| workspace.pane_at_index(index))
    }

    fn preview_now(&self) -> u64 {
        self.first_frame_at
            .map_or(0, |started| started.elapsed().as_millis() as u64)
    }

    pub(super) fn refresh_preview_inputs(&mut self) {
        if self.closing {
            return;
        }
        let now = self.preview_now();
        let slots = self.preview_slots();
        for id in self.win.preview_slots.into_iter().flatten() {
            if !slots.contains(&Some(id)) {
                if let Some(pane) = self.win.panes.get_mut(id) {
                    pane.preview.clear();
                    pane.preview.visibility = Visibility::Inert;
                    pane.preview.rect = None;
                }
            }
        }
        self.win.preview_slots = slots;
        for id in slots.into_iter().flatten() {
            let surface = self.preview_surface(id);
            let slot = self.slot_of(id);
            self.on_pane(id, |pane, ctx| {
                let resized = pane.sync_preview(ctx, surface, now);
                if resized {
                    pane.layout(ctx);
                }
                if slot != Slot::Single {
                    ctx.ui.set_preview_button(!matches!(
                        pane.s.preview.visibility,
                        Visibility::Inert
                    ));
                }
            });
        }
    }

    pub(super) fn prepare_preview(&mut self) {
        if let Some(engine) = self.text.as_ref() {
            for id in self.win.preview_slots.into_iter().flatten() {
                if let Some(pane) = self.win.panes.get_mut(id) {
                    pane.preview.prepare(engine, pane.model.strings);
                }
            }
        }
        self.arm_preview_timer();
    }

    fn arm_preview_timer(&mut self) {
        if !self.first_frame {
            return;
        }
        let now = self.preview_now();
        let next = self
            .win
            .preview_slots
            .into_iter()
            .flatten()
            .filter_map(|id| self.win.panes.get(id))
            .filter_map(|pane| {
                let preview = &pane.preview;
                if preview.cancel.is_some() {
                    Some(
                        self.win
                            .preview_timer
                            .filter(|&deadline| deadline > now)
                            .map_or(now + 33, |deadline| deadline.min(now + 33)),
                    )
                } else {
                    preview.debounce.deadline()
                }
            })
            .min();
        // Store the absolute debounce deadline so an unchanged frame never
        // restarts the timer. A loading timer requests only a repaint.
        if self.win.preview_timer != next {
            self.win.preview_timer = next;
            if let Some(next) = next {
                platform::set_timer(
                    self.hwnd,
                    TIMER_PREVIEW,
                    next.saturating_sub(now).max(1) as u32,
                );
            } else {
                platform::kill_timer(self.hwnd, TIMER_PREVIEW);
            }
        }
    }

    pub(super) fn preview_tick(&mut self) {
        platform::kill_timer(self.hwnd, TIMER_PREVIEW);
        self.win.preview_timer = None;
        if self.closing {
            return;
        }
        self.refresh_preview_inputs();
        let now = self.preview_now();
        let mut repaint = false;
        for id in self.win.preview_slots.into_iter().flatten() {
            let Some(pane) = self.win.panes.get_mut(id) else {
                continue;
            };
            let p = &mut pane.preview;
            repaint |= p.cancel.is_some();
            let Some(generation) = p.debounce.fire(now) else {
                continue;
            };
            let Some(target) = p.target.clone() else {
                continue;
            };
            let cancel = Arc::new(AtomicBool::new(false));
            let request = worker::Request {
                pane: id,
                generation,
                target,
                show_hex: p.source.is_some_and(|source| source.show_hex),
                cancel: cancel.clone(),
                started: Instant::now(),
            };
            if self.win.services.preview.send(&self.window_slot, request) {
                p.cancel = Some(cancel);
                #[cfg(not(feature = "release"))]
                if let Some(bench) = &mut self.hold_bench {
                    bench.preview_request(id, generation);
                }
                record(
                    &self.diag,
                    "preview_request",
                    &[
                        ("pane", &id.0.to_string()),
                        ("gen", &generation.to_string()),
                    ],
                );
                repaint = true;
            } else {
                error(&self.diag, "preview worker unavailable");
            }
        }
        self.arm_preview_timer();
        changed(self, repaint);
    }

    pub(super) fn preview_ready(&mut self) {
        if self.closing {
            return;
        }
        self.refresh_preview_inputs();
        let mut repaint = false;
        while let Some(mut result) = self.win.services.preview.receive() {
            let id = result.request.pane;
            if !self.win.preview_slots.contains(&Some(id)) {
                continue;
            }
            let Some(pane) = self.win.panes.get_mut(id) else {
                continue;
            };
            let p = &mut pane.preview;
            if p.debounce.accepts(result.request.generation)
                && p.cancel
                    .as_ref()
                    .is_some_and(|cancel| Arc::ptr_eq(cancel, &result.request.cancel))
            {
                p.cancel = None;
                let ext: Vec<_> = result
                    .path
                    .extension()
                    .into_iter()
                    .flat_map(OsStrExt::encode_wide)
                    .collect();
                result.values[0] = pane
                    .model
                    .strings
                    .file_type(&ext, result.request.target.folder);
                p.result = Some(result);
                p.layouts = None;
                p.pending_paint = true;
                repaint = true;
            }
        }
        self.arm_preview_timer();
        changed(self, repaint);
    }

    pub(super) fn preview_painted(&mut self) {
        for id in self.win.preview_slots.into_iter().flatten() {
            let Some(pane) = self.win.panes.get_mut(id) else {
                continue;
            };
            let p = &mut pane.preview;
            if p.rect.is_some() && p.layouts.is_some() && std::mem::take(&mut p.pending_paint) {
                if let Some(r) = &p.result {
                    let kind = format!("{:?}", r.kind());
                    let ms = elapsed_ms(r.request.started);
                    #[cfg(not(feature = "release"))]
                    if let Some(bench) = &mut self.hold_bench {
                        bench.preview_ready(id, r.request.generation, &kind, &ms);
                    }
                    record(
                        &self.diag,
                        "preview_ready",
                        &[
                            ("pane", &id.0.to_string()),
                            ("gen", &r.request.generation.to_string()),
                            ("type", &kind),
                            ("ms", &ms),
                        ],
                    );
                }
            }
            if let Some(started) = p.toggle_at.take() {
                record(
                    &self.diag,
                    "preview_toggle",
                    &[
                        ("pane", &id.0.to_string()),
                        ("enabled", &p.enabled.to_string()),
                        ("visible", &p.visible().to_string()),
                        ("ms", &elapsed_ms(started)),
                    ],
                );
            }
        }
    }

    pub(super) fn toggle_preview(&mut self, id: PaneId) {
        if !self.preview_slots().contains(&Some(id))
            || matches!(
                self.preview_surface(id),
                Surface::Home | Surface::Bin | Surface::Log | Surface::Settings | Surface::Multi
            )
        {
            return;
        }
        if let Some(pane) = self.win.panes.get_mut(id) {
            pane.preview.enabled = !pane.preview.enabled;
            pane.preview.toggle_at = Some(Instant::now());
        }
        self.refresh_preview_inputs();
        self.sync_toolbar_state();
        changed(self, true);
    }

    pub(super) fn split_preview(&mut self, left: PaneId, right: PaneId, entering: bool) {
        let enabled = oriel_preview::split_enabled(entering, default_enabled(&self.settings));
        for (id, enabled) in [left, right].into_iter().zip(enabled) {
            if let Some(pane) = self.win.panes.get_mut(id) {
                pane.preview.clear();
                pane.preview.enabled = enabled;
            }
        }
        self.refresh_preview_inputs();
        self.arm_preview_timer();
    }

    fn resize_preview(&mut self, id: PaneId, width: f32) {
        if !self.preview_slots().contains(&Some(id))
            || !self
                .win
                .panes
                .get(id)
                .is_some_and(|pane| pane.preview.rect.is_some())
        {
            return;
        }
        let key = width_key(self.slot_of(id));
        let previous = self.settings.number_value(key);
        let width = oriel_preview::remember_width(
            oriel_preview::width(previous.map(|v| v as f32)),
            width.max(320.0),
        );
        if previous == Some(f64::from(width)) {
            return;
        }
        // The existing close path saves the window's dirty keys with save_merged.
        self.settings.set_number(key, f64::from(width));
        self.on_pane(id, |pane, ctx| pane.layout(ctx));
        changed(self, true);
    }
}

fn elapsed_ms(started: Instant) -> String {
    format!("{:.3}", started.elapsed().as_secs_f64() * 1000.0)
}
