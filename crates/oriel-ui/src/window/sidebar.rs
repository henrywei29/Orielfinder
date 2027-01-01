//! Window-owned sidebar. Pointer capture and hosted EDIT updates run outside APP.
use super::*;
use crate::{
    pane::{
        context_menu::append_sidebar_order,
        menus::{Origin, Popup},
        special::Location,
    },
    sidebar::{
        clamp_width, keep_scroll, Debounce, DriveMask, Section, ShellColumns, Show, SideHit,
        SidebarLayout, DEBOUNCE_MS,
    },
};
use oriel_shell::{
    home::{DriveInfo, HomeService},
    recycle::BinTotals,
};
use std::time::Instant;

use oriel_core::sidebar_arrangement::Arrangement;
use oriel_core::tags::{label_uri, COLORS, DOT_COLORS};
mod arrangement;
mod collapse;
mod favorite_rows;
mod paint;
mod reorder;
mod reveal;
mod services;
#[cfg(not(feature = "release"))]
mod test_hook;

pub(super) const WM_SIDEBAR: u32 = WM_APP + 49;
// Workers post with WPARAM 0. This payload queues native child repositioning.
const SYNC_HOSTS: usize = 1;
const CLIP_HOSTS: usize = 3;
const TIMER_TOOLTIP: usize = 28;
const TOOLTIP_MS: u32 = 600;

pub(super) enum DropTarget {
    Favorites,
    Drive(std::path::PathBuf),
    Bin,
    Blocked,
}

struct Press {
    hit: Option<SideHit>,
    middle: bool,
    chevron: bool,
    start: [i32; 2],
}

struct SplitterDrag {
    start_width: f32,
    start_x: f32,
}

#[derive(Clone, Copy, PartialEq)]
struct AccessibilityKey {
    show: Show,
    dots: bool,
    scroll: f32,
    width: f32,
    size: [i32; 2],
    dpi: u32,
    favorite: Option<usize>,
    label: Option<usize>,
    rail: Option<(f32, Option<SideHit>)>,
    focused: bool,
}
pub(super) struct SidebarState {
    header_rows: [f32; 2],
    uia_key: Option<AccessibilityKey>,
    width: f32,
    reveal: reveal::Reveal,
    pub(super) visible: bool,
    favorites: favorite_rows::Favorites,
    label_focus: Option<usize>,
    dots_enabled: bool,
    show: Show,
    arrangement: Arrangement,
    scroll: f32,
    rail_scroll: f32,
    /// Row of the current folder, shown in the rail.
    current: Option<SideHit>,
    // In their natural order. `groups` decides where each one is listed.
    drives: Vec<DriveInfo>,
    cloud_drives: Vec<DriveInfo>,
    network_drives: Vec<DriveInfo>,
    network_roots: Vec<DriveInfo>,
    mask: DriveMask,
    debounce: Debounce,
    totals: Option<BinTotals>,
    home: Option<HomeService>,
    wake: Option<Arc<services::Wake>>,
    drives_requested: Option<Instant>,
    bin_running: bool,
    bin_again: bool,
    tracking: bool,
    hover: Option<SideHit>,
    /// A15: hover fade of the bottom `UnifiedButton`s (help / log / workspaces / settings).
    pub(super) fade: crate::anim::HoverFade<SideHit>,
    press: Option<Press>,
    drag: Option<reorder::Drag>,
    #[cfg(not(feature = "release"))]
    test_esc_up: Option<POINT>,
    release_pending: bool,
    splitter: Option<SplitterDrag>,
    drop_hot: bool,
    tooltip: Option<paint::Tooltip>,
    text: Option<paint::Text>,
}

impl SidebarState {
    pub(super) fn suggestion_drives(&self) -> Vec<std::path::PathBuf> {
        self.drives
            .iter()
            .chain(&self.network_drives)
            .filter(|d| d.total.is_some())
            .map(|d| d.root.clone())
            .collect()
    }
    #[cfg(not(feature = "release"))]
    pub(super) fn actual_width(&self) -> f32 {
        self.width
    }
    pub(super) fn apply_metrics(
        &mut self,
        metrics: oriel_core::view_mode::Metrics,
        settings: &Settings,
    ) {
        self.width = clamp_width(
            settings
                .number_value("CustomSidebarWidth")
                .unwrap_or(f64::from(metrics.sidebar_default_width())),
        );
        self.relocalize();
    }
    pub(super) fn relocalize(&mut self) {
        self.text = None;
        self.tooltip = None;
    }
    pub(super) fn new(settings: &Settings) -> Self {
        let flag = |key| settings.bool_value(key).unwrap_or(true);
        Self {
            header_rows: crate::sidebar::HEADER_ROWS,
            uia_key: None,
            width: clamp_width(
                settings
                    .number_value("CustomSidebarWidth")
                    .unwrap_or(f64::from(
                        oriel_core::view_mode::Metrics::from_settings(settings)
                            .sidebar_default_width(),
                    )),
            ),
            reveal: reveal::Reveal::new(settings),
            visible: true,
            favorites: Default::default(),
            label_focus: None,
            dots_enabled: false,
            show: Show {
                home: flag("SidebarShowHome"),
                dots: true,
                bin: flag("SidebarShowRecycleBin"),
                favorites: settings.sidebar_show_favorites(),
                color_labels: true,
                drives: flag("SidebarShowLocalDrives"),
                cloud: flag("SidebarShowCloud"),
                network: flag("SidebarShowNetwork"),
                labels_expanded: settings.color_labels_expanded(),
                drives_expanded: flag("SidebarLocalExpanded"),
                cloud_expanded: flag("SidebarCloudExpanded"),
                network_expanded: flag("SidebarNetworkExpanded"),
            },
            arrangement: Arrangement::from_settings(settings),
            scroll: 0.0,
            rail_scroll: 0.0,
            current: None,
            drives: Vec::new(),
            cloud_drives: Vec::new(),
            network_drives: Vec::new(),
            network_roots: Vec::new(),
            mask: DriveMask::new(0),
            debounce: Debounce::default(),
            totals: None,
            home: None,
            wake: None,
            drives_requested: None,
            bin_running: false,
            bin_again: false,
            tracking: false,
            hover: None,
            fade: Default::default(),
            press: None,
            drag: None,
            #[cfg(not(feature = "release"))]
            test_esc_up: None,
            release_pending: false,
            splitter: None,
            drop_hot: false,
            tooltip: None,
            text: None,
        }
    }

    /// Width the sidebar takes from the content: the full panel or the icon rail.
    pub(super) fn width(&self) -> Option<f32> {
        let rail = crate::sidebar::RAIL - crate::sidebar::SPLITTER;
        self.visible
            .then(|| self.reveal.state.layout_width(self.width).unwrap_or(rail))
    }

    pub(super) fn close(&mut self, slot: &AtomicIsize) {
        if self.drag.take().is_some() {
            platform::kill_timer(HWND(slot.load(Ordering::Acquire) as _), reorder::TIMER);
        }
        tags::forget(slot.load(Ordering::Acquire));
        if let Some(wake) = &self.wake {
            wake.close(slot);
        } else {
            slot.store(0, Ordering::Release);
        }
        if let Some(home) = self.home.take() {
            home.shutdown(Duration::ZERO);
        }
    }

    fn items(&self) -> Option<u64> {
        self.totals.as_ref().map(|totals| totals.items)
    }

