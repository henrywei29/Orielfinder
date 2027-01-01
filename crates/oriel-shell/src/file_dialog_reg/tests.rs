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
fn local_picker_uses_only_the_companion_in_our_directory() {
    let exe = Path::new(r"D:\local").join(DEV.exe_name);
    for registered in [DEV.filedlg_proxy_dll_name, RELEASE.filedlg_proxy_dll_name] {
        let registered = Path::new(r"D:\other").join(registered);
        let expected = Path::new(r"D:\local").join(DEV.filedlg_proxy_dll_name);
        assert_eq!(local_proxy(&exe, &DEV, &registered), Some(expected));
    }
    for registered in [r"D:\other\foreign.dll", "", "relative.dll"] {
        assert!(local_proxy(&exe, &DEV, Path::new(registered)).is_none());
    }
    assert!(local_proxy(
        Path::new("relative.exe"),
        &DEV,
        &Path::new(r"D:\other").join(RELEASE.filedlg_proxy_dll_name)
    )
    .is_none());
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
fn sibling_registration_requires_explicit_switch() -> Result<(), RegError> {
    for (id, sibling) in [(&DEV, &RELEASE), (&RELEASE, &DEV)] {
        let root = fixture(id.exe_name);
        let ours = Path::new(r"D:\apps").join(id.filedlg_proxy_dll_name);
        let other = Path::new(r"D:\other").join(sibling.filedlg_proxy_dll_name);
        enable_at(&root, sibling, &other)?;
        let state = query_at(&root, id, &ours)?;
        assert!(!state.is_enabled);
        assert!(!state.has_foreign_conflict);
        assert_eq!(state.sibling_owner, Some(sibling.display_name));
        assert_eq!(enable_at(&root, id, &ours), Err(RegError::Conflict));
        assert!(query_at(&root, sibling, &other)?.is_enabled);

        switch_at(&root, id, &ours)?;
        assert!(!disable_at(&root, sibling)?);
        assert!(!self_heal_if_host_missing_at(
            &root,
            sibling,
            &other.join("missing.exe")
        )?);
        let state = query_at(&root, id, &ours)?;
        assert!(state.is_enabled);
        assert_eq!(state.sibling_owner, None);
        for (flags, expected) in proxy_views(id, &ours) {
            for slot in SLOTS {
                let key = RegKey::open(View { root: &root, flags }, slot)?.unwrap();
                assert_eq!(key.string("")?.as_deref(), expected.to_str());
            }
        }
        assert!(disable_at(&root, id)?);
    }
    Ok(())
}

#[test]
fn sibling_paths_must_match_view_and_pass_ownership_checks() {
    for (id, sibling) in [(&DEV, &RELEASE), (&RELEASE, &DEV)] {
        let other = Path::new(r"D:\other").join(sibling.filedlg_proxy_dll_name);
        for (flags, path) in proxy_views(sibling, &other) {
            assert_eq!(
                owner(id, flags, &path),
                Owner::Sibling(sibling.display_name)
            );
            assert_eq!(owner(sibling, flags, &path), Owner::Current);
            assert_eq!(
                owner(id, flags, Path::new(path.file_name().unwrap())),
                Owner::Foreign
            );
        }
        assert_eq!(owner(id, KEY_WOW64_32KEY, &other), Owner::Foreign);
        assert_eq!(owner(id, KEY_WOW64_64KEY, Path::new("")), Owner::Foreign);
    }
}

#[test]
fn sibling_requires_confirmation_and_foreign_conflict_always_wins() {
    let mut state = RegState {
        is_enabled: true,
        ..Default::default()
    };
    state.observe(Owner::Current, true);
    assert!(state.is_enabled && state.can_enable(false));
    state.observe(Owner::Sibling(RELEASE.display_name), false);
    assert_eq!(state.sibling_owner, Some(RELEASE.display_name));
    assert!(!state.is_enabled && !state.has_foreign_conflict);
    assert!(!state.can_enable(false) && state.can_enable(true));
    state.observe(Owner::Foreign, false);
    state.observe(Owner::Current, true);
    assert!(state.has_foreign_conflict && !state.is_enabled);
    assert!(!state.can_enable(false) && !state.can_enable(true));
}

#[test]
fn third_party_blocks_switch_before_any_sibling_write() -> Result<(), RegError> {
    let root = fixture("mixed-conflict");
    let other = dll().with_file_name(RELEASE.filedlg_proxy_dll_name);
    enable_at(&root, &RELEASE, &other)?;
    let wow = View {
        root: &root,
        flags: KEY_WOW64_32KEY,
    };
    delete_leaf(wow, SLOTS[1])?;
    let third = RegKey::create(wow, SLOTS[1])?;
    for value in [None, Some(r"D:\foreign.dll")] {
        if let Some(path) = value {
            third.set("", path)?;
        }
        let state = query_at(&root, &DEV, &dll())?;
        assert!(state.has_foreign_conflict);
        assert_eq!(state.sibling_owner, Some(RELEASE.display_name));
        assert_eq!(switch_at(&root, &DEV, &dll()), Err(RegError::Conflict));
        assert_eq!(third.string("")?.as_deref(), value);
        for (flags, expected) in proxy_views(&RELEASE, &other) {
            for slot in SLOTS {
                if flags != wow.flags || slot != SLOTS[1] {
                    let key = RegKey::open(View { root: &root, flags }, slot)?.unwrap();
                    assert_eq!(key.string("")?.as_deref(), expected.to_str());
                }
            }
        }
    }
    drop(third);
    delete_leaf(wow, SLOTS[1])?;
    disable_at(&root, &RELEASE)?;
    Ok(())
}

#[test]
fn mixed_views_and_partial_sibling_can_switch() -> Result<(), RegError> {
    let root = fixture("mixed-views");
    enable_at(&root, &DEV, &dll())?;
    let wow = View {
        root: &root,
        flags: KEY_WOW64_32KEY,
    };
    let other = dll().with_file_name(RELEASE.filedlg_proxy32_dll_name);
    for slot in SLOTS {
        RegKey::create(wow, slot)?.set("", other.to_str().unwrap())?;
    }
    let state = query_at(&root, &DEV, &dll())?;
    assert!(!state.is_enabled && !state.has_foreign_conflict);
    assert_eq!(state.sibling_owner, Some(RELEASE.display_name));
    switch_at(&root, &DEV, &dll())?;
    assert!(query_at(&root, &DEV, &dll())?.is_enabled);
    disable_at(&root, &DEV)?;
    RegKey::create(wow, SLOTS[0])?.set("", other.to_str().unwrap())?;
    assert_eq!(
        query_at(&root, &DEV, &dll())?.sibling_owner,
        Some(RELEASE.display_name)
    );
    switch_at(&root, &DEV, &dll())?;
    assert!(query_at(&root, &DEV, &dll())?.is_enabled);
    disable_at(&root, &DEV)?;
    Ok(())
}

#[test]
fn failed_switch_restores_sibling_paths_and_threading_across_views() -> Result<(), RegError> {
    let root = fixture("switch-rollback");
    let other = dll().with_file_name(RELEASE.filedlg_proxy_dll_name);
    let views = proxy_views(&RELEASE, &other);
    for (flags, path) in &views {
        for slot in SLOTS {
            let key = RegKey::create(
                View {
                    root: &root,
                    flags: *flags,
                },
                slot,
            )?;
            key.set("", path.to_str().unwrap())?;
            if slot == SLOTS[0] {
                key.set("ThreadingModel", "Both")?;
            }
        }
    }
    let result = enable_with(&root, &DEV, &dll(), true, |slot, key| {
        key.set("ThreadingModel", "Apartment")?;
        if slot == SLOTS[1]
            && key
                .string("")?
                .unwrap()
                .ends_with(DEV.filedlg_proxy32_dll_name)
        {
            return Err(RegError::MissingHost);
        }
        Ok(())
    });
    assert_eq!(result, Err(RegError::MissingHost));
    for (flags, path) in views {
        for slot in SLOTS {
            let key = RegKey::open(View { root: &root, flags }, slot)?.unwrap();
            assert_eq!(key.string("")?.as_deref(), path.to_str());
            assert_eq!(
                key.string("ThreadingModel")?.as_deref(),
                (slot == SLOTS[0]).then_some("Both")
            );
        }
    }
    disable_at(&root, &RELEASE)?;
    Ok(())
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
    assert_eq!(
        state()?,
        RegState {
            any_owned: true,
            ..RegState::default()
        }
    );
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
    let result = enable_with(&root, &DEV, &dll(), false, |slot, key| {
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
    let result = enable_with(&root, &DEV, &dll(), false, |_, key| {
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

#[test]
fn imp014_dialog_any_owned_includes_incomplete_views() {
    for (flags, path) in proxy_views(&DEV, &dll()) {
        let mut state = RegState {
            is_enabled: true,
            ..Default::default()
        };
        state.observe(Owner::Sibling(RELEASE.display_name), false);
        state.observe(Owner::Foreign, false);
        assert!(!state.any_owned);
        state.observe(owner(&DEV, flags, &path), false);
        assert!(state.any_owned && !state.is_enabled);
    }
}

#[test]
fn imp014_dialog_single_slot_in_either_view() -> Result<(), RegError> {
    let root = fixture("imp014");
    for (flags, path) in proxy_views(&DEV, &dll()) {
        let view = View { root: &root, flags };
        RegKey::create(view, SLOTS[1])?.set("", path.to_str().unwrap())?;
        let state = query_at(&root, &DEV, &dll())?;
        assert!(state.any_owned && !state.is_enabled);
        assert!(disable_at(&root, &DEV)?);
        assert!(!query_at(&root, &DEV, &dll())?.any_owned);
    }
    Ok(())
}
