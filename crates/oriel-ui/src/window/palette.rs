//! Modal command palette overlay (`Ctrl+K`, 09 §7): lazy borderless EDIT (id 108),
//! dynamic catalog on open, Hangul + oriel-search matching, zero startup work.
use super::*;
use crate::{
    command::{
        build_catalog, filter_catalog, ItemKind, OpenTab, PaletteContext, PaletteItem, ScoredItem,
    },
    pane::toast::ToastKind,
    theme::{self, metrics::CARD_RADIUS},
};
use oriel_render::{TextLayout, TextStyle};
use std::{collections::HashMap, time::Instant};
use windows::Win32::UI::{
    Input::KeyboardAndMouse::{VK_DOWN, VK_ESCAPE, VK_RETURN, VK_UP},
    Shell::{DefSubclassProc, RemoveWindowSubclass},
};

pub(crate) const WM_PALETTE: u32 = WM_APP + 75;
const EDIT_ID: usize = 108;
const FONT_DIP: f32 = 14.0;
const CARD_TOP: f32 = 80.0;
const CARD_WIDTH: f32 = 560.0;
const INPUT_HEIGHT: f32 = 42.0;
const SEPARATOR_H: f32 = 1.0;
const ROW_HEIGHT: f32 = 36.0;
const MAX_LIST_HEIGHT: f32 = 420.0;
const EMPTY_LIST_HEIGHT: f32 = 58.0;
const BOTTOM_PAD: f32 = 6.0;

const SYNC: usize = 1;
const CHANGE: usize = 2;
const KEY_ENTER: usize = 13;
const KEY_ESCAPE: usize = 27;
const KEY_UP: usize = 38;
const KEY_DOWN: usize = 40;

#[derive(Default)]
pub(super) struct State {
    open: bool,
    edit: Option<edit::EditHost>,
    catalog: Vec<PaletteItem>,
    results: Vec<ScoredItem>,
    selected: usize,
    hover: Option<usize>,
    pressed: Option<usize>,
    scroll: f32,
    query: String,
    syncing: bool,
    needs_sync: bool,
    sync_posted: bool,
    cue_banner: &'static str,
    last_edit_layout: ([i32; 4], u32),
    text_posted: bool,
    pending_text: Option<(String, Instant)>,
    client: [f32; 2],
    card_rect: [f32; 4],
    input_rect: [f32; 4],
    list_rect: [f32; 4],
    opened_at: Option<(Instant, usize)>,
    query_paint: Option<(Instant, usize, usize)>,
    paint: PaintCache,
    #[cfg(not(feature = "release"))]
    pub(super) pending_test: Option<String>,
    #[cfg(not(feature = "release"))]
    last_toast: String,
}

#[derive(Default)]
struct PaintCache {
    dpi_bits: u32,
    width_bits: u32,
    empty_key: String,
    empty: Option<TextLayout>,
    rows: HashMap<usize, RowLayout>,
}

struct RowLayout {
    glyph: TextLayout,
    title: TextLayout,
    category: TextLayout,
    shortcut: Option<TextLayout>,
    cat_w: f32,
    badge_w: f32,
}

impl PaintCache {
    fn clear(&mut self) {
        self.rows.clear();
        self.empty = None;
        self.empty_key.clear();
    }
}

impl State {
    pub(super) fn is_open(&self) -> bool {
        self.open
    }

    pub(super) fn edit_hwnd(&self) -> Option<HWND> {
        self.edit.as_ref().map(|e| e.hwnd)
    }

    fn visible_list_height(&self) -> f32 {
        (self.list_rect[3] - self.list_rect[1]).max(0.0)
    }

    fn max_scroll(&self) -> f32 {
        let total = self.results.len() as f32 * ROW_HEIGHT;
        (total - self.visible_list_height()).max(0.0)
    }

    fn ensure_selected_visible(&mut self) {
        uia::chrome::invalidate_surface(uia::chrome::Surface::Palette);
        let h = self.visible_list_height();
        if self.results.is_empty() || h <= 0.0 {
            self.scroll = 0.0;
            return;
        }
        let top = self.selected as f32 * ROW_HEIGHT;
        let bottom = top + ROW_HEIGHT;
        if top < self.scroll {
            self.scroll = top;
        } else if bottom > self.scroll + h {
            self.scroll = bottom - h;
        }
        self.scroll = self.scroll.clamp(0.0, self.max_scroll());
    }

    fn row_at(&self, x: f32, y: f32) -> Option<usize> {
        if self.results.is_empty() || !contains(self.list_rect, x, y) {
            return None;
        }
        let rel = y - self.list_rect[1] + self.scroll;
        if rel < 0.0 {
            return None;
        }
        let idx = (rel / ROW_HEIGHT) as usize;
        (idx < self.results.len()).then_some(idx)
    }

    fn scroll_thumb(&self) -> Option<[f32; 4]> {
        let max = self.max_scroll();
        if max <= 0.0 {
            return None;
        }
        let [_, t, r, b] = self.list_rect;
        let h = b - t;
        let len = (h * h / (h + max)).max(18.0).min(h);
        let y = t + self.scroll / max * (h - len);
        Some([r - 6.0, y + 2.0, r - 2.0, (y + len - 2.0).max(y + 10.0)])
    }

