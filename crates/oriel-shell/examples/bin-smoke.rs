//! Dev-only native Recycle Bin smoke (Claude, M3.7). Creates its OWN files under
//! `D:\project\Orielfolder\oriel-tests\runs\cargo\m37-bin-smoke\<nonce>\`, sends them to the Recycle Bin, then restores /
//! permanently deletes ONLY bin items whose original folder is that exact test folder
//! and whose name carries the nonce. Never empties the bin; never touches other items.
use oriel_shell::{BinBackend, BinEvent, BinItem, BinItemId, NativeBin, RecycleService};
use std::{
    path::Path,
    sync::mpsc,
    time::{Duration, Instant},
};
use windows::core::HSTRING;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Shell::{
    FileOperation, IFileOperation, IShellItem, SHCreateItemFromParsingName, FOFX_RECYCLEONDELETE,
    FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT,
};

fn recycle(paths: &[&Path]) {
    // SAFETY: STA initialised for this call only; every path is one of ours.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED)
            .ok()
            .expect("com");
        let op: IFileOperation =
            CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER).expect("op");
        op.SetOperationFlags(
            FOF_ALLOWUNDO | FOFX_RECYCLEONDELETE | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI,
        )
        .expect("flags");
        for p in paths {
            assert!(
                p.starts_with(oriel_core::test_root::runs("m37-bin-smoke")),
                "not a test path"
            );
            let item: IShellItem =
                SHCreateItemFromParsingName(&HSTRING::from(p.as_os_str()), None).expect("item");
            op.DeleteItem(&item, None).expect("queue");
        }
        op.PerformOperations().expect("recycle");
        assert!(!op.GetAnyOperationsAborted().expect("aborted").as_bool());
        drop(op);
        CoUninitialize();
    }
}

struct Bin {
    service: RecycleService,
    rx: mpsc::Receiver<()>,
}
impl Bin {
    fn next(&self, want: impl Fn(&BinEvent) -> bool) -> BinEvent {
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            for e in self.service.take_results() {
                if want(&e) {
                    return e;
                }
            }
            assert!(Instant::now() < deadline, "timeout");
            let _ = self.rx.recv_timeout(Duration::from_millis(200));
        }
    }
    fn listing(&self) -> Vec<BinItem> {
        self.service.enumerate();
        match self.next(|e| matches!(e, BinEvent::Listing { .. })) {
            BinEvent::Listing { items, .. } => items,
            _ => unreachable!(),
        }
    }
}

