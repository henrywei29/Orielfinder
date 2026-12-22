//! 7z and RAR browsing through the shipped engine DLL.
use super::*;
use crate::archive::{
    list_subtree_for_search, native_summary, stable_code_page, unpacked, ArchiveProvider,
};
use crate::{route::Provider, CancellationToken, ErrorKind, LoadOptions};
use std::{cell::Cell, sync::Mutex};

/// The kept files are process-wide, so these tests take turns.
static TURN: Mutex<()> = Mutex::new(());
struct Fixture {
    dir: oriel_core::test_root::TestDir,
    _page: std::sync::RwLockReadGuard<'static, ()>,
    _turn: std::sync::MutexGuard<'static, ()>,
}
impl Fixture {
    /// None where the vendored engine is not checked out.
    fn new() -> Option<Self> {
        let turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let page = stable_code_page();
        unpacked::release();
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        root.join("vendor/otterzip/x64/otterzip_ffi.dll")
            .is_file()
            .then(|| Self {
                dir: oriel_core::test_root::TestDir::new("bug059", "native"),
                _page: page,
                _turn: turn,
            })
    }
    fn temp(&self) -> &Path {
        self.dir.path()
    }
    /// Staging folders left in the temp root, each with its number of files at any depth.
    fn staged(&self) -> Vec<usize> {
        fn files(dir: &Path) -> usize {
            fs::read_dir(dir)
                .unwrap()
                .flatten()
                .map(|e| {
                    if e.path().is_dir() {
                        files(&e.path())
                    } else {
                        1
                    }
                })
                .sum()
        }
        let mut found: Vec<_> = fs::read_dir(self.temp())
            .unwrap()
            .flatten()
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with(CURRENT.archive_staging_prefix)
            })
            .map(|e| files(&e.path()))
            .collect();
        found.sort_unstable();
        found
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        unpacked::release();
    }
}
fn seven(name: &str) -> PathBuf {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(r"tests\fixtures\7z");
    path.join(name)
}
/// Ready-made samples kept outside the repository; RAR files are never created here.
fn rar(name: &str) -> Option<PathBuf> {
    if !Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/otterzip/x64/otterzip_ffi.dll")
        .is_file()
    {
        return None;
    }
    let path = Path::new(oriel_core::test_root::ROOT).join(r"fixtures\m8-rar");
    Some(path.join(name)).filter(|p| p.is_file())
}
fn entry(archive: &Path, inner: &str) -> PathBuf {
    format!("archive://{}/{inner}", archive.display()).into()
}
fn list(archive: &Path, inner: &str) -> Result<Vec<crate::Entry>, ErrorKind> {
    let location = archive_location(&entry(archive, inner)).expect("a browsable location");
    ArchiveProvider
        .list(
            &location,
            LoadOptions::default(),
            &CancellationToken::default(),
            1,
        )
        .map(|l| l.unwrap().entries)
        .map_err(|e| e.kind)
}
fn names(archive: &Path, inner: &str) -> Vec<String> {
    let rows = list(archive, inner).unwrap();
    rows.iter().map(crate::Entry::name_string).collect()
}
fn open(f: &Fixture, archive: &Path, inner: &str) -> Result<Vec<u8>, Error> {
    open_in(f.temp(), &entry(archive, inner), &|| false).map(|p| fs::read(p).unwrap())
}
const FILES: [(&str, &[u8]); 5] = [
    ("a.txt", b"alpha"),
    ("b.txt", b"bravo-bravo"),
    ("empty.txt", b""),
    ("子文件夹/中文.txt", b"charlie"),
    ("子文件夹/深/d.md", b"delta!"),
];

#[test]
fn archive_search_scope_uses_the_index_for_folders_and_errors() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let _page = stable_code_page();
    if !Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/otterzip/x64/otterzip_ffi.dll")
        .is_file()
    {
        return;
    }
    let token = CancellationToken::default();
    let search = |name: &str, from_root| {
        crate::archive::search_scope(&seven(name), "子文件夹/深", from_root, true, &token)
    };
    let (folder, files) = search("solid.7z", false).unwrap();
    assert_eq!(folder, "子文件夹/深");
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].size, 6);
    let (root, files) = search("solid.7z", true).unwrap();
    assert_eq!(root, "");
    assert_eq!(files.len(), 8);
    for name in ["encrypted.7z", "encrypted-names.7z"] {
        assert_eq!(
            search(name, true).err().unwrap().kind,
            ErrorKind::ArchiveEncrypted
        );
    }
}

