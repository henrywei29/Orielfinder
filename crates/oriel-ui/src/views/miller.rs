//! Miller columns over the shared pane model. Only the current folder borrows
//! that model; the other columns retain their own listings and scroll position.
mod assets;
mod column;
mod geometry;
mod input;
mod requests;
#[cfg(test)]
mod tests;
pub(crate) use requests::{Target, VisibleColumns};

use crate::pane::{model::FolderModel, navigation, selection::Move};
use crate::views::{
    marquee::{axis_range, Cells},
    scroll::{self, Axis, Bar},
    Item, Metrics, PointerDown, View,
};
use column::Column;
use oriel_core::settings::{MillerWidths, Settings};
use oriel_render::{Frame, TextEngine};
use std::{
    ops::Range,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    time::Instant,
};

pub fn column_paths(path: &Path) -> Vec<PathBuf> {
    if let Some(l) = oriel_core::location::VirtualLocation::from_path(path) {
        return l
            .breadcrumbs()
            .into_iter()
            .map(|c| c.target.into())
            .collect();
    }
    let mut paths: Vec<_> = path.ancestors().take(8).map(Path::to_path_buf).collect();
    if let Some(root) = path.ancestors().last() {
        if paths.last().is_some_and(|last| last != root) {
            paths.push(root.to_path_buf());
        }
    }
    paths.reverse();
    paths
}

pub fn column_width(width: f32, autofit: bool) -> f32 {
    width.clamp(if autofit { 120.0 } else { 150.0 }, 600.0)
}

pub fn open_offset(widths: &[f32], alignment: u8, current: f32) -> f32 {
    let trailing = match alignment {
        1 => 1,
        2 => 2,
        _ => return current,
    };
    widths[..widths.len().saturating_sub(trailing)].iter().sum()
}

#[derive(Clone, Copy)]
enum Drag {
    Horizontal(f32),
    Vertical(usize, f32),
    Resize {
        index: usize,
        x: f32,
        width: f32,
        all: bool,
        outer: Option<(i32, i32, i32)>,
        moved: bool,
    },
}

struct ColumnPaint {
    slide: f32,
    opacity: f32,
    focus: bool,
    active: bool,
    grip: bool,
    drop_target: Option<u32>,
}

pub struct Miller {
    checkboxes: crate::views::checkbox::Checkboxes,
    columns: Vec<Column>,
    current: usize,
    active: usize,
    generation: u64,
    rect: [f32; 4],
    bottom: f32,
    dpi: u32,
    metrics: Metrics,
    x: Axis,
    bar: Option<Bar>,
    spacer_end: f32,
    drag: Option<Drag>,
    grip: Option<usize>,
    widths: MillerWidths,
    alignment: u8,
    auto_fit: bool,
    animations: bool,
    /// Height (DIP) of the band at the bottom of the strip where a vertical
    /// wheel notch always scrolls the strip sideways (`MillerHorizontalWheelZoneDip`).
    wheel_zone: f32,
    entrance: Option<(usize, Instant)>,
    /// M9.13: the entrance is timed from the column's first painted frame (a
    /// slow first paint must not eat the 200 ms), set by `draw`.
    entrance_painted: std::cell::Cell<Option<Instant>>,
    layouts: usize,
    watch_paths: Vec<PathBuf>,
    thumb_plan: Option<assets::AssetPlan>,
    icon_plan: Option<assets::IconPlan>,
    retired_thumbnails: Vec<std::sync::Arc<[u8]>>,
    outer_resize: Option<i32>,
    icon_columns: Vec<(u64, u64)>,
    thumb_columns: Vec<(u64, u64)>,
}

/// A1 + A2 (12 §Miller 新列滑入): 200 ms total; the fade reaches 1 at 40 %.
const ENTRANCE_MS: u128 = 200;
const ENTRANCE_SLIDE_DIP: f32 = 30.0;
/// (slide DIP, opacity) of the entering column after `elapsed`: spring
/// 30 → 0 (period 50 ms, damping 0.82) and `cubic-bezier(0,0,0.2,1)` 0 → 1 in 80 ms.
pub(crate) fn entrance_visual(elapsed: std::time::Duration) -> (f32, f32) {
    let ms = elapsed.as_secs_f32() * 1000.0;
    (
        ENTRANCE_SLIDE_DIP * crate::anim::Spring::MILLER.residual(ms),
        crate::anim::ease(crate::anim::Easing::DECELERATE, ms / 80.0),
    )
}

/// Settings key for the bottom horizontal-wheel band (UI in M9).
pub(crate) const WHEEL_ZONE_KEY: &str = "MillerHorizontalWheelZoneDip";
pub(crate) const WHEEL_ZONE_DEFAULT: f32 = 64.0;
pub(crate) const WHEEL_ZONE_MAX: f32 = 240.0;

