//! In-app update coordinator shared by the hub timer, tray notifications, and Settings -> About.
//!
//! No WinHTTP/WinTrust call or `updates\` filesystem read ever runs before `first_frame`.
//! Every network/verify/launch operation runs on a detached short-lived named thread and is
//! never joined on process exit.

use super::*;
use oriel_core::{
    build_info,
    catalogue::{format_pattern, Key as TextKey},
    identity::CURRENT,
};
use oriel_shell::update::{
    self,
    install::{
        check_pending_on_startup, clear_pending, current_is_installed_copy,
        verify_and_launch_installer, LaunchResult, PendingOutcome, PendingUpdate,
    },
    manifest::{Manifest, Version},
    net::{cleanup_updates_dir, download_installer, fetch_manifest, CancelToken, NetError},
    verify::{SignatureStatus, SignerPolicy},
};
use std::{
    path::PathBuf,
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};

/// Posted to the hub window: `wParam = 1` starts post-first-frame init + hourly timer;
/// `wParam = 2` drains a pending tray balloon notification on the hub thread.
pub(super) const WM_UPDATE_HUB: u32 = WM_APP + 97;
pub(super) const TIMER_HUB_UPDATE: usize = 2;

const DEFAULT_FIRST_DELAY_MS: u32 = 60_000;
const DEFAULT_INTERVAL_MS: u32 = 3_600_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum FailKind {
    Network,
    Manifest,
    Policy,
    Http(u32),
    Size,
    Hash,
    Unsigned,
    SignatureInvalid,
    UntrustedSigner,
    Io,
}

impl FailKind {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Network => "network",
            Self::Manifest => "manifest",
            Self::Policy => "policy",
            Self::Http(_) => "http",
            Self::Size => "size",
            Self::Hash => "hash",
            Self::Unsigned => "unsigned",
            Self::SignatureInvalid => "signature_invalid",
            Self::UntrustedSigner => "untrusted_signer",
            Self::Io => "io",
        }
    }

    pub fn localized_text(&self, s: &crate::strings::Strings) -> String {
        match self {
            Self::Network => s.t(TextKey::Settings_UpdateErrNetwork).into(),
            Self::Manifest => s.t(TextKey::Settings_UpdateErrManifest).into(),
            Self::Policy => s.t(TextKey::Settings_UpdateErrPolicy).into(),
            Self::Http(code) => format_pattern(s.t(TextKey::Settings_UpdateErrHttp), &[code]),
            Self::Size => s.t(TextKey::Settings_UpdateErrSize).into(),
            Self::Hash => s.t(TextKey::Settings_UpdateErrHash).into(),
            Self::Unsigned => s.t(TextKey::Settings_UpdateErrUnsigned).into(),
            Self::SignatureInvalid => s.t(TextKey::Settings_UpdateErrSigInvalid).into(),
            Self::UntrustedSigner => s.t(TextKey::Settings_UpdateErrUntrustedSigner).into(),
            Self::Io => s.t(TextKey::Settings_UpdateErrIo).into(),
        }
    }
}

fn classify_error(err: &NetError) -> FailKind {
    match err {
        NetError::Policy(_) => FailKind::Policy,
        NetError::Manifest(_) => FailKind::Manifest,
        NetError::HttpStatus(code) => FailKind::Http(*code),
        NetError::TooManyRedirects | NetError::Network(_) | NetError::Cancelled => {
            FailKind::Network
        }
        NetError::SizeMismatch { .. } => FailKind::Size,
        NetError::HashMismatch { .. } => FailKind::Hash,
        NetError::Signature(SignatureStatus::Unsigned) => FailKind::Unsigned,
        NetError::Signature(SignatureStatus::UntrustedSigner { .. }) => FailKind::UntrustedSigner,
        NetError::Signature(_) => FailKind::SignatureInvalid,
        NetError::Io(_) => FailKind::Io,
    }
}

fn is_verify_error(err: &NetError) -> bool {
    matches!(
        err,
        NetError::SizeMismatch { .. } | NetError::HashMismatch { .. } | NetError::Signature(_)
    )
}

#[derive(Clone, Debug)]
pub(super) enum Status {
    Unchecked,
    DevUnconfigured,
    Checking,
    UpToDate {
        current: String,
    },
    Available {
        manifest: Manifest,
        can_install: bool,
        release_page_only: bool,
    },
    Downloading {
        manifest: Manifest,
        can_install: bool,
        downloaded: u64,
        total: u64,
    },
    Verifying {
        manifest: Manifest,
    },
    Downloaded {
        manifest: Manifest,
        path: PathBuf,
        can_install: bool,
    },
    ConfirmingInstall {
        to_version: String,
        size: u64,
        sha256: String,
        path: PathBuf,
        manifest: Option<Manifest>,
    },
    Launching {
        version: String,
    },
    CheckFailed {
        reason: FailKind,
        detail: String,
    },
    DownloadFailed {
        manifest: Manifest,
        can_install: bool,
        reason: FailKind,
        detail: String,
    },
    VerifyFailed {
        manifest: Manifest,
        can_install: bool,
        reason: FailKind,
        detail: String,
    },
    PendingIncomplete {
        pending: PendingUpdate,
        can_install: bool,
    },
}

