//! Window-wide preview worker wake: WM_APP+61. Window-wide debounce/progress timer: 30.
use super::*;
use crate::{
    demo::Slot,
    pane::special::Location,
    views::ViewMode,
    workspace::{PaneId, Workspace},
};
use oriel_preview::{ocr::Notice, Debounce, Selection, Surface, Visibility};
use std::{path::PathBuf, sync::atomic::AtomicBool, time::Instant};

mod ansi;
mod hash;
mod image;
mod image_text;
use image_text::ImageText;
pub(crate) mod media;
pub(crate) mod media_engine;
mod ocr;
mod office;
#[cfg(not(feature = "release"))]
pub(super) use office::in_flight as office_in_flight;
mod panel;
mod payload;
pub(super) mod pdf;
pub(super) mod pdf_edit;
pub(super) mod quicklook;
mod viewport;
pub(super) use panel::{message, ContentDrag, Drag, ScrollDrag};
pub(crate) use payload::{load_media, MediaPayload};
use payload::{HashState, Payload, Update};

pub(in crate::window) fn accessible_page_edit(hwnd: HWND, pane: PaneId) {
    pdf_edit::start(hwnd, pane);
}
#[cfg(not(feature = "release"))]
mod test_hook;
mod worker;
pub(super) use worker::date as remote_date;
pub(crate) use worker::{date, Worker};
pub(super) const WM_PREVIEW_READY: u32 = WM_APP + 61;
pub(crate) const WM_PREVIEW_MEDIA: u32 = WM_APP + 62;
pub(super) const TIMER_PREVIEW: usize = 30;
pub(super) const TIMER_HASH_COPY: usize = 33;
pub(super) const PREVIEW_GLYPH: u16 = 0xE8A0;

fn zoom_modifier(settings: &Settings) -> u8 {
    settings.preview_zoom_modifier()
}
pub(super) fn apply_zoom_preference(app: &mut App) {
    let modifier = zoom_modifier(&app.settings);
    app.each_pane(|p, _| p.s.preview.zoom_modifier = modifier);
    quicklook::apply_zoom_preference(app, modifier);
}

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

#[cfg(not(feature = "release"))]
pub(super) enum MediaScroll {
    Select(std::ffi::OsString),
    Poster,
    FirstFrame,
    Scrolling,
    Failed,
}

#[derive(Clone, Copy)]
enum InputKind {
    #[cfg(not(feature = "release"))]
    Width,
    Drag,
    Scroll,
    HScroll,
    Key,
}

impl InputKind {
    fn label(self) -> &'static str {
        match self {
            #[cfg(not(feature = "release"))]
            Self::Width => "width",
            Self::Drag => "drag",
            Self::Scroll => "scroll",
            Self::HScroll => "hscroll",
            Self::Key => "key",
        }
    }
}

#[derive(Clone, Copy)]
struct InputFrame {
    started: Duration,
    kind: InputKind,
    initial_scale: f32,
    relayout: bool,
}

pub(crate) struct State {
    pub enabled: bool,
    visibility: Visibility,
    source: Option<Source>,
    root: PathBuf,
    target: Option<worker::Target>,
    git_commit: Option<oriel_fs::git::LastCommit>,
    git_commit_path: Option<PathBuf>,
    debounce: Debounce,
    cancel: Option<Arc<AtomicBool>>,
    result: Option<worker::PreviewResult>,
    pending_paint: bool,
    #[cfg(not(feature = "release"))]
    media_details_timing: Option<(Duration, Duration)>,
    #[cfg(not(feature = "release"))]
    selected_at: Option<Instant>,
    toggle_at: Option<Instant>,
    rect: Option<[f32; 4]>,
    scroll: f32,
    metadata_x: f32,
    font_x: f32,
    focused: bool,
    focused_card: Option<panel::ScrollArea>,
    focused_row: Option<usize>,
    layouts: Option<panel::Layouts>,
    viewport: viewport::Viewport,
    pending_highlight: Option<Vec<payload::ColorSpan>>,
    text_focused: bool,
    hash_copied_until: Option<u64>,
    ocr_notice: Option<(Notice, u64)>,
    ocr_status: Option<pdf::Label>,
    zoom_modifier: u8,
    dark: bool,
    image_view: Option<oriel_preview::zoom::View>,
    image_text: Option<ImageText>,
    hires: image::HiRes,
    hires_cancel: Option<Arc<AtomicBool>>,
    image_labels: Option<image::ImageLabels>,
    /// Zoom / pan input waiting for its frame (`preview_zoom_frame`).
    zoom_at: Option<Instant>,
    input_frame: Option<InputFrame>,
    font: Option<image::FontBlock>,
    player: Option<Box<media::PlayerView>>,
    pdf: Option<Box<pdf::Reader>>,
    pdf_drawing: bool,
    office: Option<office::Status>,
    #[cfg(not(feature = "release"))]
    office_paint_at: Option<Instant>,
    /// Pixel buffers of dropped images; the renderer's bitmap cache only sweeps past 1024
    /// entries, so `prepare_preview` releases these device bitmaps explicitly.
    retired: Vec<Arc<[u8]>>,
}