/// The band height from the setting: default 64 DIP, clamped to 0–240
/// (0 = only the horizontal scroll-bar row); non-finite values use the default.
pub(crate) fn wheel_zone_dip(value: Option<f64>) -> f32 {
    match value {
        Some(v) if v.is_finite() => (v as f32).clamp(0.0, WHEEL_ZONE_MAX),
        _ => WHEEL_ZONE_DEFAULT,
    }
}

impl Default for Miller {
    fn default() -> Self {
        Self {
            checkboxes: Default::default(),
            columns: Vec::new(),
            current: 0,
            active: 0,
            generation: 0,
            rect: [0.0; 4],
            bottom: 0.0,
            dpi: 96,
            metrics: Metrics::default(),
            x: Axis::default(),
            bar: None,
            spacer_end: 0.0,
            drag: None,
            grip: None,
            widths: MillerWidths::default(),
            alignment: 2,
            auto_fit: false,
            animations: true,
            wheel_zone: WHEEL_ZONE_DEFAULT,
            entrance: None,
            entrance_painted: std::cell::Cell::new(None),
            layouts: 0,
            watch_paths: Vec::new(),
            thumb_plan: None,
            icon_plan: None,
            retired_thumbnails: Vec::new(),
            outer_resize: None,
            icon_columns: Vec::new(),
            thumb_columns: Vec::new(),
        }
    }
}

