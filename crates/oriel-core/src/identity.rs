//! Compile-time application identity; Dev is the default.

pub const DEV_DATA_ROOT: &str = r"D:\project\Orielfolder\dev-data";
pub const DEV_SCRATCH: &str = r"D:\project\Orielfolder\dev-data\scratch";

#[derive(Debug)]
pub struct Identity {
    pub allows_default_associations: bool,
    /// Default of `MinimizeToTray`. Dev exits with its last window, so it can be rebuilt.
    pub closes_to_tray: bool,
    pub display_name: &'static str,
    pub app_user_model_id: &'static str,
    pub run_value_name: &'static str,
    pub exe_name: &'static str,
    pub filedlg_proxy_dll_name: &'static str,
    pub filedlg_proxy32_dll_name: &'static str,
    pub filedlg_pipe_name: &'static str,
    pub thumbs_exe_name: &'static str,
    pub browserhost_exe_name: &'static str,
    pub browser_host: &'static str,
    pub browser_pipe_name: &'static str,
    pub extension_id: &'static str,
    pub pdfhost_exe_name: &'static str,
    pub officehost_exe_name: &'static str,
    pub archive_staging_prefix: &'static str,
    pub archive_open_dir: &'static str,
    pub archive_preview_dir: &'static str,
    pub preview_cache_dir_name: &'static str,
    /// Annotation exports (08 §6.5); never cleaned automatically.
    pub marked_dir_name: &'static str,
    pub name_index_file_name: &'static str,
    /// For the indexes of drives that are not part of the main one.
    pub other_name_indexes_dir_name: &'static str,
    pub connections_file_name: &'static str,
    pub credentials_file_name: &'static str,
    pub folder_tags_file_name: &'static str,
    pub folder_icons_file_name: &'static str,
    /// Icons taken from other files, beside `folder_icons_file_name`.
    pub folder_icon_images_dir_name: &'static str,
    pub favorites_snapshot_file_name: &'static str,
    pub data_dir_name: &'static str,
    pub mutex_name: &'static str,
    pub window_class: &'static str,
    /// Message-only process hub (M5.3): the single-instance receiver.
    pub hub_class: &'static str,
    /// Parameterless registered message posted to the hub by Setup.
    pub exit_for_update: &'static str,
    pub product_id: &'static str,
    pub current_folder_message: &'static str,
}

pub const DEV: Identity = Identity {
    allows_default_associations: false,
    closes_to_tray: false,
    display_name: "OrielFolder Dev",
    app_user_model_id: "OrielFolder.Dev",
    run_value_name: "OrielFolderDev",
    exe_name: "OrielFolderDev.exe",
    filedlg_proxy_dll_name: "OrielFolderDev.FileDialogProxy.dll",
    filedlg_proxy32_dll_name: "OrielFolderDev.FileDialogProxy32.dll",
    filedlg_pipe_name: "OrielFolderDev.FileDialog.v1",
    thumbs_exe_name: "OrielFolderDev.Thumbs.exe",
    browserhost_exe_name: "OrielFolderDev.BrowserHost.exe",
    browser_host: "com.orielfolder.downloads_dev",
    browser_pipe_name: "OrielFolderDev.Browser.v1",
    extension_id: "hhhlambfmdlcpffmdbcelnjhccpjjgbl",
    pdfhost_exe_name: "OrielFolderDev.PdfHost.exe",
    officehost_exe_name: "OrielFolderDev.OfficeHost.exe",
    preview_cache_dir_name: "preview-cache-v2",
    marked_dir_name: "marked-files",
    name_index_file_name: "name-index.bin",
    other_name_indexes_dir_name: "name-indexes",
    connections_file_name: "connections.json",
    credentials_file_name: "credentials.dat",
    folder_tags_file_name: "folder-tags.json",
    folder_icons_file_name: "folder-icons.json",
    folder_icon_images_dir_name: "folder-icons",
    favorites_snapshot_file_name: "favorites-snapshot.json",
    archive_staging_prefix: "OrielFolderDevArchive_",
    archive_open_dir: "OrielFolderDev_Archive",
    archive_preview_dir: "OrielFolderDevArchive_preview",
    data_dir_name: "OrielFolderDev",
    mutex_name: "Local\\OrielFolderDev.SingleInstance.v1",
    window_class: "OrielFolderDev.Main",
    hub_class: "OrielFolderDev.Hub.v1",
    exit_for_update: "OrielFolderDev.ExitForUpdate.v1",
    product_id: "0CB0E605-C65B-4C45-B4CC-30759391575C",
    current_folder_message: "OrielFolderDev.GetCurrentFolder.v1",
};

