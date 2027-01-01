//! M8.5: one blocking transport worker per connection. UI callers only enqueue.
//! No joins, QUIT, TLS shutdown, disk I/O or server waits on handle drop.
mod error;
mod folder_size;
mod ftp;
mod pending;
pub use pending::{is_part, publish_download, Pending, PART_MARKER};
mod secret;
mod service;
mod sftp;
mod store;
mod worker;
use crate::{CancellationToken, Entry};
pub use error::{check_trust, classify, FingerprintKind, RemoteError};
pub use folder_size::folder_size;
use oriel_core::connections::{ConnectionInfo, Protocol};
pub use secret::Secret;
pub use service::{Client, Event, Request, Service};
use std::time::Duration;
pub use store::Store;
pub use worker::{prefix_matches, Connection, Table};

#[derive(Clone, Copy, Debug)]
pub struct Timeouts {
    pub connect: Duration,
    pub data: Duration,
    pub read: Duration,
}
impl Default for Timeouts {
    fn default() -> Self {
        Self {
            connect: Duration::from_secs(10),
            data: Duration::from_secs(10),
            read: Duration::from_secs(15),
        }
    }
}
/// Worker-only transport boundary. Runtime and network state never leave the connection worker.
pub trait Session: Send {
    /// The worker's lifetime flag is separate from an individual listing's cancellation.
    fn set_shutdown(&mut self, _stop: CancellationToken) {}
    fn connect(
        &mut self,
        info: &ConnectionInfo,
        secret: &Secret,
        passphrase: &Secret,
        timeouts: Timeouts,
        cancel: &CancellationToken,
    ) -> Result<(), RemoteError>;
    fn keep_alive(&mut self, cancel: &CancellationToken) -> Result<(), RemoteError>;
    fn list(&mut self, path: &str, cancel: &CancellationToken) -> Result<Vec<Entry>, RemoteError>;
    /// Worker-only file operations. Paths here are decoded provider paths, never Windows paths.
    fn stat(
        &mut self,
        path: &str,
        cancel: &CancellationToken,
    ) -> Result<Option<Entry>, RemoteError> {
        check_path(path, cancel)?;
        if path == "/" {
            return Entry::new(vec![b'/' as u16], 0x10, 0, 0)
                .map(Some)
                .map_err(|_| RemoteError::InvalidInput);
        }
        let (parent, name) = path
            .trim_end_matches('/')
            .rsplit_once('/')
            .ok_or(RemoteError::InvalidInput)?;
        Ok(self
            .list(if parent.is_empty() { "/" } else { parent }, cancel)?
            .into_iter()
            .find(|e| e.name_string() == name))
    }
    fn mkdir(&mut self, _path: &str, _cancel: &CancellationToken) -> Result<(), RemoteError> {
        Err(RemoteError::NotBuiltYet)
    }
    fn rename(
        &mut self,
        _from: &str,
        _to: &str,
        _cancel: &CancellationToken,
    ) -> Result<(), RemoteError> {
        Err(RemoteError::NotBuiltYet)
    }
    fn remove_file(&mut self, _path: &str, _cancel: &CancellationToken) -> Result<(), RemoteError> {
        Err(RemoteError::NotBuiltYet)
    }
    /// Only for a failed upload, after its data stream has closed.
    fn remove_partial(
        &mut self,
        path: &str,
        cancel: &CancellationToken,
    ) -> Result<(), RemoteError> {
        self.remove_file(path, cancel)
    }
    fn remove_dir(&mut self, _path: &str, _cancel: &CancellationToken) -> Result<(), RemoteError> {
        Err(RemoteError::NotBuiltYet)
    }
    fn open_read(&mut self, _path: &str, _cancel: &CancellationToken) -> Result<(), RemoteError> {
        Err(RemoteError::NotBuiltYet)
    }
    /// Caller checks conflicts before this call. SFTP additionally uses exclusive create.
    fn open_write(&mut self, _path: &str, _cancel: &CancellationToken) -> Result<(), RemoteError> {
        Err(RemoteError::NotBuiltYet)
    }
    fn read_chunk(
        &mut self,
        _buffer: &mut [u8],
        _cancel: &CancellationToken,
    ) -> Result<usize, RemoteError> {
        Err(RemoteError::NotBuiltYet)
    }
    fn write_chunk(
        &mut self,
        _buffer: &[u8],
        _cancel: &CancellationToken,
    ) -> Result<(), RemoteError> {
        Err(RemoteError::NotBuiltYet)
    }
    fn finish_file(&mut self, _cancel: &CancellationToken) -> Result<(), RemoteError> {
        Err(RemoteError::NotBuiltYet)
    }
    fn fingerprint(&self) -> Option<String>;
    fn cancel(&mut self);
}
pub(super) fn check_path(path: &str, cancel: &CancellationToken) -> Result<(), RemoteError> {
    if cancel.is_cancelled() {
        return Err(RemoteError::Cancelled);
    }
    if !path.starts_with('/')
        || path.contains('\\')
        || path.chars().any(char::is_control)
        || path.split('/').any(|s| matches!(s, "." | ".."))
    {
        return Err(RemoteError::InvalidInput);
    }
    Ok(())
}
pub fn transport(protocol: Protocol) -> Box<dyn Session> {
    match protocol {
        Protocol::Ftp | Protocol::Ftps => Box::<ftp::FtpSession>::default(),
        Protocol::Sftp => Box::<sftp::SftpSession>::default(),
        _ => Box::new(NotBuilt),
    }
}
struct NotBuilt;
impl Session for NotBuilt {
    fn connect(
        &mut self,
        _: &ConnectionInfo,
        _: &Secret,
        _: &Secret,
        _: Timeouts,
        _: &CancellationToken,
    ) -> Result<(), RemoteError> {
        Err(RemoteError::NotBuiltYet)
    }
    fn keep_alive(&mut self, _: &CancellationToken) -> Result<(), RemoteError> {
        Err(RemoteError::NotBuiltYet)
    }
    fn list(&mut self, _: &str, _: &CancellationToken) -> Result<Vec<Entry>, RemoteError> {
        Err(RemoteError::NotBuiltYet)
    }
    fn fingerprint(&self) -> Option<String> {
        None
    }
    fn cancel(&mut self) {}
}
