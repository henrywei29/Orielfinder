use super::*;
use crate::test_root::TestDir;
use std::time::{Duration, Instant};

struct Fixture {
    dir: TestDir,
    store: FolderIconStore,
}

impl Fixture {
    fn new(name: &str) -> Self {
        let dir = TestDir::new("folder-icons", name);
        let store = open(dir.path());
        Self { dir, store }
    }
    fn file(&self) -> PathBuf {
        self.dir.path().join("folder-icons.json")
    }
    fn images(&self) -> Vec<String> {
        let folder = self.dir.path().join("folder-icons");
        let files = fs::read_dir(folder).into_iter().flatten().flatten();
        let mut names: Vec<_> = files
            .map(|file| file.file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }
    fn reopen(&self) -> FolderIconStore {
        open(self.dir.path())
    }
}

fn open(data: &Path) -> FolderIconStore {
    FolderIconStore::load(data.join("folder-icons.json"), data.join("folder-icons"))
}
fn paths<const N: usize>(paths: [&str; N]) -> [PathBuf; N] {
    paths.map(PathBuf::from)
}
fn preset(id: &str, color: FolderTagColor) -> FolderIcon {
    FolderIcon::Preset(presets::find(id).unwrap(), color)
}
fn emoji(text: &str) -> FolderIcon {
    FolderIcon::Emoji(Emoji::parse(text).unwrap())
}
fn moves<const N: usize>(pairs: [(&str, &str); N]) -> [(PathBuf, PathBuf); N] {
    pairs.map(|(old, new)| (old.into(), new.into()))
}

#[test]
fn every_kind_of_icon_survives_a_restart() {
    let f = Fixture::new("round-trip");
    assert!(f.store.is_empty() && f.store.load_error().is_none());
    assert!(!f.file().exists(), "loading creates nothing");

    let [work, games, drive, share, tools] = paths([
        r"D:\Work",
        r"D:\Games",
        r"C:\",
        r"\\nas\photos",
        r"D:\Tools",
    ]);
    let blue = preset("briefcase", FolderTagColor::Blue);
    let plain = preset("folder", FolderTagColor::None);
    f.store
        .set_icon(&[work.clone(), share.clone()], &blue)
        .unwrap();
    f.store
        .set_icon(std::slice::from_ref(&drive), &plain)
        .unwrap();
    f.store
        .set_icon(std::slice::from_ref(&games), &emoji("🎮"))
        .unwrap();
    f.store
        .set_image(std::slice::from_ref(&tools), b"an icon")
        .unwrap();

    let saved: Value = serde_json::from_slice(&fs::read(f.file()).unwrap()).unwrap();
    let image = f.images().pop().unwrap();
    assert_eq!(
        saved,
        json!({ "Version": 1, "Icons": {
            r"D:\Work": { "Preset": "briefcase", "Color": "Blue" },
            r"\\nas\photos\": { "Preset": "briefcase", "Color": "Blue" },
            r"C:\": { "Preset": "folder" },
            r"D:\Games": { "Emoji": "🎮" },
            r"D:\Tools": { "Image": image },
        }})
    );
    for store in [&f.store, &f.reopen()] {
        assert_eq!(store.icon_of(&work), Some(blue.clone()));
        assert_eq!(store.icon_of(&share), Some(blue.clone()));
        assert_eq!(store.icon_of(&drive), Some(plain.clone()));
        assert_eq!(store.icon_of(&games), Some(emoji("🎮")));
        let Some(FolderIcon::Image(name)) = store.icon_of(&tools) else {
            panic!("no image");
        };
        assert_eq!(fs::read(store.image_path(&name)).unwrap(), b"an icon");
    }
}

#[test]
fn one_folder_has_one_icon_however_its_path_is_written() {
    let f = Fixture::new("spelling");
    let [upper, lower, neighbour, inside] =
        paths([r"D:\Work", "d:/WORK/./", r"D:\Work2", r"D:\Work\Old"]);
    f.store
        .set_icon(std::slice::from_ref(&upper), &emoji("📁"))
        .unwrap();
    assert_eq!(f.store.icon_of(&lower), Some(emoji("📁")));
    assert_eq!(f.store.icon_of(&neighbour), None);
    assert_eq!(f.store.icon_of(&inside), None);

    f.store
        .set_icon(std::slice::from_ref(&lower), &emoji("🎵"))
        .unwrap();
    assert_eq!(f.store.icon_of(&upper), Some(emoji("🎵")));
    assert!(!f.store.reset(&[neighbour, inside]).unwrap());
    assert!(f.store.reset(&[upper]).unwrap());
    assert!(f.store.is_empty() && f.reopen().is_empty());
}

#[test]
fn a_file_it_cannot_read_is_never_overwritten() {
    let f = Fixture::new("damaged");
    for content in [
        "",
        "not json",
        r#"{"Version":2,"Icons":{}}"#,
        r#"{"Version":1,"Icons":{},"More":1}"#,
        r#"{"Version":1,"Icons":{},"Icons":{}}"#,
        r#"{"Version":1,"Icons":{"D:\\a":{"Preset":"from-the-future"}}}"#,
        r#"{"Version":1,"Icons":{"D:\\a":{"Preset":"folder","Color":"Pink"}}}"#,
        r#"{"Version":1,"Icons":{"D:\\a":{"Preset":"folder","Emoji":"🎮"}}}"#,
        r#"{"Version":1,"Icons":{"D:\\a":{"Preset":"folder","Preset":"star"}}}"#,
        r#"{"Version":1,"Icons":{"D:\\a":{"Emoji":"games"}}}"#,
        r#"{"Version":1,"Icons":{"D:\\a":{"Image":"..\\settings.json"}}}"#,
        r#"{"Version":1,"Icons":{"D:\\a":{"Preset":"folder"},"d:/A":{"Preset":"star"}}}"#,
        r#"{"Version":1,"Icons":{"relative":{"Preset":"folder"}}}"#,
    ] {
        fs::write(f.file(), content).unwrap();
        let store = f.reopen();
        assert!(store.load_error().is_some(), "{content}");
        assert!(store.is_empty());
        let place = paths([r"D:\a"]);
        assert!(store.set_icon(&place, &emoji("🎮")).is_err());
        assert!(store.set_image(&place, b"icon").is_err());
        assert!(store.reset(&place).is_err());
        assert!(store.move_paths(&moves([(r"D:\a", r"D:\b")])).is_err());
        assert_eq!(fs::read_to_string(f.file()).unwrap(), content);
        assert!(f.images().is_empty());
    }
}

#[test]
fn damage_that_appears_while_running_stops_further_changes() {
    let f = Fixture::new("late-damage");
    let place = paths([r"D:\a"]);
    f.store.set_icon(&place, &emoji("🎮")).unwrap();
    fs::write(f.file(), "damaged").unwrap();
    assert!(f.store.set_icon(&place, &emoji("🎵")).is_err());
    assert!(f.store.load_error().is_some());
    assert_eq!(f.store.icon_of(&place[0]), None);
    assert_eq!(fs::read(f.file()).unwrap(), b"damaged");
}

#[test]
fn a_change_keeps_what_another_window_process_saved() {
    let f = Fixture::new("two-stores");
    let other = f.reopen();
    let [a, b] = paths([r"D:\a", r"D:\b"]);
    other
        .set_icon(std::slice::from_ref(&a), &emoji("🎮"))
        .unwrap();
    f.store
        .set_icon(std::slice::from_ref(&b), &emoji("🎵"))
        .unwrap();
    assert_eq!(f.store.icon_of(&a), Some(emoji("🎮")));
    assert_eq!(f.reopen().icon_of(&a), Some(emoji("🎮")));
}

#[test]
fn icons_follow_a_moved_folder_and_everything_inside() {
    let f = Fixture::new("move");
    let icons = [
        (r"D:\Old", "🎮"),
        (r"D:\Old\Deep\Child", "🎵"),
        (r"D:\Old2", "📷"),
    ];
    for (path, icon) in icons {
        f.store.set_icon(&paths([path]), &emoji(icon)).unwrap();
    }
    let changed = f.store.move_paths(&moves([(r"d:\OLD", r"E:\New\Name")]));
    assert_eq!(changed, Ok(true));
    for store in [&f.store, &f.reopen()] {
        let icon = |path: &str| store.icon_of(Path::new(path));
        assert_eq!(icon(r"E:\New\Name"), Some(emoji("🎮")));
        assert_eq!(icon(r"E:\New\Name\Deep\Child"), Some(emoji("🎵")));
        assert_eq!(icon(r"D:\Old2"), Some(emoji("📷")));
        assert_eq!(icon(r"D:\Old"), None);
        assert_eq!(icon(r"D:\Old\Deep\Child"), None);
    }
    let unrelated = moves([(r"D:\Nothing", r"D:\Here"), ("archive://a", r"D:\b")]);
    assert_eq!(f.store.move_paths(&unrelated), Ok(false));
}

#[test]
fn folders_that_swap_names_swap_icons() {
    let f = Fixture::new("swap");
    let [a, b] = paths([r"D:\a", r"D:\b"]);
    f.store
        .set_icon(std::slice::from_ref(&a), &emoji("🎮"))
        .unwrap();
    f.store
        .set_icon(std::slice::from_ref(&b), &emoji("🎵"))
        .unwrap();
    f.store
        .move_paths(&moves([(r"D:\a", r"D:\b"), (r"D:\b", r"D:\a")]))
        .unwrap();
    assert_eq!(f.store.icon_of(&a), Some(emoji("🎵")));
    assert_eq!(f.store.icon_of(&b), Some(emoji("🎮")));
}

#[test]
fn a_drive_cannot_move() {
    let f = Fixture::new("drive");
    f.store
        .set_icon(&paths([r"D:\", r"D:\a"]), &emoji("🎮"))
        .unwrap();
    assert_eq!(f.store.move_paths(&moves([(r"D:\", r"E:\x")])), Ok(false));
    assert_eq!(f.store.icon_of(Path::new(r"D:\a")), Some(emoji("🎮")));
}

#[test]
fn server_folders_keep_their_icon_but_not_the_user_name() {
    let f = Fixture::new("server");
    let [with_user, without_user, renamed] = paths([
        "sftp://secret-user@Example.com/Docs/A b/",
        "sftp://example.com:22/Docs/A%20b",
        "sftp://secret-user@example.com/Docs/New",
    ]);
    f.store
        .set_icon(std::slice::from_ref(&with_user), &emoji("🎮"))
        .unwrap();
    let saved = fs::read_to_string(f.file()).unwrap();
    assert!(!saved.contains("secret-user"), "{saved}");
    let reopened = f.reopen();
    assert_eq!(reopened.icon_of(&with_user), Some(emoji("🎮")));
    assert_eq!(reopened.icon_of(&without_user), Some(emoji("🎮")));
    let other_case = Path::new("sftp://example.com/docs/a%20b");
    assert_eq!(
        reopened.icon_of(other_case),
        None,
        "servers tell case apart"
    );

    let child = paths(["sftp://example.com/Docs/A%20b/c%23"]);
    reopened.set_icon(&child, &emoji("🎵")).unwrap();
    assert_eq!(
        reopened.move_paths(&[(with_user, renamed.clone())]),
        Ok(true)
    );
    assert_eq!(reopened.icon_of(&renamed), Some(emoji("🎮")));
    let moved_child = Path::new("sftp://example.com/Docs/New/c%23");
    assert_eq!(reopened.icon_of(moved_child), Some(emoji("🎵")));
}

#[test]
fn only_places_that_hold_files_can_have_an_icon() {
    for good in [
        r"C:\",
        r"D:\a",
        r"\\nas\share",
        "ftp://host/",
        "sftp://u@h/x",
    ] {
        assert!(can_have_icon(Path::new(good)), "{good}");
    }
    for bad in [
        "",
        "relative",
        r"\\nas",
        "::home::",
        "labels://Red",
        r"archive://D:\a.zip",
        "https://example.com",
    ] {
        assert!(!can_have_icon(Path::new(bad)), "{bad}");
    }
    let f = Fixture::new("places");
    let mixed = paths([r"D:\a", "labels://Red"]);
    assert!(f.store.set_icon(&mixed, &emoji("🎮")).is_err());
    assert!(!f.file().exists(), "all of them or none");
}

#[test]
fn an_unreachable_server_does_not_delay_a_change() {
    let f = Fixture::new("offline");
    let place = paths([r"\\oriel-no-such-server\share\folder"]);
    let start = Instant::now();
    f.store.set_icon(&place, &emoji("🎮")).unwrap();
    f.store
        .move_paths(&[(place[0].clone(), place[0].with_file_name("new"))])
        .unwrap();
    assert!(start.elapsed() < Duration::from_secs(1));
}

#[test]
fn equal_images_are_kept_once_and_unused_ones_are_deleted() {
    let f = Fixture::new("images");
    let [a, b, c] = paths([r"D:\a", r"D:\b", r"D:\c"]);
    f.store.set_image(std::slice::from_ref(&a), b"one").unwrap();
    let one = f.images();
    assert_eq!(one.len(), 1);
    f.store.set_image(&[b.clone(), c], b"one").unwrap();
    assert_eq!(f.images(), one, "the same contents once");

    let folder = f.dir.path().join("folder-icons");
    fs::write(folder.join("notes.txt"), "mine").unwrap();
    f.store.reset(std::slice::from_ref(&a)).unwrap();
    assert!(f.images().contains(&one[0]), "still used by the others");
    f.store
        .set_image(&[b, PathBuf::from(r"D:\c")], b"two")
        .unwrap();
    let left = f.images();
    assert_eq!(left.len(), 2, "{left:?}");
    assert!(left.contains(&"notes.txt".into()) && !left.contains(&one[0]));
}

#[test]
fn a_failed_save_keeps_the_old_icons_and_their_images() {
    let f = Fixture::new("failed-save");
    let place = paths([r"D:\a"]);
    f.store.set_image(&place, b"one").unwrap();
    let old = f.store.icon_of(&place[0]);
    let kept = f.images();
    let mut permissions = fs::metadata(f.file()).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(f.file(), permissions.clone()).unwrap();

    let result = f.store.set_icon(&place, &emoji("🎮"));

    #[allow(clippy::permissions_set_readonly_false)]
    permissions.set_readonly(false);
    fs::set_permissions(f.file(), permissions).unwrap();
    assert!(result.is_err());
    assert_eq!(f.images(), kept);
    assert_eq!(f.store.icon_of(&place[0]), old);
    assert_eq!(f.reopen().icon_of(&place[0]), old);
}

#[test]
fn a_damaged_copy_of_an_image_is_repaired() {
    let f = Fixture::new("repair");
    let place = paths([r"D:\a"]);
    f.store.set_image(&place, b"one").unwrap();
    let copy = f.dir.path().join("folder-icons").join(&f.images()[0]);
    fs::write(&copy, b"").unwrap();
    f.store.set_image(&place, b"one").unwrap();
    assert_eq!(fs::read(copy).unwrap(), b"one");
}

#[test]
fn nothing_is_written_after_closing() {
    let f = Fixture::new("closed");
    f.store.close();
    assert!(f.store.set_icon(&paths([r"D:\a"]), &emoji("🎮")).is_err());
    assert!(f.store.set_image(&paths([r"D:\a"]), b"one").is_err());
    assert!(!f.file().exists() && f.images().is_empty());
}

#[test]
fn exactly_one_emoji_is_accepted() {
    for good in [
        "🎮",
        "  🎮 ",
        "☀",
        "☀️",
        "👍🏽",
        "👨‍👩‍👧",
        "👩🏽‍❤️‍💋‍👨🏽",
        "1️⃣",
        "#️⃣",
        "🏳️‍🌈",
        "❤️‍🔥",
    ] {
        let parsed = Emoji::parse(good).unwrap_or_else(|| panic!("{good}"));
        assert_eq!(parsed.as_str(), good.trim());
    }
    for bad in [
        "",
        " ",
        "a",
        "1",
        "11️⃣",
        "字",
        "🎮🎮",
        "🎮 🎵",
        "🎮a",
        "🎮\n🎮",
        "\u{7}",
        "\u{FE0F}",
        "\u{200D}🎮",
        "🎮\u{200D}",
        "🏽",
        "🇨🇳",
        "🏴\u{E0067}\u{E0062}\u{E007F}",
    ] {
        assert_eq!(Emoji::parse(bad), None, "{bad:?}");
    }
    let endless = ["🎮"; 9].join("\u{200D}");
    assert_eq!(Emoji::parse(&endless), None);
}

#[test]
fn presets_have_different_ids_and_pictures() {
    let ids: HashSet<_> = presets::PRESETS.iter().map(|p| p.id).collect();
    let glyphs: HashSet<_> = presets::PRESETS.iter().map(|p| p.glyph).collect();
    assert_eq!((ids.len(), glyphs.len()), (72, 72));
}
