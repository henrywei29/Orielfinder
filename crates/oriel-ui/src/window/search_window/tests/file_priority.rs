use super::*;
use crate::window::search_window::SEARCH_RESULT_LIMIT;

fn mixed_search(
    store: SettingsStore,
    programs: &'static [&'static str],
    files: &[SyntheticRow],
) -> Harness {
    opened_with(
        store,
        fast_lists(programs),
        snapshot_of(r"D:\Docs", files, 1),
    )
}

#[test]
fn obs_without_a_start_menu_entry_wins_before_the_cutoff() {
    let dir = TestDir::new("imp064", "bitness");
    let (_, store) = make_store(dir.path());
    let mut files = vec![
        folder("obs"),
        file("OBS.md"),
        file("obs.dll"),
        file("obs.pdb"),
        file("obsidian.md"),
        file("obsidian-helper.exe"),
    ];
    files.extend(filler_files("obs", 300));
    files.push(file("obs64.exe"));
    let mut h = mixed_search(store.clone(), &[], &files);
    let result = everything_for(&mut h, "obs");
    assert_eq!(
        names(&result)[..5],
        ["obs64.exe", "obs", "OBS.md", "obs.dll", "obs.pdb"]
    );
    assert_eq!(names(&everything_for(&mut h, "obs64"))[0], "obs64.exe");

    // Even 200 exact documents must not push the launcher out of consideration.
    files.extend((0..SEARCH_RESULT_LIMIT).map(|i| file(&format!("obs.data{i}"))));
    let mut h = mixed_search(store, &[], &files);
    let result = everything_for(&mut h, "obs");
    assert_eq!(result.rows.len(), SEARCH_RESULT_LIMIT);
    assert_eq!(names(&result)[..3], ["obs64.exe", "obs", "OBS.md"]);
    h.engine.record_pick("obs", r"D:\Docs\OBS.md");
    assert_eq!(names(&everything_for(&mut h, "obs"))[0], "OBS.md");
}

#[test]
fn only_launchers_with_a_bitness_suffix_get_an_exact_match() {
    let dir = TestDir::new("imp064", "suffixes");
    let (_, store) = make_store(dir.path());
    let files = [
        "obs.md",
        "Obs32.exe",
        "obsX64.lnk",
        "obs-x86.cmd",
        "obs_x64.bat",
        "obs WIN64.exe",
        "obs-win64.exe",
        "obs64.txt",
        "obsidian-helper.exe",
    ]
    .map(file);
    let mut h = mixed_search(store, &[], &files);
    let result = everything_for(&mut h, "oBs");
    assert_eq!(result.rows.len(), files.len());
    for file in &files[1..7] {
        assert!(names(&result)[..6].contains(&file.name.as_str()));
    }
    assert_eq!(names(&result)[6], "obs.md");
}

#[test]
fn installers_and_product_digits_do_not_get_promoted() {
    let dir = TestDir::new("imp064", "products");
    let (_, store) = make_store(dir.path());
    let files = [
        "setup64.exe",
        "setup.md",
        "uninstall64.exe",
        "uninstall.md",
        "base64.exe",
        "base.md",
        "mp3.exe",
        "mp.md",
        "7z.exe",
        "7.md",
    ]
    .map(file);
    let mut h = mixed_search(store, &[], &files);
    for query in ["setup", "uninstall", "base", "mp", "7"] {
        assert_eq!(
            names(&everything_for(&mut h, query))[0],
            format!("{query}.md")
        );
    }
}

#[test]
fn bitness_is_ignored_in_filtered_and_dialog_searches() {
    let dir = TestDir::new("imp064", "filtered");
    let (_, store) = make_store(dir.path());
    // A longer document would lose the tie if the dialog also promoted the executable.
    let mut h = mixed_search(store, &[], &[file("obs64.exe"), file("obs.markdown")]);
    assert_eq!(
        names(&everything_for(&mut h, "ext:exe ext:markdown obs"))[0],
        "obs.markdown"
    );
    h.engine.opened_for(Wanted::Files, Instant::now()).unwrap();
    assert_eq!(names(&everything_for(&mut h, "obs"))[0], "obs.markdown");
}

#[test]
fn previous_pick_stays_above_a_matching_program() {
    let dir = TestDir::new("imp064", "pick");
    let (_, store) = make_store(dir.path());
    let files = [file("obs.xlsx"), file("obs.exe")];
    let mut h = mixed_search(store, &["OBS Studio"], &files);
    h.engine.record_pick("obs", r"D:\Docs\obs.xlsx");
    assert_eq!(names(&everything_for(&mut h, "obs"))[0], "obs.xlsx");
}

