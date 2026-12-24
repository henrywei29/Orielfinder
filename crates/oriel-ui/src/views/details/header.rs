//! Details header (03 §5.3 resize, §5.4 reorder, §7.2 sort click, autofit):
//! pointer state machine, divider autofit and header drawing.
use super::{
    columns::{Column, AUTOFIT_MAX},
    rows::{cell_text, name_inset, Details, CELL_PAD},
};
use crate::pane::model::FolderModel;
use crate::views::PointerDown;
use oriel_fs::{SortColumn, SortDirection};
use oriel_render::{Frame, TextEngine, TextStyle};
use std::time::{Duration, Instant};

#[cfg(test)]
mod appearance_tests {
    use super::*;
    use crate::views::{Metrics, View};
    #[test]
    fn details_header_resort_reuses_rows_and_refreshes_arrow_and_positions() {
        let mut d = crate::views::testing::Harness::details(&crate::strings::EN);
        let engine = TextEngine::new().unwrap();
        let listing = std::sync::Arc::new(oriel_fs::FolderListing {
            entries: ["a.txt", "b.txt", "c.txt"]
                .into_iter()
                .map(|name| oriel_fs::Entry::new(name.encode_utf16().collect(), 0, 1, 2).unwrap())
                .collect(),
            directory_mtime: 0,
            timings: Default::default(),
        });
        let rect = [0., 0., 900., 600.];
        d.layout(rect, 96);
        d.set_listing(listing.clone());
        let prepare = |v: &mut Details, m: &FolderModel| {
            v.prepare(m, &engine, &|_| "date".into(), ",").unwrap()
        };
        prepare(&mut d.v, &d.m);
        assert!(d.v.header_text(&d.m, Column::Name).ends_with('▲'));
        assert_eq!(d.v.cache[&0].position, 0);
        let generation = d.m.text_generation;
        let mut order = d.m.effective_order();
        crate::pane::model::toggle_sort(&mut order, SortColumn::Name);
        d.set_order(order);
        assert_ne!(generation, d.m.text_generation);
        assert_eq!(d.v.cache.len(), 3);
        assert!(d.v.headers.is_empty());
        prepare(&mut d.v, &d.m);
        assert_eq!(d.v.layouts_created, d.v.columns.visible.len());
        assert!(d.v.header_text(&d.m, Column::Name).ends_with('▼'));
        assert_eq!(d.v.cache[&0].position, 2);

        d.metrics = Metrics::new(2., 5.);
        d.layout(rect, 96);
        assert!(d.v.cache.is_empty());
        prepare(&mut d.v, &d.m);
        d.m.set_strings(&crate::strings::ZH);
        // A subsequent sort before the next frame must not mask a text change.
        d.set_order(Default::default());
        assert!(d.v.cache.is_empty());
        prepare(&mut d.v, &d.m);
        d.set_listing(listing);
        assert!(d.v.cache.is_empty());
    }

    #[test]
    fn zoom_increases_header_text_and_header_row_height() {
        let engine = TextEngine::new().unwrap();
        let model = FolderModel::new(&crate::strings::EN);
        let mut details = Details::new();
        details.layout(&model, [0., 0., 900., 600.], 96, Metrics::default());
        details.prepare_headers(&model, &engine, 28.).unwrap();
        let width = details.headers[0].1.width();
        details.layout(&model, [0., 0., 900., 600.], 96, Metrics::new(2., 5.));
        details.prepare_headers(&model, &engine, 33.).unwrap();
        assert!(details.headers[0].1.width() > width);
        assert_eq!(details.columns.row_height, 33.);
    }
}

/// Header drag threshold (03 §5.4: 6 px) and click suppression after a drag.
const DRAG_START: f32 = 6.0;
const CLICK_SUPPRESS: Duration = Duration::from_millis(500);
/// Autofit measures every row up to this count, else the visible rows ± one page.
const AUTOFIT_ALL_ROWS: usize = 2000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum HeaderDrag {
    /// Divider drag: only `column` (left of the divider) changes width.
    Resize {
        column: Column,
        origin: f32,
        start: f32,
    },
    /// Header press: a click sorts; moving > 6 px starts a reorder drag.
    Press {
        column: Column,
        origin: [f32; 2],
        pointer: [f32; 2],
        moving: bool,
    },
}