impl State {
    pub(in crate::window) fn keyboard_visible(&self) -> bool {
        self.enabled && self.rect.is_some() && self.visibility != Visibility::Collapsed
    }
    pub(super) fn retheme(&mut self, dark: bool, strings: &'static crate::strings::Strings) {
        self.dark = dark;
        self.relocalize(strings);
        self.viewport.retheme();
        self.font = None;
    }
    pub(super) fn relocalize(&mut self, strings: &'static crate::strings::Strings) {
        if let Some(result) = &mut self.result {
            result.relocalize(strings);
        }
        self.layouts = None;
        self.image_labels = None;
    }
    pub(super) fn git_target(&self) -> Option<PathBuf> {
        if !self.enabled || self.visibility == Visibility::Collapsed {
            return None;
        }
        self.target
            .as_ref()
            .filter(|t| !t.folder)
            .map(|t| t.path.clone())
    }
    pub(super) fn set_git_commit(&mut self, commit: Option<oriel_fs::git::LastCommit>) {
        self.git_commit = commit;
        self.git_commit_path = self.git_target();
        self.layouts = None;
    }
    pub fn new(settings: &Settings) -> Self {
        Self {
            enabled: default_enabled(settings),
            visibility: Visibility::Collapsed,
            source: None,
            root: PathBuf::new(),
            target: None,
            git_commit: None,
            git_commit_path: None,
            debounce: Debounce::default(),
            cancel: None,
            result: None,
            pending_paint: false,
            #[cfg(not(feature = "release"))]
            media_details_timing: None,
            #[cfg(not(feature = "release"))]
            selected_at: None,
            toggle_at: None,
            rect: None,
            scroll: 0.0,
            metadata_x: 0.0,
            font_x: 0.0,
            focused: false,
            focused_card: None,
            focused_row: None,
            layouts: None,
            viewport: viewport::Viewport::default(),
            pending_highlight: None,
            text_focused: false,
            hash_copied_until: None,
            ocr_notice: None,
            ocr_status: None,
            zoom_modifier: zoom_modifier(settings),
            dark: crate::theme::palette().is_dark,
            image_view: None,
            image_text: None,
            hires: image::HiRes::None,
            hires_cancel: None,
            image_labels: None,
            zoom_at: None,
            input_frame: None,
            font: None,
            player: None,
            pdf: None,
            pdf_drawing: false,
            office: None,
            #[cfg(not(feature = "release"))]
            office_paint_at: None,
            retired: Vec::new(),
        }
    }

    pub(super) fn archive_unlocked(&mut self, path: &std::path::Path) {
        if self
            .target
            .as_ref()
            .is_some_and(|t| crate::pane::password::same_archive(&t.path, path))
        {
            self.clear();
        }
    }
    pub fn clear(&mut self) {
        self.input_frame = None;
        self.clear_content();
        self.debounce.change(0, false);
    }

    fn start_input(&self, diag: &SharedDiagnostics, kind: InputKind) -> Option<InputFrame> {
        uia::chrome::invalidate_surface(uia::chrome::Surface::Preview);
        if self.input_frame.is_some() {
            return None;
        }
        let diag = diag.try_borrow().ok()?;
        diag.perf.as_ref()?;
        Some(InputFrame {
            started: diag.clock.elapsed(),
            kind,
            initial_scale: self.scale(),
            relayout: false,
        })
    }

    fn queue_input(&mut self, input: Option<InputFrame>) {
        self.input_frame = self.input_frame.or(input);
    }

    fn clear_content(&mut self) {
        self.retire_pixels();
        self.player = None;
        if pdf::loading(self.target.as_ref()) || self.pdf_drawing {
            self.layouts = None;
        }
        self.pdf_drawing = false;
        self.office = None;
        #[cfg(not(feature = "release"))]
        {
            self.office_paint_at = None;
        }
        if let Some(cancel) = self.cancel.take() {
            cancel.store(true, Ordering::Release);
        }
        self.source = None;
        self.target = None;
        if self.result.take().is_some() {
            self.layouts = None;
        }
        self.pending_paint = false;
        #[cfg(not(feature = "release"))]
        {
            self.media_details_timing = None;
        }
        self.pending_highlight = None;
        self.viewport = viewport::Viewport::default();
        self.hash_copied_until = None;
        self.scroll = 0.0;
        self.metadata_x = 0.0;
        self.font_x = 0.0;
        self.release_image();
        self.blur();
    }

