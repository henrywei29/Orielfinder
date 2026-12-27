use super::{
    super::{plan::Volumes, IndexId},
    *,
};
use oriel_core::test_root::TestDir;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

const LETTER: &str = r"Z:\资料";
const ROOT: &str = r"\\localhost\D$";
const SHARE: &str = r"\\localhost\D$\资料";

fn paths(folders: &[&str]) -> Vec<PathBuf> {
    folders.iter().map(PathBuf::from).collect()
}

fn options(directory: &Path, folders: Vec<PathBuf>) -> Options {
    Options {
        directory: directory.to_owned(),
        enabled: true,
        folders,
        excluded: vec![],
    }
}

/// An ordinary folder can be read like one on a server.
fn folder_with_a_file(dir: &TestDir, name: &str) -> PathBuf {
    let folder = dir.path().join(name);
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("entry.txt"), []).unwrap();
    folder
}

fn index_file(options: &Options, folder: &Path) -> PathBuf {
    options.directory.join(file_name(folder).unwrap())
}

fn wait_until(what: &str, done: impl Fn() -> bool) {
    let started = Instant::now();
    while !done() {
        assert!(started.elapsed() < Duration::from_secs(120), "{what}");
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_place_with_a_letter_and_as_a_share_is_indexed_once() {
    let real = Some(PathBuf::from(r"\\LOCALHOST\d$\资料\"));
    let real_folders = RealFolders::from([(LETTER.into(), real)]);
    for folders in [[LETTER, SHARE], [SHARE, LETTER]] {
        let chosen = outermost_folders(&paths(&folders), &real_folders);
        assert_eq!(chosen, paths(&[LETTER]));
    }
}

#[test]
fn nested_shares_keep_the_outer_folder_in_either_order() {
    for folders in [[ROOT, SHARE], [SHARE, ROOT]] {
        let chosen = outermost_folders(&paths(&folders), &RealFolders::new());
        assert_eq!(chosen, paths(&[ROOT]));
    }
}

#[test]
fn a_letter_inside_a_share_gives_way_to_the_share() {
    let real = RealFolders::from([(LETTER.into(), Some(r"\\LOCALHOST\d$\资料\".into()))]);
    let chosen = outermost_folders(&paths(&[LETTER, ROOT]), &real);
    assert_eq!(chosen, paths(&[ROOT]));
}

#[test]
fn a_share_inside_a_mapped_folder_keeps_the_letter() {
    let real = RealFolders::from([(LETTER.into(), Some(SHARE.into()))]);
    let chosen = outermost_folders(&paths(&[r"\\localhost\D$\资料\工作", LETTER]), &real);
    assert_eq!(chosen, paths(&[LETTER]));
}

#[test]
fn three_levels_of_shares_need_only_the_outermost_index() {
    let folders = paths(&[r"\\localhost\D$\资料\工作", ROOT, SHARE]);
    let chosen = outermost_folders(&folders, &RealFolders::new());
    assert_eq!(chosen, paths(&[ROOT]));
}

#[test]
fn a_shared_name_prefix_does_not_make_a_folder_a_parent() {
    let folders = paths(&[SHARE, r"\\localhost\D$\资料2"]);
    assert_eq!(outermost_folders(&folders, &RealFolders::new()), folders);
}

#[test]
fn a_letter_waits_for_its_real_folder_and_holds_up_no_other_place() {
    let both = paths(&[LETTER, SHARE]);
    assert_eq!(
        outermost_folders(&both, &RealFolders::new()),
        paths(&[SHARE])
    );
    let unknown = RealFolders::from([(LETTER.into(), None)]);
    assert_eq!(outermost_folders(&both, &unknown), both);
    // Alone it cannot be the same as another one.
    let alone = paths(&[LETTER]);
    assert_eq!(outermost_folders(&alone, &RealFolders::new()), alone);
}

#[test]
fn unresolved_letters_keep_their_own_selections() {
    let root = r"Z:\";
    let other = r"Y:\资料";
    let unknown = RealFolders::from([
        (root.into(), None),
        (LETTER.into(), None),
        (other.into(), None),
    ]);
    let nested = paths(&[root, LETTER]);
    assert_eq!(outermost_folders(&nested, &unknown), paths(&[root]));
    let separate = paths(&[root, other]);
    assert_eq!(outermost_folders(&separate, &unknown), separate);
}

#[test]
fn a_failed_lookup_keeps_a_known_mapping_until_the_letter_moves() {
    let both = paths(&[SHARE, LETTER]);
    let mut known = RealFolders::new();
    remember_mapping(&mut known, LETTER.into(), None);
    assert_eq!(outermost_folders(&both, &known), paths(&[LETTER, SHARE]));
    remember_mapping(&mut known, LETTER.into(), Some(SHARE.into()));
    remember_mapping(&mut known, LETTER.into(), None);
    assert_eq!(outermost_folders(&both, &known), paths(&[LETTER]));
    remember_mapping(&mut known, LETTER.into(), Some(Path::new(ROOT).join("new")));
    assert_eq!(outermost_folders(&both, &known), paths(&[LETTER, SHARE]));
}

#[test]
fn file_names_hide_the_place_and_differ_for_each_folder() {
    let name = |folder: &str| file_name(Path::new(folder)).unwrap();
    let file = name(r"\\localhost\D$\a");
    assert!(is_network_file(Path::new(&file)));
    assert!(!file.contains("localhost"));
    assert_eq!(file, name(r"\\LOCALHOST\d$/A\"));
    assert_ne!(file, name(r"\\localhost\D$\b"));
    for other in [
        "net-unrelated.bin",
        "net-1234567890abcdef.txt",
        "1234567890abcdef.bin",
        "000000ab.bin",
    ] {
        assert!(!is_network_file(Path::new(other)), "{other}");
    }
}

#[test]
fn a_letter_that_is_still_asked_for_keeps_its_file() {
    let dir = TestDir::new("imp019-indexes", "pending-mapping");
    let indexes = Indexes::new(Box::new(|_| {}));
    let mut options = options(dir.path(), paths(&[LETTER, SHARE]));
    options.enabled = false;
    let kept = index_file(&options, Path::new(LETTER));
    let removed = index_file(&options, Path::new(r"\\localhost\D$\old"));
    let half_written = removed.with_extension("tmp");
    for file in [&kept, &removed, &half_written] {
        fs::write(file, []).unwrap();
    }
    let mut running = Running::default();
    running
        .update(&indexes, &options, &RealFolders::new())
        .unwrap();
    assert!(kept.exists());
    assert!(!removed.exists());
    assert!(!half_written.exists());
}

#[test]
fn a_selected_alias_keeps_its_cache_when_the_letter_can_be_resolved_again() {
    let dir = TestDir::new("imp019-indexes", "alias-cache");
    let indexes = Indexes::new(Box::new(|_| {}));
    let mut options = options(dir.path(), paths(&[LETTER, SHARE]));
    options.enabled = false;
    let letter = index_file(&options, Path::new(LETTER));
    let share = index_file(&options, Path::new(SHARE));
    fs::write(&letter, []).unwrap();
    fs::write(&share, []).unwrap();
    let mut running = Running::default();
    for real in [None, Some(SHARE.into()), None] {
        let found = RealFolders::from([(LETTER.into(), real)]);
        running.update(&indexes, &options, &found).unwrap();
        assert!(letter.exists() && share.exists());
    }
    options.folders.pop();
    running
        .update(&indexes, &options, &RealFolders::new())
        .unwrap();
    assert!(letter.exists() && !share.exists());
}

#[test]
fn removing_the_outer_folder_reopens_the_saved_inner_index() {
    let dir = TestDir::new("imp019-indexes", "nested-shares");
    let outer = dir.path().join("outer");
    fs::create_dir(&outer).unwrap();
    let inner = folder_with_a_file(&dir, r"outer\inner");
    let real = RealFolders::from([
        (outer.clone(), Some(ROOT.into())),
        (inner.clone(), Some(SHARE.into())),
    ]);
    let indexes = Indexes::new(Box::new(|_| {}));
    let mut running = Running::default();
    let mut options = options(dir.path(), vec![inner.clone()]);
    let file = index_file(&options, &inner);
    let slot = indexes.slot_named(&file_name(&inner).unwrap());
    running.update(&indexes, &options, &real).unwrap();
    wait_until("the saved inner index", || file.exists());

    options.folders.push(outer.clone());
    running.update(&indexes, &options, &real).unwrap();
    let parent = indexes.slot_named(&file_name(&outer).unwrap());
    assert_eq!(indexes.ids(), [IndexId::MAIN, parent.id()]);
    assert!(slot.service().is_none());
    assert!(file.exists());

    // With the folder unreachable, only the saved index can supply the name.
    fs::rename(&inner, outer.join("offline")).unwrap();
    options.folders.pop();
    running.update(&indexes, &options, &real).unwrap();
    assert_eq!(indexes.ids(), [IndexId::MAIN, slot.id()]);
    assert!(file.exists());
    wait_until("the saved names of the inner folder", || {
        let snapshot = slot.service().and_then(|service| service.snapshot());
        snapshot.is_some_and(|index| {
            index
                .query_subtree(&inner, true, 10)
                .iter()
                .any(|row| row.name.as_str() == "entry.txt")
        })
    });
    indexes.stop();
}

#[test]
fn removing_a_place_deletes_only_its_own_index() {
    let dir = TestDir::new("imp019-indexes", "forget-network");
    let indexes = Indexes::new(Box::new(|_| {}));
    let drive_file = dir.path().join("000000ab.bin");
    let drive = indexes.add(
        "000000ab.bin",
        IndexConfig {
            roots: Some(vec![]),
            file: drive_file.clone(),
            ..Default::default()
        },
    );
    let (first, second) = (
        folder_with_a_file(&dir, "first"),
        folder_with_a_file(&dir, "second"),
    );
    let mut options = options(dir.path(), vec![first.clone(), second.clone()]);
    let real_folders = RealFolders::from([(first.clone(), None), (second.clone(), None)]);
    let mut running = Running::default();
    running.update(&indexes, &options, &real_folders).unwrap();
    let slot = |folder: &Path| indexes.slot_named(&file_name(folder).unwrap());
    wait_until("not all indexes got ready", || {
        drive_file.exists()
            && [&first, &second].iter().all(|folder| {
                index_file(&options, folder).exists() && slot(folder).service().is_some()
            })
    });
    let kept = slot(&second).service().unwrap();
    assert!(kept.snapshot().unwrap().is_network());

    options.folders = vec![second.clone()];
    running.update(&indexes, &options, &real_folders).unwrap();
    assert!(!index_file(&options, &first).exists());
    assert!(slot(&first).service().is_none());
    assert!(index_file(&options, &second).exists());
    assert!(Arc::ptr_eq(&kept, &slot(&second).service().unwrap()));
    assert!(drive_file.exists());
    assert_eq!(indexes.ids(), [IndexId::MAIN, drive, slot(&second).id()]);
    indexes.stop();
}

#[test]
fn switching_the_indexes_off_keeps_the_files_and_other_exclusions_start_them_anew() {
    let dir = TestDir::new("imp019-indexes", "switch-network");
    let indexes = Indexes::new(Box::new(|_| {}));
    let folder = folder_with_a_file(&dir, "docs");
    let mut options = options(dir.path(), vec![folder.clone()]);
    let mut running = Running::default();
    let file = index_file(&options, &folder);
    let slot = indexes.slot_named(&file_name(&folder).unwrap());
    let mut update = |options: &Options| {
        running
            .update(&indexes, options, &RealFolders::new())
            .unwrap()
    };
    update(&options);
    wait_until("the first index", || {
        file.exists() && slot.service().is_some()
    });
    let first = slot.service().unwrap();

    options.excluded = vec![dir.path().join("elsewhere")];
    update(&options);
    wait_until("the index with other exclusions", || {
        let service = slot.service();
        service.is_some_and(|service| !Arc::ptr_eq(&service, &first))
    });

    options.enabled = false;
    update(&options);
    assert!(slot.service().is_none());
    assert!(file.exists());
}

#[test]
fn the_cleaning_of_the_drives_leaves_the_files_of_shares_alone() {
    let dir = TestDir::new("imp019-indexes", "network-retention");
    let file = dir.path().join(file_name(Path::new(SHARE)).unwrap());
    let now = std::time::SystemTime::now();
    let long_ago = now - Duration::from_secs(400 * 86400);
    let written = fs::File::create(&file).unwrap();
    written.set_modified(long_ago).unwrap();
    for purge in [false, true] {
        super::super::cache::maintain(dir.path(), &Volumes::new(), purge, now);
        assert!(file.exists());
    }
}
