use crate::pane::{model::FolderModel, selection, state::Panel};
use crate::views::{
    image::{draw_entry_icon, small_icon_dip, Fit},
    scroll::{self, Axis, Bar},
    Metrics,
};
use oriel_render::{Frame, TextEngine, TextLayout, TextStyle};
use std::{collections::HashMap, ops::Range, path::PathBuf};

pub(super) struct Row {
    pub(super) name: TextLayout,
    count: Option<(usize, TextLayout)>,
}

pub(super) struct Column {
    pub(super) path: PathBuf,
    pub(super) model: Option<FolderModel>,
    pub(super) bounds: [f32; 4],
    pub(super) width: f32,
    pub(super) y: Axis,
    pub(super) bar: Option<Bar>,
    pub(super) hover: Option<u32>,
    pub(super) pressed: Option<u32>,
    pub(super) rows: HashMap<u32, Row>,
    pub(super) panel: Panel,
    pub(super) on_path: Option<u32>,
    pub(super) counts: HashMap<u32, usize>,
    pub(super) loaded: bool,
    pub(super) refresh_pending: bool,
    pub(super) fitted: bool,
    pub(super) generation: u64,
    seen: Option<(u64, u64, u32, Metrics)>,
}

impl Column {
    pub(super) fn remap_search(&mut self, model: &FolderModel, remap: &dyn Fn(u32) -> Option<u32>) {
        if let Some(seen) = self.seen.as_mut() {
            if seen.1 + 1 == model.text_generation {
                self.rows = std::mem::take(&mut self.rows)
                    .into_iter()
                    .filter_map(|(id, row)| Some((remap(id)?, row)))
                    .collect();
                self.counts = std::mem::take(&mut self.counts)
                    .into_iter()
                    .filter_map(|(id, count)| Some((remap(id)?, count)))
                    .collect();
                self.hover = self.hover.and_then(remap);
                self.on_path = self.on_path.and_then(remap);
                seen.1 = model.text_generation;
            }
        }
    }
    pub(super) fn new(path: PathBuf, generation: u64) -> Self {
        Self {
            path,
            model: None,
            bounds: [0.0; 4],
            width: 220.0,
            y: Axis::default(),
            bar: None,
            hover: None,
            pressed: None,
            rows: HashMap::new(),
            panel: Panel::default(),
            on_path: None,
            counts: HashMap::new(),
            loaded: false,
            refresh_pending: false,
            fitted: false,
            generation,
            seen: None,
        }
    }

    pub(super) fn body(&self, scale: f32) -> [f32; 4] {
        let [l, t, r, b] = self.bounds;
        [
            l,
            t,
            (r - (4.0 + if self.bar.is_some() { 10.0 } else { 0.0 }) * scale).max(l),
            b,
        ]
    }

    fn height(&self) -> f32 {
        (self.bounds[3] - self.bounds[1]).max(0.0)
    }

    pub(super) fn max_y(&self, count: usize, row: f32) -> f32 {
        (count as f32 * row - self.height()).max(0.0)
    }

    pub(super) fn layout(&mut self, count: usize, scale: f32, row: f32) {
        let max_y = self.max_y(count, row);
        self.y.clamp(max_y);
        self.bar = (max_y > 0.0).then(|| {
            let [_, t, r, b] = self.bounds;
            Bar::new(
                [r - 14.0 * scale, t, r - 4.0 * scale, b],
                false,
                self.height(),
                count as f32 * row,
                self.y.position,
                24.0 * scale,
            )
        });
    }

    pub(super) fn visible(&self, count: usize, row: f32) -> Range<usize> {
        scroll::visible_range(self.y.position, self.height(), row, count)
    }

    pub(super) fn hit(
        &self,
        model: &FolderModel,
        p: [f32; 2],
        scale: f32,
        row: f32,
    ) -> Option<(usize, u32)> {
        if !scroll::contains(self.body(scale), p[0], p[1]) {
            return None;
        }
        let position = ((p[1] - self.bounds[1] + self.y.position) / row).floor() as usize;
        Some((position, *model.indices.get(position)?))
    }

