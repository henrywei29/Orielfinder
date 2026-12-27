use super::*;

#[test]
fn only_the_reparse_points_of_cloud_drives_do_not_lead_away() {
    // As Windows reports the folders of iCloud and OneDrive.
    for tag in [0x9000_301a, 0x9000_701a, 0x9000_001a] {
        assert!(!is_link_to_folder(0x431, tag), "tag={tag:#x}");
    }
    let (symbolic_link, junction, unknown) = (0xa000_000c, 0xa000_0003, 0x1_2345);
    for tag in [symbolic_link, junction, unknown] {
        assert!(is_link_to_folder(0x431, tag), "tag={tag:#x}");
        // Without a reparse point there is any value in the place of the tag.
        assert!(!is_link_to_folder(0x31, tag), "tag={tag:#x}");
    }
}

#[test]
fn excluded_onedrive_items_with_both_pin_flags_have_no_badge() {
    for attributes in [0x0018_0000, 0x0018_0020, 0x0018_0026] {
        assert_eq!(state(attributes), None, "attributes={attributes:#x}");
    }
}

#[test]
fn attributes_follow_explorer_including_unpinned_and_recall_precedence() {
    for (attributes, expected) in [
        (0, Some(CloudState::Synced)),
        (0x0010_0000, Some(CloudState::Synced)),
        (0x0008_0000, Some(CloudState::AlwaysAvailable)),
        (0x0018_0020, None),
        (0x0018_0026, None),
        (0x0040_0000, Some(CloudState::CloudOnly)),
        (0x0004_0000, Some(CloudState::CloudOnly)),
        (0x0000_1000, Some(CloudState::CloudOnly)),
        (0x0048_0000, Some(CloudState::CloudOnly)),
        (0x0050_0000, Some(CloudState::CloudOnly)),
        (0x0014_0000, Some(CloudState::CloudOnly)),
        (0x0058_0020, Some(CloudState::CloudOnly)),
        (0x001c_0026, Some(CloudState::CloudOnly)),
    ] {
        assert_eq!(state(attributes), expected, "attributes={attributes:#x}");
    }
}

