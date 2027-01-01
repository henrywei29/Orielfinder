//! Progress panel (06 §进度面板 UI): bottom-right card, 300 DIP, rows stacked in
//! start order, pause / resume (copy, move), cancel, cancel all, indeterminate rows
//! for undo / redo. Pure state + geometry; the pane feeds rows from `JobManager`
//! snapshots (≤ 10 updates / s per job) and draws with prepared layouts.
mod downloads;
mod tip;
use crate::strings::Strings;
pub(crate) use downloads::download_copy_done;
pub(crate) use downloads::file as download_file;
use oriel_ops::manager::{JobId, Status};
use oriel_render::{Frame, TextEngine, TextLayout, TextStyle};
use std::path::PathBuf;
use windows::Win32::Foundation::POINT;

pub const WIDTH: f32 = 300.0;
const HEADER: f32 = 36.0;
pub const ROW: f32 = 86.0;
const BUTTON: f32 = 28.0;
// JobManager allocates from 1. Zero identifies the panel in UIA, MAX and
// MAX-1 are the Dev demo jobs.
pub(super) const EMPTY_BIN: JobId = JobId::MAX - 2;

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: JobId,
    pub description: String,
    pub status: Status,
    pub percent: f64,
    pub current: String,
    pub index: usize,
    pub total: usize,
    pub speed: String,
    pub remaining: String,
    pub show_pause: bool,
    pub pausable: bool,
    pub indeterminate: bool,
}
impl Row {
    pub(super) fn empty_bin(strings: &Strings) -> Self {
        Self {
            id: EMPTY_BIN,
            description: strings.bin_emptying().into(),
            status: Status::Running,
            percent: 0.,
            current: String::new(),
            index: 0,
            total: 0,
            speed: String::new(),
            remaining: String::new(),
            show_pause: false,
            pausable: false,
            indeterminate: true,
        }
    }
    pub(crate) fn is_emptying_bin(&self) -> bool {
        self.id == EMPTY_BIN
    }
    fn active(&self) -> bool {
        matches!(
            self.status,
            Status::Planning | Status::Waiting | Status::Running | Status::Paused
        )
    }
    pub fn can_pause(&self) -> bool {
        self.pausable
            && !self.indeterminate
            && matches!(self.status, Status::Running | Status::Paused)
    }
    pub fn can_cancel(&self) -> bool {
        !self.indeterminate && self.active()
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Download(
        oriel_downloads::FileId,
        Option<usize>,
        oriel_downloads::Action,
    ),
    Folder(oriel_downloads::FileId, usize),
    File(oriel_downloads::FileId),
    TransferFile(u64),
    Mark(oriel_downloads::FileId, usize),
    AddDownload,
    ToggleQueue,
    Transfer(u64, crate::window::downloads::direct::Action),
    CloseDownloads,
    CancelAll,
    Pause(JobId),
    Cancel(JobId),
    /// Inside the card but not on a button (swallowed, never reaches the list).
    Card,
}
#[derive(Default)]
struct Texts {
    key: String,
    layouts: Vec<TextLayout>,
}
#[derive(Default)]
pub struct Panel {
    pub rows: Vec<Row>,
    /// Content area (DIP) the card sits in (bottom-right).
    pub area: [f32; 4],
    pub scroll: f32,
    pub hover: Option<Hit>,
    pub pressed: Option<Hit>,
    download_press: Option<POINT>,
    downloads: downloads::Downloads,
    tip: tip::Tip,
    header: Texts,
    row_texts: Vec<Texts>,
    #[cfg(not(feature = "release"))]
    pub(crate) demo: bool,
}
pub(crate) struct AccessibleRow {
    pub row: Row,
    pub rect: [f32; 4],
    pub pause: [f32; 4],
    pub cancel: [f32; 4],
}
impl Panel {
    pub(super) fn set_jobs(&mut self, mut rows: Vec<Row>, emptying: bool, strings: &Strings) {
        if emptying {
            #[cfg(not(feature = "release"))]
            {
                self.demo = false;
            }
            let index = self
                .rows
                .iter()
                .position(Row::is_emptying_bin)
                .unwrap_or(rows.len());
            rows.insert(index.min(rows.len()), Row::empty_bin(strings));
        }
        self.rows = rows;
        self.clamp_scroll();
    }
    #[cfg(not(feature = "release"))]
    pub(crate) fn show_demo(&mut self, strings: &Strings) {
        self.demo = true;
        self.scroll = 0.;
        self.rows = [Status::Running, Status::Paused]
            .into_iter()
            .enumerate()
            .map(|(i, status)| Row {
                id: u64::MAX - i as u64,
                description: strings.op_description(crate::strings::OpKind::Copy, 100, ""),
                status,
                percent: 42. + i as f64 * 20.,
                current: format!("{} / {}", 12 + i, 100),
                index: 12 + i,
                total: 100,
                speed: crate::strings::speed(2_000_000.),
                remaining: strings.remaining(44.),
                show_pause: true,
                pausable: true,
                indeterminate: false,
            })
            .collect();
        crate::window::uia::progress_changed();
    }
    #[cfg(not(feature = "release"))]
    pub(crate) fn demo_action(&mut self, hit: Hit) -> bool {
        if !self.demo {
            return false;
        }
        match hit {
            Hit::CancelAll => self.rows.clear(),
            Hit::Cancel(id) => self.rows.retain(|row| row.id != id),
            Hit::Pause(id) => {
                if let Some(row) = self.rows.iter_mut().find(|row| row.id == id) {
                    row.status = if row.status == Status::Paused {
                        Status::Running
                    } else {
                        Status::Paused
                    };
                }
            }
            Hit::Card => {}
            _ => return false,
        }
        self.demo = !self.rows.is_empty();
        self.clamp_scroll();
        crate::window::uia::progress_changed();
        true
    }
    pub(crate) fn accessibility_rows(&self) -> Vec<AccessibleRow> {
        let Some(card) = self.rect() else {
            return Vec::new();
        };
        self.rows
            .iter()
            .enumerate()
            .map(|(i, row)| {
                let top = self.row_top(card, i);
                let bottom = (top + ROW).min(card[3]);
                let (pause, cancel) = self.buttons(card, i);
                let clip = |r: [f32; 4]| {
                    let r = [r[0], r[1].max(card[1] + HEADER), r[2], r[3].min(card[3])];
                    if r[1] < r[3] {
                        r
                    } else {
                        [0.; 4]
                    }
                };
                AccessibleRow {
                    row: row.clone(),
                    rect: clip([card[0], top, card[2], bottom]),
                    pause: clip(pause),
                    cancel: clip(cancel),
                }
            })
            .collect()
    }
    pub(crate) fn reveal_job(&mut self, id: JobId) {
        let Some(i) = self.rows.iter().position(|r| r.id == id) else {
            return;
        };
        let Some(card) = self.rect() else {
            return;
        };
        let top = self.row_top(card, i);
        let viewport_top = card[1] + HEADER;
        if top < viewport_top {
            self.scroll -= viewport_top - top;
        } else if top + ROW > card[3] {
            self.scroll += top + ROW - card[3];
        }
        self.clamp_scroll();
        crate::window::uia::progress_changed();
    }
    pub fn visible(&self) -> bool {
        !self.rows.is_empty() || self.downloads.height() > 0.
    }
    pub fn any_cancellable(&self) -> bool {
        self.rows.iter().any(Row::can_cancel)
    }
    pub(crate) fn show_cancel_all(&self) -> bool {
        self.rows.iter().any(|row| !row.is_emptying_bin())
    }
    fn content_height(&self) -> f32 {
        HEADER + self.rows.len() as f32 * ROW + self.downloads.height()
    }
    /// Card rectangle; at most 60 % of the area high (rows scroll inside).
    pub fn rect(&self) -> Option<[f32; 4]> {
        if !self.visible() {
            return None;
        }
        let max = ((self.area[3] - self.area[1]) * 0.6).max(HEADER + ROW);
        let max = max.min((self.area[3] - self.area[1] - 8.).max(0.));
        let h = self.content_height().min(max).min(self.downloads.limit());
        let right = self.area[2] - 16.0;
        let bottom = self.area[3] - 8.0;
        let width = if self.downloads.height() > 0. {
            (self.area[2] - self.area[0] - 24.).clamp(WIDTH, 400.)
        } else {
            WIDTH
        };
        let width = width.min((right - self.area[0]).max(0.));
        Some([right - width, bottom - h, right, bottom])
    }
    pub fn clamp_scroll(&mut self) {
        let max = self
            .rect()
            .map_or(0.0, |r| (self.content_height() - (r[3] - r[1])).max(0.0));
        self.scroll = self.scroll.clamp(0.0, max);
    }
    pub fn wheel(&mut self, dip: f32) {
        self.scroll -= dip;
        self.clamp_scroll();
    }
    pub(crate) fn cancel_all_rect(&self, card: [f32; 4]) -> [f32; 4] {
        let w = self
            .header
            .layouts
            .get(1)
            .map_or(56.0, |t| t.width() + 16.0);
        let offset = if self.downloads.height() > 0. {
            68.
        } else {
            0.
        };
        [
            card[2] - 12.0 - w - offset,
            card[1] + 7.0,
            card[2] - 12.0 - offset,
            card[1] + 29.0,
        ]
    }
    /// Top of row `i` (DIP) after scrolling; rows draw below the header.
    fn row_top(&self, card: [f32; 4], i: usize) -> f32 {
        card[1] + HEADER + i as f32 * ROW - self.scroll
    }
    fn buttons(&self, card: [f32; 4], i: usize) -> ([f32; 4], [f32; 4]) {
        let top = self.row_top(card, i) + 4.0;
        let cancel = [card[2] - 12.0 - BUTTON, top, card[2] - 12.0, top + BUTTON];
        let pause = [cancel[0] - 2.0 - BUTTON, top, cancel[0] - 2.0, top + BUTTON];
        (pause, cancel)
    }
    pub fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        let card = self.rect()?;
        let inside = |r: [f32; 4]| x >= r[0] && x < r[2] && y >= r[1] && y < r[3];
        if !inside(card) {
            return None;
        }
        for part in self.download_parts() {
            if let Some(hit) = part.hit {
                if (matches!(hit, Hit::CloseDownloads | Hit::AddDownload) || y >= card[1] + HEADER)
                    && inside(part.rect)
                {
                    return Some(hit);
                }
            }
        }
        if self.show_cancel_all() && inside(self.cancel_all_rect(card)) {
            return Some(Hit::CancelAll);
        }
        if y >= card[1] + HEADER {
            for (i, row) in self.rows.iter().enumerate() {
                let (pause, cancel) = self.buttons(card, i);
                if row.can_pause() && inside(pause) {
                    return Some(Hit::Pause(row.id));
                }
                if row.can_cancel() && inside(cancel) {
                    return Some(Hit::Cancel(row.id));
                }
            }
        }
        Some(Hit::Card)
    }
    pub(crate) fn press(&mut self, x: f32, y: f32) -> Option<Hit> {
        let hit = self.hit(x, y)?;
        self.pressed = Some(hit);
        self.download_press = None;
        Some(hit)
    }
    pub(crate) fn press_with_pointer(&mut self, x: f32, y: f32, point: POINT) -> Option<Hit> {
        let hit = self.press(x, y)?;
        self.download_press = self.download_drag_path(hit).map(|_| point);
        Some(hit)
    }
    pub(crate) fn release(&mut self, x: f32, y: f32) -> Option<Hit> {
        self.download_press = None;
        self.pressed
            .take()
            .filter(|hit| !matches!(hit, Hit::TransferFile(_)) && self.hit(x, y) == Some(*hit))
    }
    pub(crate) fn download_drag_move(&mut self, point: POINT) -> Option<PathBuf> {
        let start = self.download_press?;
        if (f64::from(point.x) - f64::from(start.x)).hypot(f64::from(point.y) - f64::from(start.y))
            <= 4.
        {
            return None;
        }
        self.download_press = None;
        let hit = self.pressed.take()?;
        self.download_drag_path(hit)
    }
    pub(crate) fn cancel_download_press(&mut self) {
        if self.download_press.take().is_some() {
            self.pressed = None;
        }
    }
    pub fn prepare(&mut self, engine: &TextEngine, strings: &Strings) -> windows::core::Result<()> {
        let w16 = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        let key = format!("{}|{}", strings.panel_title(), strings.cancel_all());
        if self.header.key != key {
            self.header.layouts = vec![
                engine.layout(
                    &w16(strings.panel_title()),
                    180.0,
                    HEADER,
                    TextStyle::Strong,
                    false,
                )?,
                engine.layout_sized(
                    &w16(strings.cancel_all()),
                    120.0,
                    22.0,
                    TextStyle::Status,
                    false,
                    Some(11.0),
                )?,
            ];
            self.header.key = key;
        }
        self.row_texts.resize_with(self.rows.len(), Texts::default);
        let text_w = WIDTH - 32.0;
        for (row, texts) in self.rows.iter().zip(self.row_texts.iter_mut()) {
            let percent = if row.indeterminate {
                String::new()
            } else {
                format!("{}%", row.percent.round() as i64)
            };
            let count = if row.total > 0 {
                format!("{} / {}", row.index.min(row.total), row.total)
            } else {
                String::new()
            };
            let left = if row.status == Status::Cancelling {
                strings.cancelling().to_string()
            } else if row.status == Status::Waiting {
                strings.waiting_answer().to_string()
            } else {
                row.speed.clone()
            };
            let key = [
                row.description.as_str(),
                &percent,
                &row.current,
                &count,
                &left,
                &row.remaining,
            ]
            .join("\u{1}");
            if texts.key == key {
                continue;
            }
            let pause_glyph = if row.status == Status::Paused {
                0xE768
            } else {
                0xE769
            };
            texts.layouts = vec![
                engine.layout(
                    &w16(&row.description),
                    if row.is_emptying_bin() {
                        text_w
                    } else {
                        text_w - 2.0 * BUTTON - 44.0
                    },
                    20.0,
                    TextStyle::Strong,
                    false,
                )?,
                engine.layout(&w16(&percent), 40.0, 20.0, TextStyle::Secondary, true)?,
                engine.layout(
                    &w16(&row.current),
                    text_w - 70.0,
                    16.0,
                    TextStyle::Secondary,
                    false,
                )?,
                engine.layout(&w16(&count), 66.0, 16.0, TextStyle::Secondary, true)?,
                engine.layout(&w16(&left), text_w / 2.0, 16.0, TextStyle::Secondary, false)?,
                engine.layout(
                    &w16(&row.remaining),
                    text_w / 2.0,
                    16.0,
                    TextStyle::Secondary,
                    true,
                )?,
                engine.layout_sized(
                    &[pause_glyph],
                    20.0,
                    BUTTON,
                    TextStyle::Icon,
                    false,
                    Some(12.0),
                )?,
                engine.layout_sized(&[0xE711], 20.0, BUTTON, TextStyle::Icon, false, Some(12.0))?,
            ];
            texts.key = key;
        }
        self.prepare_downloads(engine, strings)?;
        self.prepare_tip(engine, strings)
    }
    /// `phase` (0..1) animates indeterminate bars; `None` when nothing animates.
    pub fn draw(&self, frame: &Frame<'_>, phase: f32) {
        let Some(card) = self.rect() else {
            return;
        };
        let contrast = crate::theme::marquee_highlight();
        let accent = contrast.unwrap_or(crate::theme::palette().accent.rgb);
        if contrast.is_none() {
            frame.rounded_shadow(card, crate::theme::metrics::CARD_RADIUS, 14.0, 0.18);
        }
        frame.rounded_fill(
            card,
            crate::theme::metrics::CARD_RADIUS,
            crate::theme::palette().content.rgb,
        );
        // Header strip with its bottom divider.
        frame.clip(card);
        frame.clip([card[0], card[1], card[2], card[1] + HEADER]);
        frame.rounded_fill(
            card,
            crate::theme::metrics::CARD_RADIUS,
            crate::theme::palette().chrome.rgb,
        );
        frame.unclip();
        frame.fill(
            [card[0], card[1] + HEADER - 1.0, card[2], card[1] + HEADER],
            crate::theme::palette().border_subtle,
        );
        if let [title, cancel_all] = self.header.layouts.as_slice() {
            frame.text_layout(
                title,
                [card[0] + 16.0, card[1], card[0] + 200.0, card[1] + HEADER],
                crate::theme::palette().text_primary.rgb,
                1.0,
            );
            if self.show_cancel_all() {
                let b = self.cancel_all_rect(card);
                let enabled = self.any_cancellable();
                if enabled && self.hover == Some(Hit::CancelAll) {
                    frame.rounded_fill(
                        b,
                        crate::theme::metrics::CONTROL_RADIUS,
                        if self.pressed == Some(Hit::CancelAll) {
                            crate::theme::palette().bg_active
                        } else {
                            crate::theme::palette().bg_hover
                        },
                    );
                }
                frame.text_layout(
                    cancel_all,
                    [b[0] + 8.0, b[1], b[2] - 8.0, b[3]],
                    if enabled {
                        crate::theme::palette().text_primary.rgb
                    } else {
                        crate::theme::palette().text_disabled.rgb
                    },
                    1.0,
                );
            }
        }
        self.draw_downloads(frame, true, phase);
        frame.unclip();
        frame.clip([card[0], card[1] + HEADER, card[2], card[3]]);
        for (i, (row, texts)) in self.rows.iter().zip(&self.row_texts).enumerate() {
            let top = self.row_top(card, i);
            if top > card[3] || top + ROW < card[1] + HEADER {
                continue;
            }
            if i > 0 {
                frame.fill(
                    [card[0] + 16.0, top, card[2] - 16.0, top + 1.0],
                    crate::theme::palette().border_subtle,
                );
            }
            let [desc, percent, current, count, left, remaining, pause, cancel] =
                texts.layouts.as_slice()
            else {
                continue;
            };
            let x = card[0] + 16.0;
            let (pause_r, cancel_r) = self.buttons(card, i);
            let right = if row.is_emptying_bin() {
                card[2] - 16.
            } else {
                pause_r[0] - 44.
            };
            frame.text_layout(
                desc,
                [x, top + 8.0, right, top + 28.0],
                crate::theme::palette().text_primary.rgb,
                1.0,
            );
            if !row.indeterminate {
                frame.text_layout(
                    percent,
                    [pause_r[0] - 44.0, top + 8.0, pause_r[0] - 4.0, top + 28.0],
                    accent,
                    1.0,
                );
            }
            for (r, layout, enabled, hit) in [
                (pause_r, pause, row.can_pause(), Hit::Pause(row.id)),
                (cancel_r, cancel, row.can_cancel(), Hit::Cancel(row.id)),
            ] {
                if row.is_emptying_bin() || (hit == Hit::Pause(row.id) && !row.show_pause) {
                    continue;
                }
                if enabled && self.hover == Some(hit) {
                    frame.rounded_fill(
                        r,
                        crate::theme::metrics::CONTROL_RADIUS,
                        if self.pressed == Some(hit) {
                            crate::theme::palette().bg_active
                        } else {
                            crate::theme::palette().bg_hover
                        },
                    );
                }
                frame.text_layout(
                    layout,
                    [r[0] + 4.0, r[1], r[2] - 4.0, r[3]],
                    if enabled {
                        crate::theme::palette().text_primary.rgb
                    } else {
                        crate::theme::palette().text_disabled.rgb
                    },
                    1.0,
                );
            }
            let bar = [x, top + 38.0, card[2] - 16.0, top + 44.0];
            frame.rounded_fill(bar, 3.0, crate::theme::palette().bg_layer3.rgb);
            let color = match row.status {
                Status::Cancelling | Status::Failed => crate::theme::palette().danger_toast.rgb,
                Status::Paused | Status::Cancelled => crate::theme::palette().text_disabled.rgb,
                _ => accent,
            };
            if row.indeterminate {
                let w = (bar[2] - bar[0]) * 0.3;
                let start = bar[0] - w + (bar[2] - bar[0] + w) * phase;
                let seg = [start.max(bar[0]), bar[1], (start + w).min(bar[2]), bar[3]];
                if seg[2] > seg[0] {
                    frame.rounded_fill(seg, 3.0, color);
                }
            } else {
                let filled = (bar[2] - bar[0]) * (row.percent.clamp(0.0, 100.0) as f32 / 100.0);
                if filled > 0.5 {
                    frame.rounded_fill(
                        [bar[0], bar[1], bar[0] + filled.max(6.0), bar[3]],
                        3.0,
                        color,
                    );
                }
            }
            frame.text_layout(
                current,
                [x, top + 48.0, card[2] - 86.0, top + 64.0],
                crate::theme::palette().text_secondary.rgb,
                1.0,
            );
            frame.text_layout(
                count,
                [card[2] - 82.0, top + 48.0, card[2] - 16.0, top + 64.0],
                crate::theme::palette().text_secondary.rgb,
                1.0,
            );
            let left_color = if row.status == Status::Cancelling {
                crate::theme::palette().danger_toast.rgb
            } else {
                crate::theme::palette().text_secondary.rgb
            };
            frame.text_layout(
                left,
                [x, top + 66.0, x + (WIDTH - 32.0) / 2.0, top + 82.0],
                left_color,
                1.0,
            );
            frame.text_layout(
                remaining,
                [
                    card[2] - 16.0 - (WIDTH - 32.0) / 2.0,
                    top + 66.0,
                    card[2] - 16.0,
                    top + 82.0,
                ],
                crate::theme::palette().text_secondary.rgb,
                1.0,
            );
        }
        self.draw_downloads(frame, false, phase);
        frame.unclip();
        frame.rounded_outline(
            card,
            crate::theme::metrics::CARD_RADIUS,
            1.0,
            if contrast.is_some() {
                crate::theme::palette().text_primary
            } else {
                crate::theme::palette().border_subtle
            },
        );
        self.draw_tip(frame);
    }
    pub fn animating(&self) -> bool {
        self.rows.iter().any(|r| r.indeterminate && r.active())
            || self.download_parts().iter().any(|p| p.indeterminate)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn row(id: JobId, status: Status, pausable: bool, indeterminate: bool) -> Row {
        Row {
            id,
            description: format!("job {id}"),
            status,
            percent: 40.0,
            current: "a.bin".into(),
            index: 1,
            total: 3,
            speed: String::new(),
            remaining: String::new(),
            show_pause: pausable,
            pausable,
            indeterminate,
        }
    }
    #[test]
    fn recycle_progress_preserves_other_jobs_and_their_controls() {
        let mut panel = Panel::default();
        let copy = row(1, Status::Running, true, false);
        let strings = &crate::strings::EN;
        panel.set_jobs(vec![copy.clone()], true, strings);
        assert_eq!(panel.rows[0], copy);
        assert!(panel.rows[1].is_emptying_bin());
        assert!(panel.show_cancel_all() && panel.any_cancellable());
        assert!(panel.rows[0].can_pause() && panel.rows[0].can_cancel());
        panel.set_jobs(vec![copy.clone()], false, strings);
        assert_eq!(panel.rows, [copy]);
    }

    #[test]
    fn card_sits_bottom_right_and_caps_its_height_with_scrolling() {
        let mut p = Panel {
            area: [0.0, 100.0, 1000.0, 700.0],
            ..Default::default()
        };
        assert_eq!(p.rect(), None);
        p.rows.push(row(1, Status::Running, true, false));
        assert_eq!(p.rect(), Some([684.0, 692.0 - HEADER - ROW, 984.0, 692.0]));
        for id in 2..20 {
            p.rows.push(row(id, Status::Running, true, false));
        }
        let r = p.rect().unwrap();
        assert_eq!(r[3] - r[1], 360.0, "60 % of the area");
        p.wheel(-10_000.0);
        assert_eq!(p.scroll, HEADER + 19.0 * ROW - 360.0);
        p.wheel(10_000.0);
        assert_eq!(p.scroll, 0.0);
    }
    #[test]
    fn buttons_hit_and_enable_rules() {
        let mut p = Panel {
            area: [0.0, 0.0, 1000.0, 800.0],
            ..Default::default()
        };
        p.rows = vec![
            row(1, Status::Running, true, false),
            row(2, Status::Running, false, false),
            row(3, Status::Running, false, true),
            row(4, Status::Cancelling, true, false),
        ];
        let card = p.rect().unwrap();
        let center = |r: [f32; 4]| ((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0);
        let (pause, cancel) = p.buttons(card, 0);
        assert_eq!(p.hit(center(pause).0, center(pause).1), Some(Hit::Pause(1)));
        assert_eq!(
            p.hit(center(cancel).0, center(cancel).1),
            Some(Hit::Cancel(1))
        );
        // Delete (not pausable): no pause button.
        let (pause, _) = p.buttons(card, 1);
        assert_eq!(p.hit(center(pause).0, center(pause).1), Some(Hit::Card));
        // Undo row (indeterminate): neither pause nor cancel.
        let (_, cancel) = p.buttons(card, 2);
        assert_eq!(p.hit(center(cancel).0, center(cancel).1), Some(Hit::Card));
        // Already cancelling: no second cancel.
        let (_, cancel) = p.buttons(card, 3);
        assert_eq!(p.hit(center(cancel).0, center(cancel).1), Some(Hit::Card));
        assert_eq!(p.hit(card[2] - 20.0, card[1] + 18.0), Some(Hit::CancelAll));
        assert_eq!(p.hit(card[0] - 1.0, card[1] + 50.0), None);
        assert!(p.any_cancellable());
        p.rows = vec![row(3, Status::Running, false, true)];
        assert!(!p.any_cancellable());
        assert!(p.animating());
    }

    #[test]
    fn uia_progress_keeps_offscreen_jobs_and_reveals_the_keyboard_target() {
        let mut p = Panel {
            area: [0., 0., 1000., 600.],
            rows: (1..=20)
                .map(|id| row(id, Status::Running, true, false))
                .collect(),
            ..Default::default()
        };
        let entries = p.accessibility_rows();
        assert_eq!(entries.len(), 20);
        assert_eq!(entries[19].rect, [0.; 4]);
        p.reveal_job(20);
        let entries = p.accessibility_rows();
        let last = &entries[19];
        assert!(last.rect[3] > last.rect[1]);
        assert!(last.pause[3] > last.pause[1]);
        let (x, y) = (
            (last.pause[0] + last.pause[2]) * 0.5,
            (last.pause[1] + last.pause[3]) * 0.5,
        );
        assert_eq!(p.hit(x, y), Some(Hit::Pause(20)));
        p.reveal_job(1);
        assert_eq!(p.scroll, 0.);
    }
    #[cfg(not(feature = "release"))]
    #[test]
    fn m915_progress_demo_is_in_memory_and_its_actions_only_change_demo_rows() {
        let mut panel = Panel::default();
        panel.show_demo(&crate::strings::EN);
        assert_eq!(panel.rows.len(), 2);
        let first = panel.rows[0].id;
        assert!(panel.demo_action(Hit::Pause(first)));
        assert_eq!(panel.rows[0].status, Status::Paused);
        assert!(panel.demo_action(Hit::Cancel(first)));
        assert_eq!(panel.rows.len(), 1);
        assert!(panel.demo_action(Hit::CancelAll));
        assert!(!panel.demo);
        assert!(panel.rows.is_empty());
        assert!(!panel.demo_action(Hit::CancelAll));
    }
}
