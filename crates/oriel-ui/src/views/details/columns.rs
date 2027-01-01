//! Details columns (03 §5.2–§5.5): the column set, user preferences (order,
//! visibility, widths) with their legacy `DetailsViewSort` settings format, and
//! the physical pixel layout. Widths are DIP in `Preferences` and physical px in
//! `Layout`; rounded edges are converted to DIPs only for drawing.
use crate::pane::group::GroupBy;
use oriel_core::settings::Settings;
use oriel_fs::SortColumn;
use std::{cell::RefCell, rc::Rc};

pub const COUNT: usize = 8;
/// Settings object holding the column layout (legacy composite value name).
pub const SETTINGS_OBJECT: &str = "DetailsViewSort";
const KEY_ORDER: &str = "ColumnOrder";
const KEY_WIDTHS: &str = "ColumnWidths";
const KEY_GIT_WANTED: &str = "GitColumnWanted";
const KEY_GROUP_BY: &str = "ExplicitGroupBy";
/// Upper bound of a double-click autofit (DIP).
pub const AUTOFIT_MAX: f32 = 800.0;
/// Half width of the divider grab zone (DIP, the spec's 8 px drag area).
const GRAB: f32 = 4.0;

// The first four priorities are user-specified, independent of display order.
pub(super) const SHRINK_ORDER: [Column; COUNT] = [
    Column::Name,
    Column::Size,
    Column::Type,
    Column::Modified,
    Column::Location,
    Column::ColorTag,
    Column::CloudStatus,
    Column::Git,
];

#[derive(Clone, Copy)]
pub(super) enum WidthMode {
    /// Normal layout fits preferred widths in this pane's current shrink order.
    Fit([Column; COUNT]),
    /// During a divider drag, use the physical pixel widths on screen at press
    /// time, updated only for the column following the pointer.
    Resize([f32; COUNT]),
}

/// Discriminants index every per-column array (`Layout::widths`, row caches).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Column {
    Name,
    Modified,
    Type,
    Size,
    Location,
    CloudStatus,
    ColorTag,
    Git,
}
impl Column {
    pub const ALL: [Column; COUNT] = [
        Column::Name,
        Column::Modified,
        Column::Type,
        Column::Size,
        Column::Location,
        Column::CloudStatus,
        Column::ColorTag,
        Column::Git,
    ];
    /// Spec 03 §5.2 default order.
    pub const DEFAULT_ORDER: [Column; COUNT] = [
        Column::Name,
        Column::CloudStatus,
        Column::ColorTag,
        Column::Location,
        Column::Modified,
        Column::Type,
        Column::Size,
        Column::Git,
    ];
    pub fn index(self) -> usize {
        self as usize
    }
    /// Persisted id (legacy names).
    pub fn id(self) -> &'static str {
        match self {
            Column::Name => "Name",
            Column::Modified => "DateModified",
            Column::Type => "Type",
            Column::Size => "Size",
            Column::Location => "Location",
            Column::CloudStatus => "CloudStatus",
            Column::ColorTag => "ColorTag",
            Column::Git => "Git",
        }
    }
    pub fn from_id(id: &str) -> Option<Column> {
        Column::ALL.into_iter().find(|c| c.id() == id)
    }
    /// Default width in DIP (Name stretches; Location's initial width when shown).
    pub fn default_width(self) -> f32 {
        match self {
            Column::Name => 0.0,
            Column::Modified => 200.0,
            Column::Type => 150.0,
            Column::Size => 100.0,
            Column::Location => 180.0,
            Column::CloudStatus => 72.0,
            Column::ColorTag => 130.0,
            Column::Git => 50.0,
        }
    }
    pub fn min_width(self) -> f32 {
        match self {
            Column::Name => 140.0,
            Column::Modified => 80.0,
            Column::Type | Column::Size => 50.0,
            Column::Location => 100.0,
            Column::CloudStatus | Column::Git => 40.0,
            Column::ColorTag => 60.0,
        }
    }
    /// Header click sorts (03 §7.2: CloudStatus / ColorTag never sort).
    pub fn sortable(self) -> bool {
        !matches!(self, Column::CloudStatus | Column::ColorTag)
    }
    /// The header menu can show / hide it (Location follows search results only).
    pub fn toggleable(self) -> bool {
        self != Column::Location
    }
    /// The model sort key; Location and Git sort once their data exists.
    pub fn sort_column(self) -> Option<SortColumn> {
        match self {
            Column::Name => Some(SortColumn::Name),
            Column::Modified => Some(SortColumn::Modified),
            Column::Type => Some(SortColumn::Type),
            Column::Size => Some(SortColumn::Size),
            Column::Git => Some(SortColumn::Git),
            _ => None,
        }
    }
    pub fn from_sort(column: SortColumn) -> Column {
        match column {
            SortColumn::Name => Column::Name,
            SortColumn::Modified => Column::Modified,
            SortColumn::Type => Column::Type,
            SortColumn::Size => Column::Size,
            SortColumn::Git => Column::Git,
        }
    }
    fn visible_key(self) -> Option<&'static str> {
        Some(match self {
            Column::Name => "NameColumnVisible",
            Column::CloudStatus => "CloudStatusColumnVisible",
            Column::ColorTag => "ColorTagColumnVisible",
            Column::Modified => "DateColumnVisible",
            Column::Type => "TypeColumnVisible",
            Column::Size => "SizeColumnVisible",
            Column::Git => "GitColumnVisible",
            Column::Location => return None,
        })
    }
}