#[test]
fn root_set_deduplicates_drops_drive_roots_and_matches_boundaries() {
    let root = |path: &str| CloudRoot::new(path.into(), "Cloud".into(), Layer::Provider);
    let roots = RootSet::new(
        vec![root(r"C:\OneDrive\"), root("c:/ONEDRIVE"), root(r"D:\")],
        &[r"D:\".into()],
        Some(r"C:\Users\me\OneDrive".into()),
    );
    assert_eq!(roots.roots.len(), 1);
    for path in [
        r"C:\OneDrive",
        r"c:\ONEDRIVE\x",
        "C:/OneDrive/x",
        r"C:\Users\me\OneDrive\x",
    ] {
        assert!(roots.contains(Path::new(path)), "{path}");
    }
    for path in [
        r"C:\OneDriveX",
        r"C:\Users\me\OneDriveX",
        r"D:\x",
        "archive://C:/OneDrive/a.zip!/x",
        r"\\server\OneDrive",
    ] {
        assert!(!roots.contains(Path::new(path)), "{path}");
    }
}

fn unique() -> String {
    format!(
        "{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    )
}
fn registry_fixture(base: &str) -> RegistryRoots {
    use windows::Win32::System::Registry::HKEY_CURRENT_USER;
    RegistryRoots {
        sync: (HKEY_CURRENT_USER, format!(r"{base}\Sync")),
        namespace: (HKEY_CURRENT_USER, format!(r"{base}\Namespace")),
        clsids: (HKEY_CURRENT_USER, format!(r"{base}\CLSID")),
    }
}
#[test]
fn layers_one_and_two_read_only_the_current_sid_and_resolve_labels_and_pinning() {
    use windows::{
        core::{HSTRING, PCWSTR},
        Win32::{Foundation::ERROR_ACCESS_DENIED, System::Registry::*},
    };
    struct Fixture(String);
    impl Drop for Fixture {
        fn drop(&mut self) {
            // SAFETY: only this unique, explicitly created test subtree is deleted.
            unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(self.0.as_str())) }
                .ok()
                .unwrap();
        }
    }
    let base = format!(r"Software\OrielFolderDevTest\m88-{}", unique());
    let create = |path: &str| {
        assert!(path.starts_with(&base));
        let mut key = HKEY::default();
        // SAFETY: creates only keys inside this test's private fixture.
        let status = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                &HSTRING::from(path),
                0,
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_READ | KEY_WRITE,
                None,
                &mut key,
                None,
            )
        };
        if status.is_ok() {
            // SAFETY: the just-created handle is uniquely owned.
            unsafe { RegCloseKey(key) }.ok().unwrap();
        }
        status
    };
    let status = create(&base);
    if status == ERROR_ACCESS_DENIED {
        eprintln!(
            "SKIP m88 registry fixture: HKCU access denied (0x80070005); run on normal desktop"
        );
        return;
    }
    status.ok().unwrap();
    let _fixture = Fixture(base.clone());
    let roots = registry_fixture(&base);
    let set = |path: &str, name: &str, data: &[u8], kind: REG_VALUE_TYPE| {
        create(path).ok().unwrap();
        // SAFETY: fixture-only path, buffers stay live throughout the call.
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                &HSTRING::from(path),
                &HSTRING::from(name),
                kind.0,
                Some(data.as_ptr().cast()),
                data.len() as u32,
            )
        }
        .ok()
        .unwrap();
    };
    let text = |path: &str, name: &str, data: &str| {
        let bytes: Vec<_> = data
            .encode_utf16()
            .chain(Some(0))
            .flat_map(u16::to_le_bytes)
            .collect();
        set(path, name, &bytes, REG_SZ);
    };
    for (provider, display, path) in [
        ("Resource!A", "@unloaded.dll,-1", r"D:\Cloud"),
        ("Named!A", "My Provider", r"D:\Named"),
        ("Empty!A", "", r"D:\Empty"),
    ] {
        let key = format!("{}\\{provider}", roots.sync.1);
        text(&key, "DisplayNameResource", display);
        text(&format!(r"{key}\UserSyncRoots"), "S-1-5-21-current", path);
        text(
            &format!(r"{key}\UserSyncRoots"),
            "S-1-5-21-other",
            r"D:\WrongUser",
        );
    }
    for (id, ns_label, clsid_label, target, pin) in [
        (
            "{A}",
            "Navigation label",
            "Ignored",
            r"%TESTPROFILE%\Nav",
            1u32,
        ),
        ("{B}", "", "CLSID label", r"D:\Clsid", 1),
        ("{C}", "", "", r"D:\Leaf", 1),
        ("{D}", "Hidden", "", r"D:\Hidden", 0),
        ("{E}", "Duplicate", "", r"d:\CLOUD\", 1),
        ("{F}", "Physical root", "", r"D:\", 1),
    ] {
        text(&format!("{}\\{id}", roots.namespace.1), "", ns_label);
        let key = format!("{}\\{id}", roots.clsids.1);
        text(&key, "", clsid_label);
        set(
            &key,
            "System.IsPinnedToNameSpaceTree",
            &pin.to_le_bytes(),
            REG_DWORD,
        );
        text(
            &format!(r"{key}\Instance\InitPropertyBag"),
            "TargetFolderPath",
            target,
        );
    }
    let env = |key: &str| (key == "TESTPROFILE").then(|| r"D:\Profile".into());
    let detected = detect_with(
        &Sources {
            registry: &roots,
            sid: Some("S-1-5-21-current"),
            env: &env,
            exists: &|_| true,
            read: &|_| unreachable!(),
        },
        &[r"D:\".into()],
        &mut |_, message| panic!("{message}"),
    );
    let mut labels = detected
        .roots
        .iter()
        .map(|r| r.label.as_str())
        .collect::<Vec<_>>();
    labels.sort();
    assert_eq!(
        labels,
        [
            "CLSID label",
            "Empty",
            "Leaf",
            "My Provider",
            "Navigation label",
            "Resource"
        ]
    );
    assert_eq!(
        detected
            .roots
            .iter()
            .find(|r| r.label == "Navigation label")
            .unwrap()
            .path,
        PathBuf::from(r"D:\Profile\Nav")
    );
    assert!(!detected.contains(Path::new(r"D:\WrongUser")));
    assert!(!detected.contains(Path::new(r"D:\Hidden")));
    assert_eq!(detected.roots[0].layer, Layer::SyncRootManager);
    assert_eq!(detected.roots[3].layer, Layer::NavigationPane);
}

#[test]
fn provider_layer_uses_injected_environment_and_real_fixture_files() {
    use std::collections::HashMap;
    struct Tree(PathBuf);
    impl Drop for Tree {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).unwrap();
        }
    }
    let root = oriel_core::test_root::create(&oriel_core::test_root::runs("m88-fixture"), "cloud");
    assert!(oriel_core::location::VirtualLocation::from_path(&root).is_none());
    crate::route::write_gate(&root).unwrap();
    let _tree = Tree(root.clone());
    for name in [
        "OneDrive",
        "Consumer",
        "Business",
        "Dropbox",
        "DBPersonal",
        "DBBusiness",
        "iCloudDrive",
        "iCloud Drive",
        r"AppData\Dropbox",
    ] {
        std::fs::create_dir_all(root.join(name)).unwrap();
    }
    let env: HashMap<_, _> = [
        ("OneDrive", root.join("OneDrive")),
        ("OneDriveConsumer", root.join("Consumer")),
        ("OneDriveCommercial", root.join("Business")),
        ("USERPROFILE", root.clone()),
        ("APPDATA", root.join("AppData")),
    ]
    .into_iter()
    .map(|(k, p)| (k, p.to_string_lossy().into_owned()))
    .collect();
    let config = root.join(r"AppData\Dropbox\info.json");
    std::fs::write(&config, oriel_core::perf::json!({"personal":{"path":root.join("DBPersonal")},"business":{"path":root.join("DBBusiness")}}).to_string()).unwrap();
    let registry = registry_fixture(&format!(
        r"Software\OrielFolderDevTest\m88-missing-{}",
        unique()
    ));
    let lookup = |key: &str| env.get(key).cloned();
    let exists = |path: &Path| path.is_dir();
    let read = |path: &Path| std::fs::read_to_string(path);
    let sources = Sources {
        registry: &registry,
        sid: None,
        env: &lookup,
        exists: &exists,
        read: &read,
    };
    let mut errors = Vec::new();
    let detected = detect_with(&sources, &[], &mut |_, e| errors.push(e.to_owned()));
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(
        detected
            .roots
            .iter()
            .map(|r| r.label.as_str())
            .collect::<Vec<_>>(),
        [
            "OneDrive",
            "OneDrive",
            "OneDrive - Business",
            "Dropbox",
            "Dropbox Business",
            "Dropbox",
            "iCloud Drive"
        ]
    );
    assert_eq!(detected.one_drive, Some(root.join("OneDrive")));
    assert_eq!(
        detected.roots.last().unwrap().path,
        root.join("iCloudDrive")
    );
    std::fs::write(config, "broken JSON").unwrap();
    let detected = detect_with(&sources, &[], &mut |_, e| errors.push(e.to_owned()));
    assert_eq!(errors.len(), 1);
    assert_eq!(detected.roots.len(), 5);
    let fallback_env =
        |key: &str| (key == "USERPROFILE").then(|| root.to_string_lossy().into_owned());
    let detected = detect_with(
        &Sources {
            env: &fallback_env,
            ..sources
        },
        &[],
        &mut |_, _| {},
    );
    assert_eq!(detected.one_drive, Some(root.join("OneDrive")));
    assert!(detected.contains(&root.join(r"OneDrive\child")));
}