#[test]
fn nested_archive_zip_contains_seven_zip() {
    let Some(f) = Fixture::new() else { return };
    let path = f.temp().join("outer.zip");
    let mut writer = oriel_archive::ZipWriter::new(File::create(&path).unwrap());
    for name in ["solid.7z", "encrypted.7z", "encrypted-names.7z"] {
        writer
            .file(name, (33, 0), &mut File::open(seven(name)).unwrap(), |_| {
                Ok(())
            })
            .unwrap();
    }
    writer.finish().unwrap();
    assert_eq!(names(&path, "solid.7z/子文件夹"), ["深", "中文.txt"]);
    assert_eq!(
        open(&f, &path, "solid.7z/子文件夹/中文.txt").unwrap(),
        b"charlie"
    );
    for name in ["encrypted.7z", "encrypted-names.7z"] {
        assert_eq!(list(&path, name), Err(ErrorKind::ArchiveEncrypted));
    }
}

#[test]
fn nested_archive_seven_zip_contains_zip() {
    let Some(f) = Fixture::new() else { return };
    let inner = f.temp().join("inner.zip");
    let mut writer = oriel_archive::ZipWriter::new(File::create(&inner).unwrap());
    writer
        .file("a.txt", (33, 0), &mut &b"alpha"[..], |_| Ok(()))
        .unwrap();
    writer.finish().unwrap();
    let tool = Path::new(r"C:\Program Files\7-Zip\7z.exe");
    if !tool.is_file() {
        return;
    }
    let result = std::process::Command::new(tool)
        .current_dir(f.temp())
        .args(["a", "-t7z", "outer.7z", "inner.zip"])
        .output()
        .unwrap();
    assert!(result.status.success());
    let outer = f.temp().join("outer.7z");
    assert_eq!(names(&outer, "inner.zip"), ["a.txt"]);
    assert_eq!(open(&f, &outer, "inner.zip/a.txt").unwrap(), b"alpha");
}

