use super::*;
use crate::window::search::worker::now;
use oriel_shell::{system_items::WindowsSetting, ItemId};

const START_MENU: &str = r"C:\Start Menu\Programs";

fn program(name: &str, file: Option<&str>) -> Program {
    Program {
        name: name.into(),
        app_id: format!("id of {name}"),
        file: file.map(PathBuf::from),
        item: ItemId::desktop_for_test(),
    }
}

fn setting(name: &str, is_page: bool, keywords: &[&str]) -> Setting {
    Setting::Windows(WindowsSetting {
        name: name.into(),
        keywords: keywords.iter().map(|&word| word.into()).collect(),
        link: format!("ms-settings:{name}"),
        glyph: None,
        is_page,
    })
}

fn items(programs: Vec<Program>, settings: Vec<Setting>) -> SystemItems {
    let mut items = SystemItems::new(None);
    items.accept(SystemList::Programs(Programs {
        programs,
        shortcut_folders: vec![START_MENU.into()],
    }));
    items.accept(SystemList::Settings(settings));
    items
}

fn find(items: &mut SystemItems, text: &str) -> FoundItems {
    items.find(text, now(), &Picks::default(), &SavedFilters::default())
}

fn address_of(setting: &Setting) -> String {
    let query = SearchQuery::parse("", now());
    let row = Row::setting(Arc::new(setting.clone()), &query);
    row.address().into_owned()
}

fn names(found: &[Found]) -> Vec<&str> {
    found.iter().map(|found| found.row.name.as_str()).collect()
}

fn file(path: &str) -> Found {
    Found {
        row: Row::at(path, 0),
        class: MatchClass::Prefix,
        is_picked: false,
        program: None,
    }
}

#[test]
fn a_name_finds_programs_and_settings() {
    let mut items = items(
        vec![program("Calculator", None), program("Notepad", None)],
        vec![
            setting("Calendar", true, &[]),
            setting("Sound", true, &["calls"]),
            setting("Mouse", true, &[]),
        ],
    );
    let found = find(&mut items, "cal");
    assert_eq!(names(&found.programs), ["Calculator"]);
    assert_eq!(names(&found.settings), ["Calendar", "Sound"]);
}

#[test]
fn filters_folders_and_wildcards_find_only_files() {
    let mut items = items(
        vec![program("Calculator", None)],
        vec![setting("Calendar", true, &[])],
    );
    for text in [
        "cal*",
        "doc:cal",
        "folder: cal",
        "cal ext:exe",
        "cal size:>1mb",
        r"tools\ cal",
        "content:cal",
        "content: cal",
    ] {
        let found = find(&mut items, text);
        assert_eq!(names(&found.programs), [""; 0], "{text}");
        assert_eq!(names(&found.settings), [""; 0], "{text}");
    }
}

#[test]
fn programs_are_classified_into_exact_matching_uninstaller_and_tolerant() {
    let mut items = items(
        vec![
            program("Visual Studio Code", None),
            program("Uninstall Visual Studio Code", None),
        ],
        Vec::new(),
    );
    assert_eq!(
        find(&mut items, "visual studio code").programs[0].program,
        Some(ProgramRank::ExactName)
    );
    for (text, expected_class) in [
        ("visual", MatchClass::Prefix),
        ("code", MatchClass::WordStart),
        ("tudio", MatchClass::Substring),
    ] {
        let found = find(&mut items, text);
        assert_eq!(
            found.programs[0].program,
            Some(ProgramRank::Matching),
            "{text}"
        );
        assert_eq!(found.programs[0].class, expected_class, "{text}");
    }
    let typo = find(&mut items, "visul");
    assert_eq!(typo.programs[0].program, Some(ProgramRank::Tolerant));
    assert_eq!(typo.programs[0].class, MatchClass::Tolerant);
}

#[test]
fn uninstallers_are_recognized_by_their_started_file_or_their_name() {
    for unins in [
        program("Remove Foo", Some(r"C:\Foo\unins000.exe")),
        program("Remove Foo", Some(r"C:\Foo\uninstall.exe")),
        program("Remove Foo", Some(r"C:\Foo\UNINST.EXE")),
        program("Uninstall Foo", None),
        program("uninstall foo", None),
        program("卸载 Foo", None),
        program("解除安装 Foo", None),
    ] {
        assert!(is_uninstaller(&unins), "{:?}", unins.name);
    }
    for normal in [
        program("Foo", Some(r"C:\Foo\foo.exe")),
        program("Foo", None),
        program("Reinstall Foo", None),
    ] {
        assert!(!is_uninstaller(&normal), "{:?}", normal.name);
    }
}

