use super::*;

struct Fixture(PathBuf, std::sync::RwLockReadGuard<'static, ()>);
impl Fixture {
    fn new() -> Self {
        let dir =
            oriel_core::test_root::create(&oriel_core::test_root::runs("m83-staging"), "archive")
                .canonicalize()
                .unwrap();
        Self(dir, crate::archive::stable_code_page())
    }
    fn archive(&self, name: &str, entries: &[(&str, &[u8], u16)]) -> PathBuf {
        let dir = self.0.join("input");
        fs::create_dir_all(&dir).unwrap();
        let mut bytes = vec![];
        let mut central = vec![];
        for &(name, data, flags) in entries {
            let mut hdr = [0u8; 30];
            hdr[..4].copy_from_slice(b"PK\x03\x04");
            let mut record = [0u8; 46];
            record[..4].copy_from_slice(b"PK\x01\x02");
            record[42..46].copy_from_slice(&(bytes.len() as u32).to_le_bytes());
            for (h, off) in [(&mut hdr[..], 6), (&mut record[..], 8)] {
                h[off..off + 2].copy_from_slice(&(flags | 0x800).to_le_bytes());
                h[off + 6..off + 8].copy_from_slice(&0x5d83u16.to_le_bytes());
                h[off + 8..off + 12].copy_from_slice(&oriel_archive::crc32(data).to_le_bytes());
                h[off + 12..off + 16].copy_from_slice(&(data.len() as u32).to_le_bytes());
                h[off + 16..off + 20].copy_from_slice(&(data.len() as u32).to_le_bytes());
                h[off + 20..off + 22].copy_from_slice(&(name.len() as u16).to_le_bytes());
            }
            bytes.extend(hdr);
            bytes.extend(name.as_bytes());
            bytes.extend(data);
            central.extend(record);
            central.extend(name.as_bytes());
        }
        let mut end = [0; 22];
        end[..4].copy_from_slice(b"PK\x05\x06");
        for off in [8, 10] {
            end[off..off + 2].copy_from_slice(&(entries.len() as u16).to_le_bytes());
        }
        end[12..16].copy_from_slice(&(central.len() as u32).to_le_bytes());
        end[16..20].copy_from_slice(&(bytes.len() as u32).to_le_bytes());
        bytes.extend(central);
        bytes.extend(end);
        let path = dir.join(name);
        fs::write(&path, bytes).unwrap();
        path
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let Self(dir, _page) = self;
        fs::remove_dir_all(dir).unwrap();
    }
}
fn entry(p: &Path, inner: &str) -> PathBuf {
    format!(
        "archive://{}/{inner}",
        p.display().to_string().trim_start_matches(r"\\?\")
    )
    .into()
}

fn list_nested(path: &Path, inner: &str) -> Result<Vec<String>, crate::ErrorKind> {
    use crate::{archive::ArchiveProvider, route::Provider};
    let loc = archive_location(&entry(path, inner)).unwrap();
    ArchiveProvider
        .list(&loc, Default::default(), &Default::default(), 1)
        .map(|listing| {
            listing
                .unwrap()
                .entries
                .iter()
                .map(crate::Entry::name_string)
                .collect()
        })
        .map_err(|e| e.kind)
}

#[test]
fn nested_archive_lists_searches_and_stages_the_requested_level() {
    let f = Fixture::new();
    let deep = f.archive(
        "deep.zip",
        &[("资料.zip/中文.txt", b"deep", 0), ("other", b"x", 0)],
    );
    let bytes = fs::read(deep).unwrap();
    let middle = f.archive("mid.zip", &[("深.zip", &bytes, 0), ("mid.txt", b"mid", 0)]);
    let outer = f.archive(
        "outer.zip",
        &[("目录.zip/内.zip", &fs::read(middle).unwrap(), 0)],
    );
    assert_eq!(list_nested(&outer, "目录.zip").unwrap(), ["内.zip"]);
    let root = "目录.zip/内.zip/深.zip";
    assert_eq!(list_nested(&outer, root).unwrap(), ["资料.zip", "other"]);
    let folder = format!("{root}/资料.zip");
    let rows = crate::archive::list_subtree_for_search(&outer, &folder, true, &Default::default())
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].size, 4);
    let (prefix, rows) =
        crate::archive::search_scope(&outer, &folder, true, true, &Default::default()).unwrap();
    assert_eq!(prefix, root);
    assert_eq!(rows.len(), 3);
    let archive = entry(&outer, root);
    let file = entry(&outer, &format!("{folder}/中文.txt"));
    let loc = archive_location(&file).unwrap();
    let props = entry_properties(&loc, || false).unwrap();
    assert_eq!(props.display_path, loc.display_text());
    assert_eq!(props.size, 4);
    assert_eq!(
        fs::read(open_in(&f.0, &archive, &|| false).unwrap()).unwrap(),
        bytes
    );
    assert_eq!(
        fs::read(open_in(&f.0, &file, &|| false).unwrap()).unwrap(),
        b"deep"
    );
    let preview = preview_in(&f.0, &file, PreviewType::Text, 4, &|| false)
        .unwrap()
        .unwrap();
    assert_eq!(fs::read(preview).unwrap(), b"deep");
    let paths = [archive, file, entry(&outer, "目录.zip/内.zip/mid.txt")];
    let staged = materialize_in(&f.0, &paths, &|| false).unwrap();
    assert_eq!(staged.len(), 3);
    assert_eq!(fs::read(&staged[0]).unwrap(), bytes);
    assert_eq!(fs::read(&staged[1]).unwrap(), b"mid");
    assert_eq!(fs::read(&staged[2]).unwrap(), b"deep");
}

