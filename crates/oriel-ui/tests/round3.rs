//! M2.3 round 3: status text, sizes, icon bookkeeping, type names, hidden filter.
use oriel_fs::{Entry, FolderListing, SortColumn, SortDirection, SortOrder, Timings};
use oriel_shell::{IconBitmap, IconPriority, IconSize, IconSource};
use oriel_ui::{
    details::{
        format::{grouped, short_size},
        icons::{want, IconStore, Want, FILE_KEY, FOLDER_KEY},
        permutation,
        status::{segments, Disk, Info},
        types::{TypeNames, FOLDER_TYPE_KEY},
    },
    strings::{EN, ZH},
};
use std::{path::Path, sync::Arc};

#[path = "../../oriel-core/tests/support/language.rs"]
mod test_language;

const DIR: u32 = 0x10;
const HIDDEN: u32 = 0x2;
const READONLY: u32 = 0x1;

fn entry(name: &str, attributes: u32, size: u64) -> Entry {
    Entry::new(name.encode_utf16().collect(), attributes, size, 0).unwrap()
}
fn listing(entries: Vec<Entry>) -> FolderListing {
    FolderListing {
        entries,
        directory_mtime: 0,
        timings: Timings::default(),
    }
}
fn bitmap(tag: u8) -> IconBitmap {
    IconBitmap {
        width: 1,
        height: 1,
        stride: 4,
        pixels: Arc::from(vec![tag; 4]),
    }
}

#[test]
fn sizes_group_and_shorten_like_the_legacy_status_bar() {
    let _language = test_language::ProcessLanguage::set(oriel_core::language::Lang::En, false);
    assert_eq!(grouped(0, ","), "0");
    assert_eq!(grouped(1234567, ","), "1,234,567");
    assert_eq!(grouped(999, "\u{a0}"), "999");
    assert_eq!(short_size(0, "."), "0 B");
    assert_eq!(short_size(1023, "."), "1023 B");
    assert_eq!(short_size(1024, "."), "1.0 KB");
    assert_eq!(short_size(1536, ","), "1,5 KB");
    assert_eq!(short_size(10 * 1024 * 1024, "."), "10.0 MB");
    assert_eq!(short_size(1024 * 1024 - 1, "."), "1024.0 KB");
    assert_eq!(short_size(476_300_000_000, "."), "443.6 GB");
    assert_eq!(short_size(2 * 1024u64.pow(4), "."), "2.0 TB");
}

#[test]
fn status_segments_hide_empty_parts_and_localize() {
    let _language = test_language::ProcessLanguage::set(oriel_core::language::Lang::En, false);
    let mut info = Info {
        count: Some(1234),
        ..Info::default()
    };
    let s = segments(&EN, &info, ",", ".");
    assert_eq!(s.left, ["1,234 items"]);
    assert_eq!(s.right, ["Details"]);
    assert_eq!(s.message, None);
    info.count = Some(1);
    assert_eq!(segments(&EN, &info, ",", ".").left, ["1 item"]);
    info.selected = 3;
    info.selected_bytes = 2048;
    info.disk = Some(Disk {
        available: 1024 * 1024 * 1024,
        total: 4 * 1024 * 1024 * 1024,
    });
    info.message = Some("Couldn't open".into());
    let s = segments(&EN, &info, ",", ".");
    assert_eq!(s.left, ["1 item", "3 selected (2.0 KB)"]);
    assert_eq!(s.right, ["1.0 GB free of 4.0 GB", "Details"]);
    assert_eq!(s.message.as_deref(), Some("Couldn't open"));
    // Folders only: no size suffix; zero-total disk hidden; Chinese strings.
    info.selected_bytes = 0;
    info.disk = Some(Disk::default());
    info.message = Some(String::new());
    let s = segments(&ZH, &info, ",", ".");
    assert_eq!(s.left, ["1 个项目", "已选择 3 项"]);
    assert_eq!(s.right, ["详细信息"]);
    assert_eq!(s.message, None);
    // Loading / error: no count, view name always present.
    let s = segments(&EN, &Info::default(), ",", ".");
    assert!(s.left.is_empty());
    assert_eq!(s.right, ["Details"]);
}

