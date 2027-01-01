//! Worker-owned Git/default-FM discovery and actions; owner inbox opens folders.
use super::*;
use advanced_page::{Git, Update};
#[cfg(feature = "release")]
use oriel_shell::archive_assoc::{self, Action as ArchiveAction};
use oriel_shell::{default_fm::SettingsAction, file_dialog_reg};

enum FileDialogAction {
    Query,
    Set(bool),
    Switch,
}

impl State {
    pub(super) fn visit_advanced(&mut self) {
        self.refresh_key_helper(None);
        let stalls = stall_watch::recent();
        let refresh = !stalls.is_empty() || !self.advanced.stalls.is_empty();
        self.advanced.stalls = stalls;
        self.advanced.stalls_expanded = false;
        if refresh {
            self.refresh_advanced();
        }
        if self.advanced.git == Git::Unchecked {
            self.advanced.git = Git::Pending;
            let no = self.no;
            let spawn = std::thread::Builder::new()
                .name("oriel-settings-git".into())
                .spawn(move || {
                    let started = Instant::now();
                    let mut service =
                        oriel_fs::git::Service::new(oriel_fs::git::Control::new(), |_| {});
                    let state = if service.discover().unwrap_or(false) {
                        let version = service.version.unwrap_or_default();
                        Git::Found(
                            version
                                .strip_prefix("git version ")
                                .unwrap_or(&version)
                                .to_owned(),
                        )
                    } else {
                        Git::Missing
                    };
                    hub::settings_message(Message::Advanced {
                        no,
                        update: Update::Git {
                            state,
                            ms: started.elapsed().as_secs_f64() * 1000.,
                        },
                    });
                });
            if let Err(e) = spawn {
                self.advanced.git = Git::Missing;
                error(&self.diag, &format!("advanced Git discovery: {e}"));
            }
        }
        self.query_associations();
    }
    pub(super) fn refresh_key_helper(&mut self, request: Option<bool>) {
        if !key_helper::control::available() {
            return;
        }
        let Some(revision) = self.advanced.begin_helper(request.is_some()) else {
            return;
        };
        let no = self.no;
        let worker = std::thread::Builder::new()
            .name("oriel-settings-helper".into())
            .spawn(move || {
                let (active, failure) = key_helper::control::refresh(request);
                hub::settings_message(Message::Advanced {
                    no,
                    update: Update::KeyHelper {
                        revision,
                        active,
                        failure,
                        requested: request.is_some(),
                    },
                });
            });
        if worker.is_err() {
            self.advanced
                .finish_helper(revision, self.advanced.helper_on);
            self.advanced.helper_error = Some(TextKey::Settings_KeyHelperFailed);
        } else if request.is_none() {
            return;
        }
        self.refresh_advanced();
    }

