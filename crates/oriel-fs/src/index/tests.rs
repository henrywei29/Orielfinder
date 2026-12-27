use super::*;
use crate::CancellationToken;
use std::{
    fs,
    sync::{mpsc, Arc},
    time::{Duration, Instant},
};
pub(super) fn fixture() -> oriel_core::test_root::TestDir {
    oriel_core::test_root::TestDir::new("m79-it", "index")
}
fn sample(base: &Path) -> IndexSnapshot {
    let mut s = IndexSnapshot::default();
    let root = s.push(ROOT, "", DIR, 0, 0);
    s.roots.push(Root {
        path: base.into(),
        entry: root,
        ..Default::default()
    });
    let d = s.push(root, "dir", DIR, 0, 0);
    s.push(d, "one.txt", 0, 10, 100);
    s.push(root, "one.txt", 0, 20, 200);
    s.set_id(
        FileId {
            volume: 123,
            id: [1; 16],
        },
        d,
    );
    s.reindex();
    s
}
#[test]
fn fingerprint_distinguishes_changes_to_a_single_file() {
    let original = sample(Path::new(r"D:\tree"));
    let mut changed = original.clone();
    changed.size[2] += 1;
    assert!(!original.has_same_files(&changed));
    let mut changed = original.clone();
    changed.modified_ticks[2] += 1;
    assert!(!original.has_same_files(&changed));
    let mut changed = original.clone();
    changed.name[2] = changed.strings.push("two.txt");
    assert!(!original.has_same_files(&changed));
    let mut changed = original.clone();
    changed.parent.swap(2, 3);
    assert!(!original.has_same_files(&changed));
}

#[test]
fn lazy_tombstone_dedup_and_compaction() {
    let p = Path::new(r"D:\tree");
    let mut s = sample(p);
    assert_eq!(s.strings.len(), 3);
    assert_eq!(s.query_subtree(p, true, 10).len(), 3);
    s.flags[1] |= DEAD;
    assert_eq!(s.flags[2] & DEAD, 0);
    assert_eq!(s.query_subtree(p, true, 10).len(), 1);
    s.reindex();
    s.compact(s.alive());
    assert_eq!(s.parent.len(), 2);
    assert_eq!(s.ids.len(), 0);
    assert_eq!(s.query_subtree(p, true, 10)[0].size, 20);
}
#[test]
fn save_load_and_corruption() {
    let p_guard = fixture();
    let p = p_guard.path().to_owned();
    let path = p.join("index.bin");
    let s = sample(&p);
    let stop = CancellationToken::default();
    assert_eq!(disk::load(&path, &stop).0, LoadStatus::Missing);
    disk::save(&path, &s, &stop).unwrap();
    let loaded = disk::load(&path, &stop).1.unwrap();
    assert_eq!(loaded.ids, s.ids);
    assert_eq!(loaded.modified_ticks, s.modified_ticks);
    assert_eq!(loaded.query_subtree(&p, true, 9).len(), 3);
    let bytes = fs::read(&path).unwrap();
    let mut invalid = s.clone();
    invalid.parent[1] = 99;
    disk::save(&path, &invalid, &stop).unwrap();
    assert_eq!(disk::load(&path, &stop).0, LoadStatus::Corrupt);
    for i in [0, 4, 8, bytes.len() - 1] {
        let mut b = bytes.clone();
        b[i] ^= 1;
        fs::write(&path, b).unwrap();
        assert_eq!(disk::load(&path, &stop).0, LoadStatus::Corrupt);
    }
    for n in [0, 3, 15, bytes.len() - 1] {
        fs::write(&path, &bytes[..n]).unwrap();
        assert_eq!(disk::load(&path, &stop).0, LoadStatus::Corrupt);
    }
}
#[test]
fn streamed_orix_save_matches_decode_and_checksum() {
    let p_guard = fixture();
    let p = p_guard.path().to_owned();
    let file = p.join("index.bin");
    let mut s = sample(&p);
    s.excluded.push(p.join("skip"));
    s.extra_attrs.insert(2, 1);
    s.roots[0].next = 1234;
    for i in 0..12_000 {
        s.push(0, "文件.txt", ARCHIVE, i, i + 1);
    }
    let stop = CancellationToken::default();
    let written = disk::save(&file, &s, &stop).unwrap();
    let bytes = fs::read(&file).unwrap();
    assert_eq!(written, bytes.len());
    assert_eq!(&bytes[..8], b"ORIX\x02\0\0\0");
    let hash = bytes[16..].iter().fold(0xcbf29ce484222325u64, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x100000001b3)
    });
    assert_eq!(bytes[8..16], hash.to_le_bytes());
    let (peek_status, header, peek_bytes) = disk::peek_header(&file);
    assert_eq!(peek_status, LoadStatus::Ok);
    assert_eq!(peek_bytes, written);
    let header = header.unwrap();
    assert_eq!(header.roots, vec![p.clone()]);
    assert_eq!(header.excluded, s.excluded);
    let stats = header.stats.unwrap();
    assert_eq!(stats.entries, s.live_count());
    assert_eq!(stats.dirs, s.dir_count);
    assert_eq!(stats.distinct, s.strings.len());
    let loaded = disk::load(&file, &stop).1.unwrap();
    assert_eq!(loaded.roots[0].next, 1234);
    assert_eq!(loaded.excluded, s.excluded);
    assert_eq!(loaded.strings, s.strings);
    assert_eq!(loaded.parent, s.parent);
    assert_eq!(loaded.name, s.name);
    assert_eq!(loaded.flags, s.flags);
    assert_eq!(loaded.size, s.size);
    assert_eq!(loaded.modified_ticks, s.modified_ticks);
    assert_eq!(loaded.ids, s.ids);
    assert_eq!(loaded.extra_attrs, s.extra_attrs);
}

