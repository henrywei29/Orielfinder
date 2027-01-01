//! Native PDF reader shared by the panel and Quick Look. WM_APP + 66 wakes the
//! owning HWND; document handles and graphics resources never cross UI owners.
use super::{ocr, panel::inside, worker::Request, *};
use crate::strings::Strings;
use oriel_preview::{
    annotate::masks::{self, Mask},
    ocr::{self as ocr_rules, Notice},
    pdf::{self as core, Caret, Layout, Selection, TextChar, ThumbnailLru},
};
use oriel_render::{Frame, TextLayout, TextStyle};
use oriel_shell::{
    pdf::{
        snapshot, DocHandle, ErrorCode, Event, Output, Owner, PdfError, PdfHost, PendingExport,
        Rotation, Source, Ticket,
    },
    IconBitmap,
};
use std::{cell::Cell, collections::HashMap, result::Result, sync::mpsc};

pub(in crate::window) const WM_PDF_READY: u32 = WM_APP + 66;
/// Paints annotations over one drawn page (page index, page rect in DIP).
pub(super) type PageOverlay<'a> = dyn FnMut(&Frame<'_>, usize, [f32; 4]) + 'a;
const THUMB_WIDTH: f32 = 104.;
const SIDEBAR_WIDTH: f32 = 150.;
const SIDEBAR_TITLE: f32 = 28.;

pub(crate) struct Loaded {
    session: Session,
    layout: Layout,
    first: Image,
    open_time: Duration,
    render_time: Duration,
}

impl Loaded {
    pub(super) fn with_office(mut self, pdf: oriel_shell::office::PreviewPdf) -> Self {
        self.session._office = Some(pdf);
        self
    }
}

struct Session {
    host: &'static PdfHost,
    doc: Option<DocHandle>,
    events: mpsc::Receiver<Event>,
    posted: Arc<AtomicBool>,
    _office: Option<oriel_shell::office::PreviewPdf>,
}

impl Session {
    fn doc(&self) -> &DocHandle {
        self.doc.as_ref().expect("live PDF session")
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(doc) = self.doc.take() {
            self.host.cancel_owner(doc.owner());
            self.host.close(doc);
        }
    }
}

pub(super) fn load(
    request: &Request,
    path: &std::path::Path,
    window: &Arc<std::sync::atomic::AtomicIsize>,
    cancelled: &impl Fn() -> bool,
    drawing: impl FnOnce(),
) -> Result<Loaded, PdfError> {
    let root = snapshot::cache_root().map_err(PdfError::Source)?;
    let snapshot = snapshot::Snapshot::create(&root, path).map_err(|error| match error {
        snapshot::SnapshotError::TooLarge => PdfError::Document(ErrorCode::TooLarge),
        snapshot::SnapshotError::Empty => PdfError::Document(ErrorCode::Corrupt),
        snapshot::SnapshotError::Io(error) => PdfError::Source(error),
    })?;
    load_source(
        request,
        Source::Snapshot(snapshot),
        window,
        cancelled,
        drawing,
    )
}

pub(super) fn load_source(
    request: &Request,
    source: Source,
    window: &Arc<std::sync::atomic::AtomicIsize>,
    cancelled: &impl Fn() -> bool,
    drawing: impl FnOnce(),
) -> Result<Loaded, PdfError> {
    let hwnd = window.load(Ordering::Acquire);
    if hwnd == 0 || cancelled() {
        return Err(PdfError::HostUnavailable);
    }
    let host = PdfHost::global().map_err(|_| PdfError::HostUnavailable)?;
    let owner = Owner {
        window: hwnd,
        pane: u64::from(request.pane.0),
        generation: request.generation,
    };
    let (tx, events) = mpsc::channel();
    let posted = Arc::new(AtomicBool::new(false));
    let callback_posted = posted.clone();
    let window = window.clone();
    let start = Instant::now();
    let doc = host.open(
        source,
        owner,
        Arc::new(move |event| {
            if window.load(Ordering::Acquire) == hwnd
                && tx.send(event).is_ok()
                && !callback_posted.swap(true, Ordering::AcqRel)
            {
                let _ = platform::post(HWND(hwnd as *mut _), WM_PDF_READY);
            }
        }),
    )?;
    let session = Session {
        host,
        doc: Some(doc),
        events,
        posted,
        _office: None,
    };
    let mut ticket = session.doc().open_ticket();
    let await_result = |ticket| loop {
        if cancelled() {
            break Err(PdfError::HostUnavailable);
        }
        match session.events.recv_timeout(Duration::from_millis(20)) {
            Ok(event) if event.ticket == Some(ticket) => break event.result,
            Ok(_) | Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break Err(PdfError::HostUnavailable),
        }
    };
    let pages = loop {
        match await_result(ticket) {
            Ok(Output::Opened { pages }) if !pages.is_empty() => break pages,
            Err(PdfError::HostLost) => ticket = host.reopen(session.doc())?,
            Err(error) => return Err(error),
            _ => return Err(PdfError::Document(ErrorCode::Corrupt)),
        }
    };
    let open_time = start.elapsed();
    let size = request.image_box.map(|px| px as f32 / request.pdf_dpi);
    let layout = Layout::new(pages, size);
    let bound = core::render_bound(layout.sizes()[0], layout.zoom(), request.pdf_dpi);
    drawing();
    let start = Instant::now();
    let mut ticket = host.render(session.doc(), 0, bound, Rotation::R0)?;
    let bitmap = loop {
        match await_result(ticket) {
            Ok(Output::Rendered { bitmap, .. }) => break bitmap,
            Err(PdfError::HostLost) => {
                ticket = host.render(session.doc(), 0, bound, Rotation::R0)?
            }
            Err(error) => return Err(error),
            _ => return Err(PdfError::Document(ErrorCode::Corrupt)),
        }
    };
    Ok(Loaded {
        session,
        layout,
        first: Image { bound, bitmap },
        open_time,
        render_time: start.elapsed(),
    })
}

pub(super) fn loading(target: Option<&worker::Target>) -> bool {
    target.is_some_and(|target| {
        oriel_preview::detect(&target.path, target.folder, || false)
            == oriel_preview::PreviewType::Pdf
    })
}

#[derive(Clone, Copy)]
pub(super) enum Zoom {
    Fit,
    Actual,
    In,
    Out,
    Percent(f32),
    Wheel(f32),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Control {
    Previous,
    Page,
    Next,
    Out,
    Percent,
    In,
    Fit,
    Actual,
    Thumbs,
}

impl Control {
    fn label(self, page: usize, zoom: f32) -> String {
        match self {
            Self::Previous => "‹".into(),
            Self::Page => (page + 1).to_string(),
            Self::Next => "›".into(),
            Self::Out => "−".into(),
            Self::Percent => core::percent(zoom),
            Self::In => "+".into(),
            Self::Fit => "↔".into(),
            Self::Actual => "1:1".into(),
            Self::Thumbs => "▤".into(),
        }
    }
}

pub(super) use crate::theme::viewer::PdfPalette as Palette;

pub(super) struct Label {
    pub(super) text: String,
    pub(super) rect: [f32; 4],
    layout: Option<TextLayout>,
}

impl Label {
    fn new(engine: &TextEngine, text: String, rect: [f32; 4], font: f32) -> Self {
        let units: Vec<_> = text.encode_utf16().collect();
        let layout = engine
            .layout_sized(
                &units,
                width(rect),
                height(rect),
                TextStyle::Name,
                false,
                Some(font),
            )
            .ok();
        Self { text, rect, layout }
    }