impl Miller {
    #[cfg(not(feature = "release"))]
    pub(crate) fn test_checkbox_inset(&self) -> f32 {
        self.checkboxes.inset(self.metrics) * self.scale()
    }
    pub(crate) fn invalidate_text(&mut self) {
        for column in &mut self.columns {
            column.rows.clear();
        }
    }
    /// A manually populated search is one column, including when its root is deep.
    pub(crate) fn show_search(&mut self, scope: &crate::window::search::SearchScope) {
        self.columns.clear();
        self.generation += 1;
        let mut column = Column::new(scope.current_folder(), self.generation);
        column.loaded = true;
        self.columns.push(column);
        self.current = 0;
        self.active = 0;
    }
    pub(crate) fn paths(&self) -> Vec<PathBuf> {
        self.columns.iter().map(|c| c.path.clone()).collect()
    }
    pub(crate) fn model_at<'a>(
        &'a self,
        current: &'a FolderModel,
        index: usize,
    ) -> Option<&'a FolderModel> {
        let c = self.columns.get(index)?;
        c.model
            .as_ref()
            .or_else(|| (index == self.current).then_some(current))
    }
    pub(crate) fn model_at_mut<'a>(
        &'a mut self,
        current: &'a mut FolderModel,
        index: usize,
    ) -> Option<&'a mut FolderModel> {
        let c = self.columns.get_mut(index)?;
        if index == self.current && c.model.is_none() {
            Some(current)
        } else {
            c.model.as_mut()
        }
    }
    pub(crate) fn relocate(&mut self, current: &mut FolderModel, old: &Path, new: &Path) {
        for c in &mut self.columns {
            if let Some(p) = crate::pane::rename::relocate(&c.path, old, new) {
                c.path = p.clone();
                self.generation += 1;
                c.generation = self.generation;
                if let Some(m) = &mut c.model {
                    m.root = p;
                    m.tree.relocate(old, new);
                    m.refresh_git();
                }
                c.rows.clear();
                c.counts.clear();
            }
        }
        if let Some(p) = crate::pane::rename::relocate(&current.root, old, new) {
            current.root = p;
            current.tree.relocate(old, new);
            current.refresh_git();
        }
        self.watch_paths.clear();
        self.invalidate_asset_plans();
        self.update_path_highlights(current);
    }
    pub(crate) fn configure(&mut self, settings: &Settings) {
        self.widths = settings.miller_widths();
        self.update_behavior(settings);
        self.animations = settings.animations_enabled();
        self.wheel_zone = wheel_zone_dip(settings.number_value(WHEEL_ZONE_KEY));
    }
    pub(crate) fn update_behavior(&mut self, settings: &Settings) {
        self.alignment = settings.miller_folder_open_alignment();
        let auto_fit = settings.get_bool("autoFitColumnWidth").unwrap_or(false);
        if auto_fit != self.auto_fit {
            for c in &mut self.columns {
                if c.loaded {
                    c.fitted = true;
                }
            }
        }
        self.auto_fit = auto_fit;
    }

    pub(crate) fn set_animations_enabled(&mut self, enabled: bool) {
        self.animations = enabled;
        if !enabled {
            self.finish_animations();
        }
    }
    /// M9.13: the A1 / A2 entrance still has state for the clock to finish.
    pub(crate) fn entrance_active(&self) -> bool {
        self.entrance.is_some()
    }
    /// Clock frame: the entrance ends (final state) after its 200 ms fade.
    pub(crate) fn entrance_tick(&mut self) -> bool {
        let done = match self.entrance_painted.get() {
            Some(painted) => painted.elapsed().as_millis() >= ENTRANCE_MS,
            // Never painted (column off screen, window hidden): give up after 1 s.
            None => self
                .entrance
                .is_some_and(|(_, created)| created.elapsed().as_millis() >= 1000),
        };
        if done {
            self.entrance = None;
            self.entrance_painted.set(None);
        }
        self.entrance.is_some()
    }
    /// The A3 / A4 horizontal scroll is still moving.
    pub(crate) fn scrolling_x(&self) -> bool {
        (self.x.position - self.x.target).abs() > 0.05
    }
    /// Cancel (animations off): entrance and smooth scrolls jump to their end.
    pub(crate) fn finish_animations(&mut self) {
        self.entrance = None;
        self.entrance_painted.set(None);
        self.x.jump(self.x.target, f32::MAX);
        for c in &mut self.columns {
            c.y.jump(c.y.target, f32::MAX);
        }
    }

    pub(crate) fn store(&self, settings: &mut Settings) {
        settings.set_miller_widths(&self.widths);
    }

    pub(crate) fn active_index(&self) -> usize {
        self.active
    }

    pub(crate) fn current_index(&self) -> usize {
        self.current
    }

    pub(crate) fn path(&self, index: usize) -> Option<&Path> {
        self.columns.get(index).map(|column| column.path.as_path())
    }

    pub(crate) fn active_model<'a>(&'a self, current: &'a FolderModel) -> &'a FolderModel {
        self.columns
            .get(self.active)
            .and_then(|c| c.model.as_ref())
            .unwrap_or(current)
    }

    pub(crate) fn active_model_mut<'a>(
        &'a mut self,
        current: &'a mut FolderModel,
    ) -> &'a mut FolderModel {
        self.columns
            .get_mut(self.active)
            .and_then(|c| c.model.as_mut())
            .unwrap_or(current)
    }

    pub(crate) fn take_active(&mut self) -> Option<FolderModel> {
        self.columns.get_mut(self.active)?.model.take()
    }

    pub(crate) fn restore_active(&mut self, model: Option<FolderModel>) {
        if let Some(column) = self.columns.get_mut(self.active) {
            column.model = model;
        }
    }

    pub(crate) fn loaded_listing(
        &self,
        path: &Path,
    ) -> Option<std::sync::Arc<oriel_fs::FolderListing>> {
        let key = navigation::key(path);
        self.columns
            .iter()
            .find(|c| navigation::key(&c.path) == key)?
            .model
            .as_ref()?
            .listing
            .clone()
    }

    pub(crate) fn take_current_model(&mut self, path: &Path, model: &mut FolderModel) {
        if let Some(column) = self.columns.get_mut(self.current) {
            if navigation::key(&column.path) == navigation::key(path) && column.model.is_none() {
                let mut next = FolderModel::new(model.strings);
                next.order = model.order;
                next.show_hidden = model.show_hidden;
                next.set_show_file_extensions(model.show_file_extensions());
                let mut old = std::mem::replace(model, next);
                // Keep the live service identity space on the pane. Old cached
                // rows may keep their listing and selection, but not its requests.
                std::mem::swap(&mut old.icons, &mut model.icons);
                std::mem::swap(&mut old.thumbs, &mut model.thumbs);
                std::mem::swap(&mut old.types, &mut model.types);
                model.listing_generation = old.listing_generation;
                model.text_generation = old.text_generation;
                model.types_generation = old.types_generation;
                column.model = Some(old);
            }
        }
    }

    /// Reuse the common prefix. A pointer/keyboard child open may keep its
    /// parent active, whereas address and history navigation focus the target.
    pub(crate) fn show_path(
        &mut self,
        path: &Path,
        model: &mut FolderModel,
        parent: Option<&Path>,
        focus_child: bool,
        keep_suffix: bool,
    ) {
        let target = navigation::key(path);
        let previous_len = self.columns.len();
        let preserve = keep_suffix || (parent.is_some() && self.alignment == 0);
        let existing = self
            .columns
            .iter()
            .position(|c| navigation::key(&c.path) == target);
        let mut appended = false;
        if !(keep_suffix && existing.is_some()) {
            let paths = column_paths(path);
            let common = self
                .columns
                .iter()
                .zip(&paths)
                .take_while(|(c, p)| navigation::key(&c.path) == navigation::key(p))
                .count();
            // One level deeper than the last column is a new column (A1 / A2), also
            // past the deep-path cap where the 9-column window slides by one.
            let deeper = self
                .columns
                .last()
                .zip(path.parent())
                .is_some_and(|(last, parent)| {
                    navigation::key(&last.path) == navigation::key(parent)
                });
            appended = previous_len > 0
                && ((common == previous_len && paths.len() == previous_len + 1)
                    || (deeper && paths.len() == previous_len));
            for column in &mut self.columns[common..] {
                if let Some(model) = &mut column.model {
                    model.thumbs.reset();
                    self.retired_thumbnails.extend(model.thumbs.take_released());
                }
            }
            self.columns.truncate(common);
            for path in paths.into_iter().skip(common) {
                self.generation += 1;
                let mut column = Column::new(path, self.generation);
                let mut pending = FolderModel::new(model.strings);
                pending.root = column.path.clone();
                pending.order = model.order;
                pending.show_hidden = model.show_hidden;
                pending.set_show_file_extensions(model.show_file_extensions());
                pending.mark_downloads(&column.path, crate::pane::known::downloads());
                column.model = Some(pending);
                self.columns.push(column);
            }
        }
        let next = self
            .columns
            .iter()
            .position(|c| navigation::key(&c.path) == target);
        let Some(next) = next else { return };
        for (index, column) in self.columns.iter_mut().enumerate() {
            if index != next && column.model.is_none() {
                let mut pending = FolderModel::new(model.strings);
                pending.root = column.path.clone();
                pending.order = model.order;
                pending.show_hidden = model.show_hidden;
                pending.set_show_file_extensions(model.show_file_extensions());
                pending.mark_downloads(&column.path, crate::pane::known::downloads());
                column.model = Some(pending);
                column.loaded = false;
                column.rows.clear();
                column.counts.clear();
            }
        }
        self.current = next;
        let column = &mut self.columns[next];
        if let Some(old) = column.model.take() {
            if old
                .listing
                .as_ref()
                .zip(model.listing.as_ref())
                .is_some_and(|(a, b)| std::sync::Arc::ptr_eq(a, b))
            {
                model.selection = old.selection;
                model.typeahead = old.typeahead;
            }
        }
        column.loaded = model.listing.is_some() || model.load_error;
        column.refresh_pending = false;
        column.rows.clear();
        column.counts.clear();
        self.active = if focus_child {
            next
        } else {
            parent
                .and_then(|p| {
                    self.columns
                        .iter()
                        .position(|c| navigation::key(&c.path) == navigation::key(p))
                })
                .unwrap_or(next)
        };
        self.drag = None;
        self.grip = None;
        if preserve {
            self.spacer_end = self.spacer_end.max(self.x.position);
        }
        self.update_path_highlights(model);
        self.update_widths();
        self.relayout(model);
        if parent.is_some() && !keep_suffix {
            // A3: a new column (depth + 1) scrolls into place smoothly; the
            // same-level replace, root and first show stay instant (legacy).
            let smooth = appended && self.animations && crate::anim::enabled();
            self.align_animated(model, smooth);
        } else if !keep_suffix {
            self.spacer_end = 0.0;
            self.x.jump(self.max_x(), self.max_x());
            self.relayout(model);
        }
        if focus_child && parent.is_none() {
            self.reveal(model, self.active);
        }
        self.entrance =
            (appended && self.animations && crate::anim::enabled()).then(|| (next, Instant::now()));
        self.entrance_painted.set(None);
        if focus_child && parent.is_some() && !keep_suffix {
            let m = self.active_model_mut(model);
            if m.selection.selected.is_empty() {
                if let Some(id) = m.selection.focus {
                    m.selection.click(&m.indices, id, false, false);
                }
            }
            self.ensure_focus_visible(model);
        }
    }

    fn update_widths(&mut self) {
        for c in &mut self.columns {
            if !c.fitted {
                c.width = self
                    .widths
                    .get(&c.path)
                    .unwrap_or(self.metrics.miller_column_width());
            }
        }
    }

    fn update_path_highlights(&mut self, model: &FolderModel) {
        for i in 0..self.columns.len() {
            let child = self
                .columns
                .get(i + 1)
                .and_then(|c| c.path.file_name())
                .map(|name| name.encode_wide().collect::<Vec<_>>());
            let c = &mut self.columns[i];
            let m = c.model.as_ref().unwrap_or(model);
            c.on_path = child.and_then(|name| {
                navigation::parent_focus_child(m.listing.as_deref()?, &m.indices, &name)
            });
        }
    }

    pub(crate) fn refresh_path(&mut self, model: &FolderModel) {
        self.update_path_highlights(model);
        self.relayout(model);
    }

    pub(crate) fn activate_column(&mut self, index: usize, model: &mut FolderModel) {
        if index < self.columns.len() && self.active != index {
            self.active_model_mut(model).typeahead.clear();
            self.active = index;
        }
    }

    pub(crate) fn column_count(&self) -> usize {
        self.columns.len()
    }
    pub(crate) fn uia_generation(&self, index: usize) -> u64 {
        self.columns
            .get(index)
            .map_or(self.generation, |c| c.generation)
    }
    /// UIA realization uses the same column geometry as painting.
    pub(crate) fn uia_visible_range(&self, current: &FolderModel, index: usize) -> Range<usize> {
        let Some(model) = self.model_at(current, index) else {
            return 0..0;
        };
        self.columns
            .get(index)
            .filter(|c| self.shown(c))
            .map_or(0..0, |c| c.visible(model.indices.len(), self.row()))
    }
    pub(crate) fn focus_column(
        &mut self,
        index: usize,
        model: &mut FolderModel,
        select_first: bool,
    ) {
        if index >= self.columns.len() {
            return;
        }
        self.activate_column(index, model);
        let on_path = self.columns[index].on_path;
        let m = self.active_model_mut(model);
        if select_first && m.selection.selected.is_empty() {
            if let Some(id) = on_path
                .or(m.selection.focus)
                .or_else(|| m.indices.first().copied())
            {
                m.selection.click(&m.indices, id, false, false);
            }
        }
        self.ensure_focus_visible(model);
        self.reveal(model, index);
    }
    /// Keyboard column move (A4): like `focus_column`, but an off-screen column
    /// scrolls into view smoothly unless animations are off.
    pub(crate) fn focus_column_animated(
        &mut self,
        index: usize,
        model: &mut FolderModel,
        select_first: bool,
    ) {
        let smooth = self.animations && crate::anim::enabled();
        if !smooth {
            self.focus_column(index, model, select_first);
            return;
        }
        if index >= self.columns.len() {
            return;
        }
        self.activate_column(index, model);
        let on_path = self.columns[index].on_path;
        let m = self.active_model_mut(model);
        if select_first && m.selection.selected.is_empty() {
            if let Some(id) = on_path
                .or(m.selection.focus)
                .or_else(|| m.indices.first().copied())
            {
                m.selection.click(&m.indices, id, false, false);
            }
        }
        self.ensure_focus_visible(model);
        self.reveal_animated(model, index, true);
    }

    /// Drop hit-testing over **any** column (M4.6): the column under `p` and the item
    /// (view position, id) there, or None for the column's blank area.
    pub(crate) fn drop_hit(
        &self,
        current: &FolderModel,
        p: [f32; 2],
    ) -> Option<(usize, Option<(usize, u32)>)> {
        let index = self.column_at(p)?;
        let model = self.model_at(current, index)?;
        let c = &self.columns[index];
        Some((index, c.hit(model, p, self.scale(), self.row())))
    }
    /// Client rect (physical px) of the item at `position` (checked against `id`) of a
    /// column, for the drop highlight.
    pub(crate) fn item_rect(
        &self,
        current: &FolderModel,
        index: usize,
        id: u32,
        position: usize,
    ) -> Option<[f32; 4]> {
        let model = self.model_at(current, index)?;
        let position = if model.indices.get(position) == Some(&id) {
            position
        } else {
            model.position(id)?
        };
        let c = self.columns.get(index)?;
        let body = c.body(self.scale());
        let row = self.row();
        let y = c.bounds[1] + position as f32 * row - c.y.position;
        Some([body[0], y, body[2], y + row])
    }
    /// A column's item area clipped to the view (physical px).
    pub(crate) fn password_boxes(&self, index: usize) -> Option<[[f32; 4]; 2]> {
        let c = self.columns.get(index)?;
        let scale = self.scale();
        let body = c.body(scale);
        Some([c.panel.field()?, c.panel.retry_rect()].map(|mut r| {
            for (i, v) in r.iter_mut().enumerate() {
                *v = *v * scale + body[i % 2];
            }
            r
        }))
    }
    pub(crate) fn refresh_encrypted(&mut self, path: &Path) {
        for i in 0..self.columns.len() {
            let c = &self.columns[i];
            if c.model.as_ref().is_some_and(|m| m.panel.encrypted())
                && crate::pane::password::same_archive(&c.path, path)
            {
                self.retry(i);
            }
        }
    }
    pub(crate) fn column_body(&self, index: usize) -> Option<[f32; 4]> {
        let c = self.columns.get(index)?;
        let mut body = c.body(self.scale());
        body[0] = body[0].max(self.rect[0]);
        body[2] = body[2].min(self.rect[2]).max(body[0]);
        Some(body)
    }
    /// Scrolls one column by `step_dip` (drag auto-scroll).
    pub(crate) fn scroll_column_by(&mut self, current: &FolderModel, index: usize, step_dip: f32) {
        self.scroll_column(current, index, step_dip);
    }

    pub(crate) fn adjacent_child(&self, path: &Path) -> Option<usize> {
        let next = self.active + 1;
        (navigation::key(self.path(next)?) == navigation::key(path)).then_some(next)
    }

    pub(crate) fn sync_options(&mut self, model: &FolderModel) {
        self.invalidate_asset_plans();
        for c in &mut self.columns {
            c.counts.clear();
            if let Some(m) = &mut c.model {
                m.set_show_hidden(model.show_hidden);
                m.set_show_file_extensions(model.show_file_extensions());
                m.set_order(model.order);
            }
        }
        self.update_path_highlights(model);
    }
    pub(crate) fn set_strings(&mut self, strings: &'static crate::strings::Strings) {
        for column in &mut self.columns {
            if let Some(model) = &mut column.model {
                model.set_strings(strings);
            }
        }
    }
    pub(crate) fn refresh_cloud(&mut self) {
        for column in &mut self.columns {
            if let Some(model) = &mut column.model {
                model.refresh_cloud();
            }
        }
    }
    pub(crate) fn refresh_git(&mut self) {
        for column in &mut self.columns {
            if let Some(model) = &mut column.model {
                model.refresh_git();
            }
        }
    }
    pub(crate) fn cloud_hover(
        &self,
        current: &FolderModel,
        point: [f32; 2],
    ) -> Option<(usize, u32, u64, oriel_fs::cloud::CloudState)> {
        let index = self.column_at(point)?;
        let column = self.columns.get(index)?;
        let model = column.model.as_ref().unwrap_or(current);
        let (_, id) = column.hit(model, point, self.scale(), self.row())?;
        Some((index, id, model.text_generation, model.cloud_state(id)?))
    }
}