impl Status {
    pub fn kind_name(&self) -> &'static str {
        match self {
            Self::Unchecked => "unchecked",
            Self::DevUnconfigured => "dev_unconfigured",
            Self::Checking => "checking",
            Self::UpToDate { .. } => "up_to_date",
            Self::Available { .. } => "available",
            Self::Downloading { .. } => "downloading",
            Self::Verifying { .. } => "verifying",
            Self::Downloaded { .. } => "downloaded",
            Self::ConfirmingInstall { .. } => "confirming_install",
            Self::Launching { .. } => "launching",
            Self::CheckFailed { .. } => "check_failed",
            Self::DownloadFailed { .. } => "download_failed",
            Self::VerifyFailed { .. } => "verify_failed",
            Self::PendingIncomplete { .. } => "pending_incomplete",
        }
    }

    pub fn is_busy(&self) -> bool {
        matches!(
            self,
            Self::Checking
                | Self::Downloading { .. }
                | Self::Verifying { .. }
                | Self::Launching { .. }
        )
    }

    /// Auto-check must also skip while an install confirmation prompt is open.
    pub fn blocks_auto_check(&self) -> bool {
        self.is_busy() || matches!(self, Self::ConfirmingInstall { .. })
    }

    pub fn has_available_badge(&self) -> bool {
        matches!(
            self,
            Self::Available { .. }
                | Self::Downloading { .. }
                | Self::Verifying { .. }
                | Self::Downloaded { .. }
                | Self::ConfirmingInstall { .. }
                | Self::PendingIncomplete { .. }
        )
    }
}

struct SharedState {
    status: Status,
    cancel: Option<CancelToken>,
    pending_balloon: Option<(String, String)>,
    started: bool,
}

static STATE: Mutex<SharedState> = Mutex::new(SharedState {
    status: Status::Unchecked,
    cancel: None,
    pending_balloon: None,
    started: false,
});

fn lock_state() -> std::sync::MutexGuard<'static, SharedState> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

fn is_release() -> bool {
    cfg!(feature = "release")
}

fn current_version() -> Version {
    Version::parse(build_info::VERSION).unwrap_or(Version {
        major: 2,
        minor: 0,
        patch: 0,
    })
}

fn dev_update_url() -> Option<String> {
    #[cfg(feature = "release")]
    {
        None
    }
    #[cfg(not(feature = "release"))]
    {
        std::env::var("ORIEL_TEST_UPDATE_URL")
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
    }
}

fn dev_signers() -> Option<String> {
    #[cfg(feature = "release")]
    {
        None
    }
    #[cfg(not(feature = "release"))]
    {
        std::env::var("ORIEL_TEST_UPDATE_SIGNERS")
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
    }
}

fn dev_install_dir_override() -> Option<PathBuf> {
    #[cfg(feature = "release")]
    {
        None
    }
    #[cfg(not(feature = "release"))]
    {
        std::env::var_os("ORIEL_TEST_UPDATE_INSTALL_DIR")
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
    }
}

fn dev_auto_confirm() -> bool {
    #[cfg(feature = "release")]
    {
        false
    }
    #[cfg(not(feature = "release"))]
    {
        std::env::var("ORIEL_TEST_UPDATE_AUTOCONFIRM").as_deref() == Ok("1")
    }
}

fn dev_launch_stub() -> Option<PathBuf> {
    #[cfg(feature = "release")]
    {
        None
    }
    #[cfg(not(feature = "release"))]
    {
        std::env::var_os("ORIEL_TEST_UPDATE_LAUNCH_STUB")
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
    }
}

fn dev_launch_exe() -> Option<PathBuf> {
    #[cfg(feature = "release")]
    {
        None
    }
    #[cfg(not(feature = "release"))]
    {
        std::env::var_os("ORIEL_TEST_UPDATE_LAUNCH_EXE")
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
    }
}

