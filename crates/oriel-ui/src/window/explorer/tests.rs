use super::*;
use oriel_fs::{Entry, FolderListing};

#[test]
fn bug054_first_missed_presentation_can_settle_on_the_next_frame() {
    for (settled, visual_from) in [(true, Some(17)), (true, None), (false, Some(17))] {
        let (painted, rx) = mpsc::channel();
        let pending = Pending {
            pane: PaneId(1),
            generation: 1,
            applied: true,
            retried: false,
            request: Request {
                target: target(),
                visual_from,
                painted,
                lease: Lease {
                    displayed: Arc::default(),
                    live: Arc::new(AtomicBool::new(true)),
                    destroyed: Arc::default(),
                    epoch: 0,
                    deadline: Instant::now() + Duration::from_secs(1),
                },
            },
        };
        let retry = pending.present(false, 2).unwrap();
        assert_eq!(rx.try_recv(), Err(mpsc::TryRecvError::Empty));
        assert!(retry.present(settled, 2).is_none());
        assert_eq!(
            rx.try_recv().ok(),
            settled.then_some(visual_from.map(|source| Visual {
                no: 2,
                pane: PaneId(1),
                target: target(),
                source,
            }))
        );
    }
}

fn target() -> Target {
    Target::new(
        r"D:\聊天 文件".into(),
        vec![r"D:\聊天 文件\a.txt".into(), r"D:\聊天 文件\乙.txt".into()],
    )
    .unwrap()
}

#[test]
fn bug068_archive_snapshot_requires_root_without_selection() {
    let path = PathBuf::from(r"D:\a.zip");
    let snapshot = Snapshot {
        tab: 11,
        view: 12,
        target: Target::archive(path.clone(), 0).unwrap(),
    };
    assert!(can_close(&snapshot, &snapshot, true, true));
    assert!(Target::archive(path.clone(), 1).is_none());
    assert!(Target::archive(path.join("child"), 0).is_none());
    assert!(Target::archive(r"D:\a.tar".into(), 0).is_none());
    assert!(Target::archive(r"\\server\share\a.zip".into(), 0).is_none());
    assert_eq!(Target::new(path.clone(), vec![]).unwrap().folder, path);
    let url = "file:///D:/a.zip";
    assert!(!native::location_matches(url, &snapshot.target.folder));
    assert!(
        native::initial_ready(Some(12), &snapshot, Duration::from_secs(1), |p| {
            native::location_matches(url, p)
        })
        .is_ok()
    );
}

#[test]
fn bug068_archive_is_accepted_at_once_but_a_folder_still_waits_for_its_selection() {
    let at = |target| Snapshot {
        tab: 11,
        view: 12,
        target,
    };
    let archive = at(Target::archive(r"D:\a.zip".into(), 0).unwrap());
    let folder = at(Target::new(r"D:\a".into(), vec![]).unwrap());
    let early = Duration::from_millis(30);
    assert!(native::initial_ready(Some(12), &archive, early, |_| true).is_ok());
    assert_eq!(
        native::initial_ready(Some(12), &archive, early, |_| false),
        Err(("same_view_location", 0))
    );
    assert_eq!(
        native::initial_ready(Some(12), &folder, early, |_| true),
        Err(("same_view_grace", 0))
    );
}

fn lease(left: Duration) -> Lease {
    Lease {
        displayed: Arc::default(),
        live: Arc::new(AtomicBool::new(true)),
        destroyed: Arc::default(),
        epoch: EPOCH.load(Ordering::Acquire),
        deadline: Instant::now() + left,
    }
}

#[test]
fn bug068_slow_explorer_gets_more_time_only_after_oriel_shows_the_archive() {
    let lease = lease(Duration::ZERO);
    assert_eq!(lease.native_guard(), Err("timeout"));
    let archive = Target::archive(r"D:\a.zip".into(), 0).unwrap();
    lease.displayed.set(archive).unwrap();
    assert_eq!(lease.native_guard(), Ok(()));
    // Shared with the recovery thread, which would otherwise return Explorer.
    assert_eq!(lease.clone().native_guard(), Ok(()));
    lease.live.store(false, Ordering::Release);
    assert_eq!(lease.native_guard(), Err("revoked"));
}

#[test]
fn bug068_opening_the_same_archive_again_keeps_the_hidden_window_ours() {
    let mut events = Events::default();
    let live = events.shown(7, 10, 11, 1).unwrap();
    assert!(events.opened_again(7, (10, 11)).is_none(), "not shown yet");
    let archive = Target::archive(r"D:\a.zip".into(), 0).unwrap();
    events.births[&7].displayed.set(archive).unwrap();
    assert!(events.opened_again(7, (10, 12)).is_none(), "another window");
    let expect_hide = events.opened_again(7, (10, 11)).unwrap();
    expect_hide.store(true, Ordering::Release);
    events.hidden(7, 11);
    assert!(live.load(Ordering::Acquire));
    // And again, long after the automatic SHOW of a new window.
    assert!(events.opened_again(7, (10, 11)).is_some());
    live.store(false, Ordering::Release);
    assert!(events.opened_again(7, (10, 11)).is_none(), "given back");
}