fn draw_bar(frame: &Frame<'_>, bar: Bar, scale: f32, slide: f32) {
    let p = crate::theme::palette();
    let to_dip = |r: [f32; 4]| {
        [
            r[0] / scale + slide,
            r[1] / scale,
            r[2] / scale + slide,
            r[3] / scale,
        ]
    };
    frame.fill(to_dip(bar.track), p.bg_layer2.rgb);
    let r = to_dip(bar.thumb);
    frame.rounded_fill(
        [r[0] + 2.0, r[1] + 2.0, r[2] - 2.0, r[3] - 2.0],
        3.0,
        p.scrollbar_thumb.rgb,
    );
}

impl View for Miller {
    fn set_checkboxes(&mut self, enabled: bool) {
        if self.checkboxes.set(enabled) {
            self.invalidate_text();
            self.release();
        }
    }
    fn checkboxes_enabled(&self) -> bool {
        self.checkboxes.enabled
    }
    fn checkbox_rect(&self, model: &FolderModel, p: usize) -> Option<[f32; 4]> {
        let id = *self.active_model(model).indices.get(p)?;
        self.checkboxes.rect(
            self.item_rect(model, self.active, id, p)?,
            self.scale(),
            self.metrics,
            false,
        )
    }
    fn checkbox_hit(
        &self,
        model: &FolderModel,
        x: f32,
        y: f32,
    ) -> Option<crate::views::checkbox::Hit> {
        if !self.checkboxes.enabled {
            return None;
        }
        let c = self.columns.get(self.active)?;
        let (p, id) = c.hit(model, [x, y], self.scale(), self.row())?;
        crate::views::checkbox::hit(self.checkbox_rect(model, p), x, y)
            .then_some(crate::views::checkbox::Hit::Item(id))
    }
    fn checkbox_press(&mut self, model: &mut FolderModel, x: f32, y: f32) -> bool {
        let Some(crate::views::checkbox::Hit::Item(id)) = self.checkbox_hit(model, x, y) else {
            return false;
        };
        let m = self.active_model_mut(model);
        m.selection.checkbox_toggle(&m.indices, id);
        m.typeahead.clear();
        m.double_click = Default::default();
        true
    }
    fn rename_box(&self, model: &FolderModel, id: u32) -> Option<crate::views::RenameBox> {
        let c = self.columns.get(self.active)?;
        let m = c.model.as_ref().unwrap_or(model);
        let p = m.position(id)?;
        let s = self.scale();
        let top = c.bounds[1] + p as f32 * self.row() - c.y.position;
        let left = c.bounds[0]
            + (self.checkboxes.inset(self.metrics)
                + 24.0
                + crate::views::image::small_icon_dip(self.metrics))
                * s;
        crate::views::RenameBox::clipped(
            [left, top, c.body(s)[2] - 2.0 * s, top + self.row()],
            self.body(),
            self.metrics.item_font,
            2.0 * s,
            false,
        )
    }
    fn marquee_enabled(&self) -> bool {
        true
    }