fn dev_installer_args() -> Vec<String> {
    #[cfg(feature = "release")]
    {
        Vec::new()
    }
    #[cfg(not(feature = "release"))]
    {
        let Some(raw) = std::env::var_os("ORIEL_TEST_UPDATE_INSTALLER_ARGS") else {
            return Vec::new();
        };
        let Some(text) = raw.to_str() else {
            hub::hub_event("update_test_args_rejected", &[("reason", "non_utf8")]);
            return Vec::new();
        };
        let parsed = oriel_shell::update::install::parse_test_installer_args(text);
        if !parsed.rejected.is_empty() {
            let rejected_summary = parsed
                .rejected
                .iter()
                .map(|s| s.replace('\0', "\\0"))
                .collect::<Vec<_>>()
                .join(" ");
            hub::hub_event(
                "update_test_args_rejected",
                &[
                    ("count", &parsed.rejected.len().to_string()),
                    ("rejected", &rejected_summary),
                ],
            );
        }
        parsed.accepted
    }
}

fn first_delay_ms() -> u32 {
    #[cfg(not(feature = "release"))]
    if let Ok(raw) = std::env::var("ORIEL_TEST_UPDATE_FIRST_DELAY_MS") {
        if let Ok(ms) = raw.trim().parse::<u32>() {
            return ms.max(10);
        }
    }
    DEFAULT_FIRST_DELAY_MS
}

fn interval_ms() -> u32 {
    #[cfg(not(feature = "release"))]
    if let Ok(raw) = std::env::var("ORIEL_TEST_UPDATE_INTERVAL_MS") {
        if let Ok(ms) = raw.trim().parse::<u32>() {
            return ms.max(50);
        }
    }
    DEFAULT_INTERVAL_MS
}

fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis().min(9_000_000_000_000_000) as i64)
        .unwrap_or(0)
}

fn notify_settings() {
    hub::settings_message(super::settings_window::Message::UpdaterChanged);
}

fn queue_balloon(title: String, body: String) {
    lock_state().pending_balloon = Some((title, body));
    hub::post_update_balloon();
}

pub(super) fn snapshot() -> Status {
    let status = lock_state().status.clone();
    if matches!(status, Status::Unchecked) && !is_release() && dev_update_url().is_none() {
        return Status::DevUnconfigured;
    }
    status
}

pub(super) fn has_available_update() -> bool {
    lock_state().status.has_available_badge()
}

/// Called on the hub thread via `WM_UPDATE_HUB` (only after `first_frame`).
pub(super) fn on_hub_message(hwnd: HWND, action: usize) {
    match action {
        1 => start_on_hub(hwnd),
        2 => {
            if let Some((title, body)) = lock_state().pending_balloon.take() {
                let shown = tray::show_balloon(&title, &body);
                hub::hub_event("update_balloon", &[("shown", &shown.to_string())]);
            }
        }
        _ => {}
    }
}

fn start_on_hub(hwnd: HWND) {
    {
        let mut s = lock_state();
        if s.started {
            return;
        }
        s.started = true;
    }
    if hub::process_exiting() {
        return;
    }
    if let Some(shared) = hub::shared() {
        let updates_dir = shared.paths.updates();
        let cur_ver = current_version();
        let dev = !is_release();
        let install_override = dev_install_dir_override();
        let _ = std::thread::Builder::new()
            .name("oriel-update-pending".into())
            .spawn(move || {
                let outcome = check_pending_on_startup(&updates_dir, dev, cur_ver);
                match outcome {
                    PendingOutcome::None => {
                        hub::hub_event("update_pending_none", &[]);
                        if dev && dev_update_url().is_none() {
                            let mut s = lock_state();
                            if matches!(s.status, Status::Unchecked) {
                                s.status = Status::DevUnconfigured;
                            }
                        }
                    }
                    PendingOutcome::Completed { from, to } => {
                        let tray_ok = tray::available();
                        hub::hub_event(
                            "update_pending_done",
                            &[("from", &from), ("to", &to), ("tray", &tray_ok.to_string())],
                        );
                        let title = format_pattern(
                            oriel_core::catalogue::current(TextKey::Settings_UpdateCompletedTitle),
                            &[&CURRENT.display_name],
                        );
                        let body = format_pattern(
                            oriel_core::catalogue::current(TextKey::Settings_UpdateCompletedBody),
                            &[&to],
                        );
                        queue_balloon(title, body);
                    }
                    PendingOutcome::Superseded { from, to } => {
                        hub::hub_event(
                            "update_pending_superseded",
                            &[("from", &from), ("to", &to)],
                        );
                        if dev && dev_update_url().is_none() {
                            let mut s = lock_state();
                            if matches!(s.status, Status::Unchecked) {
                                s.status = Status::DevUnconfigured;
                            }
                        }
                    }
                    PendingOutcome::Incomplete(pending) => {
                        let installed = current_is_installed_copy(install_override.as_deref());
                        let can_install = update::can_one_click_install(
                            is_release(),
                            build_info::RELEASE_SIGNER_FINGERPRINTS,
                            installed,
                        );
                        hub::hub_event(
                            "update_pending_incomplete",
                            &[
                                ("from", &pending.from),
                                ("to", &pending.to),
                                ("log", &pending.log),
                            ],
                        );
                        {
                            let mut s = lock_state();
                            if matches!(s.status, Status::Unchecked | Status::DevUnconfigured) {
                                s.status = Status::PendingIncomplete {
                                    pending,
                                    can_install,
                                };
                            }
                        }
                        notify_settings();
                    }
                }
            });
    }
    arm_timer(hwnd, first_delay_ms());
}

