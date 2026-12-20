use super::*;
use oriel_core::identity::{DEV, RELEASE};

fn dll() -> PathBuf {
    Path::new(r"D:\apps").join(DEV.filedlg_proxy_dll_name)
}
fn fixture(name: &str) -> ClassesRoot {
    ClassesRoot::test_hkcu(&format!(
        r"Software\OrielFolderDevTest\picker-{}-{name}",
        std::process::id()
    ))
    .unwrap()
}

#[test]
fn ownership_and_root_guards() {
    assert!(owned(DEV.filedlg_proxy_dll_name, &dll()));
    assert!(owned(
        DEV.filedlg_proxy_dll_name,
        Path::new(&dll().to_string_lossy().to_uppercase())
    ));
    assert!(!owned(RELEASE.filedlg_proxy_dll_name, &dll()));
    assert!(!owned(
        DEV.filedlg_proxy_dll_name,
        Path::new(r"D:\OrielFolderDev.FileDialogProxy.dll\other.dll")
    ));
    assert!(!owned(
        DEV.filedlg_proxy_dll_name,
        Path::new(DEV.filedlg_proxy_dll_name)
    ));
    assert!(ClassesRoot::test_hkcu(r"Software\Classes").is_err());
    let real = ClassesRoot::current_user_classes();
    assert_eq!(query_at(&real, &DEV, &dll()), Err(RegError::Forbidden));
    assert_eq!(enable_at(&real, &DEV, &dll()), Err(RegError::Forbidden));
    assert_eq!(disable_at(&real, &DEV), Err(RegError::Forbidden));
    assert_eq!(
        enable_at(&fixture("invalid"), &DEV, Path::new("wrong.dll")),
        Err(RegError::InvalidDll)
    );
}

#[test]
fn lifecycle_partial_and_missing_host() -> Result<(), RegError> {
    let root = fixture("life");
    let state = || query_at(&root, &DEV, &dll());
    assert_eq!(state()?, RegState::default());
    enable_at(&root, &DEV, &dll())?;
    assert!(state()?.is_enabled);
    let wow = View {
        root: &root,
        flags: KEY_WOW64_32KEY,
    };
    for slot in SLOTS {
        assert_eq!(
            RegKey::open(wow, slot)?
                .unwrap()
                .string("")?
                .map(PathBuf::from),
            Some(dll().with_file_name(DEV.filedlg_proxy32_dll_name))
        );
    }
    delete_leaf(wow, SLOTS[0])?;
    assert!(!state()?.is_enabled);
    enable_at(&root, &DEV, &dll())?;
    assert!(!self_heal_if_host_missing_at(
        &root,
        &DEV,
        &std::env::current_exe().unwrap()
    )?);
    delete_leaf(
        View {
            root: &root,
            flags: KEY_WOW64_64KEY,
        },
        SLOTS[1],
    )?;
    assert_eq!(state()?, RegState::default());
    enable_at(&root, &DEV, &dll())?;
    assert!(state()?.is_enabled);
    assert!(self_heal_if_host_missing_at(
        &root,
        &DEV,
        &dll().join("missing.exe")
    )?);
    assert!(!disable_at(&root, &DEV)?);
    assert_eq!(state()?, RegState::default());
    Ok(())
}

#[test]
fn foreign_second_slot_cannot_clobber_first_or_foreign_values() -> Result<(), RegError> {
    let root = fixture("conflict");
    RegKey::create(
        View {
            root: &root,
            flags: KEY_WOW64_64KEY,
        },
        SLOTS[1],
    )?
    .set("", r"D:\foreign.dll")?;
    assert!(query_at(&root, &DEV, &dll())?.has_foreign_conflict);
    assert_eq!(enable_at(&root, &DEV, &dll()), Err(RegError::Conflict));
    assert!(RegKey::open(
        View {
            root: &root,
            flags: KEY_WOW64_64KEY
        },
        SLOTS[0]
    )?
    .is_none());
    assert!(!disable_at(&root, &DEV)?);
    assert_eq!(
        RegKey::open(
            View {
                root: &root,
                flags: KEY_WOW64_64KEY
            },
            SLOTS[1]
        )?
        .unwrap()
        .string("")?
        .as_deref(),
        Some(r"D:\foreign.dll")
    );
    delete_leaf(
        View {
            root: &root,
            flags: KEY_WOW64_64KEY,
        },
        SLOTS[1],
    )?;
    Ok(())
}