/// What a header release did (the pane sorts / persists).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HeaderRelease {
    pub location_sort: bool,
    pub sort: Option<SortColumn>,
    /// Column preferences changed (resize / reorder): persist them.
    pub changed: bool,
    /// The release ended a header interaction (no list click handling).
    pub handled: bool,
}

impl Details {
    pub(super) fn in_header(&self, x: f32, y: f32) -> bool {
        y >= self.rect[1] && y < self.body[1] && x >= self.rect[0] && x < self.body[2]
    }
    /// The header row contains this client point (physical px).
    pub fn header_contains(&self, x: f32, y: f32) -> bool {
        self.in_header(x, y)
    }
    fn content_x(&self, x: f32) -> f32 {
        x - self.rect[0] + self.x.position
    }
    /// Divider under a client point (header row only).
    pub fn divider_hit(&self, x: f32, y: f32) -> Option<Column> {
        if crate::views::checkbox::hit(crate::views::View::checkbox_header_rect(self), x, y) {
            return None;
        }
        if !self.in_header(x, y) {
            return None;
        }
        self.columns.divider_at(self.content_x(x))
    }
    /// Shows the resize cursor: over a divider or while a divider drag runs.
    pub fn resize_cursor(&self, x: f32, y: f32) -> bool {
        matches!(self.header_drag, Some(HeaderDrag::Resize { .. }))
            || self.divider_hit(x, y).is_some()
    }
    pub(super) fn header_press(&mut self, x: f32, y: f32) -> PointerDown {
        let capture = PointerDown {
            capture: true,
            sort: None,
        };
        if let Some(column) = self.divider_hit(x, y) {
            let scale = self.scale();
            let mut shared = self.prefs.borrow_mut();
            // A stretching Name is fixed first; the filler then takes spare space.
            if !shared.prefs.name_frozen() {
                shared.prefs.freeze_name(&self.columns, scale);
                shared.generation += 1;
            }
            let start = shared.prefs.width(column).unwrap_or(column.min_width());
            self.header_drag = Some(HeaderDrag::Resize {
                column,
                origin: x,
                start,
            });
            return capture;
        }
        match self.columns.hit(self.content_x(x)) {
            Some(column) => {
                self.header_drag = Some(HeaderDrag::Press {
                    column,
                    origin: [x, y],
                    pointer: [x, y],
                    moving: false,
                });
                capture
            }
            None => PointerDown::default(),
        }
    }
    /// Pointer move during a header interaction; returns true when it repaints.
    pub(super) fn header_move(&mut self, x: f32, y: f32) -> bool {
        let scale = self.scale();
        match self.header_drag {
            Some(HeaderDrag::Resize {
                column,
                origin,
                start,
            }) => {
                let changed = {
                    let mut shared = self.prefs.borrow_mut();
                    let changed = shared.prefs.set_width(column, start + (x - origin) / scale);
                    shared.generation += u64::from(changed);
                    changed
                };
                if changed {
                    self.relayout(self.count);
                }
                changed
            }
            Some(HeaderDrag::Press {
                column,
                origin,
                moving,
                ..
            }) => {
                let moving = moving
                    || (x - origin[0]).abs() > DRAG_START * scale
                    || (y - origin[1]).abs() > DRAG_START * scale;
                self.header_drag = Some(HeaderDrag::Press {
                    column,
                    origin,
                    pointer: [x, y],
                    moving,
                });
                moving
            }
            None => false,
        }
    }
    /// Button released: sort click, reorder drop or resize end.
    pub fn header_release(&mut self, x: f32, y: f32) -> HeaderRelease {
        let Some(drag) = self.header_drag.take() else {
            return HeaderRelease::default();
        };
        let mut out = HeaderRelease {
            handled: true,
            ..Default::default()
        };
        match drag {
            HeaderDrag::Resize { .. } => out.changed = true,
            HeaderDrag::Press { column, moving, .. } if !moving => {
                let suppressed = self
                    .suppress_click
                    .is_some_and(|until| Instant::now() < until);
                if !suppressed && column.sortable() {
                    out.sort = column.sort_column();
                    out.location_sort = column == Column::Location;
                }
            }
            HeaderDrag::Press { column, .. } => {
                self.suppress_click = Some(Instant::now() + CLICK_SUPPRESS);
                // Dropped outside the header height → cancel (03 §5.4).
                if y >= self.rect[1] && y < self.body[1] {
                    let target = self.columns.drop_target(self.content_x(x));
                    if let Some((target, after)) = target {
                        let mut shared = self.prefs.borrow_mut();
                        if shared.prefs.move_column(column, target, after) {
                            shared.generation += 1;
                            out.changed = true;
                        }
                    }
                }
            }
        }
        self.prefs_dirty |= out.changed;
        if out.changed {
            self.relayout(self.count);
        }
        out
    }
    /// Capture lost: a resize keeps (and saves) its width, a reorder is cancelled.
    pub(super) fn header_cancel(&mut self) {
        if let Some(HeaderDrag::Resize { .. }) = self.header_drag.take() {
            self.prefs_dirty = true;
        }
    }
    /// Double-click on a divider: fit that column at the next `prepare`.
    pub fn request_autofit(&mut self, column: Column) {
        self.header_drag = None;
        self.autofit = Some(column);
    }
    /// Content-measured width (DIP) for `column`, bounded to `[min, AUTOFIT_MAX]`.
    pub(super) fn apply_autofit(
        &mut self,
        model: &FolderModel,
        engine: &TextEngine,
        date: &dyn Fn(u64) -> String,
        separator: &str,
        column: Column,
    ) -> windows::core::Result<()> {
        let scale = self.scale();
        let row = self.columns.row_height / scale;
        let zoomed = self.metrics.zoom != 0.0;
        let name = column == Column::Name;
        let (style, size) = if name {
            (TextStyle::Name, zoomed.then_some(self.metrics.item_font))
        } else {
            (
                TextStyle::Secondary,
                zoomed.then_some(self.metrics.secondary_font),
            )
        };
        let header: Vec<u16> = self.header_text(model, column).encode_utf16().collect();
        let mut widest = engine
            .layout_sized(
                &header,
                10_000.0,
                row,
                TextStyle::Header,
                false,
                Some(11. + self.metrics.zoom),
            )?
            .width()
            + 2.0 * CELL_PAD;
        if model.listing.is_some() {
            let count = model.indices.len();
            let range = if count <= AUTOFIT_ALL_ROWS {
                0..count
            } else {
                let visible = self.visible_range_of(count);
                let page = visible.len();
                visible.start.saturating_sub(page)..(visible.end + page).min(count)
            };
            for position in range {
                let id = model.indices[position];
                let Some(entry) = model.entry(id) else {
                    continue;
                };
                let inset = if name {
                    self.checkboxes.inset(self.metrics) + name_inset(model.depth(position))
                } else {
                    CELL_PAD
                } + CELL_PAD;
                let text = cell_text(model, id, entry, column, date, separator);
                if text.is_empty() {
                    continue;
                }
                let width = engine
                    .layout_sized(&text, 10_000.0, row, style, false, size)?
                    .width();
                self.layouts_created += 1;
                widest = widest.max(width + inset);
            }
        }
        let mut shared = self.prefs.borrow_mut();
        if name {
            shared.prefs.freeze_name(&self.columns, scale);
        }
        shared
            .prefs
            .set_width(column, widest.ceil().min(AUTOFIT_MAX));
        shared.generation += 1;
        self.prefs_dirty = true;
        Ok(())
    }
    fn visible_range_of(&self, count: usize) -> std::ops::Range<usize> {
        crate::views::scroll::visible_range(
            self.y.position,
            self.height(),
            self.columns.row_height,
            count,
        )
    }
    fn header_text(&self, model: &FolderModel, column: Column) -> String {
        if model.search_paths.is_some() && model.search_relevance {
            return model.strings.headers[column.index()].to_owned();
        }
        let order = model.effective_order();
        let suffix = if let Some(descending) = model.search_location_desc {
            if column == Column::Location {
                if descending {
                    " ▼"
                } else {
                    " ▲"
                }
            } else {
                ""
            }
        } else {
            match column.sort_column() {
                Some(c) if c == order.column && order.direction == SortDirection::Ascending => " ▲",
                Some(c) if c == order.column => " ▼",
                _ => "",
            }
        };
        format!("{}{}", model.strings.headers[column.index()], suffix)
    }
    pub(super) fn prepare_headers(
        &mut self,
        model: &FolderModel,
        engine: &TextEngine,
        row: f32,
    ) -> windows::core::Result<()> {
        let scale = self.scale();
        for column in self.columns.visible.clone() {
            let text: Vec<_> = self.header_text(model, column).encode_utf16().collect();
            let layout = engine.layout_sized(
                &text,
                self.columns.width(column) / scale
                    - 2.0 * CELL_PAD
                    - if column == Column::Name {
                        self.checkboxes.inset(self.metrics)
                    } else {
                        0.
                    },
                row,
                TextStyle::Header,
                false,
                Some(11. + self.metrics.zoom),
            )?;
            self.headers.push((column, layout));
            self.layouts_created += 1;
        }
        Ok(())
    }
    pub(crate) fn pressed_column(&self) -> Option<Column> {
        match self.header_drag {
            Some(HeaderDrag::Press {
                column,
                moving: false,
                ..
            }) if column.sortable() => Some(column),
            _ => None,
        }
    }
    pub(super) fn draw_header(&self, model: &FolderModel, frame: &Frame<'_>) {
        let scale = self.scale();
        let header = [self.rect[0], self.rect[1], self.body[2], self.body[1]];
        let dip = |r: [f32; 4]| r.map(|v| v / scale);
        frame.fill(dip(header), crate::theme::palette().bg_layer2.rgb);
        frame.clip(dip(header));
        if let Some(column) = self.pressed_column() {
            let left = self.column_left(column);
            frame.fill(
                dip([
                    left,
                    header[1],
                    left + self.columns.width(column),
                    header[3],
                ]),
                crate::theme::palette().toolbar_pressed,
            );
        }
        let dragging = match self.header_drag {
            Some(HeaderDrag::Press {
                column,
                moving: true,
                pointer,
                ..
            }) => Some((column, pointer)),
            _ => None,
        };
        let resizing = match self.header_drag {
            Some(HeaderDrag::Resize { column, .. }) => Some(column),
            _ => None,
        };
        for (column, text) in &self.headers {
            let left = self.column_left(*column);
            let opacity = if dragging.is_some_and(|(c, _)| c == *column) {
                0.6
            } else {
                1.0
            };
            frame.text_layout(
                text,
                dip([
                    left + (CELL_PAD
                        + if *column == Column::Name {
                            self.checkboxes.inset(self.metrics)
                        } else {
                            0.
                        })
                        * scale,
                    self.rect[1],
                    left + self.columns.width(*column) - CELL_PAD * scale,
                    self.body[1],
                ]),
                crate::theme::palette().text_secondary.rgb,
                opacity,
            );
        }
        if let Some(r) = crate::views::View::checkbox_header_rect(self) {
            self.checkboxes.draw(
                frame,
                dip(r),
                crate::views::checkbox::header_state(&model.selection, &model.indices),
                crate::controls::Visual {
                    hover: self.checkbox_header_hover,
                    ..Default::default()
                },
                !model.indices.is_empty(),
            );
        }
        for &column in &self.columns.visible {
            let x =
                (self.column_left(column) + self.columns.width(column) + self.columns.gap * 0.5)
                    / scale;
            let strong = self.divider_hover == Some(column) || resizing == Some(column);
            frame.line(
                [x, self.rect[1] / scale + 4.0],
                [x, self.body[1] / scale - 4.0],
                if strong {
                    crate::theme::palette().text_tertiary
                } else {
                    crate::theme::palette().border_control
                },
            );
        }
        if let Some((_, pointer)) = dragging {
            let inside = pointer[1] >= self.rect[1] && pointer[1] < self.body[1];
            if let Some((target, after)) = self
                .columns
                .drop_target(self.content_x(pointer[0]))
                .filter(|_| inside)
            {
                let left = self.column_left(target);
                let x = if after {
                    left + self.columns.width(target) + self.columns.gap * 0.5
                } else {
                    left - self.columns.gap * 0.5
                } / scale;
                frame.fill(
                    [x - 1.0, self.rect[1] / scale, x + 1.0, self.body[1] / scale],
                    crate::theme::palette().focus_visual,
                );
            }
        }
        frame.unclip();
    }
}