#[test]
fn bug068_waiting_for_the_page_keeps_watching_explorer() {
    let long = lease(Duration::from_secs(4));
    let (painted, rx) = mpsc::channel();
    let mut polls = 0;
    let stopped = receive(&rx, &long, || {
        polls += 1;
        if polls < 3 {
            Ok(())
        } else {
            Err("window_changed")
        }
    });
    assert_eq!((stopped, polls), (Err(Some("window_changed")), 3));
    let ok = || Ok::<(), &str>(());
    assert_eq!(receive(&rx, &lease(Duration::ZERO), ok), Err(None));
    painted.send(None).unwrap();
    assert_eq!(receive(&rx, &long, ok), Ok(None));
    drop(painted);
    assert_eq!(receive(&rx, &long, ok), Err(None));
}

#[test]
fn bug068_recorded_and_reported_archive_match_only_for_the_same_file() {
    let archive = |path: &str| Target::archive(path.into(), 0).unwrap();
    let recorded = archive(r"D:\下载\A.zip");
    assert!(recorded.same_archive(&archive(r"d:\下载\a.ZIP")));
    assert!(!recorded.same_archive(&archive(r"D:\其他\A.zip")));
    let folder = Target::new(r"D:\下载".into(), vec![]).unwrap();
    assert!(!recorded.same_archive(&folder));
    assert!(!folder.same_archive(&folder));
}

#[test]
fn bug068_reuse_archive_in_miller_with_parent_focused_but_require_active_column_for_ack() {
    use crate::workspace::Workspaces;
    let root = PathBuf::from(r"archive://D:\dir\a.zip");
    let mut s = make_pane(1, root.clone());
    s.navigation.commit(root.clone()).unwrap();
    assert!(!s.navigation.can_back());
    assert_eq!(
        s.navigation.parent_target().unwrap().0,
        Path::new(r"D:\dir")
    );
    s.views.mode = oriel_core::view_mode::ViewMode::MillerColumns;
    s.model.root = root.clone();
    s.views.miller.show_path(
        &root,
        &mut s.model,
        Some(Path::new(r"D:\dir")),
        false,
        false,
    );
    assert_ne!(
        s.views.miller.current_index(),
        s.views.miller.active_index()
    );
    assert!(!folder_pane(&s, &root));
    let panes = Workspaces::single(s);
    assert_eq!(matching_tab(&panes, &root), Some(0));
}

#[test]
fn bug068_archive_receipt_requires_list_or_password_at_virtual_root() {
    let path = PathBuf::from(r"D:\a.zip");
    let root = PathBuf::from(r"archive://D:\a.zip");
    let target = Target::archive(path.clone(), 0).unwrap();
    let mut s = make_pane(1, root.clone());
    s.model.root = root.clone();
    assert!(!target.matches(&s.model));
    s.model.set_listing(Arc::new(FolderListing {
        entries: vec![],
        timings: Default::default(),
        directory_mtime: 0,
    }));
    assert!(target.select(&mut s.model));
    let pending = Pending {
        pane: s.id,
        generation: s.load.generation,
        applied: true,
        retried: false,
        request: Request {
            target,
            visual_from: None,
            painted: mpsc::channel().0,
            lease: Lease {
                displayed: Arc::default(),
                live: Arc::new(AtomicBool::new(true)),
                destroyed: Arc::default(),
                epoch: 0,
                deadline: Instant::now() + Duration::from_secs(1),
            },
        },
    };
    assert!(pending.matches_frame(&s, s.id));
    s.model.set_folder_error(oriel_fs::ErrorKind::AccessDenied);
    assert!(!pending.matches_frame(&s, s.id));
    s.model
        .set_folder_error(oriel_fs::ErrorKind::ArchiveEncrypted);
    assert!(pending.request.target.select(&mut s.model));
    assert!(pending.matches_frame(&s, s.id));
    s.model.panel.password.extract = true;
    assert!(!pending.matches_frame(&s, s.id));
    s.model.panel.password.extract = false;
    s.views.mode = oriel_core::view_mode::ViewMode::MillerColumns;
    s.views
        .miller
        .show_path(&root, &mut s.model, None, true, false);
    assert!(pending.matches_frame(&s, s.id));
    s.model.root = path;
    assert!(!pending.matches_frame(&s, s.id));
}