/// C# `Math.Round` (banker's rounding), as the legacy settings were written.
fn round_even(v: f32) -> f32 {
    v.round_ties_even()
}

/// User column preferences, shared by every Details instance (03 §5.2).
#[derive(Clone, Debug, PartialEq)]
pub struct Preferences {
    order: [Column; COUNT],
    visible: [bool; COUNT],
    /// DIP; hidden columns keep their widths. Name's entry is unused (see `name_width`).
    widths: [f32; COUNT],
    /// `None` = Name stretches (`*`); `Some` once a resize / autofit froze it.
    name_width: Option<f32>,
    /// The Git column's "want to show" switch (shown only in repositories, later).
    pub git_wanted: bool,
    /// Hook for recursive search results: shows the Location column.
    pub search_results: bool,
    /// Set only on the pane's layout copy, never on the shared preferences.
    pub(super) cloud_folder: bool,
    /// Details grouping (03 §8), global like the columns.
    pub group_by: GroupBy,
}
impl Default for Preferences {
    fn default() -> Self {
        let mut visible = [false; COUNT];
        for c in [
            Column::Name,
            Column::CloudStatus,
            Column::Modified,
            Column::Type,
            Column::Size,
            Column::ColorTag,
        ] {
            visible[c.index()] = true;
        }
        Self {
            order: Column::DEFAULT_ORDER,
            visible,
            widths: Column::ALL.map(Column::default_width),
            name_width: None,
            git_wanted: true,
            search_results: false,
            cloud_folder: false,
            group_by: GroupBy::None,
        }
    }
}
impl Preferences {
    /// Columns that exist in this milestone. Git keeps its
    /// persisted flags but are not laid out or offered until their milestones;
    /// Location appears for virtual result sets.
    pub fn available(&self, column: Column) -> bool {
        match column {
            Column::Name
            | Column::Modified
            | Column::Type
            | Column::Size
            | Column::ColorTag
            | Column::CloudStatus => true,
            Column::Location => self.search_results,
            Column::Git => true,
        }
    }
    pub fn order(&self) -> &[Column; COUNT] {
        &self.order
    }
    /// Available and switched on, before the pane's display-only filter.
    pub fn is_visible(&self, column: Column) -> bool {
        self.available(column) && (column == Column::Location || self.visible[column.index()])
    }
    pub fn name_frozen(&self) -> bool {
        self.name_width.is_some()
    }
    /// Width in DIP (Name: the frozen width, if any).
    pub fn width(&self, column: Column) -> Option<f32> {
        if column == Column::Name {
            self.name_width
        } else {
            Some(self.widths[column.index()])
        }
    }
    pub fn layout(&self, viewport: f32, dpi: u32, row_dip: f32) -> Layout {
        self.layout_with(viewport, dpi, row_dip, WidthMode::Fit(SHRINK_ORDER))
    }
    pub(super) fn visible_columns(&self) -> Vec<Column> {
        let mut visible: Vec<Column> = self
            .order
            .iter()
            .copied()
            .filter(|&c| self.is_visible(c))
            .filter(|&c| c != Column::CloudStatus || (self.cloud_folder && !self.search_results))
            .collect();
        if visible.is_empty() {
            visible.push(Column::Name);
        }
        visible
    }
    fn preferred_widths(&self, visible: &[Column], scale: f32) -> [f32; COUNT] {
        let mut widths = [0.0; COUNT];
        for &c in visible {
            let dip = self.width(c).unwrap_or(c.min_width());
            widths[c.index()] = (dip.max(c.min_width()) * scale).round();
        }
        widths
    }
    pub(super) fn layout_with(
        &self,
        viewport: f32,
        dpi: u32,
        row_dip: f32,
        mode: WidthMode,
    ) -> Layout {
        let scale = dpi.max(96) as f32 / 96.0;
        let gap = (2.0 * scale).round();
        let visible = self.visible_columns();
        let gaps = gap * (visible.len() - 1) as f32;
        let (widths, total, shrunk) = match mode {
            WidthMode::Resize(widths) => (widths, widths.iter().sum::<f32>() + gaps, false),
            WidthMode::Fit(order) => {
                let mut widths = self.preferred_widths(&visible, scale);
                let mut total = widths.iter().sum::<f32>() + gaps;
                let shrunk = total > viewport;
                if shrunk {
                    let minima = order
                        .into_iter()
                        .map(|c| (c.index(), (c.min_width() * scale).round()));
                    total = shrink_to_fit(&mut widths, total, viewport, minima);
                } else if self.name_width.is_none() && visible.contains(&Column::Name) {
                    widths[Column::Name.index()] += viewport - total;
                    total = viewport;
                }
                (widths, total, shrunk)
            }
        };

        let mut starts = [0.0; COUNT];
        let mut x = 0.0;
        for &c in &visible {
            starts[c.index()] = x;
            x += widths[c.index()] + gap;
        }
        Layout {
            total,
            shrunk,
            visible,
            widths,
            starts,
            row_height: (row_dip * scale).round(),
            gap,
            scale,
        }
    }
    /// Resize start: a stretching Name becomes fixed at its current width; the
    /// spare space then belongs to the filler (03 §5.3).
    pub fn freeze_name(&mut self, layout: &Layout, scale: f32) {
        if self.name_width.is_none() && layout.visible.contains(&Column::Name) {
            self.name_width = Some(layout.widths[0] / scale.max(1.0));
        }
    }
    /// `round(max(min, width))` in DIP; returns whether it changed.
    pub fn set_width(&mut self, column: Column, dip: f32) -> bool {
        if !dip.is_finite() {
            return false;
        }
        let width = dip.max(column.min_width()).round();
        if column == Column::Name {
            return self.name_width.replace(width) != Some(width);
        }
        std::mem::replace(&mut self.widths[column.index()], width) != width
    }
    /// Moves `source` before / after `target` (03 §5.4); false when nothing changes.
    pub fn move_column(&mut self, source: Column, target: Column, after: bool) -> bool {
        if source == target {
            return false;
        }
        let before = self.order;
        let mut order: Vec<Column> = self
            .order
            .iter()
            .copied()
            .filter(|&c| c != source)
            .collect();
        let Some(at) = order.iter().position(|&c| c == target) else {
            return false;
        };
        order.insert(at + usize::from(after), source);
        self.order.copy_from_slice(&order);
        self.order != before
    }
    fn checked_count(&self) -> usize {
        self.order
            .iter()
            .filter(|&&c| c.toggleable() && self.is_visible(c))
            .count()
    }
    /// Keep at least one user switch on, independent of the current folder.
    pub fn toggle(&mut self, column: Column) -> bool {
        if !column.toggleable() || !self.available(column) {
            return false;
        }
        let shown = self.is_visible(column);
        if shown && self.checked_count() <= 1 {
            return false;
        }
        self.visible[column.index()] = !shown;
        true
    }
    /// Menu rows: (column, checked, enabled) for every switchable available column.
    pub fn menu_columns(&self) -> Vec<(Column, bool, bool)> {
        let visible = self.checked_count();
        self.order
            .iter()
            .copied()
            .filter(|&c| c.toggleable() && self.available(c))
            .map(|c| {
                let checked = self.is_visible(c);
                (c, checked, !(checked && visible <= 1))
            })
            .collect()
    }
    pub fn load(settings: &Settings) -> Self {
        let mut p = Self::default();
        if let Some(text) = settings.object_string(SETTINGS_OBJECT, KEY_ORDER) {
            p.order = parse_order(text);
        }
        if let Some(text) = settings.object_string(SETTINGS_OBJECT, KEY_WIDTHS) {
            for (column, width) in parse_widths(text) {
                let width = width.max(column.min_width());
                if column == Column::Name {
                    p.name_width = Some(width);
                } else {
                    p.widths[column.index()] = width;
                }
            }
        }
        for c in Column::ALL {
            if let Some(v) = c
                .visible_key()
                .and_then(|key| settings.object_bool(SETTINGS_OBJECT, key))
            {
                p.visible[c.index()] = v;
            }
        }
        if let Some(v) = settings.object_bool(SETTINGS_OBJECT, KEY_GIT_WANTED) {
            p.git_wanted = v;
        }
        if let Some(g) = settings
            .object_string(SETTINGS_OBJECT, KEY_GROUP_BY)
            .and_then(GroupBy::from_id)
        {
            p.group_by = g;
        }
        if !Column::ALL
            .iter()
            .any(|&c| c != Column::Location && p.is_visible(c))
        {
            p.visible[Column::Name.index()] = true;
        }
        p
    }
    pub fn save(&self, settings: &mut Settings) {
        let order: Vec<&str> = self.order.iter().map(|c| c.id()).collect();
        settings.set_object_string(SETTINGS_OBJECT, KEY_ORDER, &order.join(","));
        let widths: Vec<String> = self
            .order
            .iter()
            .filter(|c| c.toggleable() || **c == Column::Location)
            .filter_map(|&c| {
                let w = round_even(self.width(c)?);
                (w > 0.0).then(|| format!("{}={}", c.id(), w))
            })
            .collect();
        settings.set_object_string(SETTINGS_OBJECT, KEY_WIDTHS, &widths.join(";"));
        for c in Column::ALL {
            if let Some(key) = c.visible_key() {
                settings.set_object_bool(SETTINGS_OBJECT, key, self.visible[c.index()]);
            }
        }
        settings.set_object_bool(SETTINGS_OBJECT, KEY_GIT_WANTED, self.git_wanted);
        settings.set_object_string(SETTINGS_OBJECT, KEY_GROUP_BY, self.group_by.id());
    }
}

