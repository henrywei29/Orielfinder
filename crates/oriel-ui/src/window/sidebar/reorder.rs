//! Window timer 60 runs only during a sidebar reorder (same 16 ms cadence as marquee).
use super::*;
use oriel_core::sidebar_order;
use std::path::PathBuf;

pub(super) const TIMER: usize = 60;
pub(super) const RELEASE: usize = 2;
const SECTIONS: &str = "SidebarSectionOrderJson";
const LABELS: &str = "SidebarLabelOrderJson";
const DRIVES: &str = "SidebarDriveOrderJson";
const CLOUD: &str = "SidebarCloudOrderJson";
const NETWORK: &str = "SidebarNetworkOrderJson";

fn saved<'a>(settings: &'a Settings, key: &str) -> &'a str {
    settings.string_value(key).unwrap_or("[]")
}

pub(super) fn sections(settings: &Settings) -> [Section; 5] {
    let mut result = Section::ALL;
    sidebar_order::apply(&mut result, saved(settings, SECTIONS), |s| s.name().into());
    result
}
pub(super) fn labels(settings: &Settings) -> [u8; 7] {
    let mut result = [0, 1, 2, 3, 4, 5, 6];
    sidebar_order::apply(&mut result, saved(settings, LABELS), |&i| {
        COLORS[i as usize].as_str().into()
    });
    result
}