    fn layout(&self, height: f32) -> SidebarLayout {
        self.layout_with_groups(height, &self.groups())
    }

    // The fixed header does not depend on any scrolling entries.
    pub(super) fn header_layout(&self, height: f32) -> SidebarLayout {
        self.layout_with_groups(height, &[])
    }

    fn layout_with_groups(&self, height: f32, groups: &[crate::sidebar::Group]) -> SidebarLayout {
        if !self.collapsed() {
            return self.full_layout(height, groups);
        }
        let width = if self.icons_only() {
            crate::sidebar::RAIL
        } else {
            self.width
        };
        SidebarLayout::rail_for_rows(
            width,
            height,
            self.rail_scroll,
            self.show,
            groups,
            Self::row_scale(),
            self.header_rows,
        )
    }
    fn row_scale() -> f32 {
        (26. + appearance_assets::metrics().level() as f32) / 26.
    }
    fn full_layout(&self, height: f32, groups: &[crate::sidebar::Group]) -> SidebarLayout {
        SidebarLayout::compute_scaled(
            self.width,
            height,
            self.scroll,
            self.show,
            groups,
            Self::row_scale(),
        )
    }

    fn owns_pointer(&self) -> bool {
        self.press.is_some()
            || self.splitter.is_some()
            || self.drag.is_some()
            || self.release_pending
    }

    fn wants_delayed_tooltip(&self, hit: Option<SideHit>) -> bool {
        self.shown()
            && (matches!(
                hit,
                Some(
                    SideHit::Toggle
                        | SideHit::TagDot(_)
                        | SideHit::ColorLabel(_)
                        | SideHit::Favorite(_)
                        | SideHit::Drive(_)
                        | SideHit::Cloud(_)
                        | SideHit::Network(_)
                        | SideHit::Workspace
                        | SideHit::Help
                )
            ) || (hit == Some(SideHit::Home) && self.collapsed())
                || (hit == Some(SideHit::Settings) && self.pinned()))
    }
}

impl App {
    pub(super) fn sidebar_elements(&self) -> Vec<uia::chrome::ElementInfo> {
        use crate::pane::home_page::{drive_name, size_text};
        use oriel_core::catalogue::Key;
        use uia::chrome::{ElementInfo, Surface};
        use windows::Win32::UI::Accessibility::*;
        if !self.sidebar.visible {
            return Vec::new();
        }
        let s = self.win.active().model.strings;
        let collapsed = self.sidebar.collapsed();
        let l = self.sidebar_layout();
        let root = ElementInfo::new(
            Surface::Sidebar,
            0,
            0,
            UIA_GroupControlTypeId,
            s.t(Key::Uia_NavigationPane),
            [
                0.,
                0.,
                l.viewport[2],
                self.geometry.height as f32 / self.sidebar_scale(),
            ],
        );
        let mut tree = ElementInfo::new(
            Surface::Sidebar,
            0,
            1,
            UIA_TreeControlTypeId,
            s.t(Key::Uia_NavigationPane),
            root.rect,
        )
        .parent(Surface::Sidebar, 0, 0);
        tree.selection = true;
        let tags = ElementInfo::new(
            Surface::Sidebar,
            0,
            2,
            UIA_GroupControlTypeId,
            s.t(Key::Text_Tags),
            root.rect,
        )
        .parent(Surface::Sidebar, 0, 0);
        let mut out = vec![root];
        out.push(tree);
        if !collapsed {
            out.push(tags);
        }
        let fixed = [
            SideHit::Toggle,
            SideHit::Home,
            SideHit::Bin,
            SideHit::Help,
            SideHit::Log,
            SideHit::Workspace,
            SideHit::Settings,
        ];
        let dots = (0..DOT_COLORS.len()).map(SideHit::TagDot);
        let buttons = fixed.into_iter().chain(dots);
        let buttons = buttons.filter_map(|hit| Some((hit, None, l.visible_rect(hit)?)));
        let rows = l
            .visible_rows()
            .filter_map(|row| Some((row.hit, Some(row.group), l.clip_to_viewport(row.rect)?)));
        for (hit, group, rect) in buttons.chain(rows) {
            let (code, name, help, path, expanded, selected) = match hit {
                SideHit::Toggle => (
                    50,
                    s.t(self.sidebar.toggle_label()).into(),
                    String::new(),
                    None,
                    Some(self.sidebar.pinned()),
                    false,
                ),
                SideHit::Home => (
                    1,
                    s.t(Key::Home).into(),
                    String::new(),
                    None,
                    None,
                    self.win.active().location == Location::Home,
                ),
                SideHit::Bin => (
                    2,
                    s.t(Key::Settings_RecycleBin).into(),
                    String::new(),
                    None,
                    None,
                    self.win.active().location == Location::RecycleBin,
                ),
                SideHit::FavoritesCaption => (
                    caption_code(Section::Favorites),
                    s.t(Key::Favorites).into(),
                    String::new(),
                    None,
                    None,
                    false,
                ),
                SideHit::GroupToggle => (
                    caption_code(Section::Drives),
                    s.sidebar_local_disks().into(),
                    String::new(),
                    None,
                    Some(self.sidebar.show.drives_expanded),
                    false,
                ),
                SideHit::CloudToggle => (
                    caption_code(Section::Cloud),
                    s.home_sections()[1].into(),
                    String::new(),
                    None,
                    Some(self.sidebar.show.cloud_expanded),
                    false,
                ),
                SideHit::NetworkCaption => (
                    caption_code(Section::Network),
                    s.t(Key::NetworkLocations).into(),
                    String::new(),
                    None,
                    Some(self.sidebar.show.network_expanded),
                    false,
                ),
                SideHit::ColorLabelsToggle => (
                    caption_code(Section::Labels),
                    s.color_labels().into(),
                    String::new(),
                    None,
                    Some(self.sidebar.show.labels_expanded),
                    false,
                ),
                SideHit::Help => (
                    8,
                    s.t(Key::Text_KeyboardShortcuts).into(),
                    String::new(),
                    None,
                    None,
                    false,
                ),
                SideHit::Log => (
                    9,
                    s.t(Key::Tooltip_Log).into(),
                    String::new(),
                    None,
                    None,
                    false,
                ),
                SideHit::Workspace => (
                    10,
                    s.sidebar_workspaces().into(),
                    String::new(),
                    None,
                    None,
                    false,
                ),
                SideHit::Settings => (
                    11,
                    s.t(Key::Settings_Title).into(),
                    String::new(),
                    None,
                    None,
                    false,
                ),
                SideHit::Favorite(i) => {
                    let row = &self.sidebar.favorites.rows[i];
                    let path = &row.folder.path;
                    let kind = favorites::kind(&self.sidebar.favorites.view.known, path);
                    (
                        20,
                        s.favorite_name(kind, &row.folder.name).into(),
                        path.display().to_string(),
                        Some(path.as_path()),
                        (!collapsed && self.sidebar.favorites.chevron(path))
                            .then(|| self.sidebar.favorites.expanded.contains(path)),
                        *path == self.win.active().navigation.current,
                    )
                }
                SideHit::Drive(i) | SideHit::Cloud(i) | SideHit::Network(i) => {
                    let (code, list) = match hit {
                        SideHit::Drive(_) => (21, &self.sidebar.drives),
                        SideHit::Cloud(_) => (22, &self.sidebar.cloud_drives),
                        _ => (23, &self.sidebar.network_drives),
                    };
                    let drive = &list[i];
                    (
                        code,
                        drive_name(drive, s),
                        size_text(drive, s).unwrap_or_default(),
                        Some(drive.root.as_path()),
                        None,
                        drive.root == self.win.active().navigation.current,
                    )
                }
                SideHit::ColorLabel(i) => (
                    30 + i as u32,
                    tags::display_name(s, COLORS[i]),
                    String::new(),
                    None,
                    None,
                    self.win.active().category() == Some(COLORS[i]),
                ),
                SideHit::TagDot(i) => (
                    40 + i as u32,
                    tags::display_name(s, DOT_COLORS[i]),
                    String::new(),
                    None,
                    None,
                    false,
                ),
            };
            let mut e = ElementInfo::new(
                Surface::Sidebar,
                code,
                0,
                if unified_button(hit) || matches!(hit, SideHit::TagDot(_)) {
                    UIA_ButtonControlTypeId
                } else {
                    UIA_TreeItemControlTypeId
                },
                name,
                rect,
            )
            .parent(Surface::Sidebar, 0, 0);
            e = e.parent(
                Surface::Sidebar,
                group
                    .filter(|_| !collapsed && hit.index().is_some())
                    .map_or(0, caption_code),
                0,
            );
            if matches!(hit, SideHit::TagDot(_)) {
                e = e.parent(Surface::Sidebar, 0, 2);
            } else if !unified_button(hit) && (collapsed || hit.index().is_none()) {
                e = e.parent(Surface::Sidebar, 0, 1);
            }
            if let SideHit::Favorite(i) = hit {
                let row = &self.sidebar.favorites.rows[i];
                if row.depth > 0 {
                    if let Some(parent) = self.sidebar.favorites.rows[..i]
                        .iter()
                        .rev()
                        .find(|r| r.depth < row.depth)
                    {
                        e = e.parent(Surface::Sidebar, 20, 0);
                        e.set_parent_generation(uia::chrome::path_identity(&parent.folder.path));
                    }
                }
            }
            if let Some(path) = path {
                e.set_generation(uia::chrome::path_identity(path));
            }
            e.help = help;
            e.expanded = expanded;
            e.focusable = hit != SideHit::FavoritesCaption;
            e.invoke = e.focusable;
            set_sidebar_selection_pattern(hit, &mut e, selected);
            e.sidebar_hit = Some(hit);
            e.focused = self.ui.input.focused == Some(self.ui.sidebar)
                && self.ui.input.keyboard_cues
                && match hit {
                    SideHit::Favorite(i) => self.sidebar.favorites.focus == Some(i),
                    SideHit::ColorLabel(i) => self.sidebar.label_focus == Some(i),
                    _ => false,
                };
            if matches!(hit, SideHit::TagDot(_)) {
                e.enabled = self.tag_dots_enabled();
            }
            out.push(e);
        }
        // The panel is uncovered from left to right while it slides out.
        let edge = self.sidebar_columns().sidebar.right as f32 / self.sidebar_scale();
        for element in &mut out {
            element.rect[0] = element.rect[0].min(edge);
            element.rect[2] = element.rect[2].min(edge);
        }
        out[1..].sort_by(|a, b| {
            a.rect[1]
                .total_cmp(&b.rect[1])
                .then(a.rect[0].total_cmp(&b.rect[0]))
        });
        out
    }
    pub(super) fn activate_sidebar_element(&mut self, hit: SideHit, expand: Option<bool>) {
        let current = match hit {
            SideHit::Toggle => Some(self.sidebar.pinned()),
            SideHit::GroupToggle => Some(self.sidebar.show.drives_expanded),
            SideHit::CloudToggle => Some(self.sidebar.show.cloud_expanded),
            SideHit::NetworkCaption => Some(self.sidebar.show.network_expanded),
            SideHit::ColorLabelsToggle => Some(self.sidebar.show.labels_expanded),
            SideHit::Favorite(i) => self
                .sidebar
                .favorites
                .rows
                .get(i)
                .map(|r| self.sidebar.favorites.expanded.contains(&r.folder.path)),
            _ => None,
        };
        if expand.is_some() && expand == current {
            return;
        }
        if let SideHit::Favorite(i) = hit {
            if expand.is_some() {
                self.expand_favorite(i);
                return;
            }
        }
        self.sidebar_click(hit, false);
        uia::chrome::invalidate();
    }
    pub(super) fn sidebar_home_visible(&self) -> bool {
        self.sidebar.show.home
    }

