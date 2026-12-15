use super::{check_trust, secret::sha256, FingerprintKind, RemoteError, Secret, Session, Timeouts};
use crate::{CancellationToken, Entry};
use oriel_core::connections::{ConnectionInfo, FtpsMode, Protocol};
use std::{
    fmt,
    io::{Read, Write},
    net::{Shutdown, TcpStream, ToSocketAddrs},
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use suppaftp::{native_tls, types::FileType, DataStream, FtpError, ImplFtpStream, Status};
mod diagnostic;
use diagnostic::{ControlTrace, Diagnostic};

#[derive(Default)]
struct Observation {
    fingerprint: Option<String>,
    error: Option<RemoteError>,
}
struct TofuConnector {
    connector: native_tls::TlsConnector,
    trusted: Option<String>,
    seen: Arc<Mutex<Observation>>,
    diagnostic: Option<Arc<Diagnostic>>,
}
impl fmt::Debug for TofuConnector {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("TofuConnector")
    }
}
struct TlsSocket {
    stream: native_tls::TlsStream<TcpStream>,
    diagnostic: Option<Arc<Diagnostic>>,
    control: Option<ControlTrace>,
    data: bool,
    closed: bool,
    aborting: bool,
}
impl TlsSocket {
    fn close_data(&mut self, abort: bool) -> std::io::Result<()> {
        if !self.data || self.closed {
            return Ok(());
        }
        self.closed = true;
        // Worker only. Nonblocking retries impose one total 200 ms close budget;
        // cancellation makes just one best-effort attempt, with no peer wait.
        let deadline = Instant::now()
            + if abort {
                Duration::ZERO
            } else {
                Duration::from_millis(200)
            };
        let result = (|| {
            self.stream.get_ref().set_nonblocking(true)?;
            if let Some(diagnostic) = &self.diagnostic {
                diagnostic.event("data_flush_start");
            }
            let flush = close_step(deadline, || self.stream.flush());
            if let Some(diagnostic) = &self.diagnostic {
                match &flush {
                    Ok(()) => diagnostic.event("data_flush_done"),
                    Err(error) => diagnostic.io_error("data_flush_error", error),
                }
                diagnostic.event("data_tls_shutdown_start");
            }
            // Drop on SChannel does not send close_notify. Always attempt it,
            // even when flushing failed, before shutting down the TCP socket.
            let tls = close_step(deadline, || self.stream.shutdown());
            if let Some(diagnostic) = &self.diagnostic {
                match &tls {
                    Ok(()) => diagnostic.event("data_tls_shutdown_done"),
                    Err(error) => diagnostic.io_error("data_tls_shutdown_error", error),
                }
            }
            flush.and(tls)
        })();
        let tcp = self.stream.get_ref().shutdown(if abort || result.is_err() {
            Shutdown::Both
        } else {
            Shutdown::Write
        });
        if let Some(diagnostic) = &self.diagnostic {
            match &tcp {
                Ok(()) => diagnostic.event("data_tcp_shutdown_done"),
                Err(error) => diagnostic.io_error("data_tcp_shutdown_error", error),
            }
        }
        // suppaftp's upload finalizer drains its raw socket clone before 226.
        let blocking = self.stream.get_ref().set_nonblocking(false);
        result.and(tcp).and(blocking)
    }
}
fn close_step(
    deadline: Instant,
    mut action: impl FnMut() -> std::io::Result<()>,
) -> std::io::Result<()> {
    loop {
        match action() {
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted
                ) =>
            {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "data TLS close timed out",
                    ));
                }
                std::thread::sleep(remaining.min(Duration::from_millis(5)));
            }
            result => return result,
        }
    }
}
impl fmt::Debug for TlsSocket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("TlsSocket")
    }
}
impl suppaftp::TlsStream for TlsSocket {
    type InnerStream = Self;
    fn tcp_stream(mut self) -> suppaftp::FtpResult<TcpStream> {
        let socket = self
            .stream
            .get_ref()
            .try_clone()
            .map_err(FtpError::ConnectionError)?;
        self.closed = true; // Ownership passes to the returned raw stream.
        Ok(socket)
    }
    fn get_ref(&self) -> &TcpStream {
        self.stream.get_ref()
    }
    fn mut_ref(&mut self) -> &mut Self::InnerStream {
        self
    }
}
impl Read for TlsSocket {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let result = self.stream.read(buffer);
        if let Some(diagnostic) = &self.diagnostic {
            match &result {
                Ok(n) => match &mut self.control {
                    Some(control) => control.read(&buffer[..*n], |event| diagnostic.control(event)),
                    None => diagnostic.count("data_bytes_read", *n),
                },
                Err(error) => diagnostic.io_error(
                    if self.control.is_some() {
                        "control_read_error"
                    } else {
                        "data_read_error"
                    },
                    error,
                ),
            }
        }
        result
    }
}
impl Write for TlsSocket {
    fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
        let result = self.stream.write(buffer);
        if let Some(diagnostic) = &self.diagnostic {
            match &result {
                Ok(n) => match &mut self.control {
                    Some(control) => {
                        control.write(&buffer[..*n], |event| diagnostic.control(event))
                    }
                    None => diagnostic.count("data_bytes_written", *n),
                },
                Err(error) => diagnostic.io_error(
                    if self.control.is_some() {
                        "control_write_error"
                    } else {
                        "data_write_error"
                    },
                    error,
                ),
            }
        }
        result
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.stream.flush()
    }
}
impl Drop for TlsSocket {
    fn drop(&mut self) {
        // LIST and other library-owned data streams also need a clean close.
        let _ = self.close_data(self.aborting);
        if let Some(diagnostic) = &self.diagnostic {
            diagnostic.event(if self.control.is_some() {
                "control_tls_stream_drop"
            } else {
                "data_tls_stream_drop"
            });
        }
    }
}
impl suppaftp::TlsConnector for TofuConnector {
    type Stream = TlsSocket;
    fn connect(&self, domain: &str, socket: TcpStream) -> suppaftp::FtpResult<TlsSocket> {
        let control = self
            .seen
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .fingerprint
            .is_none();
        if let Some(diagnostic) = &self.diagnostic {
            diagnostic.event(if control {
                "control_tls_handshake_start"
            } else {
                "data_tls_handshake_start"
            });
        }
        let stream = self.connector.connect(domain, socket).map_err(|_| {
            if let Some(diagnostic) = &self.diagnostic {
                diagnostic.event(if control {
                    "control_tls_handshake_error"
                } else {
                    "data_tls_handshake_error"
                });
            }
            FtpError::SecureError("TLS handshake failed".into())
        })?;
        if let Some(diagnostic) = &self.diagnostic {
            diagnostic.event(if control {
                "control_tls_handshake_done"
            } else {
                "data_tls_handshake_done"
            });
        }
        let stream = TlsSocket {
            stream,
            diagnostic: self.diagnostic.clone(),
            control: (control && self.diagnostic.is_some()).then(ControlTrace::default),
            data: !control,
            closed: false,
            aborting: false,
        };
        let cert = stream
            .stream
            .peer_certificate()
            .ok()
            .flatten()
            .and_then(|c| c.to_der().ok())
            .ok_or_else(|| FtpError::SecureError("TLS certificate missing".into()))?;
        let actual =
            sha256(&cert).map_err(|_| FtpError::SecureError("TLS fingerprint failed".into()))?;
        let mut seen = self.seen.lock().unwrap_or_else(|e| e.into_inner());
        // The first observed certificate is the control connection; pin every data connection to it too.
        if let Err(e) = check_trust(
            FingerprintKind::TlsCertificate,
            self.trusted.as_deref().or(seen.fingerprint.as_deref()),
            &actual,
        ) {
            seen.error = Some(e);
            return Err(FtpError::SecureError("TLS fingerprint changed".into()));
        }
        seen.fingerprint = Some(actual);
        Ok(stream)
    }
}
#[derive(Default)]
pub(super) struct FtpSession {
    stream: Option<ImplFtpStream<TlsSocket>>,
    socket: Option<TcpStream>,
    seen: Arc<Mutex<Observation>>,
    file: Option<suppaftp::TransferStream<TlsSocket>>,
    stop: CancellationToken,
    diagnostic: Option<Arc<Diagnostic>>,
}
impl FtpSession {
    fn check(&self, path: &str, cancel: &CancellationToken) -> Result<(), RemoteError> {
        if self.stop.is_cancelled() {
            return Err(RemoteError::Cancelled);
        }
        super::check_path(path, cancel)
    }
    fn error(&self, error: FtpError) -> RemoteError {
        if let Some(diagnostic) = &self.diagnostic {
            match &error {
                FtpError::ConnectionError(error) => {
                    diagnostic.io_error("ftp_operation_error", error)
                }
                FtpError::UnexpectedResponse(response) => {
                    diagnostic.reply_code("ftp_unexpected_reply", response.status.code())
                }
                FtpError::SecureError(_) => diagnostic.event("ftp_tls_error"),
                _ => diagnostic.event("ftp_operation_error"),
            }
        }
        if let Some(error) = self
            .seen
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .error
            .clone()
        {
            return error;
        }
        match error {
            FtpError::ConnectionError(e) => RemoteError::from_io(&e),
            FtpError::UnexpectedResponse(r) => {
                super::classify(&String::from_utf8_lossy(&r.body), Some(r.status.code()))
            }
            FtpError::SecureError(_) => RemoteError::Tls,
            _ => RemoteError::ConnectionFailed,
        }
    }
}
impl Session for FtpSession {
    fn set_shutdown(&mut self, stop: CancellationToken) {
        self.stop = stop;
    }
    fn connect(
        &mut self,
        info: &ConnectionInfo,
        secret: &Secret,
        _passphrase: &Secret,
        timeouts: Timeouts,
        cancel: &CancellationToken,
    ) -> Result<(), RemoteError> {
        info.validate().map_err(|_| RemoteError::InvalidInput)?;
        if cancel.is_cancelled() {
            return Err(RemoteError::Cancelled);
        }
        self.cancel();
        self.diagnostic = (info.protocol == Protocol::Ftps)
            .then(|| Diagnostic::enabled(info.ftps_mode))
            .flatten();
        if let Some(diagnostic) = &self.diagnostic {
            diagnostic.event("control_tcp_connect_start");
        }
        self.seen = Arc::default();
        let host = info.host.trim_matches(['[', ']']);
        let addresses = (host, info.port)
            .to_socket_addrs()
            .map_err(|_| RemoteError::Dns)?;
        let started = std::time::Instant::now();
        let mut last = RemoteError::Dns;
        let mut socket = None;
        for address in addresses {
            if cancel.is_cancelled() {
                return Err(RemoteError::Cancelled);
            }
            let remaining = timeouts.connect.saturating_sub(started.elapsed());
            if remaining.is_zero() {
                return Err(RemoteError::Timeout);
            }
            match TcpStream::connect_timeout(&address, remaining) {
                Ok(s) => {
                    socket = Some(s);
                    break;
                }
                Err(e) => last = RemoteError::from_io(&e),
            }
        }
        let socket = socket.ok_or(last)?;
        if let Some(diagnostic) = &self.diagnostic {
            diagnostic.event("control_tcp_connected");
        }
        socket
            .set_read_timeout(Some(timeouts.read.min(timeouts.connect)))
            .map_err(|e| RemoteError::from_io(&e))?;
        socket
            .set_write_timeout(Some(timeouts.read.min(timeouts.connect)))
            .map_err(|e| RemoteError::from_io(&e))?;
        let peer = socket.peer_addr().map_err(|e| RemoteError::from_io(&e))?;
        self.socket = Some(socket.try_clone().map_err(|e| RemoteError::from_io(&e))?);
        let stream = if info.protocol == Protocol::Ftps {
            // SChannel chain/hostname verification is replaced solely by the SHA-256 pin above, before USER/PASS.
            let connector = native_tls::TlsConnector::builder()
                .danger_accept_invalid_certs(true)
                .danger_accept_invalid_hostnames(true)
                .build()
                .map_err(|_| RemoteError::Tls)?;
            let connector = TofuConnector {
                connector,
                trusted: info.trusted_cert_thumbprint.clone(),
                seen: self.seen.clone(),
                diagnostic: self.diagnostic.clone(),
            };
            if info.ftps_mode == FtpsMode::Implicit {
                ImplFtpStream::connect_secure_implicit_with_stream(socket, connector, host)
            } else {
                ImplFtpStream::connect_with_stream(socket)
                    .and_then(|s| s.into_secure(connector, host))
            }
        } else {
            ImplFtpStream::connect_with_stream(socket)
        };
        let mut stream = stream.map_err(|e| self.error(e))?;
        if cancel.is_cancelled() {
            return Err(RemoteError::Cancelled);
        }
        stream
            .login(info.username.as_str(), secret.text()?)
            .map_err(|e| self.error(e))?;
        if let Some(diagnostic) = &self.diagnostic {
            diagnostic.event("control_authenticated");
        }
        if info.protocol == Protocol::Ftps && info.ftps_mode == FtpsMode::Implicit {
            stream
                .custom_command("PBSZ 0", &[Status::CommandOk])
                .map_err(|e| self.error(e))?;
            stream
                .custom_command("PROT P", &[Status::CommandOk])
                .map_err(|e| self.error(e))?;
        }
        stream
            .transfer_type(FileType::Binary)
            .map_err(|e| self.error(e))?;
        stream
            .get_ref()
            .set_read_timeout(Some(timeouts.read))
            .map_err(|e| RemoteError::from_io(&e))?;
        stream
            .get_ref()
            .set_write_timeout(Some(timeouts.read))
            .map_err(|e| RemoteError::from_io(&e))?;
        let diagnostic = self.diagnostic.clone();
        let stream = stream.passive_stream_builder(move |mut addr| {
            addr.set_ip(peer.ip());
            if let Some(diagnostic) = &diagnostic {
                diagnostic.event("data_tcp_connect_start");
            }
            let socket = TcpStream::connect_timeout(&addr, timeouts.data).map_err(|error| {
                if let Some(diagnostic) = &diagnostic {
                    diagnostic.io_error("data_tcp_connect_error", &error);
                }
                FtpError::ConnectionError(error)
            })?;
            if let Some(diagnostic) = &diagnostic {
                diagnostic.event("data_tcp_connected");
            }
            socket
                .set_read_timeout(Some(timeouts.read))
                .map_err(FtpError::ConnectionError)?;
            socket
                .set_write_timeout(Some(timeouts.read))
                .map_err(FtpError::ConnectionError)?;
            Ok(socket)
        });
        self.stream = Some(stream);
        if cancel.is_cancelled() {
            self.cancel();
            return Err(RemoteError::Cancelled);
        }
        Ok(())
    }
    fn keep_alive(&mut self, cancel: &CancellationToken) -> Result<(), RemoteError> {
        if cancel.is_cancelled() {
            return Err(RemoteError::Cancelled);
        }
        self.stream
            .as_mut()
            .ok_or(RemoteError::Disconnected)?
            .noop()
            .map_err(|e| self.error(e))
    }
    fn fingerprint(&self) -> Option<String> {
        self.seen
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .fingerprint
            .clone()
    }
    fn list(&mut self, path: &str, cancel: &CancellationToken) -> Result<Vec<Entry>, RemoteError> {
        self.check(path, cancel)?;
        let lines = self
            .stream
            .as_mut()
            .ok_or(RemoteError::Disconnected)?
            .list(Some(path))
            .map_err(|e| self.error(e))?;
        let mut entries = Vec::with_capacity(lines.len());
        for line in lines {
            if cancel.is_cancelled() {
                self.cancel();
                return Err(RemoteError::Cancelled);
            }
            let Ok(file) = line.parse::<suppaftp::list::File>() else {
                continue;
            };
            let name = file.name();
            if matches!(name, "." | "..")
                || name.contains(['/', '\\'])
                || name.chars().any(char::is_control)
                || (!file.is_file() && !file.is_directory())
            {
                continue;
            }
            let full = format!("{}/{name}", path.trim_end_matches('/'));
            let mut size = file.size() as u64;
            let mut modified = file.modified();
            if size == 0 && file.is_file() {
                if let Ok(response) = self
                    .stream
                    .as_mut()
                    .ok_or(RemoteError::Disconnected)?
                    .custom_command(format!("SIZE {full}"), &[Status::File])
                {
                    size = response
                        .body
                        .split(|b| b.is_ascii_whitespace())
                        .filter(|s| !s.is_empty())
                        .nth(1)
                        .and_then(|s| std::str::from_utf8(s).ok()?.parse::<u64>().ok())
                        .unwrap_or(0);
                }
            }
            if modified
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs()
                < 315_532_800
            {
                if let Ok(response) = self
                    .stream
                    .as_mut()
                    .ok_or(RemoteError::Disconnected)?
                    .custom_command(format!("MDTM {full}"), &[Status::File])
                {
                    if let Some(time) = parse_mdtm(&response.body) {
                        modified = time;
                    }
                }
            }
            let ticks = modified
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
                / 100
                + 116_444_736_000_000_000;
            let entry = Entry::new(
                name.encode_utf16().collect(),
                if file.is_directory() { 0x10 } else { 0x80 },
                size,
                ticks.min(u64::MAX as u128) as u64,
            )
            .map_err(|_| RemoteError::ConnectionFailed)?;
            entries.push(entry);
        }
        Ok(entries)
    }
    fn stat(
        &mut self,
        path: &str,
        cancel: &CancellationToken,
    ) -> Result<Option<Entry>, RemoteError> {
        self.check(path, cancel)?;
        if path == "/" {
            return Entry::new(vec![b'/' as u16], 0x10, 0, 0)
                .map(Some)
                .map_err(|_| RemoteError::InvalidInput);
        }
        let (parent, name) = path
            .trim_end_matches('/')
            .rsplit_once('/')
            .ok_or(RemoteError::InvalidInput)?;
        let entries = self.list(if parent.is_empty() { "/" } else { parent }, cancel)?;
        if let Some(entry) = entries.iter().find(|e| e.name_string() == name) {
            return Ok(Some(entry.clone()));
        }
        let Some(mut alias) = entries
            .into_iter()
            .find(|e| e.name_string().to_lowercase() == name.to_lowercase())
        else {
            return Ok(None);
        };
        // FTP does not advertise filesystem case sensitivity. Ask the server;
        // folding LIST names alone would be wrong for a case-sensitive server.
        if alias.is_dir() {
            let stream = self.stream.as_mut().ok_or(RemoteError::Disconnected)?;
            let original = stream.pwd().map_err(|e| self.error(e))?;
            let result = self
                .stream
                .as_mut()
                .ok_or(RemoteError::Disconnected)?
                .cwd(path);
            self.stream
                .as_mut()
                .ok_or(RemoteError::Disconnected)?
                .cwd(&original)
                .map_err(|e| self.error(e))?;
            match result {
                Ok(()) => Ok(Some(alias)),
                Err(e) => match self.error(e) {
                    RemoteError::NoSuchFile => Ok(None),
                    e => Err(e),
                },
            }
        } else {
            match self
                .stream
                .as_mut()
                .ok_or(RemoteError::Disconnected)?
                .size(path)
            {
                Ok(size) => {
                    alias.size = size as u64;
                    Ok(Some(alias))
                }
                Err(e) => match self.error(e) {
                    RemoteError::NoSuchFile => Ok(None),
                    e => Err(e),
                },
            }
        }
    }
    fn mkdir(&mut self, path: &str, cancel: &CancellationToken) -> Result<(), RemoteError> {
        self.check(path, cancel)?;
        self.stream
            .as_mut()
            .ok_or(RemoteError::Disconnected)?
            .mkdir(path)
            .map_err(|e| self.error(e))
    }
    fn rename(
        &mut self,
        from: &str,
        to: &str,
        cancel: &CancellationToken,
    ) -> Result<(), RemoteError> {
        self.check(from, cancel)?;
        self.check(to, cancel)?;
        self.stream
            .as_mut()
            .ok_or(RemoteError::Disconnected)?
            .rename(from, to)
            .map_err(|e| self.error(e))
    }
    fn remove_file(&mut self, path: &str, cancel: &CancellationToken) -> Result<(), RemoteError> {
        self.check(path, cancel)?;
        self.stream
            .as_mut()
            .ok_or(RemoteError::Disconnected)?
            .rm(path)
            .map_err(|e| self.error(e))
    }
    fn remove_partial(
        &mut self,
        path: &str,
        cancel: &CancellationToken,
    ) -> Result<(), RemoteError> {
        let mut retries = 4;
        loop {
            self.check(path, cancel)?;
            let result = self
                .stream
                .as_mut()
                .ok_or(RemoteError::Disconnected)?
                .rm(path);
            if retries > 0
                && matches!(&result, Err(FtpError::UnexpectedResponse(r)) if r.status.code() == 550)
            {
                retries -= 1;
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            return result.map_err(|e| self.error(e));
        }
    }
    fn remove_dir(&mut self, path: &str, cancel: &CancellationToken) -> Result<(), RemoteError> {
        self.check(path, cancel)?;
        self.stream
            .as_mut()
            .ok_or(RemoteError::Disconnected)?
            .rmdir(path)
            .map_err(|e| self.error(e))
    }
    fn open_read(&mut self, path: &str, cancel: &CancellationToken) -> Result<(), RemoteError> {
        if let Err(error) = self.check(path, cancel) {
            self.cancel();
            return Err(error);
        }
        if let Some(diagnostic) = &self.diagnostic {
            diagnostic.event("open_read_start");
        }
        self.file = Some(
            self.stream
                .as_mut()
                .ok_or(RemoteError::Disconnected)?
                .retr_as_stream(path)
                .map_err(|e| {
                    let error = self.error(e);
                    self.cancel();
                    error
                })?,
        );
        if let Some(diagnostic) = &self.diagnostic {
            diagnostic.event("open_read_done");
        }
        Ok(())
    }
    fn open_write(&mut self, path: &str, cancel: &CancellationToken) -> Result<(), RemoteError> {
        if let Err(error) = self.check(path, cancel) {
            self.cancel();
            return Err(error);
        }
        if let Some(diagnostic) = &self.diagnostic {
            diagnostic.event("open_write_start");
        }
        self.file = Some(
            self.stream
                .as_mut()
                .ok_or(RemoteError::Disconnected)?
                .put_with_stream(path)
                .map_err(|e| {
                    let error = self.error(e);
                    self.cancel();
                    error
                })?,
        );
        if let Some(diagnostic) = &self.diagnostic {
            diagnostic.event("open_write_done");
        }
        Ok(())
    }
    fn read_chunk(
        &mut self,
        buffer: &mut [u8],
        cancel: &CancellationToken,
    ) -> Result<usize, RemoteError> {
        if cancel.is_cancelled() || self.stop.is_cancelled() {
            self.cancel();
            return Err(RemoteError::Cancelled);
        }
        let result = self
            .file
            .as_mut()
            .ok_or(RemoteError::Disconnected)?
            .read(buffer)
            .map_err(|e| RemoteError::from_io(&e));
        if result.is_err() {
            self.cancel();
        }
        result
    }
    fn write_chunk(
        &mut self,
        buffer: &[u8],
        cancel: &CancellationToken,
    ) -> Result<(), RemoteError> {
        if cancel.is_cancelled() || self.stop.is_cancelled() {
            self.cancel();
            return Err(RemoteError::Cancelled);
        }
        let result = self
            .file
            .as_mut()
            .ok_or(RemoteError::Disconnected)?
            .write_all(buffer)
            .map_err(|e| RemoteError::from_io(&e));
        if result.is_err() {
            self.cancel();
        }
        result
    }
    fn finish_file(&mut self, cancel: &CancellationToken) -> Result<(), RemoteError> {
        if cancel.is_cancelled() || self.stop.is_cancelled() {
            self.cancel();
            return Err(RemoteError::Cancelled);
        }
        if let Some(diagnostic) = &self.diagnostic {
            diagnostic.event("data_close_and_final_reply_wait_start");
        }
        if let Some(file) = &mut self.file {
            if let DataStream::Ssl(stream) = file.get_mut() {
                if let Err(error) = stream.close_data(false) {
                    self.cancel();
                    return Err(RemoteError::from_io(&error));
                }
            }
        }
        if let Some(diagnostic) = &self.diagnostic {
            diagnostic.event("final_reply_wait_start");
        }
        self.file
            .take()
            .ok_or(RemoteError::Disconnected)?
            .finish()
            .map_err(|e| {
                let error = self.error(e);
                self.cancel();
                error
            })?;
        if let Some(diagnostic) = &self.diagnostic {
            diagnostic.event("finish_file_done");
        }
        Ok(())
    }
    fn cancel(&mut self) {
        if let Some(diagnostic) = &self.diagnostic {
            diagnostic.event("cancel_socket_shutdown_start");
        }
        // suppaftp sends ABOR before dropping the TLS data socket and consumes
        // 426/226. Bound both control reads and writes even on a silent peer.
        if self
            .file
            .as_ref()
            .is_some_and(|f| matches!(f.get_ref(), DataStream::Ssl(_)))
        {
            if let (Some(socket), Some(ftp)) = (&self.socket, &mut self.stream) {
                let timeout = Some(Duration::from_millis(100));
                if socket.set_read_timeout(timeout).is_ok()
                    && socket.set_write_timeout(timeout).is_ok()
                {
                    if let Some(mut file) = self.file.take() {
                        if let DataStream::Ssl(tls) = file.get_mut() {
                            tls.aborting = true;
                        }
                        let _ = ftp.abort(file);
                    }
                }
            }
        }
        // A TransferStream drop can read/drain sockets. Close both before dropping it.
        if let Some(file) = &mut self.file {
            if let DataStream::Ssl(stream) = file.get_mut() {
                let _ = stream.close_data(true);
            }
            let _ = file.get_ref().get_ref().shutdown(Shutdown::Both);
        }
        if let Some(socket) = self.socket.take() {
            let _ = socket.shutdown(Shutdown::Both);
        }
        self.file = None;
        self.stream = None;
        if let Some(diagnostic) = &self.diagnostic {
            diagnostic.event("cancel_socket_shutdown_done");
        }
    }
}
impl Drop for FtpSession {
    fn drop(&mut self) {
        self.cancel();
    }
}
fn parse_mdtm(bytes: &[u8]) -> Option<SystemTime> {
    let text = std::str::from_utf8(bytes).ok()?;
    let s = text
        .split_whitespace()
        .find(|s| s.len() >= 14 && s.as_bytes()[..14].iter().all(u8::is_ascii_digit))?;
    let n = |a, b| s.get(a..b)?.parse::<i64>().ok();
    let (year, month, day, hour, minute, second) = (
        n(0, 4)?,
        n(4, 6)?,
        n(6, 8)?,
        n(8, 10)?,
        n(10, 12)?,
        n(12, 14)?,
    );
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || !(0..24).contains(&hour)
        || !(0..60).contains(&minute)
        || !(0..60).contains(&second)
    {
        return None;
    }
    let y = year - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = month + if month > 2 { -3 } else { 9 };
    let days =
        era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + (153 * mp + 2) / 5 + day - 1 - 719468;
    let seconds = days.checked_mul(86400)? + hour * 3600 + minute * 60 + second;
    UNIX_EPOCH.checked_add(std::time::Duration::from_secs(u64::try_from(seconds).ok()?))
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader},
        net::TcpListener,
        thread,
        time::Duration,
    };
    fn assert_closed(result: std::io::Result<usize>) {
        assert!(
            match result {
                Ok(0) => true,
                Err(error) => matches!(
                    error.kind(),
                    std::io::ErrorKind::ConnectionReset
                        | std::io::ErrorKind::ConnectionAborted
                        | std::io::ErrorKind::BrokenPipe
                ),
                _ => false,
            },
            "socket was not closed"
        );
    }

    // No TLS credentials: exercise real data/control socket ownership and failure cleanup.
    fn transfer_fixture(reject: bool) -> (FtpSession, thread::JoinHandle<()>) {
        let control = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = control.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut control, _) = control.accept().unwrap();
            control
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            control.write_all(b"220 ready\r\n").unwrap();
            let data = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = data.local_addr().unwrap().port();
            let mut reader = BufReader::new(control.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert!(line.starts_with("PASV"));
            write!(
                control,
                "227 passive (127,0,0,1,{},{})\r\n",
                port / 256,
                port % 256
            )
            .unwrap();
            let (mut data, _) = data.accept().unwrap();
            data.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            line.clear();
            reader.read_line(&mut line).unwrap();
            assert!(line.starts_with("STOR") || line.starts_with("RETR"));
            control
                .write_all(if reject {
                    b"550 rejected\r\n"
                } else {
                    b"150 ready\r\n"
                })
                .unwrap();
            // Both sockets must close on cancellation/rejection/I/O failure, without a 226.
            let mut byte = [0];
            assert_closed(data.read(&mut byte));
            assert_closed(reader.read(&mut byte));
        });
        let socket = TcpStream::connect(address).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_millis(80)))
            .unwrap();
        let raw = socket.try_clone().unwrap();
        let stream = ImplFtpStream::connect_with_stream(socket).unwrap();
        (
            FtpSession {
                stream: Some(stream),
                socket: Some(raw),
                seen: Arc::default(),
                file: None,
                stop: CancellationToken::default(),
                diagnostic: None,
            },
            server,
        )
    }
    #[test]
    fn cancelled_file_closes_both_sockets_without_waiting_for_completion() {
        let (mut session, server) = transfer_fixture(false);
        let cancel = CancellationToken::default();
        session.open_write("/test", &cancel).unwrap();
        cancel.cancel();
        assert!(matches!(
            session.write_chunk(b"x", &cancel),
            Err(RemoteError::Cancelled)
        ));
        assert!(session.file.is_none());
        assert!(session.stream.is_none());
        assert!(session.socket.is_none());
        server.join().unwrap();
    }
    #[test]
    fn rejected_file_closes_the_control_connection() {
        let (mut session, server) = transfer_fixture(true);
        assert!(session
            .open_write("/test", &CancellationToken::default())
            .is_err());
        assert!(session.stream.is_none());
        assert!(session.socket.is_none());
        server.join().unwrap();
    }
    #[test]
    fn read_timeout_aborts_data_and_control_connections() {
        let (mut session, server) = transfer_fixture(false);
        let cancel = CancellationToken::default();
        session.open_read("/test", &cancel).unwrap();
        session
            .file
            .as_ref()
            .unwrap()
            .get_ref()
            .get_ref()
            .set_read_timeout(Some(Duration::from_millis(80)))
            .unwrap();
        assert!(matches!(
            session.read_chunk(&mut [0], &cancel),
            Err(RemoteError::Timeout)
        ));
        assert!(session.file.is_none());
        assert!(session.stream.is_none());
        assert!(session.socket.is_none());
        server.join().unwrap();
    }
    #[test]
    fn dropping_an_active_session_never_waits_for_a_completion_reply() {
        let (mut session, server) = transfer_fixture(false);
        let cancel = CancellationToken::default();
        session.open_write("/test", &cancel).unwrap();
        session
            .socket
            .as_ref()
            .unwrap()
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let started = Instant::now();
        drop(session);
        assert!(started.elapsed() < Duration::from_millis(200));
        server.join().unwrap();
    }
    #[test]
    fn cancelled_tls_close_attempts_once_without_waiting() {
        let mut attempts = 0;
        let result = close_step(Instant::now(), || {
            attempts += 1;
            Err(std::io::ErrorKind::WouldBlock.into())
        });
        assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::TimedOut);
        assert_eq!(attempts, 1);
    }
    #[test]
    fn tls_close_retries_transient_backpressure_within_a_deadline() {
        let mut attempts = 0;
        close_step(Instant::now() + Duration::from_secs(1), || {
            attempts += 1;
            if attempts == 1 {
                Err(std::io::ErrorKind::WouldBlock.into())
            } else {
                Ok(())
            }
        })
        .unwrap();
        assert_eq!(attempts, 2);
        let result = close_step(Instant::now() + Duration::from_millis(10), || {
            Err(std::io::ErrorKind::WouldBlock.into())
        });
        assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::TimedOut);
    }
    #[test]
    fn partial_cleanup_retries_busy_data_handler_only() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut control, _) = listener.accept().unwrap();
            control
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            control.write_all(b"220 ready\r\n").unwrap();
            let mut reader = BufReader::new(control.try_clone().unwrap());
            for reply in ["550 busy", "550 busy", "250 deleted"] {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                assert_eq!(line, "DELE /partial\r\n");
                writeln!(control, "{reply}\r").unwrap();
            }
        });
        let stream =
            ImplFtpStream::connect_with_stream(TcpStream::connect(address).unwrap()).unwrap();
        let mut session = FtpSession::default();
        session.stream = Some(stream);
        session
            .remove_partial("/partial", &CancellationToken::default())
            .unwrap();
        server.join().unwrap();
    }

    #[test]
    fn raw_mdtm_server_time() {
        assert_eq!(
            parse_mdtm(b"213 20000102030405.123\r\n")
                .unwrap()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_secs(),
            946782245
        );
        assert!(parse_mdtm(b"213 invalid").is_none());
    }
}