/// Unknown and duplicate ids are dropped; missing columns follow in default order.
pub fn parse_order(text: &str) -> [Column; COUNT] {
    let mut order: Vec<Column> = Vec::with_capacity(COUNT);
    for c in text.split(',').filter_map(|id| Column::from_id(id.trim())) {
        if !order.contains(&c) {
            order.push(c);
        }
    }
    for c in Column::DEFAULT_ORDER {
        if !order.contains(&c) {
            order.push(c);
        }
    }
    let mut out = Column::DEFAULT_ORDER;
    out.copy_from_slice(&order);
    out
}
/// `Name=320;Size=100`: known switchable columns, finite values > 0, rounded.
pub fn parse_widths(text: &str) -> Vec<(Column, f32)> {
    text.split(';')
        .filter_map(|pair| {
            let (id, value) = pair.split_once('=')?;
            let column =
                Column::from_id(id.trim()).filter(|c| c.toggleable() || *c == Column::Location)?;
            let width = round_even(value.trim().parse::<f32>().ok()?);
            (width.is_finite() && width > 0.0).then_some((column, width))
        })
        .collect()
}

/// Narrow columns in order until they fit or reach their minima. Return the final total including gaps.
pub(crate) fn shrink_to_fit(
    widths: &mut [f32],
    mut total: f32,
    viewport: f32,
    minima: impl Iterator<Item = (usize, f32)>,
) -> f32 {
    for (index, minimum) in minima {
        let width = &mut widths[index];
        if *width <= minimum {
            continue;
        }
        let other = total - *width;
        if other + minimum <= viewport {
            // Keep the exact viewport edge. Re-summing a fractional width and
            // a trailing gap can round up and create a spurious scrollbar.
            *width = viewport - other;
            return viewport;
        }
        *width = minimum;
        total = other + minimum;
    }
    total
}

