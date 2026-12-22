//! M8.5 remote UI owner. WM_APP+80 is a coalesced, payload-free wake; listings use the existing loader callback.
use super::dialogs::{self, Action};
use super::*;
use crate::pane::{
    context_menu::{Check, Cmd, Node},
    menus::{Origin, Popup},
    special::Location,
    toast::ToastKind,
};
use oriel_core::catalogue::{current, format_current, Key};
use oriel_core::{
    connections::{AuthMethod, ConnectionInfo, Protocol},
    location::VirtualLocation,
};
use oriel_fs::remote::{Client, Event, FingerprintKind, RemoteError, Request, Service};
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};
#[cfg(not(feature = "release"))]
mod hooks;
#[cfg(not(feature = "release"))]
pub(super) use hooks::{run_pending_test, TEST_MENU};
mod model;
use model::*;
pub(super) const WM_REMOTE: u32 = WM_APP + 80;
pub(super) const TIMER_CONNECT: usize = 56;

pub(super) fn connect_spec() -> dialogs::Spec {
    Form::new(ConnectionInfo::default(), Mode::Connect).spec()
}

pub(super) fn prepare_connect(owner: HWND) {
    platform::kill_timer(owner, TIMER_CONNECT);
    // KillTimer does not remove already queued WM_TIMER messages.
    if !popup::preparing_connect()
        || dialogs::hwnd().is_some()
        || with_app(|a| a.closing) == Some(true)
    {
        return;
    }
    #[cfg(not(feature = "release"))]
    let start = std::time::Instant::now();
    if matches!(dialogs::prepare_connect(owner, &connect_spec()), Ok(false)) {
        platform::set_timer(owner, TIMER_CONNECT, 25);
    }
    #[cfg(not(feature = "release"))]
    with_app(|a| {
        super::diagnostics::record_buffered(
            &a.diag,
            "remote_dialog_prepare",
            &[(
                "ms",
                &format!("{:.3}", start.elapsed().as_secs_f64() * 1000.),
            )],
        );
    });
}

struct Properties {
    path: PathBuf,
    dir: bool,
    size: u64,
    modified: u64,
    dirty: bool,
}
impl Properties {
    fn spec(&self, strings: &crate::strings::Strings) -> dialogs::Spec {
        let Self {
            path,
            dir,
            size,
            modified,
            ..
        } = self;
        let (dir, size, modified) = (*dir, *size, *modified);
        let name = oriel_ops::remote::file_name(path);
        let ext: Vec<u16> = Path::new(&name)
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .encode_utf16()
            .collect();
        let mut rows = vec![
            (strings.t(Key::Name), name),
            (strings.t(Key::Type), strings.file_type(&ext, dir)),
        ];
        if !dir {
            rows.push((
                strings.t(Key::Size),
                format!("{} ({size} B)", oriel_preview::format_size(size)),
            ));
        }
        if modified != 0 {
            rows.push((
                strings.t(Key::Ui_strings_archive_properties_4),
                super::preview::remote_date(modified),
            ));
        }
        rows.push((
            strings.t(Key::Ui_strings_archive_properties_5),
            VirtualLocation::from_path(path)
                .map_or_else(|| path.to_string_lossy().into_owned(), |l| l.display_text()),
        ));
        rows.retain(|(_, value)| !value.is_empty());
        dialogs::Spec {
            title: strings.t(Key::Properties).into(),
            primary: strings.t(Key::OK),
            cancel_default: false,
            show_cancel: false,
            fields: rows
                .into_iter()
                .enumerate()
                .map(|(i, (label, value))| dialogs::Field {
                    id: 202 + i as u16,
                    label,
                    kind: dialogs::Kind::ReadOnly(value),
                    row: i as i32,
                    visible: true,
                })
                .collect(),
        }
    }
}