    fn scroll_offset(&self) -> [f32; 2] {
        [
            0.0,
            self.columns.get(self.active).map_or(0.0, |c| c.y.position),
        ]
    }

    fn cell_rect(&self, model: &FolderModel, position: usize) -> Option<[f32; 4]> {
        if position >= model.indices.len() {
            return None;
        }
        let c = self.columns.get(self.active)?;
        let column_body = c.body(self.scale());
        let x = column_body[0] - self.body()[0];
        let y = position as f32 * self.row();
        Some([x, y, x + column_body[2] - column_body[0], y + self.row()])
    }

    fn marquee_cells(&self, model: &FolderModel, rect: [f32; 4]) -> Cells {
        let mut cells = Cells::default();
        for position in axis_range(rect[1], rect[3], 0.0, self.row(), model.indices.len()) {
            if let Some(cell) = self.cell_rect(model, position) {
                cells.visit(position, cell, rect);
            }
        }
        cells
    }

    fn content_hit(&self, model: &FolderModel, x: f32, y: f32) -> bool {
        let Some(c) = self.columns.get(self.active) else {
            return false;
        };
        let s = self.scale();
        let Some((p, id)) = c.hit(model, [x, y], s, self.row()) else {
            return false;
        };
        let top = c.bounds[1] + p as f32 * self.row() - c.y.position;
        let icon = crate::views::image::small_icon_dip(self.metrics);
        let left = c.bounds[0] + (self.checkboxes.inset(self.metrics) + 12.0) * s;
        let iy = top + (self.row() - icon * s) * 0.5;
        if scroll::contains([left, iy, left + icon * s, iy + icon * s], x, y) {
            return true;
        }
        c.rows.get(&id).is_some_and(|cached| {
            let text_x = c.bounds[0] + (self.checkboxes.inset(self.metrics) + 24.0 + icon) * s;
            scroll::contains(
                crate::views::marquee::translated(cached.name.bounds(), [text_x, top], s),
                x,
                y,
            )
        })
    }