#[test]
fn legacy_orix_v1_file_peeks_and_decodes_cleanly() {
    let p_guard = fixture();
    let p = p_guard.path().to_owned();
    let file = p.join("legacy-v1.bin");
    let s = sample(&p);
    let written = disk::save_v1_for_test(&file, &s).unwrap();
    let (peek_status, header, peek_bytes) = disk::peek_header(&file);
    assert_eq!(peek_status, LoadStatus::Ok);
    assert_eq!(peek_bytes, written);
    let header = header.unwrap();
    assert_eq!(header.roots, vec![p.clone()]);
    assert!(header.stats.is_none());
    let (status, loaded, _) = disk::load(&file, &CancellationToken::default());
    assert_eq!(status, LoadStatus::Ok);
    let loaded = loaded.unwrap();
    assert_eq!(loaded.strings, s.strings);
    assert_eq!(loaded.ids, s.ids);
    assert_eq!(loaded.query_subtree(&p, true, 10).len(), 3);
}

#[test]
fn unchanged_startup_does_not_rewrite_index() {
    // No volumes means a deterministic empty catch-up even without USN access.
    let dir = fixture();
    let file = dir.path().join("index.bin");
    disk::save(
        &file,
        &IndexSnapshot::default(),
        &CancellationToken::default(),
    )
    .unwrap();
    let before = fs::metadata(&file).unwrap().modified().unwrap();
    let service = IndexService::start(
        IndexConfig {
            roots: Some(vec![]),
            excluded: vec![],
            file: file.clone(),
            ..Default::default()
        },
        |_| {},
    )
    .unwrap();
    ready(&service);
    assert!(service.snapshot().is_some());
    assert_eq!(service.state().saves, 0);
    assert_eq!(fs::metadata(&file).unwrap().modified().unwrap(), before);
}

