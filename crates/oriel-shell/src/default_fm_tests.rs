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
fn set_reg_text_is_exact_crlf_and_quotes_the_executable_and_argument() {
    let text =
        generate_set_default_reg(&root(), Path::new(r"D:\Program Files\应用\OrielFolder.exe"))
            .unwrap();
    let section = |class| {
        format!(concat!(
        "[HKEY_CURRENT_USER\\Software\\OrielFolderDevTest\\golden\\Classes\\{}\\shell\\open\\command]\r\n",
        "@=\"\\\"D:\\\\Program Files\\\\应用\\\\OrielFolder.exe\\\" \\\"%1\\\"\"\r\n",
        "\"DelegateExecute\"=\"\"\r\n\r\n"), class)
    };
    assert_eq!(
        text,
        format!(
            "{REG_HEADER}{}{}{}",
            section("Folder"),
            section("Directory"),
            section("Drive")
        )
    );
    for path in ["relative.exe", "D:\\bad\nname.exe", "D:\\bad\"name.exe"] {
        assert_eq!(
            generate_set_default_reg(&root(), Path::new(path)),
            Err(DfmError::InvalidExePath)
        );
    }
}

#[test]
fn restore_and_repair_reg_text_never_delete_shell_or_foreign_open_metadata() {
    assert!(delete_open(None));
    assert!(delete_open(Some(&OpenShape::default())));
    assert!(delete_open(Some(&OpenShape {
        values: 0,
        subkeys: vec!["CoMmAnD".into()]
    })));
    assert!(!delete_open(Some(&OpenShape {
        values: 1,
        subkeys: vec![]
    })));
    assert!(!delete_open(Some(&OpenShape {
        values: 0,
        subkeys: vec!["OtherVerb".into()]
    })));
    assert!(!delete_open(Some(&OpenShape {
        values: 0,
        subkeys: vec!["command".into(), "ddeexec".into()]
    })));
    assert_eq!(generate_restore_reg(&root(), &[("Folder", true), ("Directory", false), ("Drive", true)]), concat!(
        "Windows Registry Editor Version 5.00\r\n\r\n",
        "[-HKEY_CURRENT_USER\\Software\\OrielFolderDevTest\\golden\\Classes\\Folder\\shell\\open]\r\n",
        "[-HKEY_CURRENT_USER\\Software\\OrielFolderDevTest\\golden\\Classes\\Directory\\shell\\open\\command]\r\n",
        "[-HKEY_CURRENT_USER\\Software\\OrielFolderDevTest\\golden\\Classes\\Drive\\shell\\open]\r\n"));
    let repair = generate_repair_leftover_reg(&root(), &SHELL_OPEN_CLASSES);
    assert_eq!(
        repair,
        generate_restore_reg(
            &root(),
            &[("Folder", true), ("Directory", true), ("Drive", true)]
        )
    );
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
        shape(&root, "Folder\\shell\\open"),
        Err(DfmError::RealRootForbiddenInDev)
    ));
    assert_eq!(
        delete(&root, "Folder\\shell\\open", true),
        Err(DfmError::RealRootForbiddenInDev)
    );
    assert_eq!(
        restore_targets(&root),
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

struct Fixture(ClassesRoot);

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
    Key::create(root, &open_path("Drive")).unwrap();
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
    assert!(reg.starts_with(REG_HEADER));
}
impl Fixture {
    fn new() -> Self {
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
    match Key::create(root, "Folder\\shell") {
        Err(DfmError::Registry(5)) => {
            eprintln!("SANDBOX-DENIED hkcu_test_root_full_lifecycle: HKCU\\Software\\OrielFolderDevTest\\<run>\\Classes creation returned Win32 5; run tools/check.ps1 on the normal desktop");
            return;
        }
        other => {
            drop(other.unwrap());
        }
    }
    assert!(!is_default_at(&RELEASE, root).unwrap());
    assert!(leftovers_at(&RELEASE, root).unwrap().is_empty());
    let exe = Path::new(r"D:\Program Files\OrielFolder.exe");
    assert!(set_at(&RELEASE, root, exe, false).unwrap());
    for class in SHELL_OPEN_CLASSES {
        let key = Key::open(root, &command_path(class)).unwrap().unwrap();
        assert_eq!(
            key.string("").unwrap().as_deref(),
            Some(r#""D:\Program Files\OrielFolder.exe" "%1""#)
        );
        assert_eq!(key.string("DelegateExecute").unwrap().as_deref(), Some(""));
    }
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
    for class in SHELL_OPEN_CLASSES {
        assert!(Key::open(root, &open_path(class)).unwrap().is_none());
    }
    assert!(set_at(&RELEASE, root, exe, false).unwrap());
    Key::create(root, &open_path("Folder"))
        .unwrap()
        .set("OtherValue", "preserve")
        .unwrap();
    Key::create(root, r"Directory\shell\open\ddeexec")
        .unwrap()
        .set("", "preserve")
        .unwrap();
    let targets = restore_targets(root).unwrap();
    assert_eq!(
        targets,
        [("Folder", false), ("Directory", false), ("Drive", true)]
    );
    assert!(unset_at(&RELEASE, root, false).unwrap());
    assert_eq!(
        Key::open(root, &open_path("Folder"))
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
    Key::create(root, &open_path("Drive")).unwrap();
    assert_eq!(leftovers_at(&RELEASE, root).unwrap(), ["Drive"]);
    assert!(remove_at(&RELEASE, root, false).unwrap());
    assert!(Key::open(root, &open_path("Drive")).unwrap().is_none());
    assert!(Key::open(root, &open_path("Folder")).unwrap().is_some());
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