fn arm_timer(hwnd: HWND, delay_ms: u32) {
    if hub::process_exiting() {
        return;
    }
    // SAFETY: hub-thread-owned message window and unique timer ID.
    unsafe {
        let _ = SetTimer(hwnd, TIMER_HUB_UPDATE, delay_ms.max(10), None);
    }
}

/// Hub timer callback: runs on hub thread, spawns a short-lived worker only when due.
pub(super) fn on_hub_timer(hwnd: HWND) {
    // SAFETY: hub-thread-owned one-shot timer.
    unsafe {
        let _ = KillTimer(hwnd, TIMER_HUB_UPDATE);
    }
    if hub::process_exiting() {
        return;
    }
    let Some(shared) = hub::shared() else {
        return;
    };
    let interval = interval_ms();
    let settings = shared.store.snapshot();
    if !settings.get_bool("UpdateAutoCheck").unwrap_or(true) {
        hub::hub_event("update_auto_skip", &[("reason", "disabled")]);
        arm_timer(hwnd, interval);
        return;
    }
    if !is_release() && dev_update_url().is_none() {
        hub::hub_event("update_auto_skip", &[("reason", "dev_unconfigured")]);
        return;
    }
    let last_ms = settings.get_i64("UpdateLastCheck").unwrap_or(0).max(0);
    let now_ms = now_unix_ms();
    if last_ms > 0 && now_ms >= last_ms {
        let elapsed = (now_ms - last_ms) as u64;
        if elapsed < u64::from(interval) {
            let remaining = (u64::from(interval) - elapsed).clamp(10, u64::from(u32::MAX)) as u32;
            hub::hub_event(
                "update_auto_skip",
                &[
                    ("reason", "interval"),
                    ("remaining_ms", &remaining.to_string()),
                ],
            );
            arm_timer(hwnd, remaining);
            return;
        }
    }
    start_check(true);
    arm_timer(hwnd, interval);
}

pub(super) fn check_manual() {
    start_check(false);
}