#[test]
fn skips_and_reparse() {
    let p = Path::new(r"D:\tree");
    let e = [key(&p.join("user-skip"))];
    for skip in [
        "AppData",
        "node_modules",
        ".git",
        "code cache",
        "gpuCACHE",
        "Temp",
        ".cache",
        "InetCache",
        "Windows/WinSxS",
        "user-skip",
    ] {
        assert!(skipped(&p.join(skip).join("child"), &e));
    }
    assert!(!skipped(&p.join("user-skip-other"), &e));
    let mut s = sample(p);
    s.flags[1] |= NOT_ENTERED;
    s.reindex();
    assert!(!s.is_root_covered(&p.join("dir")));
    assert_eq!(s.query_subtree(p, true, 9).len(), 2);
}
fn start(root: &Path, file: &Path) -> (IndexService, mpsc::Receiver<IndexEvent>) {
    let (tx, rx) = mpsc::channel();
    let service = IndexService::start(
        IndexConfig {
            roots: Some(vec![root.into()]),
            excluded: vec![],
            file: file.into(),
            ..Default::default()
        },
        move |e| {
            let _ = tx.send(e);
        },
    )
    .unwrap();
    (service, rx)
}
fn ready(s: &IndexService) {
    let until = Instant::now() + Duration::from_secs(15);
    while !s.state().ready {
        assert!(Instant::now() < until, "index readiness timed out");
        std::thread::sleep(Duration::from_millis(10));
    }
}
#[test]
fn recursive_watch_publishes_nested_updates_and_stops_promptly() {
    let p_guard = fixture();
    let p = p_guard.path().to_owned();
    let root = p.join("tree");
    let nested = root.join("nested");
    fs::create_dir_all(&nested).unwrap();
    let outside = p.join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("never-follow.txt"), b"x").unwrap();
    assert!(std::process::Command::new("cmd")
        .args(["/d", "/c", "mklink", "/J"])
        .arg(root.join("junction"))
        .arg(&outside)
        .output()
        .unwrap()
        .status
        .success());
    let (s, _) = start(&root, &p.join("index.bin"));
    ready(&s);
    assert!(!s
        .snapshot()
        .unwrap()
        .query_subtree(&root, true, 100)
        .iter()
        .any(|row| row.name.as_str() == "never-follow.txt"));
    fs::write(nested.join("live.txt"), b"live").unwrap();
    let until = Instant::now() + Duration::from_secs(10);
    while !s.snapshot().is_some_and(|s| {
        s.query_subtree(&nested, true, 10)
            .iter()
            .any(|r| r.name.as_str() == "live.txt")
    }) {
        assert!(Instant::now() < until, "recursive notification timed out");
        std::thread::sleep(Duration::from_millis(20));
    }
    let t = Instant::now();
    s.shutdown();
    assert!(t.elapsed() < Duration::from_millis(50));
}
#[test]
#[ignore = "requires unprivileged access to the NTFS change journal on the fixture volume"]
fn real_ntfs_offline_catchup() {
    let p_guard = fixture();
    let p = p_guard.path().to_owned();
    let root = p.join("tree");
    let file = p.join("name-index.bin");
    fs::create_dir_all(root.join("old")).unwrap();
    fs::write(root.join("old/stays.txt"), b"data").unwrap();
    fs::write(root.join("gone.txt"), b"gone").unwrap();
    fs::write(root.join("old.txt"), b"move").unwrap();
    let (s, events) = start(&root, &file);
    ready(&s);
    s.shutdown();
    while events.recv_timeout(Duration::from_secs(5)).is_ok() {}
    fs::rename(root.join("old"), root.join("renamed")).unwrap();
    fs::rename(root.join("old.txt"), root.join("new.txt")).unwrap();
    fs::remove_file(root.join("gone.txt")).unwrap();
    fs::write(root.join("added.txt"), b"new").unwrap();
    let (s, events) = start(&root, &file);
    ready(&s);
    let snap = s.snapshot().unwrap();
    let events: Vec<_> = events.try_iter().collect();
    assert!(
        events.iter().any(|e| matches!(
            e,
            IndexEvent::Usn {
                fallback: false,
                ..
            }
        )),
        "{events:?}"
    );
    assert!(!events.iter().any(|e| matches!(e, IndexEvent::Scan { .. })));
    let rows = snap.query_subtree(&root, true, 100);
    let names: Vec<_> = rows.iter().map(|r| r.name.as_str()).collect();
    for n in ["renamed", "stays.txt", "added.txt", "new.txt"] {
        assert!(names.contains(&n));
    }
    for n in ["old", "old.txt", "gone.txt"] {
        assert!(!names.contains(&n));
    }
    assert_eq!(
        snap.query_subtree(&root.join("renamed"), true, 100).len(),
        1
    );
    s.shutdown();
}
#[test]
fn hdd_busy_wait_is_cancellable_and_ssd_never_checks_input() {
    let token = CancellationToken::default();
    assert!(service::wait_idle(
        false,
        &(Arc::new(|| -> bool { panic!() }) as service::IdleCheck),
        &token
    ));
    let cancel = token.clone();
    assert!(!service::wait_idle(
        true,
        &(Arc::new(move || {
            cancel.cancel();
            false
        }) as service::IdleCheck),
        &token
    ));
}

fn collect_everything(s: &IndexSnapshot, show_hidden: bool) -> Vec<WalkEntry> {
    let mut cursor = s.everything(show_hidden);
    let mut rows = Vec::new();
    while let Some(batch) = cursor.next_batch(s) {
        rows.extend(batch);
    }
    rows
}