#[test]
fn nested_archive_depth_is_limited_to_eight_transitions() {
    let f = Fixture::new();
    let mut path = f.archive("base.zip", &[("x", b"data", 0)]);
    for i in 1..=9 {
        path = f.archive(
            &format!("{i}.zip"),
            &[("a.zip", &fs::read(path).unwrap(), 0)],
        );
    }
    let eight = ["a.zip"; 8].join("/");
    assert_eq!(list_nested(&path, &eight).unwrap(), ["a.zip"]);
    assert_eq!(
        list_nested(&path, &format!("{eight}/a.zip")),
        Err(crate::ErrorKind::ArchiveUnsupported)
    );
}

#[test]
fn nested_archive_boundaries_follow_index_and_operation() {
    let mut zip = oriel_archive::ZipWriter::new(io::Cursor::new(Vec::new()));
    for name in [
        "dir.zip/nested.7z",
        "inner.rar",
        "vol.part2.rar",
        "vol.r00",
        "note.txt",
    ] {
        zip.file(name, (33, 0), &mut &b"data"[..], |_| Ok(()))
            .unwrap();
    }
    let index = oriel_archive::read_index(
        &mut zip.finish().unwrap(),
        0,
        50,
        &crate::archive::WindowsDecoder,
        || false,
        crate::archive::filetime,
    )
    .unwrap();
    let boundary = |target: Target, path: &str| {
        target.nested_member(&index, path).map(|(end, id)| {
            assert_eq!(index.inner_path(id), &path[..end]);
            end
        })
    };
    for name in [
        "dir.zip",
        "dir.zip/missing",
        "vol.r00",
        "note.txt",
        "no.zip",
    ] {
        assert_eq!(boundary(Target::Folder, name), None);
    }
    for name in ["dir.zip/nested.7z", "inner.rar", "vol.part2.rar"] {
        assert_eq!(boundary(Target::Folder, name), Some(name.len()));
        for target in [Target::Entry, Target::Preview] {
            assert_eq!(boundary(target, name), None);
            assert_eq!(
                boundary(target, &format!("{name}/a.zip/x")),
                Some(name.len())
            );
        }
    }
}

