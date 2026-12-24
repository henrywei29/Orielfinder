use super::*;
use crate::workspace::{geometry::Bounds, transfer::Shape, PaneId};
struct P(PaneId);
impl HasId for P {
    fn pane_id(&self) -> PaneId {
        self.0
    }
}
fn tabs() -> Workspaces<P> {
    let mut w = Workspaces::single(P(PaneId(1)));
    for i in 2..=5 {
        w.insert(P(PaneId(i)));
        w.push_tab(Workspace::Single(PaneId(i)));
    }
    w
}
#[test]
fn close_rules_and_plans() {
    assert_eq!(after_close(0, 0, 1), None);
    assert_eq!(after_close(2, 2, 5), Some(2));
    assert_eq!(after_close(4, 4, 5), Some(3));
    assert_eq!(after_close(3, 1, 5), Some(2));
    assert_eq!(after_close(1, 3, 5), Some(1));
    assert_eq!(
        close_others(2, 5),
        ClosePlan {
            indices: vec![4, 3, 1, 0],
            active: 0
        }
    );
    assert_eq!(
        close_right(2, 4, 5),
        ClosePlan {
            indices: vec![4, 3],
            active: 2
        }
    );
    assert_eq!(close_right(2, 1, 5).active, 1);
    assert!(close_right(4, 4, 5).indices.is_empty());
}
#[test]
fn insert_duplicate_activate_remove_and_cycle() {
    let mut w = tabs();
    w.activate_tab(2);
    let id = w.insert_tab(3, Workspace::Single(PaneId(9)));
    assert_eq!(w.tab_index(id), Some(3));
    assert_eq!(w.active_tab, 2);
    assert!(w.activate_tab(3));
    assert!(!w.activate_tab(90));
    w.remove_tab(0);
    assert_eq!(w.active_tab, 2);
    assert_eq!(w.remove_tab(2).unwrap().id, id);
    assert_eq!(w.active_tab, 2);
    assert_eq!(cycle(0, 5, true), Some(4));
    assert_eq!(cycle(4, 5, false), Some(0));
    assert_eq!(cycle(0, 1, false), Some(0));
    assert_eq!(cycle(0, 0, false), None);
}
#[test]
fn reorder_tracks_identity_for_every_active_from_and_to() {
    for active in 0..5 {
        for from in 0..5 {
            for to in 0..5 {
                let mut w = tabs();
                w.activate_tab(active);
                let id = w.active_tab().id;
                w.move_tab(from, to);
                assert_eq!(w.active_tab().id, id);
                assert_eq!(w.tabs.len(), 5);
            }
        }
    }
}
#[test]
fn strip_width_scroll_clipping_and_empty_caption() {
    let l = StripLayout::compute(8.0, 800.0, 2, 0, 0.0, 96);
    assert_eq!(l.width, 156.0);
    assert_eq!(l.hit(20.0, 20.0), Some(StripHit::Tab(0)));
    assert_eq!(l.hit(145.0, 20.0), Some(StripHit::Close(0)));
    assert_eq!(l.hit(330.0, 20.0), Some(StripHit::New));
    assert_eq!(l.hit(500.0, 20.0), None);
    let l = StripLayout::compute(8.0, 300.0, 10, 9, 0.0, 144);
    assert_eq!(l.width, 60.0);
    let scroll = l.scroll_into_view(9);
    let l = StripLayout::compute(8.0, 300.0, 10, 9, scroll, 144);
    assert!(l.tabs[9][2] <= l.tab_viewport()[2]);
    assert!(l.tabs[9][0] >= 8.0);
    assert_eq!(l.scroll_into_view(0), 0.0);
    assert!(l
        .physical_rects(false)
        .iter()
        .all(|r| r.left >= 12 && r.right <= 450));
    assert_eq!(l.hit(275.0, 20.0), Some(StripHit::New));
    assert_eq!(
        StripLayout::compute(0.0, 0.0, 0, 0, 0.0, 96).hit(0.0, 20.0),
        None
    );
}
#[test]
fn strip_action_buttons_share_title_center_size_and_hit_regions_at_each_dpi() {
    for dpi in [96, 144, 192] {
        for count in [1, 2, 30] {
            let l = StripLayout::compute(8.0, 800.0, count, 0, 0.0, dpi);
            let title_center = (l.tabs[0][1] + l.tabs[0][3]) * 0.5;
            for rect in [l.closes[0], l.new] {
                assert_eq!((rect[1] + rect[3]) * 0.5, title_center);
                assert_eq!(rect[2] - rect[0], 24.0);
                assert_eq!(rect[3] - rect[1], 24.0);
                assert!(rect[1] >= l.tabs[0][1] && rect[3] <= l.viewport[3]);
            }
            let x = (l.new[0] + l.new[2]) * 0.5;
            assert_eq!(l.hit(x, title_center), Some(StripHit::New));
            let scale = dpi as f32 / 96.0;
            let physical = l.physical_rects(false);
            let plus = physical.last().unwrap();
            assert_eq!(plus.bottom - plus.top, (24.0 * scale) as i32);
            assert_eq!(plus.top + plus.bottom, (title_center * 2.0 * scale) as i32);
        }
    }
}

