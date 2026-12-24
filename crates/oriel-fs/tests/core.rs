use std::path::{Path, PathBuf};
use std::sync::Arc;

use oriel_fs::*;

fn entry(name: &str, attributes: u32, size: u64, modified: u64) -> Entry {
    Entry::new(name.encode_utf16().collect(), attributes, size, modified).unwrap()
}

fn listing() -> Arc<FolderListing> {
    Arc::new(FolderListing {
        entries: vec![entry("file2.txt", 0, 2, 10)],
        directory_mtime: 42,
        timings: Timings::default(),
    })
}

#[test]
fn natural_keys_agree_with_logical_comparison() {
    use windows::core::PCWSTR;
    use windows::Win32::UI::Shell::StrCmpLogicalW;
    let corpus = [
        "a",
        "A",
        "a1",
        "a2",
        "a10",
        "a20",
        "a01",
        "a001",
        "a02",
        "a1.2",
        "a1.10",
        "a1-2",
        "a1_2",
        "b",
        "file1.txt",
        "file2.txt",
        "file10.txt",
        "中文1",
        "中文2",
        "中文10",
        "文件",
        "资料",
        "a-b",
        "a_b",
        "a.b",
        "!file",
        "(file)",
        "[file]",
        "file 2",
        "file 10",
        "é",
        "z",
    ];
    for a in corpus {
        for b in corpus {
            let aw: Vec<u16> = a.encode_utf16().chain(Some(0)).collect();
            let bw: Vec<u16> = b.encode_utf16().chain(Some(0)).collect();
            // SAFETY: both strings are live and NUL-terminated; this test-only API retains neither.
            let logical = unsafe { StrCmpLogicalW(PCWSTR(aw.as_ptr()), PCWSTR(bw.as_ptr())) };
            assert_eq!(
                natural_sort_key(&aw[..aw.len() - 1])
                    .unwrap()
                    .cmp(&natural_sort_key(&bw[..bw.len() - 1]).unwrap()),
                logical.cmp(&0),
                "{a:?} vs {b:?}"
            );
        }
    }
}

#[test]
fn sort_columns_keep_folders_first_and_name_ties_stable() {
    let original = vec![
        entry("z.txt", 0, 9, 2),
        entry("b.rs", 0, 3, 1),
        entry("a.rs", 0, 3, 1),
        entry("folder", 0x10, 0, 0),
    ];
    for column in [
        SortColumn::Name,
        SortColumn::Modified,
        SortColumn::Type,
        SortColumn::Size,
    ] {
        for direction in [SortDirection::Ascending, SortDirection::Descending] {
            let mut entries = original.clone();
            sort_entries(&mut entries, SortOrder { column, direction }).unwrap();
            assert!(entries[0].is_dir());
            if column == SortColumn::Size
                || column == SortColumn::Modified
                || column == SortColumn::Type
            {
                let a = entries
                    .iter()
                    .position(|e| e.name_string() == "a.rs")
                    .unwrap();
                let b = entries
                    .iter()
                    .position(|e| e.name_string() == "b.rs")
                    .unwrap();
                assert!(a < b);
            }
        }
    }
    let mut entries = original;
    sort_entries_by_type(&mut entries, SortDirection::Ascending, |e| {
        if e.name_string().ends_with(".txt") {
            "AAA".to_owned()
        } else {
            "ZZZ".to_owned()
        }
    })
    .unwrap();
    assert_eq!(entries[1].name_string(), "z.txt");
}

#[test]
fn visibility_and_display_name_use_only_the_requested_settings() {
    assert!(should_hide(0x2, false));
    assert!(should_hide(0x6, false));
    assert!(!should_hide(0x4, false));
    assert!(!should_hide(0x6, true));
    let file = entry("中文.tar.gz", 0x2, 0, 0);
    assert_eq!(
        String::from_utf16_lossy(file.display_name(false)),
        "中文.tar"
    );
    assert_eq!(
        String::from_utf16_lossy(file.display_name(true)),
        "中文.tar.gz"
    );
    assert_eq!(file.opacity(), 0.5);
    assert_eq!(
        entry("dir.ext", 0x10, 0, 0).display_name(false),
        "dir.ext".encode_utf16().collect::<Vec<_>>()
    );
    assert_eq!(
        entry(".gitignore", 0, 0, 0).display_name(false),
        ".gitignore".encode_utf16().collect::<Vec<_>>()
    );
    assert!(std::mem::size_of::<Entry>() <= 128);
}