    pub(super) fn draw(&self, frame: &Frame<'_>, color: u32) {
        if let Some(layout) = &self.layout {
            frame.text_layout(layout, self.rect, color, 1.);
        }
    }

    pub(super) fn status(engine: &TextEngine, text: String, rect: [f32; 4]) -> Self {
        let units: Vec<_> = text.encode_utf16().collect();
        let layout = engine
            .preview_layout_scaled(&units, width(rect) - 12., false, true, 12. / 11.)
            .ok();
        Self { text, rect, layout }
    }
}

struct Image {
    bound: [u32; 2],
    bitmap: IconBitmap,
}

struct Render {
    ticket: Ticket,
    page: usize,
    bound: [u32; 2],
    cancel: Arc<AtomicBool>,
}

impl Drop for Render {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

pub(super) struct Reader {
    session: Option<Session>,
    layout: Layout,
    rect: [f32; 4],
    body: [f32; 4],
    bar: [f32; 4],
    dpi: f32,
    quick: bool,
    controls: Vec<(Control, Label)>,
    total: Option<Label>,
    status: Option<Label>,
    error: Option<PdfError>,
    images: HashMap<usize, Image>,
    old: HashMap<usize, IconBitmap>,
    render: Option<Render>,
    reopen: Option<Ticket>,
    recovery: Option<Instant>,
    recovered_bitmap: Option<usize>,
    thumb_layout: Option<Layout>,
    thumb_width: f32,
    sidebar_width: f32,
    thumb_title: Option<Label>,
    thumbs: HashMap<usize, Image>,
    thumb_lru: ThumbnailLru,
    thumb_render: Option<Render>,
    /// Selectable text: `raw_text` minus characters under masks (M6.8).
    text: HashMap<usize, Vec<TextChar>>,
    raw_text: HashMap<usize, Vec<TextChar>>,
    masks: HashMap<usize, Vec<Mask>>,
    text_request: Option<(usize, Ticket)>,
    select_when_ready: Option<(usize, usize, Option<usize>)>,
    drag_when_ready: Option<(Caret, [f32; 2])>,
    selection: Option<Selection>,
    copy_pending: bool,
    /// OCR text layer (08 §8.2): text-less pages of this document.
    ocr: Option<ocr::Client>,
    /// The host render feeding the active OCR job.
    ocr_render: Option<(u64, Render)>,
    started: Instant,
    first_time: Option<(Duration, Duration)>,
    first_upload: Cell<Option<Duration>>,
    drawn: Cell<Option<usize>>,
    change: Option<(usize, Instant)>,
}

impl Reader {
    pub(super) fn new(result: Result<Loaded, PdfError>, request: &Request) -> Self {
        let (session, layout, first, first_time, error) = match result {
            Ok(Loaded {
                session,
                layout,
                first,
                open_time,
                render_time,
            }) => (
                Some(session),
                layout,
                HashMap::from([(0, first)]),
                Some((open_time, render_time)),
                None,
            ),
            Err(error) => (
                None,
                Layout::new(Vec::new(), [1.; 2]),
                HashMap::new(),
                None,
                Some(error),
            ),
        };
        Self {
            ocr: session
                .as_ref()
                .map(|s| ocr::Client::new(s.doc().owner().window)),
            ocr_render: None,
            session,
            layout,
            images: first,
            first_time,
            error,
            rect: [0.; 4],
            body: [0.; 4],
            bar: [0.; 4],
            dpi: request.pdf_dpi,
            quick: request.quick_look,
            controls: Vec::new(),
            total: None,
            status: None,
            old: HashMap::new(),
            render: None,
            reopen: None,
            recovery: None,
            recovered_bitmap: None,
            thumb_layout: None,
            thumb_width: THUMB_WIDTH,
            sidebar_width: SIDEBAR_WIDTH,
            thumb_title: None,
            thumbs: HashMap::new(),
            thumb_lru: ThumbnailLru::default(),
            thumb_render: None,
            text: HashMap::new(),
            raw_text: HashMap::new(),
            masks: HashMap::new(),
            text_request: None,
            select_when_ready: None,
            drag_when_ready: None,
            selection: None,
            copy_pending: false,
            #[cfg(not(feature = "release"))]
            started: request.selected_at,
            #[cfg(feature = "release")]
            started: request.started,
            first_upload: Cell::new(None),
            drawn: Cell::new(None),
            change: None,
        }
    }

    pub(super) fn page(&self) -> usize {
        self.layout.current()
    }
    pub(super) fn pages(&self) -> usize {
        self.layout.sizes().len()
    }
    pub(super) fn accessibility_error(&self, strings: &Strings) -> Option<&'static str> {
        self.error.as_ref().map(|e| error_text(strings, e))
    }
    #[cfg(not(feature = "release"))]
    pub(super) fn accessibility_diagnostic(&self) -> String {
        self.error
            .as_ref()
            .map_or_else(String::new, |e| format!("{e:?}"))
    }
    pub(super) fn contains(&self, point: [f32; 2]) -> bool {
        inside(self.body, point)
    }
    pub(super) fn control_at(&self, point: [f32; 2]) -> Option<Control> {
        self.controls
            .iter()
            .find(|(_, label)| inside(label.rect, point))
            .map(|(control, _)| *control)
    }
    pub(super) fn control_rect(&self, control: Control) -> Option<[f32; 4]> {
        self.controls
            .iter()
            .find(|(c, _)| *c == control)
            .map(|(_, label)| label.rect)
    }

    pub(super) fn pixels(&self) -> impl Iterator<Item = &Arc<[u8]>> {
        self.images
            .values()
            .chain(self.thumbs.values())
            .map(|image| &image.bitmap.pixels)
            .chain(self.old.values().map(|image| &image.pixels))
    }

    pub(super) fn prepare(
        &mut self,
        bounds: ([f32; 4], Option<[f32; 4]>),
        scale: f32,
        gfx: &Gfx,
        engine: &TextEngine,
        strings: &Strings,
    ) {
        self.dpi = gfx.dpi() / 96.;
        self.resize(bounds, scale);
        // Quick Look paints its own floating controls shared with the image viewer.
        if !self.quick {
            self.prepare_controls(scale, engine);
        }
        self.old.retain(|page, old| {
            let ready = self
                .images
                .get(page)
                .is_some_and(|image| gfx.bitmap_cached(&image.bitmap.pixels));
            if ready {
                gfx.release_bitmap(&old.pixels);
            }
            !ready
        });
        self.schedule(gfx);
        let current = self.page();
        let text = if let Some(error) = &self.error {
            Some(error_text(strings, error).to_owned())
        } else if self.recovery.is_some() {
            Some(strings.pdf_reloading().to_owned())
        } else if self.ocr.as_ref().is_some_and(|ocr| ocr.busy_on(current)) {
            Some(strings.ocr_running().to_owned())
        } else if !self.images.contains_key(&current) {
            Some(strings.pdf_drawing(current + 1))
        } else {
            None
        };
        let status_rect = [
            self.body[0] + 8.,
            self.body[1] + 8.,
            (self.body[0] + if self.error.is_some() { 390. } else { 174. }).min(self.body[2] - 4.),
            self.body[1] + if self.error.is_some() { 62. } else { 34. },
        ];
        if self
            .status
            .as_ref()
            .map(|label| (label.text.as_str(), label.rect))
            != text.as_deref().map(|s| (s, status_rect))
        {
            self.status = text.map(|s| Label::status(engine, s, status_rect));
        }
        let above = [
            self.rect[0] + (12. * scale).min(self.sidebar_width * 0.15),
            self.rect[1] + 2.,
            self.body[0],
            self.rect[1] + SIDEBAR_TITLE,
        ];
        if self.thumb_layout.is_some() {
            if self
                .thumb_title
                .as_ref()
                .is_none_or(|label| label.rect != above || label.text != strings.pdf_pages())
            {
                self.thumb_title = Some(Label::new(engine, strings.pdf_pages().into(), above, 12.));
            }
        } else {
            self.thumb_title = None;
        }
    }