#[test]
fn empty_and_narrow_strips_never_publish_inverted_regions() {
    for width in [0.0, 8.0, 20.0, 38.0, 60.0] {
        let l = StripLayout::compute(8.0, width, 3, 2, f32::NAN, 192);
        assert!(l.new[2] >= l.new[0]);
        assert!(l.new[3] >= l.new[1]);
        assert!(l
            .physical_rects(false)
            .iter()
            .all(|r| r.right > r.left && r.bottom > r.top));
        assert!(l.scroll.is_finite());
    }
}
#[test]
fn caption_regions_preserve_buttons_and_resize_at_every_dpi() {
    use crate::geometry::{caption_geometry, hit_test, Hit};
    for dpi in [96, 144, 192] {
        let s = dpi as f32 / 96.0;
        let g = caption_geometry((1120.0 * s) as i32, (740.0 * s) as i32, dpi, 0);
        let l = StripLayout::compute(8.0, g.buttons[0].left as f32 / s, 2, 0, 0.0, dpi);
        let rects = l.physical_rects(false);
        let hit = |x: f32, y: f32, max| hit_test(&g, (x * s) as i32, (y * s) as i32, max, &rects);
        for x in [20.0, 145.0, 330.0] {
            assert_eq!(hit(x, 20.0, false), Hit::Client);
        }
        assert_eq!(hit(500.0, 20.0, false), Hit::Caption);
        assert_eq!(hit(20.0, 2.0, false), Hit::Top);
        assert_eq!(hit(20.0, 2.0, true), Hit::Caption);
        for (r, h) in g
            .buttons
            .iter()
            .zip([Hit::Minimize, Hit::Maximize, Hit::Close])
        {
            assert_eq!(
                hit_test(
                    &g,
                    (r.left + r.right) / 2,
                    (r.top + r.bottom) / 2,
                    false,
                    &rects
                ),
                h
            );
        }
    }
}
#[test]
fn hover_clock_restart_leave_active_and_drop() {
    let mut h = HoverSwitch::default();
    let t = Duration::from_millis;
    assert_eq!(h.hover(Some(1), 0, t(0)), None);
    assert_eq!(h.hover(Some(1), 0, t(699)), None);
    assert_eq!(h.hover(Some(2), 0, t(700)), None);
    assert_eq!(h.hover(Some(2), 0, t(1399)), None);
    assert_eq!(h.hover(Some(2), 0, t(1400)), Some(2));
    h.hover(Some(1), 0, t(1500));
    h.leave();
    assert_eq!(h.hover(Some(1), 0, t(2500)), None);
    h.hover(None, 0, t(2600));
    assert_eq!(h.pending(), None);
    h.hover(Some(0), 0, t(2700));
    assert_eq!(h.pending(), None);
    h.hover(Some(1), 0, t(2800));
    h.dropped();
    assert_eq!(h.pending(), None);
    // The window timer is the clock: firing switches the pending tab once,
    // never the active one, and nothing without a pending tab.
    assert_eq!(h.fire(0), None);
    h.hover(Some(2), 0, t(3000));
    assert_eq!(h.fire(0), Some(2));
    assert_eq!(h.fire(0), None);
    h.hover(Some(1), 0, t(3100));
    assert_eq!(h.fire(1), None);
}
#[test]
fn folders_drives_and_multiple_selection_keep_order_ignore_files() {
    assert_eq!(
        new_tab_targets([
            (PathBuf::from("D:\\"), true),
            (PathBuf::from("a.txt"), false),
            (PathBuf::from("sub"), true)
        ]),
        vec![PathBuf::from("D:\\"), PathBuf::from("sub")]
    );
}
#[test]
fn restored_tabs_have_no_panes_until_the_factory_runs_once() {
    use oriel_core::session::{Session, TabRecord};
    let pending = TabRecord {
        id: "legacy-id".into(),
        header: "Saved folder".into(),
        path: Some(r"D:\elsewhere".into()),
        view: ViewMode::List,
        icon_size: 96,
        kind: TabKind::Folder,
    };
    let mut ws = Workspaces::single(P(PaneId(10)));
    ws.install_session(Session {
        tabs: vec![pending.clone(), pending.clone()],
        active: 1,
    });
    assert_eq!(ws.active_tab, 1);
    assert_eq!(ws.ids(), [PaneId(10)]);
    assert!(ws.tabs[0].all_panes().is_empty());
    assert!(!ws.activate_tab(0));
    assert_eq!(
        ws.tabs[0].session_record(|_| panic!("lazy record must bypass pane lookup")),
        Some(pending.clone())
    );
    let mut calls = 0;
    assert!(ws.materialize_tab(0, |record| {
        calls += 1;
        assert_eq!(record, &pending);
        Some(P(PaneId(11)))
    }));
    assert!(!ws.materialize_tab(0, |_| panic!("factory called again")));
    assert_eq!(calls, 1);
    assert!(ws.activate_tab(0));
    assert_eq!(ws.tabs[0].all_panes(), [PaneId(11)]);
    assert_eq!(ws.ids(), [PaneId(10), PaneId(11)]);
}