#[test]
fn bug046_only_exact_local_children() {
    for p in [
        r"\\server\share",
        r"\\?\C:\local",
        "shell:Downloads",
        "D:relative",
        r"D:\a\..\b",
        "::{abc}",
    ] {
        assert!(Target::new(p.into(), vec![]).is_none());
    }
    for path in [
        r"D:\other\a.txt",
        r"D:\聊天 文件\a\b",
        r"D:\聊天 文件\a:stream",
    ] {
        assert!(Target::new(target().folder, vec![path.into()]).is_none());
    }
    assert!(Target::new(target().folder, vec![]).is_some());
}

#[test]
fn bug046_multi_select_uses_visible_listing_ids_and_verifies_every_item() {
    let target = target();
    let mut m = FolderModel::new(super::super::language::strings());
    m.root = target.folder.clone();
    assert!(!target.select(&mut m));
    m.set_listing(Arc::new(FolderListing {
        entries: ["a.txt", "x.txt", "乙.txt"]
            .iter()
            .map(|s| Entry::unkeyed(&s.encode_utf16().collect::<Vec<_>>(), 0, 0, 0))
            .collect(),
        timings: Default::default(),
        directory_mtime: 0,
    }));
    m.indices = vec![1, 2];
    assert!(!target.select(&mut m));
    assert!(m.selection.selected.is_empty());
    m.indices.push(0);
    assert!(target.select(&mut m));
    assert_eq!(m.selection.focus, Some(2));
    assert!(target.matches(&m));
    m.selection.selected.remove(&0);
    assert!(!target.matches(&m));
    m.selection.selected.insert(1);
    assert!(!target.matches(&m));
    m.load_error = true;
    assert!(!target.select(&mut m));
    m.load_error = false;
    m.root = r"D:\elsewhere".into();
    assert!(!target.select(&mut m));
}

#[test]
fn bug046_keep_explorer_on_races_or_no_ack() {
    let snap = Snapshot {
        tab: 11,
        view: 12,
        target: target(),
    };
    assert!(can_close(&snap, &snap, true, true));
    assert!(!can_close(&snap, &snap, false, true));
    assert!(!can_close(&snap, &snap, true, false));
    let mut other = snap.clone();
    other.view += 1;
    assert!(!can_close(&snap, &other, true, true));
    other = snap.clone();
    other.tab += 1;
    assert!(!can_close(&snap, &other, true, true));
    other = snap.clone();
    other.target.selected.clear();
    assert!(!can_close(&snap, &other, true, true));
    other = snap.clone();
    other.target.folder = "D:\\other".into();
    assert!(!can_close(&snap, &other, true, true));
}

#[test]
fn bug053_only_one_matching_hide_is_ours() {
    for (tid, owned) in [(11, true), (12, false)] {
        let mut e = Events::default();
        let live = e.shown(7, 10, 11, 120).unwrap();
        e.births[&7].expect_hide.store(true, Ordering::Release);
        e.hidden(7, tid);
        assert_eq!(live.load(Ordering::Acquire), owned);
        e.hidden(7, 11);
        assert!(!live.load(Ordering::Acquire));
        assert!(e.shown(7, 10, 11, 150).is_none());
        e.destroyed(7);
        let fresh = e.shown(7, 10, 11, 160).unwrap();
        e.hidden(7, 11);
        assert!(!fresh.load(Ordering::Acquire));
    }
}

#[test]
fn bug054_fresh_show_after_our_hide_keeps_only_the_original_lease_once() {
    for create_first in [false, true] {
        let mut e = Events::default();
        if create_first {
            e.created(7, 10, 11, 100);
            e.child_created(7, 41, true);
            e.child_created(7, 42, false);
        }
        let live = e.shown(7, 10, 11, 120).unwrap();
        if !create_first {
            e.child_created(7, 41, true);
            e.child_created(7, 42, false);
        }
        let b = &e.births[&7];
        assert!(!b.hidden && !b.placeholder.load(Ordering::Acquire));
        b.expect_hide.store(true, Ordering::Release);
        let r = b.reshow.clone().unwrap();
        assert_eq!(r.first_view.get(), Some(&42));
        r.state.store(Reshow::ARMED, Ordering::Release);
        e.hidden(7, 11);
        assert_eq!(r.take(), Ok(false));
        assert!(e.shown(7, 10, 11, 433).is_none());
        assert!(
            live.load(Ordering::Acquire),
            "Shell SHOW revoked the fresh frame"
        );
        assert_eq!(r.take(), Ok(true));
        e.births[&7].expect_hide.store(true, Ordering::Release);
        e.hidden(7, 11);
        assert!(e.shown(7, 10, 11, 470).is_none());
        assert!(!live.load(Ordering::Acquire));
    }
}