#[test]
fn only_the_whole_name_of_a_setting_is_as_good_as_the_name_of_a_file() {
    let mut items = items(Vec::new(), vec![setting("Windows Update", true, &[])]);
    let mut class_of = |text| find(&mut items, text).settings[0].class;
    assert_eq!(class_of("windows update"), MatchClass::Exact);
    assert_eq!(class_of("windows"), MatchClass::Prefix);
    assert_eq!(class_of("update"), MatchClass::Prefix);
    assert_eq!(class_of("pdate"), MatchClass::Substring);
}

#[test]
fn half_of_another_word_for_a_setting_does_not_find_it() {
    let mut items = items(Vec::new(), vec![setting("Network", true, &["adapter"])]);
    assert_eq!(names(&find(&mut items, "adap").settings), ["Network"]);
    assert_eq!(names(&find(&mut items, "dapter").settings), [""; 0]);
    assert_eq!(names(&find(&mut items, "etwor").settings), ["Network"]);
}

#[test]
fn there_are_only_a_few_settings_and_whole_pages_come_first() {
    let mut items = items(
        Vec::new(),
        vec![
            setting("Sound output", false, &[]),
            setting("Sound input", false, &[]),
            setting("Effects", true, &["sound"]),
            setting("Sound mixer", false, &[]),
            setting("Sound", true, &[]),
            setting("Sound scheme", true, &[]),
        ],
    );
    let found = find(&mut items, "soun");
    assert_eq!(found.settings.len(), MOST_SETTINGS);
    assert_eq!(names(&found.settings[..2]), ["Sound", "Sound scheme"]);
}

#[test]
fn what_was_chosen_the_last_time_is_known_again() {
    let mut items = items(
        vec![program("Paint", None), program("Paintbrush", None)],
        vec![
            setting("Paint a", true, &[]),
            setting("Paint b", true, &[]),
            setting("Paint c", true, &[]),
            setting("Paint d", false, &[]),
        ],
    );
    let is_picked = |found: &[Found]| -> Vec<bool> { found.iter().map(|f| f.is_picked).collect() };
    let mut picks = Picks::default();

    let program = find(&mut items, "paintb").programs[0]
        .row
        .address()
        .into_owned();
    picks.record("pai", pick_key(&program));
    let found = items.find("pai", now(), &picks, &SavedFilters::default());
    assert_eq!(names(&found.programs), ["Paint", "Paintbrush"]);
    assert_eq!(is_picked(&found.programs), [false, true]);
    assert_eq!(is_picked(&found.settings), [false; MOST_SETTINGS]);

    // It must not be missing because there are so many settings.
    picks.record(
        "pai",
        pick_key(&address_of(&setting("Paint d", false, &[]))),
    );
    let found = items.find("pai", now(), &picks, &SavedFilters::default());
    assert_eq!(found.settings[0].row.name, "Paint d");
    assert!(found.settings[0].is_picked);
}

#[test]
fn settings_on_the_same_page_are_not_mixed_up() {
    let on_display_page = |name: &str| {
        let Setting::Windows(mut setting) = setting(name, false, &[]) else {
            unreachable!()
        };
        setting.link = "ms-settings:display".into();
        Setting::Windows(setting)
    };
    let [scale, resolution] = ["Scale", "Resolution"].map(on_display_page);
    assert_ne!(address_of(&scale), address_of(&resolution));
}