    pub(super) fn apply_sidebar_preferences(&mut self) {
        let before = self.sidebar.source_snapshot();
        self.apply_sidebar_order();
        if !self.settings.color_labels_expanded() && !self.sidebar.collapsed() {
            self.sidebar.label_focus = None;
        }
        self.poll_favorites();
        self.refresh_sidebar_shortcut();
        self.check_sidebar_source(before);
        #[cfg(not(feature = "release"))]
        self.record_sidebar_change();
        self.each_pane(|p, ctx| {
            p.s.model.tags_enabled = ctx.settings.folder_tags_enabled();
            p.s.model.invalidate_text();
            for i in 0..p.s.views.miller.column_count() {
                if let Some(model) = p.s.views.miller.model_at_mut(&mut p.s.model, i) {
                    model.tags_enabled = ctx.settings.folder_tags_enabled();
                    model.invalidate_text();
                }
            }
            p.refresh_category(ctx);
        });
    }

    pub(super) fn sidebar_columns(&self) -> ShellColumns {
        self.sidebar.hit_columns(
            self.geometry.width,
            self.geometry.height,
            self.g.dpi() as u32,
        )
    }

    fn sidebar_layout(&self) -> SidebarLayout {
        self.sidebar
            .layout(self.geometry.height as f32 / self.sidebar_scale())
    }

    fn sidebar_scale(&self) -> f32 {
        self.g.dpi().max(96.0) / 96.0
    }

    pub(super) fn workspace_anchor(&self) -> Option<[i32; 2]> {
        if !self.sidebar.shown() {
            return None;
        }
        let [left, _, _, bottom] = self.sidebar_layout().visible_rect(SideHit::Workspace)?;
        Some([left, bottom].map(|dip| (dip * self.sidebar_scale()).round() as i32))
    }

    fn keep_sidebar_scroll(&mut self) {
        let height = self.geometry.height as f32 / self.sidebar_scale();
        let groups = self.sidebar.groups();
        self.sidebar.scroll = keep_scroll(
            self.sidebar.scroll,
            &self.sidebar.full_layout(height, &groups),
        );
        if self.sidebar.collapsed() {
            self.sidebar.rail_scroll = keep_scroll(
                self.sidebar.rail_scroll,
                &self.sidebar.layout_with_groups(height, &groups),
            );
        }
    }

    pub(super) fn client_dimensions(&self) -> (i32, i32) {
        (self.geometry.width, self.geometry.height)
    }

    pub(super) fn relayout_shell(&mut self, size: (i32, i32)) {
        let width = self.sidebar.width();
        self.ui.set_sidebar(width);
        self.geometry = update_shell_geometry(size, self.g.dpi() as u32, width);
        relayout(self);
        self.relayout_command_bar();
        self.keep_sidebar_scroll();
        if self.sidebar.tooltip.take().is_some() {
            self.clear_sidebar_hover();
        }
    }

    fn defer_sidebar_hosts(&self) {
        let _ = platform::post_with(self.hwnd, WM_SIDEBAR, SYNC_HOSTS);
    }