#[test]
fn bug054_fresh_reshow_rejects_missing_hide_changes_duplicates_and_late_events() {
    for case in [
        "pending", "view", "tab", "identity", "twice", "late", "revoked",
    ] {
        let mut e = Events::default();
        let live = e.shown(7, 10, 11, 120).unwrap();
        e.child_created(7, 41, true);
        e.child_created(7, 42, false);
        let b = &e.births[&7];
        b.expect_hide.store(true, Ordering::Release);
        let r = b.reshow.clone().unwrap();
        r.state.store(Reshow::ARMED, Ordering::Release);
        if case != "pending" {
            e.hidden(7, 11);
        }
        match case {
            "view" => e.child_created(7, 43, false),
            "tab" => e.child_created(7, 44, true),
            "twice" => assert!(e.shown(7, 10, 11, 432).is_none()),
            "revoked" => e.births[&7].revoke(),
            _ => {}
        }
        let pid = if case == "identity" { 12 } else { 10 };
        let tick = if case == "late" { 4120 } else { 433 };
        assert!(e.shown(7, pid, 11, tick).is_none());
        assert!(!live.load(Ordering::Acquire), "{case}");
    }
}

#[test]
fn bug053_preloaded_reshow_keeps_original_lease_after_view_swap() {
    for event_first in [false, true] {
        let (mut e, live, r) = preloaded_after_hide();
        if !event_first {
            assert_eq!(r.take(), Ok(false));
        }
        assert!(e.shown(7, 10, 11, 502).is_none());
        assert!(live.load(Ordering::Acquire), "automatic SHOW at +313 ms");
        assert_eq!(r.take(), Ok(true));
        assert!(r.take().is_err());
        e.births[&7].expect_hide.store(true, Ordering::Release);
        e.hidden(7, 11);
        assert!(live.load(Ordering::Acquire));
        assert!(e.shown(7, 10, 11, 579).is_none());
        assert!(!live.load(Ordering::Acquire));
    }
}

fn preloaded_after_hide() -> (Events, Arc<AtomicBool>, Arc<Reshow>) {
    let mut e = Events::default();
    e.initial(7, (10, 11), false, false, Some(41));
    e.births[&7]
        .initial_check
        .as_ref()
        .unwrap()
        .set(Ok(100))
        .unwrap();
    let live = e.shown(7, 10, 11, 189).unwrap();
    e.child_created(7, 42, false);
    let r = e.births[&7].reshow.clone().unwrap();
    e.births[&7].expect_hide.store(true, Ordering::Release);
    r.state.store(Reshow::ARMED, Ordering::Release);
    e.hidden(7, 11);
    e.child_created(7, 43, false);
    assert!(!e.births[&7].placeholder.load(Ordering::Acquire));
    (e, live, r)
}

#[test]
fn bug053_preloaded_reshow_ends_with_the_takeover_or_just_before_closing() {
    for tick in [502, 4189] {
        let (mut e, live, r) = preloaded_after_hide();
        if tick == 502 {
            assert!(r.stop());
        }
        assert!(e.shown(7, 10, 11, tick).is_none());
        assert!(!live.load(Ordering::Acquire));
    }
}

// Measured: a busy Explorer shows its new window again 1.1 to 1.7 s after the first time.
#[test]
fn slow_explorer_may_show_its_new_window_again_after_more_than_a_second() {
    for after in [1140, 1719, 3999] {
        let (mut e, live, r) = preloaded_after_hide();
        assert!(e.shown(7, 10, 11, 189 + after).is_none());
        assert!(live.load(Ordering::Acquire), "+{after} ms");
        assert_eq!(r.take(), Ok(true), "+{after} ms");
    }
}

#[test]
fn a_show_that_came_before_closing_asks_for_another_check() {
    let (mut e, live, r) = preloaded_after_hide();
    assert!(e.shown(7, 10, 11, 502).is_none());
    assert!(!r.stop(), "the selection may have changed with it");
    assert!(live.load(Ordering::Acquire));
    assert_eq!(r.take(), Ok(true));
}

#[test]
fn bug053_preloaded_reshow_does_not_revive_changed_tab_or_accept_two_shows() {
    for tab_change in [true, false] {
        let (mut e, live, _) = preloaded_after_hide();
        if tab_change {
            e.child_created(7, 44, true);
        } else {
            assert!(e.shown(7, 10, 11, 502).is_none());
        }
        assert!(e.shown(7, 10, 11, 503).is_none());
        assert!(!live.load(Ordering::Acquire));
    }
}

#[test]
fn bug053_reshow_revokes_inflight_and_cannot_rearm() {
    let mut e = Events::default();
    e.created(7, 10, 11, 100);
    let live = e.shown(7, 10, 11, 120).unwrap();
    assert!(e.shown(7, 10, 11, 150).is_none());
    assert!(!live.load(Ordering::Acquire));
    assert!(e.shown(7, 10, 11, 180).is_none());
}