fn drive_id(s: Section, d: &DriveInfo) -> String {
    let root = d.root.to_string_lossy();
    if s == Section::Network && root.contains("://") {
        let connection = network::saved_for_path(&d.root);
        sidebar_order::network_id(&root, connection.as_ref().map(|c| c.id.as_str()))
    } else {
        root.into_owned()
    }
}
fn drive_key(s: Section) -> &'static str {
    match s {
        Section::Cloud => CLOUD,
        Section::Network => NETWORK,
        _ => DRIVES,
    }
}
pub(super) fn order_drives(settings: &Settings, s: Section, drives: &mut [DriveInfo]) {
    sidebar_order::apply(drives, saved(settings, drive_key(s)), |d| drive_id(s, d));
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Target {
    from: usize,
    to: usize,
    pub line: f32,
}
pub(super) struct Drag {
    pub source: SideHit,
    point: [f32; 2],
    pub target: Option<Target>,
    roots: Vec<usize>,
    #[cfg(not(feature = "release"))]
    pub timer_armed: bool,
}

// A gap inside an expanded subtree belongs after the subtree.
fn root_slot(roots: &[usize], rows: usize, slot: usize) -> (usize, usize) {
    let at = roots.partition_point(|&row| row < slot);
    (at, roots.get(at).copied().unwrap_or(rows))
}

impl Drag {
    fn landing(&self, side: &SidebarState, l: &SidebarLayout) -> Option<Target> {
        if !l.in_viewport(self.point) {
            return None;
        }
        let y = self.point[1];
        let s = self.source.section()?;
        let (from, slot, line) = if let Some(i) = self.source.index() {
            let (from, count) = match s {
                Section::Favorites => (i, side.favorites.rows.len()),
                Section::Labels => (
                    side.show.labels.iter().position(|&x| x as usize == i)?,
                    COLORS.len(),
                ),
                Section::Drives => (i, side.drives.len()),
                Section::Cloud => (i, side.cloud_drives.len()),
                Section::Network => (i, side.network_drives.len()),
            };
            let (slot, line) = l.item_slot(s, count, from, y)?;
            if s == Section::Favorites {
                let from = self.roots.binary_search(&i).ok()?;
                let (at, row) = root_slot(&self.roots, count, slot);
                let line = if row == count {
                    l.block(s)?[3]
                } else {
                    l.rect(SideHit::Favorite(row))?[1]
                };
                (from, at, line)
            } else {
                (from, slot, line)
            }
        } else {
            let from = l.visible_sections().position(|x| x == s)?;
            let (at, line) = l.section_slot(s, y)?;
            (from, at, line)
        };
        let to = slot - usize::from(slot > from);
        (to != from).then_some(Target { from, to, line })
    }
}

fn merged_sections(previous: &str, all: [Section; 5], visible: &[String]) -> String {
    // Even an empty or partial preference must reserve slots for hidden sections.
    let full = sidebar_order::merge(previous, &all.map(|s| s.name().to_owned()));
    sidebar_order::merge(&full, visible)
}

#[derive(PartialEq)]
pub(super) enum SourceSnapshot {
    Header {
        order: [Section; 5],
        visible: Vec<Section>,
        expanded: bool,
    },
    Favorites(Vec<(PathBuf, usize)>),
    Labels([u8; 7]),
    Roots(Vec<PathBuf>),
    Fixed(SideHit),
}

impl SidebarState {
    // Only collect identities while a button is held. Geometry, captions and
    // free space may change without changing the meaning of the source index.
    pub(super) fn source_snapshot(&self) -> Option<SourceSnapshot> {
        let hit = self
            .drag
            .as_ref()
            .map(|d| d.source)
            .or_else(|| self.press.as_ref()?.hit)?;
        if !self.visible {
            return None;
        }
        let layout = self.layout(0.);
        layout.rect(hit)?;
        let roots = |rows: &[DriveInfo]| {
            SourceSnapshot::Roots(rows.iter().map(|d| d.root.clone()).collect())
        };
        Some(match hit {
            SideHit::Favorite(_) => SourceSnapshot::Favorites(
                self.favorites
                    .rows
                    .iter()
                    .map(|r| (r.folder.path.clone(), r.depth))
                    .collect(),
            ),
            SideHit::ColorLabel(_) => SourceSnapshot::Labels(self.show.labels),
            SideHit::Drive(_) => roots(&self.drives),
            SideHit::Cloud(_) => roots(&self.cloud_drives),
            SideHit::Network(_) => roots(&self.network_drives),
            _ => {
                let Some(section) = hit.section() else {
                    return Some(SourceSnapshot::Fixed(hit));
                };
                let expanded = match section {
                    Section::Favorites => true,
                    Section::Labels => self.show.labels_expanded,
                    Section::Drives => self.expanded,
                    Section::Cloud => self.show.cloud_expanded,
                    Section::Network => self.show.network_expanded,
                };
                SourceSnapshot::Header {
                    order: self.show.sections,
                    visible: layout.visible_sections().collect(),
                    expanded,
                }
            }
        })
    }

    pub(super) fn source_changed(&self, before: &Option<SourceSnapshot>) -> bool {
        let Some(before) = before else { return false };
        let Some(after) = self.source_snapshot() else {
            return true;
        };
        match (before, &after) {
            (
                SourceSnapshot::Header {
                    order,
                    visible,
                    expanded,
                },
                SourceSnapshot::Header {
                    order: new_order,
                    visible: new_visible,
                    expanded: now,
                },
            ) => order != new_order || visible != new_visible || (*expanded && !*now),
            _ => *before != after,
        }
    }

    fn begin_reorder(
        &mut self,
        point: [i32; 2],
        threshold: (i32, i32),
        hit: Option<SideHit>,
    ) -> bool {
        let Some(p) = &self.press else { return false };
        let Some(source) = p.hit else { return false };
        if p.middle
            || source.section().is_none()
            || hit == Some(source)
            || ((point[0] - p.start[0]).abs() <= threshold.0
                && (point[1] - p.start[1]).abs() <= threshold.1)
        {
            return false;
        }
        let mut roots = Vec::new();
        if let SideHit::Favorite(i) = source {
            if self.favorites.rows.get(i).is_none_or(|r| r.depth != 0) {
                return false;
            }
            roots = self
                .favorites
                .rows
                .iter()
                .enumerate()
                .filter_map(|(i, r)| (r.depth == 0).then_some(i))
                .collect();
        }
        self.press = None;
        self.drag = Some(Drag {
            source,
            point: [0.; 2],
            target: None,
            roots,
            #[cfg(not(feature = "release"))]
            timer_armed: false,
        });
        true
    }
    fn finish_reorder(&mut self, commit: bool) -> Option<(SideHit, Option<Target>)> {
        let drag = self.drag.take()?;
        Some((drag.source, drag.target.filter(|_| commit)))
    }

    pub(super) fn keyboard_rows(&self) -> impl Iterator<Item = SideHit> + '_ {
        let mut rows = Vec::new();
        for section in self.show.sections {
            match section {
                Section::Favorites => {
                    let count = self.show.favorites.unwrap_or(0);
                    for i in 0..count {
                        if !self.collapsed()
                            || self.favorites.rows.get(i).is_none_or(|row| row.depth == 0)
                        {
                            rows.push(SideHit::Favorite(i));
                        }
                    }
                }
                Section::Labels
                    if !self.collapsed() && self.show.color_labels && self.show.labels_expanded =>
                {
                    for label in self.show.labels {
                        rows.push(SideHit::ColorLabel(label as usize));
                    }
                }
                _ => {}
            }
        }
        rows.into_iter()
    }
    pub(super) fn focused_row(&self) -> Option<SideHit> {
        self.label_focus
            .map(SideHit::ColorLabel)
            .or_else(|| self.favorites.focus.map(SideHit::Favorite))
    }
    pub(super) fn focus_row(&mut self, hit: Option<SideHit>) {
        self.label_focus = if let Some(SideHit::ColorLabel(i)) = hit {
            Some(i)
        } else {
            None
        };
        self.favorites.focus = if let Some(SideHit::Favorite(i)) = hit {
            Some(i)
        } else {
            None
        };
    }
}