    pub(super) fn query_associations(&mut self) {
        let (fm, archive, dialog) = self.advanced.association_queries(CURRENT);
        if fm {
            self.start_default_fm(SettingsAction::Refresh);
        }
        #[cfg(feature = "release")]
        if archive {
            self.start_archive_assoc(ArchiveAction::Query);
        }
        if dialog {
            self.start_file_dialog_reg(FileDialogAction::Query);
        }
        if fm || archive || dialog {
            self.refresh_advanced();
        }
    }
    pub(super) fn refresh_advanced(&mut self) {
        let setting = self.store.explorer_takeover();
        if let Some(page) = self.pages[Page::Recommended as usize].as_mut() {
            self.advanced
                .decorate_takeover(&mut page.controls, CURRENT, setting);
            page.text.clear();
            if self.navigation.page == Page::Recommended {
                self.layout_scroll();
                self.dirty = true;
            }
        }
        if let Some(page) = self.pages[Page::Advanced as usize].as_mut() {
            page.controls = advanced_page::build(&self.advanced);
            self.binding.load(&mut page.controls, &self.settings);
            self.advanced
                .decorate_takeover(&mut page.controls, CURRENT, setting);
            page.text.clear();
            if self.navigation.page == Page::Advanced {
                self.layout_scroll();
            }
            self.dirty = true;
        }
    }
    pub(super) fn advanced_result(&mut self, update: Update) {
        match update {
            Update::KeyHelper {
                revision,
                active,
                failure,
                requested,
            } => {
                use key_helper::control::Failure;
                if !self.advanced.finish_helper(revision, active) {
                    return;
                }
                if requested {
                    self.advanced.helper_error = failure.map(|e| match e {
                        Failure::Cancelled => TextKey::Settings_KeyHelperCancelled,
                        Failure::Verification => TextKey::Settings_KeyHelperMismatch,
                        Failure::Maintenance => TextKey::Settings_KeyHelperFailed,
                    });
                }
                uia::auxiliary::invalidate();
            }
            Update::Git { state, ms } => {
                let mut fields = vec![("state", state.state()), ("ms", "")];
                let elapsed = format!("{ms:.3}");
                fields[1].1 = &elapsed;
                if let Some(version) = state.version() {
                    fields.push(("version", version));
                }
                record(&self.diag, "advanced_git", &fields);
                self.advanced.git = state;
            }
            #[cfg(feature = "release")]
            Update::DefaultFM {
                state,
                exported,
                after_failure,
            } => {
                self.advanced.fm_busy = false;
                self.advanced.fm_loaded = true;
                match state {
                    Ok(state) => {
                        self.advanced.fm = Some(state);
                        if exported {
                            self.advanced.message = Some(TextKey::Settings_DefaultFMExported);
                        }
                    }
                    Err(e) => {
                        if let Some(current) = after_failure {
                            self.advanced.fm = Some(current);
                        }
                        error(&self.diag, &format!("advanced default file manager: {e}"));
                        self.advanced.fm_error = true;
                    }
                }
            }
            #[cfg(feature = "release")]
            Update::Archive {
                state,
                launch_error,
                after_failure,
            } => {
                self.advanced.archive_busy = false;
                match state {
                    Ok(registered) => {
                        self.advanced.archive_registered = Some(registered);
                        if !registered {
                            self.advanced.archive_error = None;
                        }
                        if let Some(e) = launch_error {
                            self.advanced.archive_error =
                                Some(TextKey::Settings_ArchiveAssocOpenFailed);
                            error(&self.diag, &format!("open default apps: {e}"));
                        }
                    }
                    Err(e) => {
                        self.advanced.archive_error = Some(TextKey::Settings_AdvancedActionFailed);
                        if let Some(current) = after_failure {
                            self.advanced.archive_registered = Some(current);
                        }
                        error(&self.diag, &format!("archive associations: {e}"));
                    }
                }
            }
            Update::FileDialog {
                state,
                after_failure,
            } => {
                self.advanced.filedlg_busy = false;
                self.advanced.filedlg_loaded = true;
                match state {
                    Ok(state) => {
                        self.advanced.filedlg = Some(state);
                    }
                    Err(e) => {
                        if let Some(current) = after_failure {
                            self.advanced.filedlg = Some(current);
                        }
                        error(&self.diag, &format!("advanced file dialog takeover: {e}"));
                        self.advanced.filedlg_error = true;
                    }
                }
            }
        }
        self.refresh_advanced();
    }
    pub(super) fn advanced_action(&mut self, id: &str) -> bool {
        if id == "advanced.keyHelper" {
            self.refresh_key_helper(Some(!self.advanced.helper_on));
            return true;
        }
        if id == "advanced.stalls.toggle" {
            self.advanced.stalls_expanded = !self.advanced.stalls_expanded;
            uia::auxiliary::invalidate();
            self.refresh_advanced();
            return true;
        }
        let target = match id {
            "advanced.logs.open" | "advanced.logs.copy" => {
                Some(("logs", self.advanced.paths.logs()))
            }
            "advanced.dumps.open" | "advanced.dumps.copy" => {
                Some(("dumps", self.advanced.paths.dumps()))
            }
            "advanced.data.open" => Some(("data", self.advanced.paths.data.clone())),
            _ => None,
        };
        if let Some((target, path)) = target {
            if id.ends_with(".copy") {
                self.advanced.message = Some(
                    match oriel_shell::clipboard::set_text(
                        self.hwnd.0 as isize,
                        &path.to_string_lossy(),
                    ) {
                        Ok(_) => TextKey::Settings_AdvancedPathCopied,
                        Err(e) => {
                            error(&self.diag, &format!("copy diagnostic path: {e}"));
                            TextKey::Settings_AdvancedActionFailed
                        }
                    },
                );
                self.refresh_advanced();
            } else if let Some((owner, _)) = hub::settings_owner() {
                crash_notice::open_folder(owner, path, target);
            }
            return true;
        }
        if matches!(
            id,
            "advanced.fileDialog.switch"
                | "advanced.fileDialog.confirm"
                | "advanced.fileDialog.cancel"
        ) {
            if self.advanced.filedlg_switch(id) {
                self.start_file_dialog_reg(FileDialogAction::Switch);
            }
            self.refresh_advanced();
            return true;
        }
        if id == "advanced.explorerTakeover.repair" {
            self.apply_takeover(None);
            return true;
        }
        if !self.advanced.fm_enabled() {
            return false;
        }
        match id {
            "advanced.explorerTakeover.openDefaults" => {
                #[cfg(feature = "release")]
                if self.advanced.archive_registered == Some(true) {
                    self.start_archive_assoc(ArchiveAction::Open);
                }
            }
            "advanced.explorerTakeover.exportSet" => {
                self.start_default_fm(SettingsAction::ExportSet)
            }
            "advanced.explorerTakeover.exportRestore" => {
                self.start_default_fm(SettingsAction::ExportRestore)
            }
            _ => return false,
        }
        self.refresh_advanced();
        true
    }
    pub(super) fn apply_takeover(&mut self, request: Option<bool>) {
        use advanced_page::TakeoverAction::*;
        let setting = self.store.explorer_takeover();
        for action in self.advanced.actions(CURRENT, setting, request) {
            match action {
                Setting(on) => {
                    if let Err(e) = self.store.set("ExplorerTakeover", on.into()) {
                        error(&self.diag, &format!("settings control: {e}"));
                    }
                }
                Dialog(on) => self.start_file_dialog_reg(FileDialogAction::Set(on)),
                Folder(action) => self.start_default_fm(action),
                Register | Unregister => {
                    #[cfg(feature = "release")]
                    self.start_archive_assoc(if action == Register {
                        ArchiveAction::Register
                    } else {
                        ArchiveAction::Unregister
                    });
                }
            }
        }
        self.refresh_advanced();
    }
    #[cfg(not(feature = "release"))]
    fn start_default_fm(&mut self, _action: SettingsAction) {}
    fn start_file_dialog_reg(&mut self, action: FileDialogAction) {
        if advanced_page::dialog_isolated()
            || self.advanced.filedlg_isolated
            || self.advanced.filedlg_busy
        {
            return;
        }
        self.advanced.filedlg_busy = true;
        self.advanced.filedlg_error = false;
        let no = self.no;
        let spawned = std::thread::Builder::new()
            .name("oriel-settings-filedlg".into())
            .spawn(move || {
                let mut after_failure = None;
                let state = (|| -> std::result::Result<_, String> {
                    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
                    let result = match action {
                        FileDialogAction::Query => file_dialog_reg::query_current(&exe),
                        FileDialogAction::Set(enable) => file_dialog_reg::set_current(&exe, enable),
                        FileDialogAction::Switch => file_dialog_reg::switch_current(&exe),
                    };
                    // Refresh changed ownership without losing the original write error.
                    if result.is_err() && !matches!(action, FileDialogAction::Query) {
                        after_failure = file_dialog_reg::query_current(&exe).ok();
                    }
                    result.map_err(|e| e.to_string())
                })();
                hub::settings_message(Message::Advanced {
                    no,
                    update: Update::FileDialog {
                        state,
                        after_failure,
                    },
                });
            });
        if let Err(e) = spawned {
            self.advanced.filedlg_busy = false;
            self.advanced.filedlg_loaded = true;
            self.advanced.filedlg_error = true;
            error(&self.diag, &format!("advanced file dialog worker: {e}"));
        }
    }
    #[cfg(feature = "release")]
    fn start_archive_assoc(&mut self, action: ArchiveAction) {
        if !CURRENT.allows_default_associations || self.advanced.archive_busy {
            return;
        }
        self.advanced.archive_busy = true;
        if !matches!(action, ArchiveAction::Query)
            || self.advanced.archive_error != Some(TextKey::Settings_ArchiveAssocOpenFailed)
        {
            self.advanced.archive_error = None;
        }
        let no = self.no;
        let s = language::strings();
        let label = s.t(TextKey::Text_Archive);
        let description = s.t(TextKey::Settings_ArchiveAssoc);
        let spawned = std::thread::Builder::new()
            .name("oriel-settings-archive-assoc".into())
            .spawn(move || {
                let mut launch_error = None;
                let mut after_failure = None;
                let state = (|| -> std::result::Result<_, String> {
                    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
                    let query = matches!(action, ArchiveAction::Query);
                    let result = archive_assoc::settings_action(action, &exe, label, description);
                    if result.is_err() && !query {
                        after_failure = archive_assoc::settings_action(
                            ArchiveAction::Query,
                            &exe,
                            label,
                            description,
                        )
                        .ok()
                        .map(|(registered, _)| registered);
                    }
                    let (registered, launch) = result.map_err(|e| e.to_string())?;
                    launch_error = launch.err().map(|e| e.to_string());
                    Ok(registered)
                })();
                hub::settings_message(Message::Advanced {
                    no,
                    update: Update::Archive {
                        state,
                        launch_error,
                        after_failure,
                    },
                });
            });
        if let Err(e) = spawned {
            self.advanced.archive_busy = false;
            self.advanced.archive_error = Some(TextKey::Settings_AdvancedActionFailed);
            error(&self.diag, &e.to_string());
        }
    }
    #[cfg(feature = "release")]
    fn start_default_fm(&mut self, action: SettingsAction) {
        if !CURRENT.allows_default_associations || self.advanced.fm_busy {
            return;
        }
        self.advanced.fm_busy = true;
        self.advanced.fm_error = false;
        self.advanced.message = None;
        let no = self.no;
        let owner = self.hwnd.0 as isize;
        // The whole native association path is compiled out of Dev, in addition
        // to the service's identity and ClassesRoot guards.
        let spawned = std::thread::Builder::new()
            .name("oriel-settings-default-fm".into())
            .spawn(move || {
                let mut exported = false;
                let mut after_failure = None;
                let state = (|| -> std::result::Result<_, String> {
                    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
                    let result = oriel_shell::default_fm::settings_action(action, &exe);
                    if result.is_err() && action != SettingsAction::Refresh {
                        after_failure =
                            oriel_shell::default_fm::settings_action(SettingsAction::Refresh, &exe)
                                .ok();
                    }
                    let mut state = result.map_err(|e| e.to_string())?;
                    if let Some(reg) = state.reg.take() {
                        exported = save_reg(owner, action, &reg).map_err(|e| e.to_string())?;
                    }
                    Ok(state)
                })();
                hub::settings_message(Message::Advanced {
                    no,
                    update: Update::DefaultFM {
                        state,
                        exported,
                        after_failure,
                    },
                });
            });
        if let Err(e) = spawned {
            self.advanced.fm_busy = false;
            self.advanced.fm_loaded = true;
            self.advanced.fm_error = true;
            error(&self.diag, &e.to_string());
        }
    }
}

