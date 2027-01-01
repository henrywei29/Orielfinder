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

type FolderTotal = std::result::Result<(u128, usize), RemoteError>;

// Each properties dialog owns its receiver. A late reply cannot reach a replacement.
struct FolderScan {
    cancel: oriel_fs::CancellationToken,
    rx: std::sync::mpsc::Receiver<FolderTotal>,
    result: Option<FolderTotal>,
}
impl Drop for FolderScan {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}
impl FolderScan {
    fn start(path: PathBuf, slot: Arc<std::sync::atomic::AtomicIsize>) -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        let cancel = oriel_fs::CancellationToken::default();
        let token = cancel.clone();
        // Same one-shot task and window wake as the network browser. Never join on close.
        let _ = std::thread::Builder::new()
            .name("remote-properties".into())
            .spawn(move || {
                let result = Self::measure(&path, &token);
                if !token.is_cancelled() && tx.send(result).is_ok() {
                    let hwnd = slot.load(Ordering::Acquire);
                    if hwnd != 0 {
                        wake(HWND(hwnd as *mut _));
                    }
                }
            });
        Self {
            cancel,
            rx,
            result: None,
        }
    }
    fn measure(path: &Path, cancel: &oriel_fs::CancellationToken) -> FolderTotal {
        let location = VirtualLocation::from_path(path).ok_or(RemoteError::InvalidInput)?;
        let root = location.remote_path().ok_or(RemoteError::InvalidInput)?;
        let connection = Service::connections()
            .and_then(|table| table.get(&location.identity()))
            .filter(|c| c.info().prefix().as_deref() == Ok(location.uri_prefix()))
            .ok_or(RemoteError::ConnectionNotFound)?;
        oriel_fs::remote::folder_size(&connection, &root, cancel)
    }
    fn poll(&mut self) -> bool {
        if self.result.is_some() {
            return false;
        }
        self.result = Some(match self.rx.try_recv() {
            Ok(total) => total,
            Err(std::sync::mpsc::TryRecvError::Empty) => return false,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Err(RemoteError::Disconnected),
        });
        true
    }
    fn text(&self, strings: &crate::strings::Strings) -> String {
        let (mut text, unread) = match &self.result {
            None => return strings.t(Key::Disk_Scanning).into(),
            Some(Err(_)) => (strings.t(Key::Group_Unknown).to_owned(), 1),
            Some(Ok((bytes, unread))) => {
                let text = match u64::try_from(*bytes) {
                    Ok(size) => format!("{} ({size} B)", oriel_preview::format_size(size)),
                    Err(_) => format!("{bytes} B"),
                };
                (text, *unread)
            }
        };
        if unread != 0 {
            text.push_str(" · ");
            text.push_str(&oriel_core::catalogue::format_pattern(
                strings.t(Key::Disk_Errors),
                &[&unread],
            ));
        }
        text
    }
}

struct Properties {
    path: PathBuf,
    dir: bool,
    size: u64,
    modified: u64,
    scan: Option<FolderScan>,
    rebuild: bool,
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
        if let Some(scan) = &self.scan {
            rows.push((strings.t(Key::Size), scan.text(strings)));
        } else if !dir {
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
    rows_ready: bool,
    active: Vec<String>,
    form: Option<Form>,
    properties: Option<Properties>,
    request: u64,
    pending: Option<u64>,
    credential_request: Option<u64>,
    address: Option<Address>,
    target: Option<crate::workspace::PaneId>,
    last_error: Option<RemoteError>,
    posted: Option<Arc<AtomicBool>>,
    bookmark: Option<(u64, ConnectionInfo, crate::workspace::PaneId)>,
}
impl State {
    fn set_rows(&mut self, rows: Vec<ConnectionInfo>) -> Option<Address> {
        self.rows = rows;
        // Later snapshots can arrive mid-login and must not consume its destination.
        if self.rows_ready {
            return None;
        }
        self.rows_ready = true;
        self.address.take()
    }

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
        self.address = None;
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
#[derive(PartialEq, Eq)]
struct OriginPane {
    pane: crate::workspace::PaneId,
    generation: u64,
    location: Location,
    current: PathBuf,
    searching: bool,
}
impl OriginPane {
    fn capture(pane: &crate::pane::PaneState) -> Self {
        Self {
            pane: pane.id,
            generation: pane.load.generation,
            location: pane.location,
            current: pane.navigation.current.clone(),
            searching: pane.search.active(),
        }
    }
}
struct Address {
    origin: OriginPane,
    path: PathBuf,
}
impl Address {
    fn refresh_current(&self) -> bool {
        use crate::pane::navigation::key;
        // Navigation skips a new request for an equivalent URI, even after a failed load.
        self.origin.location == Location::Folder
            && !self.origin.searching
            && key(&self.origin.current) == key(&self.path)
    }