#[test]
fn session_record_projects_only_the_active_pane_of_a_shaped_tab() {
    use crate::workspace::{Arrangement, Layout, MultiPane, Side};
    for workspace in [
        Workspace::Classic {
            left: PaneId(1),
            right: PaneId(2),
            ratio: 0.5,
            active: Side::Right,
        },
        Workspace::Multi {
            panes: [PaneId(1), PaneId(2)]
                .into_iter()
                .map(|id| MultiPane {
                    id,
                    bounds: Bounds::new(0.0, 0.0, 100.0, 100.0),
                    z: 0,
                })
                .collect(),
            active: PaneId(2),
            layout: Layout::Tiled,
            arrangement: Arrangement::Grid,
            col_weights: vec![],
            row_weights: vec![],
        },
    ] {
        let tab = Tab::new(TabId(5), workspace);
        let record = tab
            .session_record(|id| {
                assert_eq!(id, PaneId(2));
                Some(TabSnapshot {
                    header: "right".into(),
                    path: Some(r"D:\right".into()),
                    view: ViewMode::Details,
                    kind: TabKind::Folder,
                    icon_size: 256,
                    panes: Vec::new(),
                    shape: Shape::Single,
                    session_id: None,
                    restore_folder: false,
                })
            })
            .unwrap();
        assert!(!record.id.is_empty());
        assert_eq!(
            (record.path.as_deref(), record.icon_size),
            (Some(r"D:\right"), 256)
        );
    }
}

#[test]
fn replacement_builds_only_the_clamped_active_tab_and_releases_all_old_panes() {
    use crate::workspace::{classic::Parked, Arrangement, Layout, MultiPane, Side};
    let multi = |ids: [u32; 2]| Workspace::Multi {
        panes: ids
            .map(|id| MultiPane {
                id: PaneId(id),
                bounds: Bounds::new(0.0, 0.0, 100.0, 100.0),
                z: 0,
            })
            .into(),
        active: PaneId(ids[0]),
        layout: Layout::Tiled,
        arrangement: Arrangement::Grid,
        col_weights: vec![],
        row_weights: vec![],
    };
    let mut w = Workspaces::single(P(PaneId(1)));
    for id in 2..=9 {
        w.insert(P(PaneId(id)));
    }
    w.push_tab(Workspace::Classic {
        left: PaneId(2),
        right: PaneId(3),
        ratio: 0.5,
        active: Side::Right,
    });
    w.push_tab(Workspace::Single(PaneId(4)));
    w.tabs[2].parked = Some(Parked {
        right: PaneId(5),
        ratio: 0.5,
    });
    w.push_tab(multi([6, 7]));
    w.push_tab(Workspace::Single(PaneId(8)));
    w.tabs[4].parked_multi = Some(multi([8, 9]));

    let record = TabRecord {
        id: "saved".into(),
        header: "Album".into(),
        path: Some(r"D:\album".into()),
        view: ViewMode::Details,
        icon_size: 256,
        kind: TabKind::Folder,
    };
    let session = Session {
        tabs: vec![record.clone(), record.clone()],
        active: 100,
    };
    let original = w.tabs.clone();
    assert!(w
        .replace_session(
            Session {
                tabs: vec![],
                active: 0
            },
            |_| panic!("empty session loads a pane")
        )
        .is_none());
    assert!(w.replace_session(session.clone(), |_| None).is_none());
    assert_eq!(w.tabs, original);
    let mut builds = 0;
    let retired = w
        .replace_session(session, |active| {
            builds += 1;
            assert_eq!((active.view, active.icon_size), (ViewMode::Details, 256));
            Some(P(PaneId(10)))
        })
        .unwrap();
    assert_eq!(builds, 1);
    assert_eq!(w.active_tab, 1);
    assert_eq!(w.active_id(), PaneId(10));
    assert_eq!(w.tabs[0].workspace, Workspace::Pending(record));
    let mut shutdowns = Vec::new();
    for tab in retired {
        tab.release_panes(|id| {
            shutdowns.push(id);
            w.remove(id).is_some()
        });
    }
    assert_eq!(shutdowns, (1..=9).map(PaneId).collect::<Vec<_>>());
    assert_eq!(w.ids(), [PaneId(10)]);
}