#[test]
fn nested_archive_native_and_io_errors_keep_their_cause() {
    use crate::ErrorKind::*;
    for (error, expected) in [
        (Error::from(-42), ArchiveDiskFull),
        (io::Error::from_raw_os_error(112).into(), ArchiveDiskFull),
        (Error::from(-23), ArchiveMissingVolume),
        (Error::from(-22), ArchiveEncrypted),
        (io::Error::from_raw_os_error(32).into(), ArchiveLocked),
    ] {
        assert_eq!(crate::archive::folder_error(error).kind, expected);
    }
}

#[test]
fn nested_archive_errors_are_not_empty_listings() {
    use crate::ErrorKind::*;
    let f = Fixture::new();
    let locked = f.archive("encrypted.zip", &[("secret", b"x", 1)]);
    let outer = f.archive(
        "outer.zip",
        &[
            ("bad.zip", b"not a zip", 0),
            ("locked.zip", &fs::read(locked).unwrap(), 0),
        ],
    );
    assert_eq!(list_nested(&outer, "bad.zip"), Err(ArchiveCorrupt));
    assert_eq!(list_nested(&outer, "locked.zip"), Err(ArchiveEncrypted));
    assert_eq!(list_nested(&outer, "missing.zip"), Err(FolderNotFound));
    assert_eq!(
        open_in(&f.0, &entry(&outer, "bad.zip/file"), &|| true),
        Err(Error::Cancelled)
    );
}

#[test]
fn nested_archive_reuses_complete_files_and_reextracts_after_change() {
    let f = Fixture::new();
    let write = |text: &[u8]| {
        let inner = f.archive("inner.zip", &[("x", text, 0)]);
        f.archive("outer.zip", &[("inner.zip", &fs::read(inner).unwrap(), 0)])
    };
    let outer = write(b"old");
    let file = entry(&outer, "inner.zip/x");
    let read = || fs::read(open_in(&f.0, &file, &|| false).unwrap()).unwrap();
    assert_eq!(read(), b"old");
    let inner = fs::read_dir(f.0.join(CURRENT.archive_open_dir))
        .unwrap()
        .flatten()
        .map(|d| d.path().join("inner.zip"))
        .find(|p| p.is_file())
        .unwrap();
    let stamp = UNIX_EPOCH + Duration::from_secs(1_600_000_000);
    File::options()
        .write(true)
        .open(&inner)
        .unwrap()
        .set_modified(stamp)
        .unwrap();
    assert_eq!(read(), b"old");
    assert_eq!(inner.metadata().unwrap().modified().unwrap(), stamp);
    fs::remove_file(&inner).unwrap();
    std::thread::scope(|s| {
        let other = s.spawn(read);
        assert_eq!(read(), b"old");
        assert_eq!(other.join().unwrap(), b"old");
    });
    assert!(inner.is_file());
    write(b"updated");
    assert_eq!(read(), b"updated");
}

