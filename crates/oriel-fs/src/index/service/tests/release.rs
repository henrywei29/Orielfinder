use super::*;

struct Pair {
    _dir: oriel_core::test_root::TestDir,
    keep: PathBuf,
    away: PathBuf,
    late: PathBuf,
    config: IndexConfig,
}

impl Pair {
    fn new() -> Self {
        let dir = fixture();
        let keep = dir.path().join("keep");
        let away = dir.path().join("away");
        for root in [&keep, &away] {
            fs::create_dir(root).unwrap();
            fs::write(root.join("needle.txt"), []).unwrap();
        }
        let config = IndexConfig {
            roots: Some(vec![keep.clone(), away.clone()]),
            file: dir.path().join("main.bin"),
            excluded: vec![keep.join("ignored")],
            ..Default::default()
        };
        Self {
            late: dir.path().join("late.bin"),
            _dir: dir,
            keep,
            away,
            config,
        }
    }

    fn start(&self) -> IndexService {
        let service = IndexService::start(self.config.clone(), |_| {}).unwrap();
        wait_until("ready", || {
            service.state().ready && !service.state().scanning
        });
        service
    }

    fn saved(&self, path: &Path, only: &Path) {
        let tree = disk::load(path, &CancellationToken::default()).1.unwrap();
        assert_eq!(tree.roots.len(), 1);
        assert_eq!(tree.roots[0].path, only);
        assert!(finds(&tree, only, "needle.txt"));
        let excluded: Vec<_> = self.config.excluded.iter().map(|p| key(p)).collect();
        assert_eq!(tree.excluded, excluded);
    }

    fn request(&self, service: &IndexService) -> mpsc::Receiver<()> {
        let (done, released) = mpsc::channel();
        assert!(service.release_drive(DriveRelease {
            root: self.away.clone(),
            file: self.late.clone(),
            done: Box::new(move || {
                let _ = done.send(());
            }),
        }));
        released
    }

    fn detach(&self, service: &IndexService) {
        self.request(service).recv_timeout(HANG).unwrap();
        assert!(!service.shared.meta.read().unwrap().may_cover(&self.away));
        assert_eq!(service.state().roots, 1);
    }
}

#[test]
fn saved_superset_shrinks_without_a_scan() {
    let mut pair = Pair::new();
    pair.start().release();
    pair.config.roots = Some(vec![pair.keep.clone()]);
    let service = pair.start();
    assert!(service.state().last_scan.is_none());
    assert!(service.is_root_covered(&pair.keep));
    assert!(!service.is_root_covered(&pair.away));
    wait_until("updated main", || service.state().saves == 1);
    pair.saved(&pair.config.file, &pair.keep);
}

#[test]
fn missing_saved_root_requires_a_scan() {
    let mut pair = Pair::new();
    let both = pair.config.roots.replace(vec![pair.keep.clone()]);
    pair.start().release();
    pair.config.roots = both;
    let service = pair.start();
    assert!(service.state().last_scan.is_some());
    assert!(service.is_root_covered(&pair.away));
}

#[test]
fn changed_exclusions_require_a_scan() {
    let mut pair = Pair::new();
    pair.start().release();
    pair.config.excluded.clear();
    assert!(pair.start().state().last_scan.is_some());
}

#[test]
fn dormant_release_saves_only_the_two_parts_without_scanning() {
    let pair = Pair::new();
    pair.start().release();
    let service = pair.start();
    assert!(service.shared.snapshot.read().unwrap().is_none());
    pair.detach(&service);
    assert!(service.state().last_scan.is_none());
    assert!(service.shared.snapshot.read().unwrap().is_none());
    pair.saved(&pair.late, &pair.away);
    pair.saved(&pair.config.file, &pair.keep);
    assert!(service.is_root_covered(&pair.keep));
    assert!(!service.is_root_covered(&pair.away));
}

#[test]
fn overflow_release_preserves_marker_and_cooldown_until_rebuild() {
    let pair = Pair::new();
    let service = pair.start();
    let before = service.state();
    service.shared.pending.overflow();
    await_marker(&pair.config.file);
    pair.detach(&service);
    assert!(service.shared.pending.has_overflowed());
    assert!(disk::load_dirty(&pair.config.file, MAX_PENDING_DIRTY).1);
    assert_eq!(before.last_scan, service.state().last_scan);
    assert_eq!(before.saves, service.state().saves);
    assert!(!pair.late.exists());
    assert!(service.snapshot().is_none());
    service.rebuild();
    wait_until("rebuilt", || service.state().saves > before.saves);
    pair.saved(&pair.config.file, &pair.keep);
    assert!(!service.is_root_covered(&pair.away));
}