/// Native save dialog on its own STA worker; it never executes/imports the .reg.
#[cfg(feature = "release")]
fn save_reg(owner: isize, action: SettingsAction, text: &str) -> windows::core::Result<bool> {
    use windows::{
        core::w,
        Win32::{
            System::Com::*,
            UI::Shell::{Common::COMDLG_FILTERSPEC, *},
        },
    };
    // SAFETY: this newly spawned worker owns its STA and all dialog interfaces.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
    }
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            // SAFETY: balances this worker's successful CoInitializeEx.
            unsafe {
                CoUninitialize();
            }
        }
    }
    let _apartment = Apartment;
    // SAFETY: dialog lives on this STA, all strings outlive synchronous calls;
    // the owner is used only by the modal native dialog (no App state access).
    unsafe {
        let dialog: IFileSaveDialog = oriel_shell::file_dialog_reg::create_dialog()?;
        dialog.SetOptions(
            FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST | FOS_OVERWRITEPROMPT | FOS_NOCHANGEDIR,
        )?;
        let desktop: IShellItem = SHGetKnownFolderItem(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None)?;
        dialog.SetFolder(&desktop)?;
        let filter = HSTRING::from(oriel_core::catalogue::current(
            TextKey::Settings_DefaultFMRegFilter,
        ));
        dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
            pszName: PCWSTR(filter.as_ptr()),
            pszSpec: w!("*.reg"),
        }])?;
        dialog.SetDefaultExtension(w!("reg"))?;
        dialog.SetFileName(if action == SettingsAction::ExportSet {
            w!("OrielFolderSetDefault.reg")
        } else {
            w!("OrielFolderRestoreDefault.reg")
        })?;
        if let Err(e) = dialog.Show(HWND(owner as _)) {
            if e.code() == windows::core::HRESULT::from_win32(ERROR_CANCELLED.0) {
                return Ok(false);
            }
            return Err(e);
        }
        let item = dialog.GetResult()?;
        let native = item.GetDisplayName(SIGDN_FILESYSPATH)?;
        let path = native.to_string();
        CoTaskMemFree(Some(native.0 as _));
        let path = path?;
        // UTF-16LE BOM is the native .reg text format, never imported automatically.
        let bytes = std::iter::once(0xfeffu16)
            .chain(text.encode_utf16())
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>();
        std::fs::write(path, bytes)
            .map_err(|e| windows::core::Error::new(E_FAIL, e.to_string()))?;
    }
    Ok(true)
}