    fn layout(&mut self, model: &FolderModel, rect: [f32; 4], dpi: u32, metrics: Metrics) {
        let scale = self.scale();
        let pinned = (self.x.position - self.max_x()).abs() < 2.0;
        let previous = self.viewport();
        self.rect = rect;
        self.dpi = dpi;
        if self.metrics.zoom != metrics.zoom {
            for column in &mut self.columns {
                if self.widths.get(&column.path).is_none() {
                    column.fitted = false;
                }
            }
        }
        self.metrics = metrics;
        let ratio = self.scale() / scale;
        self.x.jump(self.x.position * ratio, f32::MAX);
        self.spacer_end *= ratio;
        for c in &mut self.columns {
            c.y.jump(c.y.position * ratio, f32::MAX);
        }
        self.update_widths();
        if pinned && previous > self.viewport() && self.spacer_end == 0.0 {
            self.x.jump(self.max_x(), self.max_x());
        }
        self.relayout(model);
    }

    fn refresh(&mut self, model: &FolderModel) {
        self.relayout(model);
    }
    fn remap_search(&mut self, model: &FolderModel, remap: &dyn Fn(u32) -> Option<u32>) {
        if let Some(c) = self
            .columns
            .get_mut(self.current)
            .filter(|c| c.model.is_none())
        {
            c.remap_search(model, remap);
        }
        self.refresh(model);
    }