#[test]
fn queued_release_waits_for_scan_and_saves_late_before_main() {
    let mut pair = Pair::new();
    let (started, wait) = mpsc::channel();
    let (go, paused) = mpsc::channel();
    let paused = Mutex::new(paused);
    pair.config.protect_read = Some(Arc::new(move |_| {
        started.send(()).unwrap();
        paused.lock().unwrap().recv_timeout(HANG).unwrap();
        Some(Box::new(()))
    }));
    let late = pair.late.clone();
    let (send, saved) = mpsc::channel();
    let service = IndexService::start(pair.config.clone(), move |event| {
        if matches!(event, IndexEvent::Save { .. }) {
            send.send(late.is_file()).unwrap();
        }
    })
    .unwrap();
    wait.recv_timeout(HANG).unwrap();
    let done = pair.request(&service);
    assert_eq!(done.try_recv(), Err(mpsc::TryRecvError::Empty));
    go.send(()).unwrap();
    done.recv_timeout(HANG).unwrap();
    assert!(!saved.recv_timeout(HANG).unwrap());
    assert!(saved.recv_timeout(HANG).unwrap());
    pair.saved(&pair.config.file, &pair.keep);
    pair.saved(&pair.late, &pair.away);
    assert!(!service.is_root_covered(&pair.away));
}

#[test]
fn failed_late_write_still_releases() {
    let mut pair = Pair::new();
    pair.late = pair.keep.join("needle.txt/late.bin");
    let service = pair.start();
    pair.detach(&service);
    assert!(!service.is_root_covered(&pair.away));
    assert!(!pair.late.exists());
    pair.saved(&pair.config.file, &pair.keep);
}

#[test]
fn only_the_released_watcher_stops() {
    let pair = Pair::new();
    let service = pair.start();
    let pending = &service.shared.pending;
    let before = Arc::strong_count(pending);
    pair.detach(&service);
    let moved = pair.away.with_file_name("moved");
    wait_until("watcher closed", || fs::rename(&pair.away, &moved).is_ok());
    fs::write(pair.keep.join("follow.txt"), []).unwrap();
    snapshot_when(&service, "remaining watcher", |s| {
        finds(s, &pair.keep, "follow.txt")
    });
    assert_eq!(Arc::strong_count(pending), before - 1);
}

#[test]
fn compacted_roots_preserve_attributes_ids_and_children_in_any_position() {
    let mut tree = IndexSnapshot::default();
    let mut paths = Vec::new();
    for n in 0..3 {
        let path = PathBuf::from(format!("disk{n}"));
        paths.push(path.clone());
        let entry = tree.push(ROOT, "", DIR, 0, 0);
        tree.roots.push(Root {
            entry,
            path,
            ..Default::default()
        });
    }
    for n in 0..3 {
        let folder = tree.push(n, "child", DIR, 0, 0);
        let file = tree.push(folder, "f", ARCHIVE, 100 + n as u64, 200 + n as u64);
        tree.extra_attrs.insert(file, 1);
        tree.set_id(
            FileId {
                volume: 1,
                id: [n as u8; 16],
            },
            file,
        );
    }
    tree.reindex();
    for (i, root) in paths.iter().enumerate() {
        let part = tree.select_roots(|p| p == root);
        assert_eq!(part.roots.len(), 1);
        assert_eq!(part.roots[0].path, *root);
        assert_eq!(part.lookup_dir(&root.join("child")), Some(1));
        assert_eq!(part.dir_count, 2);
        assert_eq!(part.parent, [ROOT, 0, 1]);
        assert_eq!(part.flags, [DIR, DIR, ARCHIVE]);
        assert_eq!(part.extra_attrs, HashMap::from([(2, 1)]));
        assert_eq!(part.size[2], 100 + i as u64);
        assert_eq!(part.modified_ticks[2], 200 + i as u64);
        assert_eq!(part.ids.len(), 1);
        assert_eq!(part.ids[0].0.id, [i as u8; 16]);
        assert_eq!(part.ids[0].1, 2);
    }
}
