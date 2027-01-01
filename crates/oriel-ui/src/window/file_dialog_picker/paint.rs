use super::*;
use crate::theme::PaintColor;
use folders::{Group, SideRow};
use oriel_core::catalogue::{current, Key};
use oriel_fs::{SortColumn, SortDirection};
use oriel_render::{TextLayout, TextStyle};
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Cache {
    layouts: HashMap<(u32, u32, u8), HashMap<String, TextLayout>>,
    count: usize,
    pub crumbs: Vec<(BoxDip, PathBuf)>,
    dates: HashMap<u64, String>,
    widths: HashMap<String, f32>,
}
#[derive(Clone, Copy)]
enum Style {
    Body,
    Caption,
    Centered,
    Icon,
    Size,
    Chevron,
    Section,
    Crumb,
    FileIcon,
}
struct Canvas<'a, 'b> {
    frame: &'a Frame<'b>,
    engine: &'a TextEngine,
    cache: &'a mut Cache,
    hover: Option<[f32; 2]>,
    pressed: Option<BoxDip>,
    metrics: Metrics,
}
pub(super) fn secondary_fill(
    r: BoxDip,
    hover: Option<[f32; 2]>,
    pressed: Option<BoxDip>,
) -> PaintColor {
    let p = crate::theme::palette();
    if !hover.is_some_and(|[x, y]| scroll::contains(r, x, y)) {
        p.bg_layer2
    } else if pressed == Some(r) {
        p.bg_active
    } else {
        p.bg_hover
    }
}