    fn body(&self) -> [f32; 4] {
        self.columns.get(self.active).map_or(self.rect, |c| {
            let mut body = c.body(self.scale());
            body[0] = body[0].max(self.rect[0]);
            body[2] = body[2].min(self.rect[2]).max(body[0]);
            body
        })
    }

    fn visible_range(&self, model: &FolderModel) -> Range<usize> {
        self.columns
            .get(self.current)
            .filter(|c| self.shown(c))
            .map_or(0..0, |c| c.visible(model.indices.len(), self.row()))
    }

    fn wheel(&mut self, model: &FolderModel, delta: i16, horizontal: bool, lines: u32, now: f64) {
        self.wheel_at(model, self.active, delta, horizontal, lines, now);
    }

    fn animating(&self) -> bool {
        // Scroll axes only: the A1 / A2 entrance runs on the window clock.
        (self.x.position - self.x.target).abs() > 0.05
            || self
                .columns
                .iter()
                .any(|c| (c.y.position - c.y.target).abs() > 0.05)
    }

    fn tick(&mut self, now: f64) -> bool {
        self.x.tick(now);
        for c in &mut self.columns {
            c.y.tick(now);
        }
        self.animating()
    }

    fn bench_scroll(&mut self, model: &FolderModel, step_dip: f32) {
        self.scroll_column(model, self.active, step_dip);
    }

    fn scroll(&self) -> f32 {
        self.columns
            .get(self.current)
            .map_or(0.0, |c| c.y.position / self.scale())
    }

    fn set_scroll(&mut self, model: &FolderModel, dip: f32) {
        let row = self.row();
        let scale = self.scale();
        if let Some(c) = self.columns.get_mut(self.current) {
            c.y.jump(dip * scale, c.max_y(model.indices.len(), row));
        }
        self.relayout(model);
    }
    fn reset_scroll_after_sort(&mut self, model: &FolderModel) {
        // Jumping to the current offsets stops all motion in place. Only the active column resets.
        self.x.jump(self.x.position, self.max_x());
        for column in &mut self.columns {
            column.y.jump(column.y.position, f32::MAX);
        }
        self.set_scroll(model, 0.0);
    }
    fn shift_scroll(&mut self, model: &FolderModel, delta: f32) {
        let row = self.row();
        let scale = self.scale();
        if let Some(c) = self.columns.get_mut(self.current) {
            c.y.shift(delta * scale, c.max_y(model.indices.len(), row));
        }
        self.relayout(model);
    }

    fn ensure_focus_visible(&mut self, model: &FolderModel) {
        let row = self.row();
        if let Some(c) = self.columns.get_mut(self.active) {
            let m = c.model.as_ref().unwrap_or(model);
            if let Some(p) = m.focus_position() {
                let height = (c.bounds[3] - c.bounds[1]).max(0.0);
                let target = scroll::keep_visible(c.y.position, height, row, p, m.indices.len());
                c.y.jump(target, c.max_y(m.indices.len(), row));
            }
        }
        self.relayout(model);
    }

    fn key_move(
        &mut self,
        model: &mut FolderModel,
        movement: Move,
        ctrl: bool,
        shift: bool,
    ) -> bool {
        if matches!(movement, Move::Left | Move::Right) {
            return false;
        }
        let body = self.body();
        let page = ((body[3] - body[1]) / self.row()) as usize;
        let active = self.active_model_mut(model);
        active
            .selection
            .move_focus(&active.indices, movement, page, ctrl, shift);
        self.ensure_focus_visible(model);
        true
    }