    fn resize(&mut self, bounds: ([f32; 4], Option<[f32; 4]>), scale: f32) {
        let (rect, bar) = bounds;
        self.rect = rect;
        self.body = rect;
        self.bar = if self.quick {
            // The floating Quick Look controls do not take space from the page.
            [0.; 4]
        } else if let Some(bar) = bar {
            bar
        } else {
            let top = (rect[3] - 25. * scale).max(rect[1]);
            self.body[3] = top;
            [rect[0], top, rect[2], rect[3]]
        };
        let old_page = self.page();
        let reader_width = width(self.body);
        let sidebar = if self.quick {
            SIDEBAR_WIDTH
        } else {
            (reader_width * 0.42)
                .min((reader_width - 64.).max(0.))
                .min(SIDEBAR_WIDTH)
        };
        let thumb = if self.quick {
            THUMB_WIDTH
        } else {
            (sidebar - 20. * scale).clamp(32., THUMB_WIDTH)
        };
        if self.thumbs_open() {
            self.body[0] += sidebar;
            if self.thumb_width != thumb {
                self.thumb_layout = Some(self.new_thumb_layout(sidebar, thumb));
            } else if let Some(layout) = &mut self.thumb_layout {
                layout.resize([sidebar, (height(self.body) - SIDEBAR_TITLE).max(1.)]);
            }
        }
        let sidebar_resized = sidebar != self.sidebar_width && self.thumbs_open();
        self.sidebar_width = sidebar;
        self.thumb_width = thumb;
        self.layout.resize([width(self.body), height(self.body)]);
        if sidebar_resized && self.page() != old_page {
            self.layout.jump(old_page);
        }
        self.changed_page(old_page);
    }

    fn prepare_controls(&mut self, scale: f32, engine: &TextEngine) {
        if self.pages() == 0 {
            self.controls.clear();
            self.total = None;
            return;
        }
        let total = format!("/ {}", self.pages());
        let (buttons, scale) = control_geometry(self.bar, self.pages(), scale);
        let mut labels = Vec::with_capacity(buttons.len());
        let page = self.page();
        for (index, (control, text_rect, total_rect)) in buttons.into_iter().enumerate() {
            let s = control.label(page, self.layout.zoom());
            let previous = self
                .controls
                .get_mut(index)
                .filter(|(_, label)| label.rect == text_rect && label.text == s);
            let label = previous.map_or_else(
                || Label::new(engine, s, text_rect, (12. * scale).max(8.)),
                |(_, label)| Label {
                    text: std::mem::take(&mut label.text),
                    rect: text_rect,
                    layout: label.layout.take(),
                },
            );
            if let Some(r) = total_rect {
                if self
                    .total
                    .as_ref()
                    .is_none_or(|label| label.text != total || label.rect != r)
                {
                    self.total = Some(Label::new(engine, total.clone(), r, (11. * scale).max(8.)));
                }
            }
            labels.push((control, label));
        }
        self.controls = labels;
    }

    fn schedule(&mut self, gfx: &Gfx) {
        let keep = self.layout.prefetch();
        self.images.retain(|page, image| {
            if !keep.contains(page) {
                gfx.release_bitmap(&image.bitmap.pixels);
            }
            keep.contains(page)
        });
        self.old.retain(|page, image| {
            if !keep.contains(page) {
                gfx.release_bitmap(&image.pixels);
            }
            keep.contains(page)
        });
        if self.error.is_some() || self.reopen.is_some() {
            return;
        }
        let Some(session) = &self.session else { return };
        let visible = self.layout.visible();
        let current = self.page();
        let Some(&current_size) = self.layout.sizes().get(current) else {
            return;
        };
        let bound = |page: usize| {
            core::render_bound(self.layout.sizes()[page], self.layout.zoom(), self.dpi)
        };
        let missing_current = self
            .images
            .get(&current)
            .is_none_or(|image| image.bound != bound(current));
        if self.render.as_ref().is_some_and(|r| {
            !keep.contains(&r.page)
                || bound(r.page) != r.bound
                || (missing_current && visible.contains(&current) && !visible.contains(&r.page))
        }) {
            self.render = None;
        }
        if self.render.is_none() {
            let force = self.recovery.is_some() && self.recovered_bitmap != Some(current);
            let next = if force {
                Some(current)
            } else {
                core::near_first(visible.clone(), current)
                    .into_iter()
                    .chain(
                        core::near_first(keep, current)
                            .into_iter()
                            .filter(|page| !visible.contains(page)),
                    )
                    .find(|page| {
                        self.images
                            .get(page)
                            .is_none_or(|image| image.bound != bound(*page))
                    })
            };
            if let Some(page) = next {
                let bound = if page == current {
                    core::render_bound(current_size, self.layout.zoom(), self.dpi)
                } else {
                    bound(page)
                };
                self.render = request_render(session, page, bound)
                    .map_err(|error| self.error = Some(error))
                    .ok();
            }
        }
        self.schedule_ocr(current);
        let Some(session) = &self.session else { return };
        if let Some(layout) = &self.thumb_layout {
            let visible = layout.visible();
            let bound = |page: usize| {
                core::fit_page(
                    self.layout.sizes()[page],
                    [(self.thumb_width * self.dpi).round() as u32, core::MAX_SIDE],
                    Rotation::R0,
                )
                .unwrap_or([1; 2])
            };
            if self
                .thumb_render
                .as_ref()
                .is_some_and(|r| !visible.contains(&r.page) || r.bound != bound(r.page))
            {
                self.thumb_render = None;
            }
            if self.thumb_render.is_none()
                && self
                    .render
                    .as_ref()
                    .is_none_or(|r| self.images.contains_key(&r.page))
            {
                for page in visible.clone() {
                    if self.thumbs.contains_key(&page) {
                        self.thumb_lru.touch(page);
                    }
                }
                if let Some(page) = core::near_first(visible, current)
                    .into_iter()
                    .take(core::THUMB_LIMIT)
                    .find(|page| {
                        self.thumbs
                            .get(page)
                            .is_none_or(|image| image.bound != bound(*page))
                    })
                {
                    self.thumb_render = request_render(session, page, bound(page)).ok();
                }
            }
        } else {
            self.thumb_render = None;
            self.thumbs
                .drain()
                .for_each(|(_, image)| gfx.release_bitmap(&image.bitmap.pixels));
            self.thumb_lru = ThumbnailLru::default();
        }
    }