#[test]
fn errors_preserve_codes_and_distinguish_six_ui_states() {
    for (code, network, kind) in [
        (5, false, ErrorKind::AccessDenied),
        (206, false, ErrorKind::PathTooLong),
        (3, false, ErrorKind::FolderNotFound),
        (3, true, ErrorKind::NetworkPathNotFound),
        (53, true, ErrorKind::NetworkDisconnected),
        (1326, true, ErrorKind::NetworkDisconnected),
        (1234, false, ErrorKind::LoadFailed),
    ] {
        let error = FsError::from_win32(code, network);
        assert_eq!(error.kind, kind);
        assert_eq!(error.raw_code, code);
    }
}

#[test]
fn cache_rejects_racy_capture_times_at_margin_and_overflow_boundaries() {
    for (mtime, capture, hit) in [
        (42, 42, false),
        (42, 42 + RACY_MARGIN - 1, false),
        (42, 42 + RACY_MARGIN, true),
        (42, 42 + RACY_MARGIN + 1, true),
        (0, RACY_MARGIN - 1, false),
        (0, RACY_MARGIN, true),
        (u64::MAX - RACY_MARGIN, u64::MAX, true),
        (u64::MAX - RACY_MARGIN + 1, u64::MAX, false),
        (100_000_000, 50_000_000, false), // server clock ahead: conservative miss
    ] {
        let mut cache = FolderCache::default();
        let path = Path::new("D:\\racy");
        cache.insert(
            path,
            false,
            Arc::new(FolderListing {
                entries: vec![],
                directory_mtime: mtime,
                timings: Default::default(),
            }),
            capture,
        );
        assert_eq!(
            cache.get(path, false, mtime).is_some(),
            hit,
            "mtime={mtime} capture={capture}"
        );
    }
    let mut cache = FolderCache::default();
    let path = Path::new("D:\\changed");
    cache.insert(path, false, listing(), 42 + RACY_MARGIN);
    assert!(cache.get(path, false, 43).is_none());
}

#[test]
fn cache_checks_mtime_settings_case_and_evicts_fifty_lru() {
    let mut cache = FolderCache::default();
    for n in 0..500 {
        cache.insert(
            Path::new(&format!("D:\\folder{n}")),
            false,
            listing(),
            42 + RACY_MARGIN,
        );
    }
    assert!(cache.get(Path::new("d:\\FOLDER0"), false, 42).is_some());
    cache.insert(Path::new("D:\\new"), false, listing(), 42 + RACY_MARGIN);
    assert_eq!(cache.len(), 451);
    assert!(cache.get(Path::new("D:\\folder0"), false, 42).is_some());
    assert!(cache.get(Path::new("D:\\folder1"), false, 42).is_none());
    assert!(cache.get(Path::new("D:\\folder0"), true, 42).is_none());
    assert!(cache.get(Path::new("D:\\new"), false, 43).is_none());
}

#[test]
fn diff_preserves_identity_moves_updates_and_single_rename() {
    let old = vec![
        entry("a", 0, 1, 1),
        entry("b", 0, 1, 1),
        entry("c", 0, 1, 1),
    ];
    let new = vec![
        entry("c", 0, 2, 2),
        entry("a", 0, 1, 1),
        entry("B", 0, 1, 1),
    ];
    let plan = diff_listings(Path::new("D:\\test"), &old, Path::new("d:\\TEST"), &new);
    assert!(!plan.replace);
    assert_eq!(
        plan.rows.iter().map(|r| r.old_index).collect::<Vec<_>>(),
        [Some(2), Some(0), Some(1)]
    );
    assert!(plan.rows[0].updated);
    let renamed = vec![entry("renamed", 0, 1, 1), old[1].clone(), old[2].clone()];
    let plan = diff_listings(Path::new("D:\\test"), &old, Path::new("D:\\test"), &renamed);
    assert_eq!(plan.rename, Some((0, 0)));
    assert_eq!(plan.rows[0].old_index, Some(0));
    let plan = diff_listings(
        Path::new("D:\\test"),
        &old,
        Path::new("D:\\other"),
        &renamed,
    );
    assert!(plan.replace);
    assert!(diff_listings(Path::new("D:\\test"), &old, Path::new("D:\\test"), &[]).replace);
}