    pub(super) fn draw(&self, frame: &Frame<'_>, [w, h]: [f32; 2]) {
        if !self.open {
            return;
        }
        frame.fill([0., 0., w, h], theme::palette().scrim_modal);
        if theme::marquee_highlight().is_none() {
            frame.soft_shadow(
                self.card_rect,
                CARD_RADIUS,
                24.0,
                theme::palette().soft_shadow_opacity,
            );
        }
        frame.rounded_fill(self.card_rect, CARD_RADIUS, theme::palette().content.rgb);
        frame.rounded_outline(
            self.card_rect,
            CARD_RADIUS,
            1.0,
            theme::palette().border_subtle,
        );

        let sep_y = self.card_rect[1] + INPUT_HEIGHT;
        frame.fill(
            [
                self.card_rect[0] + 1.0,
                sep_y,
                self.card_rect[2] - 1.0,
                sep_y + SEPARATOR_H,
            ],
            theme::palette().border_subtle,
        );

        let clip = [
            self.list_rect[0] + 1.0,
            self.list_rect[1],
            self.list_rect[2] - 1.0,
            self.list_rect[3],
        ];
        frame.clip(clip);
        if self.results.is_empty() {
            if let Some(empty) = &self.paint.empty {
                frame.text_layout(empty, clip, theme::palette().text_tertiary.rgb, 1.0);
            }
            frame.unclip();
            return;
        }

        let card_l = self.card_rect[0];
        let card_r = self.card_rect[2];
        for (row_idx, hit) in self.results.iter().enumerate() {
            let y = self.list_rect[1] + row_idx as f32 * ROW_HEIGHT - self.scroll;
            if y + ROW_HEIGHT <= self.list_rect[1] || y >= self.list_rect[3] {
                continue;
            }
            let selected = row_idx == self.selected;
            let hot = self.hover == Some(row_idx);
            let row_ink = theme::palette().row_text(selected, hot).rgb;
            if selected || hot {
                frame.rounded_fill(
                    [card_l + 6.0, y + 1.0, card_r - 6.0, y + ROW_HEIGHT - 1.0],
                    6.0,
                    if selected {
                        theme::palette().list_selected
                    } else {
                        theme::palette().bg_hover
                    },
                );
            }
            let Some(item) = self.catalog.get(hit.index) else {
                continue;
            };
            let Some(layout) = self.paint.rows.get(&row_idx) else {
                continue;
            };
            let alpha = theme::palette().disabled_opacity(item.is_enabled, 0.4);
            let row_ink = theme::palette()
                .disabled_ink(theme::PaintColor::opaque(row_ink), item.is_enabled)
                .rgb;
            frame.text_layout(
                &layout.glyph,
                [card_l + 12.0, y, card_l + 28.0, y + ROW_HEIGHT],
                if theme::palette().is_high_contrast {
                    row_ink
                } else {
                    theme::palette().text_secondary.rgb
                },
                alpha,
            );
            let mut right_cursor = card_r - 12.0;
            if let Some(shortcut) = &layout.shortcut {
                let badge_h = 20.0;
                let badge_y = y + (ROW_HEIGHT - badge_h) * 0.5;
                let badge_rect = [
                    right_cursor - layout.badge_w,
                    badge_y,
                    right_cursor,
                    badge_y + badge_h,
                ];
                frame.rounded_fill_alpha(badge_rect, 4.0, theme::palette().zebra.rgb, alpha);
                frame.text_layout(
                    shortcut,
                    [
                        badge_rect[0] + 6.0,
                        badge_rect[1],
                        badge_rect[2] - 6.0,
                        badge_rect[3],
                    ],
                    theme::palette()
                        .disabled_ink(theme::palette().text_secondary, item.is_enabled)
                        .rgb,
                    alpha,
                );
                right_cursor = badge_rect[0] - 10.0;
            }
            let cat_left = (right_cursor - layout.cat_w).max(card_l + 38.0);
            frame.text_layout(
                &layout.category,
                [cat_left, y, right_cursor, y + ROW_HEIGHT],
                if theme::palette().is_high_contrast {
                    row_ink
                } else {
                    theme::palette().text_tertiary.rgb
                },
                if theme::palette().is_high_contrast {
                    alpha
                } else {
                    alpha * 0.7
                },
            );
            let title_right = (cat_left - 10.0).max(card_l + 48.0);
            frame.text_layout(
                &layout.title,
                [card_l + 38.0, y, title_right, y + ROW_HEIGHT],
                row_ink,
                alpha,
            );
        }
        if let Some(thumb) = self.scroll_thumb() {
            frame.rounded_fill_alpha(thumb, 2.0, theme::palette().text_tertiary.rgb, 0.6);
        }
        frame.unclip();
    }

    pub(super) fn painted(&mut self, diag: &SharedDiagnostics, hwnd: HWND) {
        if !self.open {
            return;
        }
        if let Some((started, items)) = self.opened_at.take() {
            record(
                diag,
                "palette_open",
                &[
                    (
                        "ms",
                        &format!("{:.3}", started.elapsed().as_secs_f64() * 1000.0),
                    ),
                    ("items", &items.to_string()),
                ],
            );
        }
        if let Some((started, query_len, hits)) = self.query_paint.take() {
            record(
                diag,
                "palette_query",
                &[
                    (
                        "ms",
                        &format!("{:.3}", started.elapsed().as_secs_f64() * 1000.0),
                    ),
                    ("query_len", &query_len.to_string()),
                    ("hits", &hits.to_string()),
                ],
            );
        }
        if std::mem::take(&mut self.needs_sync) && !self.sync_posted {
            self.sync_posted = true;
            let _ = platform::post_with(hwnd, WM_PALETTE, SYNC);
        }
    }
}

fn contains([l, t, r, b]: [f32; 4], x: f32, y: f32) -> bool {
    x >= l && x < r && y >= t && y < b
}