    pub(super) fn receive(&mut self, gfx: &Gfx) -> bool {
        let mut changed = false;
        loop {
            let event = self.session.as_ref().and_then(|session| {
                session.posted.store(false, Ordering::Release);
                session.events.try_recv().ok().filter(|event| {
                    event.owner == session.doc().owner() && event.doc_id == session.doc().id()
                })
            });
            let Some(event) = event else {
                break;
            };
            changed |= self.event(event, gfx);
        }
        let done = self
            .ocr
            .as_mut()
            .map(ocr::Client::drain)
            .unwrap_or_default();
        for done in done {
            let size = self.layout.sizes().get(done.page).copied();
            self.set_page_text(done.page, ocr::chars(&done, size.unwrap_or([1.; 2])));
            changed = true;
        }
        changed
    }

    /// Stores a page's text (PDFium or OCR) and re-derives the selectable characters.
    fn set_page_text(&mut self, page: usize, chars: Vec<TextChar>) {
        self.raw_text.insert(page, chars);
        self.apply_masks(page);
        self.resolve_selection();
    }

    /// Ask PDFium for the current page's text once it is shown; a text-less
    /// page then gets a bounded OCR render and a job on the `oriel-ocr` worker.
    /// Turning to another page cancels the running job (newest page wins).
    fn schedule_ocr(&mut self, current: usize) {
        if self.ocr.is_none() || self.error.is_some() || self.reopen.is_some() {
            return;
        }
        let shown = self.images.contains_key(&current);
        let waiting = self
            .ocr
            .as_ref()
            .is_some_and(|ocr| ocr.pages.waiting(current));
        if shown && !waiting && !self.raw_text.contains_key(&current) {
            self.request_text(current);
        }
        let Some(ocr) = &mut self.ocr else { return };
        let step = ocr.pages.step(current, shown);
        if let Some(job) = step.cancel {
            if self.ocr_render.as_ref().is_some_and(|(j, _)| *j == job) {
                self.ocr_render = None;
            }
            ocr.cancel(job);
        }
        let Some((job, page)) = step.start else {
            return;
        };
        ocr.started(job);
        let render = self.session.as_ref().and_then(|session| {
            let size = *self.layout.sizes().get(page)?;
            let bound = ocr_rules::page_bound(size, oriel_shell::ocr::max_side())?;
            request_render(session, page, bound).ok()
        });
        match render {
            Some(render) => self.ocr_render = Some((job, render)),
            None => {
                if let Some(page) = ocr.fail(job, ocr_rules::OcrError::InvalidPage) {
                    self.set_page_text(page, Vec::new());
                }
            }
        }
    }

    /// OCR failure notice and log lines since the last call.
    pub(super) fn take_ocr(&mut self, diag: &SharedDiagnostics) -> Option<Notice> {
        let ocr = self.ocr.as_mut()?;
        ocr.flush_log(diag, "pdf");
        ocr.take_notice()
    }

    fn event(&mut self, event: Event, gfx: &Gfx) -> bool {
        let ticket = event.ticket;
        let main = self
            .render
            .as_ref()
            .is_some_and(|r| Some(r.ticket) == ticket);
        let thumb = self
            .thumb_render
            .as_ref()
            .is_some_and(|r| Some(r.ticket) == ticket);
        let text = self.text_request.is_some_and(|(_, t)| Some(t) == ticket);
        let ocr_render = self
            .ocr_render
            .as_ref()
            .is_some_and(|(_, r)| Some(r.ticket) == ticket);
        let reopen = ticket.is_some() && ticket == self.reopen;
        match event.result {
            Err(PdfError::HostLost) if self.error.is_none() => {
                if self.reopen.is_none() || reopen {
                    self.render = None;
                    self.thumb_render = None;
                    self.text_request = None;
                    if self.ocr_render.take().is_some() {
                        if let Some(ocr) = &mut self.ocr {
                            ocr.pages.interrupt();
                        }
                    }
                    self.recovery.get_or_insert(event.at);
                    self.recovered_bitmap = None;
                    for image in self.images.values_mut() {
                        image.bound = [0; 2];
                    }
                    if let Some(session) = &self.session {
                        match session.host.reopen(session.doc()) {
                            Ok(ticket) => self.reopen = Some(ticket),
                            Err(error) => self.error = Some(error),
                        }
                    }
                }
            }
            Err(error @ (PdfError::HostUnavailable | PdfError::Document(ErrorCode::Corrupt))) => {
                self.render = None;
                self.thumb_render = None;
                self.reopen = None;
                self.error = Some(error);
            }
            Err(error) if main || reopen => {
                self.render = None;
                self.reopen = None;
                self.error = Some(error);
            }
            Ok(Output::Opened { .. }) if reopen => {
                self.reopen = None;
            }
            Ok(Output::Rendered { page, bitmap, .. }) if main => {
                let Some(Render {
                    page: wanted,
                    bound,
                    ..
                }) = self.render.take()
                else {
                    return false;
                };
                if page as usize != wanted {
                    return false;
                }
                if let Some(image) = self.images.insert(wanted, Image { bitmap, bound }) {
                    if gfx.bitmap_cached(&image.bitmap.pixels) || !self.old.contains_key(&wanted) {
                        if let Some(old) = self.old.insert(wanted, image.bitmap) {
                            gfx.release_bitmap(&old.pixels);
                        }
                    } else {
                        gfx.release_bitmap(&image.bitmap.pixels);
                    }
                }
                if self.recovery.is_some() {
                    self.recovered_bitmap = Some(wanted);
                }
            }
            Ok(Output::Rendered { page, bitmap, .. }) if thumb => {
                let Some(Render { bound, .. }) = self.thumb_render.take() else {
                    return false;
                };
                let page = page as usize;
                if let Some(evicted) = self.thumb_lru.touch(page) {
                    if let Some(image) = self.thumbs.remove(&evicted) {
                        gfx.release_bitmap(&image.bitmap.pixels);
                    }
                }
                if let Some(old) = self.thumbs.insert(page, Image { bitmap, bound }) {
                    gfx.release_bitmap(&old.bitmap.pixels);
                }
            }
            Err(_) if thumb => {
                self.thumb_render = None;
            }
            Ok(Output::Rendered { bitmap, .. }) if ocr_render => {
                let Some((job, _render)) = self.ocr_render.take() else {
                    return false;
                };
                let input = oriel_shell::ocr::Input::Pixels {
                    size: [bitmap.width, bitmap.height],
                    stride: bitmap.stride,
                    pixels: bitmap.pixels,
                };
                if let Some(page) = self.ocr.as_mut().and_then(|ocr| ocr.submit(job, input)) {
                    self.set_page_text(page, Vec::new());
                }
            }
            Err(_) if ocr_render => {
                let failed = self.ocr_render.take().and_then(|(job, _render)| {
                    let ocr = self.ocr.as_mut()?;
                    ocr.fail(job, ocr_rules::OcrError::InvalidPage)
                });
                if let Some(page) = failed {
                    self.set_page_text(page, Vec::new());
                }
            }
            Ok(Output::Text { page, chars }) if text => {
                self.text_request = None;
                let page = page as usize;
                match &mut self.ocr {
                    // Scanned page: stays "fetching" until its OCR text arrives.
                    Some(ocr) if ocr_rules::textless(&chars) => ocr.pages.flag(page),
                    // Wire v2: boxes are already displayed-page points from the top-left.
                    _ => self.set_page_text(page, chars),
                }
            }
            Err(_) if text => {
                if let Some((page, _)) = self.text_request.take() {
                    self.raw_text.insert(page, Vec::new());
                    self.apply_masks(page);
                    self.resolve_selection();
                }
            }
            _ => return false,
        }
        true
    }

