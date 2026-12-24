use super::{worker::FailureCallback, Connection, RemoteError, Secret, Store, Table, Timeouts};
use oriel_core::{connections::ConnectionInfo, location::LocationKind, paths::AppPaths};
use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc, Arc, Mutex, OnceLock,
    },
};

/// Requests deliberately have no Debug implementation: key-auth passphrases travel only as Secret.
/// ```compile_fail
/// fn inspect(request: oriel_fs::remote::Request) { println!("{request:?}"); }
/// ```
pub enum Request {
    Connect {
        request: u64,
        info: Box<ConnectionInfo>,
        secret: Secret,
        passphrase: Secret,
        save: bool,
        remember: bool,
    },
    Update {
        request: u64,
        info: Box<ConnectionInfo>,
        credential: Option<Secret>,
    },
    Delete {
        request: u64,
        id: String,
    },
    Credential {
        request: u64,
        id: String,
        edit: bool,
    },
    Disconnect {
        prefix: String,
    },
    Cancel {
        request: u64,
    },
    Trust {
        request: u64,
        info: Box<ConnectionInfo>,
    },
}
pub enum Event {
    Snapshot {
        rows: Vec<ConnectionInfo>,
        active: Vec<String>,
        error: Option<RemoteError>,
    },
    Connected {
        request: u64,
        result: Result<Box<ConnectionInfo>, RemoteError>,
    },
    Updated {
        request: u64,
        result: Result<(), RemoteError>,
    },
    Credential {
        request: u64,
        id: String,
        edit: bool,
        secret: Option<Secret>,
    },
    Failure {
        info: Box<ConnectionInfo>,
        error: RemoteError,
    },
}
type Wake = Arc<dyn Fn() + Send + Sync>;
enum Message {
    Subscribe {
        owner: u64,
        events: mpsc::Sender<Event>,
        wake: Wake,
    },
    Unsubscribe(u64),
    Request(u64, Request),
    Connected {
        owner: u64,
        request: u64,
        result: Result<Box<ConnectionInfo>, RemoteError>,
    },
    Failure(Box<ConnectionInfo>, RemoteError),
    Stop,
}
struct Subscriber {
    events: mpsc::Sender<Event>,
    wake: Wake,
}
impl Subscriber {
    fn send(&self, event: Event) {
        if self.events.send(event).is_ok() {
            (self.wake)();
        }
    }
}
struct Pending {
    handle: Arc<Connection>,
    credential: Option<Secret>,
    save: bool,
}
pub struct Service {
    tx: mpsc::Sender<Message>,
    pub table: Arc<Table>,
    stopped: Mutex<Option<mpsc::Receiver<()>>>,
}
pub struct Client {
    pub service: Arc<Service>,
    pub events: mpsc::Receiver<Event>,
    owner: u64,
}
impl Client {
    pub fn request(&self, request: Request) {
        let _ = self.service.tx.send(Message::Request(self.owner, request));
    }
}
impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.service.tx.send(Message::Unsubscribe(self.owner));
    }
}
static SERVICE: OnceLock<Result<Arc<Service>, RemoteError>> = OnceLock::new();
impl Service {
    /// Pure lookup; never creates the service or starts remote work before first frame.
    pub fn connections() -> Option<Arc<Table>> {
        SERVICE
            .get()
            .and_then(|s| s.as_ref().ok())
            .map(|s| s.table.clone())
    }
    /// Called after the first painted frame. Starting this owner performs no UI-thread file access.
    pub fn shared(paths: AppPaths) -> Result<Arc<Self>, RemoteError> {
        SERVICE.get_or_init(|| Self::start(paths)).clone()
    }
    fn start(paths: AppPaths) -> Result<Arc<Self>, RemoteError> {
        let (tx, receive) = mpsc::channel();
        let (done, stopped) = mpsc::channel();
        let table = Arc::new(Table::with_data_dir(paths.data.clone()));
        let service = Arc::new(Self {
            tx: tx.clone(),
            table: table.clone(),
            stopped: Mutex::new(Some(stopped)),
        });
        for kind in [LocationKind::Ftp, LocationKind::Ftps, LocationKind::Sftp] {
            crate::route::Registry::shared().register(kind, table.clone());
        }
        std::thread::Builder::new()
            .name("oriel-remote-store".into())
            .spawn(move || {
                super::pending::recover_local(&paths.data);
                Owner::new(paths, table, tx).run(receive);
                let _ = done.send(());
            })
            .map_err(|_| RemoteError::Store)?;
        Ok(service)
    }
    pub fn subscribe(self: &Arc<Self>, wake: Wake) -> Client {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let owner = NEXT.fetch_add(1, Ordering::Relaxed);
        let (events, receive) = mpsc::channel();
        let _ = self.tx.send(Message::Subscribe {
            owner,
            events,
            wake,
        });
        Client {
            service: self.clone(),
            events: receive,
            owner,
        }
    }
    pub fn shutdown_global() {
        if let Some(Ok(service)) = SERVICE.get() {
            service.table.shutdown();
            let _ = service.tx.send(Message::Stop);
        }
    }
    /// Only the local store owner is drained; remote transports stay abandoned.
    pub fn release_global() {
        Self::shutdown_global();
        if let Some(Ok(service)) = SERVICE.get() {
            if let Some(stopped) = service
                .stopped
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take()
            {
                let _ = stopped.recv();
            }
        }
    }
}
struct Owner {
    store: Store,
    rows: Vec<ConnectionInfo>,
    load_error: Option<RemoteError>,
    table: Arc<Table>,
    tx: mpsc::Sender<Message>,
    subscribers: BTreeMap<u64, Subscriber>,
    pending: BTreeMap<(u64, u64), Pending>,
}
impl Owner {
    fn new(paths: AppPaths, table: Arc<Table>, tx: mpsc::Sender<Message>) -> Self {
        let store = Store::new(&paths);
        let loaded = store.load();
        let load_error = loaded
            .as_ref()
            .err()
            .cloned()
            .or_else(|| store.read_only().then_some(RemoteError::Store));
        let rows = loaded.unwrap_or_default();
        Self {
            store,
            rows,
            load_error,
            table,
            tx,
            subscribers: BTreeMap::new(),
            pending: BTreeMap::new(),
        }
    }
    fn snapshot(&self) {
        for s in self.subscribers.values() {
            s.send(Event::Snapshot {
                rows: self.rows.clone(),
                active: self.table.active(),
                error: self.load_error.clone(),
            });
        }
    }
    fn send(&self, owner: u64, event: Event) {
        if let Some(s) = self.subscribers.get(&owner) {
            s.send(event);
        }
    }
    fn save_row(&mut self, mut info: ConnectionInfo) -> Result<(), RemoteError> {
        if self.load_error.is_some() {
            return Err(RemoteError::Store);
        }
        // Browse-network registration can race the initial UI snapshot. Deduplicate
        // against the owning worker's current rows, not only the window's copy.
        if info.protocol == oriel_core::connections::Protocol::Smb {
            if let Some(old) = self.rows.iter().find(|old| {
                old.protocol == info.protocol
                    && old
                        .unc_path
                        .as_deref()
                        .zip(info.unc_path.as_deref())
                        .is_some_and(|(a, b)| {
                            a.trim_end_matches('\\')
                                .eq_ignore_ascii_case(b.trim_end_matches('\\'))
                        })
            }) {
                info.id.clone_from(&old.id);
            }
        }
        if self
            .rows
            .iter()
            .any(|old| old.id == info.id && old.auth_method != info.auth_method)
        {
            // Clear before changing the meaning of this id's secret, even if the metadata write fails.
            self.store.set_credential(&info.id, None)?;
        }
        let mut rows = self.rows.clone();
        if let Some(old) = rows.iter_mut().find(|r| r.id == info.id) {
            *old = info;
        } else {
            rows.push(info);
        }
        self.store.save(&rows)?;
        self.rows = rows;
        Ok(())
    }
    fn run(mut self, receive: mpsc::Receiver<Message>) {
        while let Ok(message) = receive.recv() {
            match message {
                Message::Subscribe {
                    owner,
                    events,
                    wake,
                } => {
                    self.subscribers.insert(owner, Subscriber { events, wake });
                    self.snapshot();
                }
                Message::Unsubscribe(owner) => {
                    self.subscribers.remove(&owner);
                    self.pending.retain(|(id, _), p| {
                        if *id == owner {
                            p.handle.shutdown();
                            false
                        } else {
                            true
                        }
                    });
                }
                Message::Request(owner, request) => self.request(owner, request),
                Message::Connected {
                    owner,
                    request,
                    result,
                } => {
                    let Some(pending) = self.pending.remove(&(owner, request)) else {
                        continue;
                    };
                    let result = result.and_then(|info| {
                        self.table.register(
                            &info.prefix().map_err(|_| RemoteError::InvalidInput)?,
                            pending.handle.clone(),
                        );
                        if pending.save {
                            self.save_row((*info).clone())?;
                        }
                        if let Some(secret) = &pending.credential {
                            self.store.set_credential(&info.id, Some(secret))?;
                        }
                        Ok(info)
                    });
                    self.send(owner, Event::Connected { request, result });
                    self.snapshot();
                }
                Message::Failure(info, error) => {
                    for s in self.subscribers.values() {
                        s.send(Event::Failure {
                            info: info.clone(),
                            error: error.clone(),
                        });
                    }
                }
                Message::Stop => break,
            }
        }
        for p in self.pending.into_values() {
            p.handle.shutdown();
        }
        self.table.shutdown();
    }
    fn request(&mut self, owner: u64, request: Request) {
        match request {
            Request::Connect {
                request,
                info,
                secret,
                passphrase,
                save,
                remember,
            } => {
                let tx = self.tx.clone();
                let failed_tx = self.tx.clone();
                let failed: FailureCallback = Arc::new(move |info, error| {
                    let _ = failed_tx.send(Message::Failure(Box::new(info), error));
                });
                let credential = (save && remember).then(|| {
                    if info.auth_method == oriel_core::connections::AuthMethod::SshKey {
                        passphrase.duplicate()
                    } else {
                        secret.duplicate()
                    }
                });
                match self.table.connect(
                    *info,
                    secret,
                    passphrase,
                    Timeouts::default(),
                    move |result| {
                        let _ = tx.send(Message::Connected {
                            owner,
                            request,
                            result: result.map(Box::new),
                        });
                    },
                    failed,
                ) {
                    Ok(handle) => {
                        self.pending.insert(
                            (owner, request),
                            Pending {
                                handle,
                                credential,
                                save,
                            },
                        );
                    }
                    Err(e) => self.send(
                        owner,
                        Event::Connected {
                            request,
                            result: Err(e),
                        },
                    ),
                }
            }
            Request::Credential { request, id, edit } => self.send(
                owner,
                Event::Credential {
                    request,
                    secret: self.store.credential(&id),
                    id,
                    edit,
                },
            ),
            Request::Cancel { request } => {
                if let Some(p) = self.pending.remove(&(owner, request)) {
                    p.handle.shutdown();
                }
            }
            Request::Disconnect { prefix } => {
                self.table.disconnect(&prefix);
                self.snapshot();
            }
            Request::Trust { request, info } => {
                if let Ok(prefix) = info.prefix() {
                    if let Some(c) = self.table.get(&prefix) {
                        c.set_trust(&info);
                    }
                }
                let result = if self.rows.iter().any(|r| r.id == info.id) {
                    self.save_row(*info)
                } else {
                    Ok(())
                };
                self.send(owner, Event::Updated { request, result });
                self.snapshot();
            }
            Request::Update {
                request,
                mut info,
                credential,
            } => {
                let result = (|| {
                    info.validate().map_err(|_| RemoteError::InvalidInput)?;
                    let credential_changed = credential.as_ref().is_some_and(|new| {
                        self.store
                            .credential(&info.id)
                            .is_none_or(|old| old.expose() != new.expose())
                    });
                    if let Some(old) = self.rows.iter().find(|r| r.id == info.id) {
                        info.trusted_cert_thumbprint
                            .clone_from(&old.trusted_cert_thumbprint);
                        info.trusted_host_key_fingerprint
                            .clone_from(&old.trusted_host_key_fingerprint);
                        if credential_changed
                            || old.prefix() != info.prefix()
                            || old.protocol != info.protocol
                            || old.ftps_mode != info.ftps_mode
                            || old.auth_method != info.auth_method
                            || old.ssh_key_path != info.ssh_key_path
                        {
                            if let Ok(prefix) = old.prefix() {
                                self.table.disconnect(&prefix);
                            }
                        }
                    }
                    let id = info.id.clone();
                    self.save_row(*info)?;
                    if let Some(secret) = credential {
                        self.store.set_credential(&id, Some(&secret))?;
                    }
                    Ok(())
                })();
                self.send(owner, Event::Updated { request, result });
                self.snapshot();
            }
            Request::Delete { request, id } => {
                let result = (|| {
                    if self.load_error.is_some() {
                        return Err(RemoteError::Store);
                    }
                    if let Some(info) = self.rows.iter().find(|r| r.id == id) {
                        if let Ok(prefix) = info.prefix() {
                            self.table.disconnect(&prefix);
                        }
                    }
                    self.store.set_credential(&id, None)?;
                    let rows: Vec<_> = self.rows.iter().filter(|r| r.id != id).cloned().collect();
                    self.store.save(&rows)?;
                    self.rows = rows;
                    Ok(())
                })();
                self.send(owner, Event::Updated { request, result });
                self.snapshot();
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn smb_registration_deduplicates_unc_on_the_store_worker() {
        let root_guard = super::super::store::test_dir("smb-register");
        let root = root_guard.path().to_owned();
        let paths = AppPaths::from_local_app_data(&root);
        let (tx, _) = mpsc::channel();
        let mut owner = Owner::new(paths, Arc::default(), tx);
        let first = ConnectionInfo {
            protocol: oriel_core::connections::Protocol::Smb,
            port: 445,
            unc_path: Some(r"\\localhost\public".into()),
            display_name: "localhost\\public".into(),
            ..Default::default()
        };
        let id = first.id.clone();
        owner.save_row(first).unwrap();
        owner
            .save_row(ConnectionInfo {
                protocol: oriel_core::connections::Protocol::Smb,
                port: 445,
                unc_path: Some(r"\\LOCALHOST\PUBLIC\".into()),
                display_name: "same UNC".into(),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(owner.rows.len(), 1);
        assert_eq!(owner.rows[0].id, id);
        assert_eq!(owner.store.load().unwrap().len(), 1);
        drop(owner);
    }
    #[test]
    fn edit_keeps_trust_releases_old_identity_and_delete_erases_credential() {
        let original = ConnectionInfo {
            host: "fixture.invalid".into(),
            trusted_host_key_fingerprint: Some("AB".repeat(32)),
            ..Default::default()
        };
        let root_guard = super::super::store::test_dir("service");
        let root = root_guard.path().to_owned();
        let paths = AppPaths::from_local_app_data(&root);
        let credential_path = paths.credentials();
        let store = Store::new(&paths);
        store.save(std::slice::from_ref(&original)).unwrap();
        let secret = Secret::new("synthetic edit fixture".into());
        store.set_credential(&original.id, Some(&secret)).unwrap();
        let table = Arc::new(Table::default());
        let (tx, _) = mpsc::channel();
        let mut owner = Owner::new(paths, table.clone(), tx);
        // SFTP is the round-1 stub: this handle makes no network connection.
        let handle = table
            .connect(
                original.clone(),
                Secret::default(),
                Secret::default(),
                Timeouts::default(),
                |_| {},
                Arc::new(|_, _| {}),
            )
            .unwrap();
        let prefix = original.prefix().unwrap();
        let weak = Arc::downgrade(&handle);
        table.register(&prefix, handle.clone());
        drop(handle);
        let mut edited = original.clone();
        edited.host = "edited.invalid".into();
        edited.port = 2222;
        edited.username = "edited".into();
        edited.trusted_host_key_fingerprint = None;
        owner.request(
            1,
            Request::Update {
                request: 1,
                info: Box::new(edited),
                credential: None,
            },
        );
        assert!(table.get(&prefix).is_none());
        assert!(weak.upgrade().is_none());
        assert_eq!(
            owner.rows[0].trusted_host_key_fingerprint,
            original.trusted_host_key_fingerprint
        );
        assert!(owner.store.credential(&original.id).is_some());
        let mut key_auth = owner.rows[0].clone();
        key_auth.auth_method = oriel_core::connections::AuthMethod::SshKey;
        owner.save_row(key_auth).unwrap();
        assert!(
            owner.store.credential(&original.id).is_none(),
            "credentials must not cross authentication methods"
        );
        owner
            .store
            .set_credential(&original.id, Some(&secret))
            .unwrap();
        let id = original.id;
        owner.request(
            1,
            Request::Delete {
                request: 2,
                id: id.clone(),
            },
        );
        assert!(owner.rows.is_empty());
        assert!(owner.store.credential(&id).is_none());
        assert!(!credential_path.exists());
        super::super::store::writable(&root).unwrap();
    }
}
