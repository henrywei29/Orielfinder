//! Annotation, redaction and export rules (08 §6) — pure, no Win32.
//!
//! Coordinates are fractions of the *displayed* page (top-left origin, after the PDF
//! page rotation and crop box; images: after the EXIF orientation, before the Quick
//! Look rotation). `width` is a fraction of the displayed page width.
pub mod geometry;
pub mod masks;
pub mod naming;
pub mod prefs;
pub mod vector;

#[cfg(test)]
mod tests;

pub const MAX_ANNOTATIONS: usize = 10_000;
pub const MAX_POINTS: usize = 200_000;
pub const MAX_PAGE: u32 = 99_999;
pub const MAX_TEXT_CHARS: usize = 10_000;
pub const MAX_LABEL_CHARS: usize = 2_000;
pub const MAX_WIDTH: f32 = 0.1;
pub const WIDTH_STEPS: std::ops::RangeInclusive<u8> = 1..=24;
pub const DEFAULT_WIDTH_STEP: u8 = 4;
pub const OPACITY_PERCENT: std::ops::RangeInclusive<u8> = 10..=100;
pub const PRESETS: [u32; 5] = [0xE53E3E, 0xFFD43B, 0x2F9E44, 0x1971C2, 0x111111];
pub const DEFAULT_COLOR: u32 = PRESETS[0];
pub const REDACT_COLOR: u32 = 0x111111;
pub const DEFAULT_LABEL: &str = "标签";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tool {
    Select,
    Pan,
    Pen,
    Rect,
    Highlighter,
    Text,
    MosaicRect,
    MosaicPen,
    RedactRect,
    RedactPen,
}