    /// Masks of one page (fractions); hidden characters keep their index but lose
    /// their text and box, so they can be neither hit, selected nor copied.
    pub(super) fn set_masks(&mut self, page: usize, masks: Vec<Mask>) {
        if masks.is_empty() {
            self.masks.remove(&page);
        } else {
            self.masks.insert(page, masks);
        }
        self.apply_masks(page);
    }

    fn apply_masks(&mut self, page: usize) {
        let Some(raw) = self.raw_text.get(&page) else {
            return;
        };
        let size = self.layout.sizes().get(page).copied().unwrap_or([1.; 2]);
        let page_masks = self.masks.get(&page).map_or(&[][..], Vec::as_slice);
        self.text
            .insert(page, masks::mask_chars(raw, size, page_masks));
    }

    /// Displayed page size in points.
    pub(super) fn page_size(&self, page: usize) -> Option<[f32; 2]> {
        self.layout.sizes().get(page).copied()
    }

    /// Visible page rectangles (DIP) of the main view.
    pub(super) fn page_rects(&self) -> Vec<(usize, [f32; 4])> {
        self.layout
            .visible()
            .map(|page| (page, translate(self.body, self.layout.rect(page))))
            .collect()
    }

    /// Page under a point and the point as page fractions (unclamped during drags).
    pub(super) fn page_fraction(
        &self,
        point: [f32; 2],
        page: Option<usize>,
    ) -> Option<(usize, [f32; 2])> {
        let local = relative(self.body, point);
        let page = match page {
            Some(page) => page,
            None => {
                if !self.contains(point) {
                    return None;
                }
                self.layout.page_at(local)?
            }
        };
        let [l, t, r, b] = translate(self.body, self.layout.rect(page));
        Some((page, [(point[0] - l) / (r - l), (point[1] - t) / (b - t)]))
    }

    pub(super) fn body(&self) -> [f32; 4] {
        self.body
    }

    /// The current main bitmap of a page (exact for the current zoom).
    pub(super) fn page_bitmap(&self, page: usize) -> Option<&IconBitmap> {
        self.images.get(&page).map(|image| &image.bitmap)
    }

    pub(super) fn begin_export(&self, rebuild: bool) -> Result<PendingExport, PdfError> {
        let session = self.session.as_ref().ok_or(PdfError::HostUnavailable)?;
        session.host.begin_export(session.doc(), rebuild)
    }

    pub(super) fn jump(&mut self, page: usize) {
        if page >= self.pages() {
            return;
        }
        let old = self.page();
        self.layout.jump(page);
        self.changed_page(old);
    }

    fn changed_page(&mut self, old: usize) {
        let page = self.page();
        if page != old {
            self.change = Some((page, Instant::now()));
            if let Some(thumbs) = &mut self.thumb_layout {
                thumbs.reveal(page);
            }
        }
    }

    pub(super) fn pan(&mut self, delta: [f32; 2]) {
        let old = self.page();
        self.layout.pan(delta);
        self.changed_page(old);
    }

    pub(super) fn key(&mut self, vk: u16) -> bool {
        if self.pages() == 0 {
            return false;
        }
        match vk {
            0x21 => self.jump(self.page().saturating_sub(1)),
            0x22 => self.jump((self.page() + 1).min(self.pages() - 1)),
            0x23 => self.jump(self.pages() - 1),
            0x24 => self.jump(0),
            0x26 => self.pan([0., -48.]),
            0x28 => self.pan([0., 48.]),
            _ => return false,
        }
        true
    }

    pub(super) fn zoom_factor(&self) -> f32 {
        self.layout.zoom()
    }

    pub(super) fn zoom(&mut self, zoom: Zoom, anchor: Option<[f32; 2]>) {
        let anchor =
            anchor.map_or_else(|| self.layout.centre(), |point| relative(self.body, point));
        let old = self.page();
        let factor = self.layout.zoom();
        match zoom {
            Zoom::Fit => self.layout.fit_width(),
            Zoom::Actual => self.layout.set_zoom(1., anchor),
            Zoom::In => self.layout.set_zoom(factor * core::BUTTON_STEP, anchor),
            Zoom::Out => self.layout.set_zoom(factor / core::BUTTON_STEP, anchor),
            Zoom::Percent(percent) => self.layout.set_zoom(percent / 100., anchor),
            Zoom::Wheel(notches) => self
                .layout
                .set_zoom(factor * core::WHEEL_STEP.powf(notches), anchor),
        }
        self.changed_page(old);
    }

    pub(super) fn control(&mut self, control: Control) {
        match control {
            Control::Previous => self.key(0x21),
            Control::Next => self.key(0x22),
            Control::Out => {
                self.zoom(Zoom::Out, None);
                true
            }
            Control::In => {
                self.zoom(Zoom::In, None);
                true
            }
            Control::Fit | Control::Percent => {
                self.zoom(Zoom::Fit, None);
                true
            }
            Control::Actual => {
                self.zoom(Zoom::Actual, None);
                true
            }
            Control::Thumbs => {
                self.toggle_thumbs();
                true
            }
            Control::Page => false,
        };
    }

    pub(super) fn toggle_thumbs(&mut self) {
        if self.thumb_layout.take().is_none() && self.pages() > 0 {
            self.thumb_layout = Some(self.new_thumb_layout(self.sidebar_width, self.thumb_width));
        }
    }

    pub(super) fn thumbs_open(&self) -> bool {
        self.thumb_layout.is_some()
    }

    fn new_thumb_layout(&self, sidebar: f32, thumb: f32) -> Layout {
        let sizes = self
            .layout
            .sizes()
            .iter()
            .map(|[w, h]| [thumb, (thumb * h / w).clamp(12., 360.)])
            .collect();
        let mut layout = Layout::new(
            sizes,
            [sidebar, (height(self.body) - SIDEBAR_TITLE).max(1.)],
        );
        layout.set_zoom(1., layout.centre());
        layout.jump(self.page());
        layout
    }

    fn thumb_rect(&self) -> [f32; 4] {
        [
            self.rect[0],
            self.rect[1] + SIDEBAR_TITLE,
            self.body[0],
            self.body[3],
        ]
    }

    pub(super) fn thumb_at(&self, point: [f32; 2]) -> Option<usize> {
        let rect = self.thumb_rect();
        self.thumb_layout
            .as_ref()
            .filter(|_| inside(rect, point))?
            .page_at(relative(rect, point))
    }

    pub(super) fn scroll_thumbs(&mut self, point: [f32; 2], delta: f32) -> bool {
        if !inside(self.thumb_rect(), point) {
            return false;
        }
        self.thumb_layout.as_mut().is_some_and(|layout| {
            layout.pan([0., delta]);
            true
        })
    }

    fn text_at(&self, point: [f32; 2]) -> Option<(usize, [f32; 2])> {
        let point = relative(self.body, point);
        let page = self.layout.page_at(point)?;
        Some((page, self.layout.page_point(page, point)))
    }

