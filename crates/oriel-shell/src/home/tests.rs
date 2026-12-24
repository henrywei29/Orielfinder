use super::*;
use std::sync::mpsc;
use std::time::Instant;

fn drive(letter: char) -> DriveInfo {
    DriveInfo {
        root: format!("{letter}:\\").into(),
        letter,
        kind: DriveKind::Fixed,
        label: String::new(),
        unc: None,
        total: None,
        free: None,
    }
}
fn folder(name: &str) -> QuickFolder {
    QuickFolder {
        path: name.into(),
        name: name.into(),
    }
}

#[test]
fn usage_handles_absent_zero_full_and_rounding() {
    let mut d = drive('C');
    assert_eq!(d.usage_percent(), None);
    d.total = Some(0);
    d.free = Some(0);
    assert_eq!(d.usage_percent(), None);
    d.total = Some(3);
    d.free = Some(2);
    assert_eq!(d.usage_percent(), Some(33.3));
    d.free = Some(0);
    assert_eq!(d.usage_percent(), Some(100.0));
    d.free = Some(3);
    assert_eq!(d.usage_percent(), Some(0.0));
    d.free = Some(4);
    assert_eq!(d.usage_percent(), Some(0.0));
    d.free = None;
    assert_eq!(d.usage_percent(), None);
}
#[test]
fn letters_are_ordered_and_drive_types_are_mapped() {
    assert_eq!(letters_from_mask(0), []);
    assert_eq!(
        letters_from_mask((1 << 25) | (1 << 2) | 1 | (1 << 30)),
        ['A', 'C', 'Z']
    );
    for (raw, kind) in [
        (0, DriveKind::Other),
        (1, DriveKind::Other),
        (2, DriveKind::Removable),
        (3, DriveKind::Fixed),
        (4, DriveKind::Network),
        (5, DriveKind::CdRom),
        (6, DriveKind::Other),
    ] {
        assert_eq!(kind_from_drive_type(raw), kind);
    }
}
#[test]
fn pinned_filter_preserves_order_caps_and_falls_back() {
    let rows = vec![
        (folder("a"), Some(false)),
        (folder("b"), None),
        (folder("c"), Some(true)),
    ];
    assert_eq!(
        filter_pinned(rows)
            .iter()
            .map(|f| f.name.as_str())
            .collect::<Vec<_>>(),
        ["c"]
    );
    let rows = (0..30).map(|n| (folder(&n.to_string()), None)).collect();
    let all = filter_pinned(rows);
    assert_eq!(all.len(), 24);
    assert_eq!(all[23].name, "23");
    for quick in [Err(-1), Ok(Vec::new())] {
        let (favorites, source) = choose_favorites(quick, vec![folder("fallback")]);
        assert_eq!(source, FavoritesSource::KnownFolders);
        assert_eq!(favorites[0].name, "fallback");
    }
    let (favorites, source) = choose_favorites(Ok(vec![folder("quick")]), vec![folder("fallback")]);
    assert_eq!(source, FavoritesSource::QuickAccess);
    assert_eq!(favorites[0].name, "quick");
}