impl Canvas<'_, '_> {
    fn hot(&self, r: BoxDip) -> bool {
        self.hover.is_some_and(|[x, y]| scroll::contains(r, x, y))
    }
    fn text(&mut self, r: BoxDip, s: &str, color: PaintColor, style: Style) {
        let (w, h) = (r[2] - r[0], r[3] - r[1]);
        if w < 2. || h < 2. || s.is_empty() {
            return;
        }
        let layouts = self
            .cache
            .layouts
            .entry((w.round() as u32, h.round() as u32, style as u8))
            .or_default();
        if !layouts.contains_key(s) {
            let m = self.metrics;
            let (face, size) = match style {
                Style::Body | Style::Centered => (TextStyle::Name, m.item_font),
                Style::Caption | Style::Size => (TextStyle::Secondary, m.secondary_font),
                Style::Section => (TextStyle::Strong, m.chrome_font(11.)),
                Style::Icon => (TextStyle::Icon, m.chrome_font(16.)),
                Style::FileIcon => (TextStyle::Icon, m.icon_font - 2.),
                Style::Chevron => (TextStyle::Icon, m.chrome_font(10.)),
                Style::Crumb => (TextStyle::Name, m.address_font() + 1.),
            };
            let Ok(layout) = self.engine.layout_sized(
                &s.encode_utf16().collect::<Vec<_>>(),
                w,
                h,
                face,
                matches!(style, Style::Size),
                Some(size),
            ) else {
                return;
            };
            if matches!(
                style,
                Style::Centered | Style::Icon | Style::Chevron | Style::Crumb | Style::FileIcon
            ) {
                let _ = layout.center();
            }
            layouts.insert(s.into(), layout);
            self.cache.count += 1;
        }
        if let Some(layout) = layouts.get(s) {
            self.frame.text_layout(layout, r, color, 1.);
        }
    }
    fn ghost(&self, r: BoxDip, enabled: bool) -> PaintColor {
        let p = crate::theme::palette();
        if !enabled {
            return p.text_disabled;
        }
        if self.hot(r) {
            self.frame.rounded_fill(
                r,
                6.,
                if self.pressed == Some(r) {
                    p.toolbar_pressed
                } else {
                    p.toolbar_hover
                },
            );
        }
        p.text_primary
    }
    fn button(&mut self, r: BoxDip, text: &str, accent: bool) {
        let p = crate::theme::palette();
        let hot = self.hot(r);
        let down = hot && self.pressed == Some(r);
        let color = match (accent, hot, down) {
            (true, _, true) => p.controls().accent_button_pressed,
            (true, true, _) => p.accent_hover,
            (true, _, _) => p.accent,
            _ => secondary_fill(r, self.hover, self.pressed),
        };
        self.frame.rounded_fill(r, 6., color);
        if !accent {
            self.frame.rounded_outline(r, 6., 1., p.border_control);
        }
        self.text(
            [r[0] + 4., r[1], r[2] - 4., r[3]],
            text,
            if accent { p.on_accent } else { p.text_primary },
            Style::Centered,
        );
    }
    /// False if the user did not choose an icon for this place.
    fn chosen_icon(&self, r: BoxDip, path: &Path, ink: PaintColor) -> bool {
        folder_icons::draw(self.frame, path, r, ink.rgb, 1.).is_some()
    }
    fn folder(&mut self, r: BoxDip, kind: Group, ink: PaintColor) {
        let p = crate::theme::palette();
        let size = self.metrics.chrome_font(16.);
        let color = if p.is_high_contrast {
            ink
        } else if kind == Group::Favorite {
            p.tab_folder_icon
        } else {
            p.accent
        };
        let packed = if kind == Group::Favorite {
            appearance_assets::folder_icon(self.frame, size, r, ink.rgb, 1.)
        } else {
            appearance_assets::structural_icon(
                self.frame,
                |i| match kind {
                    Group::Drive => i.drive,
                    Group::Network => i.network,
                    Group::Cloud => i.cloud,
                    _ => i.folder,
                },
                size,
                r,
                color.rgb,
                1.,
            )
        };
        if !packed {
            let icon = match kind {
                Group::Drive => "\u{eda2}",
                Group::Cloud => "\u{e753}",
                Group::Network => "\u{e968}",
                Group::Favorite => "\u{e8b7}",
            };
            self.text(r, icon, color, Style::Icon);
        }
    }
    fn crumbs(&mut self, r: BoxDip, path: &Path) {
        let p = crate::theme::palette();
        self.cache.crumbs.clear();
        let icon = [r[0] + 4., r[1], r[0] + 31., r[3]];
        let size = self.metrics.chrome_font(16.);
        if !self.chosen_icon(folder_icons::centered(icon, size), path, p.text_primary) {
            self.folder(icon, Group::Favorite, p.text_primary);
        }
        let mut x = r[0] + 32.;
        let mut room = (r[2] - x - 10.).max(0.);
        let mut visible = Vec::new();
        let mut more = false;
        for ancestor in path.ancestors() {
            let label = ancestor
                .file_name()
                .unwrap_or(ancestor.as_os_str())
                .to_string_lossy();
            let width = if let Some(width) = self.cache.widths.get(label.as_ref()) {
                *width
            } else {
                let Ok(layout) = self.engine.layout_sized(
                    &label.encode_utf16().collect::<Vec<_>>(),
                    32768.,
                    r[3] - r[1],
                    TextStyle::Name,
                    false,
                    Some(self.metrics.address_font() + 1.),
                ) else {
                    break;
                };
                let width = layout.width().ceil() + 12.;
                self.cache.widths.insert(label.to_string(), width);
                width
            };
            let gap = if visible.is_empty() { 0. } else { 16. };
            let reserve = if ancestor.parent().is_some() { 24. } else { 0. };
            if width + gap + reserve > room && !visible.is_empty() {
                more = true;
                break;
            }
            let take = width.min((room - gap - reserve).max(0.));
            visible.push((ancestor, label, take));
            room -= take + gap;
        }
        if more {
            self.text(
                [x, r[1], x + 22., r[3]],
                "…",
                p.text_secondary,
                Style::Centered,
            );
            x += 24.;
        }
        for (i, (path, label, width)) in visible.into_iter().rev().enumerate() {
            if i != 0 {
                let sep = [x, r[1], x + 16., r[3]];
                if !appearance_assets::structural_icon(
                    self.frame,
                    |g| g.chevron_right,
                    12.,
                    sep,
                    p.text_secondary.rgb,
                    1.,
                ) {
                    self.text(sep, "\u{e76c}", p.text_secondary, Style::Chevron);
                }
                x += 16.;
            }
            let rect = [x, r[1] + 2., x + width, r[3] - 2.];
            if self.hot(rect) {
                self.frame.rounded_fill(rect, 5., p.bg_hover);
            }
            self.text(rect, &label, p.text_primary, Style::Crumb);
            self.cache.crumbs.push((rect, path.into()));
            x += width;
        }
    }
    fn bar(&self, r: BoxDip, count: usize, offset: f32) {
        let height = r[3] - r[1];
        let extent = count as f32 * self.metrics.row;
        if extent > height && height > 0. {
            let width = if self.hot([r[2] - 10., r[1], r[2], r[3]]) {
                6.
            } else {
                3.
            };
            let bar = scroll::Bar::new(
                [r[2] - 2. - width, r[1], r[2] - 2., r[3]],
                false,
                height,
                extent,
                offset,
                20.,
            );
            self.frame.rounded_fill(
                bar.thumb,
                width / 2.,
                crate::theme::palette().scrollbar_thumb,
            );
        }
    }
}
fn draw_picker(
    gfx: &mut Gfx,
    #[cfg(test)] capture: Option<(&Path, [u32; 2])>,
    paint: impl FnOnce(&Frame<'_>),
    inject_loss: bool,
) -> std::result::Result<(), DrawError> {
    #[cfg(test)]
    if let Some((path, size)) = capture {
        let pixels = gfx.draw_in_memory(size, paint).unwrap();
        std::fs::write(path, pixels).unwrap();
        return Ok(());
    }
    gfx.draw(paint, inject_loss)
}

fn recover_once(
    pending: &mut bool,
    failure: DrawError,
    rebuild: impl FnOnce() -> Result<()>,
) -> Result<()> {
    // Resizing successfully does not prove the new device can present a frame.
    if *pending {
        return Err(failure.error);
    }
    rebuild()?;
    *pending = true;
    Ok(())
}

impl Picker {
    pub(super) fn handle_device_error(&mut self, failure: DrawError) {
        if let Some(diag) = &self.diag {
            render::log_device_error(diag, &self.g, &failure);
        }
        let result = recover_once(&mut self.recovery_pending, failure, || {
            // SAFETY: the picker owns this live window and its renderer on this STA.
            let monitor = unsafe { MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST) };
            self.g.recover(monitor)
        });
        if let Err(e) = result {
            if let Some(diag) = &self.diag {
                error(diag, &format!("picker device recovery failed: {e}"));
                record(diag, "device_recovery_failed", &[]);
            }
            self.failure();
            return;
        }
        if let Some(diag) = &self.diag {
            record(
                diag,
                "device_recovery",
                &[("adapter", &self.g.adapter_name)],
            );
        }
        self.dirty = true;
        invalidate(self.hwnd);
    }

    pub(super) fn paint(&mut self) -> Result<()> {
        if self.cache.count > 1024 || self.cache.widths.len() > 256 {
            self.cache = Cache::default();
        }
        let g = &self.geo;
        let (w, h) = (g.width, g.height);
        let p = crate::theme::palette();
        let labels = &self.labels;
        let page = self.page(false);
        let visible =
            scroll::visible_range(self.list_axis.position, page, g.row, self.model.rows.len());
        self.model
            .request_icons(visible.clone(), self.prefs.metrics, self.dpi);
        let m = &self.model;
        let req = &m.req;
        let side_page = self.page(true);
        let decimal = platform::decimal();
        let px = 96. / self.dpi as f32;
        let caption = geometry(self.hwnd);
        let (hover, pressed) = CAPTION.get();
        // SAFETY: read-only focus and frame state queries for this STA.
        let (focus, zoomed, active) = unsafe {
            (
                GetFocus(),
                IsZoomed(self.hwnd).as_bool(),
                GetActiveWindow() == self.hwnd,
            )
        };
        #[cfg(test)]
        let inject_loss = std::mem::take(&mut self.inject_loss);
        #[cfg(not(test))]
        let inject_loss = false;
        let can_delete = self.can_delete();
        let can_rename = self.can_rename();
        let rename_rect = self.renaming.map(|row| self.rename_rect(row));
        let draw = draw_picker(
            &mut self.g,
            #[cfg(test)]
            self.capture
                .as_deref()
                .map(|path| (path, [self.client_px.0 as u32, self.client_px.1 as u32])),
            |f| {
                let dragging = self.dragging_splitter.is_some();
                let splitter_hot = self
                    .hover
                    .is_some_and(|[x, y]| scroll::contains(g.splitter, x, y));
                let mut c = Canvas {
                    frame: f,
                    engine: &self.engine,
                    cache: &mut self.cache,
                    hover: if dragging || splitter_hot {
                        None
                    } else {
                        self.hover
                    },
                    pressed: self.pressed,
                    metrics: self.prefs.metrics,
                };
                let top = g.side[1];
                let bottom = g.side[3];
                let title = caption.caption.bottom as f32 * px;
                let left = g.list[0];
                f.fill([0., 0., w, h], p.bg_layer1);
                f.fill([0., title, w, top], p.chrome);
                f.fill(g.list, p.content);
                f.fill([0., top, w, top + px], p.border_subtle);
                f.fill([0., bottom, w, bottom + px], p.border_subtle);

                paint_caption(f, &caption, hover, pressed, zoomed, self.dpi as f32, active);
                let logo = [10., (title - 18.) / 2., 28., (title + 18.) / 2.];
                if let Some(image) = &self.preview {
                    f.bitmap_high_quality(
                        logo,
                        [image.size[0], image.size[1], image.stride],
                        &image.pixels,
                    );
                } else {
                    c.folder([7., 0., 31., title], Group::Favorite, p.text_primary);
                }
                c.text(
                    [36., 0., caption.buttons[0].left as f32 * px - 8., title],
                    live::title(req, labels),
                    p.text_secondary,
                    Style::Caption,
                );

                for (r, glyph, enabled) in [
                    (g.back, "\u{e72b}", !self.history.is_empty()),
                    (g.up, "\u{e74a}", oriel_fs::parent(&m.folder).is_some()),
                    (g.rename, "\u{e8ac}", can_rename),
                    (g.delete, "\u{e74d}", can_delete),
                ] {
                    let color = c.ghost(r, enabled);
                    c.text(r, glyph, color, Style::Icon);
                }
                let ink = c.ghost(g.new_folder, true);
                if !appearance_assets::structural_icon(
                    f,
                    |i| i.new_folder,
                    c.metrics.chrome_font(16.),
                    g.new_folder,
                    ink.rgb,
                    1.,
                ) {
                    c.text(g.new_folder, "\u{e8f4}", ink, Style::Icon);
                }
                let ink = c.ghost(g.native, true);
                c.text(g.native, labels.native_dialog, ink, Style::Centered);
                for (r, child) in [(g.address, self.address.hwnd), (g.name, self.name.hwnd)] {
                    f.rounded_fill(r, 6., p.content);
                    let (width, border) = if focus == child {
                        (1.5, p.textbox_focus_border)
                    } else {
                        (1., p.border_control)
                    };
                    f.rounded_outline(r, 6., width, border);
                }
                if self.mode == Address::Crumbs {
                    c.crumbs(g.address, &m.folder);
                }

                let offset = self.side_axis.position;
                f.clip(g.side);
                for row in scroll::visible_range(offset, side_page, g.row, self.side.len()) {
                    let Some(item) = self.side.get(row) else {
                        continue;
                    };
                    let y = top + row as f32 * g.row - offset;
                    let (kind, item) = match item {
                        SideRow::Header(key) => {
                            c.text(
                                [14., y + 2., left - 10., y + g.row],
                                current(*key),
                                p.text_secondary,
                                Style::Section,
                            );
                            continue;
                        }
                        SideRow::Link(kind, item) => (*kind, item),
                    };
                    let r = [6., y + 1., left - 7., y + g.row - 1.];
                    let selected = item.path == m.folder;
                    let hot = c.hot(r);
                    let mid = y + g.row / 2.;
                    if selected || hot {
                        f.rounded_fill(r, 6., if selected { p.bg_selected } else { p.bg_hover });
                    }
                    if selected {
                        f.rounded_fill([6., mid - 7., 9., mid + 7.], 1.5, p.accent);
                    }
                    let ink = p.row_text(selected, hot);
                    let size = c.metrics.chrome_font(16.);
                    let icon = [15., mid - size / 2., 15. + size, mid + size / 2.];
                    let custom = self.custom.get(&item.path);
                    if !c.chosen_icon(icon, &item.path, ink)
                        && !custom.is_some_and(|b| {
                            f.bitmap(icon, b.width, b.height, b.stride, &b.pixels, 1.)
                        })
                    {
                        c.folder([12., y, 18. + size, y + g.row], kind, ink);
                    }
                    c.text(
                        [23. + size, y, left - 12., y + g.row],
                        &item.name,
                        ink,
                        Style::Body,
                    );
                }
                c.bar(g.side, self.side.len(), offset);
                f.unclip();

                for (column, r) in g.columns {
                    let [x, t, end, b] = r;
                    if c.hot(r) {
                        f.rounded_fill([x + 2., t + 2., end - 2., b - 2.], 4., p.bg_hover);
                    }
                    let (key, right) = match column {
                        SortColumn::Modified => (Key::DateModified, false),
                        SortColumn::Size => (Key::Size, true),
                        _ => (Key::Name, false),
                    };
                    let mut a = x + 8.;
                    let mut z = end - if right { 12. } else { 6. };
                    if m.sort.column == column {
                        let glyph = if m.sort.direction == SortDirection::Ascending {
                            "\u{e70e}"
                        } else {
                            "\u{e70d}"
                        };
                        let chevron = if right {
                            let old = a;
                            a += 18.;
                            [old, t, a, b]
                        } else {
                            let old = z;
                            z -= 18.;
                            [z, t, old, b]
                        };
                        c.text(chevron, glyph, p.text_secondary, Style::Chevron);
                    }
                    c.text(
                        [a, t, z, b],
                        current(key),
                        p.text_secondary,
                        if right { Style::Size } else { Style::Caption },
                    );
                    if !right {
                        f.fill([end - px, t + 6., end, b - 6.], p.border_subtle);
                    }
                }
                f.fill([left, g.list[1] - px, w, g.list[1]], p.border_subtle);
                let date = g.columns[1].1[0];
                let size = g.columns[2].1[0];
                let offset = self.list_axis.position;
                f.clip(g.list);
                for row in visible {
                    let Some(entry) = m.entry(row) else { continue };
                    let y = g.list[1] + row as f32 * g.row - offset;
                    let r = [left + 4., y + 1., w - 7., y + g.row - 1.];
                    let (selected, hot) = (m.selected.contains(&row), c.hot(r));
                    if selected || hot {
                        f.rounded_fill(
                            r,
                            6.,
                            if selected && hot {
                                p.list_selected_pointer_over
                            } else if selected {
                                p.list_selected
                            } else {
                                p.bg_hover
                            },
                        );
                    }
                    if focus == self.hwnd && m.focus == Some(row) {
                        f.rounded_outline(r, 6., 1., p.focus_visual);
                    }
                    let ink = p.row_text(selected, hot);
                    let secondary = if selected || hot {
                        ink
                    } else {
                        p.text_secondary
                    };
                    let sz = c.metrics.icon_font;
                    let icon = folder_icons::centered(
                        [left + 9., y, left + 9. + sz, y + g.row],
                        crate::views::image::small_icon_dip(c.metrics),
                    );
                    if !m.draw_file_icon(f, row, icon, ink.rgb, entry.opacity()) {
                        let (glyph, color) = if entry.is_dir() {
                            (
                                "\u{e8b7}",
                                if p.is_high_contrast {
                                    ink
                                } else {
                                    p.tab_folder_icon
                                },
                            )
                        } else {
                            let ext = String::from_utf16_lossy(entry.extension());
                            (appearance_assets::file_glyph(&ext), secondary)
                        };
                        c.text(
                            [left + 7., y, left + 11. + sz, y + g.row],
                            glyph,
                            color,
                            Style::FileIcon,
                        );
                    }
                    let mut name_end = date - 5.;
                    if let Some((tag, _)) = folder_tag(self.tags.as_deref(), m, row) {
                        name_end -= 14.;
                        let cy = y + g.row / 2.;
                        f.rounded_fill(
                            [name_end + 3., cy - 4., name_end + 11., cy + 4.],
                            4.,
                            if p.is_high_contrast {
                                ink
                            } else {
                                PaintColor::opaque(tag.rgb())
                            },
                        );
                    }
                    if let Some(rect) = rename_rect.filter(|_| self.renaming == Some(row)) {
                        f.rounded_fill(rect, 4., p.content);
                        f.rounded_outline(rect, 4., 1.5, p.textbox_focus_border);
                        #[cfg(test)]
                        if self.capture.is_some() {
                            // Native children aren't part of the D2D surface. Show the
                            // actual EDIT contents and its initial whole-folder selection.
                            let name = edit::text(self.rename.hwnd);
                            let [x, t, right, b] = rect;
                            let width = c
                                .engine
                                .layout_sized(
                                    &name.encode_utf16().collect::<Vec<_>>(),
                                    right - x,
                                    b - t,
                                    TextStyle::Name,
                                    false,
                                    Some(c.metrics.item_font),
                                )
                                .unwrap()
                                .width();
                            f.fill([x + 8., t + 3., x + 8. + width, b - 3.], p.accent);
                            c.text([x + 8., t, right, b], &name, p.on_accent, Style::Body);
                        }
                    } else {
                        c.text(
                            [left + 15. + sz, y, name_end, y + g.row],
                            &String::from_utf16_lossy(
                                entry.display_name(self.prefs.show_extensions),
                            ),
                            ink,
                            Style::Body,
                        );
                    }
                    let stamp = c
                        .cache
                        .dates
                        .entry(entry.modified)
                        .or_insert_with(|| platform::date(entry.modified))
                        .clone();
                    c.text(
                        [date + 8., y, size - 4., y + g.row],
                        &stamp,
                        secondary,
                        Style::Caption,
                    );
                    if !entry.is_dir() {
                        c.text(
                            [size + 4., y, w - 12., y + g.row],
                            &crate::pane::format::short_size(entry.size, &decimal),
                            secondary,
                            Style::Size,
                        );
                    }
                }
                c.bar(g.list, m.rows.len(), offset);
                f.unclip();
                let (thickness, color) = if dragging {
                    (2., p.accent)
                } else if splitter_hot {
                    (1., p.border_control)
                } else {
                    (px, p.border_subtle)
                };
                f.fill([left - thickness, top, left, bottom], color);

                c.text(
                    [12., g.name[1], g.name[0] - 6., g.name[3]],
                    req.file_name_label.as_deref().unwrap_or(labels.file_name),
                    p.text_secondary,
                    Style::Body,
                );
                #[cfg(test)]
                if self.capture.is_some() {
                    let [l, t, r, b] = g.name;
                    let text = edit::text(self.name.hwnd);
                    if text.is_empty() && req.mode == PickerMode::PickFolders {
                        c.text(
                            [l + 8., t, r, b],
                            &m.folder_label(),
                            p.text_secondary,
                            Style::Body,
                        );
                    } else {
                        c.text([l + 8., t, r, b], &text, p.text_primary, Style::Body);
                    }
                }
                if m.filters() {
                    let r = g.filter;
                    f.rounded_fill(
                        r,
                        6.,
                        if self.pressed == Some(r) {
                            p.bg_active
                        } else if c.hot(r) {
                            p.bg_hover
                        } else {
                            p.content
                        },
                    );
                    f.rounded_outline(r, 6., 1., p.border_control);
                    if let Some(filter) = req
                        .file_types
                        .get(req.file_type_index.saturating_sub(1) as usize)
                    {
                        c.text(
                            [r[0] + 8., r[1], r[2] - 26., r[3]],
                            &input::filter_name(filter),
                            p.text_primary,
                            Style::Body,
                        );
                    }
                    c.text(
                        [r[2] - 24., r[1], r[2] - 4., r[3]],
                        "\u{e70d}",
                        p.text_secondary,
                        Style::Chevron,
                    );
                }
                let enabled = !self.folders.is_empty();
                let status = g.status;
                if let Some(text) = &self.notice {
                    f.rounded_fill(status, 6., p.shortcut_tokens().notice);
                    c.text(
                        [18., status[1], status[2] - 6., status[3]],
                        text,
                        p.shortcut_tokens().warning_text,
                        Style::Caption,
                    );
                } else {
                    let count = m.rows.len();
                    let text = if self.pending.is_some() {
                        current(Key::Text_Loading).to_owned()
                    } else if c.hot(g.new_folder) {
                        format!("{}  Ctrl+Shift+N", labels.new_folder)
                    } else if c.hot(g.rename) {
                        format!("{}  F2", current(Key::Rename))
                    } else if c.hot(g.delete) {
                        format!("{}  Delete", current(Key::Delete))
                    } else if c.hot(g.native) {
                        labels.native_dialog_tip.into()
                    } else if c.hot(g.jump) {
                        if enabled {
                            labels.current_folder_tip
                        } else {
                            labels.no_active_window
                        }
                        .into()
                    } else if m.filters() && c.hot(g.filter) {
                        if req.mode == PickerMode::Save {
                            labels.save_as_type
                        } else {
                            labels.file_type
                        }
                        .into()
                    } else if let Some((tag, store)) = m
                        .focus
                        .and_then(|row| folder_tag(self.tags.as_deref(), m, row))
                    {
                        store
                            .get_name(tag)
                            .unwrap_or_else(|| language::strings().tag_name(tag).into())
                    } else {
                        language::strings().preview_item_count(count)
                    };
                    c.text(status, &text, p.text_secondary, Style::Caption);
                }
                let [x, t, end, b] = g.jump;
                let outer = [x, t, g.arrow[2], b];
                f.rounded_fill(outer, 6., p.bg_layer2);
                if enabled {
                    // Clip the same pill so the inner edge stays square at the seam.
                    for r in [g.jump, g.arrow] {
                        if c.hot(r) {
                            f.clip(r);
                            f.rounded_fill(outer, 6., secondary_fill(r, c.hover, c.pressed));
                            f.unclip();
                        }
                    }
                }
                f.rounded_outline(outer, 6., 1., p.border_control);
                let ink = if enabled {
                    p.text_primary
                } else {
                    p.text_secondary
                };
                c.text([x + 2., t, x + 30., b], "\u{e707}", ink, Style::Icon);
                c.text(
                    [x + 32., t, end - 4., b],
                    labels.current_folder,
                    ink,
                    Style::Body,
                );
                if self.folders.len() > 1 {
                    f.fill([end, t + 6., end + px, b - 6.], p.border_control);
                    c.text(g.arrow, "\u{e70d}", p.text_secondary, Style::Chevron);
                }
                c.button(g.cancel, labels.cancel, false);
                c.button(g.ok, layout::primary(req, labels), true);
            },
            inject_loss,
        );
        if let Err(failure) = draw {
            if matches!(failure.source, "end_draw" | "present") {
                self.handle_device_error(failure);
                return Ok(());
            }
            let detail = format!("{}: {}", failure.source, failure.error.message());
            return Err(Error::new(failure.error.code(), detail));
        }
        self.recovery_pending = false;
        self.dirty = self.g.upload_deferred();
        REPAINT.set(false);
        // SAFETY: direct D2D paint covers the client, avoid a second WM_PAINT.
        let _ = unsafe { ValidateRect(self.hwnd, None) };
        if self.dirty {
            // The pictures that did not fit into this frame come with the next.
            invalidate(self.hwnd);
        }
        Ok(())
    }
}

