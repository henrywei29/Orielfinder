//! Caption strip rendering and client input. Native capture/menu/focus run
//! outside APP; NC geometry is published separately by the controller.
use super::tabs::{TabRequest, TIMER_TAB_HOVER, WM_TAB_SYNC, WM_TAB_VALIDATE};
use super::*;
use crate::{
    theme,
    workspace::tabs::{contains, StripHit, TabKind, TabSnapshot},
};
use oriel_render::{TextLayout, TextStyle};
use std::path::Path;
const BUTTON_RADIUS: f32 = theme::metrics::CONTROL_RADIUS;

fn accessible_tab_rect(
    layout: &crate::workspace::tabs::StripLayout,
    hit: StripHit,
) -> Option<[f32; 4]> {
    match hit {
        StripHit::Tab(i) => layout
            .tabs
            .get(i)
            .map(|r| crate::workspace::tabs::clip(*r, layout.tab_viewport())),
        StripHit::Close(i) => layout
            .closes
            .get(i)
            .map(|r| crate::workspace::tabs::clip(*r, layout.tab_viewport())),
        StripHit::New => Some(layout.new),
    }
}

fn centered_glyph(button: [f32; 4], bounds: [f32; 4]) -> [f32; 4] {
    let x = (button[0] + button[2] - bounds[0] - bounds[2]) * 0.5;
    let y = (button[1] + button[3] - bounds[1] - bounds[3]) * 0.5;
    [x, y, button[2], button[3]]
}
#[cfg(test)]
mod alignment_tests {
    use super::*;
    #[test]
    fn uia_offscreen_tab_close_has_no_hit_area_and_focus_can_reveal_it() {
        use crate::workspace::tabs::StripLayout;
        for dpi in [96, 144, 192] {
            let layout = StripLayout::compute(8., 408., 12, 0, 0., dpi);
            let hidden = accessible_tab_rect(&layout, StripHit::Close(11)).unwrap();
            assert!(
                hidden[2] <= hidden[0],
                "offscreen close must have no hit area: {hidden:?}"
            );
            let revealed = StripLayout::compute(8., 408., 12, 0, layout.scroll_into_view(11), dpi);
            let close = accessible_tab_rect(&revealed, StripHit::Close(11)).unwrap();
            assert!(close[2] > close[0]);
            assert_eq!(
                revealed.hit((close[0] + close[2]) * 0.5, (close[1] + close[3]) * 0.5),
                Some(StripHit::Close(11))
            );
        }
    }
    #[test]
    fn icon_bounds_center_on_the_title_line_for_all_monitor_scales() {
        let engine = TextEngine::new().unwrap();
        let close = engine
            .layout_sized(
                &[0xE711],
                24.0,
                32.0,
                TextStyle::Icon,
                false,
                Some(crate::window::appearance_assets::chrome_font(9.0)),
            )
            .unwrap();
        let plus = engine
            .layout_sized(
                &[0xE710],
                34.0,
                32.0,
                TextStyle::Icon,
                false,
                Some(crate::window::appearance_assets::chrome_font(12.0)),
            )
            .unwrap();
        let title = engine
            .layout_sized(
                &"Title 标题".encode_utf16().collect::<Vec<_>>(),
                100.0,
                32.0,
                TextStyle::Secondary,
                false,
                Some(crate::window::appearance_assets::chrome_font(12.0)),
            )
            .unwrap();
        let bounds = title.bounds();
        let title_y = 4.0 + (bounds[1] + bounds[3]) * 0.5;
        for dpi in [96, 144, 192] {
            let scale = dpi as f32 / 96.0;
            let l = crate::workspace::tabs::StripLayout::compute(8.0, 800.0, 2, 0, 0.0, dpi);
            assert_eq!(l.tabs[0][1], l.viewport[3] - l.tabs[0][3]);
            for (button, text) in [(l.closes[0], &close), (l.new, &plus)] {
                let b = text.bounds();
                let origin = centered_glyph(button, b);
                assert!(((origin[1] + (b[1] + b[3]) * 0.5 - title_y) * scale).abs() < 0.01);
                assert!(
                    ((origin[0] + (b[0] + b[2]) * 0.5 - (button[0] + button[2]) * 0.5) * scale)
                        .abs()
                        < 0.01
                );
            }
        }
    }
}