fn start_check(auto: bool) {
    let source = if auto { "auto" } else { "manual" };
    let Some(shared) = hub::shared() else {
        return;
    };

    let dev_url = dev_update_url();
    let url = match update::active_manifest_url(dev_url.as_deref()) {
        Ok(Some(url)) => url,
        Ok(None) => {
            if !auto {
                lock_state().status = Status::DevUnconfigured;
                notify_settings();
            } else {
                hub::hub_event("update_auto_skip", &[("reason", "dev_unconfigured")]);
            }
            return;
        }
        Err(err) => {
            let detail = err.to_string();
            hub::hub_event(
                "update_check_fail",
                &[
                    ("source", source),
                    ("reason", "policy"),
                    ("detail", &detail),
                ],
            );
            let _ = shared.store.set("UpdateLastCheck", now_unix_ms().into());
            if !auto {
                lock_state().status = Status::CheckFailed {
                    reason: FailKind::Policy,
                    detail,
                };
                notify_settings();
            }
            return;
        }
    };

    let cancel = CancelToken::new();
    let prior_status;
    {
        let mut s = lock_state();
        if (auto && s.status.blocks_auto_check()) || (!auto && s.status.is_busy()) {
            if auto {
                hub::hub_event("update_auto_skip", &[("reason", "busy")]);
            }
            return;
        }
        prior_status = s.status.clone();
        if !auto {
            s.cancel = Some(cancel.clone());
            s.status = Status::Checking;
        }
    }
    if !auto {
        notify_settings();
    }
    hub::hub_event("update_check_begin", &[("source", source)]);

    let policy = update::active_policy(is_release());
    let ua = update::user_agent(CURRENT, build_info::VERSION);
    let updates_dir = shared.paths.updates();
    let cur_ver = current_version();
    let dev = !is_release();
    let install_override = dev_install_dir_override();
    let keep_installer = match &prior_status {
        Status::PendingIncomplete { pending, .. } => Some(pending.installer.clone()),
        _ => None,
    };

    let spawned = std::thread::Builder::new()
        .name("oriel-update-check".into())
        .spawn(move || {
            cleanup_updates_dir(&updates_dir, dev, cur_ver, keep_installer.as_deref());
            let result = fetch_manifest(&url, policy, &ua, &cancel);
            let _ = shared.store.set("UpdateLastCheck", now_unix_ms().into());

            if hub::process_exiting() {
                return;
            }
            match result {
                Ok(manifest) => {
                    if manifest.version.is_strictly_newer_than(cur_ver) {
                        let installed = current_is_installed_copy(install_override.as_deref());
                        let can_install = update::can_one_click_install(
                            is_release(),
                            build_info::RELEASE_SIGNER_FINGERPRINTS,
                            installed,
                        );
                        let release_page_only =
                            is_release() && build_info::RELEASE_SIGNER_FINGERPRINTS.is_empty();
                        let ver_str = manifest.version.to_string();
                        hub::hub_event(
                            "update_check_ok",
                            &[
                                ("source", source),
                                ("result", "available"),
                                ("version", &ver_str),
                                ("can_install", &can_install.to_string()),
                                ("release_page_only", &release_page_only.to_string()),
                            ],
                        );
                        {
                            let mut s = lock_state();
                            if !auto {
                                s.cancel = None;
                            }
                            let update_status = if !auto {
                                true
                            } else {
                                match &s.status {
                                    Status::Unchecked
                                    | Status::DevUnconfigured
                                    | Status::UpToDate { .. }
                                    | Status::CheckFailed { .. } => true,
                                    Status::Available {
                                        manifest: existing, ..
                                    } => existing.version != manifest.version,
                                    _ => false,
                                }
                            };
                            if update_status {
                                s.status = Status::Available {
                                    manifest,
                                    can_install,
                                    release_page_only,
                                };
                            }
                        }
                        if auto {
                            let prev = shared
                                .store
                                .snapshot()
                                .get_string("UpdateNotifiedVersion")
                                .unwrap_or_default();
                            if prev != ver_str {
                                let _ = shared
                                    .store
                                    .set("UpdateNotifiedVersion", ver_str.clone().into());
                                let tray_ok = tray::available();
                                hub::hub_event(
                                    "update_notify",
                                    &[("version", &ver_str), ("tray", &tray_ok.to_string())],
                                );
                                if tray_ok {
                                    let title = format_pattern(
                                        oriel_core::catalogue::current(
                                            TextKey::Settings_UpdateNotifyTitle,
                                        ),
                                        &[&CURRENT.display_name],
                                    );
                                    let body = format_pattern(
                                        oriel_core::catalogue::current(
                                            TextKey::Settings_UpdateNotifyBody,
                                        ),
                                        &[&ver_str],
                                    );
                                    queue_balloon(title, body);
                                }
                            }
                        }
                    } else {
                        let cur_str = cur_ver.to_string();
                        hub::hub_event(
                            "update_check_ok",
                            &[
                                ("source", source),
                                ("result", "up_to_date"),
                                ("version", &cur_str),
                            ],
                        );
                        let mut s = lock_state();
                        if !auto {
                            s.cancel = None;
                        }
                        let update_status = !auto
                            || matches!(
                                s.status,
                                Status::Unchecked
                                    | Status::DevUnconfigured
                                    | Status::UpToDate { .. }
                                    | Status::CheckFailed { .. }
                                    | Status::Available { .. }
                            );
                        if update_status {
                            s.status = Status::UpToDate { current: cur_str };
                        }
                    }
                }
                Err(NetError::Cancelled) => {
                    let mut s = lock_state();
                    if !auto {
                        s.cancel = None;
                        s.status = prior_status;
                    }
                }
                Err(err) => {
                    let kind = classify_error(&err);
                    let detail = err.to_string();
                    hub::hub_event(
                        "update_check_fail",
                        &[
                            ("source", source),
                            ("reason", kind.code()),
                            ("detail", &detail),
                        ],
                    );
                    let mut s = lock_state();
                    if !auto {
                        s.cancel = None;
                    }
                    if !auto
                        || matches!(
                            s.status,
                            Status::Unchecked
                                | Status::UpToDate { .. }
                                | Status::CheckFailed { .. }
                        )
                    {
                        s.status = Status::CheckFailed {
                            reason: kind,
                            detail,
                        };
                    }
                }
            }
            notify_settings();
        });
    if let Err(err) = spawned {
        let detail = err.to_string();
        hub::hub_event(
            "update_check_fail",
            &[("source", source), ("reason", "io"), ("detail", &detail)],
        );
        let mut s = lock_state();
        if !auto {
            s.cancel = None;
            s.status = Status::CheckFailed {
                reason: FailKind::Io,
                detail,
            };
        }
        drop(s);
        notify_settings();
    }
}