    fn request_text(&mut self, page: usize) {
        if self.text.contains_key(&page)
            || self.ocr.as_ref().is_some_and(|ocr| ocr.pages.waiting(page))
            || self.text_request.is_some()
            || self.reopen.is_some()
            || self.error.is_some()
        {
            return;
        }
        if let Some(session) = &self.session {
            if let Ok(ticket) = session.host.text(session.doc(), page as u32) {
                self.text_request = Some((page, ticket));
            }
        }
    }

    pub(super) fn hover_text(&mut self, point: [f32; 2]) -> bool {
        if !self.contains(point) {
            return false;
        }
        let Some((page, [x, y])) = self.text_at(point) else {
            return false;
        };
        self.request_text(page);
        self.text.get(&page).is_some_and(|chars| {
            chars
                .iter()
                .any(|ch| ch.bounds.is_some_and(|bounds| inside(bounds, [x, y])))
        })
    }

    pub(super) fn fetching_at(&self, point: [f32; 2]) -> bool {
        self.error.is_none()
            && self
                .text_at(point)
                .is_some_and(|(page, _)| !self.text.contains_key(&page))
    }

    pub(super) fn begin_selection(&mut self, point: [f32; 2]) -> Option<Caret> {
        self.selection = None;
        self.select_when_ready = None;
        self.drag_when_ready = None;
        self.copy_pending = false;
        if !self.hover_text(point) {
            return None;
        }
        let (page, point) = self.text_at(point)?;
        let index = core::caret(self.text.get(&page)?, point)?;
        let caret = Caret { page, index };
        self.selection = Some(Selection::new(caret, caret));
        Some(caret)
    }

    pub(super) fn drag_selection(&mut self, start: Caret, point: [f32; 2]) {
        let p = relative(self.body, point);
        let Some(page) = self.layout.nearest_page(p[1]) else {
            return;
        };
        let on_page = self.layout.page_point(page, p);
        if let Some(chars) = self.text.get(&page) {
            self.drag_when_ready = None;
            if let Some(index) = core::caret(chars, on_page) {
                self.selection = Some(Selection::new(start, Caret { page, index }));
            } else if page != start.page {
                self.selection = Some(Selection::new(start, Caret { page, index: 0 }));
            }
        } else {
            self.drag_when_ready = Some((start, point));
            self.request_text(page);
        }
    }

    pub(super) fn clear_selection(&mut self) {
        self.selection = None;
        self.select_when_ready = None;
        self.drag_when_ready = None;
        self.copy_pending = false;
    }

    pub(super) fn select(&mut self, page: usize, from: usize, to: Option<usize>) {
        if page >= self.pages() {
            return;
        }
        self.drag_when_ready = None;
        self.selection = None;
        self.copy_pending = false;
        self.select_when_ready = Some((page, from, to));
        self.resolve_selection();
    }

    fn resolve_selection(&mut self) {
        if let Some((page, from, to)) = self.select_when_ready {
            if let Some(chars) = self.text.get(&page) {
                let count = chars.len();
                self.selection = (count > 0).then(|| {
                    Selection::new(
                        Caret {
                            page,
                            index: from.min(count),
                        },
                        Caret {
                            page,
                            index: to.unwrap_or(count).min(count),
                        },
                    )
                });
                self.select_when_ready = None;
            } else {
                self.request_text(page);
            }
        }
        if let Some((start, point)) = self.drag_when_ready {
            self.drag_selection(start, point);
        }
    }

    pub(super) fn has_selection(&self) -> bool {
        self.select_when_ready.is_some() || self.selection.is_some_and(|s| s.start != s.end)
    }

    pub(super) fn copy(&mut self, hwnd: HWND, diag: &SharedDiagnostics) {
        self.copy_pending = true;
        self.finish_copy(hwnd, diag);
    }

    pub(super) fn finish_copy(&mut self, hwnd: HWND, diag: &SharedDiagnostics) {
        if self.error.is_some() {
            self.copy_pending = false;
            return;
        }
        if !self.copy_pending || self.select_when_ready.is_some() || self.drag_when_ready.is_some()
        {
            return;
        }
        let Some(selection) = self.selection else {
            self.copy_pending = false;
            return;
        };
        let range = selection.start.page..=selection.end.page;
        if let Some(page) = range.clone().find(|page| !self.text.contains_key(page)) {
            self.request_text(page);
            return;
        }
        self.copy_pending = false;
        let copy = range
            .filter_map(|page| {
                let chars = self.text.get(&page)?;
                let text = core::copy_chars(&chars[selection.on_page(page, chars.len())]);
                (!text.is_empty()).then_some(text)
            })
            .collect::<Vec<_>>()
            .join("\n");
        if !copy.is_empty() && oriel_shell::clipboard::set_text(hwnd.0 as isize, &copy).is_ok() {
            record(
                diag,
                "pdf_copy",
                &[("chars", &copy.chars().count().to_string())],
            );
        }
    }

    /// `overlay` paints annotations on each drawn page (Quick Look ink).
    pub(super) fn draw(
        &self,
        frame: &Frame<'_>,
        palette: Palette,
        mut overlay: Option<&mut PageOverlay<'_>>,
    ) -> bool {
        self.drawn.set(None);
        let mut drew = false;
        frame.fill(self.rect, palette.surround);
        frame.clip(self.body);
        let current = self.page();
        let mut pages = self.layout.visible();
        if pages.contains(&current) {
            drew |= self.draw_page(frame, palette, current, &mut overlay);
        }
        for page in pages.by_ref().filter(|page| *page != current) {
            drew |= self.draw_page(frame, palette, page, &mut overlay);
        }
        if let Some(status) = &self.status {
            frame.rounded_fill(status.rect, 5., palette.chrome);
            status.draw(frame, palette.ink);
        }
        frame.unclip();
        if let Some(thumbs) = &self.thumb_layout {
            let rect = self.thumb_rect();
            frame.fill([rect[0], self.rect[1], rect[2], rect[3]], palette.chrome);
            if let Some(title) = &self.thumb_title {
                title.draw(frame, palette.ink);
            }
            frame.clip(rect);
            for page in core::near_first(thumbs.visible(), current) {
                let mut pos = translate(rect, thumbs.rect(page));
                if let Some(image) = self.thumbs.get(&page) {
                    let aspect = image.bitmap.height as f32 / image.bitmap.width as f32;
                    let w = width(pos).min(height(pos) / aspect);
                    let x = (pos[0] + pos[2] - w) / 2.;
                    pos[0] = x;
                    pos[2] = x + w;
                }
                page_frame(
                    frame,
                    pos,
                    if page == current {
                        palette.accent
                    } else {
                        palette.border
                    },
                );
                if let Some(image) = self.thumbs.get(&page) {
                    draw_bitmap(frame, pos, &image.bitmap);
                }
            }
            frame.unclip();
        }
        if !self.controls.is_empty() {
            frame.fill(self.bar, palette.chrome);
            for (control, label) in &self.controls {
                if (*control == Control::Thumbs && self.thumb_layout.is_some())
                    || *control == Control::Page
                {
                    frame.rounded_fill(label.rect, 3., palette.surround);
                }
                label.draw(frame, palette.ink);
            }
            if let Some(total) = &self.total {
                total.draw(frame, palette.ink);
            }
        }
        drew || self.error.is_some()
    }