pub const RELEASE: Identity = Identity {
    allows_default_associations: true,
    closes_to_tray: true,
    display_name: "OrielFolder",
    app_user_model_id: "OrielFolder",
    run_value_name: "OrielFolder",
    exe_name: "OrielFolder.exe",
    filedlg_proxy_dll_name: "OrielFolder.FileDialogProxy.dll",
    filedlg_proxy32_dll_name: "OrielFolder.FileDialogProxy32.dll",
    filedlg_pipe_name: "OrielFolder.FileDialog.v1",
    thumbs_exe_name: "OrielFolder.Thumbs.exe",
    browserhost_exe_name: "OrielFolder.BrowserHost.exe",
    browser_host: "com.orielfolder.downloads",
    browser_pipe_name: "OrielFolder.Browser.v1",
    extension_id: "kfchmangjffafhlpapahinahggfokmml",
    pdfhost_exe_name: "OrielFolder.PdfHost.exe",
    officehost_exe_name: "OrielFolder.OfficeHost.exe",
    preview_cache_dir_name: "preview-cache-v2",
    marked_dir_name: "marked-files",
    name_index_file_name: "name-index.bin",
    other_name_indexes_dir_name: "name-indexes",
    connections_file_name: "connections.json",
    credentials_file_name: "credentials.dat",
    folder_tags_file_name: "folder-tags.json",
    folder_icons_file_name: "folder-icons.json",
    folder_icon_images_dir_name: "folder-icons",
    favorites_snapshot_file_name: "favorites-snapshot.json",
    archive_staging_prefix: "OrielFolderArchive_",
    archive_open_dir: "OrielFolder_Archive",
    archive_preview_dir: "OrielFolderArchive_preview",
    data_dir_name: "OrielFolder",
    mutex_name: "Local\\OrielFolder.SingleInstance.v1",
    window_class: "OrielFolder.Main",
    hub_class: "OrielFolder.Hub.v1",
    exit_for_update: "OrielFolder.ExitForUpdate.v1",
    product_id: "C0DC1E62-1BE8-43CD-AE5D-4ACAC85F009F",
    current_folder_message: "OrielFolder.GetCurrentFolder.v1",
};

#[cfg(not(feature = "release"))]
pub const CURRENT: &Identity = &DEV;
#[cfg(feature = "release")]
pub const CURRENT: &Identity = &RELEASE;

// Cargo's bin targets have fixed names even with the release feature.
pub const CARGO_THUMBS: &str = "OrielFolderDev-Thumbs.exe";
pub const CARGO_BROWSERHOST: &str = "OrielFolderDev-BrowserHost.exe";
pub const CARGO_PDFHOST: &str = "OrielFolderDev-PdfHost.exe";
pub const CARGO_OFFICEHOST: &str = "OrielFolderDev-OfficeHost.exe";

pub const CARGO_FILEDLG_PROXY_DLL: &str = "oriel_filedlg_proxy.dll";

impl Identity {
    /// Cargo artifact -> filename beside the installed application.
    pub const fn exe_mapping(&self) -> [(&'static str, &'static str); 5] {
        [
            ("OrielFolderDev.exe", self.exe_name),
            (CARGO_THUMBS, self.thumbs_exe_name),
            (CARGO_PDFHOST, self.pdfhost_exe_name),
            (CARGO_OFFICEHOST, self.officehost_exe_name),
            (CARGO_BROWSERHOST, self.browserhost_exe_name),
        ]
    }