pub(super) struct TabText {
    id: crate::workspace::TabId,
    index: usize,
    snapshot: TabSnapshot,
    width: f32,
    marker: Option<TabMarker>,
    name: TextLayout,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum TabMarker {
    Classic,
    Multi,
}
pub(super) struct Glyphs {
    kinds: [TextLayout; 4],
    split: TextLayout,
    multi: Option<TextLayout>,
    close: TextLayout,
    new: TextLayout,
}

impl App {
    pub(super) fn reveal_tab_focus(&mut self, id: u32) {
        let Some(index) = self.win.panes.tabs.iter().position(|t| t.id.0 == id) else {
            return;
        };
        let scroll = self.tabs.layout.scroll_into_view(index);
        if scroll != self.tabs.scroll {
            self.tabs.scroll = scroll;
            self.layout_tabs(false);
            changed(self, true);
        }
    }
    pub(super) fn tab_elements(&self) -> Vec<uia::chrome::ElementInfo> {
        use oriel_core::catalogue::Key;
        use uia::chrome::{ElementInfo, Surface};
        use windows::Win32::UI::Accessibility::{
            UIA_ButtonControlTypeId, UIA_TabControlTypeId, UIA_TabItemControlTypeId,
        };
        let s = self.win.active().model.strings;
        let mut root = ElementInfo::new(
            Surface::Tabs,
            0,
            0,
            UIA_TabControlTypeId,
            s.t(Key::CommandPalette_Tabs),
            self.tabs.layout.viewport,
        );
        root.selection = true;
        root.selection_required = true;
        let mut out = vec![root];
        for (i, tab) in self.win.panes.tabs.iter().enumerate() {
            let Some(rect) = accessible_tab_rect(&self.tabs.layout, StripHit::Tab(i)) else {
                continue;
            };
            let title = self
                .tab_snapshot_at(i)
                .map(|s| s.header)
                .unwrap_or_default();
            let mut item = ElementInfo::new(
                Surface::Tabs,
                tab.id.0,
                0,
                UIA_TabItemControlTypeId,
                title,
                rect,
            )
            .parent(Surface::Tabs, 0, 0);
            item.focusable = true;
            item.selected = Some(i == self.win.panes.active_tab);
            out.push(item);
            if let Some(rect) = accessible_tab_rect(&self.tabs.layout, StripHit::Close(i)) {
                let mut close = ElementInfo::new(
                    Surface::Tabs,
                    tab.id.0,
                    1,
                    UIA_ButtonControlTypeId,
                    s.t(Key::Help_CloseTab),
                    rect,
                )
                .parent(Surface::Tabs, tab.id.0, 0);
                close.focusable = true;
                close.invoke = true;
                out.push(close);
            }
        }
        let mut new = ElementInfo::new(
            Surface::Tabs,
            0,
            1,
            UIA_ButtonControlTypeId,
            s.t(Key::Help_NewTab),
            self.tabs.layout.new,
        )
        .parent(Surface::Tabs, 0, 0);
        new.focusable = true;
        new.invoke = true;
        out.push(new);
        out
    }
    pub(super) fn prepare_tab_strip(&mut self) {
        // Never shape another layout or load an icon font before first_frame.
        if !self.first_frame {
            return;
        }
        let Some(engine) = &self.text else {
            return;
        };
        if self.tabs.glyphs.is_none() {
            let layout = |glyph, size, width| {
                engine.layout_sized(
                    &[glyph],
                    width,
                    32.0,
                    TextStyle::Icon,
                    false,
                    Some(appearance_assets::chrome_font(size)),
                )
            };
            let glyphs = (|| -> Result<Glyphs> {
                Ok(Glyphs {
                    kinds: [
                        layout(0xE8B7, 14.0, 20.0)?,
                        layout(0xE80F, 14.0, 20.0)?,
                        layout(0xE74D, 14.0, 20.0)?,
                        layout(0xEB05, 14.0, 20.0)?,
                    ],
                    split: layout(0xE8A9, 12.0, 16.0)?,
                    multi: None,
                    close: layout(0xE711, 9.0, 24.0)?,
                    new: layout(0xE710, 12.0, 34.0)?,
                })
            })();
            match glyphs {
                Ok(g) => self.tabs.glyphs = Some(g),
                Err(e) => error(&self.diag, &format!("tab glyphs: {e}")),
            }
        }
        if let Some(glyphs) = self.tabs.glyphs.as_mut().filter(|g| g.multi.is_none()) {
            if self
                .win
                .panes
                .tabs
                .iter()
                .any(|tab| matches!(tab.workspace, crate::workspace::Workspace::Multi { .. }))
            {
                match engine.layout_sized(
                    &[0xF0E2],
                    16.0,
                    32.0,
                    TextStyle::Icon,
                    false,
                    Some(crate::window::appearance_assets::chrome_font(12.0)),
                ) {
                    Ok(layout) => glyphs.multi = Some(layout),
                    Err(e) => error(&self.diag, &format!("multi tab marker: {e}")),
                }
            }
        }
        let width = self.tabs.layout.width;
        self.tabs
            .text
            .retain(|t| self.win.panes.tabs.iter().any(|tab| tab.id == t.id));
        let viewport = self.tabs.layout.tab_viewport();
        for (index, tab) in self.win.panes.tabs.iter().enumerate() {
            if let Some(t) = self.tabs.text.iter_mut().find(|t| t.id == tab.id) {
                t.index = index;
            }
            let shift = self
                .tabs
                .drag
                .ghost
                .filter(|ghost| index >= ghost.index)
                .map_or(0.0, |ghost| ghost.width);
            if self
                .tabs
                .layout
                .tabs
                .get(index)
                .is_none_or(|rect| rect[2] + shift <= viewport[0] || rect[0] + shift >= viewport[2])
            {
                continue;
            }
            let Some(snapshot) = self.tab_snapshot_at(index) else {
                continue;
            };
            let marker = match tab.workspace {
                crate::workspace::Workspace::Classic { .. } => Some(TabMarker::Classic),
                crate::workspace::Workspace::Multi { .. } => Some(TabMarker::Multi),
                _ => None,
            };
            if self.tabs.hover.and_then(StripHit::index) == Some(index)
                && self
                    .tabs
                    .text
                    .iter()
                    .any(|t| t.id == tab.id && t.snapshot != snapshot)
            {
                self.tabs.tooltip = None;
                platform::set_timer(self.hwnd, TIMER_TOOLTIP, 600);
            }
            if self.tabs.text.iter().any(|t| {
                t.id == tab.id && t.snapshot == snapshot && t.width == width && t.marker == marker
            }) {
                continue;
            }
            match engine.layout_sized(
                &snapshot.header.encode_utf16().collect::<Vec<_>>(),
                (width - 62.0 - if marker.is_some() { 16.0 } else { 0.0 }).max(1.0),
                32.0,
                TextStyle::Secondary,
                false,
                Some(crate::window::appearance_assets::chrome_font(12.0)),
            ) {
                Ok(name) => {
                    uia::chrome::invalidate_surface(uia::chrome::Surface::Tabs);
                    self.tabs.text.retain(|t| t.id != tab.id);
                    self.tabs.text.push(TabText {
                        id: tab.id,
                        index,
                        snapshot,
                        width,
                        marker,
                        name,
                    });
                }
                Err(e) => error(&self.diag, &format!("tab header: {e}")),
            }
        }
    }
}
pub(super) fn draw_tab_strip(
    frame: &Frame<'_>,
    tabs: &tabs::Controller,
    active_index: usize,
    active_kind: TabKind,
) {
    let l = &tabs.layout;
    let viewport = l.tab_viewport();
    frame.clip(viewport);
    // Dock ghost (02 §3.8 step 8): neighbours from the insert index make room.
    let ghost = tabs.drag.ghost;
    if let Some(g) = ghost {
        let x = l.viewport[0] - l.scroll + g.index as f32 * l.width;
        let card = [x + 2.0, 4.0, x + g.width - 2.0, 36.0];
        frame.rounded_fill_alpha(card, 8.0, theme::palette().accent, 0.15);
        frame.rounded_outline_alpha(card, 8.0, 1.5, theme::palette().accent, 1.0);
    }
    let shift = |i: usize| match ghost {
        Some(g) if i >= g.index => g.width,
        _ => 0.0,
    };
    for (i, r) in l.tabs.iter().copied().enumerate() {
        let dx = shift(i);
        let r = [r[0] + dx, r[1], r[2] + dx, r[3]];
        if r[2] <= viewport[0] || r[0] >= viewport[2] {
            continue;
        }
        let active = i == active_index;
        let hot = tabs.hover.and_then(StripHit::index) == Some(i);
        let lifted = active && tabs.dragging;
        let (alpha, dy) = if lifted { tabs.drag.lift } else { (1.0, 0.0) };
        let card = [r[0] + 2.0, r[1] + dy, r[2] - 2.0, r[3] + dy];
        if active {
            frame.rounded_fill_alpha(card, 8.0, theme::palette().card, alpha);
            frame.rounded_outline_alpha(card, 8.0, 1.0, theme::palette().border_card, alpha);
        }
        if hot && !lifted {
            frame.rounded_fill_alpha(card, 8.0, theme::palette().bg_hover, alpha);
            frame.rounded_outline_alpha(card, 8.0, 1.0, theme::palette().accent, alpha);
        }
        let text = tabs.text.iter().find(|t| t.index == i);
        let snapshot = text.map(|t| &t.snapshot);
        let kind = snapshot.map_or(active_kind, |s| s.kind);
        let path = snapshot.and_then(|s| s.path.as_deref()).map(Path::new);
        let color = if kind == TabKind::Folder {
            theme::palette().tab_folder_icon.rgb
        } else {
            theme::palette().accent.rgb
        };
        if let Some(g) = &tabs.glyphs {
            let k = match kind {
                TabKind::Folder => 0,
                TabKind::Home => 1,
                TabKind::Bin => 2,
                TabKind::Disk => 3,
            };
            let icon = [r[0] + 12.0, r[1] + dy, r[0] + 32.0, r[3] + dy];
            let size = appearance_assets::chrome_font(14.0);
            let draw_chosen_icon = || {
                let square = folder_icons::centered(icon, size);
                folder_icons::draw(frame, path?, square, color, alpha)
            };
            let drawn = kind == TabKind::Folder
                && (draw_chosen_icon().is_some()
                    || appearance_assets::folder_icon(frame, size, icon, color, alpha));
            if !drawn {
                frame.text_layout(&g.kinds[k], icon, color, alpha);
            }
            if active || hot {
                let mut close = l.closes[i];
                close[0] += dx;
                close[2] += dx;
                close[1] += dy;
                close[3] += dy;
                if tabs.hover == Some(StripHit::Close(i)) && tabs.press == Some(StripHit::Close(i))
                {
                    frame.rounded_fill(close, BUTTON_RADIUS, theme::palette().bg_active);
                } else {
                    // A15: hover overlay fade (150 ms), instant when animations are off.
                    let fade = tabs.fade.alpha(StripHit::Close(i), crate::anim::now_ms());
                    if fade > 0.0 {
                        frame.rounded_fill_alpha(
                            close,
                            BUTTON_RADIUS,
                            theme::palette().bg_hover,
                            fade * alpha,
                        );
                    }
                }
                frame.text_layout(
                    &g.close,
                    centered_glyph(close, g.close.bounds()),
                    if tabs.hover == Some(StripHit::Close(i))
                        || tabs.press == Some(StripHit::Close(i))
                    {
                        theme::palette().text_primary.rgb
                    } else {
                        theme::palette().text_secondary.rgb
                    },
                    alpha,
                );
            }
        } else {
            // Tiny first-frame icon, no font work. Replaced with the glyph
            // once the same deferred TextEngine used by navigation is ready.
            frame.outline([r[0] + 12.0, r[1] + 10.0, r[0] + 24.0, r[1] + 22.0], color);
        }
        {
            if let Some(t) = tabs.text.iter().find(|t| t.index == i) {
                let mut x = r[0] + 32.0;
                if let Some(marker) = t.marker {
                    let layout = tabs.glyphs.as_ref().and_then(|g| match marker {
                        TabMarker::Classic => Some(&g.split),
                        TabMarker::Multi => g.multi.as_ref(),
                    });
                    if let Some(layout) = layout {
                        frame.text_layout(
                            layout,
                            [x - 4.0, r[1] + dy, x + 12.0, r[3] + dy],
                            theme::palette().text_primary.rgb,
                            alpha * 0.8,
                        );
                    }
                    x += 16.0;
                }
                frame.text_layout(
                    &t.name,
                    [x, r[1] + dy, r[2] - 30.0, r[3] + dy],
                    theme::palette().text_primary.rgb,
                    alpha,
                );
            }
        }
    }
    frame.unclip();
    let l_new = if l.max_scroll > 0.0 {
        l.new
    } else {
        let dx = ghost.map_or(0.0, |g| g.width);
        [l.new[0] + dx, l.new[1], l.new[2] + dx, l.new[3]]
    };
    if tabs.press == Some(StripHit::New) {
        frame.rounded_fill(l_new, BUTTON_RADIUS, theme::palette().bg_active);
    } else {
        let fade = tabs.fade.alpha(StripHit::New, crate::anim::now_ms());
        if fade > 0.0 {
            frame.rounded_fill_alpha(l_new, BUTTON_RADIUS, theme::palette().bg_hover, fade);
        }
    }
    let new_ink = if tabs.hover == Some(StripHit::New) || tabs.press == Some(StripHit::New) {
        theme::palette().text_primary.rgb
    } else {
        theme::palette().text_secondary.rgb
    };
    if let Some(g) = &tabs.glyphs {
        frame.text_layout(&g.new, centered_glyph(l_new, g.new.bounds()), new_ink, 1.0);
    } else {
        let cx = (l_new[0] + l_new[2]) / 2.0;
        let cy = (l_new[1] + l_new[3]) / 2.0;
        frame.line([cx - 5.0, cy], [cx + 5.0, cy], new_ink);
        frame.line([cx, cy - 5.0], [cx, cy + 5.0], new_ink);
    }
}
pub(super) fn draw_tab_tooltip(frame: &Frame<'_>, tabs: &tabs::Controller, right: f32) {
    let Some(text) = &tabs.tooltip else {
        return;
    };
    let index = tabs.hover.and_then(StripHit::index);
    let left = tabs.layout.viewport[0];
    let x = index
        .and_then(|i| tabs.layout.tabs.get(i))
        .map_or(left, |r| r[0].max(left));

    let width = (text.width() + 16.0).min(right - left);
    if width <= 0.0 {
        return;
    }
    let x = x.min(right - width);
    let rect = [x, 46.0, x + width, 74.0];
    frame.rounded_fill(
        rect,
        theme::metrics::POPUP_RADIUS,
        theme::palette().content.rgb,
    );
    frame.rounded_outline(
        rect,
        theme::metrics::POPUP_RADIUS,
        1.,
        theme::palette().border_subtle,
    );
    frame.text_layout(
        text,
        [x + 8.0, 46.0, x + width - 8.0, 74.0],
        theme::palette().text_primary.rgb,
        1.0,
    );
}

impl App {
    fn strip_point(&self, p: POINT) -> [f32; 2] {
        let scale = self.g.dpi().max(96.0) / 96.0;
        [p.x as f32 / scale, p.y as f32 / scale]
    }
    fn strip_hit(&self, p: POINT) -> Option<StripHit> {
        let [x, y] = self.strip_point(p);
        self.tabs.layout.hit(x, y)
    }
    pub(super) fn strip_blocked(&self) -> bool {
        self.in_size_move || self.closing || self.chrome_blocked(self.win.active())
    }
    pub(super) fn chrome_blocked(&self, pane: &crate::pane::PaneState) -> bool {
        self.win.services.edit.dialog_open
            || pane.bin.dialog_open
            || self.win.services.ops.dialog.is_some()
            || self.win.services.ops.batch.is_some()
            || self.icon_picker.is_some()
    }
    pub(super) fn strip_hover(&mut self, hit: Option<StripHit>) {
        if self.tabs.hover != hit {
            self.tabs.hover = hit;
            self.tabs.fade.set(
                hit.filter(|h| matches!(h, StripHit::Close(_) | StripHit::New)),
                crate::anim::now_ms(),
                crate::anim::enabled(),
            );
            self.tabs.tooltip = None;
            self.on_pane(self.win.panes.active_id(), |p, ctx| p.hide_tooltip(ctx));
            if hit.is_some() {
                platform::set_timer(self.hwnd, TIMER_TOOLTIP, 600);
            }
            changed(self, true);
        }
    }
    pub(super) fn strip_tooltip_tick(&mut self) -> bool {
        let Some(hit) = self.tabs.hover else {
            return false;
        };
        platform::kill_timer(self.hwnd, TIMER_TOOLTIP);
        if self.tabs.dragging {
            return true;
        }
        let header = hit
            .index()
            .and_then(|i| self.tab_snapshot_at(i))
            .map(|tab| tab.header)
            .unwrap_or_else(|| {
                let text = browse::strings().new_tab();
                hub::bindings()
                    .first_text("span.tab.new")
                    .map_or_else(|| text.to_owned(), |key| format!("{text} ({key})"))
            });
        if let Some(engine) = &self.text {
            self.tabs.tooltip = engine
                .layout(
                    &header.encode_utf16().collect::<Vec<_>>(),
                    700.0,
                    28.0,
                    TextStyle::Secondary,
                    false,
                )
                .ok();
            changed(self, true);
        }
        true
    }
}

/// Intercept caption-client input before it reaches a pane.
pub(super) fn message(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    if msg == WM_TAB_SYNC {
        tabs::sync();
        return Some(LRESULT(0));
    }
    if msg == WM_TAB_VALIDATE {
        with_app(|a| {
            if a.win.panes.active_id().wparam() == wp.0 {
                a.with_pane(|p, ctx| p.revalidate_tab(ctx));
            }
        });
        return Some(LRESULT(0));
    }
    if msg == WM_TIMER && wp.0 == TIMER_TAB_HOVER {
        with_app(|a| {
            platform::kill_timer(a.hwnd, TIMER_TAB_HOVER);
            if let Some(index) = a.tabs.hover_switch.fire(a.win.panes.active_tab) {
                a.switch_tab(index, false);
            }
        });
        return Some(LRESULT(0));
    }
    if msg == WM_TIMER
        && wp.0 == TIMER_TOOLTIP
        && with_app(App::strip_tooltip_tick).unwrap_or(false)
    {
        return Some(LRESULT(0));
    }
    if !matches!(
        msg,
        WM_MOUSEMOVE
            | WM_MOUSELEAVE
            | WM_LBUTTONDOWN
            | WM_LBUTTONDBLCLK
            | WM_LBUTTONUP
            | WM_MBUTTONDOWN
            | WM_MBUTTONUP
            | WM_RBUTTONUP
            | WM_CAPTURECHANGED
            | WM_MOUSEWHEEL
            | WM_MOUSEHWHEEL
    ) {
        return None;
    }
    let mut point = screen_point(lp);
    if matches!(msg, WM_MOUSEWHEEL | WM_MOUSEHWHEEL) {
        // SAFETY: wheel lParam is a screen point, converted for this live HWND.
        unsafe {
            let _ = ScreenToClient(hwnd, &mut point);
        }
    }
    if msg == WM_RBUTTONUP {
        let menu = with_app(|a| {
            if a.strip_blocked() || a.split_dragging() {
                None
            } else {
                a.strip_hit(point).and_then(StripHit::index).and_then(|i| {
                    a.win
                        .panes
                        .tabs
                        .get(i)
                        .map(|t| (t.id, i, a.win.panes.tabs.len()))
                })
            }
        })
        .flatten();
        if let Some((id, index, count)) = menu {
            track_menu(hwnd, point, id, index, count);
            return Some(LRESULT(0));
        }
        return None;
    }
    // Rename native text is mirrored before a tab action, outside APP.
    if (msg == WM_LBUTTONDOWN && with_app(|a| a.strip_hit(point).is_some()).unwrap_or(false))
        || (msg == WM_MBUTTONDOWN
            && with_app(|a| {
                a.ui.is_floating()
                    && a.pane_at(point.x, point.y)
                        .is_some_and(|id| id != a.win.panes.active_id())
            })
            .unwrap_or(false))
    {
        rename::finish(false, false);
    }
    let mut capture = false;
    let mut release = false;
    let mut track = false;
    let handled = with_app(|a| {
        if a.strip_blocked() || a.split_dragging() {
            return false;
        }
        let p = a.strip_point(point);
        let hit = a.strip_hit(point);
        match msg {
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                if !contains(a.tabs.layout.viewport, p[0], p[1]) {
                    return false;
                }
                let delta = ((wp.0 >> 16) as u16) as i16 as f32 / 120.0 * 60.0;
                a.tabs.scroll += if msg == WM_MOUSEHWHEEL { delta } else { -delta };
                a.layout_tabs(false);
                a.tabs.tooltip = None;
                changed(a, true);
                true
            }
            WM_MOUSEMOVE => {
                // M5.4 drag controller: reorder / tear-off / window move. A
                // simulated (Dev hook) drag ignores real pointer input.
                if let Some(simulated) = a.tabs.drag.drag.as_ref().map(|d| d.simulated) {
                    if !simulated {
                        a.drag_motion(p, super::tear::message_screen());
                        return true;
                    }
                }
                let was = a.tabs.hover.is_some();
                if hit.is_some() && !was {
                    a.clear_bar_hover();
                    a.on_pane(a.win.panes.active_id(), |p, ctx| p.mouse_leave(ctx));
                }
                a.strip_hover(hit);
                if hit.is_some() {
                    track = true;
                }
                hit.is_some()
            }
            WM_MOUSELEAVE => {
                let was = a.tabs.hover.is_some();
                a.strip_hover(None);
                was
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                let Some(hit) = hit else {
                    return false;
                };
                if a.tabs.drag.drag.is_some() {
                    return true;
                }
                a.tabs.press = Some(hit);
                a.tabs.press_at = p;
                if let StripHit::Tab(i) = hit {
                    a.tab_request(TabRequest::Activate(i));
                    // Captures through the drag effects (run below).
                    a.drag_press(i, p, super::tear::message_screen(), false);
                } else {
                    capture = true;
                }
                changed(a, true);
                true
            }
            WM_LBUTTONUP => {
                if let Some(simulated) = a.tabs.drag.drag.as_ref().map(|d| d.simulated) {
                    if !simulated {
                        a.drag_release(super::tear::message_screen());
                    }
                    return true;
                }
                let Some(pressed) = a.tabs.press.take() else {
                    return false;
                };
                if !a.tabs.dragging && hit == Some(pressed) {
                    match pressed {
                        StripHit::Close(i) => a.close_tab(i),
                        StripHit::New => a.tab_request(TabRequest::NewHome),
                        _ => {}
                    }
                }
                a.tabs.dragging = false;
                a.layout_tabs(true);
                release = true;
                changed(a, true);
                true
            }
            WM_CAPTURECHANGED => {
                if a.tabs.drag.drag.as_ref().is_some_and(|d| !d.simulated) {
                    a.drag_capture_lost();
                    return true;
                }
                let was = a.tabs.press.take().is_some() || a.tabs.dragging;
                a.tabs.dragging = false;
                a.tabs.middle = None;
                a.tabs.item_middle = None;
                if was {
                    a.layout_tabs(true);
                    changed(a, true);
                }
                was
            }
            WM_MBUTTONDOWN => {
                a.tabs.middle = hit;
                a.tabs.item_middle = if hit.is_none() {
                    if a.ui.is_floating() {
                        a.press_activates(point);
                    }
                    a.with_pane(|pane, ctx| {
                        pane.hide_tooltip(ctx);
                        pane.s.home.cancel_recent();
                        pane.middle_target(ctx, [point.x as f32, point.y as f32])
                    })
                } else {
                    None
                };
                capture = hit.is_some() || a.tabs.item_middle.is_some();
                capture
            }
            WM_MBUTTONUP => {
                release = true;
                if let Some(pressed) = a.tabs.middle.take() {
                    if pressed.index() == hit.and_then(StripHit::index)
                        && a.win.panes.tabs.len() > 1
                    {
                        if let Some(i) = pressed.index() {
                            a.close_tab(i);
                        }
                    }
                    return true;
                }
                if let Some(pressed) = a.tabs.item_middle.take() {
                    use crate::pane::tabs::MiddleTarget;
                    let target = a
                        .with_pane(|p, ctx| p.middle_target(ctx, [point.x as f32, point.y as f32]));
                    if target.as_ref() == Some(&pressed) {
                        a.with_pane(|p, _| match pressed {
                            MiddleTarget::Recent(path, _) => p.check_home_folder(path, true, true),
                            MiddleTarget::Path(path) => p.open_path_tab(path),
                        });
                    }
                    return true;
                }
                false
            }
            _ => false,
        }
    })
    .unwrap_or(false);
    // SAFETY: capture/tracking can re-enter; APP was released above.
    unsafe {
        if capture {
            let _ = SetCapture(hwnd);
        }
        if release && GetCapture() == hwnd {
            let _ = ReleaseCapture();
        }
        if track {
            let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            });
        }
    }
    super::tear::run_effects();
    handled.then_some(LRESULT(0))
}