#[test]
fn diff_threshold_and_inserts_removals() {
    let old: Vec<_> = ["a", "b", "c", "d"]
        .iter()
        .map(|n| entry(n, 0, 0, 0))
        .collect();
    let new = vec![
        old[1].clone(),
        old[2].clone(),
        old[3].clone(),
        entry("e", 0, 0, 0),
    ];
    // Single rename takes precedence over the replacement threshold.
    assert!(
        diff_listings(Path::new("D:\\x"), &old, Path::new("D:\\x"), &new)
            .rename
            .is_some()
    );
    let new = vec![
        old[0].clone(),
        entry("e", 0, 0, 0),
        entry("f", 0, 0, 0),
        entry("g", 0, 0, 0),
    ];
    assert!(diff_listings(Path::new("D:\\x"), &old, Path::new("D:\\x"), &new).replace);
    let new = vec![old[3].clone(), old[0].clone(), old[1].clone()];
    let plan = diff_listings(Path::new("D:\\x"), &old, Path::new("D:\\x"), &new);
    assert!(!plan.replace);
    assert_eq!(plan.removed, [2]);
}

#[test]
fn watcher_policy_delivers_during_ten_seconds_of_changes() {
    let mut policy = WatchPolicy::default();
    let mut last = 0;
    for now in (0..10_000).step_by(100) {
        // A deadline on this tick fires before the next notification.
        if let Some(action) = policy.poll(now) {
            assert_eq!(action, WatchAction::Changes);
            assert_eq!(now - last, 1500);
            last = now;
        }
        assert!(now - last < 1500, "no changes by {now} ms");
        policy.notify(now);
    }
    assert_eq!(policy.poll(10_199), None);
    assert_eq!(policy.poll(10_200), Some(WatchAction::Changes));
}

#[test]
fn watcher_quiet_only_waits_for_the_last_change() {
    let mut policy = WatchPolicy::quiet_only();
    for now in (0..10_000).step_by(100) {
        assert_eq!(policy.poll(now), None);
        policy.notify(now);
    }
    assert_eq!(policy.poll(10_199), None);
    assert_eq!(policy.poll(10_200), Some(WatchAction::Changes));
}

#[test]
fn watcher_policy_starts_fresh_after_delivery_or_interruption() {
    let mut policy = WatchPolicy::default();
    policy.notify(0);
    assert_eq!(policy.poll(299), None);
    assert_eq!(policy.poll(300), Some(WatchAction::Changes));

    for now in (400..=1900).step_by(100) {
        policy.notify(now);
    }
    assert_eq!(policy.poll(1900), Some(WatchAction::Changes));
    policy.notify(2000);
    assert_eq!(policy.deadline(), Some(2300));
    policy.overflow(2100);
    policy.notify(3000);
    assert_eq!(policy.poll(3100), Some(WatchAction::Reload));
    policy.notify(3400);
    assert_eq!(policy.deadline(), Some(3700));
    policy.explicit_refresh(3500);
    policy.notify(3999);
    assert_eq!(policy.deadline(), None);
    policy.notify(5000);
    assert_eq!(policy.deadline(), Some(5300));
    assert_eq!(policy.failure(5100), WatchAction::Rebuild);
    assert_eq!(policy.deadline(), None);
    policy.notify(6600);
    assert_eq!(policy.deadline(), Some(6900));
}

#[test]
fn watcher_policy_is_deterministic_at_all_boundaries() {
    let mut a = WatchPolicy::default();
    let mut b = WatchPolicy::default();
    a.notify(0);
    a.notify(200);
    b.notify(0);
    assert_eq!(a.poll(499), None);
    assert_eq!(b.poll(300), Some(WatchAction::Changes));
    assert_eq!(a.poll(500), Some(WatchAction::Changes));
    a.overflow(1000);
    a.notify(1100);
    assert_eq!(a.poll(1999), None);
    assert_eq!(a.poll(2000), Some(WatchAction::Reload));
    a.notify(2100);
    a.explicit_refresh(2200);
    a.notify(2699);
    assert_eq!(a.poll(3000), None);
    a.notify(3000);
    assert_eq!(a.poll(3300), Some(WatchAction::Changes));
    assert_eq!(a.failure(4000), WatchAction::Rebuild);
    assert_eq!(a.failure(5000), WatchAction::Rebuild);
    assert_eq!(a.failure(6000), WatchAction::GiveUp);
    assert_eq!(a.failure(66000), WatchAction::Rebuild);
    a.rebuilt(67000);
    assert_eq!(a.poll(68000), Some(WatchAction::Reload));
}

