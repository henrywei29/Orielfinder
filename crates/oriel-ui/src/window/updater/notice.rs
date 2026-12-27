//! Only the hub chooses a destination. Clicks must still match the current
//! version and phase when the owning window delivers them.
use super::*;
use crate::controls::Page;
pub(super) use crate::pane::toast::UpdateNotice;
use registry::{ToolKind, WindowNo};

pub(super) struct Notices {
    seen: Vec<Version>,
    dismissed: Vec<Version>,
    pub(super) pending: Option<UpdateNotice>,
    active: Option<(UpdateNotice, Option<WindowNo>)>,
    pub(super) transfers: usize,
}

#[derive(Debug, PartialEq)]
pub(super) enum Prompt {
    Confirm,
    Notify(UpdateNotice),
}

impl Notices {
    pub(super) const fn new() -> Self {
        Self {
            seen: Vec::new(),
            dismissed: Vec::new(),
            pending: None,
            active: None,
            transfers: 0,
        }
    }

    pub(super) fn available(&mut self, version: Version, auto: bool) {
        if auto && !self.seen.contains(&version) {
            self.pending = Some(UpdateNotice::Available(version));
        }
    }

    pub(super) fn dismiss(&mut self, notice: UpdateNotice) {
        self.dismissed.push(notice.version());
    }

    pub(super) fn next(&mut self, settings_open: bool) -> Option<Prompt> {
        let notice = self.pending?;
        if matches!(notice, UpdateNotice::Downloaded(_)) && self.transfers != 0 {
            return None;
        }
        self.pending = None;
        match notice {
            UpdateNotice::Available(version) => self.seen.push(version),
            UpdateNotice::Downloaded(_) if settings_open => return Some(Prompt::Confirm),
            UpdateNotice::Downloaded(_) => {}
        }
        if self.dismissed.contains(&notice.version()) {
            return None;
        }
        Some(Prompt::Notify(notice))
    }
}

#[derive(Debug, PartialEq)]
pub(super) enum Click {
    Download,
    Confirm,
}

pub(super) fn click_action(notice: UpdateNotice, status: &Status) -> Option<Click> {
    match status {
        Status::Available { manifest, .. } => {
            (notice == UpdateNotice::Available(manifest.version)).then_some(Click::Download)
        }
        Status::Downloaded {
            manifest,
            can_install: true,
            ..
        } => (notice == UpdateNotice::Downloaded(manifest.version)).then_some(Click::Confirm),
        _ => None,
    }
}

// An Info lives until completion, failure or window teardown. Tracking the
// job, not its progress row, also covers short and paused transfers.
pub(crate) struct Transfer;

impl Transfer {
    pub(crate) fn track(spec: &oriel_ops::jobs::JobSpec) -> Option<Self> {
        use oriel_ops::jobs::JobSpec::*;
        if !matches!(
            spec,
            Copy { .. } | Move { .. } | Extract { .. } | Duplicate { .. } | PasteVirtual { .. }
        ) {
            return None;
        }
        let mut s = lock_state();
        s.notices.transfers += 1;
        if let Some((notice @ UpdateNotice::Downloaded(_), target)) = s.notices.active {
            s.notices.active = None;
            s.notices.pending = Some(notice);
            drop(s);
            if let Some(no) = target {
                refresh(no);
            }
        }
        Some(Self)
    }
}

impl Drop for Transfer {
    fn drop(&mut self) {
        let mut s = lock_state();
        s.notices.transfers -= 1;
        if s.notices.transfers == 0 && s.notices.pending.is_some() {
            hub::post_update_notice();
        }
    }
}

pub(super) fn notice_target(
    windows: impl IntoIterator<Item = (WindowNo, bool)>,
) -> Option<WindowNo> {
    windows
        .into_iter()
        .find_map(|(no, visible)| visible.then_some(no))
}

fn visible_target() -> Option<WindowNo> {
    notice_target(hub::archive_windows().into_iter().map(|entry| {
        let hwnd = HWND(entry.hwnd as _);
        // SAFETY: read-only visibility queries on registered main windows.
        let visible = !entry.hidden
            && unsafe { IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() };
        (entry.no, visible)
    }))
}

fn refresh(no: WindowNo) -> bool {
    hub::crash_message(no, crash_notice::Message::UpdateChanged)
}

