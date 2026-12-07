//! Classic dual pane (M5.7, spec 05 §经典双窗格, prd decision 10): the toggle
//! state machine, the parked right pane, divider drag and the right pane's start
//! location / view (`Tab2StartupBehavior` / `Tab2StartupViewMode`). Pure.
use super::{geometry::clamp_split_ratio, HasId, PaneId, Side, TabId, Workspace, Workspaces};
use oriel_core::view_mode::ViewMode;
use std::path::{Path, PathBuf};

/// Default per-tab split ratio (05: `TabItem.SplitRatio = 0.5`).
pub const DEFAULT_RATIO: f64 = 0.5;

/// The right pane of a tab whose split is off, kept for the next toggle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Parked {
    pub right: PaneId,
    pub ratio: f64,
}

/// `MultiPaneLayoutMode` (05 §布局模式总览): 0 Classic (default), 1 Tiled,
/// 2 Floating; clamped.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum LayoutMode {
    #[default]
    Classic,
    Tiled,
    Floating,
}
impl LayoutMode {
    pub fn from_setting(value: Option<f64>) -> Self {
        match value
            .filter(|v| v.is_finite())
            .map_or(0, |v| v.clamp(0.0, 2.0) as i64)
        {
            1 => Self::Tiled,
            2 => Self::Floating,
            _ => Self::Classic,
        }
    }
    pub const fn setting(self) -> u8 {
        match self {
            Self::Classic => 0,
            Self::Tiled => 1,
            Self::Floating => 2,
        }
    }
    pub const fn layout(self) -> Option<super::Layout> {
        match self {
            Self::Classic => None,
            Self::Tiled => Some(super::Layout::Tiled),
            Self::Floating => Some(super::Layout::Floating),
        }
    }
}

/// What Ctrl+Shift+E / the split button does to the active tab.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Toggle {
    /// Bin tab (05: "回收站标签 → 不做任何事") or a multi-pane tab (M5.8).
    Refused,
    /// Single → classic: reuse the parked right pane, or create one.
    Open {
        left: PaneId,
        reuse: Option<PaneId>,
        ratio: f64,
    },
    /// Classic → single: the right pane is parked, the left one stays.
    Close { left: PaneId, right: PaneId },
}
pub fn toggle(workspace: &Workspace, parked: Option<Parked>, active_in_bin: bool) -> Toggle {
    match workspace {
        Workspace::Single(_) if active_in_bin => Toggle::Refused,
        Workspace::Single(left) => Toggle::Open {
            left: *left,
            reuse: parked.map(|p| p.right),
            ratio: parked.map_or(DEFAULT_RATIO, |p| p.ratio),
        },
        Workspace::Classic { left, right, .. } => Toggle::Close {
            left: *left,
            right: *right,
        },
        Workspace::Pending(_) | Workspace::Multi { .. } => Toggle::Refused,
    }
}

impl<P: HasId> Workspaces<P> {
    /// Single(left) → Classic with `right` active (05 §打开经典分割 step 6).
    pub fn open_classic(&mut self, right: PaneId, ratio: f64) -> bool {
        let tab = &mut self.tabs[self.active_tab];
        let Workspace::Single(left) = tab.workspace else {
            return false;
        };
        tab.workspace = Workspace::Classic {
            left,
            right,
            ratio,
            active: Side::Right,
        };
        tab.parked = None;
        true
    }
    /// Classic → Single(left), the right pane parked with the ratio; returns it.
    pub fn close_classic(&mut self) -> Option<PaneId> {
        let tab = &mut self.tabs[self.active_tab];
        let Workspace::Classic {
            left, right, ratio, ..
        } = tab.workspace
        else {
            return None;
        };
        tab.workspace = Workspace::Single(left);
        tab.parked = Some(Parked { right, ratio });
        Some(right)
    }
    /// The ratio of tab `id` (only while its classic split is shown).
    pub fn set_split_ratio(&mut self, id: TabId, value: f64) -> bool {
        match self.tabs.iter_mut().find(|t| t.id == id) {
            Some(super::Tab {
                workspace: Workspace::Classic { ratio, .. },
                ..
            }) => {
                *ratio = value;
                true
            }
            _ => false,
        }
    }
    /// The active tab's classic ratio while split (`None` = single / multi).
    pub fn split_ratio(&self) -> Option<f64> {
        match self.active_tab().workspace {
            Workspace::Classic { ratio, .. } => Some(ratio),
            _ => None,
        }
    }
    /// The visible pane after `id` in layout order (F6 / Shift+F6).
    pub fn cycle_pane(&self, reverse: bool) -> Option<PaneId> {
        let workspace = &self.active_tab().workspace;
        let n = workspace.pane_count();
        if n < 2 {
            return None;
        }
        let i = workspace.pane_ids().position(|p| p == self.active_id())?;
        workspace.pane_at_index(if reverse {
            (i + n - 1) % n
        } else {
            (i + 1) % n
        })
    }
}