#[test]
fn paths_resolve_without_io_and_keep_drive_and_share_roots() {
    let current = Path::new("D:\\资料\\nested");
    for (input, expected) in [
        ("..\\file\\.\\", "D:\\资料\\file"),
        ("\"D:/two words/../中文/\"", "D:\\中文"),
        ("\\rooted", "D:\\rooted"),
        ("D:\\..\\", "D:\\"),
        ("\\\\server\\share\\a\\..\\", "\\\\server\\share\\"),
        ("\\\\?\\D:\\long\\..\\a", "D:\\a"),
        ("\\\\?\\UNC\\server\\share\\a", "\\\\server\\share\\a"),
    ] {
        assert_eq!(
            resolve_path_with(input, current, |_| None).unwrap(),
            PathBuf::from(expected),
            "{input}"
        );
    }
    assert_eq!(
        resolve_path_with("%ROOT%/..", current, |n| (n == "ROOT")
            .then(|| "D:\\expanded".to_owned()))
        .unwrap(),
        PathBuf::from("D:\\")
    );
    assert_eq!(
        resolve_path_with("%MISSING%", current, |_| None).unwrap(),
        current.join("%MISSING%")
    );
    for bad in [
        "",
        "D:relative",
        "shell:foo",
        "a\"b",
        "D:\\a*",
        "\\\\.\\device",
        "\\\\?\\GLOBALROOT\\x",
    ] {
        assert!(resolve_path_with(bad, current, |_| None).is_err(), "{bad}");
    }
    assert_eq!(parent(Path::new("D:\\x")), Some(PathBuf::from("D:\\")));
    assert_eq!(parent(Path::new("D:\\")), None);
    assert_eq!(
        parent(Path::new("\\\\host\\share\\x")),
        Some(PathBuf::from("\\\\host\\share\\"))
    );
    assert_eq!(parent(Path::new("\\\\host\\share\\")), None);
    assert!(is_drive_root(Path::new("D:\\")));
    assert!(!is_drive_root(Path::new("D:\\x")));
    assert!(!is_local_drive_path(Path::new("\\\\host\\share")));
}

#[test]
fn path_prefix_checks_do_not_split_a_utf8_character() {
    assert_eq!(
        resolve_path_with("中文中文", Path::new("D:\\"), |_| None).unwrap(),
        PathBuf::from("D:\\中文中文")
    );
}

#[test]
fn sort_primary_columns_reverse_and_equal_values_use_name_ascending() {
    let original = vec![
        entry("c.txt", 0, 1, 30),
        entry("a.zip", 0, 3, 20),
        entry("b.rs", 0, 2, 10),
    ];
    for (column, asc, desc) in [
        (
            SortColumn::Name,
            ["a.zip", "b.rs", "c.txt"],
            ["c.txt", "b.rs", "a.zip"],
        ),
        (
            SortColumn::Modified,
            ["b.rs", "a.zip", "c.txt"],
            ["c.txt", "a.zip", "b.rs"],
        ),
        (
            SortColumn::Size,
            ["c.txt", "b.rs", "a.zip"],
            ["a.zip", "b.rs", "c.txt"],
        ),
        (
            SortColumn::Type,
            ["b.rs", "c.txt", "a.zip"],
            ["a.zip", "c.txt", "b.rs"],
        ),
    ] {
        for (direction, expected) in [
            (SortDirection::Ascending, asc),
            (SortDirection::Descending, desc),
        ] {
            let mut entries = original.clone();
            sort_entries(&mut entries, SortOrder { column, direction }).unwrap();
            assert_eq!(
                entries.iter().map(Entry::name_string).collect::<Vec<_>>(),
                expected
            );
        }
    }
}

#[test]
fn cache_updates_do_not_evict_and_invalidation_is_explicit() {
    let mut cache = FolderCache::default();
    for i in 0..500 {
        cache.insert(
            Path::new(&format!("D:\\{i}")),
            false,
            listing(),
            42 + RACY_MARGIN,
        );
    }
    cache.insert(Path::new("D:\\0"), true, listing(), 42 + RACY_MARGIN);
    assert_eq!(cache.len(), 500);
    assert!(cache.get(Path::new("D:\\0"), true, 42).is_some());
    cache.invalidate(Path::new("d:\\0"));
    assert!(cache.get(Path::new("D:\\0"), true, 42).is_none());
    cache.clear();
    assert!(cache.is_empty());
}

#[test]
fn diff_insertions_keep_existing_identities_until_more_than_half_change() {
    let old: Vec<_> = ["a", "b", "c", "d"]
        .iter()
        .map(|n| entry(n, 0, 0, 0))
        .collect();
    let mut new = old.clone();
    new.insert(1, entry("e", 0, 0, 0));
    new.push(entry("f", 0, 0, 0));
    let plan = diff_listings(Path::new("D:\\x"), &old, Path::new("D:\\x"), &new);
    assert!(!plan.replace);
    assert_eq!(
        plan.rows.iter().map(|r| r.old_index).collect::<Vec<_>>(),
        [Some(0), None, Some(1), Some(2), Some(3), None]
    );
    assert!(plan.removed.is_empty());
    new.extend([entry("g", 0, 0, 0), entry("h", 0, 0, 0)]);
    assert!(!diff_listings(Path::new("D:\\x"), &old, Path::new("D:\\x"), &new).replace); // exactly half
    new.push(entry("i", 0, 0, 0));
    assert!(diff_listings(Path::new("D:\\x"), &old, Path::new("D:\\x"), &new).replace);
}