#[test]
fn icon_kinds_follow_the_per_file_rules() {
    assert_eq!(want(&entry("a.TXT", 0, 1)), Want::Extension("txt".into()));
    assert_eq!(want(&entry("tool.exe", 0, 1)), Want::PerFile);
    assert_eq!(want(&entry("link.LNK", 0, 1)), Want::PerFile);
    assert_eq!(want(&entry("folder", DIR, 0)), Want::Folder);
    // READONLY/SYSTEM folders may carry desktop.ini icons.
    assert_eq!(want(&entry("custom", DIR | READONLY, 0)), Want::PerFile);
}

#[test]
fn icon_plan_dedups_prioritizes_and_skips_known_icons() {
    let entries = vec![
        entry("a.txt", 0, 1),
        entry("b.txt", 0, 1),
        entry("tool.exe", 0, 1),
        entry("sub", DIR, 0),
        entry("c.md", 0, 1),
    ];
    let view: Vec<u32> = (0..5).collect();
    let mut store = IconStore::default();
    let batch = store
        .plan(&entries, &view, 0..3, Path::new("C:\\x"))
        .unwrap();
    let keys: Vec<_> = batch.iter().map(|r| (r.key, r.priority)).collect();
    // txt once; exe gets its extension placeholder and its own per-file icon;
    // rows outside the viewport are prefetch.
    // txt, exe placeholder, exe per-file (visible); folder, md (prefetch).
    assert_eq!(keys.len(), 5, "{keys:?}");
    assert_eq!(keys[0].1, IconPriority::Visible);
    assert!(keys.contains(&(FILE_KEY | 2, IconPriority::Visible)));
    assert!(keys.contains(&(FOLDER_KEY, IconPriority::Prefetch)));
    let file = batch.iter().find(|r| r.key == FILE_KEY | 2).unwrap();
    match &file.source {
        IconSource::Path { path, .. } => assert_eq!(path, Path::new("C:\\x\\tool.exe")),
        other => panic!("{other:?}"),
    }
    // Same needs: no new batch.
    assert!(store
        .plan(&entries, &view, 0..3, Path::new("C:\\x"))
        .is_none());
    // Accepting results shrinks the next batch.
    let txt = batch
        .iter()
        .find(|r| matches!(&r.source, IconSource::Extension(e) if e == "txt"))
        .unwrap()
        .key;
    let generation = store.generation;
    assert!(store.accept(generation, txt, Ok(bitmap(1))));
    let next = store
        .plan(&entries, &view, 0..3, Path::new("C:\\x"))
        .unwrap();
    assert!(next.iter().all(|r| r.key != txt));
    assert_eq!(store.icon(0, &entries[0]).unwrap().pixels[0], 1);
}

#[test]
fn icon_generations_drop_stale_per_file_results_and_keep_type_icons() {
    let exe = entry("tool.exe", 0, 1);
    let folder = entry("sub", DIR, 0);
    let mut store = IconStore::default();
    store.set_generic(false, bitmap(9));
    store.set_generic(true, bitmap(8));
    // Pending: generic placeholder.
    assert_eq!(store.icon(0, &exe).unwrap().pixels[0], 9);
    assert_eq!(store.icon(1, &folder).unwrap().pixels[0], 8);
    let old = store.generation;
    assert!(store.accept(old, FOLDER_KEY, Ok(bitmap(5))));
    store.new_listing();
    // A per-file result from the previous listing is stale; type icons survive.
    assert!(!store.accept(old, FILE_KEY, Ok(bitmap(3))));
    assert_eq!(store.icon(1, &folder).unwrap().pixels[0], 5);
    assert!(store.accept(store.generation, FILE_KEY, Ok(bitmap(4))));
    assert_eq!(store.icon(0, &exe).unwrap().pixels[0], 4);
    // A failed per-file lookup keeps the placeholder and is not re-requested.
    assert!(store.accept(
        store.generation,
        FILE_KEY | 7,
        Err(windows::core::Error::empty())
    ));
    assert_eq!(store.icon(7, &exe).unwrap().pixels[0], 9);
    // DPI change: everything (including generic icons) is dropped and re-requested.
    assert!(store.set_size(IconSize::new(24)));
    assert!(!store.set_size(IconSize::new(24)));
    assert!(store.icon(1, &folder).is_none());
    assert!(!store.accept(old, FOLDER_KEY, Ok(bitmap(6))));
}

