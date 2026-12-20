//! Status bar (02 §8.1): left = item count | selection, right = disk | view name.
//! Empty segments are hidden with their separator; the view name always shows.
use super::format;
use crate::strings::Strings;
use oriel_render::{Frame, TextEngine, TextLayout, TextStyle};

pub const HEIGHT_DIP: f32 = 28.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Disk {
    pub available: u64,
    pub total: u64,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Info {
    /// None while no listing is shown (loading / load error).
    pub count: Option<u64>,
    pub selected: u64,
    /// Sum of selected files' sizes (folders contribute nothing).
    pub selected_bytes: u64,
    pub disk: Option<Disk>,
    /// Transient error (open / navigation); drawn after the left segments.
    pub message: Option<String>,
    /// Current view's display name; None = Details (M2 default).
    pub view: Option<&'static str>,
    /// The message is a success notice (neutral colour), not an error.
    pub notice: bool,
    /// Recycle Bin counts and sizes (replaces `count` / `selected`, no disk).
    pub bin: Option<super::recycle_page::Status>,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Segments {
    pub left: Vec<String>,
    pub message: Option<String>,
    pub notice: bool,
    pub right: Vec<String>,
}
pub fn segments(strings: &Strings, info: &Info, thousands: &str, decimal: &str) -> Segments {
    let mut left = Vec::new();
    if let Some(b) = info.bin {
        let size = (b.visible_bytes > 0).then(|| format::short_size(b.visible_bytes, decimal));
        let total = format::grouped(b.total, thousands);
        left.push(strings.bin_items(
            b.visible,
            &format::grouped(b.visible, thousands),
            b.filtered.then_some(total.as_str()),
            size.as_deref(),
        ));
        if b.selected > 0 {
            let size =
                (b.selected_bytes > 0).then(|| format::short_size(b.selected_bytes, decimal));
            left.push(strings.selected(&format::grouped(b.selected, thousands), size.as_deref()));
        }
    }
    if let Some(count) = info.count {
        left.push(strings.items(count, &format::grouped(count, thousands)));
    }
    if info.selected > 0 {
        let size =
            (info.selected_bytes > 0).then(|| format::short_size(info.selected_bytes, decimal));
        left.push(strings.selected(&format::grouped(info.selected, thousands), size.as_deref()));
    }
    let mut right = Vec::new();
    if let Some(disk) = info.disk.filter(|d| d.total > 0) {
        right.push(strings.disk(
            &format::short_size(disk.available, decimal),
            &format::short_size(disk.total, decimal),
        ));
    }
    right.push(info.view.unwrap_or(strings.view_details).into());
    Segments {
        left,
        message: info.message.clone().filter(|m| !m.is_empty()),
        notice: info.notice,
        right,
    }
}

/// Owns status layouts; rebuilds them only when the assembled text changes.
#[derive(Default)]
pub struct StatusBar {
    pub rect: [f32; 4],
    dpi: u32,
    shown: Option<Segments>,
    left: Vec<TextLayout>,
    message: Option<TextLayout>,
    right: Vec<TextLayout>,
}
impl StatusBar {
    pub(crate) fn accessibility_segments(&self) -> Vec<(String, [f32; 4])> {
        let Some(shown) = &self.shown else {
            return Vec::new();
        };
        let scale = self.dpi.max(96) as f32 / 96.;
        let [l, t, r, b] = self.rect.map(|v| v / scale);
        let mut out = Vec::new();
        let mut x = l + 12.;
        for (name, layout) in shown.left.iter().zip(&self.left) {
            out.push((name.clone(), [x, t, (x + layout.width()).min(r), b]));
            x += layout.width() + 16.;
        }
        let mut edge = r - 12.;
        for (name, layout) in shown.right.iter().zip(&self.right).rev() {
            let left = edge - layout.width();
            out.push((name.clone(), [left, t, edge, b]));
            edge = left - 16.;
        }
        if let Some(name) = &shown.message {
            out.push((name.clone(), [x, t, edge.max(x), b]));
        }
        out.sort_by(|a, b| a.1[0].total_cmp(&b.1[0]));
        out
    }
    pub(crate) fn invalidate_text(&mut self) {
        self.shown = None;
    }
    pub fn layout(&mut self, rect: [f32; 4], dpi: u32) {
        if self.dpi != dpi || self.rect != rect {
            self.shown = None;
        }
        self.rect = rect;
        self.dpi = dpi;
    }
    pub fn prepare(
        &mut self,
        engine: &TextEngine,
        segments: Segments,
    ) -> windows::core::Result<()> {
        if self.shown.as_ref() == Some(&segments) {
            return Ok(());
        }
        let scale = self.dpi.max(96) as f32 / 96.0;
        let height = (self.rect[3] - self.rect[1]).max(1.0) / scale;
        let width = ((self.rect[2] - self.rect[0]) / scale).max(1.0);
        let make = |text: &str| {
            let units: Vec<u16> = text.encode_utf16().collect();
            engine.layout_sized(
                &units,
                width,
                height,
                TextStyle::Status,
                false,
                Some(crate::window::appearance_assets::chrome_font(11.)),
            )
        };
        self.left = segments
            .left
            .iter()
            .map(|s| make(s))
            .collect::<Result<_, _>>()?;
        self.right = segments
            .right
            .iter()
            .map(|s| make(s))
            .collect::<Result<_, _>>()?;
        self.message = segments.message.as_deref().map(make).transpose()?;
        self.shown = Some(segments);
        crate::window::uia::status_changed();
        Ok(())
    }
    pub fn draw(&self, frame: &Frame<'_>) {
        let scale = self.dpi.max(96) as f32 / 96.0;
        let r = self.rect.map(|v| v / scale);
        if r[3] <= r[1] {
            return;
        }
        frame.fill(r, crate::theme::palette().chrome.rgb);
        frame.line(
            [r[0], r[1] + 0.5],
            [r[2], r[1] + 0.5],
            crate::theme::palette().border_subtle,
        );
        frame.clip(r);
        let separator = |x: f32| {
            let middle = (r[1] + r[3]) * 0.5;
            frame.line(
                [x, middle - 6.0],
                [x, middle + 6.0],
                crate::theme::palette().border_control,
            );
        };
        // Left: items | selection, then any transient error in the warning colour.
        let mut x = r[0] + 12.0;
        for (i, layout) in self.left.iter().enumerate() {
            if i > 0 {
                separator(x - 8.0);
            }
            frame.text_layout(
                layout,
                [x, r[1], r[2], r[3]],
                crate::theme::palette().text_secondary.rgb,
                1.0,
            );
            x += layout.width() + 16.0;
        }
        let mut right_x = r[2] - 12.0;
        for layout in &self.right {
            right_x -= layout.width() + 16.0;
        }
        if let Some(message) = &self.message {
            if !self.left.is_empty() {
                separator(x - 8.0);
            }
            // The one variable-length segment: bound it so it never overlaps the
            // right-hand segments (layouts are trimmed only to the bar width).
            frame.clip([x, r[1], right_x.max(x), r[3]]);
            let notice = self.shown.as_ref().is_some_and(|s| s.notice);
            let color = if notice {
                crate::theme::palette().text_secondary.rgb
            } else {
                crate::theme::palette().danger_caption_close.rgb
            };
            frame.text_layout(message, [x, r[1], right_x, r[3]], color, 1.0);
            frame.unclip();
        }
        let mut edge = r[2] - 12.0;
        for (i, layout) in self.right.iter().rev().enumerate() {
            let left = edge - layout.width();
            if i > 0 {
                separator(left + layout.width() + 8.0);
            }
            frame.text_layout(
                layout,
                [left, r[1], r[2], r[3]],
                crate::theme::palette().text_secondary.rgb,
                1.0,
            );
            edge = left - 16.0;
        }
        frame.unclip();
    }
}
