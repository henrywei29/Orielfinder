//! Filter bar (03 §3.4, 90 "过滤栏"): Ctrl+Shift+F toggles a strip above the
//! list with a native EDIT (IME / CJK input) owned by the window layer; text is
//! applied 300 ms after the last change; Esc closes and clears; the right side
//! shows "visible / total". Miller has no filter bar: a 2.5 s notice instead.
use super::{record, Pane, PaneContext};
use crate::window::platform;
use oriel_render::{Frame, TextLayout, TextStyle};
use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::WM_APP};

/// Pane -> window: show / move / hide the EDIT to match `FilterBar` (posted, so
/// native calls run outside the App borrow).
pub(crate) const WM_FILTER_SYNC: u32 = WM_APP + 19;
/// EDIT subclass -> window: Esc (27) / Enter or Down (13) pressed in the EDIT.
pub(crate) const WM_FILTER_KEY: u32 = WM_APP + 20;
pub(crate) const FILTER_EDIT_ID: usize = 102;
pub(crate) const TIMER_FILTER: usize = 12;
pub(crate) const TIMER_FILTER_NOTICE: usize = 13;
pub(crate) const DEBOUNCE_MS: u32 = 300;
const NOTICE_MS: u32 = 2500;
/// Bar height and the count area on its right (DIP).
pub(crate) const HEIGHT: f32 = 32.0;
const COUNT_WIDTH: f32 = 120.0;

#[derive(Default)]
pub(crate) struct FilterBar {
    pub(crate) open: bool,
    /// Bar rect (physical px) while open.
    pub(crate) rect: Option<[f32; 4]>,
    count: Option<(String, TextLayout)>,
    /// Pending focus move for the window layer: true = EDIT, false = list.
    pub(crate) focus: Option<bool>,
}
fn post_sync(hwnd: HWND) {
    let _ = platform::post(hwnd, WM_FILTER_SYNC);
}
impl FilterBar {
    pub(crate) fn accessibility_count(&self) -> Option<&str> {
        self.count.as_ref().map(|(text, _)| text.as_str())
    }
    /// The EDIT's rect (physical px): the bar minus padding and the count area.
    pub(crate) fn edit_rect(&self, scale: f32) -> Option<[i32; 4]> {
        let r = self.rect?;
        let pad = (4.0 * scale).round();
        Some([
            (r[0] + pad) as i32,
            (r[1] + pad) as i32,
            (r[2] - COUNT_WIDTH * scale).max(r[0] + pad) as i32,
            (r[3] - pad) as i32,
        ])
    }
}

