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

mod ansi;
mod hash;
mod image;
mod panel;
mod payload;
mod viewport;
pub(super) use panel::{message, Drag};
use payload::{HashState, Payload, Update};
#[cfg(not(feature = "release"))]
mod test_hook;
mod worker;
pub(crate) use worker::Worker;
pub(super) const WM_PREVIEW_READY: u32 = WM_APP + 61;
pub(super) const TIMER_PREVIEW: usize = 30;
pub(super) const TIMER_HASH_COPY: usize = 33;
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
    show_hash: bool,
    icon_size: oriel_shell::IconSize,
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
    viewport: viewport::Viewport,
    pending_highlight: Option<Vec<payload::ColorSpan>>,
    text_focused: bool,
    hash_copied_until: Option<u64>,
    zoom_modifier: u8,
    dark: bool,
    image_view: Option<oriel_preview::zoom::View>,
    hires: image::HiRes,
    hires_cancel: Option<Arc<AtomicBool>>,
    image_labels: Option<image::ImageLabels>,
    /// Zoom / pan input waiting for its frame (`preview_zoom_frame`).
    zoom_at: Option<Instant>,
    font: Option<image::FontBlock>,
    /// Pixel buffers of dropped images; the renderer's bitmap cache only sweeps past 1024
    /// entries, so `prepare_preview` releases these device bitmaps explicitly.
    retired: Vec<Arc<[u8]>>,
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
            viewport: viewport::Viewport::default(),
            pending_highlight: None,
            text_focused: false,
            hash_copied_until: None,
            zoom_modifier: 0,
            dark: false,
            image_view: None,
            hires: image::HiRes::None,
            hires_cancel: None,
            image_labels: None,
            zoom_at: None,
            font: None,
            retired: Vec::new(),
        }
    }

    pub fn clear(&mut self) {
        self.clear_content();
        self.debounce.change(0, false);
    }

    fn clear_content(&mut self) {
        self.retire_pixels();
        if let Some(cancel) = self.cancel.take() {
            cancel.store(true, Ordering::Release);
        }
        self.source = None;
        self.target = None;
        if self.result.take().is_some() {
            self.layouts = None;
        }
        self.pending_paint = false;
        self.pending_highlight = None;
        self.viewport = viewport::Viewport::default();
        self.hash_copied_until = None;
        self.scroll = 0.0;
        self.release_image();
        self.blur();
    }

    /// Queues the shown image's pixel buffers (fit and high-resolution) for release.
    fn retire_pixels(&mut self) {
        if let Some(Payload::Image(image)) = self.result.as_ref().map(|r| &r.payload) {
            self.retired.push(image.bitmap.pixels.clone());
        }
        if let image::HiRes::Ready(bitmap) = &self.hires {
            self.retired.push(bitmap.pixels.clone());
        }
    }

    /// Drops the image / font resources of the previous result (the high-resolution
    /// decode is released on every selection change — working-set budget).
    fn release_image(&mut self) {
        if let Some(cancel) = self.hires_cancel.take() {
            cancel.store(true, Ordering::Release);
        }
        self.image_view = None;
        self.hires = image::HiRes::None;
        self.zoom_at = None;
        self.font = None;
    }

    fn highlight(&mut self, spans: Vec<payload::ColorSpan>) {
        if let Some(Payload::Text(text)) = self.result.as_mut().map(|result| &mut result.payload) {
            text.spans = spans;
        }
    }

    pub fn blur(&mut self) {
        self.focused = false;
        self.focused_row = None;
        self.text_focused = false;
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
        for cancel in [&self.cancel, &self.hires_cancel].into_iter().flatten() {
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
        state.zoom_modifier = match ctx.settings.number_value("PreviewZoomModifier") {
            Some(1.0) => 1,
            Some(2.0) => 2,
            _ => 0,
        };
        let source = request_model.map(|m| Source {
            column,
            row,
            listing: m.listing_generation,
            text: m.text_generation,
            show_hidden: selection != Selection::File && m.show_hidden,
            show_hex: ctx.settings.bool_value("ShowHexPreview").unwrap_or(false),
            show_hash: ctx.settings.bool_value("ShowFileHash").unwrap_or(false),
            icon_size: oriel_shell::IconSize::from_scale(f64::from(ctx.g.dpi()) / 96.0),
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
                    for pixels in std::mem::take(&mut pane.preview.retired) {
                        self.g.release_bitmap(&pixels);
                    }
                    pane.preview.visibility = Visibility::Inert;
                    pane.preview.rect = None;
                }
            }
        }
        self.win.preview_slots = slots;
        let dark = self.win.preview_theme.unwrap_or(false);
        for id in slots.into_iter().flatten() {
            let surface = self.preview_surface(id);
            let slot = self.slot_of(id);
            self.on_pane(id, |pane, ctx| {
                pane.s.preview.dark = dark;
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
        if self.first_frame
            && self.win.preview_theme.is_none()
            && self.win.preview_slots.into_iter().flatten().any(|id| {
                self.win
                    .panes
                    .get(id)
                    .is_some_and(|pane| pane.preview.target.is_some())
            })
        {
            self.refresh_preview_theme();
        }
        for id in self.win.preview_slots.into_iter().flatten() {
            if let Some(pane) = self.win.panes.get_mut(id) {
                for pixels in std::mem::take(&mut pane.preview.retired) {
                    self.g.release_bitmap(&pixels);
                }
            }
        }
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
                if preview.cancel.is_some() && preview.result.is_none() {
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
            repaint |= p.cancel.is_some() && p.result.is_none();
            let Some(generation) = p.debounce.fire(now) else {
                continue;
            };
            let (Some(target), Some(source)) = (p.target.clone(), p.source) else {
                continue;
            };
            let cancel = Arc::new(AtomicBool::new(false));
            // First image decode at the panel's fit size (device pixels, never upscaled).
            let scale = self.g.dpi().max(96.0) / 96.0;
            let image_box = p.rect.map_or([1024, 1024], |[left, top, right, bottom]| {
                [
                    ((right - left - 26.0).max(64.0) * scale).ceil() as u32,
                    ((bottom - top).max(64.0) * scale).ceil() as u32,
                ]
            });
            let request = worker::Request {
                pane: id,
                generation,
                target,
                show_hex: source.show_hex,
                show_hash: source.show_hash,
                icon_size: source.icon_size,
                image_box,
                strings: pane.model.strings,
                cancel: cancel.clone(),
                started: Instant::now(),
            };
            let assets = self.win.services.shell.preview_assets();
            if self
                .win
                .services
                .preview
                .send(&self.window_slot, assets, request)
            {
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
        while let Some(message) = self.win.services.preview.receive() {
            let id = message.pane;
            if !self.win.preview_slots.contains(&Some(id)) {
                continue;
            }
            let Some(pane) = self.win.panes.get_mut(id) else {
                continue;
            };
            let p = &mut pane.preview;
            let owner = match message.update {
                Update::HiRes(_) => p.hires_cancel.as_ref(),
                _ => p.cancel.as_ref(),
            };
            if !p.debounce.accepts(message.generation)
                || !owner.is_some_and(|cancel| Arc::ptr_eq(cancel, &message.cancel))
            {
                continue;
            }
            match message.update {
                Update::Loaded(result) => {
                    p.retire_pixels();
                    p.release_image();
                    if let Payload::Image(image) = &result.payload {
                        p.image_view = Some(oriel_preview::zoom::View::new(image.original));
                    }
                    p.result = Some(*result);
                    p.layouts = None;
                    p.pending_paint = true;
                }
                Update::HiRes(bitmap) => {
                    p.hires_cancel = None;
                    p.hires = bitmap.map_or(image::HiRes::Failed, image::HiRes::Ready);
                }
                Update::Highlight(spans) if p.pending_paint => p.pending_highlight = Some(spans),
                Update::Highlight(spans) => p.highlight(spans),
                Update::Hash(hash) => {
                    if let Some(result) = &mut p.result {
                        result.hash = hash;
                        p.layouts = None;
                    }
                }
                Update::Finished => p.cancel = None,
            }
            repaint = true;
        }
        self.arm_preview_timer();
        changed(self, repaint);
    }

    pub(super) fn preview_painted(&mut self) {
        let mut repaint = false;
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
                            ("payload", r.payload.kind()),
                            ("ms", &ms),
                        ],
                    );
                }
            }
            if !p.pending_paint {
                if let Some(spans) = p.pending_highlight.take() {
                    p.highlight(spans);
                    repaint = true;
                }
            }
            if let Some(started) = p.zoom_at.take() {
                record(
                    &self.diag,
                    "preview_zoom_frame",
                    &[("pane", &id.0.to_string()), ("ms", &elapsed_ms(started))],
                );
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
        changed(self, repaint);
    }

    pub(super) fn refresh_preview_theme(&mut self) {
        use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
        if !self.first_frame || self.win.preview_theme_override {
            return;
        }
        let mut light = 1u32;
        let mut size = 4;
        // SAFETY: registry lookup is read-only and the output is one DWORD.
        let _ = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                windows::core::w!(
                    "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"
                ),
                windows::core::w!("AppsUseLightTheme"),
                RRF_RT_REG_DWORD,
                None,
                Some((&mut light as *mut u32).cast()),
                Some(&mut size),
            )
        };
        self.set_preview_dark(light == 0);
    }

    fn set_preview_dark(&mut self, dark: bool) {
        if self.win.preview_theme.replace(dark) == Some(dark) {
            return;
        }
        for id in self.win.preview_slots.into_iter().flatten() {
            if let Some(pane) = self.win.panes.get_mut(id) {
                pane.preview.dark = dark;
            }
        }
        changed(self, true);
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
