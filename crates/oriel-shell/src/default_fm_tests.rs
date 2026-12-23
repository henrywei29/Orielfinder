use super::*;
use oriel_core::identity::{DEV, RELEASE};

fn root() -> ClassesRoot {
    ClassesRoot::test_hkcu(r"Software\OrielFolderDevTest\golden\Classes").unwrap()
}

#[test]
fn test_roots_cannot_escape_the_private_namespace() {
    for invalid in [
        r"Software\Classes",
        r"Software\OrielFolderDevTest",
        r"Software\OrielFolderDevTest\",
        r"Software\OrielFolderDevTest\\Classes",
        r"Software\OrielFolderDevTest\..\Classes",
        r"\Software\OrielFolderDevTest\run\Classes",
        r"Software\OrielFolderDevTest\run\Classes\",
        "Software\\OrielFolderDevTest\\bad\nrun\\Classes",
    ] {
        assert!(
            matches!(
                ClassesRoot::test_hkcu(invalid),
                Err(DfmError::InvalidTestRoot)
            ),
            "{invalid:?}"
        );
    }
    assert!(
        !ClassesRoot::test_hkcu(r"sOfTwArE\orielfolderdevtest\run\Classes")
            .unwrap()
            .is_system_classes()
    );
    assert!(ClassesRoot::current_user_classes().is_system_classes());
}

#[test]
fn command_matching_uses_only_the_exact_first_executable_filename() {
    for command in [
        r#""D:\Program Files\OrielFolder.exe" "%1""#,
        r#"D:\Apps\ORIELFOLDER.EXE "%1""#,
        "OrielFolder.exe",
    ] {
        assert!(
            command_matches_exe_name(command, RELEASE.exe_name),
            "{command}"
        );
        assert!(!command_matches_exe_name(command, DEV.exe_name));
    }
    for command in [
        r#""D:\Apps\OrielFolderDev.exe" "%1""#,
        r#""D:\OrielFolder.exe\other.exe" "%1""#,
        r#"cmd.exe "D:\OrielFolder.exe""#,
        "OrielFolder.exe.bak",
        "",
        " \"\" OrielFolder.exe",
        "OrielFolder.exe\0",
    ] {
        assert!(
            !command_matches_exe_name(command, RELEASE.exe_name),
            "{command:?}"
        );
    }
    assert!(command_matches_exe_name(
        r#""D:\Apps\OrielFolderDev.exe" "%1""#,
        DEV.exe_name
    ));
}

#[test]
fn set_reg_writes_five_commands_and_restore_reg_deletes_selected_keys() {
    let paths = [
        r"Folder\shell\open\command",
        r"Directory\shell\open\command",
        r"Drive\shell\open\command",
        r"Folder\shell\explore\command",
        r"CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}\shell\opennewwindow\command",
    ];
    let mut set = REG_HEADER.to_string();
    for path in paths {
        let key = format!(r"HKEY_CURRENT_USER\Software\OrielFolderDevTest\golden\Classes\{path}");
        let args = if path.starts_with("CLSID") {
            ""
        } else {
            r#" \"%1\""#
        };
        set.push_str(&format!(
            "[{key}]\r\n@=\"\\\"D:\\\\Program Files\\\\应用\\\\OrielFolder.exe\\\"{args}\"\r\n\"DelegateExecute\"=\"\"\r\n\r\n"
        ));
    }
    assert_eq!(
        generate_set_default_reg(&root(), Path::new(r"D:\Program Files\应用\OrielFolder.exe"))
            .unwrap(),
        set
    );
    let prefix = r"[-HKEY_CURRENT_USER\Software\OrielFolderDevTest\golden\Classes";
    let restore = format!(
        "{REG_HEADER}{prefix}\\Folder\\shell\\open]\r\n{prefix}\\Directory\\shell\\open\\command]\r\n"
    );
    let targets = [VERBS[0].path(), VERBS[1].command_path()];
    assert_eq!(generate_restore_reg(&root(), &targets), restore);
    assert_eq!(generate_restore_reg(&root(), &[]), REG_HEADER);
    for path in ["relative.exe", "D:\\bad\nname.exe", "D:\\bad\"name.exe"] {
        assert_eq!(
            generate_set_default_reg(&root(), Path::new(path)),
            Err(DfmError::InvalidExePath)
        );
    }
}

