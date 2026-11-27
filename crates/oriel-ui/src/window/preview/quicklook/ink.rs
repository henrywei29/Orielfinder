//! Quick Look annotation tools (M6.8, 08 §6) for PDFs, Office previews and images:
//! tool state, one sheet per document while the window lives (§6.4), drafts, masked
//! text, burned mosaic composites (worker) and the one-at-a-time copy / export task.
use super::*;
use oriel_preview::annotate::{
    geometry, masks,
    prefs::{self, Group, LabelPreset},
    Annotation, Sheet, Tool,
};
use oriel_render::{InkCache, InkMark, InkShape, TextLayout};
use std::{collections::HashMap, sync::mpsc};

mod panel;
mod task;
pub(super) use panel::Hit;

/// Mosaic composites and copy / export results are ready (Quick Look HWND).
pub(super) const WM_INK_READY: u32 = WM_APP + 67;
/// Posted `WM_COMMAND` ids on the Quick Look HWND (modal UI outside App borrows).
pub(super) const CMD_LABEL: u16 = 105;
pub(super) const CMD_PRESETS: u16 = 106;
pub(super) const CMD_COLOR: u16 = 107;
const TOAST_EXPORT_MS: u32 = 4000;
const TOAST_REVEAL_MS: u32 = 6000;

/// Page-width units (x ∈ [0, 1], y ∈ [0, aspect]) for one annotation.
pub(super) fn mark(item: &Annotation, aspect: f32) -> InkMark {
    let map = |[u, v]: [f32; 2]| [u, v * aspect];
    let points = || item.points.iter().copied().map(map).collect::<Vec<_>>();
    match item.tool {
        Tool::Rect => {
            let [l, t, r, b] = item.rect().unwrap_or_default();
            InkMark::Line {
                points: vec![map([l, t]), map([r, t]), map([r, b]), map([l, b])],
                width: item.width,
                color: item.color,
                alpha: item.alpha(),
                closed: true,
            }
        }
        Tool::Text => InkMark::Text {
            origin: map(item.points.first().copied().unwrap_or_default()),
            text: item.text.clone(),
            size: geometry::text_size(item.width, 1.0),
            color: item.color,
            alpha: item.alpha(),
        },
        Tool::MosaicRect | Tool::RedactRect => {
            let [l, t, r, b] = item.rect().unwrap_or_default();
            let shape = InkShape::Rect([l, t * aspect, r, b * aspect]);
            if item.tool.mosaic() {
                InkMark::Mosaic(shape)
            } else {
                InkMark::Redact(shape)
            }
        }
        Tool::MosaicPen | Tool::RedactPen => {
            let shape = InkShape::Brush {
                points: points(),
                radius: geometry::brush_radius(item.width, 1.0),
            };
            if item.tool.mosaic() {
                InkMark::Mosaic(shape)
            } else {
                InkMark::Redact(shape)
            }
        }
        _ => InkMark::Line {
            points: points(),
            width: item.width,
            color: item.color,
            alpha: item.alpha(),
            closed: false,
        },
    }
}

#[derive(Default)]
struct PageInk {
    marks: Vec<InkMark>,
    cache: InkCache,
    revision: u64,
    last_mosaic: Option<usize>,
}

impl PageInk {
    fn update_mosaic(&mut self) {
        self.last_mosaic = self
            .marks
            .iter()
            .rposition(|m| matches!(m, InkMark::Mosaic(_)));
        self.revision += 1;
    }
}

struct Doc {
    key: String,
    image: bool,
    /// Displayed height / width per page.
    aspects: Vec<f32>,
}

struct Composite {
    key: (usize, u64),
    pixels: Arc<[u8]>,
    size: [u32; 2],
    /// Marks burned into it (the page's first `marks` entries).
    marks: usize,
}

/// A page bitmap under the ink: page, pixels, [width, height, stride].
pub(super) type Base<'a> = (u32, &'a Arc<[u8]>, [u32; 3]);

struct BurnJob {
    page: u32,
    key: (usize, u64),
    base: Arc<[u8]>,
    size: [u32; 2],
    stride: u32,
    marks: Vec<InkMark>,
}

struct BurnDone {
    page: u32,
    key: (usize, u64),
    pixels: Option<Vec<u8>>,
    size: [u32; 2],
    marks: usize,
    ms: f64,
}

struct Burner {
    tx: mpsc::Sender<BurnJob>,
    rx: mpsc::Receiver<BurnDone>,
    pending: HashMap<u32, (usize, u64)>,
}