    /// Takes a verified Dev scratch directory and the caller's isolation decision.
    /// The result includes the identity-specific data directory and the v2 leaf.
    pub fn preview_cache_root(
        &self,
        local_app_data: &std::path::Path,
        dev_scratch: Option<&std::path::Path>,
        isolated_local_app_data: bool,
    ) -> std::path::PathBuf {
        let base = match dev_scratch {
            Some(path) if self.exe_name == DEV.exe_name && !isolated_local_app_data => path,
            _ => local_app_data,
        };
        base.join(self.data_dir_name)
            .join(self.preview_cache_dir_name)
    }
}

impl Identity {
    /// `marked-files` root: release → `Documents\<data dir>`; Dev → `<DEV_SCRATCH>\<data dir>`
    /// when the scratch directory exists and the run is not isolated, the isolated
    /// `LOCALAPPDATA\<data dir>` for isolated runs (smokes stay off the user's
    /// Documents), else `Documents\<data dir>`.
    pub fn marked_files_root(
        &self,
        documents: &std::path::Path,
        local_app_data: &std::path::Path,
        dev_scratch: Option<&std::path::Path>,
        isolated_local_app_data: bool,
    ) -> std::path::PathBuf {
        let base = if self.exe_name != DEV.exe_name {
            documents
        } else if isolated_local_app_data {
            local_app_data
        } else {
            dev_scratch.unwrap_or(documents)
        };
        base.join(self.data_dir_name).join(self.marked_dir_name)
    }
}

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
    fn dev_scratch_is_under_dev_data() {
        assert_eq!(
            std::path::Path::new(DEV_DATA_ROOT).join("scratch"),
            std::path::Path::new(DEV_SCRATCH)
        );
    }

    #[test]
    fn cargo_artifacts_map_to_dev_executables() {
        assert_eq!(
            DEV.exe_mapping(),
            [
                ("OrielFolderDev.exe", "OrielFolderDev.exe"),
                ("OrielFolderDev-Thumbs.exe", "OrielFolderDev.Thumbs.exe"),
                ("OrielFolderDev-PdfHost.exe", "OrielFolderDev.PdfHost.exe"),
                (
                    "OrielFolderDev-OfficeHost.exe",
                    "OrielFolderDev.OfficeHost.exe"
                ),
                (
                    "OrielFolderDev-BrowserHost.exe",
                    "OrielFolderDev.BrowserHost.exe"
                ),
            ]
        );
    }

    #[test]
    fn cargo_artifacts_keep_their_names_for_release_packaging() {
        assert_eq!(
            RELEASE.exe_mapping(),
            [
                ("OrielFolderDev.exe", "OrielFolder.exe"),
                ("OrielFolderDev-Thumbs.exe", "OrielFolder.Thumbs.exe"),
                ("OrielFolderDev-PdfHost.exe", "OrielFolder.PdfHost.exe"),
                (
                    "OrielFolderDev-OfficeHost.exe",
                    "OrielFolder.OfficeHost.exe"
                ),
                (
                    "OrielFolderDev-BrowserHost.exe",
                    "OrielFolder.BrowserHost.exe"
                ),
            ]
        );
    }

    #[test]
    fn dev_and_release_identities_differ_in_every_process_wide_name() {
        const { assert!(!DEV.allows_default_associations && RELEASE.allows_default_associations) };
        assert_ne!(DEV.app_user_model_id, RELEASE.app_user_model_id);
        assert_ne!(DEV.run_value_name, RELEASE.run_value_name);
        assert_ne!(DEV.mutex_name, RELEASE.mutex_name);
        assert_ne!(DEV.window_class, RELEASE.window_class);
        assert_ne!(DEV.hub_class, RELEASE.hub_class);
        assert_ne!(DEV.exit_for_update, RELEASE.exit_for_update);
        assert_ne!(DEV.product_id, RELEASE.product_id);
        assert_ne!(DEV.hub_class, DEV.window_class);
        assert_ne!(DEV.current_folder_message, RELEASE.current_folder_message);
        assert_ne!(DEV.browser_pipe_name, RELEASE.browser_pipe_name);
        assert_ne!(DEV.pdfhost_exe_name, RELEASE.pdfhost_exe_name);
        assert_ne!(DEV.officehost_exe_name, RELEASE.officehost_exe_name);
        assert_eq!(DEV.preview_cache_dir_name, RELEASE.preview_cache_dir_name);
        assert_eq!(DEV.marked_dir_name, RELEASE.marked_dir_name);
    }
    #[test]
    fn folder_tags_use_identity_data_roots() {
        assert_eq!(DEV.connections_file_name, "connections.json");
        assert_eq!(RELEASE.connections_file_name, DEV.connections_file_name);
        assert_eq!(DEV.credentials_file_name, "credentials.dat");
        assert_eq!(RELEASE.credentials_file_name, DEV.credentials_file_name);
        assert_ne!(DEV.data_dir_name, RELEASE.data_dir_name);
        assert_eq!(DEV.name_index_file_name, "name-index.bin");
        assert_eq!(RELEASE.name_index_file_name, DEV.name_index_file_name);
        for identity in [DEV, RELEASE] {
            assert_eq!(identity.other_name_indexes_dir_name, "name-indexes");
        }
        assert_eq!(DEV.folder_tags_file_name, "folder-tags.json");
        assert_eq!(RELEASE.folder_tags_file_name, "folder-tags.json");
        for identity in [DEV, RELEASE] {
            assert_eq!(identity.folder_icons_file_name, "folder-icons.json");
            assert_eq!(identity.folder_icon_images_dir_name, "folder-icons");
        }
        assert_ne!(DEV.data_dir_name, RELEASE.data_dir_name);
    }
    #[test]
    fn favorites_snapshots_use_identity_data_roots() {
        assert_eq!(DEV.favorites_snapshot_file_name, "favorites-snapshot.json");
        assert_eq!(
            DEV.favorites_snapshot_file_name,
            RELEASE.favorites_snapshot_file_name
        );
        assert_ne!(DEV.data_dir_name, RELEASE.data_dir_name);
    }
    #[test]
    fn marked_files_root_follows_identity_and_isolation() {
        use std::path::Path;
        let docs = Path::new(r"C:\Users\u\Documents");
        let local = Path::new(r"D:\smoke\local");
        let scratch = Path::new(DEV_SCRATCH);
        assert_eq!(
            DEV.marked_files_root(docs, local, Some(scratch), false),
            scratch.join(r"OrielFolderDev\marked-files")
        );
        assert_eq!(
            DEV.marked_files_root(docs, local, Some(scratch), true),
            local.join(r"OrielFolderDev\marked-files")
        );
        assert_eq!(
            DEV.marked_files_root(docs, local, None, false),
            docs.join(r"OrielFolderDev\marked-files")
        );
        assert_eq!(
            RELEASE.marked_files_root(docs, local, Some(scratch), true),
            docs.join(r"OrielFolder\marked-files")
        );
    }
    #[test]
    fn cache_root_prefers_isolated_dev_and_release_local_app_data() {
        use std::path::Path;
        let local = Path::new(r"D:\smoke\local");
        let scratch = Path::new(DEV_SCRATCH);
        assert_eq!(
            DEV.preview_cache_root(local, Some(scratch), false),
            scratch.join(r"OrielFolderDev\preview-cache-v2")
        );
        assert_eq!(
            DEV.preview_cache_root(local, Some(scratch), true),
            local.join(r"OrielFolderDev\preview-cache-v2")
        );
        assert_eq!(
            DEV.preview_cache_root(local, None, false),
            local.join(r"OrielFolderDev\preview-cache-v2")
        );
        assert_eq!(
            RELEASE.preview_cache_root(local, Some(scratch), false),
            local.join(r"OrielFolder\preview-cache-v2")
        );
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