    pub(super) fn sidebar_drop_hit(&self, px: [f32; 2]) -> Option<DropTarget> {
        use oriel_shell::home::DriveKind;
        let cols = self.sidebar_columns();
        let (x, y) = (px[0] as i32, px[1] as i32);
        if cols.splitter.contains(x, y) {
            return Some(DropTarget::Blocked);
        }
        if !cols.sidebar.contains(x, y) {
            return None;
        }
        let scale = self.sidebar_scale();
        let hit = self.sidebar_layout().hit(px[0] / scale, px[1] / scale);
        Some(match hit {
            Some(SideHit::FavoritesCaption | SideHit::Favorite(_)) => DropTarget::Favorites,
            Some(SideHit::Bin) => DropTarget::Bin,
            Some(SideHit::Drive(i)) => self
                .sidebar
                .drives
                .get(i)
                .filter(|d| matches!(d.kind, DriveKind::Fixed | DriveKind::Removable))
                .map_or(DropTarget::Blocked, |d| DropTarget::Drive(d.root.clone())),
            _ => DropTarget::Blocked,
        })
    }

    pub(super) fn sidebar_drop_hot(&mut self, hot: bool) {
        if self.sidebar.drop_hot != hot {
            self.sidebar.drop_hot = hot;
            changed(self, true);
        }
    }

    fn clear_sidebar_hover(&mut self) {
        self.set_sidebar_hover(None);
    }

    fn set_sidebar_hover(&mut self, hit: Option<SideHit>) {
        if self.sidebar.hover != hit {
            self.sidebar.hover = hit;
            self.sidebar.fade.set(
                hit.filter(|h| unified_button(*h)),
                crate::anim::now_ms(),
                crate::anim::enabled(),
            );
            self.sidebar.tooltip = None;
            platform::kill_timer(self.hwnd, TIMER_TOOLTIP);
            if !self.sidebar.owns_pointer() {
                if self.sidebar.icons_only() {
                    self.show_sidebar_tooltip();
                } else if self.sidebar.wants_delayed_tooltip(hit) {
                    platform::set_timer(self.hwnd, TIMER_TOOLTIP, TOOLTIP_MS);
                }
            }
            changed(self, true);
        }
    }

    pub(in crate::window) fn save_sidebar_settings(&mut self) {
        // Publish on the UI thread in user-action order; the shared writer does the I/O.
        if let Err(e) = self
            .store
            .publish_merged(&mut self.settings, session::WINDOW_PREFS_SKIP)
        {
            error(&self.diag, &format!("sidebar settings: {e}"));
        }
    }

    fn start_sidebar_resize(&mut self, x: f32) {
        self.clear_sidebar_hover();
        self.sidebar.splitter = Some(SplitterDrag {
            start_width: self.sidebar.width,
            start_x: x,
        });
    }

    fn move_sidebar_resize(&mut self, x: f32) -> bool {
        let Some(drag) = &self.sidebar.splitter else {
            return false;
        };
        let width = clamp_width(f64::from(drag.start_width + (x - drag.start_x)));
        if width == self.sidebar.width {
            return false;
        }
        self.sidebar.width = width;
        self.sidebar.text = None;
        if self.sidebar.pinned() {
            self.relayout_shell(self.client_dimensions());
        } else {
            self.queue_sidebar_clip();
        }
        changed(self, true);
        true
    }

    fn finish_sidebar_resize(&mut self) {
        if self.sidebar.splitter.take().is_some() {
            let width = self.sidebar.width;
            self.settings
                .set_number("CustomSidebarWidth", f64::from(width));
            self.save_sidebar_settings();
            record(
                &self.diag,
                "sidebar_width",
                &[("width", &width.to_string())],
            );
        }
    }

    pub(in crate::window) fn reveal_sidebar_hit(&mut self, hit: SideHit) {
        let scrollable = if self.sidebar.collapsed() {
            hit.section().is_some()
        } else {
            hit.section().is_some() || hit == SideHit::Bin
        };
        if !scrollable {
            return;
        }
        let layout = self.sidebar_layout();
        let Some(rect) = layout.rect(hit) else {
            return;
        };
        let delta = (rect[3] - layout.viewport[3]).max(0.) + (rect[1] - layout.viewport[1]).min(0.);
        if delta != 0. {
            self.scroll_sidebar(delta);
            uia::chrome::invalidate_surface(uia::chrome::Surface::Sidebar);
        }
    }

    fn scroll_sidebar(&mut self, delta: f32) {
        let layout = self.sidebar_layout();
        let scroll = keep_scroll(layout.scroll + delta, &layout);
        self.clear_sidebar_hover();
        if scroll != layout.scroll {
            if self.sidebar.collapsed() {
                self.sidebar.rail_scroll = scroll;
            } else {
                self.sidebar.scroll = scroll;
            }
            changed(self, true);
        }
    }

    pub(super) fn refresh_sidebar_shortcut(&mut self) {
        let flag = |key| self.settings.bool_value(key).unwrap_or(true);
        let before = self.sidebar.source_snapshot();
        let file_tools = self.tool.is_none() && !self.win.active().log_page.open;
        self.sidebar.show = Show {
            home: flag("SidebarShowHome"),
            dots: file_tools,
            bin: flag("SidebarShowRecycleBin"),
            favorites: self.sidebar.show.favorites,
            color_labels: file_tools,
            drives: flag("SidebarShowLocalDrives"),
            cloud: flag("SidebarShowCloud"),
            network: flag("SidebarShowNetwork"),
            labels_expanded: self.settings.color_labels_expanded(),
            drives_expanded: flag("SidebarLocalExpanded"),
            cloud_expanded: flag("SidebarCloudExpanded"),
            network_expanded: flag("SidebarNetworkExpanded"),
        };
        self.check_sidebar_source(before);
        self.sidebar.text = None;
        self.keep_sidebar_scroll();
        self.refresh_sidebar_focusable();
        changed(self, true);
    }

    pub(super) fn over_tag_dot(&self, point: POINT) -> bool {
        let scale = self.sidebar_scale();
        self.sidebar_columns().sidebar.contains(point.x, point.y)
            && matches!(
                self.sidebar_layout()
                    .hit(point.x as f32 / scale, point.y as f32 / scale),
                Some(SideHit::TagDot(_))
            )
    }
    fn tag_dots_enabled(&self) -> bool {
        let p = self.win.active();
        self.tool.is_none()
            && !p.log_page.open
            && p.location == Location::Folder
            && !(if p.views.mode == oriel_core::view_mode::ViewMode::MillerColumns {
                p.views.miller.active_model(&p.model)
            } else {
                &p.model
            })
            .selection
            .selected
            .is_empty()
    }
    fn tag_preference(&mut self, key: &'static str, value: bool) {
        self.settings.set_bool(key, value);
        if key == "ColorLabelsExpanded" {
            let before = self.sidebar.source_snapshot();
            self.sidebar.show.labels_expanded = value;
            self.check_sidebar_source(before);
            self.sidebar.text = None;
        }
        tags::preference(self.hwnd, self.store.clone(), key, value);
    }