#[test]
fn materialize_mixed_unicode_tree_and_missing() {
    let f = Fixture::new();
    let zip = f.archive(
        "input.zip",
        &[
            ("readme.txt", b"top", 0),
            ("한글中文.txt", b"name", 0),
            ("a/same.txt", b"a", 0),
            ("b/same.txt", b"b", 0),
            ("docs/sub/leaf", b"deep", 0),
            ("docs/../../escape", b"bad", 0),
            ("docs/abs:stream", b"bad", 0),
            ("locked", b"secret", 1),
        ],
    );
    let local = f.0.join("plain.txt");
    let absent = entry(&f.0.join("missing.zip"), "missing");
    let paths = [
        "readme.txt",
        "한글中文.txt",
        "a/same.txt",
        "b/same.txt",
        "docs",
        "missing",
        "locked",
    ]
    .map(|s| entry(&zip, s));
    assert!(contains_archive(&paths));
    assert!(!contains_archive(std::slice::from_ref(&local)));
    let mix: Vec<_> = paths
        .into_iter()
        .chain([absent.clone(), local.clone()])
        .collect();
    let staged = materialize_in(&f.0, &mix, &|| false).unwrap();
    assert_eq!(staged.len(), 6);
    assert_eq!(staged[0], local);
    for (i, (name, data)) in [(r"readme.txt", "top"), ("한글中文.txt", "name")]
        .into_iter()
        .enumerate()
    {
        assert!(staged[i + 1].ends_with(name));
        assert!(!staged[i + 1].starts_with(zip.parent().unwrap()));
        assert_eq!(fs::read_to_string(&staged[i + 1]).unwrap(), data);
    }
    assert!(staged[3].ends_with("a"));
    assert!(staged[4].ends_with("b"));
    assert_eq!(fs::read(staged[3].join("same.txt")).unwrap(), b"a");
    assert_eq!(fs::read(staged[4].join("same.txt")).unwrap(), b"b");
    assert_eq!(fs::read(staged[5].join("sub/leaf")).unwrap(), b"deep");
    assert_eq!(fs::read_dir(&staged[5]).unwrap().count(), 1);
    assert!(!f.0.join("escape").exists());
    assert!(materialize_in(&f.0, &[absent], &|| false)
        .unwrap()
        .is_empty());
    assert_eq!(
        materialize_in(&f.0, std::slice::from_ref(&local), &|| false).unwrap(),
        vec![local]
    );
}
#[test]
fn open_isolation_properties_and_partial_cleanup() {
    let f = Fixture::new();
    let data = vec![1; 300_000];
    let zip = f.archive("first.zip", &[("docs/entry.txt", &data, 0)]);
    let second = f.archive("second.zip", &[("docs/entry.txt", b"second", 0)]);
    let src = entry(&zip, "docs/entry.txt");
    let loc = archive_location(&src).unwrap();
    let props = entry_properties(&loc, || false).unwrap();
    assert_eq!((props.size, props.compressed), (300_000, Some(300_000)));
    assert_eq!(props.name, "entry.txt");
    assert!(!props.is_dir);
    assert!(props.modified > 0);
    assert_eq!(props.crc, Some(oriel_archive::crc32(&data)));
    assert_eq!(props.display_path, loc.copy_text());
    let first = open_in(&f.0, &src, &|| false).unwrap();
    let other = open_in(&f.0, &entry(&second, "docs/entry.txt"), &|| false).unwrap();
    assert_ne!(first, other);
    assert!(first.ends_with(r"docs\entry.txt"));
    assert_eq!(fs::read(&first).unwrap(), data);
    let polls = std::cell::Cell::new(0);
    assert_eq!(
        open_in(&f.0, &src, &|| {
            polls.set(polls.get() + 1);
            polls.get() > 5
        }),
        Err(Error::Cancelled)
    );
    assert_eq!(fs::read_dir(first.parent().unwrap()).unwrap().count(), 1);
    assert_eq!(fs::read(first).unwrap(), data);
    assert_eq!(
        open_in(&f.0, &entry(&second, "absent"), &|| false),
        Err(Error::NotFound)
    );
}
#[test]
fn preview_policy_cache_reuse_and_eviction() {
    use PreviewType::*;
    let f = Fixture::new();
    let zip = f.archive("sample.zip", &[("readme.txt", b"text", 0)]);
    let path = entry(&zip, "readme.txt");
    for kind in [Media, Archive, Folder, Generic, None, Office] {
        assert!(!preview_allowed(kind, 4))
    }
    for kind in [Text, Markdown, Csv, HexBinary, Image, Pdf, Font] {
        assert!(preview_allowed(kind, PREVIEW_LIMIT))
    }
    for size in [0, PREVIEW_LIMIT + 1] {
        assert_eq!(
            preview_in(
                &f.0,
                &entry(&f.0.join("gone.zip"), "x"),
                Text,
                size,
                &|| false
            )
            .unwrap(),
            Option::None
        );
    }
    assert!(preview_in(&f.0, &zip, Text, 4, &|| false)
        .unwrap()
        .is_none());
    assert!(preview_in(&f.0, &entry(&zip, "absent"), Text, 4, &|| false)
        .unwrap()
        .is_none());
    let root = f.0.join(CURRENT.archive_preview_dir);
    fs::create_dir_all(&root).unwrap();
    for i in 0..48 {
        fs::write(root.join(format!("{i:08x}_old.txt")), b"old").unwrap();
    }
    let staged = preview_in(&f.0, &path, Text, 4, &|| false)
        .unwrap()
        .unwrap();
    assert_eq!(fs::read_dir(root).unwrap().count(), 48);
    assert!(staged
        .file_name()
        .unwrap()
        .to_string_lossy()
        .ends_with("_readme.txt"));
    assert_eq!(fs::read(&staged).unwrap(), b"text");
    let time = staged.metadata().unwrap().modified().unwrap();
    assert_eq!(
        preview_in(&f.0, &path, Text, 4, &|| false)
            .unwrap()
            .unwrap(),
        staged
    );
    assert_eq!(staged.metadata().unwrap().modified().unwrap(), time);
    let bad = f.archive("encrypted.zip", &[("readme.txt", b"text", 1)]);
    assert_eq!(
        preview_in(&f.0, &entry(&bad, "readme.txt"), Text, 4, &|| false),
        Err(Error::ArchiveEncrypted)
    );
    fs::write(&zip, b"corrupt").unwrap();
    assert_eq!(
        preview_in(&f.0, &path, Text, 4, &|| false),
        Err(Error::ArchiveCorrupt)
    );
}
#[test]
fn mixed_archives_and_case_collisions_keep_distinct_content() {
    let f = Fixture::new();
    let first = f.archive(
        "one.zip",
        &[("notes.txt", b"one", 0), ("NOTES.TXT", b"two", 0)],
    );
    let second = f.archive("two.zip", &[("notes.txt", b"three", 0)]);
    let paths = [
        entry(&first, "notes.txt"),
        entry(&first, "NOTES.TXT"),
        entry(&second, "notes.txt"),
    ];
    let staged = materialize_in(&f.0, &paths, &|| false).unwrap();
    assert_eq!(staged.len(), 3);
    let leaves: HashSet<_> = staged
        .iter()
        .map(|p| p.file_name().unwrap().to_string_lossy().to_lowercase())
        .collect();
    assert_eq!(leaves.len(), 3);
    for (path, expected) in staged.iter().zip(["one", "two", "three"]) {
        assert_eq!(fs::read_to_string(path).unwrap(), expected);
    }
}
#[test]
fn cleanup_is_scoped_to_identity_and_age() {
    use oriel_core::identity::{DEV, RELEASE};
    use std::os::windows::fs::OpenOptionsExt;
    let f = Fixture::new();
    let ours = format!("{}deadbeef", CURRENT.archive_staging_prefix);
    let other = if CURRENT.archive_staging_prefix == DEV.archive_staging_prefix {
        &RELEASE
    } else {
        &DEV
    };
    let protected = [
        format!("{}deadbeef", other.archive_staging_prefix),
        CURRENT.archive_preview_dir.into(),
        format!("{}invalid", CURRENT.archive_staging_prefix),
    ];
    for name in protected.iter().chain([&ours]) {
        let dir = f.0.join(name);
        fs::create_dir(&dir).unwrap();
        let file = File::options()
            .write(true)
            .custom_flags(0x02000000)
            .open(dir)
            .unwrap();
        file.set_modified(SystemTime::now() - Duration::from_secs(7200))
            .unwrap();
    }
    let recent = staging_dir(&f.0).unwrap();
    expired_dirs(&f.0, CURRENT.archive_staging_prefix, 8);
    assert!(!f.0.join(ours).exists());
    assert!(recent.is_dir());
    assert!(protected.iter().all(|s| f.0.join(s).is_dir()));
}