pub(super) fn start_download_or_install() {
    let Some(shared) = hub::shared() else {
        return;
    };
    let (manifest, can_install, already_path) = {
        let s = lock_state();
        match &s.status {
            Status::Available {
                manifest,
                can_install,
                release_page_only: false,
            }
            | Status::DownloadFailed {
                manifest,
                can_install,
                ..
            }
            | Status::VerifyFailed {
                manifest,
                can_install,
                ..
            } => (manifest.clone(), *can_install, None),
            Status::Downloaded {
                manifest,
                path,
                can_install: true,
            } => (manifest.clone(), true, Some(path.clone())),
            _ => return,
        }
    };

    if let Some(path) = already_path {
        if path.is_file() {
            begin_install_confirm_or_launch(
                manifest.version.to_string(),
                manifest.installer.size,
                manifest.installer.sha256.clone(),
                path,
                Some(manifest),
            );
            return;
        }
    }

    let cancel = CancelToken::new();
    let total = manifest.installer.size;
    let ver_str = manifest.version.to_string();
    {
        let mut s = lock_state();
        if s.status.is_busy() {
            return;
        }
        s.cancel = Some(cancel.clone());
        s.status = Status::Downloading {
            manifest: manifest.clone(),
            can_install,
            downloaded: 0,
            total,
        };
    }
    hub::hub_event(
        "update_download_begin",
        &[("version", &ver_str), ("size", &total.to_string())],
    );
    notify_settings();

    let policy = update::active_policy(is_release());
    let ua = update::user_agent(CURRENT, build_info::VERSION);
    let updates_dir = shared.paths.updates();
    let dev = !is_release();
    let dev_signers_raw = dev_signers();
    let signer_policy = update::active_signer_policy(dev_signers_raw.as_deref());
    let signed = matches!(signer_policy, SignerPolicy::Require(_));

    let ver_bg = ver_str.clone();
    let manifest_bg = manifest.clone();
    let spawned = std::thread::Builder::new()
        .name("oriel-update-download".into())
        .spawn(move || {
            let result = download_installer(
                &manifest_bg,
                policy,
                &ua,
                &updates_dir,
                dev,
                &signer_policy,
                &cancel,
                |downloaded, total| {
                    if let Ok(mut s) = STATE.lock() {
                        if downloaded >= total && total > 0 {
                            if let Status::Downloading { manifest: m, .. } = &s.status {
                                s.status = Status::Verifying {
                                    manifest: m.clone(),
                                };
                            }
                        } else if let Status::Downloading {
                            downloaded: d,
                            total: t,
                            ..
                        } = &mut s.status
                        {
                            *d = downloaded;
                            *t = total;
                        }
                    }
                    notify_settings();
                },
            );
            if hub::process_exiting() {
                return;
            }
            match result {
                Ok(path) => {
                    hub::hub_event(
                        "update_download_ok",
                        &[("version", &ver_bg), ("path", &path.to_string_lossy())],
                    );
                    hub::hub_event(
                        "update_verify_ok",
                        &[("version", &ver_bg), ("signed", &signed.to_string())],
                    );
                    {
                        let mut s = lock_state();
                        s.cancel = None;
                        s.status = Status::Downloaded {
                            manifest: manifest_bg.clone(),
                            path: path.clone(),
                            can_install,
                        };
                    }
                    if can_install {
                        begin_install_confirm_or_launch(
                            ver_bg,
                            manifest_bg.installer.size,
                            manifest_bg.installer.sha256.clone(),
                            path,
                            Some(manifest_bg),
                        );
                    } else {
                        notify_settings();
                    }
                }
                Err(NetError::Cancelled) => {
                    hub::hub_event("update_download_cancel", &[("version", &ver_bg)]);
                    let mut s = lock_state();
                    s.cancel = None;
                    s.status = Status::Available {
                        manifest: manifest_bg,
                        can_install,
                        release_page_only: false,
                    };
                    notify_settings();
                }
                Err(err) => {
                    let reason = classify_error(&err);
                    let detail = err.to_string();
                    if is_verify_error(&err) {
                        hub::hub_event(
                            "update_verify_fail",
                            &[
                                ("version", &ver_bg),
                                ("reason", reason.code()),
                                ("detail", &detail),
                            ],
                        );
                        let mut s = lock_state();
                        s.cancel = None;
                        s.status = Status::VerifyFailed {
                            manifest: manifest_bg,
                            can_install,
                            reason,
                            detail,
                        };
                    } else {
                        hub::hub_event(
                            "update_download_fail",
                            &[
                                ("version", &ver_bg),
                                ("reason", reason.code()),
                                ("detail", &detail),
                            ],
                        );
                        let mut s = lock_state();
                        s.cancel = None;
                        s.status = Status::DownloadFailed {
                            manifest: manifest_bg,
                            can_install,
                            reason,
                            detail,
                        };
                    }
                    notify_settings();
                }
            }
        });

    if let Err(err) = spawned {
        let detail = err.to_string();
        hub::hub_event(
            "update_download_fail",
            &[("version", &ver_str), ("reason", "io"), ("detail", &detail)],
        );
        let mut s = lock_state();
        s.cancel = None;
        s.status = Status::DownloadFailed {
            manifest,
            can_install,
            reason: FailKind::Io,
            detail,
        };
        notify_settings();
    }
}