impl Tool {
    /// Legacy order (labels, opacity memory).
    pub const ALL: [Self; 10] = [
        Self::Select,
        Self::Pan,
        Self::Pen,
        Self::Rect,
        Self::Highlighter,
        Self::Text,
        Self::MosaicRect,
        Self::MosaicPen,
        Self::RedactRect,
        Self::RedactPen,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Select => "select",
            Self::Pan => "pan",
            Self::Pen => "pen",
            Self::Rect => "rect",
            Self::Highlighter => "highlighter",
            Self::Text => "text",
            Self::MosaicRect => "mosaicRect",
            Self::MosaicPen => "mosaicPen",
            Self::RedactRect => "redactRect",
            Self::RedactPen => "redactPen",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|tool| tool.id() == id)
    }

    pub fn index(self) -> usize {
        self as usize
    }

    /// Tools that create annotations (not select / pan).
    pub fn draws(self) -> bool {
        !matches!(self, Self::Select | Self::Pan)
    }

    pub fn mask(self) -> bool {
        matches!(
            self,
            Self::MosaicRect | Self::MosaicPen | Self::RedactRect | Self::RedactPen
        )
    }

    pub fn mosaic(self) -> bool {
        matches!(self, Self::MosaicRect | Self::MosaicPen)
    }

    /// Two-point rectangle shapes.
    pub fn rectangle(self) -> bool {
        matches!(self, Self::Rect | Self::MosaicRect | Self::RedactRect)
    }

    pub fn default_opacity(self) -> f32 {
        if self == Self::Highlighter {
            0.3
        } else {
            1.0
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Annotation {
    pub tool: Tool,
    /// 0xRRGGBB.
    pub color: u32,
    pub width: f32,
    pub opacity: Option<f32>,
    pub points: Vec<[f32; 2]>,
    pub text: String,
    pub page: u32,
}

impl Annotation {
    /// Effective opacity: masks are opaque; `None` falls back to the legacy default.
    pub fn alpha(&self) -> f32 {
        if self.tool.mask() {
            1.0
        } else {
            self.opacity.unwrap_or(self.tool.default_opacity())
        }
    }

    /// Drawing colour (redaction is always `#111111`).
    pub fn ink(&self) -> u32 {
        if self.tool.mask() {
            REDACT_COLOR
        } else {
            self.color
        }
    }

    /// Normalised rectangle `[l, t, r, b]` of a two-point shape.
    pub fn rect(&self) -> Option<[f32; 4]> {
        let (a, b) = (self.points.first()?, self.points.last()?);
        Some([
            a[0].min(b[0]),
            a[1].min(b[1]),
            a[0].max(b[0]),
            a[1].max(b[1]),
        ])
    }
}

pub fn parse_color(text: &str) -> Option<u32> {
    let hex = text.strip_prefix('#')?;
    (hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| u32::from_str_radix(hex, 16).ok())
        .flatten()
}

pub fn format_color(color: u32) -> String {
    format!("#{:06x}", color & 0xFF_FFFF)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Invalid {
    TooMany,
    TooManyPoints,
    Page,
    Tool,
    Width,
    Opacity,
    Color,
    Points,
    Text,
}

fn valid_point([x, y]: [f32; 2]) -> bool {
    x.is_finite() && y.is_finite() && (0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y)
}

/// One annotation against the legacy host rules (width additionally ≤ 0.1, the
/// page-side restore rule) — the whole list is rejected when one item fails.
pub fn validate_one(item: &Annotation, image: bool) -> Result<(), Invalid> {
    if item.page > MAX_PAGE || (image && item.page != 0) {
        return Err(Invalid::Page);
    }
    if !item.tool.draws() {
        return Err(Invalid::Tool);
    }
    if !(item.width.is_finite() && item.width > 0.0 && item.width <= MAX_WIDTH) {
        return Err(Invalid::Width);
    }
    if item
        .opacity
        .is_some_and(|o| !(o.is_finite() && (0.0..=1.0).contains(&o)))
    {
        return Err(Invalid::Opacity);
    }
    if item.color > 0xFF_FFFF {
        return Err(Invalid::Color);
    }
    if item.text.chars().count() > MAX_TEXT_CHARS {
        return Err(Invalid::Text);
    }
    let count = item.points.len();
    let shape = match item.tool {
        tool if tool.rectangle() => count == 2,
        Tool::Text => count == 1,
        _ => count >= 1,
    };
    if !shape || !item.points.iter().copied().all(valid_point) {
        return Err(Invalid::Points);
    }
    if item.tool == Tool::Text && item.text.trim().is_empty() {
        return Err(Invalid::Text);
    }
    Ok(())
}

pub fn validate(items: &[Annotation], image: bool) -> Result<(), Invalid> {
    if items.len() > MAX_ANNOTATIONS {
        return Err(Invalid::TooMany);
    }
    if items.iter().map(|item| item.points.len()).sum::<usize>() > MAX_POINTS {
        return Err(Invalid::TooManyPoints);
    }
    items.iter().try_for_each(|item| validate_one(item, image))
}

/// The annotations of one document (in memory per Quick Look window, 08 §6.4).
#[derive(Clone, Debug, Default)]
pub struct Sheet {
    items: Vec<Annotation>,
    points: usize,
    revision: u64,
}

impl Sheet {
    pub fn items(&self) -> &[Annotation] {
        &self.items
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Changes on every push / undo (cache key for derived data).
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn on_page(&self, page: u32) -> impl Iterator<Item = &Annotation> + Clone {
        self.items.iter().filter(move |item| item.page == page)
    }

    pub fn masked(&self, page: u32) -> bool {
        self.on_page(page).any(|item| item.tool.mask())
    }

    pub fn push(&mut self, item: Annotation, image: bool) -> Result<(), Invalid> {
        validate_one(&item, image)?;
        if self.items.len() >= MAX_ANNOTATIONS {
            return Err(Invalid::TooMany);
        }
        if self.points + item.points.len() > MAX_POINTS {
            return Err(Invalid::TooManyPoints);
        }
        self.points += item.points.len();
        self.items.push(item);
        self.revision += 1;
        Ok(())
    }

    /// Removes the last annotation (no redo).
    pub fn undo(&mut self) -> Option<Annotation> {
        let item = self.items.pop()?;
        self.points -= item.points.len();
        self.revision += 1;
        Some(item)
    }
}

/// Clamps a pointer position to the page (legacy `clamp` on every point).
pub fn clamp_point([x, y]: [f32; 2]) -> [f32; 2] {
    let clamp = |v: f32| {
        if v.is_finite() {
            v.clamp(0.0, 1.0)
        } else {
            0.0
        }
    };
    [clamp(x), clamp(y)]
}

/// Appends a pointer move to a draft (rectangles keep two points, text ignores moves,
/// brushes skip duplicates).
pub fn extend_draft(draft: &mut Annotation, point: [f32; 2]) {
    let point = clamp_point(point);
    if draft.tool.rectangle() {
        if draft.points.len() < 2 {
            draft.points.push(point);
        } else {
            draft.points[1] = point;
        }
    } else if draft.tool != Tool::Text && draft.points.last() != Some(&point) {
        draft.points.push(point);
    }
}

/// Finishes a draft: a single-click rectangle repeats its first point.
pub fn finish_draft(mut draft: Annotation) -> Annotation {
    if draft.tool.rectangle() && draft.points.len() == 1 {
        let first = draft.points[0];
        draft.points.push(first);
    }
    draft
}