#[test]
fn seven_zip_lists_folders_like_a_zip() {
    let Some(_f) = Fixture::new() else { return };
    for name in ["solid.7z", "blocks.7z"] {
        let path = seven(name);
        assert_eq!(
            names(&path, ""),
            ["子文件夹", "空文件夹", "a.txt", "b.txt", "empty.txt"],
            "{name}"
        );
        assert_eq!(names(&path, "子文件夹"), ["深", "中文.txt"]);
        assert_eq!(names(&path, "子文件夹/深"), ["d.md"]);
        assert!(names(&path, "空文件夹").is_empty());
        assert_eq!(list(&path, "没有"), Err(ErrorKind::FolderNotFound));
        let rows = list(&path, "").unwrap();
        assert!(rows[0].is_dir() && !rows[2].is_dir());
        assert_eq!(rows[3].size, 11);
        // 2024-05-06 07:08:10 UTC.
        assert_eq!(rows[2].modified, 133_594_528_900_000_000);
        let found =
            list_subtree_for_search(&path, "", true, &CancellationToken::default()).unwrap();
        assert_eq!(found.len(), 8);
        let summary = native_summary(&path, || false).unwrap();
        assert_eq!((summary.files, summary.folders), (5, 3));
        assert_eq!(summary.original, 29);
    }
}
#[test]
fn every_entry_of_a_solid_seven_zip_opens_with_its_own_content() {
    let Some(f) = Fixture::new() else { return };
    for name in ["blocks.7z", "solid.7z"] {
        let path = seven(name);
        for (inner, data) in FILES {
            assert_eq!(
                open(&f, &path, inner).as_deref(),
                Ok(data),
                "{name} {inner}"
            );
        }
        // Every entry of its own block is read alone; the solid one was unpacked once.
        let kept = if name == "solid.7z" { vec![5] } else { vec![] };
        assert_eq!(f.staged(), kept, "{name}");
    }
    // Reading back needs neither the engine nor the archive any more.
    let index = Source::read(
        File::open(seven("solid.7z")).unwrap(),
        &seven("solid.7z"),
        code_page(),
        &|| false,
    )
    .unwrap();
    let node = index.index.node(index.index.entry("b.txt").unwrap());
    assert!(!direct(node));
    assert!(unpacked::covers(&index.key, &[node], &|| false));
    unpacked::release();
    assert!(f.staged().is_empty());
}
#[test]
fn a_solid_entry_stops_early_first_and_unpacks_the_rest_on_the_next_miss() {
    let Some(f) = Fixture::new() else { return };
    let path = seven("solid.7z");
    assert_eq!(open(&f, &path, "b.txt").as_deref(), Ok(&b"bravo-bravo"[..]));
    let first = f.staged();
    assert_eq!(first.len(), 1);
    assert!(first[0] < 5, "{first:?}");
    assert_eq!(open(&f, &path, "子文件夹/深/d.md").unwrap(), b"delta!");
    assert_eq!(f.staged(), [5]);
    // Another archive takes its place.
    let other = seven("collision.7z");
    let _ = open(&f, &other, "A.TXT");
    assert_eq!(f.staged().len(), 1);
}
#[test]
fn copying_out_of_a_seven_zip_keeps_the_tree() {
    let Some(f) = Fixture::new() else { return };
    for name in ["solid.7z", "blocks.7z"] {
        let path = seven(name);
        let picked =
            ["子文件夹", "b.txt", "empty.txt", "空文件夹", "没有"].map(|s| entry(&path, s));
        let out = materialize_in(f.temp(), &picked, &|| false).unwrap();
        let leaves: Vec<_> = out
            .iter()
            .map(|p| p.file_name().unwrap().to_str().unwrap())
            .collect();
        assert_eq!(
            leaves,
            ["子文件夹", "b.txt", "empty.txt", "空文件夹"],
            "{name}"
        );
        assert_eq!(fs::read(out[0].join("中文.txt")).unwrap(), b"charlie");
        assert_eq!(fs::read(out[0].join(r"深\d.md")).unwrap(), b"delta!");
        assert_eq!(fs::read(&out[1]).unwrap(), b"bravo-bravo");
        assert_eq!(fs::read(&out[2]).unwrap(), b"");
        assert_eq!(fs::read_dir(&out[3]).unwrap().count(), 0);
        unpacked::release();
        // Only the exported files stay, without a second copy of the archive.
        assert_eq!(f.staged(), [4], "{name}");
        fs::remove_dir_all(out[0].parent().unwrap()).unwrap();
    }
}
#[test]
fn a_large_batch_from_a_solid_archive_decodes_once() {
    let Some(f) = Fixture::new() else { return };
    let path = seven("solid.7z");
    let mut source =
        Source::read(File::open(&path).unwrap(), &path, code_page(), &|| false).unwrap();
    let ids: Vec<_> = FILES
        .iter()
        .map(|(inner, _)| source.index.entry(inner).unwrap())
        .collect();
    source.prepare(&ids, f.temp(), &|| false).unwrap();
    let batch = source.batch.as_ref().unwrap();
    for (id, (inner, data)) in ids.iter().zip(FILES).filter(|(_, (_, d))| !d.is_empty()) {
        let file = batch.file(source.index.node(*id)).expect(inner);
        assert_eq!(fs::read(file).unwrap(), data);
    }
    drop(source);
    assert!(f.staged().is_empty());
}
#[test]
fn seven_zip_preview_properties_and_cancel() {
    let Some(f) = Fixture::new() else { return };
    let path = seven("solid.7z");
    let item = entry(&path, "子文件夹/中文.txt");
    let cancelled = preview_in(f.temp(), &item, PreviewType::Text, 7, &|| true);
    assert_eq!(cancelled, Err(Error::Cancelled));
    // Cancelled at any point on the way: nothing is published and the next try still works.
    let published = |dir: &Path| {
        fs::read_dir(dir.join(CURRENT.archive_open_dir))
            .into_iter()
            .flatten()
            .flatten()
            .any(|version| version.path().join(r"子文件夹\中文.txt").exists())
    };
    let mut stops = 0;
    loop {
        unpacked::release();
        let polls = Cell::new(0);
        let result = open_in(f.temp(), &item, &|| {
            polls.set(polls.get() + 1);
            polls.get() > stops
        });
        if result.is_ok() {
            break;
        }
        assert_eq!(result, Err(Error::Cancelled), "stopped at {stops}");
        assert!(!published(f.temp()), "stopped at {stops}");
        stops += 1;
    }
    assert!(published(f.temp()) && stops >= 5, "{stops}");
    let staged = preview_in(f.temp(), &item, PreviewType::Text, 7, &|| false).unwrap();
    assert_eq!(fs::read(staged.unwrap()).unwrap(), b"charlie");
    let of = |archive: &Path, inner| {
        let location = archive_location(&entry(archive, inner)).unwrap();
        let p = entry_properties(&location, || false).unwrap();
        (p.size, p.compressed, p.crc)
    };
    let crc = Some(oriel_archive::crc32(b"bravo-bravo"));
    assert_eq!(of(&path, "b.txt"), (11, None, crc));
    let (_, compressed, _) = of(&seven("blocks.7z"), "b.txt");
    assert_eq!(compressed, Some(15));
}
#[test]
fn unsafe_and_colliding_names_never_yield_another_file() {
    let Some(f) = Fixture::new() else { return };
    let collision = seven("collision.7z");
    assert_eq!(open(&f, &collision, "a.txt").unwrap(), b"alpha");
    assert!(open(&f, &collision, "A.TXT").is_err());
    let traversal = seven("traversal.7z");
    assert_eq!(open(&f, &traversal, "a.txt").unwrap(), b"alpha");
    assert!(open(&f, &traversal, "../evil.txt").is_err());
    let picked = [entry(&traversal, "..")];
    assert!(materialize_in(f.temp(), &picked, &|| false)
        .unwrap()
        .is_empty());
    assert!(!f.temp().join("evil.txt").exists());
    assert!(!f.temp().parent().unwrap().join("evil.txt").exists());
}
#[test]
fn native_failures_have_their_own_reason() {
    let Some(f) = Fixture::new() else { return };
    for name in ["encrypted.7z", "encrypted-names.7z"] {
        assert_eq!(list(&seven(name), ""), Err(ErrorKind::ArchiveEncrypted));
        assert_eq!(
            native_summary(&seven(name), || false),
            Err(ArchiveError::Encrypted)
        );
    }
    let bytes = fs::read(seven("solid.7z")).unwrap();
    for (name, data) in [
        ("short.7z", &bytes[..bytes.len() - 20]),
        ("text.7z", b"not an archive"),
        ("empty.rar", b""),
    ] {
        let path = f.temp().join(name);
        fs::write(&path, data).unwrap();
        assert_eq!(list(&path, ""), Err(ErrorKind::ArchiveCorrupt), "{name}");
    }
    // Damaged data under a sound directory: an error, not wrong bytes and not a hang.
    let mut damaged = bytes;
    damaged[40] ^= 0x55;
    let path = f.temp().join("damaged.7z");
    fs::write(&path, damaged).unwrap();
    assert!(open(&f, &path, "b.txt").is_err());
    let all = FILES.map(|(inner, _)| entry(&path, inner));
    let out = materialize_in(f.temp(), &all, &|| false).unwrap();
    // Entries ahead of the damage are still good.
    for file in &out {
        let leaf = file.file_name().unwrap().to_str().unwrap();
        let (_, data) = FILES.iter().find(|(inner, _)| *inner == leaf).unwrap();
        assert_eq!(fs::read(file).unwrap(), *data, "{leaf}");
    }
    assert!(!out.iter().any(|p| p.ends_with("b.txt")), "{out:?}");
    // Content decides: a ZIP that was renamed still opens.
    let zip = f.temp().join("renamed.7z");
    let mut writer = oriel_archive::ZipWriter::new(io::Cursor::new(Vec::new()));
    writer
        .file("x.txt", (33, 0), &mut &b"zip"[..], |_| Ok(()))
        .unwrap();
    fs::write(&zip, writer.finish().unwrap().into_inner()).unwrap();
    assert_eq!(names(&zip, ""), ["x.txt"]);
    assert_eq!(open(&f, &zip, "x.txt").unwrap(), b"zip");
}
#[test]
fn encrypted_rars_including_volumes_say_so() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let _page = stable_code_page();
    for name in [
        "enc-files.rar",
        "enc-solid-headers.rar",
        "rar4-enc.rar",
        "vol-enc.part2.rar",
    ] {
        let Some(path) = rar(name) else { continue };
        assert_eq!(list(&path, ""), Err(ErrorKind::ArchiveEncrypted), "{name}");
        assert_eq!(
            native_summary(&path, || false),
            Err(ArchiveError::Encrypted)
        );
    }
}