fn begin_install_confirm_or_launch(
    to_version: String,
    size: u64,
    sha256: String,
    path: PathBuf,
    manifest: Option<Manifest>,
) {
    if dev_auto_confirm() {
        launch_installer_async(to_version, size, sha256, path, manifest);
    } else {
        hub::hub_event("update_confirm_shown", &[("version", &to_version)]);
        lock_state().status = Status::ConfirmingInstall {
            to_version,
            size,
            sha256,
            path,
            manifest,
        };
        notify_settings();
    }
}

pub(super) fn confirm_install() {
    let params = {
        let s = lock_state();
        match &s.status {
            Status::ConfirmingInstall {
                to_version,
                size,
                sha256,
                path,
                manifest,
            } => Some((
                to_version.clone(),
                *size,
                sha256.clone(),
                path.clone(),
                manifest.clone(),
            )),
            _ => None,
        }
    };
    if let Some((to_version, size, sha256, path, manifest)) = params {
        launch_installer_async(to_version, size, sha256, path, manifest);
    }
}

pub(super) fn cancel_confirm() {
    let mut s = lock_state();
    if let Status::ConfirmingInstall {
        path,
        manifest: Some(manifest),
        ..
    } = &s.status
    {
        s.status = Status::Downloaded {
            manifest: manifest.clone(),
            path: path.clone(),
            can_install: true,
        };
    } else if matches!(s.status, Status::ConfirmingInstall { .. }) {
        s.status = Status::Unchecked;
    }
    drop(s);
    notify_settings();
}

fn launch_installer_async(
    to_version: String,
    expected_size: u64,
    expected_sha256: String,
    installer_path: PathBuf,
    manifest: Option<Manifest>,
) {
    let Some(shared) = hub::shared() else {
        return;
    };
    lock_state().status = Status::Launching {
        version: to_version.clone(),
    };
    notify_settings();

    let updates_dir = shared.paths.updates();
    let from_version = build_info::VERSION.to_owned();
    let dev_signers_raw = dev_signers();
    let signer_policy = update::active_signer_policy(dev_signers_raw.as_deref());
    let stub = dev_launch_stub();
    let launch_exe = dev_launch_exe();
    let extra_args = dev_installer_args();

    let to_bg = to_version.clone();
    let spawned = std::thread::Builder::new()
        .name("oriel-update-launch".into())
        .spawn(move || {
            let res = verify_and_launch_installer(
                &updates_dir,
                &installer_path,
                &from_version,
                &to_bg,
                expected_size,
                &expected_sha256,
                &signer_policy,
                stub.as_deref(),
                launch_exe.as_deref(),
                &extra_args,
            );
            if hub::process_exiting() {
                return;
            }
            match res {
                Ok(LaunchResult::Launched {
                    pid,
                    breakaway,
                    process,
                    pending,
                    ..
                }) => {
                    hub::hub_event(
                        "update_launch",
                        &[
                            ("version", &to_bg),
                            ("mode", "launched"),
                            ("pid", &pid.to_string()),
                            ("breakaway", &breakaway.to_string()),
                        ],
                    );
                    // Wait on this detached worker so if Setup exits without closing us
                    // (downgrade rejected, close timed out, or immediate failure), the UI
                    // recovers from `Launching` to `PendingIncomplete` with [Retry].
                    let exit_code = process.wait_exit();
                    drop(process);
                    if hub::process_exiting() {
                        return;
                    }
                    let code_str = exit_code
                        .map(|c| c.to_string())
                        .unwrap_or_else(|_| "unknown".to_owned());
                    hub::hub_event(
                        "update_launch_exit",
                        &[("version", &to_bg), ("code", &code_str)],
                    );
                    lock_state().status = Status::PendingIncomplete {
                        pending,
                        can_install: true,
                    };
                    notify_settings();
                }
                Ok(LaunchResult::Stubbed { .. }) => {
                    hub::hub_event(
                        "update_launch",
                        &[
                            ("version", &to_bg),
                            ("mode", "stubbed"),
                            ("breakaway", "false"),
                        ],
                    );
                }
                Err(err) => {
                    let reason = classify_error(&err);
                    let detail = err.to_string();
                    if is_verify_error(&err) {
                        hub::hub_event(
                            "update_verify_fail",
                            &[
                                ("version", &to_bg),
                                ("reason", reason.code()),
                                ("detail", &detail),
                            ],
                        );
                    } else {
                        hub::hub_event(
                            "update_download_fail",
                            &[
                                ("version", &to_bg),
                                ("reason", reason.code()),
                                ("detail", &detail),
                            ],
                        );
                    }
                    let mut s = lock_state();
                    if let Some(m) = manifest {
                        s.status = if is_verify_error(&err) {
                            Status::VerifyFailed {
                                manifest: m,
                                can_install: true,
                                reason,
                                detail,
                            }
                        } else {
                            Status::DownloadFailed {
                                manifest: m,
                                can_install: true,
                                reason,
                                detail,
                            }
                        };
                    } else {
                        s.status = Status::CheckFailed { reason, detail };
                    }
                    notify_settings();
                }
            }
        });
    if let Err(err) = spawned {
        let detail = err.to_string();
        hub::hub_event(
            "update_download_fail",
            &[
                ("version", &to_version),
                ("reason", "io"),
                ("detail", &detail),
            ],
        );
        lock_state().status = Status::CheckFailed {
            reason: FailKind::Io,
            detail,
        };
        notify_settings();
    }
}