#[test]
fn only_exact_commands_with_explicit_empty_delegates_match() {
    let with_arg = r#""D:\Program Files\OrielFolder.exe" "%1""#;
    let bare = r#""D:\Program Files\OrielFolder.exe""#;
    for verb in VERBS {
        let (expected, wrong) = if verb.1 == "opennewwindow" {
            (bare, with_arg)
        } else {
            (with_arg, bare)
        };
        assert!(verb.matches(&RELEASE, expected, Some("")));
        assert!(!verb.matches(&RELEASE, expected, None));
        assert!(!verb.matches(&RELEASE, expected, Some("{foreign}")));
        for command in [
            wrong,
            r#""D:\rustyfiles.exe" "%1""#,
            r#""OrielFolder.exe" "%1""#,
            r#""D:\OrielFolder.exe" "%1" /other"#,
            r#""D:\OrielFolderDev.exe""#,
        ] {
            assert!(!verb.matches(&RELEASE, command, Some("")), "{command}");
        }
    }
}

#[test]
fn dev_entry_points_and_real_root_guard_return_before_registry_access() {
    let root = ClassesRoot::current_user_classes();
    assert_eq!(is_default_at(&DEV, &root), Err(DfmError::Disabled));
    assert_eq!(leftovers_at(&DEV, &root), Err(DfmError::Disabled));
    assert_eq!(
        set_at(&DEV, &root, Path::new("invalid"), false),
        Err(DfmError::Disabled)
    );
    assert_eq!(unset_at(&DEV, &root, false), Err(DfmError::Disabled));
    assert_eq!(remove_at(&DEV, &root, false), Err(DfmError::Disabled));
    if CURRENT.allows_default_associations {
        return;
    }
    assert!(!can_change_default_associations());
    assert!(!is_default());
    assert!(find_leftover_open_keys().is_empty());
    assert!(!has_leftover_open_keys());
    assert_eq!(
        set_as_default(Path::new("invalid")),
        Err(DfmError::Disabled)
    );
    assert_eq!(unset_default(), Err(DfmError::Disabled));
    assert_eq!(remove_leftover_open_keys(), Err(DfmError::Disabled));
    assert_eq!(
        export_set_default_reg(Path::new("invalid")),
        Err(DfmError::Disabled)
    );
    assert_eq!(export_restore_reg(), Err(DfmError::Disabled));
    assert!(matches!(
        Key::open(&root, "Folder\\shell\\open"),
        Err(DfmError::RealRootForbiddenInDev)
    ));
    assert!(matches!(
        Key::create(&root, "Folder\\shell\\open"),
        Err(DfmError::RealRootForbiddenInDev)
    ));
    assert!(matches!(
        empty(&root, "Folder\\shell\\open"),
        Err(DfmError::RealRootForbiddenInDev)
    ));
    assert_eq!(
        delete_leaf(&root, "Folder\\shell\\open"),
        Err(DfmError::RealRootForbiddenInDev)
    );
    assert_eq!(
        restore_targets(&RELEASE, &root),
        Err(DfmError::RealRootForbiddenInDev)
    );
    assert_eq!(
        is_default_at(&RELEASE, &root),
        Err(DfmError::RealRootForbiddenInDev)
    );
    assert_eq!(
        leftovers_at(&RELEASE, &root),
        Err(DfmError::RealRootForbiddenInDev)
    );
    assert_eq!(
        set_at(&RELEASE, &root, Path::new(r"D:\OrielFolder.exe"), false),
        Err(DfmError::RealRootForbiddenInDev)
    );
    assert_eq!(
        unset_at(&RELEASE, &root, false),
        Err(DfmError::RealRootForbiddenInDev)
    );
    assert_eq!(
        remove_at(&RELEASE, &root, false),
        Err(DfmError::RealRootForbiddenInDev)
    );
}

pub(crate) struct Fixture(pub(crate) ClassesRoot);