impl App {
    pub(super) fn select_palette_element(&mut self, index: usize) {
        if index > 0 && index <= self.palette.results.len() {
            self.palette.selected = index - 1;
            self.palette.ensure_selected_visible();
            uia::chrome::invalidate_surface(uia::chrome::Surface::Palette);
            changed(self, true);
        }
    }
    pub(super) fn palette_elements(&self) -> Vec<uia::chrome::ElementInfo> {
        use uia::chrome::{ElementInfo, Surface};
        use windows::Win32::UI::Accessibility::*;
        if !self.palette.open {
            return Vec::new();
        }
        let name = self
            .win
            .active()
            .model
            .strings
            .t(oriel_core::catalogue::Key::Uia_Palette);
        let mut out = vec![ElementInfo::new(
            Surface::Palette,
            0,
            0,
            UIA_WindowControlTypeId,
            name,
            self.palette.card_rect,
        )];
        let mut list = ElementInfo::new(
            Surface::Palette,
            0,
            1,
            UIA_ListControlTypeId,
            name,
            self.palette.list_rect,
        )
        .parent(Surface::Palette, 0, 0);
        list.selection = true;
        list.selection_required = !self.palette.results.is_empty();
        out.push(list);
        for (i, hit) in self.palette.results.iter().enumerate() {
            let Some(item) = self.palette.catalog.get(hit.index) else {
                continue;
            };
            let [l, t, r, b] = self.palette.list_rect;
            let top = t + i as f32 * ROW_HEIGHT - self.palette.scroll;
            if top + ROW_HEIGHT <= t || top >= b {
                continue;
            }
            let mut e = ElementInfo::new(
                Surface::Palette,
                i as u32 + 1,
                0,
                UIA_ListItemControlTypeId,
                item.title.clone(),
                [l, top.max(t), r, (top + ROW_HEIGHT).min(b)],
            )
            .parent(Surface::Palette, 0, 1);
            e.help = item.category.clone();
            e.set_generation(uia::chrome::path_identity(std::path::Path::new(
                if item.command_id.is_empty() {
                    &item.title
                } else {
                    &item.command_id
                },
            )));
            e.accel = item.shortcut.clone();
            e.enabled = item.is_enabled;
            e.selected = Some(i == self.palette.selected);
            e.focusable = true;
            e.focused = i == self.palette.selected;
            e.invoke = true;
            out.push(e);
        }
        out
    }
    pub(super) fn relocalize_palette(&mut self) {
        if !self.palette.open {
            return;
        }
        let tabs = (0..self.win.panes.tabs.len())
            .map(|index| OpenTab {
                index,
                title: self
                    .tab_snapshot_at(index)
                    .map(|t| t.header)
                    .unwrap_or_default(),
            })
            .collect::<Vec<_>>();
        self.palette.catalog = build_catalog(
            self.win.active().model.strings,
            &hub::bindings(),
            &self.effective_palette_settings(),
            &tabs,
        );
        self.apply_palette_query(self.palette.query.clone(), Instant::now());
        self.palette.needs_sync = true;
        self.schedule_palette_sync();
    }
    fn palette_context(&mut self) -> PaletteContext {
        let effective = self.effective_palette_settings();
        self.palette_context_with(&effective)
    }

    fn palette_context_with(&mut self, effective: &Settings) -> PaletteContext {
        let (folder_view, writable_folder, is_category, is_recycle_bin, recycle_selected) = {
            let pane = self.win.active();
            let is_category = pane.location == crate::pane::special::Location::Folder
                && !pane.log_page.open
                && !pane.search.active()
                && pane
                    .navigation
                    .current
                    .to_str()
                    .and_then(oriel_core::tags::parse_label_uri)
                    .is_some();
            let folder_view = pane.location == crate::pane::special::Location::Folder
                && !pane.log_page.open
                && self.tool.is_none()
                && pane.views.mode.is_folder_view();
            let writable_folder = folder_view
                && !is_category
                && !pane.search.active()
                && pane.model.listing.is_some();
            let is_recycle_bin =
                pane.location == crate::pane::special::Location::RecycleBin && !pane.log_page.open;
            let recycle_selected = pane.recycle.selection.selected.len();
            (
                folder_view,
                writable_folder,
                is_category,
                is_recycle_bin,
                recycle_selected,
            )
        };
        let selected = folder_view
            .then(|| self.win.active_pane().toolbar_target())
            .flatten();
        let selected_count = if folder_view {
            selected.as_ref().map_or(0, |t| t.items.len())
        } else if is_recycle_bin {
            recycle_selected
        } else {
            0
        };
        let shelf_writable = self.win.active_pane().shelf_destination().is_some();
        let split_active = !matches!(
            self.win.panes.active_tab().workspace,
            crate::workspace::Workspace::Single(_)
        );
        PaletteContext {
            compress: selected.as_ref().is_some_and(|t| {
                !t.items.is_empty()
                    && t.items
                        .iter()
                        .all(|i| oriel_fs::archive::local_item(&i.path))
            }),
            extract: selected.as_ref().is_some_and(|t| t.all_archives()),
            folder_view,
            writable_folder,
            is_category,
            is_recycle_bin,
            selected_count,
            quick_look_enabled: effective.bool_value("EnableQuickLook").unwrap_or(true),
            split_active,
            shelf_enabled: effective.shelf_enabled(),
            shelf_writable,
            shelf_has_items: !self.shelf.is_empty(),
        }
    }

    fn effective_palette_settings(&self) -> Settings {
        let mut effective = self.settings.clone();
        self.store.refresh_merge_keys(
            &mut effective,
            &[
                oriel_core::settings::KEY_SHELF_ENABLED,
                oriel_core::settings::KEY_SHELF_SAVE_ENABLED,
            ],
        );
        effective
    }

    fn open_palette(&mut self) {
        uia::chrome::clear_focus();
        uia::chrome::invalidate_surface(uia::chrome::Surface::Palette);
        if self.palette.open
            || !self.first_frame
            || self.tool.is_some()
            || self.strip_blocked()
            || workspaces::modal_open()
        {
            return;
        }
        let started = Instant::now();
        let strings = self.win.active().model.strings;
        let bindings = hub::bindings();
        let settings = self.effective_palette_settings();
        let open_tabs: Vec<OpenTab> = (0..self.win.panes.tabs.len())
            .map(|index| OpenTab {
                index,
                title: self
                    .tab_snapshot_at(index)
                    .map(|t| t.header)
                    .unwrap_or_default(),
            })
            .collect();

        let catalog = build_catalog(strings, &bindings, &settings, &open_tabs);
        let ctx = self.palette_context_with(&settings);
        let recents = self.store.recent_command_ids();

        self.palette.open = true;
        self.palette.catalog = catalog;
        self.palette.query.clear();
        self.palette.hover = None;
        self.palette.pressed = None;
        self.palette.scroll = 0.0;
        self.palette.selected = 0;
        self.palette.needs_sync = true;
        self.palette.paint.clear();
        self.palette.results = filter_catalog(&mut self.palette.catalog, &ctx, &recents, "");
        self.palette.opened_at = Some((started, self.palette.results.len()));
        self.palette.query_paint = None;

        // Release focus from address/search/filter editors so no background caret remains lit.
        self.search.release_focus();
        self.hide_search_tooltip();
        self.win.active_mut().filter_bar.focus = None;
        if self.ui.input.focused == Some(self.ui.path) {
            self.ui
                .input
                .focus(&self.ui.tree, Some(self.ui.content), false);
        }

        self.update_palette_geometry();
        changed(self, true);
    }

