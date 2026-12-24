//! Disk usage geometry is in DIPs. Only visible list rows have text layouts.
use super::{disk_view::DiskView, icons::IconStore, selection};
use crate::{
    strings::{file_size, Strings},
    theme,
    views::scroll,
};
use oriel_core::catalogue::Key;
use oriel_fs::disk_usage::{Metric, NodeId, Row, ScanState, Tile};
use oriel_render::{Frame, TextEngine, TextLayout, TextStyle};
use std::collections::HashMap;

pub(crate) type Rect = [f32; 4];
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Hit {
    Up,
    Crumb(NodeId),
    Measure(Metric),
    Run,
    Row(usize),
    Tile(usize),
    Scroll,
}

#[derive(Default, Debug, Clone, Copy, PartialEq)]
pub(crate) struct Layout {
    pub rect: Rect,
    pub list: Rect,
    pub map: Rect,
    pub row: f32,
}
impl Layout {
    pub fn new([l, t, r, b]: Rect, row: f32) -> Self {
        let split = if r - l >= 640. { l + (r - l) * 0.45 } else { r };
        let y = (t + 78.).min(b);
        Self {
            rect: [l, t, r, b],
            list: [l, y, split, b],
            map: [(split + 8.).min(r), y, r, b],
            row: row.max(1.),
        }
    }
    pub fn height(&self) -> f32 {
        self.list[3] - self.list[1]
    }
    pub fn map_size(&self) -> [f32; 2] {
        [self.map[2] - self.map[0], self.map[3] - self.map[1]]
    }
    pub fn row_rect(&self, i: usize, scroll: f32) -> Rect {
        let [l, t, r, _] = self.list;
        let y = t + self.row * i as f32 - scroll;
        [l, y, r - 9., y + self.row]
    }
    fn tile(&self, tile: &Tile, w: f32, h: f32) -> Rect {
        let [width, height] = self.map_size();
        let sx = width / w.max(1.);
        let sy = height / h.max(1.);
        let r = tile.rect;
        let x = self.map[0] + r.x as f32 * sx;
        let y = self.map[1] + r.y as f32 * sy;
        [x, y, x + r.width as f32 * sx, y + r.height as f32 * sy]
    }
}

pub(crate) struct Button {
    pub rect: Rect,
    pub hit: Hit,
    pub name: String,
}
struct Label(Rect, TextLayout, u32);
#[derive(Default)]
pub(crate) struct Page {
    pub layout: Layout,
    pub buttons: Vec<Button>,
    cache: HashMap<(String, u32, u32), TextLayout>,
    labels: Vec<Label>,
    tip: Option<(Rect, TextLayout)>,
}

pub(crate) fn description(row: &Row, s: &Strings, metric: Metric) -> String {
    let tag = if row.inaccessible {
        s.t(Key::Error_AccessDenied)
    } else if row.cloud_only {
        s.t(Key::CloudStatus_Online)
    } else if row.is_link {
        s.t(Key::Disk_Link)
    } else {
        ""
    };
    format!(
        "{}  {}  {:.1}%  {}  {}",
        row.name.to_string_lossy(),
        file_size(row.summary.bytes(metric)),
        row.fraction * 100.,
        s.fmt(Key::Disk_Files, &[&row.summary.files]),
        tag
    )
    .trim_end()
    .to_owned()
}

impl Page {
    fn label(
        &mut self,
        e: &TextEngine,
        r: Rect,
        text: String,
        ink: u32,
    ) -> windows::core::Result<()> {
        let (w, h) = (r[2] - r[0], r[3] - r[1]);
        if w < 6. || h < 10. {
            return Ok(());
        }
        let key = (text, w.round() as u32, h.round() as u32);
        let layout = if let Some(l) = self.cache.get(&key) {
            l.clone()
        } else {
            let layout = e.layout_sized(
                &key.0.encode_utf16().collect::<Vec<_>>(),
                w,
                h,
                TextStyle::Name,
                false,
                Some((self.layout.row * 0.5).clamp(11., 15.)),
            )?;
            self.cache.insert(key, layout.clone());
            layout
        };
        self.labels.push(Label(r, layout, ink));
        Ok(())
    }
}