impl App {
    pub(super) fn apply_sidebar_order(&mut self) {
        let side = &mut self.sidebar;
        side.show.sections = sections(&self.settings);
        side.show.labels = labels(&self.settings);
        side.drives.sort_by_key(|d| d.letter);
        side.cloud_drives = cloud::drives();
        side.network_drives = network::drives();
        order_drives(&self.settings, Section::Drives, &mut side.drives);
        order_drives(&self.settings, Section::Cloud, &mut side.cloud_drives);
        order_drives(&self.settings, Section::Network, &mut side.network_drives);
        side.uia_key = None;
        side.text = None;
        self.keep_sidebar_scroll();
        self.clear_sidebar_hover();
        changed(self, true);
    }

    fn commit_sidebar_order(&mut self, source: SideHit, Target { from, to, .. }: Target) {
        let Some(s) = source.section() else { return };
        let (key, mut ids): (&str, Vec<String>) = if source.index().is_none() {
            (
                SECTIONS,
                self.sidebar_layout()
                    .visible_sections()
                    .map(|s| s.name().into())
                    .collect(),
            )
        } else if s == Section::Favorites {
            favorites::reorder(from, to);
            return;
        } else if s == Section::Labels {
            (
                LABELS,
                self.sidebar
                    .show
                    .labels
                    .iter()
                    .map(|&i| COLORS[i as usize].as_str().into())
                    .collect(),
            )
        } else {
            let drives = match s {
                Section::Cloud => &self.sidebar.cloud_drives,
                Section::Network => &self.sidebar.network_drives,
                _ => &self.sidebar.drives,
            };
            (
                drive_key(s),
                drives.iter().map(|d| drive_id(s, d)).collect(),
            )
        };
        if from >= ids.len() || to >= ids.len() {
            return;
        }
        let item = ids.remove(from);
        ids.insert(to, item);
        let previous = saved(&self.settings, key);
        let merged = if key == SECTIONS {
            merged_sections(previous, self.sidebar.show.sections, &ids)
        } else {
            sidebar_order::merge(previous, &ids)
        };
        self.settings.set_string(key, &merged);
        self.save_sidebar_settings();
        self.apply_sidebar_order();
    }

    pub(super) fn move_reorder(&mut self, point: POINT, hit: Option<SideHit>) -> bool {
        if self.sidebar.drag.is_none() {
            if self.sidebar.press.is_none()
                || self.sidebar.collapsed()
                || !self.sidebar.begin_reorder(
                    [point.x, point.y],
                    platform::drag_threshold(self.ui.dpi()),
                    hit,
                )
            {
                return false;
            }
            self.clear_sidebar_hover();
            let _timer = platform::set_timer(self.hwnd, TIMER, 16);
            #[cfg(not(feature = "release"))]
            if let Some(drag) = self.sidebar.drag.as_mut() {
                drag.timer_armed = _timer != 0;
            }
            changed(self, true);
        }
        self.update_reorder([
            point.x as f32 / self.sidebar_scale(),
            point.y as f32 / self.sidebar_scale(),
        ]);
        true
    }
    pub(super) fn update_reorder(&mut self, point: [f32; 2]) {
        let Some(mut drag) = self.sidebar.drag.take() else {
            return;
        };
        drag.point = point;
        let target = drag.landing(&self.sidebar, &self.sidebar_layout());
        let dirty = drag.target != target;
        drag.target = target;
        self.sidebar.drag = Some(drag);
        if dirty {
            changed(self, true);
        }
    }
    pub(super) fn end_reorder(&mut self, commit: bool) -> bool {
        let Some((source, target)) = self.sidebar.finish_reorder(commit) else {
            return false;
        };
        platform::kill_timer(self.hwnd, TIMER);
        if let Some(target) = target {
            self.commit_sidebar_order(source, target);
        }
        changed(self, true);
        true
    }
    pub(super) fn check_sidebar_source(&mut self, before: Option<SourceSnapshot>) {
        if self.sidebar.source_changed(&before) {
            self.invalidate_sidebar_press();
        }
    }