#[test]
fn bug046_show_first_survives_delayed_create_once() {
    let mut e = Events::default();
    let live = e
        .shown(7, 10, 11, 1129)
        .expect("SHOW must start immediately");
    e.created(7, 10, 11, 1721);
    assert!(live.load(Ordering::Acquire));
    assert!(e.shown(7, 10, 11, 1800).is_none());
    e.destroyed(7);
    assert!(!live.load(Ordering::Acquire));
}

#[test]
fn bug046_hidden_precreation_can_wait_for_first_show() {
    let mut e = Events::default();
    e.created(7, 10, 11, 100);
    e.births.get_mut(&7).unwrap().hidden = true;
    let live = e.shown(7, 10, 11, 60_100).expect("hidden until SHOW");
    assert!(live.load(Ordering::Acquire));
    assert!(e.births[&7].reshow.is_some());
    assert!(e.shown(7, 10, 11, 60_101).is_none());
}

#[test]
fn bug046_pending_shell_registration_cannot_claim_first_show() {
    let mut e = Events::default();
    e.initial(7, (10, 11), false, false, Some(41));
    assert!(e.shown(7, 10, 11, 284).is_none());
    e.births[&7]
        .initial_check
        .as_ref()
        .unwrap()
        .set(Ok(284))
        .unwrap();
    assert!(e.shown(7, 10, 11, 285).is_none());
}

#[test]
fn bug046_registered_unknown_or_shown_during_check_stays_excluded() {
    for result in [
        Err("registered"),
        Err("collection_changed"),
        Ok(284),
        Ok(285),
    ] {
        let mut e = Events::default();
        e.initial(7, (10, 11), false, false, Some(41));
        e.births[&7]
            .initial_check
            .as_ref()
            .unwrap()
            .set(result)
            .unwrap();
        assert!(e.shown(7, 10, 11, 284).is_none());
        assert!(e.shown(7, 10, 11, 300).is_none());
    }
}

#[test]
fn bug046_hidden_view_rebuild_does_not_revoke_first_show() {
    let mut e = Events::default();
    e.created(7, 10, 11, 100);
    e.births.get_mut(&7).unwrap().hidden = true;
    e.child_created(7, 42, false);
    e.child_created(7, 43, false);
    let live = e.shown(7, 10, 11, 60_100).expect("preloaded view replaced");
    e.child_created(7, 43, false);
    e.child_created(7, 44, false);
    assert!(!live.load(Ordering::Acquire));
}

#[test]
fn bug046_preloaded_view_can_be_replaced_once_after_show() {
    let mut e = Events::default();
    e.initial(7, (10, 11), false, false, Some(41));
    e.births[&7]
        .initial_check
        .as_ref()
        .unwrap()
        .set(Ok(100))
        .unwrap();
    let live = e.shown(7, 10, 11, 189).unwrap();
    e.child_created(7, 42, false); // Placeholder enumerated at SHOW.
    e.child_created(7, 42, false); // Duplicate notification.
    e.child_created(7, 43, false); // Real view at +282 ms, before sampling.
    assert!(live.load(Ordering::Acquire));
    e.child_created(7, 43, false);
    assert!(live.load(Ordering::Acquire));
    e.child_created(7, 44, false);
    assert!(!live.load(Ordering::Acquire));
}

#[test]
fn bug046_preloaded_view_replacement_stops_at_first_snapshot() {
    let mut e = Events::default();
    e.initial(7, (10, 11), false, false, Some(41));
    e.births[&7]
        .initial_check
        .as_ref()
        .unwrap()
        .set(Ok(100))
        .unwrap();
    let live = e.shown(7, 10, 11, 189).unwrap();
    e.child_created(7, 42, false);
    e.births[&7].placeholder.store(false, Ordering::Release);
    e.child_created(7, 43, false);
    assert!(!live.load(Ordering::Acquire));
}

#[test]
fn bug046_next_preload_seen_from_creation_requires_same_tab() {
    let mut e = Events::default();
    e.created(7, 10, 11, 100);
    e.births.get_mut(&7).unwrap().hidden = true;
    let live = e.shown(7, 10, 11, 60_100).unwrap();
    // A replacement warm window can first report its tab during SHOW enumeration.
    e.child_created(7, 41, true);
    e.child_created(7, 42, false);
    e.child_created(7, 43, false);
    assert!(live.load(Ordering::Acquire));
    e.child_created(7, 44, true);
    assert!(!live.load(Ordering::Acquire));
}