fn build_corpus(rows: Vec<WalkEntry>) -> oriel_search::Corpus {
    let mut corpus = oriel_search::Corpus::default();
    let entries: Vec<_> = rows
        .into_iter()
        .enumerate()
        .map(|(index, row)| {
            assert_eq!(row.id, index);
            if let Some(parent) = row.parent {
                assert!(
                    parent < row.id,
                    "parent {parent} must precede child {}",
                    row.id
                );
            }
            let mut entry = oriel_search::AppendEntry::new(
                row.name,
                row.parent.map(|p| oriel_search::EntryId(p as u32)),
            );
            entry.flags = oriel_search::EntryFlags(
                (if row.attributes & 16 != 0 { 1 } else { 0 })
                    | (if row.attributes & 2 != 0 { 2 } else { 0 }),
            );
            entry.size = row.size;
            entry.modified = row.modified;
            entry
        })
        .collect();
    corpus.append_batch(entries).unwrap();
    corpus
}

#[test]
fn unc_everything_round_trips_without_becoming_a_drive() {
    let mut s = IndexSnapshot {
        network: true,
        ..Default::default()
    };
    let root = s.push(ROOT, "", DIR, 0, 0);
    s.roots.push(Root {
        path: r"\\localhost\D$\工作".into(),
        entry: root,
        ..Default::default()
    });
    s.push(root, "report.txt", 0, 12, 0);
    s.reindex();
    let corpus = build_corpus(collect_everything(&s, false));
    let path = r"\\localhost\D$\工作\report.txt";
    assert_eq!(corpus.len(), 3);
    assert_eq!(corpus.entry_path(oriel_search::EntryId(2), '\\'), path);
    assert_eq!(corpus.find_relative(path), Some(oriel_search::EntryId(2)));
    assert!(s.indexed_drives().is_empty());

    // It has to know that also after it has been put together anew.
    s.compact(s.alive());
    assert!(s.is_network());
}