const PARTS: [&str; 3] = ["vol.part1.rar", "vol.part2.rar", "vol.part3.rar"];
const SOLID: [&str; 3] = ["vol-solid.rar", "vol-solid.r00", "vol-solid.r01"];
const CONTENT: [(&str, usize); 3] = [
    ("gürültü.bin", 150000),
    ("metin.txt", 135000),
    ("küçük.txt", 7),
];

fn read_rar(path: &Path, name: &str) -> Vec<u8> {
    let mut data = vec![];
    native::read(path, name, None, |bytes| {
        data.extend_from_slice(bytes);
        Ok::<_, Error>(())
    })
    .unwrap();
    data
}

#[test]
fn split_rar_lists_and_reads_whole_files_from_any_part() {
    let Some(first) = rar(PARTS[0]) else { return };
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let _page = stable_code_page();
    let src = Path::new(oriel_core::test_root::ROOT)
        .parent()
        .unwrap()
        .join("work/s3-fixes/ref/rustyfiles-1.3.2/crates/rf-archive/tests/data/volumes/src");
    for part in [PARTS[0], PARTS[1], PARTS[2], SOLID[0]] {
        let Some(path) = rar(part) else { continue };
        let summary = native_summary(&path, || false).unwrap();
        assert_eq!(summary.files, 3);
        assert_eq!(list(&path, "").unwrap().len(), 3);
        let source = Source::read(File::open(&path).unwrap(), &path, 0, &|| false).unwrap();
        for (name, size) in CONTENT {
            let node = source.index.node(source.index.entry(name).unwrap());
            assert_eq!(node.size, size as u64);
            assert_eq!(direct(node), part != SOLID[0] || name == CONTENT[0].0);
            let expected = if src.is_dir() {
                fs::read(src.join(name)).unwrap()
            } else {
                read_rar(&first, name)
            };
            assert_eq!(expected.len(), size);
            assert!(read_rar(&path, name) == expected, "{part}: {name}");
        }
    }
}