    /// Queues the shown image's pixel buffers (fit and high-resolution) for release.
    fn retire_pixels(&mut self) {
        if let Some(reader) = self.pdf.take() {
            self.retired.extend(reader.pixels().cloned());
        }
        match self.result.as_ref().map(|r| &r.payload) {
            Some(Payload::Image(image)) => self.retired.push(image.bitmap.pixels.clone()),
            Some(Payload::Media(media)) => {
                if let Some(poster) = &media.poster {
                    self.retired.push(poster.pixels.clone());
                }
            }
            _ => (),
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
        self.image_text = None;
        self.ocr_notice = None;
        self.ocr_status = None;
        self.hires = image::HiRes::None;
        self.zoom_at = None;
        self.font = None;
    }

    fn highlight(&mut self, spans: Vec<payload::ColorSpan>) {
        if let Some(Payload::Text(text)) = self.result.as_mut().map(|result| &mut result.payload) {
            text.set_spans(spans);
        }
    }

    fn take_pdf(&mut self, result: &mut worker::PreviewResult) {
        if let Payload::Pdf(loaded) = &mut result.payload {
            self.pdf = loaded
                .take()
                .map(|loaded| Box::new(pdf::Reader::new(*loaded, &result.request)));
        }
    }

    pub(crate) fn close_pdf(&mut self, gfx: &Gfx) {
        if self.pdf.is_some()
            || self.pdf_drawing
            || self.office.is_some()
            || pdf::loading(self.target.as_ref())
        {
            if let Some(cancel) = self.cancel.take() {
                cancel.store(true, Ordering::Release);
            }
        }
        if let Some(reader) = self.pdf.take() {
            for pixels in reader.pixels() {
                gfx.release_bitmap(pixels);
            }
        }
        for pixels in self.retired.drain(..) {
            gfx.release_bitmap(&pixels);
        }
    }

    pub fn blur(&mut self) {
        self.focused = false;
        self.focused_card = None;
        self.focused_row = None;
        self.text_focused = false;
    }

    pub fn visible(&self) -> bool {
        !matches!(self.visibility, Visibility::Collapsed | Visibility::Inert)
    }
    #[cfg(not(feature = "release"))]
    pub(super) fn test_rect(&self) -> Option<[f32; 4]> {
        self.rect
    }

    pub fn split_rect(&mut self, mut rect: [f32; 4], scale: f32, saved: Option<f64>) -> [f32; 4] {
        if !self.visible() {
            self.rect = None;
            return rect;
        }
        // Keep the saved width independent of the space available in a small pane.
        let width = oriel_preview::width(saved.map(|value| value as f32));
        let panel_width = oriel_preview::panel::clamp_width(width, (rect[2] - rect[0]) / scale);
        if panel_width == 0.0 {
            self.rect = None;
            self.blur();
            return rect;
        }
        let x = rect[2] - panel_width * scale;
        let right = rect[2] / scale;
        self.rect = Some([right - panel_width, rect[1] / scale, right, rect[3] / scale]);
        self.clamp_scroll();
        rect[2] = x - oriel_preview::panel::SPLITTER * scale;
        rect
    }

    #[cfg(not(feature = "release"))]
    fn busy(&self) -> bool {
        self.rect.is_some()
            && (self.debounce.deadline().is_some()
                || self.cancel.is_some()
                || self.pending_paint
                || self.image_text.as_ref().is_some_and(ImageText::busy)
                || self
                    .pdf
                    .as_ref()
                    .is_some_and(|reader| reader.busy_for_hook()))
    }
}

impl Drop for State {
    fn drop(&mut self) {
        for cancel in [&self.cancel, &self.hires_cancel].into_iter().flatten() {
            cancel.store(true, Ordering::Release);
        }
    }
}

fn selected_zip(m: &crate::pane::model::FolderModel) -> Option<PathBuf> {
    if m.selection.selected.len() != 1 {
        return None;
    }
    let id = m.selected_items().next()?;
    let e = m.entry(id)?;
    if e.is_dir() || !oriel_core::location::is_browsable_archive_name(&e.name_string(), false) {
        return None;
    }
    oriel_core::location::local_zip_root(&m.path_of(id)?, false)
}
fn miller_preview_column(
    view: &crate::views::miller::Miller,
    current: &crate::pane::model::FolderModel,
) -> Option<usize> {
    let last = view.column_count().checked_sub(1)?;
    let active = view.active_index();
    let model = view.model_at(current, active)?;
    if active != last && selected_zip(model).is_some() {
        return Some(active);
    }
    if let Some(l) = oriel_core::location::archive_location(&model.root) {
        if l.inner().is_empty() && model.selection.selected.is_empty() {
            if let Some(parent) = active.checked_sub(1) {
                if view
                    .model_at(current, parent)
                    .and_then(selected_zip)
                    .as_deref()
                    == Some(model.root.as_path())
                {
                    return Some(parent);
                }
            }
        }
        return Some(active);
    }
    Some(last)
}

impl App {
    pub(super) fn activate_preview_element(&mut self, pane: PaneId, sub: u32) {
        self.focus_preview_region(pane);
        if let Some(control) = sub
            .checked_sub(100)
            .and_then(|i| {
                [
                    pdf::Control::Previous,
                    pdf::Control::Page,
                    pdf::Control::Next,
                    pdf::Control::Out,
                    pdf::Control::Percent,
                    pdf::Control::In,
                    pdf::Control::Fit,
                    pdf::Control::Actual,
                    pdf::Control::Thumbs,
                ]
                .get(i as usize)
            })
            .copied()
        {
            if let Some(reader) = self
                .win
                .panes
                .get_mut(pane)
                .and_then(|p| p.preview.pdf.as_mut())
            {
                reader.control(control);
            }
        } else if sub == 200 {
            let playing = self
                .win
                .panes
                .get(pane)
                .and_then(|p| {
                    let preview = &p.preview;
                    preview
                        .player
                        .as_ref()?
                        .accessibility_control(preview.type_rect()?)
                        .map(|(_, playing)| playing)
                })
                .unwrap_or(false);
            self.preview_media_action(
                pane,
                if playing {
                    media::Action::Pause
                } else {
                    media::Action::Play
                },
            );
        } else if (300..310).contains(&sub) {
            self.focus_preview(pane, Some((sub - 300) as usize));
        } else if sub == 400 {
            self.retry_office_preview(pane);
        } else if sub == 402 {
            self.copy_preview_hash(pane);
        }
        uia::chrome::invalidate_surface(uia::chrome::Surface::Preview);
        changed(self, true);
    }
    pub(super) fn preview_keyboard_focused(&self) -> bool {
        self.win.active().preview.focused
    }
    pub(super) fn focus_preview_keyboard(&mut self) {
        let id = self.win.panes.active_id();
        self.focus_preview_region(id);
        uia::chrome::focus_first(self, uia::chrome::Surface::Preview);
    }
    pub(super) fn preview_elements(&self) -> Vec<uia::chrome::ElementInfo> {
        use oriel_core::catalogue::Key;
        use uia::chrome::{ElementInfo, Surface};
        use windows::Win32::UI::Accessibility::*;
        let mut out = Vec::new();
        for pane in self.win.panes.visible() {
            let Some(p) = self.win.panes.get(pane) else {
                continue;
            };
            let preview = &p.preview;
            let Some(rect) = preview
                .rect
                .filter(|_| preview.enabled && preview.visibility != Visibility::Collapsed)
            else {
                continue;
            };
            let s = p.model.strings;
            let generation = preview.result.as_ref().map_or(0, |r| r.request.generation);
            let name = preview
                .result
                .as_ref()
                .map(|r| format!("{}: {}", s.t(Key::Uia_Preview), r.name))
                .unwrap_or_else(|| s.t(Key::Uia_Preview).into());
            let mut root =
                ElementInfo::new(Surface::Preview, 0, 0, UIA_PaneControlTypeId, name, rect)
                    .scoped(pane, generation);
            root.focusable = true;
            out.push(root);
            for row in preview.accessibility_metadata(s) {
                let mut e = ElementInfo::new(
                    Surface::Preview,
                    0,
                    300 + row.index as u32,
                    UIA_TextControlTypeId,
                    format!("{}: {}", row.name, row.value),
                    row.rect,
                )
                .parent(Surface::Preview, 0, 0)
                .scoped(pane, generation);
                e.value = Some(row.value);
                e.focusable = true;
                e.invoke = true;
                e.focused = preview.focused && preview.focused_row == Some(row.index);
                out.push(e);
            }
            if let Some(rect) = preview.accessibility_retry() {
                let mut e = ElementInfo::new(
                    Surface::Preview,
                    0,
                    400,
                    UIA_ButtonControlTypeId,
                    s.retry,
                    rect,
                )
                .parent(Surface::Preview, 0, 0)
                .scoped(pane, generation);
                e.focusable = true;
                e.invoke = true;
                out.push(e);
            }
            if let Some(rect) = preview.accessibility_hash_button() {
                let mut e = ElementInfo::new(
                    Surface::Preview,
                    0,
                    402,
                    UIA_ButtonControlTypeId,
                    s.preview_copy(),
                    rect,
                )
                .parent(Surface::Preview, 0, 0)
                .scoped(pane, generation);
                e.invoke = true;
                e.focusable = true;
                out.push(e);
            }
            let notice = if let Some(status) = preview.office {
                Some(match status {
                    office::Status::Preparing(stage) => s.office_progress(stage),
                    office::Status::Failed(format, reason) => {
                        s.office_failure(reason.text(format)).into()
                    }
                })
            } else if let Some(result) = &preview.result {
                matches!(result.payload, Payload::Neutral | Payload::Blank)
                    .then(|| s.preview_type(result.kind()).to_owned())
            } else {
                Some(s.preview_empty().to_owned())
            };
            if let Some(notice) = notice {
                out.push(
                    ElementInfo::new(
                        Surface::Preview,
                        0,
                        401,
                        UIA_TextControlTypeId,
                        notice,
                        preview.type_rect().unwrap_or(rect),
                    )
                    .parent(Surface::Preview, 0, 0)
                    .scoped(pane, generation),
                );
            }
            if let Some(result) = &preview.result {
                let ty = match result.payload {
                    Payload::Image(_) => UIA_ImageControlTypeId,
                    Payload::Media(_) => UIA_GroupControlTypeId,
                    Payload::Blank | Payload::Neutral => UIA_TextControlTypeId,
                    _ => UIA_DocumentControlTypeId,
                };
                let mut e = ElementInfo::new(
                    Surface::Preview,
                    1,
                    ty.0 as u32,
                    ty,
                    result.name.clone(),
                    preview.type_rect().unwrap_or(rect),
                )
                .parent(Surface::Preview, 0, 0)
                .scoped(pane, generation);
                e.help = result
                    .values
                    .iter()
                    .filter(|s| !s.is_empty())
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("\n");
                if let Payload::Image(image) = &result.payload {
                    e.help = s.fmt(
                        Key::Uia_ImageDimensions,
                        &[&image.original[0], &image.original[1]],
                    );
                }
                out.push(e);
            }
            if let Some(reader) = &preview.pdf {
                for (i, (control, key)) in [
                    (pdf::Control::Previous, Key::Uia_PreviousPage),
                    (pdf::Control::Page, Key::Uia_Page),
                    (pdf::Control::Next, Key::Uia_NextPage),
                    (pdf::Control::Out, Key::Uia_ZoomOut),
                    (pdf::Control::Percent, Key::Uia_FitPage),
                    (pdf::Control::In, Key::Uia_ZoomIn),
                    (pdf::Control::Fit, Key::Uia_FitPage),
                    (pdf::Control::Actual, Key::Uia_ActualSize),
                    (pdf::Control::Thumbs, Key::Uia_PageThumbnails),
                ]
                .into_iter()
                .enumerate()
                {
                    let Some(rect) = reader.control_rect(control) else {
                        continue;
                    };
                    let name = if control == pdf::Control::Page {
                        s.fmt(key, &[&(reader.page() + 1), &reader.pages()])
                    } else {
                        s.t(key).into()
                    };
                    let mut e = ElementInfo::new(
                        Surface::Preview,
                        0,
                        100 + i as u32,
                        UIA_ButtonControlTypeId,
                        name,
                        rect,
                    )
                    .parent(Surface::Preview, 0, 0)
                    .scoped(pane, generation);
                    e.invoke = true;
                    e.focusable = e.invoke;
                    if control == pdf::Control::Page {
                        e.value = Some((reader.page() + 1).to_string());
                    }
                    if control == pdf::Control::Thumbs {
                        e.toggle = Some(reader.thumbs_open());
                    }
                    out.push(e);
                }
                for (page, rect) in reader.page_rects() {
                    let name = s.fmt(Key::Uia_Page, &[&(page + 1), &reader.pages()]);
                    out.push(
                        ElementInfo::new(
                            Surface::Preview,
                            page as u32 + 2,
                            0,
                            UIA_ImageControlTypeId,
                            name,
                            rect,
                        )
                        .parent(Surface::Preview, 1, UIA_DocumentControlTypeId.0 as u32)
                        .scoped(pane, generation),
                    );
                }
            }
            if let (Some(player), Some(rect)) = (&preview.player, preview.type_rect()) {
                if let Some((rect, playing)) = player.accessibility_control(rect) {
                    let mut e = ElementInfo::new(
                        Surface::Preview,
                        0,
                        200,
                        UIA_ButtonControlTypeId,
                        s.t(if playing {
                            Key::Progress_Pause
                        } else {
                            Key::Uia_Play
                        }),
                        rect,
                    )
                    .parent(Surface::Preview, 1, UIA_GroupControlTypeId.0 as u32)
                    .scoped(pane, generation);
                    e.focusable = true;
                    e.invoke = true;
                    e.toggle = Some(playing);
                    out.push(e);
                }
                if let Some((rect, percent)) = player.accessibility_position(rect) {
                    let mut e = ElementInfo::new(
                        Surface::Preview,
                        0,
                        201,
                        UIA_SliderControlTypeId,
                        s.t(Key::Uia_PlaybackPosition),
                        rect,
                    )
                    .parent(Surface::Preview, 1, UIA_GroupControlTypeId.0 as u32)
                    .scoped(pane, generation);
                    e.range = Some(percent);
                    out.push(e);
                }
            }
        }
        out
    }
    pub(super) fn zip_codepage_changed(&mut self) {
        self.each_pane(|p, ctx| {
            if p.s
                .preview
                .target
                .as_ref()
                .is_some_and(|t| oriel_core::location::local_zip_root(&t.path, t.folder).is_some())
            {
                p.s.preview.clear_content();
                ctx.changed(true);
            }
            if oriel_core::location::archive_location(&p.s.navigation.current).is_some()
                || p.s
                    .navigation
                    .loading
                    .as_deref()
                    .and_then(oriel_core::location::archive_location)
                    .is_some()
            {
                p.s.views.miller.invalidate_columns();
                if let Some(path) = p.s.navigation.loading.clone() {
                    p.load_requested(ctx, path, true);
                } else {
                    p.request_refresh(ctx, true);
                }
            }
        });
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
        let column = if matches!(surface, Surface::Miller) {
            if ctx.first_frame {
                miller_preview_column(&self.s.views.miller, &self.s.model)
            } else {
                self.s.views.miller.column_count().checked_sub(1)
            }
        } else {
            None
        };
        let model = if matches!(surface, Surface::Miller) {
            column.and_then(|index| self.s.views.miller.model_at(&self.s.model, index))
        } else {
            Some(&self.s.model)
        }
        .filter(|m| {
            oriel_core::location::VirtualLocation::from_path(&m.root).is_none_or(|l| {
                l.kind() == oriel_core::location::LocationKind::Archive || l.remote_path().is_some()
            }) && self.s.navigation.loading.as_ref().is_none_or(|loading| {
                ctx.first_frame
                    && matches!(surface, Surface::Miller)
                    && selected_zip(m).as_ref() == Some(loading)
            })
        });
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
        state.zoom_modifier = zoom_modifier(ctx.settings);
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
            uia::chrome::invalidate_surface(uia::chrome::Surface::Preview);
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
                    entry_meta: row.and_then(|id| m.entry(id)).map(|e| (e.size, e.modified)),
                    folder: selection != Selection::File,
                    show_hidden: m.show_hidden,
                });
                if pdf::loading(state.target.as_ref()) {
                    state.layouts = None;
                }
                if state.target.as_ref().is_some_and(|target| {
                    oriel_core::location::VirtualLocation::from_path(&target.path).is_none()
                        && oriel_core::location::archive_location(&target.path).is_none()
                        && !target.folder
                        && office::format(&target.path).is_some()
                }) {
                    state.office = Some(office::Status::pending());
                    #[cfg(not(feature = "release"))]
                    {
                        state.office_paint_at = office::track_paint(ctx.diag, Instant::now());
                    }
                    state.layouts = None;
                }
            }
            state.debounce.change(now, state.target.is_some());
            #[cfg(not(feature = "release"))]
            {
                state.selected_at = state.target.is_some().then(Instant::now);
            }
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
            Location::DiskUsage => Surface::Disk,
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

    fn retry_office_preview(&mut self, id: PaneId) {
        let now = self.preview_now();
        if let Some(pane) = self.win.panes.get_mut(id) {
            let p = &mut pane.preview;
            if let Some(cancel) = p.cancel.take() {
                cancel.store(true, Ordering::Release);
            }
            p.result = None;
            p.office = Some(office::Status::pending());
            #[cfg(not(feature = "release"))]
            {
                p.office_paint_at = office::track_paint(&self.diag, Instant::now());
            }
            p.layouts = None;
            p.debounce.change(now, p.target.is_some());
        }
        self.arm_preview_timer();
        changed(self, true);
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
        self.check_preview_pdf_edit();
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
                    pane.preview
                        .prepare_media(&self.g, engine, pane.model.strings);
                    pane.preview.viewport.hold_archive_scale =
                        self.win.preview_drag.is_some_and(|drag| drag.id == id);
                    pane.preview.prepare(engine, pane.model.strings);
                    let rect = pane.preview.type_rect();
                    let scale = pane.preview.scale();
                    if let (Some(reader), Some(rect)) = (pane.preview.pdf.as_mut(), rect) {
                        reader.prepare((rect, None), scale, &self.g, engine, pane.model.strings);
                    }
                    pane.preview.prepare_ocr_status(engine, pane.model.strings);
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
                if preview.cancel.is_some() && preview.result.is_none() && preview.office.is_none()
                {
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
                quick_look: false,
                icon_size: source.icon_size,
                image_box,
                pdf_dpi: self.g.dpi() / 96.0,
                strings: pane.model.strings,
                cancel: cancel.clone(),
                started: Instant::now(),
                #[cfg(not(feature = "release"))]
                selected_at: p.selected_at.unwrap_or_else(Instant::now),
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
        uia::chrome::invalidate_surface(uia::chrome::Surface::Preview);
        if self.closing {
            return;
        }
        self.refresh_preview_inputs();
        let mut repaint = false;
        let mut replaced_edited_pdf = false;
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
                Update::Loaded(mut result) => {
                    if result.locked_entry()
                        && crate::pane::password::same_archive(
                            &pane.navigation.current,
                            &result.request.target.path,
                        )
                    {
                        self.on_pane(id, |p, ctx| p.password_evicted(ctx));
                        continue;
                    }
                    result.relocalize(pane.model.strings);
                    replaced_edited_pdf |= self
                        .win
                        .preview_pdf_edit
                        .as_ref()
                        .is_some_and(|field| field.pane == id);
                    p.retire_pixels();
                    p.release_image();
                    p.take_pdf(&mut result);
                    if !matches!(p.office, Some(office::Status::Failed(..))) {
                        p.office = None;
                    }
                    if let Payload::Image(image) = &result.payload {
                        p.image_view = Some(oriel_preview::zoom::View::new(image.original));
                        if image.source == payload::ImageSource::Decoded {
                            p.image_text = Some(ImageText::start(
                                image.path.clone(),
                                image.original,
                                self.hwnd.0 as isize,
                            ));
                        }
                    }
                    p.player = matches!(&result.payload, Payload::Media(_))
                        .then(|| Box::new(media::PlayerView::new(media::Options::PANEL)));
                    p.result = Some(*result);
                    p.layouts = None;
                    p.pending_paint = true;
                }
                Update::MediaDetails(details) => {
                    if let Some(result) = &mut p.result {
                        if let Payload::Media(media) = &mut result.payload {
                            media.resolution = details.resolution;
                            for (dest, value) in result.values[4..].iter_mut().zip(details.values) {
                                *dest = value;
                            }
                            p.layouts = None;
                            #[cfg(not(feature = "release"))]
                            {
                                p.media_details_timing =
                                    Some((details.handler_time, details.handler_open_time));
                            }
                        }
                    }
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
                Update::FolderSize(_) => (),
                Update::PdfDrawing => {
                    p.pdf_drawing = true;
                    p.layouts = None;
                }
                Update::Office(notice) => {
                    if notice.apply(&mut p.office, &self.diag, &id.0.to_string()) {
                        p.layouts = None;
                    }
                }
                Update::Finished => p.cancel = None,
            }
            repaint = true;
        }
        if replaced_edited_pdf {
            self.cancel_preview_pdf_edit();
        } else {
            self.check_preview_pdf_edit();
        }
        self.arm_preview_timer();
        changed(self, repaint);
    }

    pub(super) fn preview_pdf_ready(&mut self) {
        self.preview_ready();
        if self.closing {
            return;
        }
        let now = self.preview_now();
        let mut repaint = false;
        let mut notice_added = false;
        for id in self.win.preview_slots.into_iter().flatten() {
            let Some(pane) = self.win.panes.get_mut(id) else {
                continue;
            };
            let p = &mut pane.preview;
            let (changed, notice) = if let Some(reader) = &mut p.pdf {
                let changed = reader.receive(&self.g);
                let notice = reader.take_ocr(&self.diag);
                if changed || notice.is_some() {
                    reader.finish_copy(self.hwnd, &self.diag);
                }
                (changed, notice)
            } else if let Some(image) = &mut p.image_text {
                image.receive(&self.diag)
            } else {
                continue;
            };
            if let Some(notice) = notice {
                let key = match notice {
                    Notice::NoLanguage => "no_language",
                    Notice::Failed => "failed",
                };
                record(
                    &self.diag,
                    "ocr_notice",
                    &[("notice", key), ("pane", &id.0.to_string())],
                );
                p.ocr_notice = Some((notice, now + 3_200));
                notice_added = true;
            }
            if changed {
                self.resolve_preview_pdf_probe(id);
            }
            repaint |= changed;
        }
        if notice_added {
            self.preview_hash_tick();
        }
        changed(self, repaint || notice_added);
    }

    #[cfg(not(feature = "release"))]
    pub(super) fn prepare_media_scroll(&mut self) -> bool {
        use oriel_preview::media::{Kind, Phase};
        use std::os::windows::ffi::OsStrExt;
        let Some(stage) = self.media_scroll.as_ref() else {
            return true;
        };
        let id = self.win.panes.active_id();
        let failure = match stage {
            MediaScroll::Select(name) => {
                let pane = self.win.active_mut();
                if pane.navigation.loading.is_some() || pane.model.listing.is_none() {
                    return false;
                }
                let m = &mut pane.model;
                let row = m.indices.iter().copied().find(|&id| {
                    m.entry(id).is_some_and(|entry| {
                        !entry.is_dir() && entry.name().iter().copied().eq(name.encode_wide())
                    })
                });
                if let Some(row) = row {
                    m.selection.click(&m.indices, row, false, false);
                    pane.preview.enabled = true;
                    self.media_scroll = Some(MediaScroll::Poster);
                    self.refresh_preview_inputs();
                    self.arm_preview_timer();
                    changed(self, true);
                    return false;
                }
                "file_not_found"
            }
            MediaScroll::Poster => {
                let p = &self.win.active().preview;
                if let Some(result) = &p.result {
                    if matches!(&result.payload, Payload::Media(media) if media.kind == Kind::Video)
                    {
                        if self.g.is_gpu() {
                            self.media_scroll = Some(MediaScroll::FirstFrame);
                            self.preview_media_action(id, media::Action::Play);
                            return false;
                        }
                        "gpu_unavailable"
                    } else {
                        "not_video"
                    }
                } else {
                    return false;
                }
            }
            MediaScroll::FirstFrame => {
                let state = self
                    .win
                    .active()
                    .preview
                    .player
                    .as_deref()
                    .map(media::PlayerView::scroll_state);
                match state {
                    Some((Phase::Playing, true)) => {
                        self.media_scroll = Some(MediaScroll::Scrolling);
                        return true;
                    }
                    Some((Phase::Error | Phase::Ended, _)) | None => "playback_failed",
                    _ => return false,
                }
            }
            MediaScroll::Scrolling => {
                let playing = self
                    .win
                    .active()
                    .preview
                    .player
                    .as_ref()
                    .is_some_and(|player| player.scroll_state().0 == Phase::Playing);
                if playing {
                    return true;
                }
                "playback_stopped_during_scroll"
            }
            MediaScroll::Failed => return false,
        };
        self.media_scroll = Some(MediaScroll::Failed);
        record(
            &self.diag,
            "scroll_bench_media_failed",
            &[("reason", failure)],
        );
        post_close(self.hwnd);
        false
    }

    pub(super) fn preview_painted(
        &mut self,
        window_cpu: Duration,
        presented: Duration,
        #[cfg(not(feature = "release"))] frame_started: Instant,
    ) -> Option<Duration> {
        #[cfg(not(feature = "release"))]
        let mut media_frame = None;
        #[cfg(feature = "release")]
        let media_frame = None;
        #[cfg(not(feature = "release"))]
        let active = self.win.panes.active_id();
        #[cfg(feature = "release")]
        let _ = window_cpu;
        let mut repaint = false;
        for id in self.win.preview_slots.into_iter().flatten() {
            let Some(pane) = self.win.panes.get_mut(id) else {
                continue;
            };
            let p = &mut pane.preview;
            #[cfg(not(feature = "release"))]
            p.office_card_painted(&self.diag, id, frame_started, window_cpu);
            if let Some(reader) = &mut p.pdf {
                repaint |= reader.painted(&self.diag, &id.0.to_string());
            }
            if let Some(input) = p.input_frame.take().filter(|_| p.rect.is_some()) {
                if let Some(elapsed) = presented.checked_sub(input.started) {
                    record(
                        &self.diag,
                        "preview_input_frame",
                        &[
                            ("pane", &id.0.to_string()),
                            ("kind", input.kind.label()),
                            ("ms", &format!("{:.3}", elapsed.as_secs_f64() * 1000.0)),
                            ("relayout", if input.relayout { "true" } else { "false" }),
                        ],
                    );
                }
            }
            #[cfg(not(feature = "release"))]
            if let Some(player) = p.player.as_mut() {
                if player.take_poster_paint() {
                    if let Some(r) = &p.result {
                        record(
                            &self.diag,
                            "preview_media_poster",
                            &[
                                ("pane", &id.0.to_string()),
                                ("gen", &r.request.generation.to_string()),
                                ("after_debounce_ms", &elapsed_ms(r.request.started)),
                                ("selection_ms", &elapsed_ms(r.request.selected_at)),
                                ("ws_bytes", &media_engine::working_set().to_string()),
                            ],
                        );
                    }
                }
                let sample = player.painted(&self.diag, window_cpu);
                if id == active {
                    media_frame = sample;
                }
            }
            if p.rect.is_some() && p.layouts.is_some() && std::mem::take(&mut p.pending_paint) {
                if let Some(r) = &p.result {
                    let kind = format!("{:?}", r.kind());
                    let ms = elapsed_ms(r.request.started);
                    #[cfg(not(feature = "release"))]
                    if let Some(bench) = &mut self.hold_bench {
                        bench.preview_ready(id, r.request.generation, &kind, &ms);
                    }
                    let pane = id.0.to_string();
                    let generation = r.request.generation.to_string();
                    let fields = [
                        ("pane", pane.as_str()),
                        ("gen", generation.as_str()),
                        ("type", kind.as_str()),
                        ("payload", r.payload.kind()),
                        ("ms", ms.as_str()),
                    ];
                    #[cfg(not(feature = "release"))]
                    if let Payload::Media(media) = &r.payload {
                        let delta = |d: Duration| format!("{:.3}", d.as_secs_f64() * 1000.0);
                        let mut fields = fields.to_vec();
                        let properties = delta(media.fast_properties_time);
                        let fast_open = delta(media.fast_open_time);
                        let poster = delta(media.poster_time);
                        let icon = delta(r.icon_time);
                        fields.extend([
                            ("properties_fast_ms", properties.as_str()),
                            ("properties_fast_open_ms", fast_open.as_str()),
                            ("thumbnail_ms", poster.as_str()),
                            ("icon_ms", icon.as_str()),
                        ]);
                        record(&self.diag, "preview_ready", &fields);
                    } else {
                        record(&self.diag, "preview_ready", &fields);
                    }
                    #[cfg(feature = "release")]
                    record(&self.diag, "preview_ready", &fields);
                }
            }
            #[cfg(not(feature = "release"))]
            if p.rect.is_some() && p.layouts.is_some() {
                if let (Some((read, open)), Some(r)) = (p.media_details_timing.take(), &p.result) {
                    record(
                        &self.diag,
                        "preview_media_metadata_ready",
                        &[
                            ("pane", &id.0.to_string()),
                            ("gen", &r.request.generation.to_string()),
                            ("ms", &elapsed_ms(r.request.started)),
                            (
                                "properties_handler_ms",
                                &format!("{:.3}", read.as_secs_f64() * 1000.0),
                            ),
                            (
                                "properties_handler_open_ms",
                                &format!("{:.3}", open.as_secs_f64() * 1000.0),
                            ),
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
        media_frame
    }

    pub(super) fn refresh_preview_theme(&mut self) {
        self.set_preview_dark(crate::theme::palette().is_dark);
    }

    fn set_preview_dark(&mut self, dark: bool) {
        self.win.preview_theme = Some(dark);
        for id in self.win.preview_slots.into_iter().flatten() {
            if let Some(pane) = self.win.panes.get_mut(id) {
                pane.preview.retheme(dark, self.language.strings);
            }
        }
        self.quick_look_theme(dark);
        changed(self, true);
    }

    pub(super) fn toggle_preview(&mut self, id: PaneId) {
        uia::chrome::invalidate_surface(uia::chrome::Surface::Preview);
        if !self.preview_slots().contains(&Some(id))
            || matches!(
                self.preview_surface(id),
                Surface::Disk
                    | Surface::Home
                    | Surface::Bin
                    | Surface::Log
                    | Surface::Settings
                    | Surface::Multi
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

    fn resize_preview(&mut self, id: PaneId, width: f32, kind: InputKind) {
        if width == 0.0
            || !self.preview_slots().contains(&Some(id))
            || !self
                .win
                .panes
                .get(id)
                .is_some_and(|pane| pane.preview.rect.is_some())
        {
            return;
        }
        self.cancel_preview_pdf_edit();
        let key = width_key(self.slot_of(id));
        self.on_pane(id, |pane, ctx| {
            let Some(rect) = ctx.ui.rects.get(ctx.ui.content) else {
                return;
            };
            let dpi = ctx.g.dpi().max(96.0) / 96.0;
            let previous = ctx.settings.number_value(key);
            let saved = oriel_preview::width(previous.map(|v| v as f32));
            let shown =
                oriel_preview::panel::clamp_width(width, (rect.right - rect.left) as f32 / dpi);
            let width = oriel_preview::remember_width(saved, shown);
            if previous == Some(f64::from(width)) {
                return;
            }
            let stamp = pane.s.preview.start_input(ctx.diag, kind);
            pane.s.preview.queue_input(stamp);
            // The existing close path merges the window's dirty width keys.
            ctx.settings.set_number(key, f64::from(width));
            pane.layout(ctx);
            ctx.changed(true);
        });
    }
}

fn elapsed_ms(started: Instant) -> String {
    format!("{:.3}", started.elapsed().as_secs_f64() * 1000.0)
}

#[cfg(test)]
mod input_frame_tests {
    use super::*;

    #[test]
    fn preview_input_frame_keeps_first_input_and_marks_scale_rebuilds() {
        let mut pane = State::new(&Settings::default());
        let engine = TextEngine::new().unwrap();
        let stamp = |ms, kind, initial_scale| {
            Some(InputFrame {
                started: Duration::from_millis(ms),
                kind,
                initial_scale,
                relayout: false,
            })
        };
        pane.rect = Some([0.0, 0.0, 320.0, 400.0]);
        pane.prepare(&engine, &crate::strings::EN);

        pane.queue_input(stamp(10, InputKind::Drag, 1.0));
        pane.rect = Some([0.0, 0.0, 400.0, 400.0]);
        pane.prepare(&engine, &crate::strings::EN);
        assert!(!pane.input_frame.unwrap().relayout);

        pane.queue_input(stamp(12, InputKind::Scroll, 1.0));
        pane.rect = Some([0.0, 0.0, 240.0, 400.0]);
        pane.prepare(&engine, &crate::strings::EN);
        pane.prepare(&engine, &crate::strings::EN);

        let frame = pane.input_frame.take().unwrap();
        assert_eq!(frame.started, Duration::from_millis(10));
        assert!(matches!(frame.kind, InputKind::Drag));
        assert!(frame.relayout);
    }
}

#[cfg(test)]
mod zip_tests {
    use super::*;
    use crate::{pane::model::FolderModel, views::miller::Miller};
    #[test]
    fn selected_zip_remains_preview_source_until_archive_entry_selected() {
        let names: &[&str] = if cfg!(target_arch = "x86_64") {
            &["test.zip", "test.7z", "test.rar"]
        } else {
            &["test.zip"]
        };
        for name in names {
            remains_preview_source(name);
        }
    }
    fn remains_preview_source(name: &str) {
        let root = std::path::Path::new(r"D:\");
        let zip = root.join(name);
        let zip = format!("archive://{}", zip.display());
        let zip = std::path::Path::new(&zip);
        let mut m = FolderModel::new(&crate::strings::EN);
        let listing = |name: &str| {
            std::sync::Arc::new(oriel_fs::FolderListing {
                entries: vec![oriel_fs::Entry::new(name.encode_utf16().collect(), 0, 0, 0).unwrap()],
                timings: Default::default(),
                directory_mtime: 0,
            })
        };
        let mut v = Miller::default();
        m.root = root.into();
        m.set_listing(listing(name));
        v.show_path(root, &mut m, None, true, false);
        m.selection.click(&m.indices, 0, false, false);
        v.take_current_model(root, &mut m);
        m.root = zip.into();
        m.set_listing(listing("inside.txt"));
        v.show_path(zip, &mut m, Some(root), false, false);
        assert_eq!(miller_preview_column(&v, &m), Some(0));
        v.focus_column(1, &mut m, false);
        assert_eq!(miller_preview_column(&v, &m), Some(0));
        m.selection.click(&m.indices, 0, false, false);
        assert_eq!(miller_preview_column(&v, &m), Some(1));
        assert!(oriel_core::location::archive_location(&v.active_model(&m).root).is_some());
    }
}