pub(super) fn retry() {
    let status = lock_state().status.clone();
    match status {
        Status::CheckFailed { .. } => check_manual(),
        Status::DownloadFailed { .. } | Status::VerifyFailed { .. } => start_download_or_install(),
        Status::PendingIncomplete {
            pending,
            can_install,
        } => {
            if let Some(shared) = hub::shared() {
                let installer_path = shared.paths.updates().join(&pending.installer);
                if can_install && pending.size > 0 && installer_path.is_file() {
                    begin_install_confirm_or_launch(
                        pending.to,
                        pending.size,
                        pending.sha256,
                        installer_path,
                        None,
                    );
                    return;
                }
                clear_pending(&shared.paths.updates());
            }
            check_manual();
        }
        _ => {}
    }
}

pub(super) fn cancel_active() {
    let token = lock_state().cancel.clone();
    if let Some(token) = token {
        token.cancel();
    }
}

#[cfg(not(feature = "release"))]
pub(super) fn state_json() -> oriel_core::json::Value {
    use oriel_core::json::json;
    let status = snapshot();
    match &status {
        Status::Available {
            manifest,
            can_install,
            release_page_only,
        } => json!({
            "state": status.kind_name(),
            "version": manifest.version.to_string(),
            "can_install": can_install,
            "release_page_only": release_page_only,
            "notes": manifest.notes_for(language::strings().lang().code()),
        }),
        Status::Downloading {
            manifest,
            can_install,
            downloaded,
            total,
        } => json!({
            "state": status.kind_name(),
            "version": manifest.version.to_string(),
            "can_install": can_install,
            "downloaded": downloaded,
            "total": total,
        }),
        Status::Downloaded {
            manifest,
            path,
            can_install,
        } => json!({
            "state": status.kind_name(),
            "version": manifest.version.to_string(),
            "can_install": can_install,
            "path": path,
        }),
        Status::ConfirmingInstall {
            to_version, path, ..
        } => json!({
            "state": status.kind_name(),
            "version": to_version,
            "path": path,
        }),
        Status::Launching { version } => json!({
            "state": status.kind_name(),
            "version": version,
        }),
        Status::UpToDate { current } => json!({
            "state": status.kind_name(),
            "version": current,
        }),
        Status::CheckFailed { reason, detail } => json!({
            "state": status.kind_name(),
            "reason": reason.code(),
            "detail": detail,
        }),
        Status::DownloadFailed {
            manifest,
            reason,
            detail,
            ..
        }
        | Status::VerifyFailed {
            manifest,
            reason,
            detail,
            ..
        } => json!({
            "state": status.kind_name(),
            "version": manifest.version.to_string(),
            "reason": reason.code(),
            "detail": detail,
        }),
        Status::PendingIncomplete {
            pending,
            can_install,
        } => json!({
            "state": status.kind_name(),
            "from": pending.from,
            "to": pending.to,
            "log": pending.log,
            "can_install": can_install,
        }),
        _ => json!({
            "state": status.kind_name(),
        }),
    }
}