impl Pane<'_> {
    /// The filter bar filters the Recycle Bin page instead of the folder model.
    pub(crate) fn in_bin(&self) -> bool {
        self.s.location == super::special::Location::RecycleBin
    }
    /// Ctrl+Shift+F.
    pub(crate) fn toggle_filter_bar(&mut self, ctx: &mut PaneContext<'_>) {
        if self.in_miller() && !self.in_bin() {
            self.w.shell.message = Some(self.s.model.strings.filter_unavailable().into());
            platform::set_timer(ctx.hwnd, TIMER_FILTER_NOTICE, NOTICE_MS);
            ctx.changed(true);
            return;
        }
        if self.s.filter_bar.open {
            self.close_filter_bar(ctx);
        } else {
            self.s.filter_bar.open = true;
            self.s.filter_bar.focus = Some(true);
            record(ctx.diag, "filter_bar", &[("open", "true")]);
            self.layout(ctx);
            post_sync(ctx.hwnd);
            ctx.changed(true);
        }
    }
    /// Esc in the EDIT, or leaving for Miller: close and clear the filter.
    pub(crate) fn close_filter_bar(&mut self, ctx: &mut PaneContext<'_>) {
        if !self.s.filter_bar.open {
            return;
        }
        platform::kill_timer(ctx.hwnd, TIMER_FILTER);
        self.s.filter_bar.open = false;
        self.s.filter_bar.rect = None;
        if self.in_bin() {
            self.s.recycle.set_filter("");
        } else if self.s.model.set_filter("") {
            self.ensure_focus_visible();
        }
        record(ctx.diag, "filter_bar", &[("open", "false")]);
        self.s.filter_bar.focus = Some(false);
        self.layout(ctx);
        post_sync(ctx.hwnd);
        ctx.changed(true);
    }
    /// Debounced EDIT text (TIMER_FILTER).
    pub(crate) fn apply_filter_text(&mut self, ctx: &mut PaneContext<'_>, text: &str) {
        platform::kill_timer(ctx.hwnd, TIMER_FILTER);
        if self.in_bin() {
            if self.s.filter_bar.open && self.s.recycle.set_filter(text) {
                let s = self.s.recycle.status();
                record(
                    ctx.diag,
                    "filter_applied",
                    &[
                        ("visible", &s.visible.to_string()),
                        ("total", &s.total.to_string()),
                    ],
                );
                ctx.changed(true);
            }
            return;
        }
        if !self.s.filter_bar.open || self.in_miller() {
            return;
        }
        if self.s.model.set_filter(text) {
            self.ensure_focus_visible();
            record(
                ctx.diag,
                "filter_applied",
                &[
                    ("visible", &self.s.model.indices.len().to_string()),
                    ("total", &self.s.model.unfiltered.to_string()),
                ],
            );
            ctx.changed(true);
        }
    }
    pub(crate) fn filter_notice_tick(&mut self, ctx: &mut PaneContext<'_>) {
        platform::kill_timer(ctx.hwnd, TIMER_FILTER_NOTICE);
        if self.w.shell.message.as_deref() == Some(self.s.model.strings.filter_unavailable()) {
            self.w.shell.message = None;
            ctx.changed(true);
        }
    }
    /// Carves the bar off the top of the content rect (physical px) while open.
    pub(crate) fn filter_layout(&mut self, hwnd: HWND, rect: [f32; 4], scale: f32) -> [f32; 4] {
        let (bar, content) = if !self.s.filter_bar.open || (self.in_miller() && !self.in_bin()) {
            (None, rect)
        } else {
            let bottom = (rect[1] + (HEIGHT * scale).round()).min(rect[3]);
            (
                Some([rect[0], rect[1], rect[2], bottom]),
                [rect[0], bottom, rect[2], rect[3]],
            )
        };
        if std::mem::replace(&mut self.s.filter_bar.rect, bar) != bar {
            post_sync(hwnd);
        }
        content
    }
    pub(crate) fn prepare_filter_bar(&mut self, engine: &oriel_render::TextEngine) {
        if self.s.filter_bar.rect.is_none() {
            return;
        }
        let text = if self.in_bin() {
            let s = self.s.recycle.status();
            format!("{} / {}", s.visible, s.total)
        } else {
            format!(
                "{} / {}",
                self.s.model.indices.len(),
                self.s.model.unfiltered
            )
        };
        if self
            .s
            .filter_bar
            .count
            .as_ref()
            .is_some_and(|(t, _)| *t == text)
        {
            return;
        }
        let wide: Vec<u16> = text.encode_utf16().collect();
        if let Ok(layout) = engine.layout(
            &wide,
            COUNT_WIDTH - 12.0,
            HEIGHT,
            TextStyle::Secondary,
            true,
        ) {
            crate::window::uia::search_changed();
            self.s.filter_bar.count = Some((text, layout));
        }
    }
    pub(crate) fn draw_filter_bar(&self, frame: &Frame<'_>) {
        let Some(r) = self.s.filter_bar.rect else {
            return;
        };
        let scale = frame.dpi_scale();
        let r = r.map(|v| v / scale);
        frame.fill(r, crate::theme::palette().bg_layer2.rgb);
        frame.line(
            [r[0], r[3] - 0.5],
            [r[2], r[3] - 0.5],
            crate::theme::palette().border_subtle,
        );
        if let Some(box_rect) = self.s.filter_bar.edit_rect(scale) {
            let field = box_rect.map(|v| v as f32 / scale);
            let p = crate::theme::palette();
            let radius = crate::theme::metrics::CONTROL_RADIUS;
            frame.rounded_fill(field, radius, p.content);
            frame.rounded_outline(field, radius, 1., p.border_control);
        }
        if let Some((_, count)) = &self.s.filter_bar.count {
            frame.text_layout(
                count,
                [r[2] - COUNT_WIDTH, r[1], r[2] - 6.0, r[3]],
                crate::theme::palette().text_secondary.rgb,
                1.0,
            );
        }
    }
}