impl Burner {
    fn spawn(slot: Arc<AtomicIsize>) -> Option<Self> {
        let (tx, jobs) = mpsc::channel::<BurnJob>();
        let (done, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("oriel-ink-burn".into())
            .spawn(move || {
                while let Ok(mut job) = jobs.recv() {
                    // Only the newest job per page matters.
                    while let Ok(next) = jobs.try_recv() {
                        if next.page == job.page {
                            job = next;
                        } else {
                            let _ = Self::run(&done, job, &slot);
                            job = next;
                        }
                    }
                    if Self::run(&done, job, &slot).is_err() {
                        break;
                    }
                }
            })
            .ok()?;
        Some(Self {
            tx,
            rx,
            pending: HashMap::new(),
        })
    }

    fn run(
        done: &mpsc::Sender<BurnDone>,
        job: BurnJob,
        slot: &Arc<AtomicIsize>,
    ) -> std::result::Result<(), mpsc::SendError<BurnDone>> {
        let started = Instant::now();
        let [w, h] = job.size;
        let row = (w * 4) as usize;
        let mut pixels = Vec::with_capacity(row * h as usize);
        for y in 0..h as usize {
            let from = y * job.stride as usize;
            pixels.extend_from_slice(job.base.get(from..from + row).unwrap_or(&[]));
        }
        let ok = pixels.len() == row * h as usize
            && oriel_render::burn(&mut pixels, job.size, &job.marks).is_ok();
        done.send(BurnDone {
            page: job.page,
            key: job.key,
            pixels: ok.then_some(pixels),
            size: job.size,
            marks: job.marks.len(),
            ms: started.elapsed().as_secs_f64() * 1000.0,
        })?;
        let hwnd = slot.load(Ordering::Acquire);
        if hwnd != 0 {
            let _ = platform::post(HWND(hwnd as *mut _), WM_INK_READY);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Slider {
    Width,
    Opacity,
}

pub(super) enum Drag {
    Draw,
    Slider(Slider),
    Group {
        group: Group,
        start: [f32; 2],
        point: [f32; 2],
        initial: Vec<Group>,
        moved: bool,
    },
}

pub(super) struct Task {
    copy: bool,
    rx: mpsc::Receiver<task::Outcome>,
}

pub(super) struct Ink {
    pub open: bool,
    pub tool: Tool,
    pub color: u32,
    pub width: u8,
    opacity: [u8; 10],
    pub text: String,
    pub presets: Vec<LabelPreset>,
    pub order: Vec<Group>,
    pub editing: bool,
    pub status: Option<&'static str>,
    sheets: HashMap<String, Sheet>,
    doc: Option<Doc>,
    pages: HashMap<u32, PageInk>,
    draft: Option<(Annotation, InkCache)>,
    composites: HashMap<u32, Composite>,
    burner: Option<Burner>,
    task: Option<Task>,
    pub drag: Option<Drag>,
    pub hover: Option<Hit>,
    /// PR-13: tooltips (Quick Look buttons and this panel) appear only after the hover delay.
    pub tip_ready: bool,
    pub label_edit: Option<edit::EditHost>,
    /// Toolbar order waiting for the App to save it (`PreviewToolbarOrderJson`).
    pub save_order: Option<String>,
    /// PR-30: rows scrolled out of a panel taller than the window.
    pub panel_scroll: f32,
    layout: Option<panel::Layout>,
    texts: panel::Texts,
    custom_colors: [u32; 16],
    #[cfg(not(feature = "release"))]
    pub burn_ms: Option<f64>,
}

impl Ink {
    pub(super) fn new(settings: &oriel_core::settings::Settings) -> Self {
        let mut opacity = [100u8; 10];
        opacity[Tool::Highlighter.index()] = 30;
        Self {
            open: false,
            tool: Tool::Pan,
            color: oriel_preview::annotate::DEFAULT_COLOR,
            width: oriel_preview::annotate::DEFAULT_WIDTH_STEP,
            opacity,
            text: oriel_preview::annotate::DEFAULT_LABEL.into(),
            presets: prefs::label_presets(settings.string_value(prefs::LABEL_PRESETS_KEY)),
            order: prefs::toolbar_order(settings.string_value(prefs::TOOLBAR_ORDER_KEY)),
            editing: false,
            status: None,
            sheets: HashMap::new(),
            doc: None,
            pages: HashMap::new(),
            draft: None,
            composites: HashMap::new(),
            burner: None,
            task: None,
            drag: None,
            hover: None,
            tip_ready: false,
            label_edit: None,
            save_order: None,
            panel_scroll: 0.0,
            layout: None,
            texts: panel::Texts::default(),
            custom_colors: [0xFFFFFF; 16],
            #[cfg(not(feature = "release"))]
            burn_ms: None,
        }
    }

    pub(super) fn opacity(&self, tool: Tool) -> u8 {
        self.opacity[tool.index()]
    }

    pub(super) fn set_opacity(&mut self, percent: u8) {
        if !self.tool.mask() {
            self.opacity[self.tool.index()] = percent.clamp(10, 100);
            self.texts.dirty = true;
        }
    }

    pub(super) fn select_tool(&mut self, tool: Tool) {
        self.tool = tool;
        self.texts.dirty = true;
    }

    pub(super) fn set_color(&mut self, color: u32) {
        self.color = color & 0xFF_FFFF;
        self.texts.dirty = true;
    }

    pub(super) fn set_width(&mut self, step: u8) {
        self.width = step.clamp(1, 24);
        self.texts.dirty = true;
    }

    pub(super) fn set_text(&mut self, text: String) {
        self.text = text
            .chars()
            .take(oriel_preview::annotate::MAX_LABEL_CHARS)
            .collect();
        self.texts.dirty = true;
    }

    pub(super) fn sheet(&self) -> Option<&Sheet> {
        self.sheets.get(&self.doc.as_ref()?.key)
    }

    pub(super) fn busy(&self) -> bool {
        self.task.is_some()
    }

    pub(super) fn drawing(&self) -> bool {
        self.open && self.tool.draws()
    }

    /// Forgets device bitmaps and the current document view (sheets stay).
    pub(super) fn retire(&mut self, gfx: &Gfx) {
        for (_, composite) in self.composites.drain() {
            gfx.release_bitmap(&composite.pixels);
        }
        if let Some(burner) = &mut self.burner {
            burner.pending.clear();
        }
        self.pages.clear();
        self.doc = None;
        self.draft = None;
        self.drag = None;
    }

    /// Binds the shown document (`key` = resolved path). Rebuilds the page marks and
    /// the reader's masks when the document changed.
    pub(super) fn bind(
        &mut self,
        key: &str,
        image: bool,
        aspects: Vec<f32>,
        reader: Option<&mut pdf::Reader>,
        gfx: &Gfx,
    ) {
        if self
            .doc
            .as_ref()
            .is_some_and(|doc| doc.key == key && doc.aspects.len() == aspects.len())
        {
            return;
        }
        self.retire(gfx);
        let sheet = self.sheets.entry(key.to_owned()).or_default();
        for item in sheet.items() {
            let aspect = aspects.get(item.page as usize).copied().unwrap_or(1.0);
            self.pages
                .entry(item.page)
                .or_default()
                .marks
                .push(mark(item, aspect));
        }
        for page in self.pages.values_mut() {
            page.update_mosaic();
        }
        self.doc = Some(Doc {
            key: key.to_owned(),
            image,
            aspects,
        });
        if let Some(reader) = reader {
            let pages: Vec<u32> = self.pages.keys().copied().collect();
            for page in pages {
                self.push_masks(page, reader);
            }
        }
    }

    fn aspect(&self, page: u32) -> f32 {
        self.doc
            .as_ref()
            .and_then(|doc| doc.aspects.get(page as usize))
            .copied()
            .unwrap_or(1.0)
    }

    fn draft_masks(&self) -> bool {
        self.draft
            .as_ref()
            .is_some_and(|(draft, _)| draft.tool.mask())
    }

    fn push_masks(&self, page: u32, reader: &mut pdf::Reader) {
        if self.sheet().is_some() {
            reader.set_masks(page as usize, self.page_masks(page));
        }
    }

    /// Mosaic / redaction masks of a page of the bound document (images: page 0).
    pub(super) fn page_masks(&self, page: u32) -> Vec<masks::Mask> {
        let Some(sheet) = self.sheet() else {
            return Vec::new();
        };
        let aspect = self.aspect(page);
        // PR-28: a redaction / mosaic being dragged already hides the text under it.
        let draft = self
            .draft
            .as_ref()
            .map(|(draft, _)| draft)
            .filter(|draft| draft.page == page && draft.tool.mask());
        // Brush radius is a width fraction: its height fraction is radius / aspect.
        masks::page_masks(
            sheet.on_page(page).chain(draft),
            1.0 / aspect.max(f32::MIN_POSITIVE),
        )
    }

    pub(super) fn begin(&mut self, page: u32, point: [f32; 2]) {
        let tool = self.tool;
        let draft = Annotation {
            tool,
            color: self.color,
            width: f32::from(self.width) / 1000.0,
            opacity: Some(if tool.mask() {
                1.0
            } else {
                f32::from(self.opacity(tool)) / 100.0
            }),
            points: vec![oriel_preview::annotate::clamp_point(point)],
            text: if tool == Tool::Text {
                self.text.clone()
            } else {
                String::new()
            },
            page,
        };
        self.draft = Some((draft, InkCache::default()));
        self.drag = Some(Drag::Draw);
    }

    pub(super) fn extend(&mut self, point: [f32; 2]) {
        if let Some((draft, cache)) = &mut self.draft {
            oriel_preview::annotate::extend_draft(draft, point);
            cache.clear();
        }
    }

    /// Commits the draft; invalid drafts (e.g. empty label) are dropped like legacy.
    pub(super) fn commit(&mut self, reader: Option<&mut pdf::Reader>) -> bool {
        let Some((draft, _)) = self.draft.take() else {
            return false;
        };
        if matches!(self.drag, Some(Drag::Draw)) {
            self.drag = None;
        }
        let draft = oriel_preview::annotate::finish_draft(draft);
        let Some(doc) = &self.doc else {
            return false;
        };
        let image = doc.image;
        let page = draft.page;
        let aspect = self.aspect(page);
        let ink = mark(&draft, aspect);
        let mask = draft.tool.mask();
        let Some(sheet) = self.sheets.get_mut(&doc.key) else {
            return false;
        };
        if sheet.push(draft, image).is_err() {
            return false;
        }
        let page_ink = self.pages.entry(page).or_default();
        page_ink.marks.push(ink);
        page_ink.update_mosaic();
        if mask {
            if let Some(reader) = reader {
                self.push_masks(page, reader);
            }
        }
        true
    }

    pub(super) fn undo(&mut self, reader: Option<&mut pdf::Reader>) -> bool {
        let Some(key) = self.doc.as_ref().map(|doc| doc.key.clone()) else {
            return false;
        };
        let Some(item) = self.sheets.get_mut(&key).and_then(Sheet::undo) else {
            return false;
        };
        if let Some(page) = self.pages.get_mut(&item.page) {
            page.marks.pop();
            page.cache.truncate(page.marks.len());
            page.update_mosaic();
        }
        if item.tool.mask() {
            if let Some(reader) = reader {
                self.push_masks(item.page, reader);
            }
        }
        true
    }

    /// Requests burned composites for visible pages that end with a mosaic.
    pub(super) fn request_composites(&mut self, bases: &[Base<'_>], slot: &Arc<AtomicIsize>) {
        for &(page, base, [w, h, stride]) in bases {
            let Some(page_ink) = self.pages.get(&page) else {
                continue;
            };
            let Some(last) = page_ink.last_mosaic else {
                continue;
            };
            let key = (Arc::as_ptr(base) as *const u8 as usize, page_ink.revision);
            if self.composites.get(&page).is_some_and(|c| c.key == key) {
                continue;
            }
            if self.burner.is_none() {
                self.burner = Burner::spawn(slot.clone());
            }
            let Some(burner) = &mut self.burner else {
                return;
            };
            if burner.pending.get(&page) == Some(&key) {
                continue;
            }
            let job = BurnJob {
                page,
                key,
                base: base.clone(),
                size: [w, h],
                stride,
                marks: page_ink.marks[..=last].to_vec(),
            };
            if burner.tx.send(job).is_ok() {
                burner.pending.insert(page, key);
            }
        }
    }

    /// Takes finished composites; true when something changed.
    pub(super) fn receive_composites(&mut self, gfx: &Gfx) -> bool {
        let mut changed = false;
        let Some(burner) = &mut self.burner else {
            return false;
        };
        while let Ok(done) = burner.rx.try_recv() {
            if burner.pending.get(&done.page) == Some(&done.key) {
                burner.pending.remove(&done.page);
            }
            #[cfg(not(feature = "release"))]
            {
                self.burn_ms = Some(done.ms);
            }
            #[cfg(feature = "release")]
            let _ = done.ms;
            let current = self
                .pages
                .get(&done.page)
                .is_some_and(|page| page.revision == done.key.1);
            if let (true, Some(pixels)) = (current, done.pixels) {
                if let Some(old) = self.composites.insert(
                    done.page,
                    Composite {
                        key: done.key,
                        pixels: pixels.into(),
                        size: done.size,
                        marks: done.marks,
                    },
                ) {
                    gfx.release_bitmap(&old.pixels);
                }
                changed = true;
            }
        }
        changed
    }

    /// Paints a page's annotations. `dest` is the page as shown (rotated by `turns`),
    /// `base` the bitmap drawn under it (composites are keyed by it).
    pub(super) fn draw_page(
        &mut self,
        frame: &Frame<'_>,
        page: u32,
        dest: [f32; 4],
        turns: u8,
        base: Option<&Arc<[u8]>>,
    ) {
        let [l, t, r, b] = dest;
        let centre = [(l + r) * 0.5, (t + b) * 0.5];
        let (mut w, mut h) = (r - l, b - t);
        if turns % 2 == 1 {
            std::mem::swap(&mut w, &mut h);
        }
        let origin = [centre[0] - w * 0.5, centre[1] - h * 0.5];
        let rotation = (!turns.is_multiple_of(4)).then_some((turns, centre));
        if let Some(page_ink) = self.pages.get_mut(&page) {
            // PR-27: until the new composite arrives (after a stroke or a zoom step) the previous
            // one stays on screen (scaled), so mosaics never flash the black placeholder. Marks it
            // does not contain are drawn on top as usual.
            let composite = page_ink.last_mosaic.and_then(|_| {
                base?;
                self.composites
                    .get(&page)
                    .filter(|c| c.marks <= page_ink.marks.len())
                    .map(|c| (c, c.marks))
            });
            let skip = match composite {
                Some((composite, skip)) => {
                    let [cw, ch] = composite.size;
                    if turns.is_multiple_of(4) {
                        frame.bitmap(dest, cw, ch, cw * 4, &composite.pixels, 1.0);
                    } else {
                        frame.bitmap_quarter_turn(dest, [cw, ch, cw * 4], &composite.pixels, turns);
                    }
                    skip
                }
                None => 0,
            };
            frame.ink(
                origin,
                w,
                rotation,
                &page_ink.marks,
                skip,
                &mut page_ink.cache,
                true,
            );
        }
        if let Some((draft, cache)) = &mut self.draft {
            if draft.page == page {
                let aspect = self
                    .doc
                    .as_ref()
                    .and_then(|doc| doc.aspects.get(page as usize))
                    .copied()
                    .unwrap_or(1.0);
                let marks = [mark(draft, aspect)];
                frame.ink(origin, w, rotation, &marks, 0, cache, true);
            }
        }
    }

    pub(super) fn start_task(&mut self, copy: bool, rx: mpsc::Receiver<task::Outcome>) {
        self.task = Some(Task { copy, rx });
    }

    pub(super) fn take_outcome(&mut self) -> Option<(bool, task::Outcome)> {
        let task = self.task.as_ref()?;
        match task.rx.try_recv() {
            Ok(outcome) => {
                let copy = task.copy;
                self.task = None;
                Some((copy, outcome))
            }
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                let copy = task.copy;
                self.task = None;
                Some((copy, task::Outcome::Failed("worker ended".into())))
            }
        }
    }

    #[cfg(not(feature = "release"))]
    pub(super) fn state_fields(&self) -> Vec<(&'static str, String)> {
        let sheet = self.sheet();
        vec![
            ("ink_open", self.open.to_string()),
            ("ink_tool", self.tool.id().to_owned()),
            (
                "ink_color",
                oriel_preview::annotate::format_color(self.color),
            ),
            ("ink_width", self.width.to_string()),
            ("ink_opacity", self.opacity(self.tool).to_string()),
            ("ink_text", self.text.clone()),
            (
                "ink_count",
                sheet.map_or(0, |s| s.items().len()).to_string(),
            ),
            (
                "ink_order",
                self.order
                    .iter()
                    .map(|g| g.id())
                    .collect::<Vec<_>>()
                    .join("|"),
            ),
            ("ink_editing", self.editing.to_string()),
            ("ink_status", self.status.unwrap_or_default().to_owned()),
            ("ink_busy", self.busy().to_string()),
            ("ink_composites", self.composites.len().to_string()),
            (
                "ink_composite_width",
                self.composites
                    .values()
                    .map(|c| c.size[0])
                    .max()
                    .unwrap_or(0)
                    .to_string(),
            ),
            ("ink_presets", self.presets.len().to_string()),
        ]
    }
}

impl Window {
    fn ink_key(&self) -> Option<(String, bool, Vec<f32>)> {
        let result = self.state.result.as_ref()?;
        let key = result.path.to_string_lossy().to_lowercase();
        if let Some(reader) = &self.state.pdf {
            let aspects = (0..reader.pages())
                .filter_map(|page| reader.page_size(page))
                .map(|[w, h]| h / w)
                .collect::<Vec<_>>();
            return (!aspects.is_empty()).then_some((key, false, aspects));
        }
        match &result.payload {
            Payload::Image(image) if image.source == payload::ImageSource::Decoded => {
                let [w, h] = image.original;
                Some((key, true, vec![h as f32 / w.max(1) as f32]))
            }
            _ => None,
        }
    }

    /// Before painting: bind the document and ask for composites.
    pub(super) fn ink_prepare(&mut self) {
        match self.ink_key() {
            Some((key, image, aspects)) => {
                self.ink.bind(
                    &key,
                    image,
                    aspects,
                    self.state.pdf.as_deref_mut(),
                    &self.gfx,
                );
            }
            None => self.ink.retire(&self.gfx),
        }
        if self.ink_available() {
            let anchor = self.ink_anchor();
            let image = self.ink_image();
            let limit = client_size(self.hwnd).1 as f32 * 96.0 / self.gfx.dpi() - 8.0;
            self.ink
                .layout(anchor, limit, image, &self.text, self.strings);
        }
        let mut bases = Vec::new();
        if let Some(reader) = &self.state.pdf {
            for (page, _) in reader.page_rects() {
                if let Some(bitmap) = reader.page_bitmap(page) {
                    bases.push((
                        page as u32,
                        bitmap.pixels.clone(),
                        [bitmap.width, bitmap.height, bitmap.stride],
                    ));
                }
            }
        } else if let Some(Payload::Image(image)) = self.state.result.as_ref().map(|r| &r.payload) {
            let b = &image.bitmap;
            bases.push((0, b.pixels.clone(), [b.width, b.height, b.stride]));
        }
        let refs: Vec<_> = bases.iter().map(|(p, a, d)| (*p, a, *d)).collect();
        self.ink.request_composites(&refs, &self.slot);
    }

    pub(super) fn ink_available(&self) -> bool {
        self.ink.doc.is_some()
    }

    /// PR-30: the wheel over a panel taller than the window scrolls the panel (not
    /// while the inline label EDIT is placed over it).
    pub(super) fn ink_panel_wheel(&mut self, point: [f32; 2], delta: f32) -> bool {
        if !self.ink.open || !self.ink_available() {
            return false;
        }
        let Some(layout) = &self.ink.layout else {
            return false;
        };
        if !layout.inside(point) {
            return false;
        }
        if layout.scroll_max > 0.0 && self.ink.label_edit.is_none() {
            let next = (self.ink.panel_scroll - delta * 40.0).clamp(0.0, layout.scroll_max);
            if next != self.ink.panel_scroll {
                self.ink.panel_scroll = next;
                invalidate(self.hwnd);
            }
        }
        true
    }

    fn ink_image(&self) -> bool {
        self.ink.doc.as_ref().is_some_and(|doc| doc.image)
    }

    /// Top-right corner of the toggle button: inside the reader body (the reader's
    /// status label sits top-left) or the image content area.
    fn ink_anchor(&self) -> [f32; 2] {
        let body = self
            .state
            .pdf
            .as_ref()
            .map_or_else(|| self.content(), |reader| reader.body());
        [body[2] - 8.0, body[1] + 8.0]
    }

    /// The page under `point` as fractions (images: before the Quick Look rotation).
    pub(super) fn ink_surface(
        &self,
        point: [f32; 2],
        page: Option<u32>,
    ) -> Option<(u32, [f32; 2])> {
        if let Some(reader) = &self.state.pdf {
            return reader
                .page_fraction(point, page.map(|p| p as usize))
                .map(|(page, fraction)| (page as u32, fraction));
        }
        let view = self.state.image_view.as_ref()?;
        let [l, t, r, b] = view.dest();
        if page.is_none() && !(point[0] >= l && point[0] < r && point[1] >= t && point[1] < b) {
            return None;
        }
        let shown = [(point[0] - l) / (r - l), (point[1] - t) / (b - t)];
        Some((
            0,
            geometry::unrotate_point(shown, self.rotation.quarter_turns()),
        ))
    }

    /// Pointer down: toggle / panel / drawing. `Some(capture)` when consumed.
    pub(super) fn ink_pointer_down(&mut self, point: [f32; 2]) -> Option<bool> {
        if !self.ink_available() {
            return None;
        }
        let image = self.ink_image();
        let hit = self
            .ink
            .layout
            .as_ref()
            .and_then(|layout| layout.hit(point, self.ink.open, image, &self.ink.order));
        if let Some(hit) = hit {
            return Some(self.ink_press(hit, point));
        }
        if self.ink.open && self.ink.layout.as_ref().is_some_and(|l| l.inside(point)) {
            return Some(false);
        }
        if self.ink.drawing() {
            let (page, fraction) = self.ink_surface(point, None)?;
            self.ink.begin(page, fraction);
            self.input(InputKind::Drag);
            invalidate(self.hwnd);
            return Some(true);
        }
        None
    }

    /// Pointer move while the ink owns the drag. True when consumed.
    pub(super) fn ink_pointer_move(&mut self, point: [f32; 2]) -> bool {
        let hover =
            self.ink.layout.as_ref().and_then(|layout| {
                layout.hit(point, self.ink.open, self.ink_image(), &self.ink.order)
            });
        if hover != self.ink.hover {
            self.ink.hover = hover;
            invalidate(self.hwnd);
        }
        match &mut self.ink.drag {
            Some(Drag::Draw) => {
                let page = self.ink.draft.as_ref().map(|(d, _)| d.page);
                if let Some((_, fraction)) = self.ink_surface(point, page) {
                    self.ink.extend(fraction);
                    if let (Some(page), Some(reader)) = (page, self.state.pdf.as_deref_mut()) {
                        if self.ink.draft_masks() {
                            self.ink.push_masks(page, reader);
                        }
                    }
                    self.input(InputKind::Drag);
                    invalidate(self.hwnd);
                }
                true
            }
            Some(Drag::Slider(slider)) => {
                let slider = *slider;
                self.ink_slider(slider, point[0]);
                true
            }
            Some(Drag::Group {
                group,
                start,
                point: last,
                initial,
                moved,
            }) => {
                *last = point;
                if !*moved && (point[0] - start[0]).hypot(point[1] - start[1]) < 5.0 {
                    return true;
                }
                *moved = true;
                let group = *group;
                let _ = initial;
                if let Some(layout) = &self.ink.layout {
                    if let Some((target, after)) = layout.drop_target(point, group) {
                        self.ink.order = prefs::move_group(&self.ink.order, group, target, after);
                    }
                }
                invalidate(self.hwnd);
                true
            }
            None => false,
        }
    }

    /// Pointer up. True when the ink owned the gesture.
    pub(super) fn ink_pointer_up(&mut self, point: [f32; 2]) -> bool {
        match self.ink.drag.take() {
            Some(Drag::Draw) => {
                self.ink.drag = Some(Drag::Draw);
                let page = self.ink.draft.as_ref().map(|(d, _)| d.page);
                if let (Some((_, fraction)), true) = (
                    self.ink_surface(point, page),
                    self.ink
                        .draft
                        .as_ref()
                        .is_some_and(|(d, _)| d.tool != Tool::Text),
                ) {
                    self.ink.extend(fraction);
                }
                let started = Instant::now();
                if self.ink.commit(self.state.pdf.as_deref_mut()) {
                    record(
                        &self.diag,
                        "ink_commit",
                        &[
                            ("tool", self.ink.tool.id()),
                            (
                                "count",
                                &self.ink.sheet().map_or(0, |s| s.items().len()).to_string(),
                            ),
                            ("us", &started.elapsed().as_micros().to_string()),
                        ],
                    );
                }
                self.input(InputKind::Drag);
                invalidate(self.hwnd);
                true
            }
            Some(Drag::Slider(_)) => true,
            Some(Drag::Group { initial, moved, .. }) => {
                let inside = self.ink.layout.as_ref().is_some_and(|l| l.inside(point));
                if !moved {
                    return true;
                }
                if inside && self.ink.order != initial {
                    self.ink.save_order = Some(prefs::toolbar_order_json(&self.ink.order));
                } else {
                    self.ink.order = initial;
                }
                invalidate(self.hwnd);
                true
            }
            None => false,
        }
    }

    /// Capture lost / Esc: drafts are discarded, a group drag restores the order.
    pub(super) fn ink_cancel(&mut self) -> bool {
        match self.ink.drag.take() {
            Some(Drag::Draw) => {
                self.ink.draft = None;
                invalidate(self.hwnd);
                true
            }
            Some(Drag::Group { initial, .. }) => {
                self.ink.order = initial;
                invalidate(self.hwnd);
                true
            }
            Some(Drag::Slider(_)) => true,
            None => false,
        }
    }

    fn ink_slider(&mut self, slider: Slider, x: f32) {
        let Some(fraction) = self
            .ink
            .layout
            .as_ref()
            .and_then(|l| l.slider_fraction(slider, x))
        else {
            return;
        };
        match slider {
            Slider::Width => self.ink.set_width(1 + (fraction * 23.0).round() as u8),
            Slider::Opacity => self.ink.set_opacity(10 + (fraction * 90.0).round() as u8),
        }
        invalidate(self.hwnd);
    }

    fn ink_press(&mut self, hit: Hit, point: [f32; 2]) -> bool {
        let post = |cmd: u16| {
            // SAFETY: a scalar notification to our own HWND, handled outside the borrow.
            unsafe {
                let _ = PostMessageW(self.hwnd, WM_COMMAND, WPARAM(cmd.into()), LPARAM(0));
            }
        };
        invalidate(self.hwnd);
        if self.ink.editing {
            match hit {
                Hit::Gear => {
                    self.ink.editing = false;
                    self.ink.status = None;
                }
                Hit::Row(group) => {
                    self.ink.drag = Some(Drag::Group {
                        group,
                        start: point,
                        point,
                        initial: self.ink.order.clone(),
                        moved: false,
                    });
                    return true;
                }
                _ => {}
            }
            return false;
        }
        match hit {
            Hit::Toggle => {
                self.ink.open = !self.ink.open;
                if !self.ink.open {
                    self.ink.editing = false;
                }
            }
            Hit::Tool(tool) => {
                self.ink.select_tool(tool);
                if tool != Tool::Select {
                    if let Some(reader) = &mut self.state.pdf {
                        reader.clear_selection();
                    }
                }
            }
            Hit::Color(index) => {
                self.ink
                    .set_color(oriel_preview::annotate::PRESETS[index.min(4)]);
            }
            Hit::Custom => post(CMD_COLOR),
            Hit::Presets => post(CMD_PRESETS),
            Hit::Slider(slider) => {
                self.ink.drag = Some(Drag::Slider(slider));
                self.ink_slider(slider, point[0]);
                return true;
            }
            Hit::TextBox => {}
            Hit::Undo => {
                self.ink.undo(self.state.pdf.as_deref_mut());
            }
            Hit::Copy => self.ink_export(true),
            Hit::Export => self.ink_export(false),
            Hit::Gear => {
                self.ink.editing = true;
                self.ink.status = Some(self.strings.ink_text(8));
            }
            Hit::Row(_) => {}
        }
        false
    }

    /// Copy image (images only) or export PDF; one task at a time (08 §6.5).
    pub(super) fn ink_export(&mut self, copy: bool) {
        if self.ink.busy() {
            self.ink_toast(self.strings.ink_toast(3).into(), TOAST_EXPORT_MS);
            return;
        }
        let Some(result) = self.state.result.as_ref() else {
            return;
        };
        let items = self
            .ink
            .sheet()
            .map(|s| s.items().to_vec())
            .unwrap_or_default();
        let file_name = result
            .path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let stem = oriel_preview::annotate::naming::output_stem(&file_name);
        let job = if let Some(reader) = &self.state.pdf {
            if copy {
                return;
            }
            let rebuild = items.iter().any(|item| item.tool.mask());
            match reader.begin_export(rebuild) {
                Ok(pending) => task::Job::Pdf {
                    pending,
                    items,
                    stem,
                },
                Err(error) => {
                    super::error(&self.diag, &format!("ink export: {error:?}"));
                    self.ink_toast(self.strings.ink_toast(2).into(), TOAST_EXPORT_MS);
                    return;
                }
            }
        } else if self.ink_image() {
            task::Job::Image {
                path: result.path.clone(),
                turns: self.rotation.quarter_turns(),
                items,
                stem,
                copy,
            }
        } else {
            return;
        };
        match task::spawn(job, self.slot.clone()) {
            Ok(rx) => {
                self.ink.start_task(copy, rx);
                self.ink_toast(
                    self.strings.ink_toast(if copy { 5 } else { 4 }).into(),
                    60_000,
                );
            }
            Err(error) => {
                super::error(&self.diag, &format!("ink task: {error}"));
                self.ink_toast(
                    self.strings.ink_toast(if copy { 1 } else { 2 }).into(),
                    TOAST_EXPORT_MS,
                );
            }
        }
    }

    pub(super) fn ink_toast(&mut self, text: std::borrow::Cow<'static, str>, ms: u32) {
        self.toast = Some(text);
        self.toast_reveal = None;
        self.chrome = None;
        // SAFETY: a plain window timer on this UI thread's own HWND.
        unsafe {
            SetTimer(self.hwnd, actions::TIMER_TOAST, ms, None);
        }
        invalidate(self.hwnd);
    }

    /// WM_INK_READY: composites and task outcomes.
    pub(super) fn ink_ready(&mut self) {
        if self.ink.receive_composites(&self.gfx) {
            invalidate(self.hwnd);
        }
        if let Some((copy, outcome)) = self.ink.take_outcome() {
            match outcome {
                task::Outcome::Exported {
                    path,
                    ms,
                    pages,
                    rasterized,
                } => {
                    let shown = path.display().to_string();
                    record(
                        &self.diag,
                        "ink_export",
                        &[
                            ("ms", &format!("{ms:.1}")),
                            ("pages", &pages.to_string()),
                            ("rasterized", &rasterized.to_string()),
                            ("path", &shown),
                        ],
                    );
                    // PR-29: two-line path + "show in folder" (set after ink_toast resets it).
                    self.ink_toast(self.strings.ink_exported(&shown).into(), TOAST_REVEAL_MS);
                    self.toast_reveal = Some(path);
                }
                task::Outcome::Copied { ms, size } => {
                    record(
                        &self.diag,
                        "ink_copy",
                        &[
                            ("ms", &format!("{ms:.1}")),
                            ("width", &size[0].to_string()),
                            ("height", &size[1].to_string()),
                        ],
                    );
                    self.ink_toast(self.strings.ink_toast(0).into(), 1200);
                }
                task::Outcome::Failed(error) => {
                    super::error(&self.diag, &format!("ink task failed: {error}"));
                    record(
                        &self.diag,
                        "ink_failed",
                        &[("copy", &copy.to_string()), ("error", &error)],
                    );
                    self.ink_toast(
                        self.strings.ink_toast(if copy { 1 } else { 2 }).into(),
                        TOAST_EXPORT_MS,
                    );
                }
            }
        }
    }
}

impl Window {
    /// Cursor over ink UI / pages, `None` = default handling.
    pub(super) fn ink_cursor(&self, point: [f32; 2]) -> Option<PCWSTR> {
        if !self.ink_available() {
            return None;
        }
        if let Some(layout) = &self.ink.layout {
            if layout
                .hit(point, self.ink.open, self.ink_image(), &self.ink.order)
                .is_some()
            {
                return Some(IDC_HAND);
            }
            if self.ink.open && layout.inside(point) {
                return Some(IDC_ARROW);
            }
        }
        if self.ink.drawing() && self.ink_surface(point, None).is_some() {
            return Some(IDC_CROSS);
        }
        None
    }

    #[cfg(not(feature = "release"))]
    pub(super) fn ink_waiting(&self) -> bool {
        self.ink.busy()
            || self
                .ink
                .burner
                .as_ref()
                .is_some_and(|burner| !burner.pending.is_empty())
    }

    /// Dev hooks (`ql:ink-*`). Returns true when the App should save the order.
    #[cfg(not(feature = "release"))]
    pub(super) fn test_ink_step(&mut self, verb: &str, arg: &str) -> bool {
        let point = |text: &str| -> Option<[f32; 2]> {
            let (x, y) = text.split_once(',')?;
            Some([x.trim().parse().ok()?, y.trim().parse().ok()?])
        };
        match verb {
            "ink-open" => self.ink.open = true,
            "ink-close" => {
                self.ink.open = false;
                self.ink.editing = false;
            }
            "ink-tool" => {
                if let Some(tool) = Tool::from_id(arg) {
                    self.ink.select_tool(tool);
                }
            }
            "ink-color" => {
                if let Some(color) = oriel_preview::annotate::parse_color(arg) {
                    self.ink.set_color(color);
                }
            }
            "ink-width" => {
                if let Ok(step) = arg.parse() {
                    self.ink.set_width(step);
                }
            }
            "ink-opacity" => {
                if let Ok(percent) = arg.parse() {
                    self.ink.set_opacity(percent);
                }
            }
            "ink-text" => self.ink.set_text(arg.to_owned()),
            "ink-presets" => {
                if let Some(presets) = prefs::parse_label_presets(arg) {
                    self.ink.presets = presets;
                }
            }
            "ink-preset" => {
                if let Ok(index) = arg.parse() {
                    panel::apply_preset(self, index);
                }
            }
            // ink-draw:<page>:<x>,<y>/<x>,<y>... in page fractions.
            "ink-draw" => {
                let Some((page, points)) = arg.split_once(':') else {
                    return false;
                };
                let (Ok(page), points) = (
                    page.parse::<u32>(),
                    points.split('/').filter_map(point).collect::<Vec<_>>(),
                ) else {
                    return false;
                };
                let Some((&first, rest)) = points.split_first() else {
                    return false;
                };
                self.ink.begin(page, first);
                for &p in rest {
                    self.ink.extend(p);
                }
                let started = Instant::now();
                let ok = self.ink.commit(self.state.pdf.as_deref_mut());
                record(
                    &self.diag,
                    "ink_commit",
                    &[
                        ("tool", self.ink.tool.id()),
                        ("ok", &ok.to_string()),
                        (
                            "count",
                            &self.ink.sheet().map_or(0, |s| s.items().len()).to_string(),
                        ),
                        ("us", &started.elapsed().as_micros().to_string()),
                    ],
                );
                self.input(InputKind::Drag);
            }
            // ink-drag:<x>,<y>/... client DIP through the real pointer path.
            "ink-drag" => {
                let points: Vec<_> = arg.split('/').filter_map(point).collect();
                let Some((&first, rest)) = points.split_first() else {
                    return false;
                };
                self.pointer_down(first, false);
                for &p in rest {
                    self.pointer_move(p);
                }
                let last = points.last().copied().unwrap_or(first);
                self.ink_pointer_up(last);
                self.drag = None;
                self.pressed = None;
            }
            "ink-undo" => {
                self.ink.undo(self.state.pdf.as_deref_mut());
            }
            // ink-bulk:<count>:<page|all> — deterministic 24-point pen strokes (perf).
            "ink-bulk" => {
                let (count, pages) = arg.split_once(':').unwrap_or((arg, "0"));
                let count: u32 = count.parse().unwrap_or(0);
                let total = self.ink.doc.as_ref().map_or(1, |doc| doc.aspects.len()) as u32;
                let tool = self.ink.tool;
                self.ink.select_tool(Tool::Pen);
                let mut seed = 0x2545_F491_u32;
                let mut next = move || {
                    seed ^= seed << 13;
                    seed ^= seed >> 17;
                    seed ^= seed << 5;
                    (seed % 10_000) as f32 / 10_000.0
                };
                for i in 0..count {
                    let page = if pages == "all" {
                        i % total.max(1)
                    } else {
                        pages.parse().unwrap_or(0)
                    };
                    let (x, y) = (next() * 0.8 + 0.1, next() * 0.8 + 0.1);
                    self.ink.begin(page, [x, y]);
                    for k in 1..24 {
                        let t = k as f32 / 24.0;
                        self.ink.extend([x + t * 0.08, y + (t * 9.0).sin() * 0.01]);
                    }
                    self.ink.commit(self.state.pdf.as_deref_mut());
                }
                self.ink.select_tool(tool);
            }
            "ink-export" => self.ink_export(false),
            "ink-copy" => self.ink_export(true),
            "ink-gear" => {
                self.ink.editing = !self.ink.editing;
                self.ink.status = self.ink.editing.then(|| self.strings.ink_text(8));
            }
            // ink-reorder:<group-id>:<target-id>:<after 0|1> - a finished panel drag.
            "ink-reorder" => {
                let mut parts = arg.split(':');
                let find =
                    |id: Option<&str>| Group::DEFAULT.into_iter().find(|g| Some(g.id()) == id);
                if let (Some(group), Some(target), Some(after)) =
                    (find(parts.next()), find(parts.next()), parts.next())
                {
                    self.ink.order =
                        prefs::move_group(&self.ink.order, group, target, after == "1");
                    self.ink.save_order = Some(prefs::toolbar_order_json(&self.ink.order));
                    invalidate(self.hwnd);
                    return true;
                }
            }
            "ink-clipboard" => {
                let info = oriel_shell::marked::clipboard_image_info();
                let (png, w, h) = info.unwrap_or_default();
                record(
                    &self.diag,
                    "ink_clipboard",
                    &[
                        ("image", &info.is_some().to_string()),
                        ("png_bytes", &png.to_string()),
                        ("width", &w.to_string()),
                        ("height", &h.to_string()),
                    ],
                );
            }
            "ink-state" => {
                let fields = self.ink.state_fields();
                let mut fields: Vec<_> = fields.iter().map(|(k, v)| (*k, v.as_str())).collect();
                let burn = self
                    .ink
                    .burn_ms
                    .map(|ms| format!("{ms:.2}"))
                    .unwrap_or_default();
                fields.push(("burn_ms", &burn));
                record(&self.diag, "ink_state", &fields);
            }
            _ => return false,
        }
        invalidate(self.hwnd);
        false
    }
}

impl App {
    /// Saves a toolbar order the Quick Look panel produced (outside Window borrows).
    pub(in crate::window) fn quick_look_ink_save(&mut self) {
        let Some(json) = self
            .win
            .quick_look
            .as_mut()
            .and_then(|window| window.ink.save_order.take())
        else {
            return;
        };
        self.settings.set_string(prefs::TOOLBAR_ORDER_KEY, &json);
        let saved = self.settings.can_save()
            && self
                .store
                .save_merged(
                    &mut self.settings,
                    crate::window::session::WINDOW_PREFS_SKIP,
                )
                .inspect_err(|e| error(&self.diag, &format!("toolbar order save: {e}")))
                .is_ok();
        if let Some(window) = &mut self.win.quick_look {
            window.ink.status = Some(window.strings.ink_text(if saved { 9 } else { 10 }));
            record(
                &self.diag,
                "ink_order_saved",
                &[("ok", &saved.to_string()), ("order", &json)],
            );
            invalidate(window.hwnd);
        }
    }
}

/// Modal UI posted by the panel (presets menu, colour dialog), run outside borrows.
pub(super) fn command(hwnd: HWND, cmd: u16, child: HWND) {
    match cmd {
        CMD_LABEL => panel::finish_label_edit(hwnd, child, true),
        CMD_PRESETS => panel::presets_menu(hwnd),
        CMD_COLOR => panel::color_dialog(hwnd),
        _ => {}
    }
}

pub(super) use panel::try_start_label_edit;
