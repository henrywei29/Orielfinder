use super::*;
use crate::default_fm::tests::Fixture;
use oriel_core::identity::{DEV, RELEASE};

const EXE: &str = r"D:\中文 & 80%, 程序\OrielFolder.exe";
const PROG: &str = r"Classes\OrielFolder.Archive";
const COMMAND: &str = r"Classes\OrielFolder.Archive\shell\open\command";
const CAPS: &str = r"OrielFolder\Capabilities";
const ZIP: &str = r"Classes\.zip\OpenWithProgids";

fn isolated() -> (Fixture, ClassesRoot) {
    let fixture = Fixture::new();
    let run = fixture.0.subkey().strip_suffix(r"\Classes").unwrap();
    let root = ClassesRoot::test_hkcu(run).unwrap();
    (fixture, root)
}

fn read(root: &ClassesRoot, path: &str, name: &str) -> Option<String> {
    Key::open(root, path).unwrap()?.string(name).unwrap()
}

#[test]
fn guards_run_before_registry_access() {
    let real = ClassesRoot::current_user_software();
    assert!(matches!(
        Registration::new(&DEV, &real, Path::new(EXE)),
        Err(DfmError::Disabled)
    ));
    if !oriel_core::identity::CURRENT.allows_default_associations {
        assert!(matches!(
            Registration::new(&RELEASE, &real, Path::new(EXE)),
            Err(DfmError::RealRootForbiddenInDev)
        ));
    }
    for invalid in [
        r"Software",
        r"Software\Classes",
        r"Software\RegisteredApplications",
        r"Software\OrielFolder",
        r"Software\OrielFolderDevTest\..\Classes",
    ] {
        assert!(ClassesRoot::test_hkcu(invalid).is_err());
    }
    let root = ClassesRoot::test_hkcu(r"Software\OrielFolderDevTest\validation").unwrap();
    for invalid in [
        "relative.exe",
        "D:\\a\"b.exe",
        "D:\\a\nb.exe",
        "D:\\a\0b.exe",
    ] {
        assert!(matches!(
            Registration::new(&RELEASE, &root, Path::new(invalid)),
            Err(DfmError::InvalidExePath)
        ));
    }
}