#[test]
fn split_rar_companions_match_only_the_selected_group() {
    for sibling in ["x.part1.rar", "X.PART10.RAR"] {
        assert!(rar_companion("x.part2.rar", sibling));
    }
    for other in [
        "x.rar",
        "x.r00",
        "xy.part1.rar",
        "x.part.rar",
        "x.part1.zip",
        "x.part1a.rar",
        "x.part01.rar",
    ] {
        assert!(!rar_companion("x.part2.rar", other), "{other}");
    }
    assert!(rar_companion("中.PART002.RAR", "中.part001.rar"));
    for sibling in ["x.r00", "X.R99", "x.s00", "x.z99"] {
        assert!(rar_companion("x.rar", sibling));
    }
    for other in ["x.r0", "x.q99", "x.r000", "y.r01", "x.part1.rar", "x.rar"] {
        assert!(!rar_companion("x.rar", other));
    }
}

fn encrypted_fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(r"tests\fixtures\encrypted")
        .join(name)
}

#[test]
fn password_mixed_properties_require_unlock() {
    let _guard = crate::archive::stable_code_page();
    let path = encrypted_fixture("mixed.zip");
    let loc = archive_location(&entry(&path, "a.txt")).unwrap();
    assert!(matches!(
        entry_properties(&loc, || false),
        Err(Error::ArchiveEncrypted)
    ));
    assert_eq!(
        needs_password(&path, || false).unwrap().as_deref(),
        Some("mixed.zip")
    );
    assert_eq!(
        unlock(&path, &Secret::new("incorrect".into()), || false),
        Err(Error::WrongPassword)
    );
    unlock(&path, &Secret::new("oriel-123".into()), || false).unwrap();
    assert_eq!(entry_properties(&loc, || false).unwrap().size, 5);
    let mut changed = Key::new(&path, &path.metadata().unwrap(), 0);
    changed.size += 1;
    assert!(passwords::get(&changed).is_none());
    assert_eq!(list_nested(&path, ""), Err(ErrorKind::ArchiveEncrypted));
    assert_eq!(
        crate::archive::native_summary(&path, || false),
        Err(ArchiveError::Encrypted)
    );
}