    fn update_palette_geometry(&mut self) {
        uia::chrome::invalidate();
        let dpi = self.g.dpi().max(96.0);
        let scale = dpi / 96.0;
        let client = [
            self.geometry.width as f32 / scale,
            self.geometry.height as f32 / scale,
        ];
        self.palette.client = client;
        let card_w = CARD_WIDTH.min((client[0] - 32.0).max(240.0));
        let card_l = ((client[0] - card_w) * 0.5).max(8.0);
        let card_t = CARD_TOP.min((client[1] - 120.0).max(12.0));
        let avail_h = (client[1] - card_t - 16.0).max(80.0);
        let raw_list_h = if self.palette.results.is_empty() {
            EMPTY_LIST_HEIGHT
        } else {
            (self.palette.results.len() as f32 * ROW_HEIGHT).min(MAX_LIST_HEIGHT)
        };
        let list_h = raw_list_h.min((avail_h - INPUT_HEIGHT - SEPARATOR_H - BOTTOM_PAD).max(40.0));
        let card_h = INPUT_HEIGHT + SEPARATOR_H + list_h + BOTTOM_PAD;
        self.palette.card_rect = [card_l, card_t, card_l + card_w, card_t + card_h];
        self.palette.input_rect = [
            card_l + 12.0,
            card_t + 10.0,
            card_l + card_w - 12.0,
            card_t + INPUT_HEIGHT - 10.0,
        ];
        self.palette.list_rect = [
            card_l,
            card_t + INPUT_HEIGHT + SEPARATOR_H,
            card_l + card_w,
            card_t + INPUT_HEIGHT + SEPARATOR_H + list_h,
        ];
        self.palette.ensure_selected_visible();
    }

    fn schedule_palette_sync(&mut self) {
        if !self.palette.sync_posted {
            self.palette.sync_posted = true;
            let _ = platform::post_with(self.hwnd, WM_PALETTE, SYNC);
        }
    }

    fn apply_palette_query(&mut self, query: String, started: Instant) {
        if !self.palette.open {
            return;
        }
        self.palette.query = query;
        self.palette.hover = None;
        self.palette.pressed = None;
        self.palette.scroll = 0.0;
        self.palette.selected = 0;
        self.palette.paint.clear();
        let ctx = self.palette_context();
        let recents = self.store.recent_command_ids();
        self.palette.results = filter_catalog(
            &mut self.palette.catalog,
            &ctx,
            &recents,
            &self.palette.query,
        );
        self.palette.query_paint = Some((
            started,
            self.palette.query.chars().count(),
            self.palette.results.len(),
        ));
        self.update_palette_geometry();
        changed(self, true);
    }

    pub(super) fn prepare_palette(&mut self) {
        if !self.palette.open {
            return;
        }
        let prev_input = self.palette.input_rect;
        self.update_palette_geometry();
        if self.palette.input_rect != prev_input {
            self.schedule_palette_sync();
        }
        let Some(engine) = &self.text else {
            return;
        };
        let dpi_u32 = self.g.dpi() as u32;
        let width_bits = (self.palette.card_rect[2] - self.palette.card_rect[0]).to_bits();
        if self.palette.paint.dpi_bits != dpi_u32 || self.palette.paint.width_bits != width_bits {
            self.palette.paint.clear();
            self.palette.paint.dpi_bits = dpi_u32;
            self.palette.paint.width_bits = width_bits;
        }
        let strings = self.win.active().model.strings;
        if self.palette.results.is_empty() {
            let msg = strings.palette_no_results();
            if self.palette.paint.empty_key != msg || self.palette.paint.empty.is_none() {
                if let Ok(layout) = engine.layout_sized(
                    &msg.encode_utf16().collect::<Vec<_>>(),
                    (self.palette.card_rect[2] - self.palette.card_rect[0] - 24.0).max(40.0),
                    EMPTY_LIST_HEIGHT,
                    TextStyle::Secondary,
                    false,
                    Some(13.0),
                ) {
                    let _ = layout.center();
                    self.palette.paint.empty = Some(layout);
                    self.palette.paint.empty_key = msg.to_owned();
                }
            }
            return;
        }
        let visible_h = self.palette.visible_list_height();
        let first = (self.palette.scroll / ROW_HEIGHT).floor().max(0.0) as usize;
        let count = (visible_h / ROW_HEIGHT).ceil().max(1.0) as usize + 2;
        let end = (first + count).min(self.palette.results.len());
        let card_w = self.palette.card_rect[2] - self.palette.card_rect[0];
        for row_idx in first..end {
            if self.palette.paint.rows.contains_key(&row_idx) {
                continue;
            }
            let Some(item) = self
                .palette
                .results
                .get(row_idx)
                .and_then(|hit| self.palette.catalog.get(hit.index))
            else {
                continue;
            };
            let Ok(glyph) = engine.layout_sized(
                &[item.icon_glyph],
                16.0,
                ROW_HEIGHT,
                TextStyle::Icon,
                false,
                Some(14.0),
            ) else {
                continue;
            };
            let mut right_used = 12.0_f32;
            let (shortcut, badge_w) = if item.shortcut.is_empty() {
                (None, 0.0)
            } else {
                let wide: Vec<u16> = item.shortcut.encode_utf16().collect();
                match engine.layout_sized(
                    &wide,
                    160.0,
                    20.0,
                    TextStyle::Secondary,
                    false,
                    Some(11.0),
                ) {
                    Ok(mut layout) => {
                        let _ = layout.style_span(0..wide.len(), false, false, false, true, false);
                        let _ = layout.untrimmed(0.0);
                        let badge_w = (layout.width().ceil() + 12.0).max(24.0);
                        let text_w = (badge_w - 12.0).max(1.0);
                        let _ = layout.set_box(text_w, 20.0);
                        let _ = layout.center();
                        right_used += badge_w + 10.0;
                        (Some(layout), badge_w)
                    }
                    Err(_) => (None, 0.0),
                }
            };
            let category = match engine.layout_sized(
                &item.category.encode_utf16().collect::<Vec<_>>(),
                140.0,
                ROW_HEIGHT,
                TextStyle::Secondary,
                false,
                Some(11.0),
            ) {
                Ok(mut layout) => {
                    let _ = layout.untrimmed(0.0);
                    let w = layout.width().ceil().min(140.0);
                    let _ = layout.set_box(w.max(1.0), ROW_HEIGHT);
                    (layout, w)
                }
                Err(_) => continue,
            };
            right_used += category.1 + 10.0;
            let title_w = (card_w - 38.0 - right_used).max(40.0);
            let Ok(title) = engine.layout_sized(
                &item.title.encode_utf16().collect::<Vec<_>>(),
                title_w,
                ROW_HEIGHT,
                TextStyle::Name,
                false,
                Some(13.0),
            ) else {
                continue;
            };
            self.palette.paint.rows.insert(
                row_idx,
                RowLayout {
                    glyph,
                    title,
                    category: category.0,
                    shortcut,
                    cat_w: category.1,
                    badge_w,
                },
            );
        }
    }
}

