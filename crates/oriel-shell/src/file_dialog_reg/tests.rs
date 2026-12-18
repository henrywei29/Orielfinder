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
    assert!(owned(&DEV, &dll()));
    assert!(owned(
        &DEV,
        Path::new(&dll().to_string_lossy().to_uppercase())
    ));
    assert!(!owned(&RELEASE, &dll()));
    assert!(!owned(
        &DEV,
        Path::new(r"D:\OrielFolderDev.FileDialogProxy.dll\other.dll")
    ));
    assert!(!owned(&DEV, Path::new(DEV.filedlg_proxy_dll_name)));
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
    assert!(!self_heal_if_host_missing_at(
        &root,
        &DEV,
        &std::env::current_exe().unwrap()
    )?);
    delete_leaf(&root, SLOTS[1])?;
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
    RegKey::create(&root, SLOTS[1])?.set("", r"D:\foreign.dll")?;
    assert!(query_at(&root, &DEV, &dll())?.has_foreign_conflict);
    assert_eq!(enable_at(&root, &DEV, &dll()), Err(RegError::Conflict));
    assert!(RegKey::open(&root, SLOTS[0])?.is_none());
    assert!(!disable_at(&root, &DEV)?);
    assert_eq!(
        RegKey::open(&root, SLOTS[1])?
            .unwrap()
            .string("")?
            .as_deref(),
        Some(r"D:\foreign.dll")
    );
    delete_leaf(&root, SLOTS[1])?;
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
        assert!(RegKey::open(&root, slot)?.is_none());
    }
    Ok(())
}