#[test]
fn bug046_initial_unused_hidden_show_without_create() {
    let mut e = Events::default();
    e.initial(7, (10, 11), false, false, Some(41));
    e.child_created(7, 42, false);
    e.child_created(7, 43, false);
    e.births[&7]
        .initial_check
        .as_ref()
        .unwrap()
        .set(Ok(198))
        .unwrap();
    assert!(e.births[&7].hidden);
    assert!(e.shown(7, 10, 11, 199).is_some());
    assert!(e.births[&7].reshow.is_some());
    assert!(e.shown(7, 10, 11, 200).is_none());
}

#[test]
fn bug046_reject_existing_stale_or_wrong_identity_and_revoke_on_destroy() {
    let mut events = Events::default();
    events.existing.insert(1);
    events.created(1, 10, 12, 100);
    assert!(events.shown(1, 10, 12, 102).is_none());
    events.created(2, 10, 12, 100);
    assert!(events.shown(2, 11, 12, 102).is_none());
    events.created(3, 10, 12, 100);
    assert!(events.shown(3, 10, 13, 102).is_none());
    events.created(4, 10, 12, 100);
    assert!(events.shown(4, 10, 12, 6000).is_none());
    events.created(5, 10, 12, 100);
    let live = events.shown(5, 10, 12, 102).unwrap();
    assert!(events.shown(5, 10, 12, 104).is_none());
    events.destroyed(5);
    assert!(!live.load(Ordering::Acquire));
}

#[test]
fn bug046_first_view_create_can_repeat_for_same_child() {
    let mut e = Events::default();
    e.created(7, 10, 11, 100);
    let live = e.shown(7, 10, 11, 120).unwrap();
    for tab in [true, false] {
        e.child_created(7, 42, tab);
        e.child_created(7, 42, tab);
        assert!(live.load(Ordering::Acquire));
    }
    e.child_created(7, 43, false);
    assert!(!live.load(Ordering::Acquire));
}

#[test]
fn bug046_transient_tab_or_navigation_revokes_only_that_window() {
    for tab in [false, true] {
        let mut e = Events::default();
        e.created(1, 7, 9, 100);
        e.created(2, 7, 9, 101);
        let first = e.shown(1, 7, 9, 120).unwrap();
        let second = e.shown(2, 7, 9, 120).unwrap();
        e.child_created(1, 20, tab);
        assert!(first.load(Ordering::Acquire));
        e.child_created(1, 21, tab);
        e.destroyed(21);
        assert!(!first.load(Ordering::Acquire));
        assert!(second.load(Ordering::Acquire));
    }
}

#[test]
fn bug046_warm_show_must_be_unused_hidden_and_same_owner() {
    for (visible, iconic, used) in [
        (true, false, false),
        (false, true, false),
        (false, false, true),
    ] {
        let mut e = Events::default();
        e.initial(7, (10, 11), visible, iconic, (!used).then_some(41));
        e.created(7, 10, 11, 1);
        assert!(e.shown(7, 10, 11, 2).is_none());
    }
    for (pid, tid) in [(10, 12), (11, 11)] {
        let mut e = Events::default();
        e.initial(7, (10, 11), false, false, Some(41));
        e.births[&7]
            .initial_check
            .as_ref()
            .unwrap()
            .set(Ok(1))
            .unwrap();
        assert!(e.shown(7, pid, tid, 2).is_none());
        assert!(e.shown(7, 10, 11, 3).is_none());
    }
}

#[test]
fn bug046_rejected_show_or_hide_cannot_rearm() {
    let mut e = Events::default();
    e.block(7);
    e.created(7, 10, 11, 2);
    assert!(e.shown(7, 10, 11, 3).is_none());
    e.destroyed(7);
    let live = e.shown(7, 10, 11, 4).unwrap();
    e.block(7);
    assert!(!live.load(Ordering::Acquire));
    assert!(e.shown(7, 10, 11, 5).is_none());
}

#[test]
fn bug046_late_create_owner_mismatch_revokes_show() {
    let mut e = Events::default();
    let live = e.shown(7, 10, 11, 4).unwrap();
    e.created(7, 10, 12, 5);
    assert!(!live.load(Ordering::Acquire));
}

#[test]
fn bug046_warm_requires_confirmed_selection_and_never_restarts_on_change() {
    let full = Snapshot {
        tab: 3,
        view: 4,
        target: target(),
    };
    let mut empty = full.clone();
    empty.target.selected.clear();
    assert!(!settled(&empty, &empty, true).unwrap());
    assert!(settled(&empty, &empty, false).unwrap());
    assert!(!settled(&empty, &full, true).unwrap());
    assert!(settled(&full, &full, true).unwrap());
    assert!(settled(&full, &empty, true).is_err());
    let mut moved = full.clone();
    moved.target.folder = r"D:\other".into();
    assert!(settled(&full, &moved, true).is_err());
}