/// Physical pixel layout of the visible columns; arrays are indexed by `Column`.
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    /// Visible columns in display order.
    pub visible: Vec<Column>,
    pub widths: [f32; COUNT],
    pub starts: [f32; COUNT],
    /// Right edge of the last visible column (the filler takes the rest).
    pub total: f32,
    /// Preferred widths exceeded the viewport, even with a stretching Name at minimum.
    pub(super) shrunk: bool,
    pub row_height: f32,
    pub gap: f32,
    pub scale: f32,
}
impl Default for Layout {
    fn default() -> Self {
        Preferences::default().layout(0.0, 96, 28.0)
    }
}
impl Layout {
    pub fn width(&self, column: Column) -> f32 {
        self.widths[column.index()]
    }
    pub fn start(&self, column: Column) -> f32 {
        self.starts[column.index()]
    }
    pub fn shows(&self, column: Column) -> bool {
        self.visible.contains(&column)
    }
    /// Column under content x (dividers count as the column to their left).
    pub fn hit(&self, x: f32) -> Option<Column> {
        self.visible
            .iter()
            .copied()
            .find(|&c| x >= self.start(c) && x < self.start(c) + self.width(c) + self.gap)
    }
    /// Divider (right edge of a visible column) within the grab zone of content x.
    pub fn divider_at(&self, x: f32) -> Option<Column> {
        let grab = GRAB * self.scale;
        self.visible
            .iter()
            .copied()
            .map(|c| {
                (
                    c,
                    (x - (self.start(c) + self.width(c) + self.gap * 0.5)).abs(),
                )
            })
            .filter(|&(_, d)| d <= grab)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(c, _)| c)
    }
    /// Drop target of a header drag at content x: (target column, insert after).
    pub fn drop_target(&self, x: f32) -> Option<(Column, bool)> {
        let first = *self.visible.first()?;
        let last = *self.visible.last()?;
        let column = self
            .hit(x)
            .unwrap_or(if x < self.start(first) { first } else { last });
        Some((column, x >= self.start(column) + self.width(column) * 0.5))
    }
}

