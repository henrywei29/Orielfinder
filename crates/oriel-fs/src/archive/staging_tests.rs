use super::*;

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let build = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../build")
            .canonicalize()
            .unwrap();
        let dir = build.join(format!(
            "m83-staging-{}-{:08x}",
            std::process::id(),
            unique()
        ));
        fs::create_dir(&dir).unwrap();
        Self(dir)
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
        fs::remove_dir_all(&self.0).unwrap();
    }
}
fn entry(p: &Path, inner: &str) -> PathBuf {
    format!(
        "archive://{}/{inner}",
        p.display().to_string().trim_start_matches(r"\\?\")
    )
    .into()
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
    assert_eq!((props.size, props.compressed), (300_000, 300_000));
    assert_eq!(props.name, "entry.txt");
    assert!(!props.is_dir);
    assert!(props.modified > 0);
    assert_eq!(props.crc, oriel_archive::crc32(&data));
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