#[test]
fn split_rar_parallel_reads_and_extractions() {
    let (Some(part), Some(solid)) = (rar(PARTS[1]), rar(SOLID[0])) else {
        return;
    };
    let Some(f) = Fixture::new() else { return };
    let expected = CONTENT.map(|(name, size)| {
        let data = read_rar(&part, name);
        assert_eq!(data.len(), size);
        (name, data)
    });
    let temp = f.temp();
    std::thread::scope(|scope| {
        for worker in 0..4 {
            let expected = &expected;
            let path = if worker % 2 == 0 { &part } else { &solid };
            scope.spawn(move || {
                for round in 0..51 {
                    let dest = temp.join(format!("{worker}-{round}"));
                    fs::create_dir(&dest).unwrap();
                    assert!(read_rar(path, CONTENT[0].0) == expected[0].1);
                    assert_eq!(native::extract(path, &dest, &|_, _| false), Ok(3));
                    for (name, data) in expected {
                        assert!(fs::read(dest.join(name)).unwrap() == *data, "{name}");
                    }
                }
            });
        }
    });
}

#[test]
fn split_rar_missing_volume_and_retry() {
    if PARTS.iter().any(|name| rar(name).is_none()) {
        return;
    }
    let Some(f) = Fixture::new() else { return };
    for missing in PARTS {
        let dir = f.temp().join(missing);
        fs::create_dir(&dir).unwrap();
        for part in PARTS.into_iter().filter(|&p| p != missing) {
            fs::copy(rar(part).unwrap(), dir.join(part)).unwrap();
        }
        let path = dir.join(if missing == PARTS[0] {
            PARTS[1]
        } else {
            PARTS[0]
        });
        let error = ErrorKind::ArchiveMissingVolume;
        assert_eq!(list(&path, ""), Err(error), "{missing}");
        assert_eq!(
            native_summary(&path, || false),
            Err(ArchiveError::MultiDisk)
        );
        assert_eq!(open(&f, &path, "metin.txt"), Err(Error::Folder(error)));
        assert_eq!(
            preview_in(
                f.temp(),
                &entry(&path, "metin.txt"),
                PreviewType::Text,
                135000,
                &|| false
            ),
            Err(Error::Folder(error))
        );
        let member = entry(&path, "metin.txt");
        assert_eq!(
            materialize_in(f.temp(), std::slice::from_ref(&member), &|| false),
            Err(Error::Folder(error))
        );
        let other = rar(PARTS[0]).unwrap();
        assert_eq!(
            materialize_in(f.temp(), &[member, other.clone()], &|| false).unwrap(),
            [other]
        );
        fs::copy(rar(missing).unwrap(), dir.join(missing)).unwrap();
        assert_eq!(list(&path, "").unwrap().len(), 3);
        assert_eq!(open(&f, &path, "metin.txt").unwrap().len(), 135000);
        let files = CONTENT.map(|(name, _)| entry(&path, name));
        let staged = materialize_in(f.temp(), &files, &|| false).unwrap();
        assert_eq!(staged.len(), files.len());
        for (file, (name, _)) in staged.iter().zip(CONTENT) {
            assert!(fs::read(file).unwrap() == read_rar(&path, name));
        }
    }
}