    fn still_current(&self, now: Option<OriginPane>) -> bool {
        now.as_ref() == Some(&self.origin)
    }
}
enum Queued {
    Address(Address),
    Path(PathBuf),
    Properties {
        path: PathBuf,
        dir: bool,
        link: bool,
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
// Only explicit address submission and the error panel's Retry may request authentication.
pub(crate) fn request_address(hwnd: HWND, pane: &crate::pane::PaneState, path: &Path) -> bool {
    let Some(location) = VirtualLocation::from_path(path).filter(|v| v.remote_path().is_some())
    else {
        return false;
    };
    QUEUED.with_borrow_mut(|q| {
        q.push_back(Queued::Address(Address {
            origin: OriginPane::capture(pane),
            path: location.identity().into(),
        }));
    });
    wake(hwnd);
    true
}
fn wake(hwnd: HWND) {
    let _ = platform::post(hwnd, WM_REMOTE);
}
pub(crate) fn request_properties(
    hwnd: HWND,
    path: PathBuf,
    dir: bool,
    link: bool,
    size: u64,
    modified: u64,
) {
    if !is_remote(&path) {
        return;
    }
    QUEUED.with_borrow_mut(|q| {
        q.push_back(Queued::Properties {
            path,
            dir,
            link,
            size,
            modified,
        })
    });
    let _ = platform::post(hwnd, WM_REMOTE);
}
impl App {
    fn show_remote_properties(
        &mut self,
        path: PathBuf,
        dir: bool,
        link: bool,
        size: u64,
        modified: u64,
    ) {
        if self.remote.form.is_some() || !self.first_frame {
            return;
        }
        let rebuild = self.remote.properties.take().is_some();
        self.remote.properties = Some(Properties {
            scan: (dir && !link).then(|| FolderScan::start(path.clone(), self.window_slot.clone())),
            rebuild,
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
                Queued::Address(address) => self.open_address(address),
                Queued::Path(path) => {
                    self.remote_open_path(&path);
                }
                Queued::Properties {
                    path,
                    dir,
                    link,
                    size,
                    modified,
                } => self.show_remote_properties(path, dir, link, size, modified),
            }
        }
        if let Some(properties) = &mut self.remote.properties {
            properties.dirty |= properties.scan.as_mut().is_some_and(FolderScan::poll);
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
                    let waiting = self.remote.set_rows(rows);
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
                    if let Some(address) = waiting {
                        self.open_address(address);
                    }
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
                    if let Some(address) = &self.remote.address {
                        if !self.address_current(address)
                            || saved_for_uri(&self.remote.rows, &address.path.to_string_lossy())
                                .is_none_or(|row| row.id != id)
                        {
                            self.remote.address = None;
                            continue;
                        }
                    }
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
                            if let Some(address) = self.remote.address.take() {
                                self.list_address(address);
                            } else {
                                self.remote_navigate(&info);
                            }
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
        self.remote.address = None;
        self.remote.credential_request = None;
        self.remote.target = Some(self.win.panes.active_id());
        self.remote.form = Some(Form::new(info.unwrap_or_default(), Mode::Connect));
        wake(self.hwnd);
    }
    fn address_current(&self, address: &Address) -> bool {
        address.still_current(
            self.win
                .panes
                .get(address.origin.pane)
                .map(OriginPane::capture),
        )
    }
    fn list_address(&mut self, address: Address) {
        if !self.address_current(&address) {
            return;
        }
        self.with_pane_id(address.origin.pane, |p, ctx| {
            if address.refresh_current() {
                p.refresh(ctx);
            } else {
                p.request_folder(ctx, address.path, None);
            }
        });
    }
    fn open_address(&mut self, address: Address) {
        if !self.address_current(&address) || self.remote_dialog_open() {
            return;
        }
        self.remote.credential_request = None;
        self.remote.address = None;
        self.start_remote();
        if self.remote.client.is_some() && !self.remote.rows_ready {
            self.remote.address = Some(address);
            return;
        }
        let uri = address.path.to_string_lossy();
        let active = self
            .remote
            .client
            .as_ref()
            .and_then(|c| c.service.table.get(&uri))
            .map(|connection| connection.info());
        if let Some(row) = needs_login(&self.remote.rows, &uri, active.as_ref()) {
            self.remote_credential(row.id.clone(), false);
            self.remote.address = Some(address);
        } else {
            // Unknown or ambiguous addresses retain the loader's normal error handling.
            self.list_address(address);
        }
    }
    pub(super) fn remote_open_path(&mut self, path: &Path) -> bool {
        self.remote.target = Some(self.win.panes.active_id());
        let saved = saved_for_uri(&self.remote.rows, &path.to_string_lossy())
            .cloned()
            .or_else(|| super::network::saved_for_path(path));
        if let Some(info) = saved {
            if info.protocol == Protocol::Smb
                || self.remote.client.as_ref().is_some_and(|c| {
                    info.prefix().is_ok_and(|prefix| {
                        c.service
                            .table
                            .get(&prefix)
                            .is_some_and(|active| active.info().prefix() == Ok(prefix))
                    })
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
        self.remote.address = None;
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
fn needs_login<'a>(
    rows: &'a [ConnectionInfo],
    uri: &str,
    active: Option<&ConnectionInfo>,
) -> Option<&'a ConnectionInfo> {
    let saved = saved_for_uri(rows, uri)?;
    active
        .is_none_or(|connection| connection.prefix() != saved.prefix())
        .then_some(saved)
}

fn saved_for_uri<'a>(rows: &'a [ConnectionInfo], uri: &str) -> Option<&'a ConnectionInfo> {
    let mut longest = 0;
    let mut best = None;
    for row in rows {
        let Ok(path) = row.to_uri() else { continue };
        let prefix = path.trim_end_matches('/');
        let Some(rest) = uri.strip_prefix(prefix) else {
            continue;
        };
        if !rest.is_empty() && !rest.starts_with('/') {
            continue;
        }
        if prefix.len() > longest {
            longest = prefix.len();
            best = Some(row);
        } else if prefix.len() == longest {
            best = None;
        }
    }
    best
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
            std::mem::take(&mut properties.dirty).then(|| {
                (
                    a.hwnd,
                    properties.spec(super::platform::strings()),
                    std::mem::take(&mut properties.rebuild),
                )
            })
        })
    });
    if let Some(Some(properties)) = properties {
        if let Some((owner, spec, rebuild)) = properties {
            if rebuild {
                dialogs::close(false);
            }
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
    use windows::Win32::{System::Com::CoTaskMemFree, UI::Shell::*};
    // SAFETY: picker and shell item remain on the owner STA. The returned COM string is freed before returning.
    unsafe {
        let picker: IFileOpenDialog = oriel_shell::file_dialog_reg::create_dialog()?;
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
fn address_waits_for_first_snapshot_but_is_not_replayed_during_login() {
    let mut state = State {
        address: Some(Address {
            origin: OriginPane {
                pane: crate::workspace::PaneId(1),
                generation: 1,
                location: Location::Folder,
                current: "home".into(),
                searching: false,
            },
            path: "sftp://example:22/docs/sub".into(),
        }),
        ..Default::default()
    };
    let row = ConnectionInfo {
        host: "example".into(),
        remote_path: "/docs".into(),
        ..Default::default()
    };
    let address = state.set_rows(vec![row.clone()]).unwrap();
    assert!(needs_login(&state.rows, &address.path.to_string_lossy(), None).is_some());
    state.address = Some(address);
    assert!(state.set_rows(vec![row]).is_none());
    assert!(state.address.is_some());
}

#[test]
fn address_uses_active_session_or_prompts_only_for_a_matching_saved_login() {
    let rows = [ConnectionInfo {
        host: "example".into(),
        username: "A".into(),
        remote_path: "/docs".into(),
        ..Default::default()
    }];
    let uri = VirtualLocation::parse("SFTP://A@EXAMPLE/docs/sub dir")
        .unwrap()
        .identity();
    assert_eq!(uri, "sftp://A@example:22/docs/sub%20dir");
    assert_eq!(needs_login(&rows, &uri, None).unwrap().id, rows[0].id);
    assert!(needs_login(&rows, &uri, Some(&rows[0])).is_none());
    let mut other = rows[0].clone();
    other.username = "a".into();
    assert!(needs_login(&rows, &uri, Some(&other)).is_some());
    assert!(needs_login(&[], &uri, None).is_none());
}

#[test]
fn address_retry_refreshes_the_same_remote_directory_with_an_implicit_port() {
    let mut address = Address {
        origin: OriginPane {
            pane: crate::workspace::PaneId(1),
            generation: 1,
            location: Location::Folder,
            current: "SFTP://EXAMPLE/sub dir".into(),
            searching: false,
        },
        path: "sftp://example:22/sub%20dir".into(),
    };
    assert!(address.refresh_current());
    address.origin.searching = true;
    assert!(!address.refresh_current());
    address.origin.searching = false;
    address.path = "sftp://example:22/Sub%20dir".into();
    assert!(!address.refresh_current());
}

#[test]
fn address_expires_on_navigation_close_or_cancel() {
    let snapshot = |id, generation| OriginPane {
        pane: crate::workspace::PaneId(id),
        generation,
        location: Location::Folder,
        current: "sftp://example/".into(),
        searching: false,
    };
    let address = Address {
        origin: snapshot(2, 1),
        path: "sftp://example/sub".into(),
    };
    assert!(address.still_current(Some(snapshot(2, 1))));
    assert!(!address.still_current(Some(snapshot(1, 1))));
    assert!(!address.still_current(Some(snapshot(2, 2))));
    assert!(!address.still_current(None));
    let mut state = State {
        address: Some(address),
        credential_request: Some(1),
        pending: Some(2),
        ..Default::default()
    };
    state.cancel();
    assert!(
        state.address.is_none() && state.credential_request.is_none() && state.pending.is_none()
    );
}

#[test]
fn saved_for_uri_uses_the_unique_most_specific_directory() {
    let row = |path: &str| ConnectionInfo {
        host: "example".into(),
        username: "A".into(),
        remote_path: path.into(),
        ..Default::default()
    };
    let rows = [row("/"), row("/a"), row("/a/b")];
    let pick = |uri| saved_for_uri(&rows, uri).map(|r| r.remote_path.as_str());
    assert_eq!(pick("sftp://A@example:22/a/b"), Some("/a/b"));
    assert_eq!(pick("sftp://A@example:22/a/b/c"), Some("/a/b"));
    assert_eq!(pick("sftp://A@example:22/a/bc"), Some("/a"));
    assert_eq!(pick("sftp://A@example:22/A"), Some("/"));
    for uri in [
        "ftps://A@example:22/a",
        "sftp://A@example:23/a",
        "sftp://A@other:22/a",
        "sftp://a@example:22/a",
        "sftp://example:22/a",
    ] {
        assert!(saved_for_uri(&rows, uri).is_none());
    }
    let rows = [row("/"), row("/a"), row("/a")];
    assert!(saved_for_uri(&rows, "sftp://A@example:22/a").is_none());
    assert!(saved_for_uri(&rows, "sftp://A@example:22/a/b").is_none());
}

#[test]
fn properties_cancel_ignores_late_results_and_marks_partial_sizes() {
    let (tx, rx) = std::sync::mpsc::channel();
    let cancel = oriel_fs::CancellationToken::default();
    let mut scan = FolderScan {
        cancel: cancel.clone(),
        rx,
        result: None,
    };
    assert!(!scan.poll());
    assert_eq!(scan.text(&crate::strings::EN), "Scanning");
    tx.send(Ok((7, 2))).unwrap();
    assert!(scan.poll());
    assert!(scan.text(&crate::strings::EN).contains("7 B"));
    assert!(scan
        .text(&crate::strings::EN)
        .contains("Inaccessible folders: 2"));
    assert!(scan
        .text(&crate::strings::ZH)
        .contains("2 个文件夹无法访问"));
    scan.result = Some(Err(RemoteError::Timeout));
    let unknown = scan.text(&crate::strings::EN);
    assert!(unknown.contains("Unknown") && unknown.contains("Inaccessible folders: 1"));
    drop(scan);
    assert!(cancel.is_cancelled());
    assert!(tx.send(Ok((9, 0))).is_err());
}

#[test]
fn s2_open_properties_are_rebuilt_on_language_change() {
    let mut state = State {
        properties: Some(Properties {
            path: "sftp://example/test".into(),
            dir: true,
            size: 0,
            modified: 0,
            scan: None,
            rebuild: false,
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