#[test]
fn bug046_only_initial_empty_selection_can_settle_late() {
    let selected = Snapshot {
        tab: 1,
        view: 2,
        target: target(),
    };
    let mut empty = selected.clone();
    empty.target.selected.clear();
    assert!(empty.selection_arrived(&selected));
    assert!(!selected.selection_arrived(&empty));
    empty.view += 1;
    assert!(!empty.selection_arrived(&selected));
    empty.view -= 1;
    empty.target.folder = r"D:\other".into();
    assert!(!empty.selection_arrived(&selected));
}

fn make_pane(id: u32, path: PathBuf) -> PaneState {
    use crate::pane::browse::{StartupLoad, Wake};
    use oriel_core::settings::Settings;
    let load = StartupLoad {
        loader: oriel_fs::FolderLoader::new(|_| {}).unwrap(),
        results: mpsc::channel().1,
        wake: Wake::default(),
        generation: 1,
        path,
        initial_error: None,
        fallback: None,
    };
    PaneState::new(
        PaneId(id),
        Some(oriel_core::view_mode::ViewMode::Details),
        &Settings::default(),
        load,
        Arc::default(),
    )
}

#[test]
fn bug054_receipt_survives_only_same_folder_refresh_with_same_selection() {
    use crate::pane::navigation::NavigationKind;
    for selected in [false, true] {
        let mut target = target();
        if !selected {
            target.selected.clear();
        }
        let folder = target.folder.clone();
        let mut s = make_pane(1, folder.clone());
        s.model.root = folder.clone();
        s.model.set_listing(Arc::new(FolderListing {
            entries: ["a.txt", "x.txt", "乙.txt"]
                .iter()
                .map(|name| Entry::unkeyed(&name.encode_utf16().collect::<Vec<_>>(), 0, 0, 0))
                .collect(),
            timings: Default::default(),
            directory_mtime: 0,
        }));
        assert!(target.select(&mut s.model));
        let (painted, rx) = mpsc::channel();
        let pending = Pending {
            pane: s.id,
            generation: s.load.generation,
            applied: true,
            retried: false,
            request: Request {
                target,
                visual_from: Some(17),
                painted,
                lease: Lease {
                    displayed: Arc::default(),
                    live: Arc::new(AtomicBool::new(true)),
                    destroyed: Arc::default(),
                    epoch: 0,
                    deadline: Instant::now() + Duration::from_secs(1),
                },
            },
        };
        pending.present(true, 2);
        let receipt = rx.recv().unwrap().unwrap();
        assert!(receipt.matches_pane(&s));
        s.id = PaneId(2);
        assert!(!receipt.matches_pane(&s));
        s.id = PaneId(1);
        s.location = Location::Home;
        assert!(!receipt.matches_pane(&s));
        s.location = Location::Folder;
        s.load.generation += 1;
        assert!(s
            .navigation
            .request(folder.clone(), NavigationKind::Refresh, None));
        assert!(receipt.matches_pane(&s), "refresh in progress");
        s.model.selection.selected.insert(1);
        assert!(!receipt.matches_pane(&s));
        s.model.selection.selected.remove(&1);
        s.navigation.commit(folder);
        assert!(receipt.matches_pane(&s), "refresh completed");
        s.model.selection.selected.insert(1);
        assert!(!receipt.matches_pane(&s));
        s.model.selection.selected.remove(&1);
        s.model.load_error = true;
        assert!(!receipt.matches_pane(&s));
        s.model.load_error = false;
        s.navigation.begin(r"D:\other".into(), None);
        assert!(!receipt.matches_pane(&s));
        s.navigation.commit(r"D:\other".into());
        assert!(!receipt.matches_pane(&s));
    }
}

#[test]
fn bug069_reveal_prefers_current_then_loading_then_new_tab() {
    use super::super::forwarding::reveal_tab;
    use crate::workspace::{Workspace, Workspaces};
    let folder = target().folder;
    let mut panes = Workspaces::single(make_pane(1, r"D:\other".into()));
    let second = panes.insert(make_pane(2, folder.clone()));
    panes.push_tab(Workspace::Single(second));
    assert_eq!(reveal_tab(&panes, &folder), Some(1));
    let first = panes.active_id();
    panes.get_mut(first).unwrap().navigation.loading = Some(folder.clone());
    assert_eq!(
        reveal_tab(&panes, &folder),
        Some(0),
        "prefer loading current tab"
    );
    panes.get_mut(first).unwrap().navigation.loading = None;
    panes.get_mut(second).unwrap().navigation.loading = Some(folder.clone());
    assert_eq!(
        reveal_tab(&panes, &folder),
        Some(1),
        "switch to loading tab"
    );
    panes.get_mut(second).unwrap().navigation.loading = Some(r"D:\away".into());
    assert_eq!(reveal_tab(&panes, &folder), None, "open a new tab");
}