#[test]
fn second_write_failure_rolls_back_only_new_leaf() -> Result<(), RegError> {
    let root = fixture("rollback");
    let result = enable_with(&root, &DEV, &dll(), |slot, key| {
        if slot == SLOTS[1] {
            return Err(RegError::Conflict);
        }
        key.set("ThreadingModel", "Apartment")?;
        Ok(())
    });
    assert_eq!(result, Err(RegError::Conflict));
    for slot in SLOTS {
        assert!(RegKey::open(
            View {
                root: &root,
                flags: KEY_WOW64_64KEY
            },
            slot
        )?
        .is_none());
    }
    Ok(())
}

#[test]
fn s2_proxy_views_pair_correct_dev_binaries() {
    let views = proxy_views(&DEV, &dll());
    assert_eq!(views.len(), 2);
    assert_eq!(views[0], (KEY_WOW64_64KEY, dll()));
    assert_eq!(
        views[1],
        (
            KEY_WOW64_32KEY,
            PathBuf::from(r"D:\apps\OrielFolderDev.FileDialogProxy32.dll")
        )
    );
}

#[test]
fn s2_proxy_ownership_is_view_specific() {
    let native = dll();
    let wow = native.with_file_name(DEV.filedlg_proxy32_dll_name);
    assert!(owned(proxy_name(&DEV, KEY_WOW64_32KEY), &wow));
    assert!(!owned(proxy_name(&DEV, KEY_WOW64_64KEY), &wow));
    assert!(!owned(proxy_name(&DEV, KEY_WOW64_32KEY), &native));
    let root = fixture("views");
    let paths = proxy_views(&DEV, &native)
        .into_iter()
        .map(|(flags, _)| View { root: &root, flags }.path(SLOTS[0]).unwrap())
        .collect::<Vec<_>>();
    assert_ne!(paths[0], paths[1]);
}

#[test]
fn wow_conflict_precedes_native_writes_and_rollback_spans_views() -> Result<(), RegError> {
    let root = fixture("wow-conflict");
    let native = View {
        root: &root,
        flags: KEY_WOW64_64KEY,
    };
    let wow = View {
        root: &root,
        flags: KEY_WOW64_32KEY,
    };
    RegKey::create(wow, SLOTS[1])?.set("", r"D:\other.dll")?;
    assert_eq!(enable_at(&root, &DEV, &dll()), Err(RegError::Conflict));
    assert!(RegKey::open(native, SLOTS[0])?.is_none());
    assert!(!disable_at(&root, &DEV)?);
    delete_leaf(wow, SLOTS[1])?;
    let result = enable_with(&root, &DEV, &dll(), |_, key| {
        if key
            .string("")?
            .unwrap()
            .ends_with(DEV.filedlg_proxy32_dll_name)
        {
            return Err(RegError::Conflict);
        }
        key.set("ThreadingModel", "Apartment")
    });
    assert_eq!(result, Err(RegError::Conflict));
    for slot in SLOTS {
        assert!(RegKey::open(native, slot)?.is_none());
        assert!(RegKey::open(wow, slot)?.is_none());
    }
    Ok(())
}

#[test]
fn release_dialog_views_register_and_remove_both_architectures() -> Result<(), RegError> {
    let root = fixture("release-dual");
    let native = dll().with_file_name(RELEASE.filedlg_proxy_dll_name);
    let wow = native.with_file_name("OrielFolder.FileDialogProxy32.dll");
    assert_eq!(
        proxy_views(&RELEASE, &native),
        vec![(KEY_WOW64_64KEY, native.clone()), (KEY_WOW64_32KEY, wow)]
    );
    enable_at(&root, &RELEASE, &native)?;
    assert!(query_at(&root, &RELEASE, &native)?.is_enabled);
    assert!(disable_at(&root, &RELEASE)?);
    assert!(!query_at(&root, &RELEASE, &native)?.is_enabled);
    Ok(())
}