    fn in_body(&self, x: f32, y: f32) -> bool {
        scroll::contains(self.rect, x, y)
    }

    fn item_at(&self, model: &FolderModel, x: f32, y: f32) -> Option<Item> {
        if !self.in_body(x, y) {
            return None;
        }
        let c = self.columns.get(self.active)?;
        c.hit(model, [x, y], self.scale(), self.row())
            .map(|(_, id)| Item::Entry(id))
    }

    fn select_pointer(
        &mut self,
        model: &mut FolderModel,
        x: f32,
        y: f32,
        ctrl: bool,
        shift: bool,
    ) -> Option<Item> {
        let item = self.item_at(model, x, y);
        if let Some(Item::Entry(id)) = item {
            model.selection.click(&model.indices, id, ctrl, shift);
        } else {
            model.selection.empty_click(ctrl);
        }
        model.typeahead.clear();
        item
    }

    fn pointer_move(&mut self, model: &mut FolderModel, x: f32, y: f32) -> bool {
        self.move_pointer(model, [x, y])
    }

    fn pointer_down(&mut self, model: &mut FolderModel, x: f32, y: f32) -> PointerDown {
        let scale = self.scale();
        let row = self.row();
        for c in &mut self.columns {
            c.pressed = c.hit(model, [x, y], scale, row).map(|(_, id)| id);
        }
        PointerDown {
            capture: self.press_bar(model, [x, y]),
            sort: None,
        }
    }

    fn release(&mut self) {
        for c in &mut self.columns {
            c.pressed = None;
        }
        self.drag = None;
        self.outer_resize = None;
    }

    fn clear_hover(&mut self) -> bool {
        let mut changed = self.grip.take().is_some();
        for c in &mut self.columns {
            changed |= c.hover.take().is_some();
            changed |= c.pressed.take().is_some();
        }
        changed
    }

    fn prepare(
        &mut self,
        model: &FolderModel,
        engine: &TextEngine,
        _: &dyn Fn(u64) -> String,
        _: &str,
    ) -> windows::core::Result<()> {
        let scale = self.scale();
        let row = self.row();
        self.layouts = 0;
        self.layouts += self.checkboxes.prepare(engine, self.metrics, self.dpi)?;
        if self.auto_fit {
            let mut fitted = false;
            for c in &mut self.columns {
                if c.loaded && !c.fitted && self.widths.get(&c.path).is_none() {
                    c.width = c.measure(
                        model,
                        engine,
                        self.metrics,
                        self.checkboxes.inset(self.metrics),
                    )?;
                    c.fitted = true;
                    fitted = true;
                }
            }
            if fitted {
                self.relayout(model);
            }
        }
        let [left, _, right, _] = self.rect;
        for c in &mut self.columns {
            if c.bounds[2] > left && c.bounds[0] < right {
                self.layouts += c.prepare(
                    model,
                    engine,
                    scale,
                    self.metrics,
                    row,
                    self.checkboxes.inset(self.metrics),
                )?;
            }
        }
        Ok(())
    }

    fn layouts_created(&self) -> usize {
        self.layouts
    }

    fn draw(&self, model: &FolderModel, frame: &Frame<'_>, focus: bool, active: bool) {
        self.draw_with_drop_target(model, frame, focus, active, None);
    }
    fn draw_with_drop_target(
        &self,
        model: &FolderModel,
        frame: &Frame<'_>,
        focus: bool,
        active: bool,
        target: Option<(Option<usize>, u32)>,
    ) {
        let scale = self.scale();
        let rect = self.rect.map(|n| n / scale);
        frame.clip(rect);
        frame.fill(rect, crate::theme::palette().content.rgb);
        if self.columns.is_empty() {
            model.panel.draw(frame, focus);
        }
        for (i, c) in self
            .columns
            .iter()
            .enumerate()
            .filter(|(_, c)| self.shown(c))
        {
            let (slide, opacity) =
                self.entrance
                    .filter(|(index, _)| *index == i)
                    .map_or((0.0, 1.0), |_| {
                        let start = self.entrance_painted.get().unwrap_or_else(|| {
                            let now = Instant::now();
                            self.entrance_painted.set(Some(now));
                            now
                        });
                        entrance_visual(start.elapsed())
                    });
            c.draw(
                model,
                frame,
                self.metrics,
                self.row(),
                &self.checkboxes,
                ColumnPaint {
                    slide,
                    opacity,
                    focus: focus && i == self.active,
                    active: active && i == self.active,
                    grip: self.grip == Some(i),
                    drop_target: target.and_then(|(column, id)| (column == Some(i)).then_some(id)),
                },
            );
        }
        if let Some(bar) = self.bar {
            draw_bar(frame, bar, scale, 0.0);
        }
        frame.unclip();
    }
}