#[test]
fn watcher_suppression_also_covers_overflow_and_rebuild_and_ends_at_500ms() {
    let mut policy = WatchPolicy::default();
    policy.explicit_refresh(1000);
    policy.overflow(1100);
    policy.rebuilt(1499);
    assert_eq!(policy.deadline(), None);
    policy.notify(1500);
    assert_eq!(policy.poll(1799), None);
    assert_eq!(policy.poll(1800), Some(WatchAction::Changes));
    policy.rebuilt(2000);
    assert_eq!(policy.poll(2999), None);
    assert_eq!(policy.poll(3000), Some(WatchAction::Reload));
}

#[test]
fn relative_paths_accept_a_canonical_verbatim_current_directory() {
    assert_eq!(
        resolve_path_with("..\\folder", Path::new("\\\\?\\D:\\a\\b"), |_| None).unwrap(),
        PathBuf::from("D:\\a\\folder")
    );
    assert_eq!(
        resolve_path_with(
            "..\\folder",
            Path::new("\\\\?\\UNC\\server\\share\\a\\b"),
            |_| None
        )
        .unwrap(),
        PathBuf::from("\\\\server\\share\\a\\folder")
    );
}

#[test]
fn cache_and_diff_recognize_extended_and_trailing_separator_path_aliases() {
    let mut cache = FolderCache::default();
    cache.insert(Path::new("D:\\folder"), false, listing(), 42 + RACY_MARGIN);
    assert!(cache
        .get(Path::new("\\\\?\\d:\\FOLDER\\"), false, 42)
        .is_some());
    let entries = vec![entry("a", 0, 0, 0)];
    assert!(
        !diff_listings(
            Path::new("\\\\server\\share\\folder"),
            &entries,
            Path::new("\\\\?\\UNC\\SERVER\\share\\folder\\"),
            &entries
        )
        .replace
    );
}

#[test]
fn parent_treats_percent_and_non_unicode_names_as_filesystem_text() {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    assert_eq!(
        parent(Path::new("D:\\100%done\\child")),
        Some(PathBuf::from("D:\\100%done"))
    );
    assert_eq!(
        parent(Path::new("D:\\%ROOT%\\child")),
        Some(PathBuf::from("D:\\%ROOT%"))
    );
    let raw: Vec<u16> = "D:\\"
        .encode_utf16()
        .chain([0xd800])
        .chain("\\child".encode_utf16())
        .collect();
    let path = PathBuf::from(OsString::from_wide(&raw));
    assert_eq!(
        parent(&path),
        Some(PathBuf::from(OsString::from_wide(&raw[..4])))
    );
}

#[test]
fn unc_server_endpoints_are_normalized_without_network_access() {
    for input in ["\\\\server", "\\\\server\\", "//server/"] {
        assert_eq!(
            resolve_path_with(input, Path::new("D:\\"), |_| None).unwrap(),
            PathBuf::from("\\\\server")
        );
    }
    assert!(resolve_path_with("\\\\bad?server", Path::new("D:\\"), |_| None).is_err());
}

#[test]
fn environment_expansion_preserves_unknown_unmatched_and_empty_percent_tokens() {
    let current = Path::new("D:\\current");
    for (input, expected) in [
        ("%MISSING%", "D:\\current\\%MISSING%"),
        ("D:\\100% done", "D:\\100% done"),
        ("D:\\a%b", "D:\\a%b"),
        ("%%", "D:\\current\\%%"),
        ("%ROOT%\\x%", "D:\\expanded\\x%"),
        ("%ROOT%\\%MISSING%", "D:\\expanded\\%MISSING%"),
    ] {
        let result = resolve_path_with(input, current, |name| {
            assert!(
                !name.is_empty(),
                "%% must stay literal without environment lookup"
            );
            (name == "ROOT").then(|| "D:\\expanded".to_owned())
        });
        assert_eq!(result.unwrap(), PathBuf::from(expected), "{input}");
    }
    assert_eq!(
        resolve_path_with("%ROOT%", current, |name| {
            (name == "ROOT").then(|| "D:\\%INNER%".to_owned())
        })
        .unwrap(),
        PathBuf::from("D:\\%INNER%")
    );
}
