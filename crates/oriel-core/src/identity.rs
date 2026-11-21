//! Compile-time application identity; Dev is the default.

#[derive(Debug)]
pub struct Identity {
    pub display_name: &'static str,
    pub app_user_model_id: &'static str,
    pub run_value_name: &'static str,
    pub exe_name: &'static str,
    pub thumbs_exe_name: &'static str,
    pub data_dir_name: &'static str,
    pub mutex_name: &'static str,
    pub window_class: &'static str,
    /// Message-only process hub (M5.3): the single-instance receiver.
    pub hub_class: &'static str,
    pub registered_messages: &'static [&'static str],
}

pub const DEV: Identity = Identity {
    display_name: "OrielFolder Dev",
    app_user_model_id: "OrielFolder.Dev",
    run_value_name: "OrielFolderDev",
    exe_name: "OrielFolderDev.exe",
    thumbs_exe_name: "OrielFolderDev.Thumbs.exe",
    data_dir_name: "OrielFolderDev",
    mutex_name: "Local\\OrielFolderDev.SingleInstance.v1",
    window_class: "OrielFolderDev.Main",
    hub_class: "OrielFolderDev.Hub.v1",
    registered_messages: &["OrielFolderDev.Listary.GetCurrentFolder.v1"],
};

pub const RELEASE: Identity = Identity {
    display_name: "OrielFolder",
    app_user_model_id: "OrielFolder",
    run_value_name: "OrielFolder",
    exe_name: "OrielFolder.exe",
    thumbs_exe_name: "OrielFolder.Thumbs.exe",
    data_dir_name: "OrielFolder",
    mutex_name: "Local\\OrielFolder.SingleInstance.v1",
    window_class: "OrielFolder.Main",
    hub_class: "OrielFolder.Hub.v1",
    registered_messages: &["OrielFolder.Listary.GetCurrentFolder.v1"],
};

#[cfg(not(feature = "release"))]
pub const CURRENT: &Identity = &DEV;
#[cfg(feature = "release")]
pub const CURRENT: &Identity = &RELEASE;

/// Dev-only instance scope (`ORIEL_INSTANCE_SCOPE`, letters / digits / `-` / `_`,
/// ≤ 32): suffixes the single-instance mutex and the hub class so tests, smokes
/// and the manual demo find each other and never the user's own Dev instance.
/// Ignored by release builds.
pub fn instance_scope() -> Option<String> {
    #[cfg(feature = "release")]
    return None;
    #[cfg(not(feature = "release"))]
    std::env::var("ORIEL_INSTANCE_SCOPE")
        .ok()
        .and_then(|s| valid_scope(&s).then_some(s))
}

pub fn valid_scope(scope: &str) -> bool {
    !scope.is_empty()
        && scope.len() <= 32
        && scope
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// `name` with the instance scope appended (`name.scope-<s>`), or unchanged.
pub fn scoped(name: &str, scope: Option<&str>) -> String {
    match scope {
        Some(s) => format!("{name}.scope-{s}"),
        None => name.to_string(),
    }
}

pub fn effective_app_user_model_id(scope: Option<&str>) -> String {
    scoped(
        CURRENT.app_user_model_id,
        scope.filter(|s| !cfg!(feature = "release") && valid_scope(s)),
    )
}

/// Extra arguments for a self-launch, including the separating leading space.
/// The raw launch tokenizer treats quotes as delimiters and has no escapes.
pub fn self_launch_args(
    scope: Option<&str>,
    localappdata: Option<&std::path::Path>,
) -> std::io::Result<String> {
    use std::io::{Error, ErrorKind};

    let Some(scope) = scope.filter(|_| !cfg!(feature = "release")) else {
        return Ok(String::new());
    };
    if !valid_scope(scope) {
        return Err(Error::new(ErrorKind::InvalidInput, "invalid Dev scope"));
    }
    let mut args = format!(" --dev-scope {scope}");
    if let Some(dir) = localappdata {
        let dir = valid_dev_data_dir(dir)
            .ok_or_else(|| Error::new(ErrorKind::InvalidInput, "invalid Dev LOCALAPPDATA"))?;
        if dir.contains([' ', '\t']) {
            args.push_str(&format!(" --dev-localappdata \"{dir}\""));
        } else {
            args.push_str(&format!(" --dev-localappdata {dir}"));
        }
    }
    Ok(args)
}

pub(crate) fn valid_dev_data_dir(dir: &std::path::Path) -> Option<&str> {
    dir.is_absolute()
        .then(|| dir.to_str())
        .flatten()
        .filter(|s| !s.contains(['"', '\0']))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dev_and_release_identities_differ_in_every_process_wide_name() {
        assert_ne!(DEV.app_user_model_id, RELEASE.app_user_model_id);
        assert_ne!(DEV.run_value_name, RELEASE.run_value_name);
        assert_ne!(DEV.mutex_name, RELEASE.mutex_name);
        assert_ne!(DEV.window_class, RELEASE.window_class);
        assert_ne!(DEV.hub_class, RELEASE.hub_class);
        assert_ne!(DEV.hub_class, DEV.window_class);
        assert_ne!(DEV.registered_messages, RELEASE.registered_messages);
    }
    #[test]
    fn instance_scope_suffixes_names_and_rejects_odd_values() {
        assert_eq!(scoped("A", None), "A");
        assert_eq!(scoped("A", Some("t1")), "A.scope-t1");
        assert!(valid_scope("m5-smoke_53"));
        assert!(!valid_scope(""));
        assert!(!valid_scope("a b"));
        assert!(!valid_scope("a\\b"));
        assert!(!valid_scope(&"x".repeat(33)));
    }
}