#[test]
fn start_menu_prefix_and_word_beat_exact_files() {
    let dir = TestDir::new("imp064", "menu");
    let (_, store) = make_store(dir.path());
    let files = [
        file("OBS.md"),
        file("obs.dll"),
        file("obs.pdb"),
        file("obs64.exe"),
    ];
    let mut h = mixed_search(store, &["Capture OBS", "OBS Studio"], &files);
    assert_eq!(
        names(&everything_for(&mut h, "obs"))[..2],
        ["OBS Studio", "Capture OBS"]
    );
}

#[test]
fn file_kind_breaks_ties_before_recency_and_length() {
    let dir = TestDir::new("imp064", "kinds");
    let (_, store) = make_store(dir.path());
    store.note_recent_file(Path::new(r"D:\Docs\obs.dll"));
    let launch = ["EXE", "lnk", "bat", "cmd", "msi", "appref-ms"];
    let last = [
        "ppt", "pptx", "xls", "xlsx", "csv", "doc", "docx", "dll", "pdb", "sys", "lib", "obj",
    ];
    let mut files = vec![folder("obs.exe"), file("obs.md"), folder("obs")];
    files.extend(
        launch
            .iter()
            .chain(&last)
            .map(|ext| file(&format!("obs.{ext}"))),
    );
    let mut h = mixed_search(store, &[], &files);
    let result = everything_for(&mut h, "obs");
    assert_eq!(result.rows.len(), files.len());
    let (first, rest) = result.rows.split_at(launch.len());
    for ext in launch {
        let name = format!("obs.{ext}");
        assert!(
            first
                .iter()
                .any(|row| row.name == name && !row.file().unwrap().is_dir),
            "{ext}"
        );
    }
    assert_eq!(
        names(&result)[launch.len()..][..4],
        ["obs", "obs.md", "obs.exe", "obs.dll"]
    );
    assert!(rest[2].file().unwrap().is_dir);
    for ext in last {
        let name = format!("obs.{ext}");
        assert!(rest[3..].iter().any(|row| row.name == name), "{ext}");
    }
}

#[test]
fn exact_document_beats_a_partial_executable() {
    let dir = TestDir::new("imp064", "match");
    let (_, store) = make_store(dir.path());
    let files = [file("年度预算助手.exe"), file("年度预算.xlsx")];
    let mut h = mixed_search(store, &[], &files);
    assert_eq!(
        names(&everything_for(&mut h, "年度预算")),
        ["年度预算.xlsx", "年度预算助手.exe"]
    );
}

#[test]
fn explicit_types_keep_the_normal_file_order() {
    let dir = TestDir::new("imp064", "types");
    let (_, store) = make_store(dir.path());
    let files = ["a.xlsx", "long.xlsx.md", "a.ppt", "long.ppt.md", "a.epub"].map(file);
    let mut h = mixed_search(store, &[], &files);
    for (query, expected) in [
        (".xlsx", "a.xlsx"),
        ("ppt:", "a.ppt"),
        ("doc：a", "a.ppt"),
        ("ext:xlsx ext:md", "a.xlsx"),
    ] {
        assert_eq!(
            names(&everything_for(&mut h, query))[0],
            expected,
            "{query}"
        );
    }
}

#[test]
fn setup_and_uninstall_do_not_displace_the_application() {
    let dir = TestDir::new("imp064", "setup");
    let (_, store) = make_store(dir.path());
    let programs = &["OBS Studio", "Uninstall OBS", "OBS Setup"];
    let files = [
        file("OBS-Setup.exe"),
        file("OBS-Studio-Portable.exe"),
        file("OBS-Uninstall.lnk"),
    ];
    let mut h = mixed_search(store, programs, &files);
    let result = everything_for(&mut h, "obs");
    assert_eq!(names(&result)[0], "OBS Studio");
    let first_file = result.rows.iter().find(|row| row.file().is_some()).unwrap();
    assert_eq!(first_file.name, "OBS-Studio-Portable.exe");
}

#[test]
fn dialog_search_keeps_the_normal_file_order() {
    let dir = TestDir::new("imp064", "dialog");
    let (_, store) = make_store(dir.path());
    let files = [file("obs.md"), file("obs.exe")];
    let mut h = mixed_search(store, &[], &files);
    h.engine.opened_for(Wanted::Files, Instant::now()).unwrap();
    assert_eq!(names(&everything_for(&mut h, "obs")), ["obs.md", "obs.exe"]);
}

#[test]
fn applications_compete_before_the_result_limit() {
    let dir = TestDir::new("imp064", "limit");
    let (_, store) = make_store(dir.path());
    let mut files = filler_files("obs", SEARCH_RESULT_LIMIT);
    files.push(file("obs studio portable.exe"));
    let mut h = mixed_search(store, &[], &files);
    assert_eq!(
        names(&everything_for(&mut h, "obs"))[0],
        "obs studio portable.exe"
    );
}