fn assert_restore_export(root: &ClassesRoot, paths: &[&str]) {
    let export = settings_action_at(
        &RELEASE,
        root,
        Path::new(r"D:\OrielFolder.exe"),
        SettingsAction::ExportRestore,
        false,
    )
    .unwrap()
    .reg
    .unwrap();
    let mut expected = REG_HEADER.to_owned();
    for path in paths {
        expected.push_str(&format!(
            "[-HKEY_CURRENT_USER\\{}\\{path}]\r\n",
            root.subkey
        ));
    }
    assert_eq!(export, expected);
}

#[test]
fn bug069_only_owned_folder_open_is_needed() {
    let fixture = Fixture::new();
    let key = Key::create(&fixture.0, r"Folder\shell\open\command").unwrap();
    key.set("", r#""D:\OrielFolder.exe" "%1""#).unwrap();
    key.set("DelegateExecute", "").unwrap();
    assert!(owns_folder_open_at(&RELEASE, &fixture.0));
    assert!(!owns_folder_open_at(&DEV, &fixture.0));
    key.set("", r#""D:\other.exe" "%1""#).unwrap();
    assert!(!owns_folder_open_at(&RELEASE, &fixture.0));
}

#[test]
fn partial_or_foreign_handlers_are_not_default_and_survive_restore() {
    let fixture = Fixture::new();
    let root = &fixture.0;
    let exe = Path::new(r"D:\OrielFolder.exe");
    let open = r"Folder\shell\open\command";
    let folder = Key::create(root, open).unwrap();
    folder.set("", r#""D:\OrielFolder.exe" "%1""#).unwrap();
    folder.set("DelegateExecute", "").unwrap();
    drop(folder);
    assert!(!is_default_at(&RELEASE, root).unwrap());

    assert!(set_at(&RELEASE, root, exe, false).unwrap());
    let explore = r"Folder\shell\explore\command";
    let foreign = r#""D:\rustyfiles.exe" "%1""#;
    Key::create(root, explore)
        .unwrap()
        .set("", foreign)
        .unwrap();
    assert!(!is_default_at(&RELEASE, root).unwrap());
    let directory = r"Directory\shell\open\command";
    Key::create(root, directory)
        .unwrap()
        .set("", foreign)
        .unwrap();
    assert_restore_export(
        root,
        &[r"Folder\shell\open", r"Drive\shell\open", WIN_E_CLASS],
    );
    assert!(unset_at(&RELEASE, root, false).unwrap());
    for path in [explore, directory] {
        assert_eq!(
            Key::open(root, path)
                .unwrap()
                .unwrap()
                .string("")
                .unwrap()
                .as_deref(),
            Some(foreign)
        );
    }
    assert!(Key::open(root, open).unwrap().is_none());
    assert!(Key::open(root, WIN_E_CLASS).unwrap().is_none());
}

#[test]
fn changed_delegate_command_metadata_and_clsid_siblings_are_preserved() {
    let fixture = Fixture::new();
    let root = &fixture.0;
    assert!(set_at(&RELEASE, root, Path::new(r"D:\OrielFolder.exe"), false).unwrap());
    let drive = r"Drive\shell\open\command";
    Key::create(root, drive)
        .unwrap()
        .set("DelegateExecute", "{foreign}")
        .unwrap();
    assert!(!is_default_at(&RELEASE, root).unwrap());
    let child = r"Folder\shell\explore\command\foreign";
    Key::create(root, child).unwrap();
    let open = r"Folder\shell\open\command";
    Key::create(root, open)
        .unwrap()
        .set("Extra", "keep")
        .unwrap();
    Key::create(root, WIN_E_CLASS)
        .unwrap()
        .set("KeepClass", "preserve")
        .unwrap();
    assert_restore_export(
        root,
        &[r"Directory\shell\open", &format!(r"{WIN_E_CLASS}\shell")],
    );
    let sibling = format!(r"{WIN_E_CLASS}\shell\other");
    Key::create(root, &sibling).unwrap();
    assert_restore_export(
        root,
        &[
            r"Directory\shell\open",
            &format!(r"{WIN_E_CLASS}\shell\opennewwindow"),
        ],
    );
    assert!(unset_at(&RELEASE, root, false).unwrap());
    for path in [drive, child, open, &sibling] {
        assert!(Key::open(root, path).unwrap().is_some());
    }
    assert!(Key::open(root, &VERBS[4].path()).unwrap().is_none());
}

#[test]
fn advanced_page_release_actions_use_only_a_private_classes_root() {
    let fixture = Fixture::new();
    let root = &fixture.0;
    let exe = Path::new(r"D:\OrielFolder.exe");
    for action in [
        SettingsAction::Refresh,
        SettingsAction::Enable,
        SettingsAction::Disable,
        SettingsAction::Repair,
        SettingsAction::ExportSet,
        SettingsAction::ExportRestore,
    ] {
        assert_eq!(
            settings_action_at(&DEV, root, exe, action, false),
            Err(DfmError::Disabled)
        );
    }
    let initial = settings_action_at(&RELEASE, root, exe, SettingsAction::Refresh, false).unwrap();
    assert!(!initial.is_default && !initial.leftovers);
    let exported = settings_action_at(&RELEASE, root, exe, SettingsAction::ExportSet, false)
        .unwrap()
        .reg
        .unwrap();
    assert!(
        exported.contains(&root.subkey.replace('\\', "\\\\")) || exported.contains(&root.subkey)
    );
    assert!(!exported.contains(r"HKEY_CURRENT_USER\Software\Classes\"));
    assert!(
        settings_action_at(&RELEASE, root, exe, SettingsAction::Enable, false)
            .unwrap()
            .is_default
    );
    assert!(
        !settings_action_at(&RELEASE, root, exe, SettingsAction::Disable, false)
            .unwrap()
            .is_default
    );
    Key::create(root, r"Drive\shell\open").unwrap();
    assert!(
        settings_action_at(&RELEASE, root, exe, SettingsAction::Refresh, false)
            .unwrap()
            .leftovers
    );
    assert!(
        !settings_action_at(&RELEASE, root, exe, SettingsAction::Repair, false)
            .unwrap()
            .leftovers
    );
    let reg = settings_action_at(&RELEASE, root, exe, SettingsAction::ExportRestore, false)
        .unwrap()
        .reg
        .unwrap();
    assert_eq!(reg, REG_HEADER);
}
impl Fixture {
    pub(crate) fn new() -> Self {
        use std::{
            sync::atomic::{AtomicU64, Ordering},
            time::{SystemTime, UNIX_EPOCH},
        };
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let run = format!(
            "{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        );
        Self(ClassesRoot::test_hkcu(&format!(r"{TEST_PREFIX}{run}\Classes")).unwrap())
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let run = self.0.subkey.rsplit_once('\\').unwrap().0;
        assert!(run.starts_with(TEST_PREFIX) && !run[TEST_PREFIX.len()..].contains('\\'));
        // SAFETY: only this guard's unique per-run test subtree is recursively deleted.
        let status = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(run)) };
        if !missing(status) && status != ERROR_ACCESS_DENIED && !std::thread::panicking() {
            win32(status).unwrap();
        }
        let parent = HSTRING::from(TEST_PREFIX.trim_end_matches('\\'));
        let mut key = HKEY::default();
        // SAFETY: read only the dedicated test parent for empty-parent cleanup.
        let status = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, &parent, 0, KEY_READ, &mut key) };
        if status == ERROR_SUCCESS {
            let key = Key(key);
            let (mut subkeys, mut values) = (0, 0);
            // SAFETY: live owned key, initialized count outputs; no value data is read.
            let status = unsafe {
                RegQueryInfoKeyW(
                    key.0,
                    PWSTR::null(),
                    None,
                    None,
                    Some(&mut subkeys),
                    None,
                    None,
                    Some(&mut values),
                    None,
                    None,
                    None,
                    None,
                )
            };
            drop(key);
            if status == ERROR_SUCCESS && subkeys == 0 && values == 0 {
                // SAFETY: remove only the empty test parent; a concurrent subkey prevents deletion.
                let _ = unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, &parent) };
            }
        }
    }
}