    fn sidebar_click(&mut self, hit: SideHit, middle: bool) -> bool {
        if !self.sidebar.visible || self.strip_blocked() {
            return false;
        }
        let target = match hit {
            SideHit::Toggle => {
                self.toggle_sidebar();
                return false;
            }
            SideHit::TagDot(i) => {
                let Some(&c) = DOT_COLORS.get(i) else {
                    return false;
                };
                if !self.tag_dots_enabled() {
                    return false;
                }
                let p = self.win.active();
                let model = if p.views.mode == oriel_core::view_mode::ViewMode::MillerColumns {
                    p.views.miller.active_model(&p.model)
                } else {
                    &p.model
                };
                let mut seen = std::collections::HashSet::new();
                let paths: Vec<_> = model
                    .selection
                    .selected
                    .iter()
                    .filter_map(|&id| model.path_of(id))
                    .filter(|p| oriel_core::tags::path_key(p).is_some_and(|k| seen.insert(k)))
                    .collect();
                if paths.is_empty() {
                    return false;
                }
                if !self.settings.folder_tags_enabled() {
                    self.tag_preference("FolderTagsEnabled", true);
                }
                tags::set_tags(self.hwnd, paths, c);
                return false;
            }
            SideHit::ColorLabelsToggle => {
                let expanded = !self.sidebar.show.labels_expanded;
                self.tag_preference("ColorLabelsExpanded", expanded);
                self.sidebar.label_focus = None;
                self.keep_sidebar_scroll();
                self.refresh_sidebar_focusable();
                changed(self, true);
                return false;
            }
            SideHit::ColorLabel(i) => {
                if let Some(&c) = COLORS.get(i) {
                    self.with_pane(|p, ctx| p.navigate_input(ctx, &label_uri(c)));
                }
                return false;
            }
            SideHit::FavoritesCaption => return false,
            SideHit::Favorite(i) => {
                let Some(row) = self.sidebar.favorites.rows.get(i) else {
                    return false;
                };
                let path = row.folder.path.clone();
                self.with_pane(|p, _| p.open_favorite(path, middle));
                "favorite".into()
            }
            SideHit::Home | SideHit::Bin => {
                let home = hit == SideHit::Home;
                let location = if home {
                    Location::Home
                } else {
                    Location::RecycleBin
                };
                self.with_pane(|p, ctx| p.enter_special(ctx, location));
                if home { "home" } else { "bin" }.into()
            }
            SideHit::Drive(i) | SideHit::Cloud(i) | SideHit::Network(i) => {
                let list = match hit {
                    SideHit::Cloud(_) => &self.sidebar.cloud_drives,
                    SideHit::Network(_) => &self.sidebar.network_drives,
                    _ => &self.sidebar.drives,
                };
                let Some(drive) = list.get(i) else {
                    return false;
                };
                let path = drive.root.clone();
                let letter = drive.letter;
                if middle {
                    self.with_pane(|p, _| p.open_path_tab(path));
                    format!("mid:{letter}")
                } else {
                    self.with_pane(|p, ctx| p.open_sidebar_drive(ctx, path));
                    format!("drive:{letter}")
                }
            }
            SideHit::GroupToggle => {
                let before = self.sidebar.source_snapshot();
                self.sidebar.show.drives_expanded = !self.sidebar.show.drives_expanded;
                self.check_sidebar_source(before);
                self.settings
                    .set_bool("SidebarLocalExpanded", self.sidebar.show.drives_expanded);
                self.sidebar_group_toggled();
                "toggle".into()
            }
            SideHit::CloudToggle => {
                let before = self.sidebar.source_snapshot();
                self.sidebar.show.cloud_expanded = !self.sidebar.show.cloud_expanded;
                self.check_sidebar_source(before);
                self.settings
                    .set_bool("SidebarCloudExpanded", self.sidebar.show.cloud_expanded);
                self.sidebar_group_toggled();
                "cloud_toggle".into()
            }
            SideHit::NetworkCaption => {
                self.toggle_network_group();
                "network_toggle".into()
            }
            SideHit::Help => {
                self.open_help();
                "help".into()
            }
            SideHit::Log => {
                tool::request_action_log(self.hwnd);
                "log".into()
            }
            SideHit::Workspace => {
                super::workspaces::request(self.hwnd, super::workspaces::Entry::Sidebar);
                "workspace".into()
            }
            SideHit::Settings => {
                hub::open_settings(self.hwnd, None);
                "settings".into()
            }
        };
        record(&self.diag, "sidebar_click", &[("target", &target)]);
        !middle
            && matches!(
                hit,
                SideHit::Home
                    | SideHit::Bin
                    | SideHit::Drive(_)
                    | SideHit::Cloud(_)
                    | SideHit::Network(_)
            )
    }

    fn sidebar_popup(&mut self, hit: Option<SideHit>, at: [i32; 2]) -> Option<Popup> {
        let popup = self.sidebar_entry_popup(hit, at);
        let moved_entry = hit.and_then(|hit| self.sidebar.moved_entry(hit));
        let restore_order = arrangement::offers_restore_order(hit, &self.settings);
        if moved_entry.is_none() && !restore_order {
            return popup;
        }
        let strings = self.win.active().model.strings;
        // Color labels and section captions have no menu of their own.
        let mut popup = popup.unwrap_or_else(|| Popup {
            nodes: Vec::new(),
            point: at,
            origin: Origin::Drive {
                path: Default::default(),
                letter: '\0',
            },
            kind: "label",
            keyboard: false,
            lang: strings.lang(),
            icons: Vec::new(),
        });
        append_sidebar_order(&mut popup.nodes, strings, moved_entry, restore_order);
        Some(popup)
    }
    fn sidebar_entry_popup(&mut self, hit: Option<SideHit>, at: [i32; 2]) -> Option<Popup> {
        if hit.is_none() {
            return self.remote_popup(None, at);
        }
        if let Some(SideHit::Favorite(i)) = hit {
            let row = self.sidebar.favorites.rows.get(i)?;
            let path = row.folder.path.clone();
            let child = row.depth > 0;
            return Some(self.with_pane(|p, _| p.favorite_popup(path, at, false, child)));
        }
        let (drive, cloud) = match hit? {
            SideHit::Drive(i) => (self.sidebar.drives.get(i)?, false),
            SideHit::Cloud(i) => (self.sidebar.cloud_drives.get(i)?, true),
            SideHit::Network(i) => (self.sidebar.network_drives.get(i)?, false),
            _ => return None,
        };
        let drive = drive.clone();
        if let Some(popup) = self.remote_popup(Some(&drive.root), at) {
            return Some(popup);
        }
        Some(self.with_pane(|p, ctx| p.drive_popup(ctx, &drive, at, cloud)))
    }
    pub(super) fn sidebar_remote_changed(
        &mut self,
        rows: Vec<oriel_core::connections::ConnectionInfo>,
    ) {
        let mapped = self
            .sidebar
            .network_roots
            .iter()
            .map(|d| oriel_fs::network::shortcuts::Row {
                path: d.root.clone(),
                label: d.label.clone(),
                shortcut: None,
                connection: None,
                needs_auth: false,
            })
            .collect();
        let rows = self.merged_network_rows(mapped, &rows);
        let (drives, changed_network) =
            self.set_network_rows(rows, self.sidebar.network_roots.clone());
        if changed_network || drives != self.sidebar.network_drives {
            let before = self.sidebar.source_snapshot();
            self.sidebar.network_drives = drives;
            self.check_sidebar_source(before);
            self.clear_sidebar_hover();
            self.refresh_sidebar_shortcut();
            self.sidebar.text = None;
            relayout(self);
            changed(self, true);
        }
    }
    pub(super) fn toggle_network_group(&mut self) {
        let before = self.sidebar.source_snapshot();
        self.sidebar.show.network_expanded = !self.sidebar.show.network_expanded;
        self.check_sidebar_source(before);
        self.settings
            .set_bool("SidebarNetworkExpanded", self.sidebar.show.network_expanded);
        self.sidebar_group_toggled();
    }
    fn sidebar_group_toggled(&mut self) {
        self.save_sidebar_settings();
        self.sidebar.text = None;
        self.keep_sidebar_scroll();
        self.refresh_sidebar_focusable();
        self.clear_sidebar_hover();
        changed(self, true);
    }
    pub(in crate::window) fn sidebar_cloud_changed(&mut self, drives: Vec<DriveInfo>) {
        if self.sidebar.cloud_drives != drives {
            let before = self.sidebar.source_snapshot();
            self.sidebar.cloud_drives = drives;
            self.check_sidebar_source(before);
            self.clear_sidebar_hover();
            self.refresh_sidebar_shortcut();
        }
    }
}

