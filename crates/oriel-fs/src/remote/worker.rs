use super::{transport, RemoteError, Secret, Session, Timeouts};
use crate::{route::Provider, CancellationToken, FolderListing, FsError, LoadOptions, Timings};
use oriel_core::{
    connections::{ConnectionInfo, Protocol},
    location::VirtualLocation,
};
use std::{
    collections::BTreeMap,
    sync::{mpsc, Arc, Mutex, RwLock, Weak},
    time::{Duration, Instant},
};

pub fn prefix_matches(prefix: &str, uri: &str) -> bool {
    let prefix = prefix.trim_end_matches('/');
    uri.get(..prefix.len())
        .is_some_and(|p| p.eq_ignore_ascii_case(prefix))
        && uri
            .get(prefix.len()..)
            .is_some_and(|tail| tail.is_empty() || tail.starts_with('/'))
}
enum Work {
    List {
        path: String,
        cancel: CancellationToken,
        reply: mpsc::Sender<Result<FolderListing, RemoteError>>,
    },
    Recover(std::path::PathBuf),
    Stop,
}
pub struct Connection {
    tx: mpsc::Sender<Work>,
    stop: CancellationToken,
    info: Arc<Mutex<ConnectionInfo>>,
    auth: Arc<(Secret, Secret)>,
    timeouts: Timeouts,
}
impl Connection {
    /// Worker only: transfer sessions never enter the browsing worker's queue.
    pub fn transfer_session(
        &self,
        cancel: &CancellationToken,
    ) -> Result<Box<dyn Session>, RemoteError> {
        if self.stop.is_cancelled() || cancel.is_cancelled() {
            return Err(RemoteError::Cancelled);
        }
        let info = self.info();
        let mut session = transport(info.protocol);
        session.set_shutdown(self.stop.clone());
        session.connect(&info, &self.auth.0, &self.auth.1, self.timeouts, cancel)?;
        Ok(session)
    }
    pub fn info(&self) -> ConnectionInfo {
        self.info.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
    pub fn shutdown(&self) {
        self.stop.cancel();
        let _ = self.tx.send(Work::Stop);
    }
    pub fn set_trust(&self, info: &ConnectionInfo) {
        let mut current = self.info.lock().unwrap_or_else(|e| e.into_inner());
        current
            .trusted_cert_thumbprint
            .clone_from(&info.trusted_cert_thumbprint);
        current
            .trusted_host_key_fingerprint
            .clone_from(&info.trusted_host_key_fingerprint);
    }
    fn list(
        &self,
        path: String,
        cancel: &CancellationToken,
    ) -> Result<Option<FolderListing>, RemoteError> {
        if cancel.is_cancelled() {
            return Ok(None);
        }
        if self.stop.is_cancelled() {
            return Err(RemoteError::ConnectionNotFound);
        }
        let (reply, receive) = mpsc::channel();
        self.tx
            .send(Work::List {
                path,
                cancel: cancel.clone(),
                reply,
            })
            .map_err(|_| RemoteError::Disconnected)?;
        loop {
            if cancel.is_cancelled() {
                return Ok(None);
            }
            if self.stop.is_cancelled() {
                return Err(RemoteError::ConnectionNotFound);
            }
            match receive.recv_timeout(Duration::from_millis(20)) {
                Ok(Ok(listing)) => return Ok(Some(listing)),
                Ok(Err(RemoteError::Cancelled)) => return Ok(None),
                Ok(Err(e)) => return Err(e),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(_) => return Err(RemoteError::Disconnected),
            }
        }
    }
}
impl Drop for Connection {
    fn drop(&mut self) {
        self.shutdown();
    }
}
#[derive(Default)]
pub struct Table {
    pub(super) data: std::path::PathBuf,
    active: RwLock<BTreeMap<String, Arc<Connection>>>,
    // Includes connecting workers, which are not registered in the active table yet.
    workers: Mutex<Vec<Weak<Connection>>>,
}
pub type FailureCallback = Arc<dyn Fn(ConnectionInfo, RemoteError) + Send + Sync>;
impl Table {
    pub fn with_data_dir(data: std::path::PathBuf) -> Self {
        Self {
            data,
            ..Self::default()
        }
    }
    pub fn active(&self) -> Vec<String> {
        self.active
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .keys()
            .cloned()
            .collect()
    }
    pub fn get(&self, uri: &str) -> Option<Arc<Connection>> {
        self.active
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter(|(prefix, _)| prefix_matches(prefix, uri))
            .max_by_key(|(prefix, _)| prefix.len())
            .map(|(_, connection)| connection.clone())
    }
    pub fn register(&self, prefix: &str, connection: Arc<Connection>) {
        if !self.data.as_os_str().is_empty() {
            let _ = connection.tx.send(Work::Recover(self.data.clone()));
        }
        let old = self
            .active
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(
                prefix.trim_end_matches('/').to_ascii_lowercase(),
                connection,
            );
        if let Some(old) = old {
            old.shutdown();
        }
    }
    pub fn disconnect(&self, prefix: &str) {
        let old = self
            .active
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&prefix.trim_end_matches('/').to_ascii_lowercase());
        if let Some(old) = old {
            old.shutdown();
        }
    }
    pub fn shutdown(&self) {
        for worker in self
            .workers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .drain(..)
            .filter_map(|w| w.upgrade())
        {
            worker.shutdown();
        }
        let connections =
            std::mem::take(&mut *self.active.write().unwrap_or_else(|e| e.into_inner()));
        for connection in connections.into_values() {
            connection.shutdown();
        }
    }
    pub fn connect(
        self: &Arc<Self>,
        info: ConnectionInfo,
        secret: Secret,
        passphrase: Secret,
        timeouts: Timeouts,
        done: impl FnOnce(Result<ConnectionInfo, RemoteError>) + Send + 'static,
        failed: FailureCallback,
    ) -> Result<Arc<Connection>, RemoteError> {
        let prefix = info.prefix().map_err(|_| RemoteError::InvalidInput)?;
        let (tx, rx) = mpsc::channel();
        let stop = CancellationToken::default();
        let shared_info = Arc::new(Mutex::new(info.clone()));
        let auth = Arc::new((secret, passphrase));
        let connection = Arc::new(Connection {
            tx,
            stop: stop.clone(),
            info: shared_info.clone(),
            auth: auth.clone(),
            timeouts,
        });
        {
            let mut workers = self.workers.lock().unwrap_or_else(|e| e.into_inner());
            workers.retain(|w| w.strong_count() != 0);
            workers.push(Arc::downgrade(&connection));
        }
        let weak = Arc::downgrade(&connection);
        std::thread::Builder::new()
            .name("oriel-remote-connection".into())
            .spawn(move || {
                let (secret, passphrase) = &*auth;
                let mut session = transport(info.protocol);
                session.set_shutdown(stop.clone());
                let initial = session.connect(&info, secret, passphrase, timeouts, &stop);
                if let Err(e) = initial {
                    done(Err(e));
                    return;
                }
                let mut current = info;
                if let Some(pin) = session.fingerprint() {
                    match current.protocol {
                        Protocol::Ftps => current.trusted_cert_thumbprint = Some(pin),
                        Protocol::Sftp => current.trusted_host_key_fingerprint = Some(pin),
                        _ => {}
                    }
                }
                current.last_connected = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs();
                *shared_info.lock().unwrap_or_else(|e| e.into_inner()) = current.clone();
                if stop.is_cancelled() {
                    done(Err(RemoteError::Cancelled));
                    return;
                }
                if weak.upgrade().is_none() {
                    done(Err(RemoteError::Cancelled));
                    return;
                }
                // The store owner registers only after validating the request is still current.
                done(Ok(current));
                while let Ok(work) = rx.recv() {
                    if stop.is_cancelled() {
                        break;
                    }
                    if let Work::Recover(data) = work {
                        super::pending::recover_remote(&data, &prefix, &mut *session, &stop);
                        continue;
                    }
                    let Work::List {
                        path,
                        cancel,
                        reply,
                    } = work
                    else {
                        break;
                    };
                    if cancel.is_cancelled() {
                        let _ = reply.send(Err(RemoteError::Cancelled));
                        continue;
                    }
                    let info = shared_info
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone();
                    let started = Instant::now();
                    let result = list(
                        &mut *session,
                        &info,
                        secret,
                        passphrase,
                        timeouts,
                        &path,
                        &cancel,
                        started,
                    );
                    if let Err(e) = &result {
                        if *e != RemoteError::Cancelled
                            && !stop.is_cancelled()
                            && !cancel.is_cancelled()
                        {
                            failed(info, e.clone());
                        }
                    }
                    if !stop.is_cancelled() {
                        let _ = reply.send(result);
                    }
                }
                session.cancel();
            })
            .map_err(|_| RemoteError::ConnectionFailed)?;
        Ok(connection)
    }
}
#[allow(clippy::too_many_arguments)]
fn list(
    session: &mut dyn Session,
    info: &ConnectionInfo,
    secret: &Secret,
    passphrase: &Secret,
    timeouts: Timeouts,
    path: &str,
    cancel: &CancellationToken,
    started: Instant,
) -> Result<FolderListing, RemoteError> {
    if cancel.is_cancelled() {
        return Err(RemoteError::Cancelled);
    }
    let trusted = match info.protocol {
        Protocol::Ftps => info.trusted_cert_thumbprint.as_deref(),
        Protocol::Sftp => info.trusted_host_key_fingerprint.as_deref(),
        _ => None,
    };
    let trust_changed = trusted.is_some_and(|pin| {
        session
            .fingerprint()
            .is_none_or(|actual| !pin.eq_ignore_ascii_case(&actual))
    });
    if trust_changed || session.keep_alive(cancel).is_err() {
        session.cancel();
        session.connect(info, secret, passphrase, timeouts, cancel)?;
    }
    let mut entries = session.list(path, cancel)?;
    entries.retain(|e| e.is_dir() || !super::is_part(e.name()));
    if cancel.is_cancelled() {
        return Err(RemoteError::Cancelled);
    }
    Ok(FolderListing {
        entries,
        directory_mtime: 0,
        timings: Timings {
            enumerate: started.elapsed(),
            total: started.elapsed(),
            ..Default::default()
        },
    })
}
impl Provider for Table {
    fn capabilities(&self, location: &VirtualLocation) -> crate::route::Capabilities {
        let connected = self.get(&location.identity()).is_some();
        crate::route::Capabilities {
            rename: connected,
            delete: connected,
            new: connected,
            ..Default::default()
        }
    }
    fn list(
        &self,
        location: &VirtualLocation,
        _: LoadOptions,
        cancel: &CancellationToken,
        _: u64,
    ) -> Result<Option<FolderListing>, FsError> {
        self.get(&location.identity())
            // Table keys fold case, but remote account names can be case sensitive.
            .filter(|connection| connection.info().prefix().as_deref() == Ok(location.uri_prefix()))
            .ok_or_else(|| RemoteError::ConnectionNotFound.fs_error())?
            .list(
                location
                    .remote_path()
                    .ok_or_else(|| RemoteError::InvalidInput.fs_error())?,
                cancel,
            )
            .map_err(|e| e.fs_error())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn handle() -> Arc<Connection> {
        let (tx, _) = mpsc::channel();
        Arc::new(Connection {
            tx,
            stop: CancellationToken::default(),
            info: Arc::new(Mutex::new(ConnectionInfo::default())),
            auth: Arc::new((Secret::default(), Secret::default())),
            timeouts: Timeouts::default(),
        })
    }
    #[test]
    fn longest_prefix_and_replacement_release() {
        let table = Table::default();
        let old = handle();
        let nested = handle();
        table.register("ftp://u@host:21", old.clone());
        table.register("ftp://u@host:21/docs", nested.clone());
        assert!(Arc::ptr_eq(
            &table.get("FTP://U@HOST:21/docs/a").unwrap(),
            &nested
        ));
        assert!(table.get("ftp://u@host:210/a").is_none());
        assert!(!prefix_matches(
            "ftp://u@host:21/docs",
            "ftp://u@host:21/docs2"
        ));
        table.register("FTP://U@HOST:21/", handle());
        assert!(old.stop.is_cancelled());
        let before = Instant::now();
        table.shutdown();
        assert!(before.elapsed() < Duration::from_millis(100));
        assert!(nested.stop.is_cancelled());
        assert!(table.active().is_empty());
    }
    #[test]
    fn listing_does_not_reuse_another_account_differing_only_by_case() {
        let table = Table::default();
        let connection = handle();
        {
            let mut info = connection.info.lock().unwrap();
            info.host = "example".into();
            info.username = "A".into();
        }
        table.register("sftp://A@example:22", connection);
        let location = VirtualLocation::parse("sftp://a@example/path").unwrap();
        let result = table.list(
            &location,
            LoadOptions::default(),
            &CancellationToken::default(),
            0,
        );
        assert_eq!(
            result.err(),
            Some(RemoteError::ConnectionNotFound.fs_error())
        );
    }
    #[test]
    fn missing_connection_is_typed() {
        let loc = VirtualLocation::parse("ftp://u@host/").unwrap();
        let e = Provider::list(
            &Table::default(),
            &loc,
            LoadOptions::default(),
            &CancellationToken::default(),
            1,
        )
        .unwrap_err();
        assert_eq!(e.kind, crate::ErrorKind::ConnectionNotFound);
    }
    #[test]
    fn exit_signals_pending_workers_and_cancel_discards_a_queued_list() {
        let table = Table::default();
        let pending = handle();
        table.workers.lock().unwrap().push(Arc::downgrade(&pending));
        table.shutdown();
        assert!(pending.stop.is_cancelled());
        assert_eq!(
            pending
                .list("/".into(), &CancellationToken::default())
                .unwrap_err(),
            RemoteError::ConnectionNotFound
        );
        let (tx, _receive) = mpsc::channel();
        let handle = Connection {
            tx,
            stop: CancellationToken::default(),
            info: Arc::new(Mutex::new(ConnectionInfo::default())),
            auth: Arc::new((Secret::default(), Secret::default())),
            timeouts: Timeouts::default(),
        };
        let cancel = CancellationToken::default();
        cancel.cancel();
        assert!(handle.list("/".into(), &cancel).unwrap().is_none());
    }
    #[test]
    fn stale_noop_reconnects_with_the_in_memory_secret() {
        struct Stale {
            connects: usize,
            used_secret: bool,
        }
        impl Session for Stale {
            fn connect(
                &mut self,
                _: &ConnectionInfo,
                secret: &Secret,
                _: &Secret,
                _: Timeouts,
                _: &CancellationToken,
            ) -> Result<(), RemoteError> {
                self.connects += 1;
                self.used_secret = secret.expose() == b"synthetic reconnect input";
                Ok(())
            }
            fn keep_alive(&mut self, _: &CancellationToken) -> Result<(), RemoteError> {
                Err(RemoteError::Disconnected)
            }
            fn list(
                &mut self,
                _: &str,
                _: &CancellationToken,
            ) -> Result<Vec<crate::Entry>, RemoteError> {
                Ok(vec![])
            }
            fn fingerprint(&self) -> Option<String> {
                None
            }
            fn cancel(&mut self) {}
        }
        let mut session = Stale {
            connects: 0,
            used_secret: false,
        };
        list(
            &mut session,
            &ConnectionInfo::default(),
            &Secret::new("synthetic reconnect input".into()),
            &Secret::default(),
            Timeouts::default(),
            "/",
            &CancellationToken::default(),
            Instant::now(),
        )
        .unwrap();
        assert_eq!(session.connects, 1);
        assert!(session.used_secret);
    }
    #[test]
    fn retrust_reconnects_even_when_the_old_control_channel_answers_noop() {
        struct Pinned {
            connects: usize,
        }
        impl Session for Pinned {
            fn connect(
                &mut self,
                _: &ConnectionInfo,
                _: &Secret,
                _: &Secret,
                _: Timeouts,
                _: &CancellationToken,
            ) -> Result<(), RemoteError> {
                self.connects += 1;
                Ok(())
            }
            fn keep_alive(&mut self, _: &CancellationToken) -> Result<(), RemoteError> {
                Ok(())
            }
            fn list(
                &mut self,
                _: &str,
                _: &CancellationToken,
            ) -> Result<Vec<crate::Entry>, RemoteError> {
                Ok(vec![])
            }
            fn fingerprint(&self) -> Option<String> {
                Some("AA".repeat(32))
            }
            fn cancel(&mut self) {}
        }
        let mut session = Pinned { connects: 0 };
        let info = ConnectionInfo {
            protocol: Protocol::Ftps,
            trusted_cert_thumbprint: Some("BB".repeat(32)),
            ..Default::default()
        };
        list(
            &mut session,
            &info,
            &Secret::default(),
            &Secret::default(),
            Timeouts::default(),
            "/",
            &CancellationToken::default(),
            Instant::now(),
        )
        .unwrap();
        assert_eq!(session.connects, 1);
    }
}