/// One `Preferences` per process for every Details instance (03 §5.2 broadcast).
/// Views compare `generation` with the one they laid out.
#[derive(Debug, Default)]
pub struct SharedState {
    pub prefs: Preferences,
    pub generation: u64,
}
pub type Shared = Rc<RefCell<SharedState>>;
pub fn shared(prefs: Preferences) -> Shared {
    Rc::new(RefCell::new(SharedState {
        prefs,
        generation: 1,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shrink_one_pixel_at_a_time_in_priority_order() {
        use Column::*;
        let order = [
            Name,
            Size,
            Type,
            Modified,
            Location,
            ColorTag,
            CloudStatus,
            Git,
        ];
        for dpi in [96, 120, 144, 192] {
            let scale = dpi as f32 / 96.;
            for search_results in [false, true] {
                for frozen in [false, true] {
                    let mut prefs = Preferences {
                        search_results,
                        cloud_folder: true,
                        ..Default::default()
                    };
                    prefs.toggle(Git);
                    if frozen {
                        prefs.set_width(Name, 320.);
                    }
                    let wide = prefs.layout(1400. * scale, dpi, 28.);
                    let mut expected = wide.widths;
                    let mut total = wide.total;
                    for viewport in (0..total as u32).rev() {
                        for column in order {
                            let width = &mut expected[column.index()];
                            if *width > (column.min_width() * scale).round() {
                                *width -= 1.;
                                total -= 1.;
                                break;
                            }
                        }
                        let layout = prefs.layout(viewport as f32, dpi, 28.);
                        assert_eq!(layout.widths, expected, "dpi={dpi}, viewport={viewport}");
                        assert_eq!(layout.total, total);
                    }
                }
            }
        }
    }

    #[test]
    fn fractional_viewport_does_not_round_up_at_the_trailing_gap() {
        let width = 512_f32.next_down();
        let layout = Preferences::default().layout(width, 96, 28.);
        assert_eq!(layout.total, width);
    }

    #[test]
    fn cloud_status_layout_preserves_menu_and_saved_preferences() {
        let mut p = Preferences::default();
        assert!(p.set_width(Column::CloudStatus, 93.0));
        assert!(p.move_column(Column::CloudStatus, Column::Size, true));
        let mut before = Settings::default();
        p.save(&mut before);
        let local = p.layout(760.0, 96, 28.0);
        assert!(!local.shows(Column::CloudStatus));
        assert_eq!(local.width(Column::CloudStatus), 0.0);
        assert!(p
            .menu_columns()
            .contains(&(Column::CloudStatus, true, true)));
        p.cloud_folder = true;
        let cloud = p.layout(760.0, 96, 28.0);
        assert_eq!(cloud.visible.last(), Some(&Column::CloudStatus));
        assert_eq!(cloud.width(Column::CloudStatus), 93.0);
        assert_eq!(cloud.hit(cloud.total - 10.0), Some(Column::CloudStatus));
        p.cloud_folder = false;
        let mut after = Settings::default();
        p.save(&mut after);
        for key in [KEY_ORDER, KEY_WIDTHS] {
            assert_eq!(
                before.object_string(SETTINGS_OBJECT, key),
                after.object_string(SETTINGS_OBJECT, key)
            );
        }
        assert_eq!(
            after.object_bool(SETTINGS_OBJECT, "CloudStatusColumnVisible"),
            Some(true)
        );
        assert!(p.toggle(Column::CloudStatus));
        assert!(p
            .menu_columns()
            .contains(&(Column::CloudStatus, false, true)));
        p.cloud_folder = true;
        assert!(!p.layout(760.0, 96, 28.0).shows(Column::CloudStatus));
        assert!(p.toggle(Column::CloudStatus));
        assert!(p.layout(760.0, 96, 28.0).shows(Column::CloudStatus));
    }

    #[test]
    fn cloud_status_only_falls_back_to_name_without_checking_it() {
        let mut p = Preferences::default();
        for c in [
            Column::Name,
            Column::ColorTag,
            Column::Modified,
            Column::Type,
            Column::Size,
        ] {
            assert!(p.toggle(c));
        }
        assert_eq!(p.layout(760.0, 96, 28.0).visible, [Column::Name]);
        assert!(p.menu_columns().contains(&(Column::Name, false, true)));
        assert!(p
            .menu_columns()
            .contains(&(Column::CloudStatus, true, false)));
        p.cloud_folder = true;
        assert_eq!(p.layout(760.0, 96, 28.0).visible, [Column::CloudStatus]);
        p.search_results = true;
        assert_eq!(p.layout(760.0, 96, 28.0).visible, [Column::Location]);
        assert!(!p.toggle(Column::CloudStatus));
    }

    #[test]
    fn default_layout_stretches_name_at_every_dpi() {
        for dpi in [96, 144, 192] {
            let s = dpi as f32 / 96.0;
            let l = Preferences::default().layout(1000.0 * s, dpi, 28.0);
            assert_eq!(
                l.visible,
                [
                    Column::Name,
                    Column::ColorTag,
                    Column::Modified,
                    Column::Type,
                    Column::Size
                ]
            );
            assert_eq!(l.width(Column::ColorTag), 130.0 * s);
            assert_eq!(l.widths[1..4], [200.0 * s, 150.0 * s, 100.0 * s]);
            assert_eq!(l.total, 1000.0 * s);
            assert_eq!(l.gap, 2.0 * s);
            assert_eq!(l.start(Column::Size) + l.width(Column::Size), l.total);
        }
    }
    #[test]
    fn widths_clamp_and_hidden_columns_keep_their_width() {
        let mut p = Preferences::default();
        assert!(p.set_width(Column::Type, 10.0));
        assert_eq!(p.width(Column::Type), Some(50.0));
        assert!(!p.set_width(Column::Type, 49.0));
        assert!(!p.set_width(Column::Type, f32::NAN));
        assert!(p.set_width(Column::Size, 120.4));
        assert_eq!(p.width(Column::Size), Some(120.0));
        assert!(p.toggle(Column::Size));
        let l = p.layout(800.0, 96, 28.0);
        assert!(!l.shows(Column::Size));
        assert_eq!(l.width(Column::Size), 0.0);
        assert!(p.toggle(Column::Size));
        assert_eq!(p.layout(800.0, 96, 28.0).width(Column::Size), 120.0);
        // A frozen Name is clamped to its minimum too.
        p.set_width(Column::Name, 20.0);
        assert_eq!(p.width(Column::Name), Some(140.0));
    }
    #[test]
    fn dividers_and_drop_targets() {
        let l = Preferences::default().layout(1000.0, 96, 28.0);
        let name_edge = l.width(Column::Name) + 1.0;
        assert_eq!(l.divider_at(name_edge), Some(Column::Name));
        assert_eq!(l.divider_at(name_edge + 4.0), Some(Column::Name));
        assert_eq!(l.divider_at(name_edge + 6.0), None);
        assert_eq!(l.divider_at(l.total + 1.0), Some(Column::Size));
        assert_eq!(l.hit(l.start(Column::Type) + 1.0), Some(Column::Type));
        let mid = l.start(Column::Type) + l.width(Column::Type) * 0.5;
        assert_eq!(l.drop_target(mid - 1.0), Some((Column::Type, false)));
        assert_eq!(l.drop_target(mid + 1.0), Some((Column::Type, true)));
        assert_eq!(l.drop_target(5000.0), Some((Column::Size, true)));
    }
    #[test]
    fn reorder_rules() {
        let mut p = Preferences::default();
        assert!(!p.move_column(Column::Size, Column::Size, true));
        assert!(p.move_column(Column::Size, Column::Name, false));
        assert_eq!(p.order()[0], Column::Size);
        assert!(!p.move_column(Column::Size, Column::Name, false));
        assert!(p.move_column(Column::Name, Column::Git, true));
        assert_eq!(p.order()[COUNT - 1], Column::Name);
        let l = p.layout(1000.0, 96, 28.0);
        assert_eq!(
            l.visible,
            [
                Column::Size,
                Column::ColorTag,
                Column::Modified,
                Column::Type,
                Column::Name
            ]
        );
        assert_eq!(l.start(Column::Size), 0.0);
    }
    #[test]
    fn toggle_and_menu_rules() {
        let mut p = Preferences::default();
        assert!(!p.is_visible(Column::Git), "Git is hidden by default");
        assert!(p.toggle(Column::Git));
        assert!(p.toggle(Column::Git));
        assert!(!p.toggle(Column::Location));
        let menu = p.menu_columns();
        assert_eq!(menu.len(), 7);
        assert!(p.is_visible(Column::CloudStatus));
        assert!(!Column::CloudStatus.sortable());
        assert!(p.toggle(Column::CloudStatus));
        assert!(p.is_visible(Column::ColorTag));
        assert!(!Column::ColorTag.sortable());
        assert!(p.toggle(Column::ColorTag));
        for c in [Column::Name, Column::Type, Column::Size] {
            assert!(p.toggle(c));
        }
        assert_eq!(
            p.menu_columns(),
            [
                (Column::Name, false, true),
                (Column::CloudStatus, false, true),
                (Column::ColorTag, false, true),
                (Column::Modified, true, false),
                (Column::Type, false, true),
                (Column::Size, false, true),
                (Column::Git, false, true),
            ]
        );
        assert!(!p.toggle(Column::Modified));
        // Name hidden: the filler takes the spare space.
        let l = p.layout(1000.0, 96, 28.0);
        assert_eq!(l.total, 200.0);
        p.search_results = true;
        assert!(p.layout(1000.0, 96, 28.0).shows(Column::Location));
    }
    #[test]
    fn settings_parsing_drops_garbage_and_rounds_like_csharp() {
        assert_eq!(parse_order(""), Column::DEFAULT_ORDER);
        let order = parse_order(" Git ,x,,Git,Name");
        assert_eq!(order[..3], [Column::Git, Column::Name, Column::CloudStatus]);
        assert_eq!(
            parse_widths("Size=94.5;Type=95.5;Location=300;Name=NaN;Git=-3;Bad;Name=inf;=4"),
            [
                (Column::Size, 94.0),
                (Column::Type, 96.0),
                (Column::Location, 300.0)
            ]
        );
        let mut settings = Settings::default();
        settings.set_object_string(SETTINGS_OBJECT, KEY_WIDTHS, "Name=20;Size=10");
        settings.set_object_bool(SETTINGS_OBJECT, "ColorTagColumnVisible", false);
        settings.set_object_bool(SETTINGS_OBJECT, "CloudStatusColumnVisible", false);
        settings.set_object_bool(SETTINGS_OBJECT, "NameColumnVisible", false);
        settings.set_object_bool(SETTINGS_OBJECT, "DateColumnVisible", false);
        settings.set_object_bool(SETTINGS_OBJECT, "TypeColumnVisible", false);
        settings.set_object_bool(SETTINGS_OBJECT, "SizeColumnVisible", false);
        let p = Preferences::load(&settings);
        assert_eq!(p.width(Column::Name), Some(140.0));
        assert_eq!(p.width(Column::Size), Some(50.0));
        assert!(p.is_visible(Column::Name), "no visible column forces Name");
        let mut out = Settings::default();
        p.save(&mut out);
        assert_eq!(Preferences::load(&out), p);
        assert!(out
            .object_string(SETTINGS_OBJECT, KEY_WIDTHS)
            .unwrap()
            .starts_with("Name=140;"));
    }
}