pub(super) fn keyboard_menu(id: u32, point: POINT) {
    let state = with_app(|a| {
        a.win
            .panes
            .tabs
            .iter()
            .position(|t| t.id.0 == id)
            .map(|index| (a.hwnd, index, a.win.panes.tabs.len()))
    })
    .flatten();
    if let Some((hwnd, index, count)) = state {
        track_menu(hwnd, point, crate::workspace::TabId(id), index, count);
    }
}
fn track_menu(hwnd: HWND, point: POINT, id: crate::workspace::TabId, index: usize, count: usize) {
    let labels = browse::strings().tab_menu();
    let keys = crate::pane::context_menu::access_keys(
        labels
            .iter()
            .zip(['C', 'O', 'R', 'M', 'D', 'S'])
            .map(|(s, k)| (*s, Some(k))),
    );
    let labels: Vec<_> = labels
        .iter()
        .zip(keys)
        .map(|(s, k)| crate::pane::context_menu::menu_text(s, k, None, browse::strings().lang()))
        .collect();
    // SAFETY: own HMENU, NUL-terminated labels copied by AppendMenuW. The native
    // modal loop runs with no APP borrow and the menu is destroyed on every path.
    let command = unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };
        for (i, label) in labels.iter().enumerate() {
            if i == 3 || i == 5 {
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            }
            let enabled = match i {
                0 | 1 => count > 1,
                2 => index + 1 < count,
                3 => count > 1,
                _ => true,
            };
            let flags = MF_STRING | if enabled { MF_ENABLED } else { MF_GRAYED };
            let _ = AppendMenuW(menu, flags, i + 1, &HSTRING::from(label));
        }
        let p = platform::client_to_screen(hwnd, [point.x, point.y]);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            p[0],
            p[1],
            0,
            hwnd,
            None,
        )
        .0;
        let _ = DestroyMenu(menu);
        cmd
    };
    if command == 6 {
        super::workspaces::request(hwnd, super::workspaces::Entry::Save);
        return;
    }
    with_app(|a| {
        let Some(index) = a.win.panes.tab_index(id) else {
            return;
        };
        let request = match command {
            1 => Some(TabRequest::Close(Some(id))),
            2 => Some(TabRequest::CloseOthers(index)),
            3 => Some(TabRequest::CloseRight(index)),
            4 => Some(TabRequest::MoveToNewWindow(index)),
            5 => Some(TabRequest::Duplicate(index)),
            _ => None,
        };
        if let Some(r) = request {
            a.tab_request(r);
        }
    });
}