    pub(super) fn prepare(
        &mut self,
        current: &FolderModel,
        engine: &TextEngine,
        scale: f32,
        metrics: Metrics,
        row: f32,
        inset: f32,
    ) -> windows::core::Result<usize> {
        // Ancestors loaded directly for a deep path own independent models.
        if let Some(parent) = &mut self.model {
            parent.tags_enabled = current.tags_enabled;
        }
        let model = self.model.as_ref().unwrap_or(current);
        let body = self.body(scale);
        let width = ((body[2] - body[0]) / scale).max(1.0);
        let key = (
            model.listing_generation,
            model.text_generation,
            width.to_bits(),
            metrics,
        );
        if self.seen != Some(key) {
            self.rows.clear();
            self.seen = Some(key);
        }
        self.panel.loading = (!self.loaded && model.listing.is_none()) || model.panel.loading;
        self.panel.phase = model.panel.phase;
        self.panel.error = model.panel.error;
        if model.panel.encrypted() {
            self.panel.password.clone_from(&model.panel.password);
        }
        self.panel.set_detail(
            model.load_error.then_some(model.message.as_str()),
            model.panel.remote_error,
        );
        // Keep panel layout in local coordinates while the column slides.
        self.panel.prepare(
            engine,
            [0.0, 0.0, width, self.height() / scale],
            model.indices.len(),
            model.strings,
            true,
        )?;
        let visible = self.visible(model.indices.len(), row);
        if self.rows.len() > visible.len() + 400 {
            self.rows.clear();
        }
        let label_start = inset + 24.0 + small_icon_dip(metrics);
        let mut created = 0;
        for &id in &model.indices[visible] {
            let Some(entry) = model.entry(id) else {
                continue;
            };
            let label_width =
                (width - label_start - if entry.is_dir() { 49.0 } else { 8.0 }).max(1.0);
            let cached = match self.rows.entry(id) {
                std::collections::hash_map::Entry::Occupied(slot) => slot.into_mut(),
                std::collections::hash_map::Entry::Vacant(slot) => {
                    created += 1;
                    slot.insert(Row {
                        name: engine.layout_sized(
                            entry.display_name(model.show_file_extensions()),
                            label_width,
                            row / scale,
                            TextStyle::Name,
                            false,
                            Some(metrics.item_font),
                        )?,
                        count: None,
                    })
                }
            };
            let count = self.counts.get(&id).copied();
            if cached.count.as_ref().map(|(n, _)| *n) != count {
                cached.count = count
                    .map(|n| {
                        engine
                            .layout_sized(
                                &n.to_string().encode_utf16().collect::<Vec<_>>(),
                                33.0,
                                row / scale,
                                TextStyle::Name,
                                true,
                                Some(metrics.item_font),
                            )
                            .map(|text| (n, text))
                    })
                    .transpose()?;
                created += usize::from(count.is_some());
            }
        }
        Ok(created)
    }

    pub(super) fn row_highlight(
        &self,
        model: &FolderModel,
        id: u32,
        base: u32,
        palette: &crate::theme::Palette,
    ) -> u32 {
        let selected = model.selection.selected.contains(&id);
        let on_path = self.on_path == Some(id);
        if on_path && self.pressed != Some(id) {
            palette.path_highlight.blend_over(base)
        } else {
            selection::row_background_pressed_with(
                palette,
                base,
                self.hover == Some(id),
                selected || on_path,
                self.pressed == Some(id),
            )
        }
    }