#[derive(Default)]
pub(super) struct State {
    client: Option<Client>,
    rows: Vec<ConnectionInfo>,
    active: Vec<String>,
    form: Option<Form>,
    properties: Option<Properties>,
    request: u64,
    pending: Option<u64>,
    credential_request: Option<u64>,
    target: Option<crate::workspace::PaneId>,
    last_error: Option<RemoteError>,
    posted: Option<Arc<AtomicBool>>,
    bookmark: Option<(u64, ConnectionInfo, crate::workspace::PaneId)>,
}
impl State {
    pub(super) fn relocalize(&mut self) {
        if let Some(properties) = &mut self.properties {
            properties.dirty = true;
        }
        if let Some(form) = &mut self.form {
            form.dirty = true;
        }
    }
    pub(super) fn close(&mut self) {
        self.cancel();
        self.client = None;
    }
    fn cancel(&mut self) {
        self.credential_request = None;
        if let Some(request) = self.pending.take() {
            if let Some(client) = &self.client {
                client.request(Request::Cancel { request });
            }
        }
        self.form = None;
        self.properties = None;
        self.bookmark = None;
    }
    fn send(&self, request: Request) {
        if let Some(client) = &self.client {
            client.request(request);
        }
    }
}
enum Queued {
    Path(PathBuf),
    Properties {
        path: PathBuf,
        dir: bool,
        size: u64,
        modified: u64,
    },
}
thread_local! { static QUEUED: RefCell<VecDeque<Queued>> = const { RefCell::new(VecDeque::new()) }; }
pub(crate) fn is_remote(path: &Path) -> bool {
    VirtualLocation::from_path(path).is_some_and(|v| {
        matches!(
            v.kind(),
            oriel_core::location::LocationKind::Ftp
                | oriel_core::location::LocationKind::Ftps
                | oriel_core::location::LocationKind::Sftp
        )
    })
}
pub(crate) fn request_path(hwnd: HWND, path: PathBuf) -> bool {
    if !is_remote(&path) {
        return false;
    }
    QUEUED.with_borrow_mut(|q| q.push_back(Queued::Path(path)));
    let _ = platform::post(hwnd, WM_REMOTE);
    true
}
fn wake(hwnd: HWND) {
    let _ = platform::post(hwnd, WM_REMOTE);
}
pub(crate) fn request_properties(hwnd: HWND, path: PathBuf, dir: bool, size: u64, modified: u64) {
    if !is_remote(&path) {
        return;
    }
    QUEUED.with_borrow_mut(|q| {
        q.push_back(Queued::Properties {
            path,
            dir,
            size,
            modified,
        })
    });
    let _ = platform::post(hwnd, WM_REMOTE);
}
impl App {
    fn show_remote_properties(&mut self, path: PathBuf, dir: bool, size: u64, modified: u64) {
        if self.remote.form.is_some() || self.remote.properties.is_some() || !self.first_frame {
            return;
        }
        self.remote.properties = Some(Properties {
            path: path.clone(),
            dir,
            size,
            modified,
            dirty: true,
        });
        record(
            &self.diag,
            "remote_properties",
            &[("path", &path.to_string_lossy())],
        );
    }
    pub(super) fn start_remote(&mut self) {
        if !self.first_frame || self.closing || self.remote.client.is_some() || self.tool.is_some()
        {
            return;
        }
        match Service::shared(self.paths.clone()) {
            Ok(service) => {
                let slot = self.window_slot.clone();
                let posted = self.remote.posted.get_or_insert_with(Arc::default).clone();
                self.remote.client = Some(service.subscribe(Arc::new(move || {
                    let hwnd = slot.load(Ordering::Acquire);
                    if hwnd != 0
                        && !posted.swap(true, Ordering::AcqRel)
                        && platform::post(HWND(hwnd as *mut _), WM_REMOTE).is_err()
                    {
                        posted.store(false, Ordering::Release);
                    }
                })));
            }
            Err(e) => self.remote_error(e),
        }
    }
    fn remote_error(&mut self, error: RemoteError) {
        record(&self.diag, "remote_error", &[("kind", error.key())]);
        self.remote.last_error = Some(error.clone());
        if let Some(form) = &mut self.remote.form {
            form.busy = false;
            form.error = error.text().into();
            form.dirty = true;
            if matches!(error, RemoteError::FingerprintChanged { .. }) {
                form.trust = Some(error);
                form.rebuild = true;
            }
        } else {
            self.with_pane(|p, ctx| p.toast(ctx, error.text(), ToastKind::Error, None));
        }
    }
    pub(super) fn poll_remote(&mut self) {
        if let Some(posted) = &self.remote.posted {
            posted.store(false, Ordering::Release);
        }
        if self.closing {
            return;
        }
        let queued = QUEUED.with_borrow_mut(std::mem::take);
        for queued in queued {
            match queued {
                Queued::Path(path) => {
                    self.remote_open_path(&path);
                }
                Queued::Properties {
                    path,
                    dir,
                    size,
                    modified,
                } => self.show_remote_properties(path, dir, size, modified),
            }
        }
        let events: Vec<_> = self
            .remote
            .client
            .as_ref()
            .map_or_else(Vec::new, |c| c.events.try_iter().collect());
        for event in events {
            match event {
                Event::Snapshot {
                    rows,
                    active,
                    error,
                } => {
                    self.remote.rows = rows;
                    self.remote.active = active;
                    if let Some(error) = error {
                        if self.remote.last_error.is_none() {
                            self.remote.last_error = Some(error);
                            self.with_pane(|p, ctx| {
                                p.toast(
                                    ctx,
                                    current(Key::Connection_ReadOnly),
                                    ToastKind::Error,
                                    None,
                                )
                            });
                        }
                    }
                    self.refresh_remote_sidebar();
                }
                Event::Credential {
                    request,
                    id,
                    edit,
                    secret,
                } => {
                    if self.remote.credential_request != Some(request) || self.remote.form.is_some()
                    {
                        continue;
                    }
                    self.remote.credential_request = None;
                    let Some(info) = self.remote.rows.iter().find(|r| r.id == id).cloned() else {
                        continue;
                    };
                    let has_secret = secret.is_some();
                    let mut form = Form::new(info, if edit { Mode::Edit } else { Mode::Password });
                    if let Some(secret) = secret {
                        form.set_credential(secret);
                    }
                    self.remote.form = Some(form);
                    if !edit && has_secret {
                        self.remote_submit();
                    }
                }
                Event::Connected { request, result } if self.remote.pending == Some(request) => {
                    self.remote.pending = None;
                    match result {
                        Ok(info) => {
                            self.remote.form = None;
                            self.remote.last_error = None;
                            record(&self.diag, "remote_connected", &[("id", &info.id)]);
                            self.remote_navigate(&info);
                        }
                        Err(e) => self.remote_error(e),
                    }
                }
                Event::Updated { request, result } if self.remote.pending == Some(request) => {
                    self.remote.pending = None;
                    match result {
                        Ok(()) => {
                            let retry = self.remote.form.as_ref().is_some_and(|f| f.retry_listing);
                            self.remote.form = None;
                            self.remote.last_error = None;
                            record(&self.diag, "remote_saved", &[]);
                            if retry {
                                self.with_pane(|p, ctx| p.refresh(ctx));
                            }
                        }
                        Err(e) => self.remote_error(e),
                    }
                }
                Event::Updated { request, result }
                    if self
                        .remote
                        .bookmark
                        .as_ref()
                        .is_some_and(|b| b.0 == request) =>
                {
                    if let Some((_, info, target)) = self.remote.bookmark.take() {
                        match result {
                            Ok(()) => {
                                let previous = self.remote.target.replace(target);
                                self.remote_navigate(&info);
                                self.remote.target = previous;
                                record(&self.diag, "network_bookmark", &[("result", "ok")]);
                            }
                            Err(e) => self.remote_error(e),
                        }
                    }
                }
                Event::Failure { info, error } => {
                    let current = &self.win.active().navigation.current;
                    if info.prefix().ok().is_some_and(|p| {
                        oriel_fs::remote::prefix_matches(&p, &current.to_string_lossy())
                    }) {
                        if matches!(error, RemoteError::FingerprintChanged { .. })
                            && self.remote.form.is_none()
                        {
                            let mut form = Form::new(*info, Mode::Password);
                            form.retry_listing = true;
                            self.remote.form = Some(form);
                        }
                        self.remote_error(error);
                    }
                }
                _ => {}
            }
        }
    }
    pub(super) fn remote_new(&mut self, info: Option<ConnectionInfo>) {
        if self.remote.form.is_some() {
            return;
        }
        self.start_remote();
        self.remote.target = Some(self.win.panes.active_id());
        self.remote.form = Some(Form::new(info.unwrap_or_default(), Mode::Connect));
        wake(self.hwnd);
    }
    pub(super) fn remote_open_path(&mut self, path: &Path) -> bool {
        self.remote.target = Some(self.win.panes.active_id());
        let saved = self
            .remote
            .rows
            .iter()
            .find(|r| {
                r.to_uri()
                    .is_ok_and(|uri| uri.eq_ignore_ascii_case(&path.to_string_lossy()))
                    || r.prefix().is_ok_and(|prefix| {
                        oriel_fs::remote::prefix_matches(&prefix, &path.to_string_lossy())
                    })
            })
            .cloned()
            .or_else(|| super::network::saved_for_path(path));
        if let Some(info) = saved {
            if info.protocol == Protocol::Smb
                || self.remote.client.as_ref().is_some_and(|c| {
                    info.prefix()
                        .is_ok_and(|p| c.service.table.get(&p).is_some())
                })
            {
                self.remote_navigate(&info);
            } else if self.remote.form.is_none() {
                self.remote_credential(info.id, false);
            }
            return true;
        }
        if let Some(info) = info_from_path(path) {
            self.remote_new(Some(info));
            true
        } else {
            false
        }
    }
    pub(super) fn remote_navigate(&mut self, info: &ConnectionInfo) {
        if let Ok(uri) = info.to_uri() {
            let target = self
                .remote
                .target
                .unwrap_or_else(|| self.win.panes.active_id());
            self.with_pane_id(target, |p, ctx| {
                if p.s.location == Location::Home {
                    p.switch_view(
                        ctx,
                        oriel_core::view_mode::ViewMode::MillerColumns,
                        "remote",
                    );
                }
                let path = PathBuf::from(uri);
                let current = p.s.navigation.current == path;
                let loading = p.s.navigation.loading.as_ref() == Some(&path);
                p.request_folder(ctx, path.clone(), None);
                // A successful connection must retry an existing error/loading URI too.
                if current {
                    p.s.navigation.request(
                        path.clone(),
                        crate::pane::navigation::NavigationKind::Refresh,
                        None,
                    );
                }
                if current || loading {
                    p.load_requested(ctx, path, true);
                }
                if p.s.views.mode == oriel_core::view_mode::ViewMode::MillerColumns {
                    p.s.views.miller.focus_column(0, &mut p.s.model, false);
                }
                ctx.ui
                    .input
                    .focus(&ctx.ui.tree, Some(ctx.ui.content), false);
                p.toast(
                    ctx,
                    format_current(Key::Toast_Connected, &[&(info.name())]),
                    ToastKind::Success,
                    None,
                );
                ctx.changed(true);
            });
        }
    }
    fn remote_credential(&mut self, id: String, edit: bool) {
        self.remote.request = self.remote.request.wrapping_add(1);
        let request = self.remote.request;
        self.remote.credential_request = Some(request);
        self.remote.target = Some(self.win.panes.active_id());
        self.remote.send(Request::Credential { request, id, edit });
    }
    fn remote_submit(&mut self) {
        if self.remote.client.is_none() {
            self.remote_error(RemoteError::Store);
            return;
        }
        let Some(form) = self
            .remote
            .form
            .as_mut()
            .filter(|f| !f.busy && f.trust.is_none())
        else {
            return;
        };
        if form.mode != Mode::Delete {
            if let Err(e) = form.info.validate() {
                form.error = e.into();
                form.dirty = true;
                return;
            }
            if form.info.auth_method == AuthMethod::SshKey
                && form.info.ssh_key_path.as_deref().is_none_or(str::is_empty)
            {
                form.error = current(Key::Text_error_3).into();
                form.dirty = true;
                return;
            }
        }
        self.remote.request = self.remote.request.wrapping_add(1);
        let request = self.remote.request;
        self.remote.pending = Some(request);
        form.busy = true;
        form.error.clear();
        form.dirty = true;
        let request = match form.mode {
            Mode::Delete => Request::Delete {
                request,
                id: form.info.id.clone(),
            },
            Mode::Edit => {
                let credential = if form.info.auth_method == AuthMethod::SshKey {
                    &form.passphrase
                } else {
                    &form.password
                };
                Request::Update {
                    request,
                    info: Box::new(form.info.clone()),
                    credential: (!credential.is_empty()).then(|| credential.duplicate()),
                }
            }
            Mode::Connect | Mode::Password => Request::Connect {
                request,
                info: Box::new(form.info.clone()),
                secret: form.password.duplicate(),
                passphrase: form.passphrase.duplicate(),
                save: form.save,
                remember: form.remember,
            },
        };
        self.remote.send(request);
    }
    fn remote_trust(&mut self, accept: bool) {
        let Some(form) = self.remote.form.as_mut() else {
            return;
        };
        let Some(RemoteError::FingerprintChanged { kind, new, .. }) = form.trust.take() else {
            return;
        };
        form.rebuild = true;
        form.dirty = true;
        record(
            &self.diag,
            "remote_trust",
            &[("accepted", if accept { "true" } else { "false" })],
        );
        if !accept {
            if form.retry_listing {
                self.remote.form = None;
            }
            return;
        }
        match kind {
            FingerprintKind::TlsCertificate => form.info.trusted_cert_thumbprint = Some(new),
            FingerprintKind::SshHostKey => form.info.trusted_host_key_fingerprint = Some(new),
        }
        if form.retry_listing {
            let info = Box::new(form.info.clone());
            form.busy = true;
            self.remote.request = self.remote.request.wrapping_add(1);
            let request = self.remote.request;
            self.remote.pending = Some(request);
            self.remote.send(Request::Trust { request, info });
        } else {
            self.remote_submit();
        }
    }
    fn remote_action(&mut self, action: Action) {
        if self.remote.properties.is_some() {
            if matches!(action, Action::Submit(_) | Action::Cancel) {
                self.remote.properties = None;
            }
            return;
        }
        match action {
            Action::Cancel => {
                if self.remote.form.as_ref().is_some_and(|f| f.trust.is_some()) {
                    self.remote_trust(false);
                } else {
                    self.remote.cancel();
                }
            }
            Action::Submit(values) => {
                if self.remote.form.as_ref().is_some_and(|f| f.trust.is_some()) {
                    self.remote_trust(true);
                } else {
                    if let Some(form) = &mut self.remote.form {
                        form.read(values, false);
                    }
                    self.remote_submit();
                }
            }
            Action::Changed(values) => {
                if let Some(form) = &mut self.remote.form {
                    form.read(values, true);
                }
            }
            Action::Browse | Action::Selected(..) => {} // File picker runs outside APP in dispatch().
        }
    }
    pub(super) fn refresh_remote_sidebar(&mut self) {
        self.sidebar_remote_changed(self.remote.rows.clone());
    }
    pub(super) fn remote_dialog_open(&self) -> bool {
        self.remote.form.is_some() || self.remote.properties.is_some()
    }
    pub(super) fn register_smb_bookmark(&mut self, path: String) {
        self.start_remote();
        let existing = self
            .remote
            .rows
            .iter()
            .find(|r| {
                r.protocol == Protocol::Smb
                    && r.unc_path
                        .as_deref()
                        .is_some_and(|s| s.trim_end_matches('\\').eq_ignore_ascii_case(&path))
            })
            .cloned();
        let mut info = existing.unwrap_or_else(|| ConnectionInfo {
            protocol: Protocol::Smb,
            port: 445,
            display_name: path.trim_start_matches('\\').into(),
            unc_path: Some(path),
            ..Default::default()
        });
        info.last_connected = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        self.remote.request = self.remote.request.wrapping_add(1);
        let request = self.remote.request;
        self.remote.bookmark = Some((request, info.clone(), self.win.panes.active_id()));
        self.remote.send(Request::Update {
            request,
            info: Box::new(info),
            credential: None,
        });
    }
    pub(super) fn remote_popup(&self, path: Option<&Path>, at: [i32; 2]) -> Option<Popup> {
        let saved = path.and_then(|p| {
            self.remote.rows.iter().find(|r| {
                r.to_uri()
                    .is_ok_and(|uri| uri.eq_ignore_ascii_case(&p.to_string_lossy()))
            })
        });
        let node = |cmd, label: &str, glyph| Node::Item {
            cmd,
            label: label.into(),
            key: None,
            shortcut: None,
            glyph: Some(glyph),
            icon: None,
            enabled: true,
            check: Check::None,
        };
        let nodes = if saved.is_some() {
            vec![
                node(Cmd::Open, current(Key::Open), 0xE8E5),
                node(Cmd::CopyPath, current(Key::CopyPath), 0xE8C8),
                node(Cmd::EditConnection, current(Key::Ui_menu_cmd_14), 0xE8AC),
                node(Cmd::RemoveConnection, current(Key::Text_remote_2), 0xE74D),
                node(Cmd::Disconnect, current(Key::Text_remote_3), 0xE8CD),
            ]
        } else if path.is_none() {
            vec![
                node(Cmd::BrowseNetwork, current(Key::Ui_menu_cmd_13), 0xE8CE),
                node(Cmd::ConnectServer, current(Key::Ui_menu_cmd_12), 0xE968),
            ]
        } else {
            return None;
        };
        Some(Popup {
            nodes,
            point: at,
            origin: Origin::Drive {
                path: path.unwrap_or(Path::new("")).into(),
                letter: '\0',
            },
            kind: "remote",
            keyboard: false,
            lang: self.win.active().model.strings.lang(),
            icons: vec![],
        })
    }
    pub(super) fn remote_menu(&mut self, origin: &Origin, command: Option<&Cmd>) -> bool {
        if command == Some(&Cmd::ConnectServer) {
            self.remote_new(None);
            return true;
        }
        let Origin::Drive { path, .. } = origin else {
            return false;
        };
        let info = self
            .remote
            .rows
            .iter()
            .find(|r| {
                r.to_uri()
                    .is_ok_and(|uri| uri.eq_ignore_ascii_case(&path.to_string_lossy()))
            })
            .cloned();
        let Some(info) = info else {
            return false;
        };
        match command {
            Some(Cmd::Open) => {
                self.remote_open_path(path);
            }
            Some(Cmd::EditConnection) => self.remote_credential(info.id, true),
            Some(Cmd::RemoveConnection) => {
                if self.remote.form.is_none() {
                    self.remote.form = Some(Form::new(info, Mode::Delete));
                }
            }
            Some(Cmd::Disconnect) => {
                if let Ok(prefix) = info.prefix() {
                    self.remote.send(Request::Disconnect { prefix });
                }
            }
            _ => return false,
        }
        wake(self.hwnd);
        true
    }
}
fn info_from_path(path: &Path) -> Option<ConnectionInfo> {
    if !is_remote(path) {
        return None;
    }
    let location = VirtualLocation::from_path(path)?;
    let (scheme, authority) = location.uri_prefix().split_once("://")?;
    let (username, server) = authority.rsplit_once('@').unwrap_or(("", authority));
    let (host, port) = server.rsplit_once(':')?;
    // User names in canonical prefixes are percent escaped; use the same parser for decoding.
    let mut user = Vec::new();
    let mut bytes = username.bytes();
    while let Some(b) = bytes.next() {
        user.push(if b == b'%' {
            ((bytes.next()? as char).to_digit(16)? * 16 + (bytes.next()? as char).to_digit(16)?)
                as u8
        } else {
            b
        });
    }
    Some(ConnectionInfo {
        protocol: Protocol::parse(scheme)?,
        host: host.trim_matches(['[', ']']).into(),
        port: port.parse().ok()?,
        username: String::from_utf8(user).ok()?,
        remote_path: location.remote_path()?,
        ..Default::default()
    })
}
pub(super) fn dispatch() {
    #[cfg(not(feature = "release"))]
    let start = std::time::Instant::now();
    for action in dialogs::take_actions() {
        if matches!(action, Action::Browse) {
            if let Some(hwnd) = dialogs::hwnd() {
                match pick_key(hwnd) {
                    Ok(Some(path)) => {
                        with_app(|a| {
                            if let Some(form) = &mut a.remote.form {
                                form.read(dialogs::input(), false);
                                form.info.ssh_key_path = Some(path.to_string_lossy().into_owned());
                                form.dirty = true;
                            }
                        });
                    }
                    Ok(None) => {}
                    Err(_) => {
                        with_app(|a| a.remote_error(RemoteError::InvalidInput));
                    }
                }
            }
        } else {
            with_app(|a| a.remote_action(action));
        }
    }
    // Apply user cancellation before accepting any ready worker completion.
    #[cfg(feature = "release")]
    with_app(App::poll_remote);
    #[cfg(not(feature = "release"))]
    let opening = with_app(|a| {
        a.poll_remote();
        a.remote
            .form
            .as_ref()
            .is_some_and(|f| f.mode == Mode::Connect && f.trust.is_none() && f.dirty && f.rebuild)
    }) == Some(true);
    #[cfg(not(feature = "release"))]
    let before_sync = start.elapsed();
    sync();
    #[cfg(not(feature = "release"))]
    if opening && dialogs::hwnd().is_some() && !dialogs::is_network() {
        let elapsed = start.elapsed();
        with_app(|a| {
            super::diagnostics::record_buffered(
                &a.diag,
                "remote_dialog_open",
                &[
                    ("ms", &format!("{:.3}", elapsed.as_secs_f64() * 1000.)),
                    (
                        "sync_ms",
                        &format!("{:.3}", (elapsed - before_sync).as_secs_f64() * 1000.),
                    ),
                ],
            );
        });
    }
}
pub(super) fn sync() {
    if dialogs::is_network() {
        return;
    }
    let properties = with_app(|a| {
        a.remote.properties.as_mut().map(|properties| {
            std::mem::take(&mut properties.dirty)
                .then(|| (a.hwnd, properties.spec(super::platform::strings())))
        })
    });
    if let Some(Some(properties)) = properties {
        if let Some((owner, spec)) = properties {
            if dialogs::hwnd().is_some() {
                dialogs::relocalize(&spec);
            } else if dialogs::show(owner, spec).is_err() {
                with_app(|a| a.remote.properties = None);
            }
        }
        return;
    }
    let snapshot = with_app(|a| {
        let Some(form) = &mut a.remote.form else {
            return (true, None);
        };
        if !form.dirty {
            return (false, None);
        }
        form.dirty = false;
        let rebuild = std::mem::take(&mut form.rebuild);
        (
            rebuild,
            Some((
                form.spec(),
                form.mode == Mode::Connect && form.trust.is_none(),
                form.info.clone(),
                form.protocol_index(),
                form.password.duplicate(),
                form.passphrase.duplicate(),
                form.error.clone(),
                form.busy,
                form.save,
                form.remember,
                match form.mode {
                    Mode::Edit => current(Key::Text_remote_4),
                    Mode::Delete => current(Key::Text_remote_5),
                    _ => current(Key::Text_remote_6),
                },
            )),
        )
    });
    let Some((rebuild, form)) = snapshot else {
        return;
    };
    let Some((
        spec,
        connect,
        info,
        protocol,
        password,
        passphrase,
        error,
        busy,
        save,
        remember,
        busy_text,
    )) = form
    else {
        if rebuild {
            dialogs::close(true);
        }
        return;
    };
    let populate = || {
        for (id, text) in [
            (HOST, info.host.as_str()),
            (PORT, &info.port.to_string()),
            (USER, &info.username),
            (KEY, info.ssh_key_path.as_deref().unwrap_or_default()),
            (PATH, &info.remote_path),
            (NAME, &info.display_name),
        ] {
            dialogs::set_value(id, text);
        }
        dialogs::set_choice(PROTOCOL, protocol);
        dialogs::set_choice(AUTH, usize::from(info.auth_method == AuthMethod::SshKey));
        dialogs::set_secret(PASSWORD, &password);
        dialogs::set_secret(PASSPHRASE, &passphrase);
        dialogs::set_check(SAVE, save);
        dialogs::set_check(REMEMBER, remember);
        let sftp = info.protocol == Protocol::Sftp;
        let key = sftp && info.auth_method == AuthMethod::SshKey;
        dialogs::visible(AUTH, sftp);
        for id in [KEY, BROWSE, PASSPHRASE] {
            dialogs::visible(id, key);
        }
        dialogs::visible(PASSWORD, !key);
    };
    if rebuild {
        dialogs::close(true);
        if let Some(owner) = with_app(|a| a.hwnd) {
            let result = if connect {
                dialogs::show_connect(owner, spec, &populate)
            } else {
                dialogs::show(owner, spec)
            };
            if result.is_err() {
                with_app(|a| {
                    a.remote.form = None;
                    a.remote_error(RemoteError::ConnectionFailed);
                });
                return;
            }
        }
    } else {
        dialogs::relocalize(&spec);
    }
    if !rebuild || !connect {
        populate();
    }
    dialogs::status(if busy { busy_text } else { &error }, busy);
}
fn pick_key(owner: HWND) -> Result<Option<PathBuf>> {
    let _language = oriel_shell::ui_language::SystemUiLanguage::enter();
    use windows::Win32::{
        System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_INPROC_SERVER},
        UI::Shell::*,
    };
    // SAFETY: picker and shell item remain on the owner STA. The returned COM string is freed before returning.
    unsafe {
        let picker: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        picker.SetOptions(
            FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST | FOS_DONTADDTORECENT,
        )?;
        if let Err(e) = picker.Show(owner) {
            if e.code().0 as u32 == 0x800704c7 {
                // non-colour: HRESULT_FROM_WIN32(ERROR_CANCELLED)
                return Ok(None);
            }
            return Err(e);
        }
        let name = picker.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let text = name.to_string();
        CoTaskMemFree(Some(name.0.cast()));
        let path = PathBuf::from(text?);
        if VirtualLocation::from_path(&path).is_some() {
            return Ok(None);
        }
        Ok(Some(path))
    }
}

#[test]
fn s2_open_properties_are_rebuilt_on_language_change() {
    let mut state = State {
        properties: Some(Properties {
            path: "sftp://example/test".into(),
            dir: true,
            size: 0,
            modified: 0,
            dirty: false,
        }),
        ..Default::default()
    };
    state.relocalize();
    let p = state.properties.unwrap();
    assert!(p.dirty);
    let en = p.spec(&crate::strings::EN);
    let zh = p.spec(&crate::strings::ZH);
    assert_ne!(en.title, zh.title);
    assert_ne!(en.fields[0].label, zh.fields[0].label);
    assert!(
        matches!(&zh.fields[1].kind,dialogs::Kind::ReadOnly(s) if s==crate::strings::ZH.folder)
    );
}