#[test]
fn hkcu_test_root_full_lifecycle() {
    let fixture = Fixture::new();
    let root = &fixture.0;
    assert!(!is_default_at(&RELEASE, root).unwrap());
    assert!(leftovers_at(&RELEASE, root).unwrap().is_empty());
    let exe = Path::new(r"D:\Program Files\OrielFolder.exe");
    assert!(set_at(&RELEASE, root, exe, false).unwrap());
    assert!(is_default_at(&RELEASE, root).unwrap());
    for verb in VERBS {
        let key = Key::open(root, &verb.command_path()).unwrap().unwrap();
        let expected = if verb.1 == "opennewwindow" {
            r#""D:\Program Files\OrielFolder.exe""#
        } else {
            r#""D:\Program Files\OrielFolder.exe" "%1""#
        };
        assert_eq!(key.string("").unwrap().as_deref(), Some(expected));
        assert_eq!(key.string("DelegateExecute").unwrap().as_deref(), Some(""));
    }
    assert_restore_export(
        root,
        &[
            r"Folder\shell\open",
            r"Directory\shell\open",
            r"Drive\shell\open",
            r"Folder\shell\explore",
            WIN_E_CLASS,
        ],
    );
    Key::create(root, r"Folder\shell")
        .unwrap()
        .set("KeepShell", "untouched")
        .unwrap();
    assert!(unset_at(&RELEASE, root, false).unwrap());
    assert_eq!(
        Key::open(root, r"Folder\shell")
            .unwrap()
            .unwrap()
            .string("KeepShell")
            .unwrap()
            .as_deref(),
        Some("untouched")
    );
    assert!(!is_default_at(&RELEASE, root).unwrap());
    for verb in VERBS {
        assert!(Key::open(root, &verb.path()).unwrap().is_none());
    }
    assert!(Key::open(root, WIN_E_CLASS).unwrap().is_none());
    assert!(set_at(&RELEASE, root, exe, false).unwrap());
    Key::create(root, r"Folder\shell\open")
        .unwrap()
        .set("OtherValue", "preserve")
        .unwrap();
    Key::create(root, r"Directory\shell\open\ddeexec")
        .unwrap()
        .set("", "preserve")
        .unwrap();
    assert_restore_export(
        root,
        &[
            r"Folder\shell\open\command",
            r"Directory\shell\open\command",
            r"Drive\shell\open",
            r"Folder\shell\explore",
            WIN_E_CLASS,
        ],
    );
    assert!(unset_at(&RELEASE, root, false).unwrap());
    assert_eq!(
        Key::open(root, r"Folder\shell\open")
            .unwrap()
            .unwrap()
            .string("OtherValue")
            .unwrap()
            .as_deref(),
        Some("preserve")
    );
    assert!(Key::open(root, r"Directory\shell\open\ddeexec")
        .unwrap()
        .is_some());
    let leftovers = [VERBS[2], VERBS[3], VERBS[4]];
    for verb in leftovers {
        Key::create(root, &verb.path()).unwrap();
    }
    assert_eq!(leftovers_at(&RELEASE, root).unwrap(), leftovers);
    assert_restore_export(
        root,
        &[r"Drive\shell\open", r"Folder\shell\explore", WIN_E_CLASS],
    );
    assert!(remove_at(&RELEASE, root, false).unwrap());
    assert!(Key::open(root, WIN_E_CLASS).unwrap().is_none());
    assert!(Key::open(root, r"Folder\shell\open").unwrap().is_some());
    assert!(Key::open(root, r"Directory\shell\open\ddeexec")
        .unwrap()
        .is_some());
    let verify = ClassesRoot::test_hkcu(&root.subkey).unwrap();
    drop(fixture);
    assert!(
        Key::open(&verify, "").unwrap().is_none(),
        "Drop must remove the unique run subtree"
    );
}

#[test]
fn imp014_any_owned_includes_partial_but_excludes_foreign_handlers() {
    let fixture = Fixture::new();
    let root = &fixture.0;
    let exe = Path::new(r"D:\OrielFolder.exe");
    let check = |any, all| {
        let state =
            settings_action_at(&RELEASE, root, exe, SettingsAction::Refresh, false).unwrap();
        assert_eq!((state.any_owned, state.is_default), (any, all));
    };
    check(false, false);
    let key = Key::create(root, r"Folder\shell\open\command").unwrap();
    key.set("DelegateExecute", "").unwrap();
    key.set("", r#""D:\other.exe" "%1""#).unwrap();
    check(false, false);
    key.set("", r#""D:\OrielFolder.exe" "%1""#).unwrap();
    check(true, false);
    drop(key);
    assert!(set_at(&RELEASE, root, exe, false).unwrap());
    check(true, true);
}