/// `bin-smoke --cleanup`: permanently deletes leftovers of earlier aborted runs —
/// only bin items whose original folder is `D:\project\Orielfolder\oriel-tests\runs\cargo\m37-bin-smoke\<nonce>` and
/// whose name contains that same nonce (m37-pid-timestamp-counter).
fn cleanup() {
    let (tx, rx) = mpsc::channel();
    let bin = Bin {
        service: RecycleService::start(
            Box::new(|| NativeBin::new().map(|b| Box::new(b) as Box<dyn BinBackend>)),
            move || {
                let _ = tx.send(());
            },
        ),
        rx,
    };
    let root = oriel_core::test_root::runs("m37-bin-smoke");
    let ours: Vec<BinItem> = bin
        .listing()
        .into_iter()
        .filter(|i| {
            i.original_folder.parent() == Some(root.as_path())
                && i.original_folder
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| {
                        n.strip_prefix("m37-").is_some_and(|s| {
                            s.split('-').count() == 3
                                && s.split('-')
                                    .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
                        }) && i.name.contains(n)
                    })
        })
        .collect();
    println!(
        "cleanup: {:?}",
        ours.iter().map(|i| i.original_path()).collect::<Vec<_>>()
    );
    if !ours.is_empty() {
        bin.service
            .delete(ours.iter().map(|i| i.id.clone()).collect());
        if let BinEvent::Deleted(r) = bin.next(|e| matches!(e, BinEvent::Deleted(_))) {
            println!("{:?}", r.iter().map(|r| &r.result).collect::<Vec<_>>());
        }
    }
    assert!(bin.service.shutdown(Duration::from_secs(2)));
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--cleanup") {
        cleanup();
        return;
    }
    let dir_guard = oriel_core::test_root::TestDir::new("m37-bin-smoke", "m37");
    let dir = dir_guard.path().to_owned();
    let nonce = dir.file_name().unwrap().to_str().unwrap();
    std::fs::create_dir(dir.join(format!("f-{nonce}"))).unwrap();
    let a = dir.join(format!("a-{nonce}.txt"));
    let b = dir.join(format!("b-{nonce}.txt"));
    let f = dir.join(format!("f-{nonce}"));
    let dup = dir.join(format!("dup-{nonce}.txt"));
    std::fs::write(&a, "a").unwrap();
    std::fs::write(&b, "b").unwrap();
    std::fs::write(f.join("x.txt"), "x").unwrap();
    std::fs::write(&dup, "first").unwrap();
    recycle(&[&dup]);
    std::thread::sleep(Duration::from_millis(1200));
    std::fs::write(&dup, "second").unwrap();
    recycle(&[&a, &b, &f, &dup]);
    println!("nonce {nonce}: sent 5 items to the bin");

    let (tx, rx) = mpsc::channel();
    let bin = Bin {
        service: RecycleService::start(
            Box::new(|| NativeBin::new().map(|b| Box::new(b) as Box<dyn BinBackend>)),
            move || {
                let _ = tx.send(());
            },
        ),
        rx,
    };
    let mine = |items: &[BinItem]| -> Vec<BinItem> {
        items
            .iter()
            .filter(|i| i.original_folder == dir && i.name.contains(nonce))
            .cloned()
            .collect()
    };
    let all = bin.listing();
    let ours = mine(&all);
    println!(
        "listing: total={} ours={} (names: {:?})",
        all.len(),
        ours.len(),
        ours.iter()
            .map(|i| (i.name.as_str(), i.size, i.is_folder, i.deleted.is_some()))
            .collect::<Vec<_>>()
    );
    assert_eq!(ours.len(), 5, "expected our 5 items");
    let by = |name: &str| -> Vec<&BinItem> {
        ours.iter().filter(|i| i.name == name).collect::<Vec<_>>()
    };
    let dups = by(&format!("dup-{nonce}.txt"));
    assert_eq!(dups.len(), 2);
    assert_ne!(dups[0].id, dups[1].id, "duplicate copies keep distinct ids");
    // Listing is date-deleted desc: dups[0] is the newer ("second").
    assert!(dups[0].deleted >= dups[1].deleted);
    let newer: BinItemId = dups[0].id.clone();
    let older: BinItemId = dups[1].id.clone();
    let id_a = by(&format!("a-{nonce}.txt"))[0].id.clone();
    let id_b = by(&format!("b-{nonce}.txt"))[0].id.clone();
    let id_f = by(&format!("f-{nonce}"))[0].id.clone();

    // 1. restore a + the NEWER duplicate (exact identity).
    bin.service.restore(vec![id_a.clone(), newer.clone()]);
    let BinEvent::Restored(results) = bin.next(|e| matches!(e, BinEvent::Restored(_))) else {
        unreachable!()
    };
    println!(
        "restore a+newer: {:?}",
        results.iter().map(|r| &r.result).collect::<Vec<_>>()
    );
    assert!(results.iter().all(|r| r.result.is_ok()));
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "a");
    assert_eq!(
        std::fs::read_to_string(&dup).unwrap(),
        "second",
        "exact copy restored"
    );

    // 2. restore the OLDER duplicate: name taken -> renamed on collision, never overwritten.
    bin.service.restore(vec![older.clone()]);
    let BinEvent::Restored(results) = bin.next(|e| matches!(e, BinEvent::Restored(_))) else {
        unreachable!()
    };
    println!("restore older dup: {:?}", results[0].result);
    let renamed = results[0].result.clone().unwrap().unwrap();
    assert_ne!(renamed, dup);
    assert_eq!(std::fs::read_to_string(&renamed).unwrap(), "first");
    assert_eq!(
        std::fs::read_to_string(&dup).unwrap(),
        "second",
        "not overwritten"
    );

    // 3. permanently delete b + folder f.
    bin.service.delete(vec![id_b.clone(), id_f.clone()]);
    let BinEvent::Deleted(results) = bin.next(|e| matches!(e, BinEvent::Deleted(_))) else {
        unreachable!()
    };
    println!(
        "delete b+f: {:?}",
        results.iter().map(|r| &r.result).collect::<Vec<_>>()
    );
    let after: Vec<String> = mine(&bin.listing()).into_iter().map(|i| i.name).collect();
    println!("ours in bin after delete: {after:?}");
    assert!(results.iter().all(|r| r.result.is_ok()));
    assert!(!b.exists() && !f.exists());

    // 4. stale identities: a restored item and a deleted item.
    bin.service.restore(vec![id_a.clone(), id_b.clone()]);
    let BinEvent::Restored(results) = bin.next(|e| matches!(e, BinEvent::Restored(_))) else {
        unreachable!()
    };
    println!(
        "stale restore: {:?}",
        results.iter().map(|r| &r.result).collect::<Vec<_>>()
    );
    assert!(results.iter().all(|r| r.result.is_err()));

    let left = mine(&bin.listing());
    println!("ours left in bin: {}", left.len());
    assert!(left.is_empty());
    bin.service.totals();
    if let BinEvent::Totals(t) = bin.next(|e| matches!(e, BinEvent::Totals(_))) {
        println!("totals: {t:?}");
    }
    assert!(bin.service.shutdown(Duration::from_secs(2)));
    println!("OK");
}