use crate::{
    archive::{needs_password, unlock},
    remote::Secret,
};

#[test]
fn password_read_only_fixtures() {
    use crate::archive::{list_subtree_for_search, native_summary};
    let _guard = crate::archive::stable_code_page();
    for name in [
        "zipcrypto.zip",
        "zipcrypto-check.zip",
        "zipcrypto-cn-utf8.zip",
        "zipcrypto-cn-gbk.zip",
        "aes128.zip",
        "aes192.zip",
        "aes256.zip",
        "stored.zip",
        "data.7z",
        "names.7z",
    ] {
        if name.contains("gbk") && crate::archive::system_ansi_code_page() != 936 {
            continue;
        }
        let p = encrypted_fixture(name);
        let uri = entry(&p, "a.txt");
        assert_eq!(needs_password(&p, || true), Err(Error::Cancelled));
        assert_eq!(
            needs_password(&uri, || false).unwrap().as_deref(),
            Some(name)
        );
        assert_eq!(list_nested(&p, ""), Err(ErrorKind::ArchiveEncrypted));
        assert_eq!(native_summary(&p, || false), Err(ArchiveError::Encrypted));
        let password = Secret::new(
            if name.starts_with("names") || name.contains("-cn-") {
                "密码123"
            } else {
                "oriel-123"
            }
            .into(),
        );
        assert_eq!(unlock(&p, &password, || true), Err(Error::Cancelled));
        assert_eq!(
            unlock(&p, &Secret::new("incorrect".into()), || false),
            Err(Error::WrongPassword),
            "{name}"
        );
        assert_eq!(needs_password(&p, || false).unwrap().as_deref(), Some(name));
        assert_eq!(unlock(&uri, &password, || false), Ok(()), "{name}");
        assert_eq!(needs_password(&p, || false), Ok(None));
        assert!(list_nested(&p, "").unwrap().contains(&"a.txt".to_owned()));
        assert!(native_summary(&p, || false).unwrap().files >= 2);
        assert!(list_subtree_for_search(&p, "", true, &Default::default())
            .unwrap()
            .iter()
            .any(|e| e.size == 1200));
        assert_eq!(
            entry_properties(&archive_location(&uri).unwrap(), || false)
                .unwrap()
                .size,
            5
        );
        let mut sources = Sources::new(None);
        let (source, _) = sources.resolve(&p, "", Target::Folder, &|| false).unwrap();
        let src = &source.index;
        if src.native {
            let mut content = Vec::new();
            native::read(
                &p,
                "a.txt",
                source.password.as_ref().map(|p| &p.secret),
                |piece| {
                    content.extend_from_slice(piece);
                    Ok::<_, Error>(())
                },
            )
            .unwrap();
            assert_eq!(content, b"alpha");
        } else {
            let mut f = File::open(&p).unwrap();
            let access = crate::archive::zip_password(&p, &f).unwrap().unwrap();
            for id in 1..=src.node_count() {
                let n = src.node(id);
                if n.is_dir() {
                    continue;
                }
                let mut out = Vec::new();
                let member = n.member.as_ref().unwrap();
                oriel_archive::extract_with_password(
                    &mut f,
                    &mut out,
                    member,
                    n.size,
                    || false,
                    (&mut [0; 7], &mut [0; 11]),
                    Some(access.as_password()),
                )
                .unwrap();
                let expected = match n.size {
                    5 => b"alpha".to_vec(),
                    1200 => b"bravo ".repeat(200),
                    7 => b"charlie".to_vec(),
                    0 => vec![],
                    _ => panic!(),
                };
                assert_eq!(out, expected);
                if name == "aes256.zip" && n.size == 5 {
                    let mut data = fs::read(&p).unwrap();
                    let local = member.local as usize;
                    let word =
                        |i| u16::from_le_bytes([data[local + i], data[local + i + 1]]) as usize;
                    let pos = local + 30 + word(26) + word(28) + 18;
                    data[pos] ^= 1;
                    assert_eq!(
                        oriel_archive::extract_with_password(
                            &mut io::Cursor::new(data),
                            &mut io::sink(),
                            member,
                            n.size,
                            || false,
                            (&mut [0; 32], &mut [0; 32]),
                            Some(access.as_password())
                        ),
                        Err(ArchiveError::Corrupt)
                    );
                }
            }
        }
    }
}