    fn draw_page(
        &self,
        frame: &Frame<'_>,
        palette: Palette,
        page: usize,
        overlay: &mut Option<&mut PageOverlay<'_>>,
    ) -> bool {
        let current = self.page();
        let pos = translate(self.body, self.layout.rect(page));
        page_frame(frame, pos, palette.border);
        let mut presented = false;
        if let Some(image) = self.images.get(&page) {
            let created = Instant::now();
            presented = draw_bitmap(frame, pos, &image.bitmap);
            if presented && page == current {
                self.drawn.set(Some(page));
                if self.first_time.is_some() && self.first_upload.get().is_none() {
                    self.first_upload.set(Some(created.elapsed()));
                }
            }
        }
        if !presented {
            if let Some(image) = self.old.get(&page) {
                presented = draw_bitmap(frame, pos, image);
            }
        }
        if let Some(overlay) = overlay {
            overlay(frame, page, pos);
        }
        if let (Some(selection), Some(chars)) = (self.selection, self.text.get(&page)) {
            let zoom = self.layout.zoom();
            for [l, t, r, b] in chars[selection.on_page(page, chars.len())]
                .iter()
                .filter_map(|ch| ch.bounds)
            {
                frame.rounded_fill_alpha(
                    [
                        pos[0] + l * zoom,
                        pos[1] + t * zoom,
                        pos[0] + r * zoom,
                        pos[1] + b * zoom,
                    ],
                    0.,
                    palette.accent,
                    0.30,
                );
            }
        }
        presented
    }

    pub(super) fn painted(&mut self, diag: &SharedDiagnostics, pane: &str) -> bool {
        let Some(page) = self.drawn.take() else {
            return false;
        };
        let mut repaint = false;
        let ms = |time: Duration| format!("{:.3}", time.as_secs_f64() * 1000.);
        if let (Some((open, render)), Some(upload)) =
            (self.first_time.take(), self.first_upload.take())
        {
            record(
                diag,
                "pdf_first_page",
                &[
                    ("pane", pane),
                    ("ms", &ms(self.started.elapsed())),
                    ("open_ms", &ms(open)),
                    ("render_ms", &ms(render)),
                    ("upload_ms", &ms(upload)),
                    ("pages", &self.pages().to_string()),
                ],
            );
            if let Some(session) = &self.session {
                log_host(session.host, diag, false);
            }
        }
        if let Some((_, started)) = self.change.take_if(|(wanted, _)| *wanted == page) {
            record(
                diag,
                "pdf_page_change",
                &[
                    ("pane", pane),
                    ("ms", &ms(started.elapsed())),
                    ("page", &(page + 1).to_string()),
                ],
            );
        }
        if self.recovered_bitmap == Some(page) {
            if let Some(started) = self.recovery.take() {
                record(
                    diag,
                    "pdf_recovered",
                    &[("pane", pane), ("ms", &ms(started.elapsed()))],
                );
                if let Some(session) = &self.session {
                    log_host(session.host, diag, false);
                }
                repaint = true;
            }
            self.recovered_bitmap = None;
        }
        repaint
    }

    #[cfg(not(feature = "release"))]
    pub(super) fn busy_for_hook(&self) -> bool {
        self.error.is_none()
            && (self.change.is_some()
                || self.recovery.is_some()
                || self.select_when_ready.is_some()
                || self.copy_pending
                || self.ocr.as_ref().is_some_and(|ocr| {
                    let page = self.page();
                    ocr.pages.active().is_some()
                        || ocr.pages.waiting(page)
                        || self
                            .text_request
                            .as_ref()
                            .is_some_and(|(requested, _)| *requested == page)
                }))
    }

    #[cfg(not(feature = "release"))]
    pub(super) fn ocr_fields(&self) -> [(&'static str, String); 3] {
        let (busy, chars, selected) = self.ocr.as_ref().map_or((false, 0, 0), |ocr| {
            let page = self.page();
            let chars = self
                .text
                .get(&page)
                .filter(|_| ocr.pages.flagged(page))
                .map_or(0, Vec::len);
            let selected = self.selection.map_or(0, |s| s.on_page(page, chars).len());
            (ocr.busy_on(page), chars, selected)
        });
        [
            ("ocr_busy", u8::from(busy).to_string()),
            ("ocr_chars", chars.to_string()),
            ("ocr_selected", selected.to_string()),
        ]
    }

    #[cfg(not(feature = "release"))]
    pub(super) fn log_state(&self, diag: &SharedDiagnostics, pane: &str) {
        let selection_len = self.selection.map_or(0, |selection| {
            self.text
                .iter()
                .map(|(&page, chars)| selection.on_page(page, chars.len()).len())
                .sum::<usize>()
        });
        record(
            diag,
            "pdf_state",
            &[
                ("pane", pane),
                (
                    "page",
                    &if self.pages() > 0 {
                        (self.page() + 1).to_string()
                    } else {
                        "0".into()
                    },
                ),
                ("pages", &self.pages().to_string()),
                ("zoom", &self.layout.zoom().to_string()),
                ("thumbs", &self.thumbs.len().to_string()),
                ("thumbs_open", &self.thumbs_open().to_string()),
                (
                    "sidebar_width",
                    &if self.thumbs_open() {
                        self.sidebar_width
                    } else {
                        0.
                    }
                    .to_string(),
                ),
                ("selection_len", &selection_len.to_string()),
                (
                    "bitmaps",
                    &(self.images.len() + self.old.len() + self.thumbs.len()).to_string(),
                ),
                ("text_pages", &self.text.len().to_string()),
                (
                    "ocr_active",
                    &self
                        .ocr
                        .as_ref()
                        .and_then(|ocr| ocr.pages.active())
                        .map_or(0, |(_, page)| page + 1)
                        .to_string(),
                ),
            ],
        );
    }

    #[cfg(not(feature = "release"))]
    pub(super) fn zoom_arg(&mut self, arg: &str) -> bool {
        let zoom = match arg {
            "fit" => Zoom::Fit,
            "1:1" => Zoom::Actual,
            "in" => Zoom::In,
            "out" => Zoom::Out,
            _ => match arg.trim_end_matches('%').parse::<f32>() {
                Ok(n) if n.is_finite() => Zoom::Percent(n),
                _ => return false,
            },
        };
        self.zoom(zoom, None);
        true
    }
}

fn request_render(session: &Session, page: usize, bound: [u32; 2]) -> Result<Render, PdfError> {
    let cancel = Arc::new(AtomicBool::new(false));
    let ticket =
        session
            .host
            .render_cancellable(session.doc(), page as u32, bound, cancel.clone())?;
    Ok(Render {
        ticket,
        page,
        bound,
        cancel,
    })
}

fn error_text(strings: &Strings, error: &PdfError) -> &'static str {
    match error {
        PdfError::Document(ErrorCode::TooLarge) => strings.pdf_too_large(),
        PdfError::HostUnavailable | PdfError::HostLost => strings.pdf_unavailable(),
        _ => strings.pdf_corrupt(),
    }
}

fn page_frame(frame: &Frame<'_>, r: [f32; 4], border: u32) {
    let px = 1. / frame.dpi_scale();
    frame.rounded_fill_alpha(
        [r[0] + 2., r[1] + 2., r[2] + 3., r[3] + 4.],
        0.,
        crate::theme::viewer::PDF_SHADOW,
        0.2,
    );
    frame.fill([r[0] - px, r[1] - px, r[2] + px, r[3] + px], border);
    frame.fill(r, crate::theme::viewer::WHITE);
}

fn draw_bitmap(frame: &Frame<'_>, rect: [f32; 4], bitmap: &IconBitmap) -> bool {
    frame.bitmap(
        rect,
        bitmap.width,
        bitmap.height,
        bitmap.stride,
        &bitmap.pixels,
        1.,
    )
}

type ControlBounds = (Control, [f32; 4], Option<[f32; 4]>);

fn control_geometry(bar: [f32; 4], pages: usize, scale: f32) -> ([ControlBounds; 9], f32) {
    use Control::*;
    let digits = (pages.ilog10() + 1) as f32;
    let edit_width = (digits * 8. + 10.).max(30.);
    let buttons = [
        (Previous, 24.),
        (Page, edit_width + digits * 7. + 16.),
        (Next, 24.),
        (Out, 25.),
        (Percent, 51.),
        (In, 25.),
        (Fit, 26.),
        (Actual, 27.),
        (Thumbs, 26.),
    ];
    let total_width = buttons.iter().map(|(_, w)| w).sum::<f32>();
    let scale = scale.min(width(bar).max(0.) / total_width);
    let mut x = bar[2] - total_width * scale;
    let bounds = buttons.map(|(control, w)| {
        let r = [x, bar[1], x + w * scale, bar[3]];
        x = r[2];
        if control == Page {
            let inset_y = scale.min(height(r).max(0.) / 4.);
            let edit = [
                r[0] + 2. * scale,
                r[1] + inset_y,
                r[0] + edit_width * scale,
                r[3] - inset_y,
            ];
            (control, edit, Some([edit[2], edit[1], r[2], edit[3]]))
        } else {
            (control, r, None)
        }
    });
    (bounds, scale)
}

fn width(r: [f32; 4]) -> f32 {
    (r[2] - r[0]).max(1.)
}
fn height(r: [f32; 4]) -> f32 {
    (r[3] - r[1]).max(1.)
}
fn relative(r: [f32; 4], p: [f32; 2]) -> [f32; 2] {
    [p[0] - r[0], p[1] - r[1]]
}
fn translate(r: [f32; 4], [l, t, right, b]: [f32; 4]) -> [f32; 4] {
    [r[0] + l, r[1] + t, r[0] + right, r[1] + b]
}

pub(in crate::window) fn prewarm() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let _ = std::thread::Builder::new()
            .name("oriel-pdf-prewarm".into())
            .spawn(|| {
                let host = PdfHost::global().ok();
                if let Some(host) = host {
                    let _ = host.prespawn();
                }
                if let Ok(root) = snapshot::cache_root() {
                    if let Err(error) = snapshot::sweep_stale(&root) {
                        oriel_core::log::warn(&format!("pdf snapshot sweep: {error}"));
                    }
                }
                if let Some(host) = host {
                    let deadline = Instant::now() + core::CONTROL_TIMEOUT * 2;
                    while host.pid().is_none() && Instant::now() < deadline {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    host_state(host, false, |fields| hub::hub_event("pdf_host", fields));
                }
            });
    });
}