#[test]
fn type_names_request_distinct_extensions_once_and_fall_back() {
    let entries = [
        entry("a.TXT", 0, 1),
        entry("b.txt", 0, 1),
        entry("c.md", 0, 1),
        entry("noext", 0, 1),
        entry("sub", DIR, 0),
    ];
    let mut types = TypeNames::default();
    let (mut missing, folder) = types.missing(entries.iter());
    missing.sort_by(|a, b| a.1.cmp(&b.1));
    assert_eq!(
        missing.iter().map(|m| m.1.as_str()).collect::<Vec<_>>(),
        ["md", "txt"]
    );
    assert!(folder);
    assert_eq!(types.pending(), 3);
    assert_eq!(types.missing(entries.iter()), (vec![], false));
    assert_eq!(types.name(&entries[0], &EN), "TXT File");
    assert_eq!(types.name(&entries[3], &EN), "File");
    assert_eq!(types.name(&entries[4], &ZH), "文件夹");
    let txt = missing.iter().find(|m| m.1 == "txt").unwrap().0;
    assert!(types.accept(txt, Ok("Text Document".into())));
    assert_eq!(types.name(&entries[1], &EN), "Text Document");
    assert!(!types.accept(missing[0].0, Err(windows::core::Error::empty())));
    types.resolved(FOLDER_TYPE_KEY, "File folder".into());
    assert_eq!(types.pending(), 0);
    assert_eq!(types.name(&entries[4], &EN), "File folder");
}

#[test]
fn type_sort_uses_resolved_names_with_folders_first() {
    let l = listing(vec![
        entry("a.zip", 0, 1),
        entry("b.txt", 0, 1),
        entry("z", DIR, 0),
        entry("c.doc", 0, 1),
    ]);
    // Shell names reorder files independently of the extension text.
    let name = |e: &Entry| match String::from_utf16_lossy(e.extension()).as_str() {
        "zip" => "Compressed (zipped) Folder".to_string(),
        "txt" => "Text Document".to_string(),
        _ => "Microsoft Word Document".to_string(),
    };
    let order = SortOrder {
        column: SortColumn::Type,
        direction: SortDirection::Ascending,
    };
    assert_eq!(permutation(&l, order, false, &name), [2, 0, 3, 1]);
    let order = SortOrder {
        direction: SortDirection::Descending,
        ..order
    };
    assert_eq!(permutation(&l, order, false, &name), [2, 1, 3, 0]);
}

#[test]
fn hidden_toggle_refilters_without_reload_and_keeps_selection() {
    let mut d = oriel_ui::views::testing::Harness::details(&EN);
    d.layout([0.0, 0.0, 800.0, 600.0], 96);
    d.set_listing(Arc::new(listing(vec![
        entry("visible.txt", 0, 1),
        entry(".hidden", HIDDEN, 1),
        entry("other.txt", 0, 1),
    ])));
    assert_eq!(d.m.indices, [2, 0]);
    d.m.selection.click(&d.m.indices.clone(), 0, false, false);
    d.set_show_hidden(true);
    assert_eq!(d.m.indices, [1, 2, 0]);
    assert!(d.m.selection.selected.contains(&0));
    d.m.selection.click(&d.m.indices.clone(), 1, true, false);
    d.set_show_hidden(false);
    // The hidden row left the view and drops out of the selection.
    assert_eq!(d.m.indices, [2, 0]);
    assert_eq!(
        d.m.selection.selected.iter().copied().collect::<Vec<_>>(),
        [0]
    );
    d.set_order(SortOrder {
        column: SortColumn::Name,
        direction: SortDirection::Descending,
    });
    assert_eq!(d.m.indices, [0, 2]);
    assert!(d.m.selection.selected.contains(&0));
}