#[test]
fn plan_only_targets_candidates_and_uses_literal_quoted_exe() {
    let root = ClassesRoot::test_hkcu(r"Software\OrielFolderDevTest\plan").unwrap();
    let reg = Registration::new(&RELEASE, &root, Path::new(EXE)).unwrap();
    let entries = reg.entries("压缩包", "浏览压缩包");
    assert_eq!(entries.len(), 7 + 2 * BROWSABLE_EXTENSIONS.len());
    for e in entries {
        assert!(
            e.path == PROG
                || e.path.starts_with(&format!(r"{PROG}\"))
                || e.path == CAPS
                || e.path == format!(r"{CAPS}\FileAssociations")
                || e.path == "RegisteredApplications"
                || BROWSABLE_EXTENSIONS
                    .iter()
                    .any(|ext| e.path == format!(r"Classes\{ext}\OpenWithProgids")
                        && e.name == "OrielFolder.Archive")
        );
        if e.path == COMMAND {
            assert_eq!(e.text, format!(r#""{EXE}" "%1""#));
        }
    }
}

#[test]
fn round_trip_types_idempotence_move_and_empty_key_cleanup() {
    let (_fixture, root) = isolated();
    let reg = Registration::new(&RELEASE, &root, Path::new(EXE)).unwrap();
    assert!(!reg.registered().unwrap());
    for _ in 0..2 {
        reg.register("压缩包", "浏览压缩包").unwrap();
        assert!(reg.registered().unwrap());
        let check = |path: &str, name: &str, expected: &str, kind| {
            let key = Key::open(&root, path).unwrap().unwrap();
            assert_eq!(key.string(name).unwrap().as_deref(), Some(expected));
            assert_eq!(key.raw(name).unwrap().unwrap().0, kind);
        };
        check(PROG, "", "压缩包", REG_SZ);
        check(
            &format!(r"{PROG}\DefaultIcon"),
            "",
            r"%SystemRoot%\system32\zipfldr.dll",
            REG_EXPAND_SZ,
        );
        check(COMMAND, "", &format!(r#""{EXE}" "%1""#), REG_SZ);
        check(CAPS, "ApplicationName", "OrielFolder", REG_SZ);
        check(CAPS, "ApplicationDescription", "浏览压缩包", REG_SZ);
        check(CAPS, "ApplicationIcon", &format!("{EXE},0"), REG_SZ);
        check(
            "RegisteredApplications",
            "OrielFolder",
            &format!(r"{}\{CAPS}", root.subkey()),
            REG_SZ,
        );
        for ext in BROWSABLE_EXTENSIONS {
            check(
                &format!(r"Classes\{ext}\OpenWithProgids"),
                "OrielFolder.Archive",
                "",
                REG_SZ,
            );
            check(
                &format!(r"{CAPS}\FileAssociations"),
                ext,
                "OrielFolder.Archive",
                REG_SZ,
            );
            assert!(read(&root, &format!(r"Classes\{ext}"), "").is_none());
        }
    }
    let moved = Registration::new(&RELEASE, &root, Path::new(r"D:\new\OrielFolder.exe")).unwrap();
    assert!(!moved.registered().unwrap());
    moved.register("Archive", "Browse").unwrap();
    assert!(moved.registered().unwrap());
    assert!(!reg.registered().unwrap());
    reg.unregister().unwrap();
    reg.unregister().unwrap();
    for path in ["Classes", "OrielFolder", "RegisteredApplications"] {
        assert!(Key::open(&root, path).unwrap().is_none(), "{path}");
    }
}

#[test]
fn preserves_extension_default_other_handlers_and_foreign_ownership() {
    let (_fixture, root) = isolated();
    let reg = Registration::new(&RELEASE, &root, Path::new(EXE)).unwrap();
    Key::create(&root, r"Classes\.zip")
        .unwrap()
        .set("", "Other.Zip")
        .unwrap();
    let before = read(&root, r"Classes\.zip", "");
    Key::create(&root, ZIP)
        .unwrap()
        .set("Other.Zip", "")
        .unwrap();
    reg.register("Archive", "Browse").unwrap();
    assert_eq!(read(&root, r"Classes\.zip", ""), before);
    Key::create(&root, "RegisteredApplications")
        .unwrap()
        .set("OrielFolder", "Elsewhere")
        .unwrap();
    assert!(!reg.registered().unwrap());
    Key::create(&root, COMMAND)
        .unwrap()
        .set("", r#""D:\other.exe" "OrielFolder.exe""#)
        .unwrap();
    reg.unregister().unwrap();
    assert_eq!(read(&root, r"Classes\.zip", ""), before);
    assert_eq!(read(&root, ZIP, "Other.Zip").as_deref(), Some(""));
    assert!(read(&root, ZIP, "OrielFolder.Archive").is_none());
    assert_eq!(
        read(&root, "RegisteredApplications", "OrielFolder").as_deref(),
        Some("Elsewhere")
    );
    assert_eq!(read(&root, PROG, "").as_deref(), Some("Archive"));
    assert_eq!(
        read(&root, COMMAND, "").as_deref(),
        Some(r#""D:\other.exe" "OrielFolder.exe""#)
    );
}

#[test]
fn preserves_unrelated_children_and_capabilities_mappings() {
    let (_fixture, root) = isolated();
    let reg = Registration::new(&RELEASE, &root, Path::new(EXE)).unwrap();
    reg.register("Archive", "Browse").unwrap();
    let children = [
        format!(r"{COMMAND}\Extra"),
        format!(r"{CAPS}\Extra"),
        r"OrielFolder\Other".into(),
    ];
    for path in &children {
        Key::create(&root, path).unwrap().set("", "keep").unwrap();
    }
    let mappings = format!(r"{CAPS}\FileAssociations");
    Key::create(&root, &mappings)
        .unwrap()
        .set(".zip", "Other.Zip")
        .unwrap();
    assert!(!reg.registered().unwrap());
    reg.unregister().unwrap();
    assert!(read(&root, COMMAND, "").is_none());
    assert_eq!(read(&root, &mappings, ".zip").as_deref(), Some("Other.Zip"));
    for path in &children {
        assert_eq!(read(&root, path, "").as_deref(), Some("keep"));
    }
}

#[test]
fn late_failure_rolls_back_values_types_and_only_new_keys() {
    let (_fixture, root) = isolated();
    let reg = Registration::new(&RELEASE, &root, Path::new(EXE)).unwrap();
    Key::create(&root, PROG)
        .unwrap()
        .set_typed("", "previous", REG_EXPAND_SZ)
        .unwrap();
    Key::create(&root, ZIP).unwrap();
    let mut entries = reg.entries("Archive", "Browse");
    entries.last_mut().unwrap().name = "x".repeat(17000);
    assert!(reg.write(&entries).is_err());
    let key = Key::open(&root, PROG).unwrap().unwrap();
    assert_eq!(key.raw("").unwrap().unwrap().0, REG_EXPAND_SZ);
    assert_eq!(key.string("").unwrap().as_deref(), Some("previous"));
    assert_eq!(key.counts().unwrap(), (0, 1));
    assert!(empty(&root, ZIP).unwrap());
    assert!(Key::open(&root, "OrielFolder").unwrap().is_none());
    assert!(Key::open(&root, "RegisteredApplications")
        .unwrap()
        .is_none());
}