#[test]
fn password_batch_reports_damage_after_verified_unlock() {
    let f = Fixture::new();
    let path = f.0.join("damaged.zip");
    let mut data = fs::read(encrypted_fixture("aes256.zip")).unwrap();
    let entries =
        crate::archive::extraction_entries(&mut io::Cursor::new(&data), 65001, || false).unwrap();
    let member = &entries.iter().find(|e| e.name == "b.txt").unwrap().member;
    let at = member.local as usize;
    let word = |i| u16::from_le_bytes([data[at + i], data[at + i + 1]]) as usize;
    let payload = at + 30 + word(26) + word(28) + 18;
    data[payload] ^= 1;
    fs::write(&path, data).unwrap();
    unlock(&path, &Secret::new("oriel-123".into()), || false).unwrap();
    assert_eq!(
        materialize_in(
            &f.0,
            &[entry(&path, "a.txt"), entry(&path, "b.txt")],
            &|| false
        ),
        Err(Error::ArchiveCorrupt)
    );
    assert_eq!(needs_password(&path, || false), Ok(None));
}

#[test]
fn password_staging_and_invalidation() {
    let f = Fixture::new();
    for name in [
        "aes256.zip",
        "zipcrypto.zip",
        "mixed.zip",
        "data.7z",
        "names.7z",
    ] {
        let p = f.0.join(name);
        fs::copy(encrypted_fixture(name), &p).unwrap();
        let a = entry(&p, "a.txt");
        if name == "mixed.zip" {
            let plain = entry(&p, "b.txt");
            assert_eq!(
                preview_in(&f.0, &plain, PreviewType::Text, 1200, &|| false),
                Err(Error::ArchiveEncrypted)
            );
            let exported = materialize_in(&f.0, &[plain], &|| false).unwrap();
            assert_eq!(fs::read(&exported[0]).unwrap(), b"bravo ".repeat(200));
            assert_eq!(
                materialize_in(&f.0, std::slice::from_ref(&a), &|| false),
                Err(Error::ArchiveEncrypted)
            );
            assert_eq!(
                fs::read(open_in(&f.0, &entry(&p, "b.txt"), &|| false).unwrap()).unwrap(),
                b"bravo ".repeat(200)
            );
            assert_eq!(open_in(&f.0, &a, &|| false), Err(Error::ArchiveEncrypted));
        }
        unlock(
            &p,
            &Secret::new(
                if name == "names.7z" {
                    "密码123"
                } else {
                    "oriel-123"
                }
                .into(),
            ),
            || false,
        )
        .unwrap();
        assert_eq!(
            fs::read(open_in(&f.0, &a, &|| false).unwrap()).unwrap(),
            b"alpha"
        );
        let preview = preview_in(&f.0, &a, PreviewType::Text, 5, &|| false)
            .unwrap()
            .unwrap();
        assert_eq!(fs::read(preview).unwrap(), b"alpha");
        let paths = materialize_in(&f.0, &[a, entry(&p, "b.txt")], &|| false).unwrap();
        assert_eq!(paths.len(), 2);
        assert_eq!(fs::read(&paths[0]).unwrap(), b"alpha");
        assert_eq!(fs::read(&paths[1]).unwrap(), b"bravo ".repeat(200));
        if name == "aes256.zip" {
            // A complete preview and a cached directory must not bypass relocking.
            let mut changed = Key::new(&p, &p.metadata().unwrap(), 0);
            changed.modified += 1;
            assert!(passwords::get(&changed).is_none());
            assert_eq!(list_nested(&p, ""), Err(ErrorKind::ArchiveEncrypted));
            assert_eq!(
                preview_in(&f.0, &entry(&p, "a.txt"), PreviewType::Text, 5, &|| false),
                Err(Error::ArchiveEncrypted)
            );
            unlock(&p, &Secret::new("oriel-123".into()), || false).unwrap();
            fs::copy(encrypted_fixture("aes128.zip"), &p).unwrap();
            assert_eq!(needs_password(&p, || false).unwrap().as_deref(), Some(name));
        }
    }
}

#[test]
fn password_nested_layers() {
    let _guard = crate::archive::stable_code_page();
    for name in ["nested.zip", "nested-locked.zip"] {
        let p = encrypted_fixture(name);
        let uri = entry(&p, "aes256.zip/a.txt");
        if name == "nested-locked.zip" {
            assert_eq!(
                needs_password(&uri, || false).unwrap().as_deref(),
                Some(name)
            );
            unlock(&uri, &Secret::new("outer-456".into()), || false).unwrap();
        }
        assert_eq!(
            needs_password(&uri, || false).unwrap().as_deref(),
            Some("aes256.zip")
        );
        unlock(
            &entry(&p, "aes256.zip"),
            &Secret::new("oriel-123".into()),
            || false,
        )
        .unwrap();
        assert_eq!(needs_password(&uri, || false), Ok(None));
        assert_eq!(
            fs::read(stage_open_entry(&uri, || false).unwrap()).unwrap(),
            b"alpha"
        );
    }
}
