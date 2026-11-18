use super::*;
use crate::workspace::PaneId;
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
fn log_singleton_and_last_tab_home_rule() {
    assert_eq!(
        log_index([TabKind::Home, TabKind::Log, TabKind::Folder]),
        Some(1)
    );
    assert_eq!(log_index([TabKind::Home]), None);
    assert!(needs_home_before_close(TabKind::Log, 1));
    assert!(!needs_home_before_close(TabKind::Log, 2));
    assert!(!needs_home_before_close(TabKind::Home, 1));
}