pub(super) fn is_open() -> bool {
    with_app(|a| a.palette.is_open()).unwrap_or(false)
}

pub(super) fn toggle() {
    if is_open() {
        close_and_focus_main();
        return;
    }
    with_app(App::open_palette);
}

pub(super) fn close_and_focus_main() -> bool {
    let closed = with_app(|a| {
        if !a.palette.open {
            return None;
        }
        a.palette.open = false;
        a.palette.needs_sync = false;
        a.palette.hover = None;
        a.palette.pressed = None;
        a.palette.pending_text = None;
        a.palette.text_posted = false;
        a.palette.opened_at = None;
        a.palette.query_paint = None;
        a.palette.paint.clear();
        a.palette.catalog.clear();
        uia::chrome::invalidate_surface(uia::chrome::Surface::Palette);
        a.palette.results.clear();
        a.palette.query.clear();
        changed(a, true);
        Some((
            a.hwnd,
            a.palette.edit.as_ref().map(|e| e.hwnd),
            a.win.active().filter_bar.open,
        ))
    })
    .flatten();
    let Some((main, edit_hwnd, filter_open)) = closed else {
        return false;
    };
    if let Some(edit_hwnd) = edit_hwnd {
        edit::cancel_composition(edit_hwnd);
        // SAFETY: UI-owned child EDIT; APP borrow is released before ShowWindow/SetFocus.
        unsafe {
            let _ = SetWindowTextW(edit_hwnd, w!(""));
            let _ = ShowWindow(edit_hwnd, SW_HIDE);
        }
    }
    edit::focus(main, false);
    if filter_open {
        let _ = platform::post(main, filter::WM_FILTER_SYNC);
    }
    with_app(|a| a.schedule_search_sync());
    true
}

pub(super) fn handle_key_code(code: usize) -> bool {
    match code {
        KEY_ESCAPE => {
            close_and_focus_main();
            true
        }
        KEY_UP | KEY_DOWN => {
            with_app(|a| {
                if !a.palette.open || a.palette.results.is_empty() {
                    return;
                }
                let len = a.palette.results.len();
                let next = if code == KEY_UP {
                    a.palette.selected.saturating_sub(1)
                } else {
                    (a.palette.selected + 1).min(len - 1)
                };
                if next != a.palette.selected {
                    uia::chrome::invalidate();
                    a.palette.selected = next;
                    a.palette.ensure_selected_visible();
                    changed(a, true);
                }
            });
            true
        }
        KEY_ENTER => {
            let idx = with_app(|a| {
                (a.palette.open && !a.palette.results.is_empty()).then_some(a.palette.selected)
            })
            .flatten();
            if let Some(idx) = idx {
                execute_row(idx);
            } else {
                close_and_focus_main();
            }
            true
        }
        _ => false,
    }
}