/// Identifies the caption of a group to assistive technology.
fn caption_code(section: Section) -> u32 {
    match section {
        Section::Favorites => 3,
        Section::Drives => 4,
        Section::Cloud => 5,
        Section::Network => 6,
        Section::Labels => 7,
    }
}

/// Mirror shifted geometry to native children after releasing APP.
pub(super) fn sync_shell_hosts() {
    update_edit_layout();
    batch::sync();
    // Pane::layout schedules filter and rename mirrors when their boxes move.
}

#[derive(Default)]
struct PointerEffects {
    track: bool,
    capture: bool,
    release: bool,
    resize: bool,
    click: Option<(SideHit, bool)>,
    popup: Option<(Option<SideHit>, [i32; 2])>,
}

impl App {
    fn sidebar_pointer(
        &mut self,
        msg: u32,
        wp: WPARAM,
        point: POINT,
        captured: bool,
    ) -> Option<PointerEffects> {
        let owns = self.sidebar.owns_pointer();
        let mut effects = PointerEffects::default();
        if msg == WM_CAPTURECHANGED {
            if !owns {
                return None;
            }
            self.finish_sidebar_resize();
            self.end_reorder(false);
            self.sidebar.release_pending = false;
            self.sidebar.press = None;
            self.sidebar.tracking = false;
            self.clear_sidebar_hover();
            return Some(effects);
        }
        if self.sidebar.release_pending {
            if matches!(msg, WM_LBUTTONUP | WM_MBUTTONUP) {
                self.sidebar.release_pending = false;
                effects.release = true;
            }
            return Some(effects);
        }
        if msg == WM_MOUSELEAVE {
            // Windows follows the user's real cursor, so during a test it also
            // reports a leave that the simulated cursor never made.
            #[cfg(not(feature = "release"))]
            if self.sidebar.tracking && self.sidebar.reveal.test_cursor_is_here() {
                return Some(effects);
            }
            let tracked = std::mem::take(&mut self.sidebar.tracking);
            self.clear_sidebar_hover();
            return (tracked || owns).then_some(effects);
        }
        // Other pointer controllers must receive their own capture traffic.
        let blocked = self.strip_blocked();
        if (blocked || !self.sidebar.visible)
            && (self.sidebar.drag.is_some() || self.sidebar.press.is_some())
        {
            self.invalidate_sidebar_press();
            return Some(effects);
        }
        if !owns && (captured || blocked || (!self.sidebar.overlay() && self.over_progress(point)))
        {
            self.clear_sidebar_hover();
            return None;
        }
        let cols = self.sidebar_columns();
        let inside = cols.sidebar.contains(point.x, point.y);
        let splitter = cols.splitter.contains(point.x, point.y);
        if matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN) {
            self.sidebar.favorites.focus = None;
        }
        if !inside && !splitter && !owns {
            self.sidebar.tracking = false;
            self.clear_sidebar_hover();
            return None;
        }
        let [x, y] = [point.x, point.y].map(|px| px as f32 / self.sidebar_scale());
        let layout = self.sidebar_layout();
        let hit = if inside && !blocked {
            layout.hit(x, y)
        } else {
            None
        };
        match msg {
            WM_MOUSEMOVE => {
                if self.sidebar.splitter.is_some() && !blocked && self.sidebar.visible {
                    effects.resize = self.move_sidebar_resize(x);
                } else if !self.move_reorder(point, hit) {
                    self.set_sidebar_hover(hit);
                }
                if (inside || splitter) && !self.sidebar.tracking {
                    self.sidebar.tracking = true;
                    self.clear_bar_hover();
                    self.strip_hover(None);
                    self.on_pane(self.win.panes.active_id(), |p, ctx| p.mouse_leave(ctx));
                    effects.track = true;
                }
            }
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                self.clear_sidebar_hover();
                if !blocked && inside && crate::workspace::tabs::contains(layout.viewport, x, y) {
                    let delta = ((wp.0 >> 16) as u16 as i16) as f32 / 120.0 * 60.0;
                    self.scroll_sidebar(if msg == WM_MOUSEHWHEEL { delta } else { -delta });
                }
                self.update_reorder([x, y]);
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_MBUTTONDOWN if !owns && !blocked => {
                let middle = msg == WM_MBUTTONDOWN;
                self.clear_sidebar_hover();
                if splitter && !middle {
                    self.start_sidebar_resize(x);
                    effects.capture = true;
                } else if let Some(hit) = hit.filter(|h| {
                    !middle
                        || matches!(
                            h,
                            SideHit::Drive(_)
                                | SideHit::Cloud(_)
                                | SideHit::Network(_)
                                | SideHit::Favorite(_)
                        )
                }) {
                    let chevron = if let SideHit::Favorite(i) = hit {
                        self.ui.input.keyboard_cues = false;
                        let row = &self.sidebar.favorites.rows[i];
                        !self.sidebar.collapsed()
                            && self.sidebar.favorites.chevron(&row.folder.path)
                            && x < 28. + row.depth as f32 * 16.
                    } else {
                        false
                    };
                    self.sidebar.press = Some(Press {
                        start: [point.x, point.y],
                        chevron,
                        hit: Some(hit),
                        middle,
                    });
                    self.set_sidebar_hover(Some(hit));
                    effects.capture = true;
                }
            }
            WM_LBUTTONUP if self.sidebar.drag.is_some() => {
                self.update_reorder([x, y]);
                self.end_reorder(true);
                effects.release = true;
            }
            WM_LBUTTONUP if self.sidebar.splitter.is_some() => {
                self.finish_sidebar_resize();
                effects.release = true;
            }
            WM_LBUTTONUP | WM_MBUTTONUP => {
                let middle = msg == WM_MBUTTONUP;
                if self
                    .sidebar
                    .press
                    .as_ref()
                    .is_some_and(|p| p.middle == middle)
                {
                    let press = self.sidebar.press.take();
                    let chevron = press.as_ref().is_some_and(|p| p.chevron);
                    let mut press = press.and_then(|p| p.hit);
                    if let Some(SideHit::Favorite(i)) = press {
                        if chevron && !middle && press == hit {
                            self.ui
                                .input
                                .focus(&self.ui.tree, Some(self.ui.sidebar), false);
                            self.expand_favorite(i);
                            press = None;
                        }
                    }
                    self.clear_sidebar_hover();
                    self.set_sidebar_hover(hit);
                    effects.click = press.filter(|h| Some(*h) == hit).map(|h| (h, middle));
                    effects.release = true;
                    changed(self, true);
                }
            }
            WM_RBUTTONUP if !owns => {
                self.clear_sidebar_hover();
                effects.popup = Some((hit, [point.x, point.y]));
            }
            _ => {}
        }
        Some(effects)
    }

    fn sidebar_cursor(&self, point: POINT, captured: bool) -> Option<PCWSTR> {
        if self.strip_blocked()
            || (!self.sidebar.owns_pointer() && (captured || self.over_progress(point)))
        {
            return None;
        }
        let cols = self.sidebar_columns();
        if self.sidebar.splitter.is_some() || cols.splitter.contains(point.x, point.y) {
            return Some(IDC_SIZEWE);
        }
        let scale = self.sidebar_scale();
        if !cols.sidebar.contains(point.x, point.y) {
            return None;
        }
        Some(
            if self
                .sidebar_layout()
                .hit(point.x as f32 / scale, point.y as f32 / scale)
                .is_some()
            {
                IDC_HAND
            } else {
                IDC_ARROW
            },
        )
    }
}