pub(super) fn log_host(host: &PdfHost, diag: &SharedDiagnostics, force: bool) {
    host_state(host, force, |fields| record(diag, "pdf_host", fields));
}

fn host_state(host: &PdfHost, force: bool, emit: impl FnOnce(&[(&str, &str)])) {
    use std::sync::atomic::AtomicU64;
    static LAST: AtomicU64 = AtomicU64::new(0);
    let c = host.counters();
    let pid = host.pid().unwrap_or(0);
    if force || (pid != 0 && LAST.fetch_max(c.spawns, Ordering::Relaxed) < c.spawns) {
        emit(&[
            ("spawn_ms", &c.last_spawn_ms.to_string()),
            ("ready_ms", &c.last_ready_ms.to_string()),
            ("pid", &pid.to_string()),
            ("rid", &c.integrity_rid.to_string()),
            ("deaths", &c.deaths.to_string()),
        ]);
    }
}

#[cfg(test)]
mod panel_tests {
    use super::*;

    fn reader() -> Reader {
        let now = Instant::now();
        let mut reader = Reader::new(
            Err(PdfError::HostUnavailable),
            &Request {
                pane: PaneId(1),
                generation: 1,
                target: worker::Target {
                    entry_meta: None,
                    path: PathBuf::new(),
                    folder: false,
                    show_hidden: false,
                },
                show_hex: false,
                show_hash: false,
                quick_look: false,
                icon_size: oriel_shell::IconSize::new(16),
                image_box: [1; 2],
                pdf_dpi: 1.,
                strings: &crate::strings::EN,
                cancel: Arc::new(AtomicBool::new(false)),
                started: now,
                #[cfg(not(feature = "release"))]
                selected_at: now,
            },
        );
        reader.layout = Layout::new(vec![[600., 800.]; 20], [1.; 2]);
        reader
    }

    #[test]
    fn quicklook_floating_controls_leave_the_page_height_intact() {
        let mut reader = reader();
        let rect = [0., 32., 500., 354.];
        reader.quick = true;
        reader.resize((rect, None), 1.);
        assert_eq!(reader.body(), rect);
        reader.toggle_thumbs();
        reader.resize((rect, None), 1.);
        assert_eq!(reader.body()[0], SIDEBAR_WIDTH);
        assert_eq!(reader.body()[3], rect[3]);
    }

    #[test]
    fn panel_thumbnails_and_controls_fit_at_320_and_160_dip() {
        let mut reader = reader();
        let mut previous_thumb = THUMB_WIDTH + 1.;
        for panel_width in [320., 160.] {
            let rect = [12., 0., panel_width - 12., 220.];
            reader.resize((rect, None), oriel_preview::panel::scale(panel_width));
            if !reader.thumbs_open() {
                reader.jump(9);
                reader.toggle_thumbs();
                reader.resize((rect, None), oriel_preview::panel::scale(panel_width));
            }
            assert!(reader.thumbs_open());
            assert_eq!(reader.page(), 9);
            assert!(width(reader.body) >= width(reader.rect) * 0.58 - 0.001);
            assert!(width(reader.body) >= 64.);
            assert!(reader.thumb_width < previous_thumb);
            previous_thumb = reader.thumb_width;
            let thumbs = reader.thumb_layout.as_ref().unwrap();
            assert_eq!(thumbs.sizes()[9][0], reader.thumb_width);
            assert!(thumbs.visible().contains(&reader.page()));

            let (buttons, _) = control_geometry(
                reader.bar,
                reader.pages(),
                oriel_preview::panel::scale(panel_width),
            );
            assert_eq!(buttons[1].0, Control::Page);
            assert_eq!(buttons[8].0, Control::Thumbs);
            for (_, rect, _) in buttons {
                assert!(width(rect) > 0. && height(rect) > 0.);
                assert!(rect[0] >= reader.bar[0] - 0.001 && rect[2] <= reader.bar[2] + 0.001);
            }
            let (_, page, total) = buttons[1];
            let total = total.unwrap();
            assert!(width(total) > 0.);
            assert_eq!(page[2], total[0]);
        }
        reader.toggle_thumbs();
        reader.resize((reader.rect, None), 0.5);
        assert!(!reader.thumbs_open());
        assert_eq!(width(reader.body), width(reader.rect));
    }
}
