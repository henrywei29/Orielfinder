use oriel_core::{
    build_info,
    identity::{DEV, RELEASE},
    paths::AppPaths,
    settings::{Settings, SettingsStore},
};
use std::{
    fs,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

#[test]
fn version_stamp_formats_hash_unknown_dirty_and_identity_marker() {
    for hash in ["e826cba12", "unknown", "e826cba12-dirty"] {
        assert_eq!(
            build_info::version("0.1.0", hash, &DEV),
            format!("0.1.0 ({hash}) · Dev")
        );
        assert_eq!(
            build_info::version("0.1.0", hash, &RELEASE),
            format!("0.1.0 ({hash})")
        );
    }
    assert_eq!(build_info::VERSION, env!("CARGO_PKG_VERSION"));
    assert!(
        build_info::HASH == "unknown"
            || (build_info::HASH.len() >= 9
                && build_info::HASH.bytes().all(|b| b.is_ascii_hexdigit()))
    );
}

#[test]
fn disabling_onboarding_publishes_both_keys_once_and_reenabling_preserves_completion() {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../build/m99-about-tests");
    fs::create_dir_all(&root).unwrap();
    let root = root.join(format!(
        "{}-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    fs::create_dir(&root).unwrap();
    let path = AppPaths::from_local_app_data(root).settings();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let store = SettingsStore::new(&Settings::default(), path.clone());
    let change = store.set_onboarding_disabled(true).unwrap().unwrap();
    assert_eq!(change.keys.len(), 2);
    assert_eq!(change.get("OnboardingDisabled"), Some(true.into()));
    assert_eq!(change.get("OnboardingCompleted"), Some(true.into()));
    let change = store.set_onboarding_disabled(false).unwrap().unwrap();
    assert_eq!(change.keys, ["OnboardingDisabled"]);
    assert_eq!(store.snapshot().get_bool("OnboardingCompleted"), Some(true));
    store.close().unwrap();
    let (saved, _) = Settings::load(&path).unwrap();
    assert_eq!(saved.get_bool("OnboardingDisabled"), Some(false));
    assert_eq!(saved.get_bool("OnboardingCompleted"), Some(true));
}
