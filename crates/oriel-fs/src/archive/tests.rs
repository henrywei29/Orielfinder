use super::*;
use std::{io::Write, os::windows::fs::OpenOptionsExt, path::PathBuf};
fn fixture(rows: &[(&[u8], u16, u32)]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for &(name, flag, attr) in rows {
        let mut h = [0; 46];
        h[..4].copy_from_slice(b"PK\x01\x02");
        h[8..10].copy_from_slice(&flag.to_le_bytes());
        h[14..16].copy_from_slice(&0x5d83u16.to_le_bytes());
        h[28..30].copy_from_slice(&(name.len() as u16).to_le_bytes());
        h[38..42].copy_from_slice(&attr.to_le_bytes());
        bytes.extend(h);
        bytes.extend(name);
    }
    let mut end = [0; 22];
    end[..4].copy_from_slice(b"PK\x05\x06");
    for off in [8, 10] {
        end[off..off + 2].copy_from_slice(&(rows.len() as u16).to_le_bytes());
    }
    end[12..16].copy_from_slice(&(bytes.len() as u32).to_le_bytes());
    bytes.extend(end);
    bytes
}
struct RestoreCodePage(u32);
impl Drop for RestoreCodePage {
    fn drop(&mut self) {
        set_code_page(self.0);
        invalidate_cache();
    }
}

#[test]
fn code_page_is_restored_after_panic() {
    let _write = CODE_PAGE_LOCK.write().unwrap_or_else(|e| e.into_inner());
    let previous = code_page();
    let result = std::panic::catch_unwind(|| {
        let _restore = RestoreCodePage(previous);
        set_code_page(if previous == 949 { 1252 } else { 949 });
        panic!("interrupted before cleanup");
    });
    assert!(result.is_err());
    assert_eq!(code_page(), previous);
}

#[test]
fn listing_search_typed_errors_and_cache() {
    let root_guard = oriel_core::test_root::TestDir::new("m82-provider", "archive");
    let root = root_guard.path().canonicalize().unwrap();
    let create = |name: &str, bytes: &[u8]| {
        let p = root.join(name);
        File::create_new(&p).unwrap().write_all(bytes).unwrap();
        p
    };
    let list = |p: &Path, inner: &str| {
        let path = p.to_string_lossy();
        let path = path.trim_start_matches(r"\\?\");
        let l = VirtualLocation::parse(&format!("archive://{path}/{inner}")).unwrap();
        ArchiveProvider
            .list(
                &l,
                LoadOptions {
                    show_hidden: false,
                    ..Default::default()
                },
                &CancellationToken::default(),
                1,
            )
            .map(|r| r.unwrap())
    };
    let data = fixture(&[
        (b"z", 0, 0),
        (b"B/child", 0, 0),
        (b"a", 0, 0),
        (b"hidden/", 0, 18),
        (b"hidden/private", 0, 0),
        (b"\xc7\xd1", 0, 0),
    ]);
    let p = create("test.zip", &data);
    let _write = CODE_PAGE_LOCK.write().unwrap_or_else(|e| e.into_inner());
    let _restore = RestoreCodePage(code_page());
    set_code_page(949);
    invalidate_cache();
    let files = list(&p, "").unwrap();
    let names: Vec<_> = files.entries.iter().map(Entry::name_string).collect();
    assert_eq!(names, ["B", "a", "z", "한"]);
    assert!(files.entries[0].modified > 0);
    assert!(!last_list_metrics().unwrap().from_cache);
    assert_eq!(list(&p, "B").unwrap().entries[0].name_string(), "child");
    assert!(last_list_metrics().unwrap().from_cache);
    let token = CancellationToken::default();
    let rows = list_subtree_for_search(&p, "", false, &token).unwrap();
    assert_eq!(rows.len(), 5);
    assert!(rows.iter().any(|r| r.parent == Some(0)));
    assert_eq!(
        list_subtree_for_search(&p, "hidden", true, &token)
            .unwrap()
            .len(),
        1
    );
    set_code_page(1252);
    assert_eq!(cache_stats(), (0, 0));
    assert_ne!(
        list(&p, "").unwrap().entries.last().unwrap().name_string(),
        "한"
    );
    let mut paths: Vec<PathBuf> = vec![];
    for i in 0..8 {
        let q = create(&format!("other{i}.zip"), &data);
        list(&q, "").unwrap();
        paths.push(q);
    }
    assert_eq!(cache_stats().0, 8);
    list(&p, "").unwrap();
    assert!(!last_list_metrics().unwrap().from_cache);
    assert_eq!(
        list(&root.join("missing.zip"), "").unwrap_err().kind,
        ErrorKind::FolderNotFound
    );
    let corrupt = create("bad.zip", b"invalid");
    assert_eq!(
        list(&corrupt, "").unwrap_err().kind,
        ErrorKind::ArchiveCorrupt
    );
    let encrypted = create("encrypted.zip", &fixture(&[(b"x", 1, 0)]));
    assert_eq!(
        list(&encrypted, "").unwrap_err().kind,
        ErrorKind::ArchiveEncrypted
    );
    let lock = File::options().read(true).share_mode(0).open(&p).unwrap();
    assert_eq!(list(&p, "").unwrap_err().kind, ErrorKind::ArchiveLocked);
    drop(lock);
    for file in paths.into_iter().chain([p, corrupt, encrypted]) {
        std::fs::remove_file(file).unwrap();
    }
    std::fs::remove_dir(root).unwrap();
}

#[test]
fn lru_entry_budget_allows_one_large_archive() {
    let mut cache = ArchiveCache::default();
    let add = |c: &mut ArchiveCache, path: &str, count| {
        let mut index = oriel_archive::read_index(
            &mut io::Cursor::new(fixture(&[])),
            0,
            0,
            &WindowsDecoder,
            || false,
            filetime,
        )
        .unwrap();
        index.entry_count = count;
        c.insert(
            Key {
                path: path.into(),
                page: 0,
                modified: 0,
                size: 0,
            },
            Arc::new(index),
        );
    };
    add(&mut cache, "a", 200000);
    add(&mut cache, "b", 100000);
    assert_eq!(cache.items.len(), 2);
    add(&mut cache, "c", 1);
    assert_eq!(cache.entries, 100001);
    add(&mut cache, "large", 500000);
    assert_eq!((cache.entries, cache.items.len()), (500000, 1));
    add(&mut cache, "d", 10);
    assert_eq!((cache.entries, cache.items.len()), (10, 1));
}
#[test]
fn dos_local_timestamp_round_trips_like_the_folder_panel() {
    use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
    let (date, time) = (0x5d83, 0x6432);
    let ticks = filetime(date, time);
    let ft = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut utc = SYSTEMTIME::default();
    let mut local = SYSTEMTIME::default();
    // SAFETY: same stack-owned conversion buffers and system zone as window::platform::date.
    unsafe {
        FileTimeToSystemTime(&ft, &mut utc).unwrap();
        SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).unwrap();
    }
    assert_eq!(
        (
            local.wYear,
            local.wMonth,
            local.wDay,
            local.wHour,
            local.wMinute,
            local.wSecond
        ),
        (2026, 12, 3, 12, 33, 36)
    );
}
