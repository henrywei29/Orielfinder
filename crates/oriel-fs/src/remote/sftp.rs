use super::{check_trust, secret::sha256, FingerprintKind, RemoteError, Secret, Session, Timeouts};
use crate::{CancellationToken, Entry};
use oriel_core::{
    connections::{AuthMethod, ConnectionInfo},
    location::VirtualLocation,
};
use russh::{
    client,
    keys::{self, PrivateKeyWithHashAlg, PublicKeyOrCertificate},
};
use russh_sftp::{
    client::{error::Error as SftpError, SftpSession as SftpClient},
    protocol::{OpenFlags, StatusCode},
};
use std::{
    future::{poll_fn, Future},
    path::Path,
    pin::pin,
    sync::{Arc, Mutex},
    task::Poll,
    time::Duration,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::runtime::{Builder, Runtime};

#[derive(Default)]
struct Observation {
    fingerprint: Option<String>,
    error: Option<RemoteError>,
}
struct HostKey {
    trusted: Option<String>,
    seen: Arc<Mutex<Observation>>,
}
impl client::Handler for HostKey {
    type Error = russh::Error;
    async fn check_server_key(
        &mut self,
        key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let actual = key
            .public_key()
            .to_bytes()
            .ok()
            .and_then(|blob| sha256(&blob).ok());
        let mut seen = self.seen.lock().unwrap_or_else(|e| e.into_inner());
        let Some(actual) = actual else {
            seen.error = Some(RemoteError::ConnectionFailed);
            return Ok(false);
        };
        // Pin rekeys to the initial observation too. This callback runs before authentication.
        if let Err(error) = check_trust(
            FingerprintKind::SshHostKey,
            self.trusted.as_deref().or(seen.fingerprint.as_deref()),
            &actual,
        ) {
            seen.error = Some(error);
            return Ok(false);
        }
        seen.fingerprint = Some(actual);
        Ok(true)
    }
}

/// Created by transport() without starting Tokio, russh or ring. Only connect() builds a runtime.
#[derive(Default)]
pub(super) struct SftpSession {
    runtime: Option<Runtime>,
    ssh: Option<client::Handle<HostKey>>,
    sftp: Option<SftpClient>,
    seen: Arc<Mutex<Observation>>,
    stop: CancellationToken,
    timeouts: Timeouts,
    file: Option<russh_sftp::client::fs::File>,
}

/// Drive only this worker's current-thread runtime. No runtime worker threads, no blocking shutdown.
fn run<T>(
    runtime: &Runtime,
    limit: Duration,
    cancel: &CancellationToken,
    stop: &CancellationToken,
    operation: impl Future<Output = Result<T, RemoteError>>,
) -> Result<T, RemoteError> {
    runtime.block_on(async {
        let mut operation = pin!(operation);
        let mut deadline = pin!(tokio::time::sleep(limit));
        let mut tick = pin!(tokio::time::sleep(Duration::from_millis(20)));
        poll_fn(|cx| {
            if cancel.is_cancelled() || stop.is_cancelled() {
                return Poll::Ready(Err(RemoteError::Cancelled));
            }
            if deadline.as_mut().poll(cx).is_ready() {
                return Poll::Ready(Err(RemoteError::Timeout));
            }
            if let Poll::Ready(result) = operation.as_mut().poll(cx) {
                return Poll::Ready(result);
            }
            if tick.as_mut().poll(cx).is_ready() {
                tick.as_mut()
                    .reset(tokio::time::Instant::now() + Duration::from_millis(20));
                // Register the next tick after reset, including when the operation has no wake-up.
                let _ = tick.as_mut().poll(cx);
            }
            Poll::Pending
        })
        .await
    })
}
fn ssh_error(error: russh::Error) -> RemoteError {
    use russh::Error as E;
    match error {
        E::IO(e) if matches!(e.raw_os_error(), Some(11001..=11004)) => RemoteError::Dns,
        E::IO(e) => RemoteError::from_io(&e),
        E::ConnectionTimeout | E::KeepaliveTimeout | E::InactivityTimeout | E::Elapsed(_) => {
            RemoteError::Timeout
        }
        E::NotAuthenticated | E::NoAuthMethod | E::UnsupportedAuthMethod => {
            RemoteError::Authentication
        }
        E::HUP | E::Disconnect | E::SendError => RemoteError::Disconnected,
        E::Keys(e) => key_error(e, false),
        _ => RemoteError::ConnectionFailed,
    }
}
fn sftp_error(error: SftpError) -> RemoteError {
    match error {
        SftpError::Status(status) => match status.status_code {
            StatusCode::PermissionDenied => RemoteError::AccessDenied,
            StatusCode::NoSuchFile => RemoteError::NoSuchFile,
            StatusCode::NoConnection | StatusCode::ConnectionLost => RemoteError::Disconnected,
            _ => RemoteError::ConnectionFailed,
        },
        SftpError::Timeout => RemoteError::Timeout,
        // Do not retain or format raw protocol/server error strings.
        _ => RemoteError::ConnectionFailed,
    }
}
fn key_error(error: keys::Error, encrypted: bool) -> RemoteError {
    use keys::{ssh_key::Error as S, Error as E};
    match error {
        E::IO(e) if e.kind() == std::io::ErrorKind::NotFound => RemoteError::KeyNotFound,
        E::IO(e) => RemoteError::from_io(&e),
        E::UnsupportedKeyType { .. }
        | E::UnknownAlgorithm(_)
        | E::SshKey(S::AlgorithmUnknown | S::AlgorithmUnsupported { .. }) => {
            RemoteError::KeyUnsupported
        }
        E::KeyIsEncrypted | E::SshKey(S::Encrypted) => RemoteError::KeyPassphrase,
        _ if encrypted => RemoteError::KeyPassphrase,
        _ => RemoteError::KeyInvalid,
    }
}
fn load_key(info: &ConnectionInfo, passphrase: &Secret) -> Result<keys::PrivateKey, RemoteError> {
    let path = info
        .ssh_key_path
        .as_deref()
        .filter(|p| !p.is_empty())
        .ok_or(RemoteError::KeyNotSpecified)?;
    let path = Path::new(path);
    if VirtualLocation::from_path(path).is_some() {
        return Err(RemoteError::InvalidInput);
    }
    // Unlike load_secret_key's temporary String, our input buffer is wiped on every return path.
    let bytes = Secret::from_bytes(std::fs::read(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            RemoteError::KeyNotFound
        } else {
            RemoteError::from_io(&e)
        }
    })?);
    let text = bytes.text().map_err(|_| RemoteError::KeyInvalid)?;
    if text.contains("Proc-Type: 4,ENCRYPTED") {
        if let Some(hex) = text
            .lines()
            .find_map(|line| line.strip_prefix("DEK-Info: AES-256-CBC,"))
        {
            return decode_aes256_pem(text, hex, passphrase);
        }
        if !text.contains("DEK-Info: AES-128-CBC,") {
            return Err(RemoteError::KeyUnsupported);
        }
    }
    let encrypted_pem = text.contains("-----BEGIN ENCRYPTED PRIVATE KEY-----")
        || text.contains("Proc-Type: 4,ENCRYPTED")
        || text
            .lines()
            .any(|line| line.starts_with("Encryption: ") && line != "Encryption: none");
    match keys::decode_secret_key(text, None) {
        Ok(key) => Ok(key), // Ignore an optional passphrase for an unencrypted key.
        Err(error) => {
            let error = key_error(error, encrypted_pem);
            if error != RemoteError::KeyPassphrase || passphrase.is_empty() {
                return Err(error);
            }
            keys::decode_secret_key(text, Some(passphrase.text()?)).map_err(|e| key_error(e, true))
        }
    }
}
fn decode_aes256_pem(
    text: &str,
    hex: &str,
    passphrase: &Secret,
) -> Result<keys::PrivateKey, RemoteError> {
    use keys::ssh_encoding::base64::{Base64, Encoding};
    if !text.starts_with("-----BEGIN RSA PRIVATE KEY-----") || hex.len() != 32 || !hex.is_ascii() {
        return Err(RemoteError::KeyInvalid);
    }
    let mut iv = [0; 16];
    for (i, byte) in iv.iter_mut().enumerate() {
        *byte =
            u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).map_err(|_| RemoteError::KeyInvalid)?;
    }
    let body = Secret::new(
        text.lines()
            .skip_while(|line| !line.is_empty())
            .skip(1)
            .take_while(|line| !line.starts_with("-----END "))
            .collect::<String>(),
    );
    let ciphertext =
        Secret::from_bytes(Base64::decode_vec(body.text()?).map_err(|_| RemoteError::KeyInvalid)?);
    let plaintext = super::secret::decrypt_pem_aes256(passphrase, iv, ciphertext.expose())?;
    let encoded = Secret::new(Base64::encode_string(plaintext.expose()));
    let pem = Secret::new(format!(
        "-----BEGIN RSA PRIVATE KEY-----\n{}\n-----END RSA PRIVATE KEY-----\n",
        encoded.text()?
    ));
    keys::decode_secret_key(pem.text()?, None).map_err(|e| key_error(e, true))
}
impl Session for SftpSession {
    fn set_shutdown(&mut self, stop: CancellationToken) {
        self.stop = stop;
    }
    fn connect(
        &mut self,
        info: &ConnectionInfo,
        secret: &Secret,
        passphrase: &Secret,
        timeouts: Timeouts,
        cancel: &CancellationToken,
    ) -> Result<(), RemoteError> {
        info.validate().map_err(|_| RemoteError::InvalidInput)?;
        if cancel.is_cancelled() || self.stop.is_cancelled() {
            return Err(RemoteError::Cancelled);
        }
        self.cancel();
        self.seen = Arc::default();
        let started = std::time::Instant::now();
        let key = if info.auth_method == AuthMethod::SshKey {
            Some(load_key(info, passphrase)?)
        } else {
            None
        };
        let runtime = Builder::new_current_thread()
            .enable_io()
            .enable_time()
            .build()
            .map_err(|_| RemoteError::ConnectionFailed)?;
        let handler = HostKey {
            trusted: info.trusted_host_key_fingerprint.clone(),
            seen: self.seen.clone(),
        };
        let config = Arc::new(client::Config {
            nodelay: true,
            ..Default::default()
        });
        let result = run(
            &runtime,
            timeouts.connect.saturating_sub(started.elapsed()),
            cancel,
            &self.stop,
            async {
                let mut ssh = client::connect(
                    config,
                    (info.host.trim_matches(['[', ']']), info.port),
                    handler,
                )
                .await
                .map_err(ssh_error)?;
                let auth = if let Some(key) = key {
                    let hash = ssh
                        .best_supported_rsa_hash()
                        .await
                        .map_err(ssh_error)?
                        .flatten();
                    ssh.authenticate_publickey(
                        &info.username,
                        PrivateKeyWithHashAlg::new(Arc::new(key), hash),
                    )
                    .await
                    .map_err(|e| match ssh_error(e) {
                        RemoteError::Authentication => RemoteError::KeyAuthentication,
                        error => error,
                    })?
                } else {
                    ssh.authenticate_password(&info.username, secret.text()?)
                        .await
                        .map_err(ssh_error)?
                };
                if !auth.success() {
                    return Err(if info.auth_method == AuthMethod::SshKey {
                        RemoteError::KeyAuthentication
                    } else {
                        RemoteError::Authentication
                    });
                }
                let channel = ssh.channel_open_session().await.map_err(ssh_error)?;
                channel
                    .request_subsystem(true, "sftp")
                    .await
                    .map_err(ssh_error)?;
                let sftp = SftpClient::new(channel.into_stream())
                    .await
                    .map_err(sftp_error)?;
                sftp.set_timeout(timeouts.read.as_secs().max(1));
                Ok((ssh, sftp))
            },
        );
        self.runtime = Some(runtime);
        match result {
            Ok((ssh, sftp)) => {
                self.ssh = Some(ssh);
                self.sftp = Some(sftp);
                self.timeouts = timeouts;
                Ok(())
            }
            Err(error) => {
                let error = self
                    .seen
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .error
                    .clone()
                    .unwrap_or(error);
                self.cancel();
                Err(error)
            }
        }
    }
    fn keep_alive(&mut self, cancel: &CancellationToken) -> Result<(), RemoteError> {
        let ssh = self
            .ssh
            .as_ref()
            .filter(|s| !s.is_closed())
            .ok_or(RemoteError::Disconnected)?;
        let runtime = self.runtime.as_ref().ok_or(RemoteError::Disconnected)?;
        run(runtime, self.timeouts.read, cancel, &self.stop, async {
            ssh.send_ping().await.map_err(ssh_error)?;
            if ssh.is_closed() {
                Err(RemoteError::Disconnected)
            } else {
                Ok(())
            }
        })
    }
    fn list(&mut self, path: &str, cancel: &CancellationToken) -> Result<Vec<Entry>, RemoteError> {
        if path.chars().any(char::is_control) {
            return Err(RemoteError::InvalidInput);
        }
        let sftp = self.sftp.as_ref().ok_or(RemoteError::Disconnected)?;
        let runtime = self.runtime.as_ref().ok_or(RemoteError::Disconnected)?;
        let result = run(runtime, self.timeouts.read, cancel, &self.stop, async {
            let files = sftp.read_dir(path).await.map_err(sftp_error)?;
            let mut entries = Vec::new();
            for file in files {
                if cancel.is_cancelled() || self.stop.is_cancelled() {
                    return Err(RemoteError::Cancelled);
                }
                let name = file.file_name();
                if matches!(name.as_str(), "." | "..")
                    || name.contains(['/', '\\'])
                    || name.chars().any(char::is_control)
                {
                    continue;
                }
                let mut metadata = file.metadata();
                let symlink = metadata.file_type().is_symlink();
                if symlink {
                    // One STAT follows the link; dangling/inaccessible/special targets are skipped.
                    let Ok(target) = sftp.metadata(file.path()).await else {
                        continue;
                    };
                    metadata = target;
                }
                let kind = metadata.file_type();
                if !kind.is_file() && !kind.is_dir() {
                    continue;
                }
                let modified = metadata.mtime.map_or(0, |seconds| {
                    u64::from(seconds) * 10_000_000 + 116_444_736_000_000_000
                });
                entries.push(
                    Entry::new(
                        name.encode_utf16().collect(),
                        (if kind.is_dir() { 0x10 } else { 0x80 }) | if symlink { 0x400 } else { 0 },
                        metadata.len(),
                        modified,
                    )
                    .map_err(|_| RemoteError::ConnectionFailed)?,
                );
            }
            Ok(entries)
        });
        if matches!(
            result,
            Err(RemoteError::Cancelled | RemoteError::Timeout | RemoteError::Disconnected)
        ) {
            self.cancel();
        }
        result
    }
    fn stat(
        &mut self,
        path: &str,
        cancel: &CancellationToken,
    ) -> Result<Option<Entry>, RemoteError> {
        super::check_path(path, cancel)?;
        let sftp = self.sftp.as_ref().ok_or(RemoteError::Disconnected)?;
        run(
            self.runtime.as_ref().ok_or(RemoteError::Disconnected)?,
            self.timeouts.read,
            cancel,
            &self.stop,
            async {
                let m = match sftp.symlink_metadata(path).await {
                    Ok(m) => m,
                    Err(SftpError::Status(s)) if s.status_code == StatusCode::NoSuchFile => {
                        return Ok(None)
                    }
                    Err(e) => return Err(sftp_error(e)),
                };
                if !m.file_type().is_file() && !m.file_type().is_dir() {
                    return Err(RemoteError::InvalidInput);
                }
                Entry::new(
                    path.rsplit('/')
                        .next()
                        .unwrap_or("/")
                        .encode_utf16()
                        .collect(),
                    if m.is_dir() { 0x10 } else { 0x80 },
                    m.len(),
                    m.mtime
                        .map_or(0, |t| u64::from(t) * 10_000_000 + 116_444_736_000_000_000),
                )
                .map(Some)
                .map_err(|_| RemoteError::InvalidInput)
            },
        )
    }
    fn mkdir(&mut self, path: &str, cancel: &CancellationToken) -> Result<(), RemoteError> {
        super::check_path(path, cancel)?;
        let sftp = self.sftp.as_ref().ok_or(RemoteError::Disconnected)?;
        run(
            self.runtime.as_ref().ok_or(RemoteError::Disconnected)?,
            self.timeouts.read,
            cancel,
            &self.stop,
            async { sftp.create_dir(path).await.map_err(sftp_error) },
        )
    }
    fn rename(
        &mut self,
        from: &str,
        to: &str,
        cancel: &CancellationToken,
    ) -> Result<(), RemoteError> {
        super::check_path(from, cancel)?;
        super::check_path(to, cancel)?;
        let sftp = self.sftp.as_ref().ok_or(RemoteError::Disconnected)?;
        run(
            self.runtime.as_ref().ok_or(RemoteError::Disconnected)?,
            self.timeouts.read,
            cancel,
            &self.stop,
            async { sftp.rename(from, to).await.map_err(sftp_error) },
        )
    }
    fn remove_file(&mut self, path: &str, cancel: &CancellationToken) -> Result<(), RemoteError> {
        super::check_path(path, cancel)?;
        let sftp = self.sftp.as_ref().ok_or(RemoteError::Disconnected)?;
        run(
            self.runtime.as_ref().ok_or(RemoteError::Disconnected)?,
            self.timeouts.read,
            cancel,
            &self.stop,
            async { sftp.remove_file(path).await.map_err(sftp_error) },
        )
    }
    fn remove_dir(&mut self, path: &str, cancel: &CancellationToken) -> Result<(), RemoteError> {
        super::check_path(path, cancel)?;
        let sftp = self.sftp.as_ref().ok_or(RemoteError::Disconnected)?;
        run(
            self.runtime.as_ref().ok_or(RemoteError::Disconnected)?,
            self.timeouts.read,
            cancel,
            &self.stop,
            async { sftp.remove_dir(path).await.map_err(sftp_error) },
        )
    }
    fn open_read(&mut self, path: &str, cancel: &CancellationToken) -> Result<(), RemoteError> {
        super::check_path(path, cancel)?;
        let sftp = self.sftp.as_ref().ok_or(RemoteError::Disconnected)?;
        self.file = Some(run(
            self.runtime.as_ref().ok_or(RemoteError::Disconnected)?,
            self.timeouts.read,
            cancel,
            &self.stop,
            async { sftp.open(path).await.map_err(sftp_error) },
        )?);
        Ok(())
    }
    fn open_write(&mut self, path: &str, cancel: &CancellationToken) -> Result<(), RemoteError> {
        super::check_path(path, cancel)?;
        let sftp = self.sftp.as_ref().ok_or(RemoteError::Disconnected)?;
        self.file = Some(run(
            self.runtime.as_ref().ok_or(RemoteError::Disconnected)?,
            self.timeouts.read,
            cancel,
            &self.stop,
            async {
                sftp.open_with_flags(
                    path,
                    OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::EXCLUDE,
                )
                .await
                .map_err(sftp_error)
            },
        )?);
        Ok(())
    }
    fn read_chunk(
        &mut self,
        buffer: &mut [u8],
        cancel: &CancellationToken,
    ) -> Result<usize, RemoteError> {
        let file = self.file.as_mut().ok_or(RemoteError::Disconnected)?;
        run(
            self.runtime.as_ref().ok_or(RemoteError::Disconnected)?,
            self.timeouts.read,
            cancel,
            &self.stop,
            async {
                file.read(buffer)
                    .await
                    .map_err(|e| RemoteError::from_io(&e))
            },
        )
    }
    fn write_chunk(
        &mut self,
        buffer: &[u8],
        cancel: &CancellationToken,
    ) -> Result<(), RemoteError> {
        let file = self.file.as_mut().ok_or(RemoteError::Disconnected)?;
        run(
            self.runtime.as_ref().ok_or(RemoteError::Disconnected)?,
            self.timeouts.read,
            cancel,
            &self.stop,
            async {
                file.write_all(buffer)
                    .await
                    .map_err(|e| RemoteError::from_io(&e))
            },
        )
    }
    fn finish_file(&mut self, cancel: &CancellationToken) -> Result<(), RemoteError> {
        let file = self.file.take().ok_or(RemoteError::Disconnected)?;
        run(
            self.runtime.as_ref().ok_or(RemoteError::Disconnected)?,
            self.timeouts.read,
            cancel,
            &self.stop,
            async { file.close().await.map_err(|e| RemoteError::from_io(&e)) },
        )
    }
    fn fingerprint(&self) -> Option<String> {
        self.seen
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .fingerprint
            .clone()
    }
    fn cancel(&mut self) {
        self.file = None;
        self.sftp = None;
        self.ssh = None;
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}
impl Drop for SftpSession {
    fn drop(&mut self) {
        self.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn runtime_is_lazy_and_cancelled_connect_does_not_create_one() {
        let mut session = SftpSession::default();
        assert!(session.runtime.is_none());
        let cancel = CancellationToken::default();
        cancel.cancel();
        let info = ConnectionInfo {
            host: "localhost".into(),
            ..Default::default()
        };
        assert_eq!(
            session.connect(
                &info,
                &Secret::default(),
                &Secret::default(),
                Timeouts::default(),
                &cancel
            ),
            Err(RemoteError::Cancelled)
        );
        assert!(session.runtime.is_none());
    }
    #[test]
    fn missing_key_arguments_and_virtual_key_paths_are_classified() {
        let mut info = ConnectionInfo {
            host: "localhost".into(),
            auth_method: AuthMethod::SshKey,
            ..Default::default()
        };
        let error = |info: &ConnectionInfo| load_key(info, &Secret::default()).err();
        assert_eq!(error(&info), Some(RemoteError::KeyNotSpecified));
        info.ssh_key_path = Some("sftp://localhost:22/key".into());
        assert_eq!(error(&info), Some(RemoteError::InvalidInput));
        info.ssh_key_path = Some(format!(
            "{}/missing-ssh-key-{}",
            env!("CARGO_MANIFEST_DIR"),
            std::process::id()
        ));
        assert_eq!(error(&info), Some(RemoteError::KeyNotFound));
    }
    #[test]
    fn typed_errors_discard_untrusted_server_text() {
        for (code, expected) in [
            (StatusCode::PermissionDenied, RemoteError::AccessDenied),
            (StatusCode::NoSuchFile, RemoteError::NoSuchFile),
            (StatusCode::ConnectionLost, RemoteError::Disconnected),
        ] {
            let error = SftpError::Status(russh_sftp::protocol::Status {
                id: 1,
                status_code: code,
                error_message: "untrusted server response".into(),
                language_tag: String::new(),
            });
            assert_eq!(sftp_error(error), expected);
        }
        assert_eq!(
            key_error(keys::Error::KeyIsEncrypted, false),
            RemoteError::KeyPassphrase
        );
        assert_eq!(
            key_error(keys::Error::CouldNotReadKey, false),
            RemoteError::KeyInvalid
        );
        assert_eq!(
            key_error(keys::Error::CouldNotReadKey, true),
            RemoteError::KeyPassphrase
        );
        assert_eq!(
            key_error(
                keys::Error::UnsupportedKeyType {
                    key_type_string: String::new(),
                    key_type_raw: vec![]
                },
                false
            ),
            RemoteError::KeyUnsupported
        );
    }
    #[test]
    fn pending_network_wait_observes_request_and_worker_shutdown() {
        for worker_shutdown in [false, true] {
            let request = CancellationToken::default();
            let stop = CancellationToken::default();
            let signal = if worker_shutdown {
                stop.clone()
            } else {
                request.clone()
            };
            let (ready, receive_ready) = std::sync::mpsc::channel();
            let (done, receive_done) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let runtime = Builder::new_current_thread().enable_time().build().unwrap();
                let result = run(&runtime, Duration::from_secs(30), &request, &stop, async {
                    ready.send(()).unwrap();
                    std::future::pending::<Result<(), RemoteError>>().await
                });
                runtime.shutdown_background();
                done.send(result).unwrap();
            });
            receive_ready.recv_timeout(Duration::from_secs(2)).unwrap();
            signal.cancel();
            assert_eq!(
                receive_done.recv_timeout(Duration::from_secs(2)).unwrap(),
                Err(RemoteError::Cancelled)
            );
        }
    }
}