pub(super) fn tags_changed(hwnd: HWND, wp: WPARAM) {
    let mut menu = None;
    if with_app(|a| {
        if a.closing {
            return;
        }
        for e in tags::drain(hwnd) {
            use tags::Event;
            match e {
                Event::Error(e) => {
                    a.with_pane(|p, ctx| {
                        let e = if e == "Path not found" {
                            p.s.model.strings.path_not_found_short().into()
                        } else {
                            e
                        };
                        p.toast(
                            ctx,
                            e,
                            crate::pane::toast::ToastKind::Error,
                            Some(Duration::from_secs(3)),
                        );
                    });
                }
                Event::Lookup(id, generation) => {
                    a.with_pane_id(id, |p, ctx| {
                        if p.s.tag_lookup == Some(generation) {
                            p.s.tag_lookup = None;
                        }
                        if p.s.model.listing_generation == generation {
                            p.s.model.invalidate_text();
                            ctx.changed(true);
                        }
                    });
                }
                Event::Category(id, seq, color, rows) => {
                    a.with_pane_id(id, |p, ctx| {
                        if p.s.category_seq == seq
                            && p.category() == Some(color)
                            && p.s.navigation.loading.is_none()
                        {
                            let order = rows.order.clone();
                            p.s.model.set_search_rows(rows, order, false);
                            p.layout(ctx);
                            ctx.changed(true);
                        }
                    });
                }
                Event::Menu(id, generation, popup, start) => {
                    let active = a.win.active();
                    if active.id != id
                        || active.location != Location::Folder
                        || active.log_page.open
                        || active.model.listing_generation != generation
                        || active.navigation.loading.is_some()
                    {
                        continue;
                    }
                    if let crate::pane::menus::Origin::Folder { items, .. } = &popup.origin {
                        if a.win
                            .active_pane()
                            .toolbar_target()
                            .is_some_and(|t| t.paths() == *items)
                        {
                            menu = Some((popup, start));
                        }
                    }
                }
                #[cfg(not(feature = "release"))]
                Event::MenuCheck(nodes) => a.tag_menu_event(&nodes),
            }
        }
        if wp.0 == 0 {
            a.sidebar.text = None;
            if a.sidebar.tooltip.is_some() {
                a.sidebar_tooltip_timer();
            }
            a.each_pane(|p, ctx| {
                p.s.model.tags_enabled = ctx.settings.folder_tags_enabled();
                p.s.model.invalidate_text();
                for i in 0..p.s.views.miller.column_count() {
                    if let Some(m) = p.s.views.miller.model_at_mut(&mut p.s.model, i) {
                        m.tags_enabled = ctx.settings.folder_tags_enabled();
                        m.invalidate_text();
                    }
                }
                p.refresh_category(ctx);
            });
            changed(a, true);
        }
    })
    .is_none()
    {
        let _ = platform::post_with(hwnd, tags::WM_TAGS_CHANGED, wp.0);
    }
    if let Some((popup, start)) = menu {
        rename::finish(false, false);
        client::show_menu(hwnd, popup, start);
    }
}

pub(super) fn cancel_reorder() -> bool {
    if let Some(hwnd) = with_app(|a| a.end_reorder(false).then_some(a.hwnd)).flatten() {
        reorder::release(hwnd);
        return true;
    }
    false
}

// Offer input over the sliding panel to the sidebar before the controls it covers.
pub(super) fn pointer_priority(hwnd: HWND, msg: u32, lp: LPARAM) -> bool {
    if !matches!(
        msg,
        WM_MOUSEMOVE
            | WM_LBUTTONDOWN
            | WM_LBUTTONUP
            | WM_LBUTTONDBLCLK
            | WM_RBUTTONDOWN
            | WM_RBUTTONUP
            | WM_MBUTTONDOWN
            | WM_MBUTTONUP
            | WM_MOUSEWHEEL
            | WM_MOUSEHWHEEL
    ) {
        return false;
    }
    let mut point = screen_point(lp);
    if matches!(msg, WM_MOUSEWHEEL | WM_MOUSEHWHEEL) {
        // SAFETY: convert screen wheel coordinates into our window's client space.
        unsafe {
            let _ = ScreenToClient(hwnd, &mut point);
        }
    }
    with_app(|a| a.sidebar.overlay() && (a.sidebar.owns_pointer() || a.over_sidebar(point)))
        .unwrap_or(false)
}

pub(super) fn observe(msg: u32, wp: WPARAM, lp: LPARAM) {
    if matches!(
        msg,
        WM_MOUSEMOVE
            | WM_NCMOUSEMOVE
            | WM_MOUSELEAVE
            | WM_NCMOUSELEAVE
            | WM_NCLBUTTONDOWN
            | WM_ENTERSIZEMOVE
    ) || msg == WM_ACTIVATE && wp.0 & 0xffff == WA_INACTIVE as usize
    {
        with_app(|a| a.observe_pointer(msg, wp, lp));
    }
}