#[test]
fn split_rar_nested_stages_only_siblings_and_reuses_them() {
    if PARTS.iter().chain(&SOLID).any(|name| rar(name).is_none()) {
        return;
    }
    let Some(f) = Fixture::new() else { return };
    let path = f.temp().join("outer.zip");
    let mut writer = oriel_archive::ZipWriter::new(File::create(&path).unwrap());
    for name in PARTS.into_iter().chain(SOLID) {
        writer
            .file(
                &format!("dir/{name}"),
                (33, 0),
                &mut File::open(rar(name).unwrap()).unwrap(),
                |_| Ok(()),
            )
            .unwrap();
    }
    for name in [
        "dir/vol-solid.s00",
        "dir/other.r00",
        "dir/vol.part4.zip",
        "dir/other.part4.rar",
        "else/vol.part4.rar",
    ] {
        writer
            .file(name, (33, 0), &mut &b"extra"[..], |_| Ok(()))
            .unwrap();
    }
    writer.finish().unwrap();
    let resolve = |part: &str, cancel: &dyn Fn() -> bool| {
        let mut sources = Sources::new(Some(f.temp()));
        sources
            .resolve(&path, &format!("dir/{part}"), Target::Folder, &cancel)
            .map(|(source, _)| source.path.clone())
    };
    let base = f.temp().join(CURRENT.archive_open_dir);
    let first_staged = || {
        fs::read_dir(&base).is_ok_and(|mut items| {
            items.any(|e| e.unwrap().path().join("dir").join(PARTS[1]).is_file())
        })
    };
    assert_eq!(resolve(PARTS[1], &first_staged), Err(Error::Cancelled));
    let selected = resolve(PARTS[1], &|| false).unwrap();
    let dir = selected.parent().unwrap();
    assert_eq!(fs::read_dir(dir).unwrap().count(), 3);
    let before = fs::metadata(&selected).unwrap().modified().unwrap();
    assert_eq!(resolve(PARTS[0], &|| false).unwrap(), dir.join(PARTS[0]));
    assert_eq!(fs::metadata(&selected).unwrap().modified().unwrap(), before);
    assert_eq!(resolve(SOLID[0], &|| false).unwrap(), dir.join(SOLID[0]));
    assert_eq!(fs::read_dir(dir).unwrap().count(), 7);
    assert!(dir.join("vol-solid.s00").is_file());
    assert!(!dir.parent().unwrap().join("else").exists());
    for part in [PARTS[1], SOLID[0]] {
        let member = format!("dir/{part}/{}", CONTENT[0].0);
        assert!(open(&f, &path, &member).unwrap() == read_rar(&rar(part).unwrap(), CONTENT[0].0));
        let text = entry(&path, &format!("dir/{part}/metin.txt"));
        let preview = preview_in(f.temp(), &text, PreviewType::Text, 135000, &|| false)
            .unwrap()
            .unwrap();
        assert!(fs::read(preview).unwrap() == read_rar(&rar(part).unwrap(), "metin.txt"));
    }
}