use oriel_core::tags::{FolderTagColor, FolderTagStore};
fn folder_tag<'a>(
    store: Option<&'a FolderTagStore>,
    model: &Model,
    row: usize,
) -> Option<(FolderTagColor, &'a FolderTagStore)> {
    let store = store?;
    if !model.entry(row)?.is_dir() {
        return None;
    }
    let tag = store.get_cached_tag(&model.entry_path(row)?)?;
    (tag != FolderTagColor::None).then_some((tag, store))
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Dxgi::DXGI_ERROR_DEVICE_REMOVED;

    fn removed(source: &'static str) -> DrawError {
        DrawError {
            source,
            error: DXGI_ERROR_DEVICE_REMOVED.into(),
        }
    }

    #[test]
    fn device_loss_allows_one_rebuild_until_a_frame_is_presented() {
        for source in ["present", "end_draw", "resize_buffers"] {
            let mut pending = false;
            let mut rebuilt = false;
            recover_once(&mut pending, removed(source), || {
                rebuilt = true;
                Ok(())
            })
            .unwrap();
            assert!(rebuilt && pending, "{source}");
        }
    }

    #[test]
    fn device_loss_during_recovery_does_not_start_another_rebuild() {
        let mut pending = true;
        assert!(recover_once(&mut pending, removed("present"), || {
            panic!("a second rebuild would keep the caller waiting")
        })
        .is_err());
    }

    #[test]
    fn device_loss_propagates_exhausted_hardware_and_warp_recovery() {
        let mut pending = false;
        let result = recover_once(&mut pending, removed("resize_buffers"), || {
            Err(E_FAIL.into())
        });
        assert_eq!(result.unwrap_err().code(), E_FAIL);
        assert!(!pending);
    }
}