    // ReleaseCapture can reenter APP. Defer only the native call, and keep
    // ownership until then so another controller cannot inherit this press.
    pub(super) fn invalidate_sidebar_press(&mut self) {
        let pressed = self.sidebar.press.take().is_some();
        if self.end_reorder(false) || pressed {
            self.sidebar.release_pending = true;
            let _ = platform::post_with(self.hwnd, WM_SIDEBAR, RELEASE);
            self.clear_sidebar_hover();
        }
    }
    pub(super) fn reorder_tick(&mut self) {
        let Some(point) = self.sidebar.drag.as_ref().map(|d| d.point) else {
            return;
        };
        if !self.sidebar.shown() || self.strip_blocked() {
            self.invalidate_sidebar_press();
            return;
        }
        let layout = self.sidebar_layout();
        if layout.in_viewport(point) {
            let delta = crate::views::marquee::edge_step(
                point[1],
                layout.viewport[1],
                layout.viewport[3],
                1.,
            );
            if delta != 0. {
                self.scroll_sidebar(delta);
            }
        }
        self.update_reorder(point);
    }
}

pub(super) fn release(hwnd: HWND) {
    // SAFETY: outside APP, release only this window's own capture.
    unsafe {
        if GetCapture() == hwnd {
            let _ = ReleaseCapture();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sidebar_order_hidden_sections_keep_their_initial_slots() {
        use Section::*;
        for hidden in [Favorites, Labels, Network] {
            let mut visible: Vec<_> = Section::ALL.into_iter().filter(|s| *s != hidden).collect();
            let from = visible.iter().position(|&s| s == Cloud).unwrap();
            visible.swap(from - 1, from);
            let ids: Vec<_> = visible.iter().map(|s| s.name().to_owned()).collect();
            let value = merged_sections("[]", Section::ALL, &ids);
            let mut settings = Settings::default();
            settings.set_string(SECTIONS, &value);
            let expected = [Favorites, Labels, Cloud, Drives, Network];
            assert_eq!(sections(&settings), expected, "{hidden:?}");
            assert_eq!(
                oriel_core::json::from_str::<Vec<String>>(&value).unwrap(),
                expected.map(Section::name)
            );
        }
    }

    fn pressed(hit: SideHit) -> SidebarState {
        let mut side = SidebarState::new(&Settings::default());
        side.press = Some(Press {
            hit: Some(hit),
            middle: false,
            chevron: false,
            start: [20, 10],
        });
        side
    }

    fn drive(letter: char) -> DriveInfo {
        DriveInfo {
            root: format!(r"{letter}:\").into(),
            letter,
            kind: oriel_shell::home::DriveKind::Fixed,
            label: "disk".into(),
            unc: None,
            total: Some(100),
            free: Some(50),
        }
    }

    #[test]
    fn sidebar_order_source_ignores_metadata_and_unrelated_updates() {
        for dragging in [false, true] {
            let mut side = pressed(SideHit::Drive(0));
            side.drives = vec![drive('C'), drive('D')];
            if dragging {
                assert!(side.begin_reorder([20, 60], (4, 4), None));
            }
            let before = side.source_snapshot();
            side.drives[0].free = Some(12);
            side.drives[0].label = "renamed".into();
            side.show.favorites = Some(3);
            side.show.labels_expanded = false;
            side.show.labels.swap(0, 1);
            side.cloud_drives.push(drive('S'));
            side.show.cloud = Some(1);
            side.network_drives.push(drive('Z'));
            side.show.network = Some(1);
            assert!(!side.source_changed(&before));
            side.drives.swap(0, 1);
            assert!(side.source_changed(&before));
            side.drives.swap(0, 1);
            side.expanded = false;
            assert!(side.source_changed(&before));
            side.expanded = true;
            side.show.drives = false;
            assert!(side.source_changed(&before));
        }
    }

    #[test]
    fn sidebar_order_source_checks_only_its_own_rows() {
        for hit in [SideHit::Cloud(0), SideHit::Network(0)] {
            let mut side = pressed(hit);
            side.show.cloud = Some(1);
            side.show.network = Some(1);
            side.cloud_drives = vec![drive('A')];
            side.network_drives = vec![drive('B')];
            let before = side.source_snapshot();
            side.drives.push(drive('C'));
            side.cloud_drives[0].label.clear();
            side.network_drives[0].free = None;
            assert!(!side.source_changed(&before));
            side.cloud_drives[0] = drive('D');
            assert_eq!(side.source_changed(&before), hit == SideHit::Cloud(0));
            side.network_drives[0] = drive('E');
            assert!(side.source_changed(&before));
        }
        let mut labels = pressed(SideHit::ColorLabel(0));
        let before = labels.source_snapshot();
        labels.show.labels.swap(2, 3);
        assert!(labels.source_changed(&before));
        labels.show.labels.swap(2, 3);
        labels.show.labels_expanded = false;
        assert!(labels.source_changed(&before));

        let mut fav = pressed(SideHit::Favorite(0));
        fav.show.favorites = Some(1);
        fav.favorites.rows.push(favorite_rows::Row {
            folder: oriel_core::favorites::QuickFolder {
                name: "name".into(),
                path: "root".into(),
            },
            depth: 0,
        });
        let before = fav.source_snapshot();
        fav.favorites.rows[0].folder.name.clear();
        assert!(!fav.source_changed(&before));
        fav.favorites.rows[0].depth = 1;
        assert!(fav.source_changed(&before));
        fav.favorites.rows[0].depth = 0;
        fav.favorites.rows[0].folder.path = "other".into();
        assert!(fav.source_changed(&before));
    }

    #[test]
    fn sidebar_order_source_header_tracks_sections_not_row_counts() {
        let mut side = pressed(SideHit::GroupToggle);
        assert!(side.begin_reorder([20, 60], (4, 4), None));
        let before = side.source_snapshot();
        side.show.favorites = Some(12);
        side.show.labels_expanded = false;
        side.drives.push(drive('C'));
        assert!(!side.source_changed(&before));
        side.show.favorites = None;
        assert!(side.source_changed(&before));
        side.show.favorites = Some(0);
        side.show.sections.swap(0, 1);
        assert!(side.source_changed(&before));
        side.show.sections.swap(0, 1);
        side.expanded = false;
        assert!(side.source_changed(&before));
    }

    #[test]
    fn sidebar_order_tab_requires_visible_favorites_even_when_labels_come_first() {
        let mut side = SidebarState::new(&Settings::default());
        side.show.sections.swap(0, 1);
        for (count, focusable) in [(None, false), (Some(0), false), (Some(1), true)] {
            side.show.favorites = count;
            assert_eq!(side.tab_focusable(), focusable);
            assert_eq!(side.keyboard_rows().next(), Some(SideHit::ColorLabel(0)));
        }
    }

    #[test]
    fn sidebar_order_state_requires_threshold_and_row_exit_then_finishes_once() {
        let mut side = SidebarState::new(&Settings::default());
        let source = SideHit::Drive(0);
        side.press = Some(Press {
            hit: Some(source),
            middle: false,
            chevron: false,
            start: [12, 10],
        });
        assert!(!side.begin_reorder([12, 14], (4, 4), None));
        assert!(!side.begin_reorder([80, 11], (4, 4), Some(source)));
        assert!(side.begin_reorder([12, 35], (4, 4), Some(SideHit::Drive(1))));
        side.drag.as_mut().unwrap().target = Some(Target {
            from: 0,
            to: 1,
            line: 42.,
        });
        assert!(matches!(side.finish_reorder(true), Some((_, Some(_)))));
        assert!(side.finish_reorder(true).is_none());
        assert!(side.press.is_none());
    }
    #[test]
    fn sidebar_order_escape_capture_loss_and_data_change_discard_valid_target() {
        let mut side = SidebarState::new(&Settings::default());
        let source = SideHit::ColorLabel(0);
        side.press = Some(Press {
            hit: Some(source),
            middle: true,
            chevron: false,
            start: [12, 10],
        });
        assert!(!side.begin_reorder([12, 42], (4, 4), None));
        side.press.as_mut().unwrap().middle = false;
        assert!(side.begin_reorder([12, 42], (4, 4), None));
        side.drag.as_mut().unwrap().target = Some(Target {
            from: 0,
            to: 1,
            line: 50.,
        });
        // All three cancellation paths use finish_reorder(false).
        assert!(matches!(side.finish_reorder(false), Some((_, None))));
        assert!(side.finish_reorder(true).is_none());
        assert!(!side.owns_pointer());
    }
    #[test]
    fn sidebar_order_keyboard_follows_partial_settings_and_resets() {
        let mut settings = Settings::default();
        settings.set_string(SECTIONS, r#"["labels","labels","missing","cloud"]"#);
        settings.set_string(LABELS, r#"["Blue","Blue","Red"]"#);
        let mut side = SidebarState::new(&settings);
        side.show.favorites = Some(2);
        side.show.labels_expanded = true;
        assert_eq!(
            side.show.sections.map(Section::name),
            ["labels", "cloud", "favorites", "drives", "network"]
        );
        assert_eq!(side.show.labels, [4, 0, 1, 2, 3, 5, 6]);
        assert_eq!(side.keyboard_rows().next(), Some(SideHit::ColorLabel(4)));
        assert_eq!(side.keyboard_rows().nth(7), Some(SideHit::Favorite(0)));
        settings.set_string(SECTIONS, "[]");
        settings.set_string(LABELS, "bad");
        assert_eq!(sections(&settings), Section::ALL);
        assert_eq!(labels(&settings), [0, 1, 2, 3, 4, 5, 6]);
    }
    #[test]
    fn sidebar_order_tree_drag_rejects_children_and_converts_visible_indices() {
        use oriel_core::favorites::QuickFolder;
        let mut side = SidebarState::new(&Settings::default());
        side.favorites.tree = true;
        for (name, depth) in [("a", 0), ("child", 1), ("nested", 2), ("b", 0), ("c", 0)] {
            side.favorites.rows.push(favorite_rows::Row {
                folder: QuickFolder {
                    name: name.into(),
                    path: name.into(),
                },
                depth,
            });
        }
        side.show.favorites = Some(5);
        let press = |i| {
            Some(Press {
                hit: Some(SideHit::Favorite(i)),
                middle: false,
                chevron: false,
                start: [10, 10],
            })
        };
        side.press = press(1);
        assert!(!side.begin_reorder([10, 80], (4, 4), None));
        side.press = press(4);
        assert!(side.begin_reorder([10, 80], (4, 4), None));
        let mut drag = side.drag.take().unwrap();
        let l = SidebarLayout::compute_scaled(200., 500., 12., true, side.show, 0, 1.25);
        let child = l.rect(SideHit::Favorite(1)).unwrap();
        drag.point = [10., child[1] + 4.];
        let target = drag.landing(&side, &l).unwrap();
        assert_eq!((target.from, target.to), (2, 1));
        assert_eq!(target.line, l.rect(SideHit::Favorite(3)).unwrap()[1]);
        for point in [[-1., child[1]], [200., child[1]], [10., 10.], [10., 490.]] {
            drag.point = point;
            assert!(drag.landing(&side, &l).is_none());
        }
    }

    #[test]
    fn sidebar_order_tree_slots_skip_entire_subtrees() {
        let roots = [0, 3, 4];
        assert_eq!(root_slot(&roots, 6, 2), (1, 3));
        assert_eq!(root_slot(&roots, 6, 3), (1, 3));
        assert_eq!(root_slot(&roots, 6, 5), (3, 6));
    }

    #[test]
    fn collapsed_keyboard_rows_include_only_root_favorites_and_omit_labels() {
        use oriel_core::favorites::QuickFolder;
        let mut settings = Settings::default();
        settings.set_string(SECTIONS, r#"["labels","favorites"]"#);
        let mut side = SidebarState::new(&settings);
        side.favorites.tree = true;
        for (name, depth) in [("root-a", 0), ("child", 1), ("root-b", 0)] {
            side.favorites.rows.push(favorite_rows::Row {
                folder: QuickFolder {
                    name: name.into(),
                    path: name.into(),
                },
                depth,
            });
        }
        side.show.favorites = Some(3);
        side.show.labels_expanded = true;
        side.reveal.state.configure(true, false, false);
        assert_eq!(
            side.keyboard_rows().collect::<Vec<_>>(),
            vec![SideHit::Favorite(0), SideHit::Favorite(2)],
        );
    }
}