#[test]
fn a_program_is_not_shown_a_second_time_as_a_file() {
    let editor = r"C:\Tools\editor.exe";
    let items = items(vec![program("Editor", Some(editor))], Vec::new());
    let remaining = |shown: &[Program], paths: &[&str]| -> Vec<String> {
        let query = SearchQuery::parse("editor", now());
        let programs = shown.iter().map(|program| Found {
            row: Row::program(Arc::new(program.clone()), &query),
            class: MatchClass::Exact,
            is_picked: false,
            program: Some(ProgramRank::ExactName),
        });
        let mut files = paths.iter().map(|path| file(path)).collect();
        items.remove_repeats(&mut files, &programs.collect::<Vec<_>>());
        files
            .into_iter()
            .map(|file| file.row.address().into_owned())
            .collect()
    };
    let shown = [program("Editor", Some(editor))];

    let repeats = [
        r"c:\tools\EDITOR.EXE",
        r"C:\Start Menu\Programs\Editor.lnk",
        r"C:\start menu\programs\Tools\editor.LNK",
    ];
    assert_eq!(remaining(&shown, &repeats), [""; 0]);
    // While the program itself is not shown, its files are.
    assert_eq!(remaining(&[], &repeats), repeats);

    let others = [
        r"D:\Backup\editor.exe",
        r"D:\Backup\Editor.lnk",
        r"C:\Start Menu\Programs\Other editor.lnk",
        r"C:\Start Menu\Programs\Editor.url",
        r"C:\Start Menu\Programs 2\Editor.lnk",
    ];
    assert_eq!(remaining(&shown, &others), others);
}

fn source() -> SystemSource {
    SystemSource {
        programs: Arc::new(Programs::default),
        settings: Arc::new(Vec::new),
    }
}

/// Which lists have to be loaded now.
fn asked_lists(items: &mut SystemItems, now: Instant) -> Vec<&'static str> {
    let name = |load: LoadList| match load() {
        SystemList::Programs(_) => "programs",
        SystemList::Settings(_) => "settings",
    };
    items.lists_to_load(now).into_iter().map(name).collect()
}

#[test]
fn the_programs_are_read_again_after_a_while_and_the_settings_are_not() {
    let start = Instant::now();
    let mut items = SystemItems::new(Some(source()));
    assert_eq!(asked_lists(&mut items, start), ["programs", "settings"]);
    assert_eq!(asked_lists(&mut items, start), [""; 0]);

    // One list of programs at a time, however long it takes.
    let old = start + PROGRAMS_ARE_NEW_FOR;
    assert_eq!(asked_lists(&mut items, old), [""; 0]);
    items.accept(SystemList::Programs(Programs::default()));
    items.accept(SystemList::Settings(Vec::new()));
    let just_before = old - Duration::from_millis(1);
    assert_eq!(asked_lists(&mut items, just_before), [""; 0]);
    assert_eq!(asked_lists(&mut items, old), ["programs"]);
}

#[test]
fn the_results_wait_for_the_first_lists_but_not_forever() {
    let start = Instant::now();
    let mut items = SystemItems::new(Some(source()));
    assert!(!items.is_waiting());
    items.lists_to_load(start);
    assert_eq!(items.waits_until(), Some(start + LONGEST_WAIT));

    items.accept(SystemList::Settings(Vec::new()));
    assert!(items.is_waiting());
    assert!(!items.give_up_late_lists(start + LONGEST_WAIT - Duration::from_millis(1)));
    assert!(items.is_waiting());
    assert!(items.give_up_late_lists(start + LONGEST_WAIT));
    assert!(!items.is_waiting());
    assert!(!items.give_up_late_lists(start + LONGEST_WAIT));

    // It is still welcome when it comes.
    items.accept(SystemList::Programs(Programs {
        programs: vec![program("Late", None)],
        ..Programs::default()
    }));
    assert_eq!(names(&find(&mut items, "late").programs), ["Late"]);

    // The old list is there while a new one is being read.
    let later = start + PROGRAMS_ARE_NEW_FOR;
    assert_eq!(items.lists_to_load(later).len(), 1);
    assert!(!items.is_waiting());
}

#[test]
fn the_old_programs_stay_if_windows_cannot_list_them() {
    let mut items = items(vec![program("Paint", None)], Vec::new());
    items.accept(SystemList::Programs(Programs::default()));
    assert_eq!(names(&find(&mut items, "paint").programs), ["Paint"]);
}

#[test]
fn without_a_source_there_is_nothing_to_wait_for() {
    let mut items = SystemItems::new(None);
    assert!(items.lists_to_load(Instant::now()).is_empty());
    assert!(!items.is_waiting());
}