#[test]
fn everything_combines_drive_verbatim_deep_shared_and_nested_roots_into_corpus() {
    let mut s = IndexSnapshot::default();

    // 1. Drive root marked HIDDEN itself: its own hidden bit must not hide visible descendants.
    let c_root = s.push(ROOT, "", DIR | HIDDEN, 999, 999);
    s.roots.push(Root {
        path: PathBuf::from(r"C:\"),
        entry: c_root,
        ..Default::default()
    });
    let win = s.push(c_root, "Windows", DIR, 0, 100);
    s.push(win, "notepad.exe", ARCHIVE, 2048, 200);
    s.push(c_root, "pagefile.sys", HIDDEN, 4096, 300);
    let hidden_dir = s.push(c_root, "ProgramData", DIR | HIDDEN, 0, 300);
    s.push(hidden_dir, "config.ini", 0, 64, 300);
    let unreadable = s.push(
        c_root,
        "System Volume Information",
        DIR | UNREADABLE,
        0,
        300,
    );
    s.push(unreadable, "secret.dat", 0, 128, 300);
    let junction = s.push(c_root, "Documents and Settings", DIR | NOT_ENTERED, 0, 300);
    s.push(junction, "never.txt", 0, 32, 300);
    let part_name = format!("video.mp4{}0123456789abcdef", crate::remote::PART_MARKER);
    s.push(win, &part_name, 0, 512, 300);

    // 2. Deep root.
    let deep_root = s.push(ROOT, "", DIR, 0, 0);
    s.roots.push(Root {
        path: PathBuf::from(r"E:\Projects\Oriel\Docs"),
        entry: deep_root,
        ..Default::default()
    });
    s.push(deep_root, "design.md", 0, 512, 400);

    // 3. Two roots sharing ancestors with different casing (`D:\Work\Alpha` and `d:\work\Beta`).
    let shared_a = s.push(ROOT, "", DIR, 0, 0);
    s.roots.push(Root {
        path: PathBuf::from(r"D:\Work\Alpha"),
        entry: shared_a,
        ..Default::default()
    });
    s.push(shared_a, "a.rs", 0, 100, 500);

    let shared_b = s.push(ROOT, "", DIR, 0, 0);
    s.roots.push(Root {
        path: PathBuf::from(r"d:\work\Beta"),
        entry: shared_b,
        ..Default::default()
    });
    s.push(shared_b, "b.rs", 0, 200, 600);

    // 4. Nested roots (`D:\Work\Nested\Inner` listed BEFORE `D:\Work\Nested`) must not duplicate `Inner`.
    let inner_root = s.push(ROOT, "", DIR, 0, 0);
    s.roots.push(Root {
        path: PathBuf::from(r"D:\Work\Nested\Inner"),
        entry: inner_root,
        ..Default::default()
    });
    s.push(inner_root, "once.txt", 0, 77, 700);

    let outer_root = s.push(ROOT, "", DIR, 0, 0);
    s.roots.push(Root {
        path: PathBuf::from(r"D:\Work\Nested"),
        entry: outer_root,
        ..Default::default()
    });
    s.push(outer_root, "outer.txt", 0, 88, 700);
    let outer_inner_dir = s.push(outer_root, "Inner", DIR, 0, 700);
    s.push(outer_inner_dir, "once.txt", 0, 77, 700);

    // 5. Verbatim disk prefix (`\\?\F:\...`) normalizes to `F:` and deduplicates shared drive root.
    let verbatim_root = s.push(ROOT, "", DIR, 0, 0);
    s.roots.push(Root {
        path: PathBuf::from(r"\\?\F:\Vault\Notes"),
        entry: verbatim_root,
        ..Default::default()
    });
    s.push(verbatim_root, "todo.txt", 0, 64, 800);
    s.reindex();

    let visible_rows = collect_everything(&s, false);
    // Synthetic root ancestor rows must be directories with zero size and unknown modified time.
    let c_row = visible_rows
        .iter()
        .find(|r| r.name.as_str() == "C:")
        .unwrap();
    assert_eq!(c_row.parent, None);
    assert_eq!(c_row.size, 0);
    assert_eq!(c_row.modified, None);
    assert_eq!(c_row.attributes, 16);

    let f_roots: Vec<_> = visible_rows
        .iter()
        .filter(|r| r.parent.is_none() && r.name.as_str().eq_ignore_ascii_case("F:"))
        .collect();
    assert_eq!(f_roots.len(), 1);
    assert_eq!(f_roots[0].name.as_str(), "F:");

    let d_roots: Vec<_> = visible_rows
        .iter()
        .filter(|r| r.parent.is_none() && r.name.as_str().eq_ignore_ascii_case("D:"))
        .collect();
    assert_eq!(d_roots.len(), 1);

    let corpus = build_corpus(visible_rows);
    let paths: Vec<String> = (0..corpus.len())
        .map(|i| corpus.entry_path(oriel_search::EntryId(i as u32), '\\'))
        .collect();

    let work_count = paths
        .iter()
        .filter(|p| p.eq_ignore_ascii_case(r"D:\Work"))
        .count();
    assert_eq!(
        work_count, 1,
        "shared ancestor D:\\Work duplicated: {paths:?}"
    );

    let once_count = paths
        .iter()
        .filter(|p| p.eq_ignore_ascii_case(r"D:\Work\Nested\Inner\once.txt"))
        .count();
    assert_eq!(once_count, 1, "nested root content duplicated: {paths:?}");

    for expected in [
        r"C:\Windows\notepad.exe",
        r"C:\System Volume Information",
        r"C:\Documents and Settings",
        r"E:\Projects\Oriel\Docs\design.md",
        r"D:\Work\Alpha\a.rs",
        r"D:\Work\Beta\b.rs",
        r"D:\Work\Nested\outer.txt",
        r"D:\Work\Nested\Inner\once.txt",
        r"F:\Vault\Notes\todo.txt",
    ] {
        assert!(
            paths.contains(&expected.to_owned()),
            "missing {expected} in {paths:?}"
        );
    }

    for excluded in [
        r"C:\pagefile.sys",
        r"C:\ProgramData",
        r"C:\ProgramData\config.ini",
        r"C:\System Volume Information\secret.dat",
        r"C:\Documents and Settings\never.txt",
    ] {
        assert!(
            !paths.contains(&excluded.to_owned()),
            "unexpected {excluded} in {paths:?}"
        );
    }
    assert!(!paths.iter().any(|p| p.contains(crate::remote::PART_MARKER)));

    // `Corpus::find_relative` resolves full absolute paths for both drive roots and deep roots.
    for resolvable in [
        r"C:\Windows\notepad.exe",
        r"c:\windows\NOTEPAD.EXE",
        r"E:\Projects\Oriel\Docs\design.md",
        r"D:\Work\Alpha\a.rs",
        r"d:\work\beta\b.rs",
        r"D:\Work\Nested\Inner\once.txt",
    ] {
        let id = corpus
            .find_relative(resolvable)
            .unwrap_or_else(|| panic!("find_relative failed for {resolvable}"));
        assert!(
            corpus.entry_path(id, '\\').eq_ignore_ascii_case(resolvable),
            "{resolvable}"
        );
    }

    // Enabling `show_hidden` reveals hidden files and directories while still skipping unreadable/reparse/part.
    let hidden_corpus = build_corpus(collect_everything(&s, true));
    assert!(hidden_corpus.find_relative(r"C:\pagefile.sys").is_some());
    assert!(hidden_corpus
        .find_relative(r"C:\ProgramData\config.ini")
        .is_some());
    assert!(hidden_corpus
        .find_relative(r"C:\System Volume Information\secret.dat")
        .is_none());
    assert!(hidden_corpus
        .find_relative(r"C:\Documents and Settings\never.txt")
        .is_none());
}

#[test]
fn everything_has_no_entry_cap_across_multiple_batches_and_handles_empty_roots() {
    let empty = IndexSnapshot::default();
    assert!(empty.everything(true).next_batch(&empty).is_none());

    let mut only_root = IndexSnapshot::default();
    let r = only_root.push(ROOT, "", DIR, 0, 0);
    only_root.roots.push(Root {
        path: PathBuf::from(r"D:\EmptyRoot"),
        entry: r,
        ..Default::default()
    });
    let corpus = build_corpus(collect_everything(&only_root, false));
    assert_eq!(corpus.len(), 2);
    assert!(corpus.find_relative(r"D:\EmptyRoot").is_some());

    let mut large = IndexSnapshot::default();
    let root = large.push(ROOT, "", DIR, 0, 0);
    large.roots.push(Root {
        path: PathBuf::from(r"D:\Large"),
        entry: root,
        ..Default::default()
    });
    for i in 0..2500 {
        large.push(root, &format!("file-{i}.txt"), 0, i, 100);
    }
    let rows = collect_everything(&large, false);
    assert_eq!(rows.len(), 2 + 2500);
    let corpus = build_corpus(rows);
    assert!(corpus.find_relative(r"D:\Large\file-0.txt").is_some());
    assert!(corpus.find_relative(r"D:\Large\file-2499.txt").is_some());
}

#[test]
fn everything_marks_drives_and_unindexed_ancestors_as_path_only_and_lists_indexed_drives() {
    let mut s = IndexSnapshot::default();
    let c_root = s.push(ROOT, "", DIR, 0, 0);
    s.roots.push(Root {
        path: PathBuf::from(r"C:\"),
        entry: c_root,
        ..Default::default()
    });
    s.push(c_root, "Users", DIR, 0, 100);

    let deep_a = s.push(ROOT, "", DIR, 0, 0);
    s.roots.push(Root {
        path: PathBuf::from(r"D:\work\a"),
        entry: deep_a,
        ..Default::default()
    });
    s.push(deep_a, "note.txt", 0, 12, 200);

    let deep_b = s.push(ROOT, "", DIR, 0, 0);
    s.roots.push(Root {
        path: PathBuf::from(r"d:\work\b"),
        entry: deep_b,
        ..Default::default()
    });
    s.reindex();

    assert_eq!(
        s.indexed_drives(),
        vec![PathBuf::from(r"C:\"), PathBuf::from(r"D:\")]
    );

    let mut cursor = s.everything(false);
    let mut rows = Vec::new();
    while let Some(batch) = cursor.next_batch(&s) {
        rows.extend(batch);
    }
    let by_name = |want: &str| rows.iter().find(|r| r.name.as_str() == want).unwrap().id;
    assert!(cursor.is_path_only(by_name("C:")));
    assert!(cursor.is_path_only(by_name("D:")));
    assert!(cursor.is_path_only(by_name("work")));
    assert!(!cursor.is_path_only(by_name("a")));
    assert!(!cursor.is_path_only(by_name("b")));
    assert!(!cursor.is_path_only(by_name("Users")));
    assert!(!cursor.is_path_only(by_name("note.txt")));
}