/// Classic divider drag (05 §拖动分隔条): the ratio belongs to the tab where
/// the drag started; positions in physical px relative to anything fixed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DividerDrag {
    pub tab: TabId,
    start_x: f64,
    start_left: f64,
    total: f64,
}
impl DividerDrag {
    /// `left` / `total` = left column width / left + right widths at the press.
    pub fn begin(tab: TabId, x: f64, left: f64, total: f64) -> Option<Self> {
        (total.is_finite() && total > 0.0).then_some(Self {
            tab,
            start_x: x,
            start_left: left,
            total,
        })
    }
    /// The new ratio for a pointer at `x`, for tab `active` (a different active
    /// tab than the drag's → `None`, the new tab is never touched).
    pub fn ratio_at(&self, active: TabId, x: f64) -> Option<f64> {
        (active == self.tab).then(|| {
            clamp_split_ratio(
                self.total,
                (self.start_left + x - self.start_x) / self.total,
            )
        })
    }
}

/// Where the right pane starts (05 §打开经典分割 step 3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RightStart {
    Home,
    Folder(PathBuf),
}
/// `Tab2StartupBehavior` 0 Home (default) / 1 `RightPanePath` → first drive →
/// profile / 2 `Tab2StartupPath` when usable (else Home).
pub fn right_start(
    behavior: Option<f64>,
    custom: Option<&str>,
    saved: Option<&str>,
    exists: impl Fn(&Path) -> bool,
    first_drive: Option<PathBuf>,
    profile: Option<PathBuf>,
) -> RightStart {
    let behavior = behavior
        .filter(|v| v.is_finite())
        .map_or(0, |v| v.clamp(0.0, 2.0) as i64);
    if behavior == 0 {
        return RightStart::Home;
    }
    let usable = |p: Option<&str>| {
        p.filter(|p| {
            !p.trim().is_empty()
                && *p != "PC"
                && oriel_core::settings::schema::valid_startup_path(p)
        })
        .map(PathBuf::from)
        .filter(|p| {
            oriel_core::location::VirtualLocation::from_path(p).is_some()
                || p.is_absolute() && exists(p)
        })
    };
    if behavior == 2 {
        return usable(custom).map_or(RightStart::Home, RightStart::Folder);
    }
    usable(saved)
        .or(first_drive)
        .or(profile)
        .map_or(RightStart::Home, RightStart::Folder)
}
/// Stored view enum, independent of the settings combo's display index (List = 8).
pub fn right_view(mode: Option<f64>) -> ViewMode {
    mode.filter(|v| v.is_finite() && v.fract() == 0.)
        .and_then(|v| ViewMode::from_i64(v as i64))
        .filter(|m| m.is_folder_view())
        .unwrap_or(ViewMode::MillerColumns)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug)]
    struct P(PaneId);
    impl HasId for P {
        fn pane_id(&self) -> PaneId {
            self.0
        }
    }
    fn ws() -> Workspaces<P> {
        Workspaces::single(P(PaneId(1)))
    }

    #[test]
    fn toggle_state_machine_keeps_the_right_pane_and_refuses_bin_and_multi() {
        let mut w = ws();
        let t = toggle(&w.active_tab().workspace, w.active_tab().parked, false);
        assert_eq!(
            t,
            Toggle::Open {
                left: PaneId(1),
                reuse: None,
                ratio: 0.5
            }
        );
        // Bin tab: nothing happens.
        assert_eq!(
            toggle(&w.active_tab().workspace, None, true),
            Toggle::Refused
        );
        w.insert(P(PaneId(2)));
        assert!(w.open_classic(PaneId(2), 0.5));
        assert_eq!(w.active_id(), PaneId(2), "opening activates the right pane");
        assert_eq!(w.visible(), vec![PaneId(1), PaneId(2)]);
        assert!(!w.open_classic(PaneId(2), 0.5), "already split");
        assert!(w.set_split_ratio(w.active_tab().id, 0.7));
        assert_eq!(w.split_ratio(), Some(0.7));
        assert_eq!(
            toggle(&w.active_tab().workspace, None, true),
            Toggle::Close {
                left: PaneId(1),
                right: PaneId(2)
            },
            "leaving split works even from a pane in the bin"
        );
        assert_eq!(w.close_classic(), Some(PaneId(2)));
        assert_eq!(w.active_id(), PaneId(1), "closing activates the left pane");
        assert_eq!(w.visible(), vec![PaneId(1)]);
        assert_eq!(w.active_tab().all_panes(), vec![PaneId(1), PaneId(2)]);
        assert_eq!(w.split_ratio(), None);
        assert!(!w.set_split_ratio(w.active_tab().id, 0.3));
        // The next toggle reuses the parked pane and its ratio.
        assert_eq!(
            toggle(&w.active_tab().workspace, w.active_tab().parked, false),
            Toggle::Open {
                left: PaneId(1),
                reuse: Some(PaneId(2)),
                ratio: 0.7
            }
        );
        assert!(w.open_classic(PaneId(2), 0.7));
        assert_eq!(w.active_tab().parked, None);
        assert_eq!(w.cycle_pane(false), Some(PaneId(1)));
        assert_eq!(w.cycle_pane(true), Some(PaneId(1)));
        w.activate(PaneId(1));
        assert_eq!(w.cycle_pane(false), Some(PaneId(2)));
        let multi = Workspace::Multi {
            panes: vec![],
            active: PaneId(1),
            layout: Default::default(),
            arrangement: Default::default(),
            col_weights: vec![],
            row_weights: vec![],
        };
        assert_eq!(toggle(&multi, None, false), Toggle::Refused);
    }

    #[test]
    fn divider_drag_follows_the_spec_examples_and_its_own_tab() {
        let (a, b) = (TabId(1), TabId(2));
        let d = DividerDrag::begin(a, 500.0, 500.0, 1000.0).unwrap();
        assert_eq!(d.ratio_at(a, 700.0), Some(0.7));
        assert_eq!(d.ratio_at(a, 5000.0), Some(0.85));
        assert_eq!(d.ratio_at(a, -5000.0), Some(0.15));
        // A tab switch mid-drag never touches the new tab.
        assert_eq!(d.ratio_at(b, 700.0), None);
        assert!(DividerDrag::begin(a, 0.0, 0.0, 0.0).is_none());
        assert!(DividerDrag::begin(a, 0.0, 0.0, f64::NAN).is_none());
        // Ratio ownership: set only on the drag's tab.
        let mut w = ws();
        w.insert(P(PaneId(2)));
        w.open_classic(PaneId(2), 0.5);
        let tab = w.active_tab().id;
        let drag = DividerDrag::begin(tab, 500.0, 500.0, 1000.0).unwrap();
        assert!(w.set_split_ratio(tab, drag.ratio_at(tab, 700.0).unwrap()));
        assert_eq!(w.split_ratio(), Some(0.7));
        assert!(!w.set_split_ratio(TabId(99), 0.2), "unknown tab");
    }

    #[test]
    fn right_pane_start_and_view_follow_tab2_settings() {
        let exists = |p: &Path| p == Path::new("D:\\keep") || p == Path::new("E:\\custom");
        let drive = Some(PathBuf::from("C:\\"));
        let home = Some(PathBuf::from("C:\\Users\\me"));
        let start =
            |b, c, s, d: Option<PathBuf>, h: Option<PathBuf>| right_start(b, c, s, exists, d, h);
        assert_eq!(
            start(None, None, Some("D:\\keep"), drive.clone(), home.clone()),
            RightStart::Home
        );
        assert_eq!(start(Some(0.0), None, None, None, None), RightStart::Home);
        assert_eq!(
            start(
                Some(1.0),
                None,
                Some("D:\\keep"),
                drive.clone(),
                home.clone()
            ),
            RightStart::Folder("D:\\keep".into())
        );
        assert_eq!(
            start(
                Some(1.0),
                None,
                Some("D:\\gone"),
                drive.clone(),
                home.clone()
            ),
            RightStart::Folder("C:\\".into())
        );
        assert_eq!(
            start(Some(1.0), None, Some("PC"), None, home.clone()),
            RightStart::Folder("C:\\Users\\me".into())
        );
        assert_eq!(
            start(
                Some(2.0),
                Some("E:\\custom"),
                Some("D:\\keep"),
                drive.clone(),
                None
            ),
            RightStart::Folder("E:\\custom".into())
        );
        assert_eq!(
            start(Some(2.0), Some(""), Some("D:\\keep"), drive.clone(), None),
            RightStart::Home
        );
        assert_eq!(
            start(Some(7.0), Some("E:\\custom"), None, None, None),
            RightStart::Folder("E:\\custom".into())
        );
        assert_eq!(start(Some(1.0), None, None, None, None), RightStart::Home);
        assert_eq!(right_view(None), ViewMode::MillerColumns);
        assert_eq!(right_view(Some(1.0)), ViewMode::Details);
        assert_eq!(right_view(Some(2.0)), ViewMode::IconSmall);
        assert_eq!(right_view(Some(8.0)), ViewMode::List);
        assert_eq!(right_view(Some(3.0)), ViewMode::IconMedium);
        assert_eq!(right_view(Some(9.0)), ViewMode::MillerColumns);
        assert_eq!(LayoutMode::from_setting(None), LayoutMode::Classic);
        assert_eq!(LayoutMode::from_setting(Some(1.0)), LayoutMode::Tiled);
        assert_eq!(LayoutMode::from_setting(Some(5.0)), LayoutMode::Floating);
        assert_eq!(
            LayoutMode::from_setting(Some(f64::NAN)),
            LayoutMode::Classic
        );
    }
}