pub(super) fn dispatch_notice() {
    let open = hub::tool_entry(ToolKind::Settings).is_some();
    let (old, prompt) = {
        let mut s = lock_state();
        let old = match s.notices.active {
            Some((notice, target)) if click_action(notice, &s.status).is_none() => {
                s.notices.active = None;
                target
            }
            _ => None,
        };
        (old, s.notices.next(open))
    };
    if let Some(no) = old {
        refresh(no);
    }
    match prompt {
        Some(Prompt::Confirm) => show_confirmation(),
        Some(Prompt::Notify(notice)) => send_notice(notice),
        None => {}
    }
}

fn send_notice(notice: UpdateNotice) {
    let target = visible_target();
    {
        let mut s = lock_state();
        if click_action(notice, &s.status).is_none() {
            return;
        }
        if matches!(notice, UpdateNotice::Downloaded(_)) && s.notices.transfers != 0 {
            s.notices.pending = Some(notice);
            return;
        }
        s.notices.active = Some((notice, target));
    }
    let in_window = target.is_some_and(refresh);
    let version = notice.version().to_string();
    let strings = language::strings();
    if !in_window {
        let body = match notice {
            UpdateNotice::Available(_) => TextKey::Settings_UpdateNotifyBody,
            UpdateNotice::Downloaded(_) => TextKey::Settings_UpdateStatusDownloaded,
        };
        let title = match notice {
            UpdateNotice::Available(_) => strings.fmt(
                TextKey::Settings_UpdateNotifyTitle,
                &[&CURRENT.display_name],
            ),
            UpdateNotice::Downloaded(_) => CURRENT.display_name.to_owned(),
        };
        let shown = tray::show_balloon(
            tray::Balloon::UpdatePrompt(notice),
            &title,
            &strings.fmt(body, &[&version]),
        );
        hub::hub_event("update_balloon", &[("shown", &shown.to_string())]);
    }
    if matches!(notice, UpdateNotice::Available(_)) {
        if let Some(shared) = hub::shared() {
            let _ = shared
                .store
                .set("UpdateNotifiedVersion", version.clone().into());
        }
    } else {
        notify_settings();
    }
    hub::hub_event(
        "update_notify",
        &[("version", &version), ("tray", &(!in_window).to_string())],
    );
}

pub(in crate::window) fn sync_toast(app: &mut App) {
    let notice = lock_state()
        .notices
        .active
        .and_then(|(notice, target)| (target == Some(app.no)).then_some(notice));
    app.win.services.ops.toast.set_update(notice);
    changed(app, true);
    if let Some(notice) = notice {
        record(
            &app.diag,
            "update_toast",
            &[("version", &notice.version().to_string())],
        );
    }
}

pub(in crate::window) fn activate_notice(hwnd: HWND, notice: UpdateNotice, dismiss: bool) {
    let action = {
        let mut s = lock_state();
        if s.notices.active.map(|(current, _)| current) != Some(notice) {
            return;
        }
        s.notices.active = None;
        if dismiss {
            s.notices.dismiss(notice);
            return;
        }
        click_action(notice, &s.status)
    };
    let Some(action) = action else { return };
    hub::open_settings(hwnd, Some(Page::About));
    match action {
        Click::Download => start_download(Some(notice.version())),
        Click::Confirm => show_confirmation(),
    }
}

// A notification can only enter the existing inline confirmation. It never
// takes the Dev auto-confirm shortcut or invokes the installer.
fn show_confirmation() {
    let mut s = lock_state();
    let Status::Downloaded {
        manifest,
        path,
        can_install: true,
    } = &s.status
    else {
        return;
    };
    let version = manifest.version;
    if s.notices.transfers != 0 {
        s.notices.pending = Some(UpdateNotice::Downloaded(version));
        return;
    }
    let to_version = version.to_string();
    s.status = Status::ConfirmingInstall {
        to_version: to_version.clone(),
        size: manifest.installer.size,
        sha256: manifest.installer.sha256.clone(),
        path: path.clone(),
        manifest: Some(manifest.clone()),
    };
    drop(s);
    hub::hub_event("update_confirm_shown", &[("version", &to_version)]);
    notify_settings();
}