impl DiskView {
    /// Spoken name of the treemap: the largest items of this level.
    pub(crate) fn map_name(&self, s: &Strings) -> Option<String> {
        let v = self
            .view
            .as_ref()
            .filter(|_| self.page.layout.map_size()[0] > 0.)?;
        let mut name = s.t(Key::Disk_Map).to_owned();
        for row in v.rows.iter().take(3) {
            name.push_str(&format!(
                "; {} {} {:.1}%",
                row.name.to_string_lossy(),
                file_size(row.summary.bytes(v.request.metric)),
                row.fraction * 100.
            ));
        }
        Some(name)
    }
    pub(crate) fn visible(&self) -> std::ops::Range<usize> {
        let l = self.page.layout;
        scroll::visible_range(self.offset, l.height(), l.row.max(1.), self.rows().len())
    }
    pub(crate) fn max_scroll(&self) -> f32 {
        (self.rows().len() as f32 * self.page.layout.row - self.page.layout.height()).max(0.)
    }
    pub(crate) fn bar(&self) -> Option<scroll::Bar> {
        let layout = self.page.layout;
        let [_, t, r, b] = layout.list;
        (self.max_scroll() > 0.).then(|| {
            scroll::Bar::new(
                [r - 9., t, r, b],
                false,
                b - t,
                self.rows().len() as f32 * layout.row,
                self.offset,
                24.,
            )
        })
    }
    pub(crate) fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        let l = self.page.layout;
        if !scroll::contains(l.rect, x, y) {
            return None;
        }
        for button in &self.page.buttons {
            if scroll::contains(button.rect, x, y) {
                return Some(button.hit);
            }
        }
        if self.bar().is_some_and(|b| scroll::contains(b.track, x, y)) {
            return Some(Hit::Scroll);
        }
        if scroll::contains(l.list, x, y) {
            let i = ((y - l.list[1] + self.offset) / l.row) as usize;
            return (i < self.rows().len()).then_some(Hit::Row(i));
        }
        if scroll::contains(l.map, x, y) {
            let v = self.view.as_ref()?;
            return v
                .tiles
                .iter()
                .rposition(|tile| {
                    scroll::contains(l.tile(tile, v.request.width, v.request.height), x, y)
                })
                .map(Hit::Tile);
        }
        None
    }

    fn controls(&self, s: &Strings) -> Vec<Button> {
        let [l, t, r, _] = self.page.layout.rect;
        let w = (r - l - 16.).max(0.);
        let mut out = Vec::new();
        let run = match self.scan.as_ref().map(|_| self.progress.state) {
            None => Key::Disk_Start,
            Some(ScanState::Scanning) => Key::Cancel,
            _ => Key::Disk_Rescan,
        };
        let run_w = (w * 0.32).clamp(58., 152.).min(w);
        let mut right = r - 8. - run_w;
        out.push(Button {
            rect: [right, t + 6., r - 8., t + 36.],
            hit: Hit::Run,
            name: s.t(run).into(),
        });
        let up_w = if w >= 700. { 108. } else { 36. };
        if w > 200. {
            let remaining = (right - l - up_w - 24.).max(0.);
            for (m, key, f) in [
                (Metric::Allocated, Key::Disk_Allocated, 0.6),
                (Metric::Size, Key::Size, 0.4),
            ] {
                let width = (remaining * f).min(if m == Metric::Size { 84. } else { 142. });
                right -= width + 3.;
                out.push(Button {
                    rect: [right, t + 6., right + width, t + 36.],
                    hit: Hit::Measure(m),
                    name: s.t(key).into(),
                });
            }
        }
        let mut x = l + 8.;
        if right - x > up_w {
            out.push(Button {
                rect: [x, t + 6., x + up_w, t + 36.],
                hit: Hit::Up,
                name: s.t(Key::Disk_Parent).into(),
            });
            x += up_w + 5.;
        }
        let Some(v) = &self.view else {
            return out;
        };
        let n = v.breadcrumbs.len();
        let available = right - x - 5.;
        if n == 0 || available < 40. {
            return out;
        }
        let slots = ((available / 96.).floor() as usize).clamp(1, n);
        let width = available / slots as f32;
        for i in 0..slots {
            let k = if i == 0 && slots > 1 {
                0
            } else {
                n - slots + i
            };
            let (id, name) = &v.breadcrumbs[k];
            let prefix = if n > slots && k == n - slots + slots.min(2) - 1 {
                "… › "
            } else if i > 0 {
                "› "
            } else {
                ""
            };
            out.push(Button {
                rect: [x, t + 6., x + width - 2., t + 36.],
                hit: Hit::Crumb(*id),
                name: format!("{prefix}{}", name.to_string_lossy()),
            });
            x += width;
        }
        out
    }
    fn message(&self, s: &Strings) -> String {
        if self.scan.is_none() {
            return s.t(Key::Disk_Start).into();
        }
        match self.progress.state {
            ScanState::Failed(code) => s.fmt(Key::Disk_Failed, &[&code]),
            ScanState::Cancelled => s.t(Key::Disk_Cancelled).into(),
            ScanState::Scanning => s.t(Key::Disk_Scanning).into(),
            ScanState::Done if self.rows().is_empty() => s.empty.into(),
            ScanState::Done => String::new(),
        }
    }
    pub(crate) fn prepare(&mut self, e: &TextEngine, s: &Strings) -> windows::core::Result<()> {
        let palette = theme::palette();
        let ink = palette.text_primary.rgb;
        let l = self.page.layout;
        let [left, t, right, _] = l.rect;
        let buttons = self.controls(s);
        let msg = self.message(s);
        let progress = self.progress.summary;
        let summary = self.view.as_ref().map_or(progress, |v| v.summary);
        let mut line = if self.scan.is_none() {
            self.root.to_string_lossy().into_owned()
        } else {
            let a = if self.running() { progress } else { summary };
            format!(
                "{msg}  {}   {}",
                file_size(a.bytes(self.request.metric)),
                s.fmt(Key::Disk_Files, &[&a.files])
            )
        };
        if progress.errors > 0 {
            line.push_str(&format!(
                "   {}",
                s.fmt(Key::Disk_Errors, &[&progress.errors])
            ));
        }
        if self.running()
            && self.view.as_ref().is_some_and(|v| v.parent.is_some())
            && right - left > 800.
        {
            line.push_str(&format!(
                "    {}   {}",
                file_size(summary.bytes(self.request.metric)),
                s.fmt(Key::Disk_Files, &[&summary.files])
            ));
        }
        let visible = self.visible();
        let hover = self.hover_row().map(|(_, row)| row.id);
        let page = &mut self.page;
        if page.cache.len() > 2500 {
            page.cache.clear();
        }
        page.labels.clear();
        page.tip = None;
        for button in &buttons {
            let [a, b, c, d] = button.rect;
            let text = if button.hit == Hit::Up && c - a < 60. {
                "↑".into()
            } else {
                button.name.clone()
            };
            let selected =
                button.hit == Hit::Measure(self.request.metric) || button.hit == Hit::Run;
            page.label(
                e,
                [a + 7., b, c - 4., d],
                text,
                if selected { palette.on_accent.rgb } else { ink },
            )?;
        }
        page.buttons = buttons;
        page.label(e, [left + 12., t + 39., right - 10., t + 72.], line, ink)?;
        let Some(view) = self.view.as_ref() else {
            return Ok(());
        };
        if view.rows.is_empty() {
            page.label(
                e,
                [left + 16., t + 98., right - 16., t + 134.],
                msg,
                palette.text_secondary.rgb,
            )?;
        }
        let metric = view.request.metric;
        for i in visible {
            let row = &view.rows[i];
            let [x, y, r, b] = l.row_rect(i, self.offset);
            let text = palette
                .row_text(self.selected == Some(i), hover == Some(row.id))
                .rgb;
            let width = r - x;
            let mut end = r - 6.;
            if width >= 395. {
                page.label(
                    e,
                    [end - 62., y, end, b],
                    row.summary.files.to_string(),
                    text,
                )?;
                end -= 68.;
            }
            if width >= 155. {
                page.label(
                    e,
                    [end - 83., y, end, b],
                    file_size(row.summary.bytes(metric)),
                    text,
                )?;
                end -= 89.;
            }
            if width >= 255. {
                page.label(
                    e,
                    [end - 54., y, end, b],
                    format!("{:.1}%", row.fraction * 100.),
                    text,
                )?;
                end -= 60.;
            }
            let mark = if row.inaccessible {
                "⚠ "
            } else if row.cloud_only {
                "☁ "
            } else if row.is_link {
                "↗ "
            } else {
                ""
            };
            page.label(
                e,
                [x + 32., y, end, b],
                format!("{mark}{}", row.name.to_string_lossy()),
                text,
            )?;
            if self.hover == Some(Hit::Row(i))
                && (row.is_link || row.inaccessible || row.cloud_only || width < 395.)
            {
                page.tip = Some(([x, y, r, b], tip(e, &description(row, s, metric))?));
            }
        }
        if l.map_size()[0] > 0. {
            for (i, tile) in view.tiles.iter().enumerate() {
                let [x, y, r, b] = l.tile(tile, view.request.width, view.request.height);
                let hot = self.hover == Some(Hit::Tile(i));
                if !hot && (r - x < 45. || b - y < 18.) {
                    continue;
                }
                let label = tile.item.as_ref().map_or_else(
                    || s.fmt(Key::Disk_Other, &[&tile.other_count]),
                    |row| row.name.to_string_lossy().into_owned(),
                );
                if hot {
                    let desc = tile.item.as_ref().map_or_else(
                        || format!("{label}  {}", file_size(tile.bytes)),
                        |row| description(row, s, metric),
                    );
                    let [px, py] = self.pointer;
                    page.tip = Some(([px, py, px + 1., py + 8.], tip(e, &desc)?));
                }
                if r - x >= 45. && b - y >= 18. {
                    page.label(
                        e,
                        [x + 5., y + 1., r - 4., (y + 19.).min(b - 1.)],
                        label,
                        ink,
                    )?;
                }
            }
        }
        Ok(())
    }
    pub(crate) fn draw(
        &self,
        frame: &Frame<'_>,
        icons: &IconStore,
        cues: bool,
        active: bool,
        client: [f32; 2],
    ) {
        let l = self.page.layout;
        let p = theme::palette();
        let base = p.content.rgb;
        frame.fill(l.rect, base);
        frame.clip(l.rect);
        for button in &self.page.buttons {
            let color = if button.hit == Hit::Measure(self.request.metric) || button.hit == Hit::Run
            {
                p.accent
            } else if self.hover == Some(button.hit) {
                p.bg_active
            } else {
                p.bg_layer3
            };
            frame.rounded_fill(button.rect, 5., color);
        }
        frame.clip(l.list);
        let hovered = self.hover_row().map(|(_, r)| r.id);
        for i in self.visible() {
            let row = &self.rows()[i];
            let selected = self.selected == Some(i);
            let hot = Some(row.id) == hovered;
            let rect = l.row_rect(i, self.offset);
            let [x, y, r, b] = rect;
            let bg = theme::marquee_highlight()
                .filter(|_| selected)
                .unwrap_or_else(|| selection::row_background(base, hot, selected, active));
            selection::draw_row(frame, rect, base, bg, base);
            // The share of this folder, as a soft bar behind the row's text.
            let bar = (r - x - 34.).max(0.) * row.fraction.clamp(0., 1.) as f32;
            if bar >= 1. && !p.is_high_contrast {
                let tint = theme::PaintColor::rgba(p.accent.rgb, 52).blend_over(bg);
                frame.rounded_fill([x + 28., y + 3., x + 28. + bar, b - 3.], 3., tint);
            }
            if selected && cues {
                selection::draw_focus(frame, selection::row_rect(rect));
            }
            if let Some(bitmap) = icons.generic_icon(row.is_dir) {
                let cy = (y + b) * 0.5;
                frame.bitmap(
                    [x + 8., cy - 8., x + 24., cy + 8.],
                    bitmap.width,
                    bitmap.height,
                    bitmap.stride,
                    &bitmap.pixels,
                    1.,
                );
            }
        }
        if let Some(bar) = self.bar() {
            frame.rounded_fill(bar.thumb, 4., p.scrollbar_thumb);
        }
        frame.unclip();
        if let Some(v) = self.view.as_ref().filter(|_| l.map_size()[0] > 0.) {
            frame.clip(l.map);
            for (i, tile) in v.tiles.iter().enumerate() {
                let [x, y, r, b] = l.tile(tile, v.request.width, v.request.height);
                if r - x <= 2. || b - y <= 2. {
                    continue;
                }
                let rect = [x + 1., y + 1., r - 1., b - 1.];
                let item = tile.item.as_ref();
                let hot = self.hover == Some(Hit::Tile(i))
                    || item.is_some_and(|row| {
                        Some(row.id) == hovered
                            || self.selected_row().is_some_and(|s| s.id == row.id)
                    });
                let color = match item {
                    None => p.text_secondary,
                    Some(row) if !row.is_dir && row.fraction >= 0.05 => p.tab_folder_icon,
                    _ => p.accent,
                };
                let alpha = if p.is_high_contrast {
                    0
                } else if hot {
                    98
                } else {
                    30 + (i % 4) as u8 * 12
                };
                frame.rounded_fill(
                    rect,
                    3.,
                    theme::PaintColor::rgba(color.rgb, alpha).blend_over(base),
                );
                if hot || p.is_high_contrast {
                    frame.rounded_outline(
                        rect,
                        3.,
                        if hot { 2. } else { 1. },
                        if hot {
                            p.accent.rgb
                        } else {
                            p.text_primary.rgb
                        },
                    );
                }
            }
            frame.unclip();
        }
        for Label(r, text, color) in &self.page.labels {
            if r[0] < l.list[2] && r[3] > l.list[1] && r[1] < l.list[1] {
                frame.clip(l.list);
                frame.text_layout(text, *r, *color, 1.);
                frame.unclip();
            } else {
                frame.text_layout(text, *r, *color, 1.);
            }
        }
        frame.unclip();
        if let Some((r, layout)) = &self.page.tip {
            crate::window::tooltip::draw(frame, layout, *r, client, false);
        }
    }
}
fn tip(e: &TextEngine, s: &str) -> windows::core::Result<TextLayout> {
    e.layout_sized(
        &s.encode_utf16().collect::<Vec<_>>(),
        520.,
        26.,
        TextStyle::Name,
        false,
        Some(12.),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn disk_split_geometry_and_narrow_list() {
        for w in [140., 350., 639., 640., 1200.] {
            let l = Layout::new([12., 29., 12. + w, 600.], 26.);
            assert!(l.list[2] <= l.map[0]);
            assert_eq!(l.map_size()[0] == 0., w < 640.);
            assert_eq!(l.row_rect(2, 26.)[1], l.list[1] + 26.);
            assert!(l.map[2] <= l.rect[2]);
        }
    }
}