fn execute_row(row_idx: usize) {
    #[derive(Clone)]
    enum ExecTarget {
        Disabled(String, String),
        Tab(usize),
        Command(String),
    }

    let target = with_app(|a| {
        if !a.palette.open {
            return None;
        }
        let hit = a.palette.results.get(row_idx)?;
        let item = a.palette.catalog.get(hit.index)?;
        let exec = if !item.is_enabled {
            let id = if item.command_id.is_empty() {
                format!("tab:{}", item.tab_index.unwrap_or(0))
            } else {
                item.command_id.clone()
            };
            ExecTarget::Disabled(
                id,
                a.win
                    .active()
                    .model
                    .strings
                    .palette_not_available()
                    .to_owned(),
            )
        } else if item.kind == ItemKind::Tab {
            ExecTarget::Tab(item.tab_index?)
        } else {
            ExecTarget::Command(item.command_id.clone())
        };
        let perf_id = match &exec {
            ExecTarget::Disabled(id, _) | ExecTarget::Command(id) => id.clone(),
            ExecTarget::Tab(idx) => format!("tab:{idx}"),
        };
        record(
            &a.diag,
            "palette_exec",
            &[
                ("id", &perf_id),
                (
                    "enabled",
                    if matches!(exec, ExecTarget::Disabled(..)) {
                        "false"
                    } else {
                        "true"
                    },
                ),
            ],
        );
        Some(exec)
    })
    .flatten();

    let Some(target) = target else {
        return;
    };

    close_and_focus_main();

    match target {
        ExecTarget::Disabled(_, msg) => {
            with_app(|a| {
                #[cfg(not(feature = "release"))]
                {
                    a.palette.last_toast = msg.clone();
                }
                a.with_pane(|p, ctx| p.toast(ctx, msg, ToastKind::Info, None));
            });
        }
        ExecTarget::Tab(index) => {
            with_app(|a| a.switch_tab(index, true));
        }
        ExecTarget::Command(id) => {
            if let Some(store) = with_app(|a| a.store.clone()) {
                if store.push_recent_command_id(&id).is_some() {
                    let _ = std::thread::Builder::new()
                        .name("oriel-palette-recent".into())
                        .spawn(move || {
                            if let Err(err) = store.save_recent_command_ids() {
                                hub::hub_event(
                                    "palette_recent_error",
                                    &[("error", &err.to_string())],
                                );
                            }
                        });
                }
            }
            if id != "span.commandPalette.open" {
                let _ = execute_command(&id);
            }
        }
    }
}
pub(super) fn execute_accessible_row(row_idx: usize) {
    execute_row(row_idx.saturating_sub(1));
}