pub(super) fn message(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    match msg {
        favorites::WM_FAVORITES => {
            with_app(App::poll_favorites);
        }
        WM_KEYDOWN if matches!(wp.0, 13 | 27 | 37..=40) => {
            let handled = with_app(|a| {
                if a.ui.input.focused != Some(a.ui.sidebar) {
                    return false;
                }
                if !a.sidebar.shown() || a.strip_blocked() {
                    return false;
                }
                let rows = a.sidebar.keyboard_rows();
                let index = rows
                    .iter()
                    .position(|&h| Some(h) == a.sidebar.focused_row())
                    .unwrap_or(0);
                let Some(&current) = rows.get(index) else {
                    return false;
                };
                a.ui.input.keyboard_cues = true;
                match wp.0 {
                    13 => {
                        a.sidebar_click(current, false);
                    }
                    27 => {
                        a.sidebar.label_focus = None;
                        a.sidebar.favorites.focus = None;
                        a.ui.input.focus(&a.ui.tree, Some(a.ui.content), true);
                    }
                    37 | 39 => {
                        if a.sidebar.collapsed() {
                            return true;
                        }
                        let SideHit::Favorite(index) = current else {
                            return true;
                        };
                        let folder = &a.sidebar.favorites.rows[index].folder;
                        if a.sidebar.favorites.expanded.contains(&folder.path) == (wp.0 == 37) {
                            a.expand_favorite(index);
                        }
                    }
                    38 | 40 => {
                        let next = if wp.0 == 38 {
                            index.saturating_sub(1)
                        } else {
                            (index + 1).min(rows.len() - 1)
                        };
                        let next = rows.get(next).copied();
                        a.sidebar.focus_row(next);
                        let layout = a.sidebar_layout();
                        if let Some(r) = next.and_then(|h| layout.rect(h)) {
                            a.scroll_sidebar(
                                (r[3] - layout.viewport[3]).max(0.)
                                    + (r[1] - layout.viewport[1]).min(0.),
                            );
                        }
                    }
                    _ => {}
                }
                changed(a, true);
                true
            })
            .unwrap_or(false);
            if !handled {
                return None;
            }
        }
        WM_TIMER if wp.0 == reveal::TIMER => {
            with_app(|a| a.sidebar_tick(crate::anim::now_ms(), crate::anim::enabled()));
        }
        WM_TIMER if wp.0 == reorder::TIMER => {
            with_app(App::reorder_tick);
        }
        WM_SIDEBAR if wp.0 == reorder::RELEASE => {
            if with_app(|a| std::mem::take(&mut a.sidebar.release_pending)) == Some(true) {
                reorder::release(hwnd);
            }
        }
        WM_SIDEBAR if wp.0 == CLIP_HOSTS => {
            if let Some(edge) = with_app(App::sidebar_clip_edge) {
                edit::clip_sidebar(hwnd, edge);
            }
        }
        WM_SIDEBAR if wp.0 == SYNC_HOSTS => sync_shell_hosts(),
        WM_SIDEBAR => {
            with_app(App::poll_sidebar_services);
        }
        WM_DEVICECHANGE => {
            super::hub::post(super::hub::WM_DRIVES_CHANGED);
            with_app(App::signal_sidebar_device);
            return None;
        }
        WM_TIMER if wp.0 == services::TIMER_DEVICE => {
            with_app(App::sidebar_device_timer);
        }
        WM_TIMER if wp.0 == services::TIMER_DRIVE_POLL => {
            with_app(App::sidebar_drive_poll);
        }
        WM_TIMER if wp.0 == TIMER_TOOLTIP => {
            with_app(App::sidebar_tooltip_timer);
        }
        WM_SETCURSOR if lp.0 as u16 == HTCLIENT as u16 => {
            let mut point = POINT::default();
            // SAFETY: live HWND and stack point; queries do not alter capture or input.
            let captured = unsafe {
                GetCursorPos(&mut point).ok()?;
                ScreenToClient(hwnd, &mut point).as_bool().then_some(())?;
                GetCapture() == hwnd
            };
            let cursor = with_app(|a| a.sidebar_cursor(point, captured)).flatten()?;
            // SAFETY: shared system cursor resource, no ownership transferred.
            unsafe {
                SetCursor(LoadCursorW(None, cursor).ok()?);
            }
            return Some(LRESULT(1));
        }
        WM_MOUSEMOVE | WM_MOUSELEAVE | WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP
        | WM_MBUTTONDOWN | WM_MBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_MOUSEWHEEL
        | WM_MOUSEHWHEEL | WM_CAPTURECHANGED => {
            let mut point = screen_point(lp);
            // SAFETY: stack point and live HWND; capture query does not dispatch.
            let captured = unsafe {
                if matches!(msg, WM_MOUSEWHEEL | WM_MOUSEHWHEEL) {
                    ScreenToClient(hwnd, &mut point).as_bool().then_some(())?;
                }
                GetCapture() == hwnd
            };
            let effects = with_app(|a| a.sidebar_pointer(msg, wp, point, captured)).flatten()?;
            // SAFETY: capture/tracking may dispatch, with no APP borrow held.
            unsafe {
                if effects.track
                    && TrackMouseEvent(&mut TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    })
                    .is_err()
                {
                    with_app(|a| a.sidebar.tracking = false);
                }
                if effects.capture {
                    SetCapture(hwnd);
                }
                if effects.release && GetCapture() == hwnd {
                    let _ = ReleaseCapture();
                }
            }
            if effects.release || msg == WM_CAPTURECHANGED {
                with_app(App::refresh_sidebar_panel_use);
            }
            if effects.resize && with_app(|a| a.sidebar.pinned()).unwrap_or(false) {
                sync_shell_hosts();
            }
            if let Some((hit, middle)) = effects.click {
                if !matches!(hit, SideHit::TagDot(_)) {
                    rename::finish(false, false);
                }
                if with_app(|a| a.sidebar_click(hit, middle)).unwrap_or(false) {
                    sync_focus(false);
                }
                if hit == SideHit::Help {
                    help::hide_pending_editors();
                }
            }
            if let Some((hit, at)) = effects.popup {
                let started = Instant::now();
                rename::finish(false, false);
                if let Some(popup) = with_app(|a| a.sidebar_popup(hit, at)).flatten() {
                    client::show_menu(hwnd, popup, started);
                    with_app(App::recheck_sidebar_cursor);
                }
            }
        }
        _ => return None,
    }
    Some(LRESULT(0))
}

/// The sidebar's `UnifiedButtonStyle` buttons (12 §按钮): their hover fades (A15).
pub(super) fn keyboard_menu(hit: SideHit, point: POINT) {
    if let Some((hwnd, mut popup)) = with_app(|a| {
        a.sidebar_popup(Some(hit), [point.x, point.y])
            .map(|p| (a.hwnd, p))
    })
    .flatten()
    {
        popup.keyboard = true;
        client::show_menu(hwnd, popup, Instant::now());
        with_app(App::recheck_sidebar_cursor);
    }
}
pub(super) fn unified_button(hit: SideHit) -> bool {
    matches!(
        hit,
        SideHit::Toggle | SideHit::Help | SideHit::Log | SideHit::Workspace | SideHit::Settings
    )
}

fn set_sidebar_selection_pattern(
    hit: SideHit,
    element: &mut uia::chrome::ElementInfo,
    selected: bool,
) {
    element.selected = matches!(
        hit,
        SideHit::Home
            | SideHit::Bin
            | SideHit::Favorite(_)
            | SideHit::Drive(_)
            | SideHit::Cloud(_)
            | SideHit::Network(_)
            | SideHit::ColorLabel(_)
    )
    .then_some(selected);
}

#[cfg(test)]
mod fixtures;

#[cfg(test)]
mod accessibility_tests {
    use super::*;

    #[test]
    fn uia_sidebar_collapsible_favorite_keeps_selection_pattern() {
        use windows::Win32::UI::Accessibility::UIA_TreeItemControlTypeId;
        for expanded in [false, true] {
            for selected in [false, true] {
                let mut element = uia::chrome::ElementInfo::new(
                    uia::chrome::Surface::Sidebar,
                    20,
                    0,
                    UIA_TreeItemControlTypeId,
                    String::new(),
                    [0., 0., 100., 24.],
                );
                element.focusable = true;
                element.expanded = Some(expanded);
                set_sidebar_selection_pattern(SideHit::Favorite(0), &mut element, selected);
                assert_eq!(element.selected, Some(selected));
                assert_eq!(element.expanded, Some(expanded));
                set_sidebar_selection_pattern(SideHit::GroupToggle, &mut element, false);
                assert_eq!(element.selected, None);
            }
        }
    }
}