struct Fake {
    block: Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>,
    detail_block: Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>,
}
impl HomeBackend for Fake {
    fn drives(&mut self) -> Vec<DriveInfo> {
        vec![drive('C'), drive('D')]
    }
    fn detail_task(&mut self, mut d: DriveInfo) -> Box<dyn FnOnce() -> DriveInfo + Send> {
        let block = if d.letter == 'C' {
            self.detail_block.take()
        } else {
            None
        };
        Box::new(move || {
            if let Some((entered, release)) = block {
                entered.send(()).unwrap();
                release.recv().unwrap();
            }
            d.total = Some(100);
            d.free = Some(50);
            d
        })
    }
    fn quick_folders(&mut self) -> Result<Vec<(QuickFolder, Option<bool>)>, i32> {
        if let Some((entered, release)) = self.block.take() {
            entered.send(()).unwrap();
            release.recv().unwrap();
        }
        Ok(vec![(folder("quick"), Some(true))])
    }
    fn known_folders(&mut self) -> Vec<QuickFolder> {
        vec![folder("known")]
    }
}
fn service(fake: Fake) -> (HomeService, mpsc::Receiver<()>) {
    let (tx, rx) = mpsc::channel();
    (
        HomeService::with_backend(Box::new(move || Box::new(fake)), move || {
            let _ = tx.send(());
        }),
        rx,
    )
}
fn wait(s: &HomeService, rx: &mpsc::Receiver<()>, count: usize) -> Vec<HomeEvent> {
    let deadline = Instant::now() + Duration::from_secs(4);
    let mut out = Vec::new();
    loop {
        out.extend(s.take_results());
        if out.len() >= count {
            return out;
        }
        rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap();
    }
}
#[test]
fn lazy_start_and_progressive_drives_then_favorites() {
    let (s, rx) = service(Fake {
        block: None,
        detail_block: None,
    });
    assert!(!s.worker.is_started());
    let g = s.request();
    let out = wait(&s, &rx, 3);
    assert!(
        matches!(&out[0],HomeEvent::Drives{generation,drives,complete:false,cloud} if *generation==g && drives.len()==2 && drives[0].total.is_none() && cloud.is_empty())
    );
    assert!(
        matches!(&out[1],HomeEvent::Drives{drives,complete:true,..} if drives.iter().all(|d|d.total==Some(100)))
    );
    assert!(matches!(
        &out[2],
        HomeEvent::Favorites {
            source: FavoritesSource::QuickAccess,
            ..
        }
    ));
    assert!(s.shutdown(Duration::from_secs(1)));
}
#[test]
fn drives_only_publishes_both_lists_without_querying_favorites() {
    let (quick_called, quick) = mpsc::channel();
    let (release, unblocked) = mpsc::channel();
    let (wake, rx) = mpsc::channel();
    let s = HomeService::with_mode(
        Box::new(move || {
            Box::new(Fake {
                block: Some((quick_called, unblocked)),
                detail_block: None,
            })
        }),
        move || {
            let _ = wake.send(());
        },
        false,
    );
    let generation = s.request();
    let events = wait(&s, &rx, 2);
    // Allow an accidental quick_folders call to finish before shutdown.
    release.send(()).unwrap();
    assert!(s.shutdown(Duration::from_secs(1)));
    assert!(matches!(&events[..], [
        HomeEvent::Drives { generation: g, complete: false, .. },
        HomeEvent::Drives { complete: true, drives, .. },
    ] if *g == generation && drives.iter().all(|d| d.total == Some(100))));
    assert!(s.take_results().is_empty());
    assert!(quick.try_recv().is_err());
}

#[test]
fn newest_generation_drops_all_old_event_stages() {
    let (entered, ready) = mpsc::channel();
    let (release, blocked) = mpsc::channel();
    let (s, rx) = service(Fake {
        block: Some((entered, blocked)),
        detail_block: None,
    });
    s.request();
    ready.recv_timeout(Duration::from_secs(2)).unwrap();
    let newest = s.request();
    assert!(s.take_results().is_empty());
    release.send(()).unwrap();
    for event in wait(&s, &rx, 3) {
        assert_eq!(event.generation(), newest);
    }
}
#[test]
fn bounded_shutdown_with_blocked_fake() {
    let (entered, ready) = mpsc::channel();
    let (release, blocked) = mpsc::channel();
    let (s, _) = service(Fake {
        block: Some((entered, blocked)),
        detail_block: None,
    });
    s.request();
    ready.recv_timeout(Duration::from_secs(2)).unwrap();
    let start = Instant::now();
    assert!(!s.shutdown(Duration::from_millis(15)));
    assert!(start.elapsed() < Duration::from_millis(250));
    release.send(()).unwrap();
    s.request();
    assert!(s.take_results().is_empty());
}
#[test]
fn one_blocked_drive_does_not_lose_other_details() {
    let (entered, ready) = mpsc::channel();
    let (release, blocked) = mpsc::channel();
    let (s, rx) = service(Fake {
        block: None,
        detail_block: Some((entered, blocked)),
    });
    s.request();
    ready.recv_timeout(Duration::from_secs(2)).unwrap();
    let out = wait(&s, &rx, 3);
    let HomeEvent::Drives {
        drives,
        complete: true,
        ..
    } = &out[1]
    else {
        panic!("complete")
    };
    assert_eq!(drives[0].total, None);
    assert_eq!(drives[1].total, Some(100));
    release.send(()).unwrap();
    assert!(s.shutdown(Duration::from_secs(1)));
}