pub(super) fn sync() -> LRESULT {
    let state = with_app(|a| {
        a.palette.sync_posted = false;
        if !a.palette.open || !a.first_frame || a.closing {
            return None;
        }
        let hide_others: Vec<HWND> = [
            a.edit.as_ref().map(|e| e.hwnd),
            a.filter_edit.as_ref().map(|e| e.hwnd),
            a.password.hwnd(),
            a.rename_edit.as_ref().map(|e| e.hwnd),
            a.search.edit_hwnd(),
        ]
        .into_iter()
        .flatten()
        .collect();
        let dpi = a.g.dpi() as u32;
        let placeholder = a.win.active().model.strings.palette_placeholder();
        let need_cue = a.palette.cue_banner != placeholder;
        let scale = dpi.max(96) as f32 / 96.0;
        let rect_arr = a.palette.input_rect.map(|v| (v * scale).round() as i32);
        let need_layout = a.palette.edit.is_none() || a.palette.last_edit_layout != (rect_arr, dpi);
        a.palette.cue_banner = placeholder;
        a.palette.last_edit_layout = (rect_arr, dpi);
        a.palette.syncing = true;
        Some((
            a.hwnd,
            a.palette.edit.take(),
            rect_arr,
            dpi,
            a.palette.query.clone(),
            placeholder,
            need_cue,
            need_layout,
            hide_others,
            a.diag.clone(),
            a.win
                .active()
                .model
                .strings
                .t(oriel_core::catalogue::Key::Uia_Palette)
                .to_owned(),
        ))
    })
    .flatten();

    let Some((
        main,
        mut edit,
        rect_arr,
        dpi,
        query,
        placeholder,
        need_cue,
        need_layout,
        hide_others,
        diag,
        name,
    )) = state
    else {
        return LRESULT(0);
    };

    for hwnd in hide_others {
        // SAFETY: UI-owned child EDITs; APP borrow is released.
        unsafe {
            if IsWindow(hwnd).as_bool() && IsWindowVisible(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        }
    }

    let [l, t, r, b] = rect_arr;
    let rect = Rect {
        left: l,
        top: t,
        right: r,
        bottom: b,
    };
    let created = if edit.is_none() {
        let wide: Vec<u16> = query.encode_utf16().chain(Some(0)).collect();
        match edit::EditHost::create_borderless(main, rect, dpi, &wide, EDIT_ID, subclass, FONT_DIP)
        {
            Ok(host) => {
                edit = Some(host);
                true
            }
            Err(err) => {
                error(&diag, &format!("palette EDIT: {err}"));
                false
            }
        }
    } else {
        false
    };
    if let Some(host) = edit.as_mut() {
        if let Err(err) = host.set_accessible_name(&name) {
            error(&diag, &format!("palette EDIT annotation: {err}"));
        }
        if need_layout && !created {
            if let Err(err) = host.update_sized(rect, dpi, FONT_DIP) {
                error(&diag, &format!("palette EDIT layout: {err}"));
            }
        }
        if created || need_cue {
            edit::set_cue_banner(host.hwnd, placeholder);
        }
        if !created && edit::text(host.hwnd) != query {
            edit::cancel_composition(host.hwnd);
            let wide: Vec<u16> = query.encode_utf16().chain(Some(0)).collect();
            // SAFETY: UI-owned child EDIT; APP borrow is released.
            unsafe {
                let _ = SetWindowTextW(host.hwnd, PCWSTR(wide.as_ptr()));
            }
        }
        // SAFETY: UI-owned child EDIT; APP borrow is released.
        unsafe {
            let _ = ShowWindow(host.hwnd, SW_SHOW);
        }
        edit::focus(host.hwnd, false);
    }

    with_app(|a| {
        a.palette.edit = edit;
        a.palette.syncing = false;
        changed(a, true);
    });
    LRESULT(0)
}

pub(super) fn is_change(wp: WPARAM) -> bool {
    wp.0 & 0xffff == EDIT_ID && (wp.0 >> 16) & 0xffff == 0x300
}

pub(super) fn changed_text() -> LRESULT {
    let started = Instant::now();
    let source = with_app(|a| {
        if !a.palette.open || a.palette.syncing {
            return None;
        }
        Some(a.palette.edit.as_ref()?.hwnd)
    })
    .flatten();
    let Some(hwnd) = source else {
        return LRESULT(0);
    };
    let text = edit::text(hwnd);
    with_app(|a| {
        a.palette.pending_text = Some((text, started));
        if !a.palette.text_posted {
            a.palette.text_posted = true;
            let _ = platform::post_with(a.hwnd, WM_PALETTE, CHANGE);
        }
    });
    LRESULT(0)
}

fn apply_pending_text() {
    let pending = with_app(|a| {
        a.palette.text_posted = false;
        a.palette.pending_text.take()
    })
    .flatten();
    if let Some((text, started)) = pending {
        with_app(|a| {
            if a.palette.query != text {
                a.apply_palette_query(text, started);
            }
        });
    }
}

pub(super) fn message(wp: WPARAM) -> LRESULT {
    match wp.0 {
        SYNC => sync(),
        CHANGE => {
            apply_pending_text();
            LRESULT(0)
        }
        KEY_UP | KEY_DOWN | KEY_ENTER | KEY_ESCAPE => {
            apply_pending_text();
            handle_key_code(wp.0);
            LRESULT(0)
        }
        _ => LRESULT(0),
    }
}

/// Intercepts all client mouse/wheel/context messages while the palette is open.
pub(super) fn pointer(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    // CreateWindowExW dispatches non-client and sizing messages before App
    // exists. Only pointer messages need to consult the window's palette.
    if !matches!(
        msg,
        WM_MOUSEFIRST..=WM_MOUSELAST | WM_MOUSELEAVE | WM_CONTEXTMENU
    ) || !is_open()
    {
        return None;
    }
    let result = match msg {
        WM_MOUSELEAVE => {
            with_app(|a| {
                if a.palette.hover.take().is_some() {
                    changed(a, true);
                }
            });
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let p = screen_point(lp);
            with_app(|a| {
                let scale = a.g.dpi().max(96.0) / 96.0;
                let hover = a.palette.row_at(p.x as f32 / scale, p.y as f32 / scale);
                if a.palette.hover != hover {
                    a.palette.hover = hover;
                    changed(a, true);
                }
            });
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wp.0 >> 16) as u16) as i16;
            with_app(|a| {
                let step = -(delta as f32 / 120.0) * (ROW_HEIGHT * 2.0);
                let next = (a.palette.scroll + step).clamp(0.0, a.palette.max_scroll());
                if (next - a.palette.scroll).abs() > 0.1 {
                    a.palette.scroll = next;
                    changed(a, true);
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            let p = screen_point(lp);
            let outcome = with_app(|a| {
                let scale = a.g.dpi().max(96.0) / 96.0;
                let (x, y) = (p.x as f32 / scale, p.y as f32 / scale);
                if !contains(a.palette.card_rect, x, y) {
                    return (true, None);
                }
                let row = a.palette.row_at(x, y);
                a.palette.pressed = row;
                if let Some(row) = row {
                    a.palette.selected = row;
                    changed(a, true);
                }
                (false, a.palette.edit_hwnd())
            });
            match outcome {
                Some((true, _)) => {
                    close_and_focus_main();
                }
                Some((false, Some(edit_hwnd))) => {
                    edit::focus(edit_hwnd, false);
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let p = screen_point(lp);
            let clicked = with_app(|a| {
                let scale = a.g.dpi().max(96.0) / 96.0;
                let (x, y) = (p.x as f32 / scale, p.y as f32 / scale);
                let pressed = a.palette.pressed.take();
                if contains(a.palette.card_rect, x, y) {
                    let row = a.palette.row_at(x, y);
                    row.filter(|&r| pressed == Some(r))
                } else {
                    None
                }
            })
            .flatten();
            if let Some(row) = clicked {
                execute_row(row);
            } else if let Some(Some(edit_hwnd)) =
                with_app(|a| a.palette.open.then(|| a.palette.edit_hwnd()).flatten())
            {
                edit::focus(edit_hwnd, false);
            }
            let _ = hwnd;
            LRESULT(0)
        }
        WM_RBUTTONDOWN | WM_RBUTTONUP | WM_MBUTTONDOWN | WM_MBUTTONUP | WM_XBUTTONDOWN
        | WM_XBUTTONUP | WM_CONTEXTMENU | WM_MOUSEHWHEEL => {
            let p = screen_point(lp);
            let outside = with_app(|a| {
                let scale = a.g.dpi().max(96.0) / 96.0;
                !contains(a.palette.card_rect, p.x as f32 / scale, p.y as f32 / scale)
            })
            .unwrap_or(false);
            if matches!(msg, WM_RBUTTONDOWN | WM_MBUTTONDOWN) && outside {
                close_and_focus_main();
            }
            LRESULT(0)
        }
        _ => return None,
    };
    Some(result)
}

unsafe extern "system" fn subclass(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    if msg == WM_DESTROY {
        super::uia::annotation::clear(hwnd);
    }
    match msg {
        WM_KEYDOWN | WM_SYSKEYDOWN if handle_key(hwnd, msg, wp, lp) => return LRESULT(0),
        WM_KEYDOWN if !edit::composing(hwnd) => {
            let key = match wp.0 as u16 {
                k if k == VK_ESCAPE.0 => Some(KEY_ESCAPE),
                k if k == VK_RETURN.0 => Some(KEY_ENTER),
                k if k == VK_UP.0 => Some(KEY_UP),
                k if k == VK_DOWN.0 => Some(KEY_DOWN),
                _ => None,
            };
            if let Some(key) = key {
                // SAFETY: payload-free async post to parent window on same UI thread.
                unsafe {
                    let _ = PostMessageW(
                        GetParent(hwnd).unwrap_or_default(),
                        WM_PALETTE,
                        WPARAM(key),
                        LPARAM(0),
                    );
                }
                return LRESULT(0);
            }
        }
        WM_CHAR | WM_SYSCHAR if suppress_char(hwnd, msg, wp, lp) => return LRESULT(0),
        WM_CHAR if matches!(wp.0, 13 | 27) => return LRESULT(0),
        WM_NCDESTROY => {
            // SAFETY: remove our exact subclass callback on child destruction.
            unsafe {
                let _ = RemoveWindowSubclass(hwnd, Some(subclass), 1);
            }
        }
        _ => {}
    }
    // SAFETY: forwards unhandled/IME messages to default EDIT procedure.
    unsafe { DefSubclassProc(hwnd, msg, wp, lp) }
}

#[cfg(not(feature = "release"))]
pub(super) fn run_pending_test(hwnd: HWND) {
    let step = with_app(|a| a.palette.pending_test.take()).flatten();
    let Some(step) = step else {
        return;
    };
    if step == "open" {
        if !is_open() {
            toggle();
        }
    } else if step == "close" {
        close_and_focus_main();
    } else if let Some(text) = step.strip_prefix("type:") {
        if !is_open() {
            with_app(App::open_palette);
            sync();
        }
        let started = Instant::now();
        let edit_hwnd = with_app(|a| a.palette.edit_hwnd()).flatten();
        if let Some(edit_hwnd) = edit_hwnd {
            let wide: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
            // SAFETY: UI-owned test EDIT; terminated string.
            unsafe {
                let _ = SetWindowTextW(edit_hwnd, PCWSTR(wide.as_ptr()));
            }
        }
        with_app(|a| a.apply_palette_query(text.to_owned(), started));
    } else if let Some(key_name) = step.strip_prefix("key:") {
        let code = match key_name {
            "Up" => KEY_UP,
            "Down" => KEY_DOWN,
            "Enter" => KEY_ENTER,
            "Escape" | "Esc" => KEY_ESCAPE,
            _ => return,
        };
        handle_key_code(code);
    } else if step == "click_outside" {
        let point = with_app(|a| {
            let scale = a.g.dpi().max(96.0) / 96.0;
            let [l, t, _, _] = a.palette.card_rect;
            let x = if l > 20.0 {
                10.0
            } else {
                (a.palette.client[0] - 10.0).max(1.0)
            };
            let y = if t > 20.0 {
                10.0
            } else {
                (a.palette.client[1] - 10.0).max(1.0)
            };
            (x * scale, y * scale)
        });
        if let Some((x, y)) = point {
            post_click(hwnd, x, y);
        }
    } else if step == "click_card" {
        let point = with_app(|a| {
            let scale = a.g.dpi().max(96.0) / 96.0;
            let [l, t, _, _] = a.palette.card_rect;
            ((l + 4.0) * scale, (t + 4.0) * scale)
        });
        if let Some((x, y)) = point {
            post_click(hwnd, x, y);
        }
    } else if let Some(idx_str) = step.strip_prefix("click:") {
        let Ok(idx) = idx_str.parse::<usize>() else {
            return;
        };
        let point = with_app(|a| {
            if !a.palette.open || idx >= a.palette.results.len() {
                return None;
            }
            a.palette.selected = idx;
            a.palette.ensure_selected_visible();
            let scale = a.g.dpi().max(96.0) / 96.0;
            let y = a.palette.list_rect[1] + (idx as f32 + 0.5) * ROW_HEIGHT - a.palette.scroll;
            let x = (a.palette.card_rect[0] + a.palette.card_rect[2]) * 0.5;
            Some((x * scale, y * scale))
        })
        .flatten();
        if let Some((x, y)) = point {
            post_click(hwnd, x, y);
        }
    } else if step == "state" {
        // SAFETY: read-only focus query on owning UI thread.
        let native = unsafe { GetFocus() };
        with_app(|a| {
            let first = a
                .palette
                .results
                .first()
                .and_then(|h| a.palette.catalog.get(h.index));
            let sel = a
                .palette
                .results
                .get(a.palette.selected)
                .and_then(|h| a.palette.catalog.get(h.index));
            let top_ids: Vec<&str> = a
                .palette
                .results
                .iter()
                .take(8)
                .filter_map(|h| a.palette.catalog.get(h.index))
                .map(|i| {
                    if i.command_id.is_empty() {
                        "tab"
                    } else {
                        i.command_id.as_str()
                    }
                })
                .collect();
            let recents = a.store.recent_command_ids().join("|");
            record(
                &a.diag,
                "palette_state",
                &[
                    ("open", &a.palette.open.to_string()),
                    ("query", &a.palette.query),
                    ("items", &a.palette.results.len().to_string()),
                    ("catalog", &a.palette.catalog.len().to_string()),
                    ("selected", &a.palette.selected.to_string()),
                    ("scroll", &format!("{:.1}", a.palette.scroll)),
                    (
                        "focus_native_palette",
                        &(a.palette.edit_hwnd() == Some(native)).to_string(),
                    ),
                    ("focus_native_main", &(native == a.hwnd).to_string()),
                    ("first_id", first.map_or("", |i| i.command_id.as_str())),
                    ("first_title", first.map_or("", |i| i.title.as_str())),
                    (
                        "first_enabled",
                        &first.is_some_and(|i| i.is_enabled).to_string(),
                    ),
                    ("first_shortcut", first.map_or("", |i| i.shortcut.as_str())),
                    ("selected_id", sel.map_or("", |i| i.command_id.as_str())),
                    ("selected_title", sel.map_or("", |i| i.title.as_str())),
                    (
                        "selected_enabled",
                        &sel.is_some_and(|i| i.is_enabled).to_string(),
                    ),
                    ("top_ids", &top_ids.join("|")),
                    ("recent_ids", &recents),
                    ("last_toast", &a.palette.last_toast),
                ],
            );
        });
    }
}

#[cfg(not(feature = "release"))]
fn post_click(hwnd: HWND, x: f32, y: f32) {
    let lp = LPARAM(
        (((y.round() as i16 as u16 as u32) << 16) | x.round() as i16 as u16 as u32) as isize,
    );
    // SAFETY: synthetic mouse click to our own Dev HWND only.
    unsafe {
        let _ = PostMessageW(hwnd, WM_LBUTTONDOWN, WPARAM(1), lp);
        let _ = PostMessageW(hwnd, WM_LBUTTONUP, WPARAM(0), lp);
    }
}