    pub(super) fn draw(
        &self,
        current: &FolderModel,
        frame: &Frame<'_>,
        metrics: Metrics,
        row: f32,
        checkboxes: &crate::views::checkbox::Checkboxes,
        state: super::ColumnPaint,
    ) {
        let palette = crate::theme::palette();
        let scale = frame.dpi_scale();
        let model = self.model.as_ref().unwrap_or(current);
        let mut rect = self.bounds.map(|n| n / scale);
        rect[0] += state.slide;
        rect[2] += state.slide;
        frame.clip(rect);
        frame.fill(rect, palette.content.rgb);
        let mut body = self.body(scale).map(|n| n / scale);
        body[0] += state.slide;
        body[2] += state.slide;
        frame.clip(body);
        if self.panel.page(model.indices.len()) != crate::pane::state::Page::Rows {
            self.panel.draw_at(frame, state.focus, [body[0], body[1]]);
        } else {
            let row_dip = row / scale;
            let icon = small_icon_dip(metrics);
            let inset = checkboxes.inset(metrics);
            let label_start = body[0] + inset + 24.0 + icon;
            for position in self.visible(model.indices.len(), row) {
                let Some(&id) = model.indices.get(position) else {
                    continue;
                };
                let Some(entry) = model.entry(id) else {
                    continue;
                };
                let y = body[1] + (position as f32 * row - self.y.position) / scale;
                let r = [body[0], y, body[2], y + row_dip];
                let base = if palette.zebra_enabled && position % 2 == 1 {
                    palette.zebra.rgb
                } else {
                    palette.content.rgb
                };
                let row_ink = selection::row_text_with(
                    &palette,
                    model.selection.selected.contains(&id)
                        || self.on_path == Some(id)
                        || palette.is_high_contrast && state.drop_target == Some(id),
                    self.hover == Some(id),
                );
                let mut background = self.row_highlight(model, id, base, &palette);
                if palette.is_high_contrast && state.drop_target == Some(id) {
                    background = palette.drag_target_row.rgb;
                }
                selection::draw_row(frame, r, base, background, palette.content.rgb);
                if palette.is_high_contrast && self.on_path == Some(id) {
                    let px = 1. / scale;
                    let [l, t, right, bottom] = selection::row_rect(r);
                    frame.rounded_outline(
                        [l + px, t + px, right - px, bottom - px],
                        crate::theme::metrics::ROW_RADIUS,
                        px,
                        palette.selected_text,
                    );
                }
                let iy = y + (row_dip - icon) * 0.5;
                if let Some(r) = checkboxes.rect(r, 1., metrics, false) {
                    checkboxes.draw(
                        frame,
                        r,
                        if model.selection.selected.contains(&id) {
                            crate::views::checkbox::Header::All
                        } else {
                            crate::views::checkbox::Header::None
                        },
                        crate::controls::Visual {
                            hover: self.hover == Some(id),
                            pressed: self.pressed == Some(id),
                            focused: state.focus && model.selection.focus == Some(id),
                        },
                        true,
                    );
                }
                draw_entry_icon(
                    frame,
                    [
                        r[0] + inset + 12.0,
                        iy,
                        r[0] + inset + 12.0 + icon,
                        iy + icon,
                    ],
                    Fit::Fill,
                    model,
                    id,
                    (
                        self.on_path == Some(id),
                        row_ink,
                        model.opacity_of(id, entry) * state.opacity,
                    ),
                );
                crate::views::image::draw_badges(
                    frame,
                    r,
                    [r[0] + inset + 12., iy, r[0] + inset + 12. + icon, iy + icon],
                    model.cloud_state(id),
                    model.git_state(id),
                    model.opacity_of(id, entry) * state.opacity,
                );
                if let Some(cached) = self.rows.get(&id) {
                    frame.text_layout(
                        &cached.name,
                        [label_start, y, body[2], y + row_dip],
                        row_ink,
                        model.opacity_of(id, entry) * state.opacity,
                    );
                    if let Some((_, text)) = &cached.count {
                        frame.text_layout(
                            text,
                            [body[2] - 47.0, y, body[2] - 14.0, y + row_dip],
                            if palette.is_high_contrast {
                                row_ink
                            } else {
                                palette.text_tertiary.rgb
                            },
                            state.opacity,
                        );
                    }
                }
                if entry.is_dir() && self.counts.get(&id) != Some(&0) {
                    let x = body[2] - 8.0;
                    let middle = y + row_dip * 0.5;
                    let color = if palette.is_high_contrast {
                        row_ink
                    } else {
                        palette.text_tertiary.rgb
                    };
                    frame.line([x - 2.0, middle - 3.0], [x + 1.0, middle], color);
                    frame.line([x + 1.0, middle], [x - 2.0, middle + 3.0], color);
                }
                if state.focus && model.selection.focus == Some(id) {
                    selection::draw_focus_with(&palette, frame, selection::row_rect(r));
                }
                crate::views::tag_marker::draw(frame, r, model, id);
            }
        }
        frame.unclip();
        if let Some(bar) = self.bar {
            super::draw_bar(frame, bar, scale, state.slide);
        }
        let grip = rect[2] - 4.0;
        frame.fill_h_gradient(
            [rect[2] - 8., rect[1], rect[2], rect[3]],
            crate::theme::PaintColor::TRANSPARENT,
            palette.column_shadow,
        );
        if state.grip {
            frame.fill([grip, rect[1], rect[2], rect[3]], palette.miller_grip_hover);
        }
        if state.active && rect[2] > rect[0] + 4. {
            frame.rounded_outline(
                [rect[0] + 0.5, rect[1] + 0.5, grip - 0.5, rect[3] - 0.5],
                crate::theme::metrics::ROW_RADIUS,
                1.,
                palette.accent_dim,
            );
        }
        frame.unclip();
    }

    pub(super) fn measure(
        &self,
        current: &FolderModel,
        engine: &TextEngine,
        metrics: Metrics,
        inset: f32,
    ) -> windows::core::Result<f32> {
        let model = self.model.as_ref().unwrap_or(current);
        let mut width: f32 = 0.0;
        for &id in &model.indices {
            let Some(entry) = model.entry(id) else {
                continue;
            };
            let extra =
                inset + 48.0 + small_icon_dip(metrics) + if entry.is_dir() { 44.0 } else { 0.0 };
            let text = engine.layout_sized(
                entry.display_name(model.show_file_extensions()),
                600.0,
                metrics.row,
                TextStyle::Name,
                false,
                Some(14.0),
            )?;
            width = width.max(text.width() + extra);
            if width >= 600.0 {
                break;
            }
        }
        Ok(super::column_width(width.ceil(), true))
    }
}