#[test]
fn bug046_reuse_exact_folder_but_not_pending_navigation_or_special_pages() {
    use crate::workspace::{Workspace, Workspaces};
    let folder = target().folder;
    let mut panes = Workspaces::single(make_pane(1, r"D:\other".into()));
    let second = panes.insert(make_pane(2, folder.clone()));
    panes.push_tab(Workspace::Single(second));
    assert_eq!(matching_tab(&panes, &folder), Some(1));
    panes.get_mut(second).unwrap().navigation.loading = Some(r"D:\new".into());
    assert_eq!(matching_tab(&panes, &folder), None);
    let s = panes.get_mut(second).unwrap();
    s.navigation.loading = None;
    s.location = Location::Home;
    assert_eq!(matching_tab(&panes, &folder), None);
    panes.get_mut(second).unwrap().location = Location::Folder;
    panes.get_mut(second).unwrap().views.mode = oriel_core::view_mode::ViewMode::MillerColumns;
    assert_eq!(matching_tab(&panes, &folder), None);
}

#[cfg(not(feature = "release"))]
#[test]
fn bug046_real_loader_requires_scrolled_selection_and_same_pane_and_generation() {
    let dir = oriel_core::test_root::TestDir::new("s2", "046-load");
    let folder = dir.path().to_owned();
    for i in 0..40 {
        std::fs::write(folder.join(format!("文件 {i:02}.txt")), b"046").unwrap();
    }
    let target = Target::new(
        folder.clone(),
        vec![folder.join("文件 37.txt"), folder.join("文件 39.txt")],
    )
    .unwrap();
    let mut s = make_pane(3, folder.clone());
    let (tx, rx) = mpsc::channel();
    s.load.loader = oriel_fs::FolderLoader::new(move |r| {
        let _ = tx.send(r);
    })
    .unwrap();
    let ticket = s
        .load
        .loader
        .request(folder.clone(), Default::default(), true)
        .unwrap();
    let result = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(ticket.generation, result.generation);
    s.load.generation = ticket.generation;
    s.model.root = result.path;
    s.model.set_listing(result.listing.unwrap());
    s.views
        .active_mut()
        .layout(&s.model, [0., 0., 600., 180.], 96, Default::default());
    assert!(target.select(&mut s.model));
    let pending = Pending {
        pane: s.id,
        generation: ticket.generation,
        applied: true,
        retried: false,
        request: Request {
            target,
            visual_from: None,
            painted: mpsc::channel().0,
            lease: Lease {
                displayed: Arc::default(),
                live: Arc::new(AtomicBool::new(true)),
                destroyed: Arc::default(),
                epoch: 0,
                deadline: Instant::now(),
            },
        },
    };
    assert!(!pending.matches_frame(&s, s.id));
    s.views.active_mut().ensure_focus_visible(&s.model);
    assert!(pending.matches_frame(&s, s.id));
    assert!(!pending.matches_frame(&s, PaneId(4)));
    s.load.generation += 1;
    assert!(!pending.matches_frame(&s, s.id));
}

#[cfg(not(feature = "release"))]
#[test]
fn bug046_toggle_persists_without_changing_tray_preference_and_hidden_main_is_routable() {
    use super::super::registry::{CloseToTray, Kind, Registry};
    use oriel_core::settings::{Settings, SettingsStore};
    let dir = oriel_core::test_root::TestDir::new("s2", "046");
    let path = dir.path().join("settings.json");
    let mut settings = Settings::default();
    settings.set_bool("MinimizeToTray", false);
    let store = SettingsStore::new(&settings, path.clone());
    assert!(!store.explorer_takeover());
    store.set("ExplorerTakeover", true.into()).unwrap();
    assert!(store.explorer_takeover() && !store.minimize_to_tray());
    let mut reg = Registry::<()>::default();
    reg.register(1, 10, 1, true, Kind::Main);
    assert_eq!(
        reg.begin_close(1, store.explorer_takeover(), true),
        CloseToTray::Hide
    );
    assert_eq!(
        reg.targets().first().map(|t| (t.no, t.hidden)),
        Some((1, true))
    );
    store.close().unwrap();
    let (loaded, _) = Settings::load(&path).unwrap();
    let store = SettingsStore::new(&loaded, path);
    assert!(store.explorer_takeover());
    store.set("ExplorerTakeover", false.into()).unwrap();
    assert!(!store.explorer_takeover() && !store.minimize_to_tray());
    reg.set_hidden(1, false);
    assert_eq!(
        reg.begin_close(1, store.explorer_takeover(), true),
        CloseToTray::Close
    );
    store.close().unwrap();
}
