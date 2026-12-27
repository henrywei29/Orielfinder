//! M8.7 worker-only SMB discovery. Native calls and DNS are detached on timeout;
//! no owner waits for a thread at shutdown. No credentials are accepted or logged.
mod native;
pub use native::mapped_folder;
pub mod shortcuts;
#[cfg(test)]
mod tests;

use crate::{CancellationToken, Entry, ErrorKind, FolderListing, FsError, LoadOptions};
use oriel_core::location::{LocationKind, VirtualLocation};
use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs},
    path::Path,
    sync::{mpsc, Arc, Condvar, Mutex, Once, OnceLock},
    time::{Duration, Instant},
};

pub(crate) fn network_error() -> FsError {
    FsError {
        kind: ErrorKind::NetworkPathNotFound,
        raw_code: 53,
    }
}
pub fn unc_server(path: &Path) -> Option<String> {
    let _location = VirtualLocation::from_path(path);
    let text = path.to_string_lossy();
    let rest = text.strip_prefix(r"\\")?;
    let host = rest.split(['\\', '/']).next()?;
    (!host.is_empty()
        && !matches!(host, "." | "?")
        && !host.contains([':', '<', '>', '"', '|', '*', '?'])
        && !host.chars().any(char::is_control))
    .then(|| host.to_lowercase())
}
pub fn skip_probe(host: &str, computer: Option<&str>) -> bool {
    let host = host.trim_end_matches('.').to_lowercase();
    matches!(
        host.as_str(),
        "wsl$" | "wsl.localhost" | "tsclient" | "localhost" | "::1"
    ) || host.contains('@')
        || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
        || computer.is_some_and(|c| host.eq_ignore_ascii_case(c.trim_end_matches('.')))
}
pub fn probe_mapped_provider(provider: Option<&str>, smb: &str) -> bool {
    provider.is_some_and(|p| p.eq_ignore_ascii_case(smb))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Probe {
    Skipped,
    Alive,
    NoAnswer,
    Resolving,
}
impl Probe {
    pub fn name(self) -> &'static str {
        match self {
            Self::Skipped => "skipped",
            Self::Alive => "alive",
            Self::NoAnswer => "no_answer",
            Self::Resolving => "resolving",
        }
    }
}
#[derive(Default)]
struct ProbeCache(HashMap<String, (Probe, Instant)>, HashMap<u8, String>);
impl ProbeCache {
    fn get(&mut self, host: &str, now: Instant) -> Option<Probe> {
        let key = host.to_lowercase();
        let (result, at) = *self.0.get(&key)?;
        let ttl = match result {
            Probe::Alive => 60,
            Probe::NoAnswer => 5,
            _ => 0,
        };
        if now.saturating_duration_since(at) < Duration::from_secs(ttl) {
            Some(result)
        } else {
            self.0.remove(&key);
            None
        }
    }
    fn put(&mut self, host: &str, result: Probe, now: Instant) {
        self.clear(host);
        if matches!(result, Probe::Alive | Probe::NoAnswer) {
            self.0.insert(host.to_lowercase(), (result, now));
        }
    }
    fn clear(&mut self, host: &str) {
        self.0.remove(&host.to_lowercase());
    }
}
fn cache() -> &'static Mutex<ProbeCache> {
    static CACHE: OnceLock<Mutex<ProbeCache>> = OnceLock::new();
    CACHE.get_or_init(Mutex::default)
}
fn drive_key(path: &Path) -> Option<u8> {
    let text = path.to_string_lossy();
    let bytes = text.as_bytes();
    (bytes.get(1) == Some(&b':') && bytes.first().is_some_and(u8::is_ascii_alphabetic))
        .then(|| bytes[0].to_ascii_uppercase())
}
fn probe_with(
    host: &str,
    budget: Duration,
    resolve: impl FnOnce(String) -> std::io::Result<Vec<IpAddr>> + Send + 'static,
) -> Probe {
    let deadline = Instant::now() + budget;
    let (tx, rx) = mpsc::channel();
    let host = host.to_owned();
    if std::thread::Builder::new()
        .name("smb-resolve".into())
        .spawn(move || {
            let _ = tx.send(resolve(host));
        })
        .is_err()
    {
        return Probe::Resolving;
    }
    let addresses = match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        Ok(Ok(ips)) if !ips.is_empty() => ips,
        _ => return Probe::Resolving,
    };
    for (index, port) in [445, 139].into_iter().enumerate() {
        let left = deadline.saturating_duration_since(Instant::now());
        let port_deadline = Instant::now() + if index == 0 { left / 2 } else { left };
        for (i, ip) in addresses.iter().enumerate() {
            let left = port_deadline.saturating_duration_since(Instant::now());
            let timeout = left / (addresses.len() - i) as u32;
            if timeout.is_zero() {
                break;
            }
            match TcpStream::connect_timeout(&SocketAddr::new(*ip, port), timeout) {
                Ok(_) => return Probe::Alive,
                // An RST is an answer; let the redirector report the actual SMB error.
                Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => return Probe::Alive,
                Err(_) => {}
            }
        }
    }
    Probe::NoAnswer
}
/// Blocking, worker only. A pending DNS query is not a negative reachability result.
pub fn probe_path(path: &Path, cancel: &CancellationToken) -> Result<Probe, FsError> {
    let location = VirtualLocation::from_path(path);
    if location
        .as_ref()
        .is_some_and(|l| l.kind() != LocationKind::Server)
    {
        return Ok(Probe::Skipped);
    }
    let start = Instant::now();
    let host = unc_server(path).or_else(|| native::mapped_server(path));
    let Some(host) = host else {
        return Ok(Probe::Skipped);
    };
    if let Some(drive) = drive_key(path) {
        cache()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .1
            .insert(drive, host.clone());
    }
    let cached = cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&host, Instant::now());
    let result = if skip_probe(&host, std::env::var("COMPUTERNAME").ok().as_deref()) {
        Probe::Skipped
    } else if let Some(result) = cached {
        result
    } else {
        let result = probe_with(&host, Duration::from_secs(2), |h| {
            (h.as_str(), 445)
                .to_socket_addrs()
                .map(|ips| ips.map(|a| a.ip()).collect())
        });
        cache()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .put(&host, result, Instant::now());
        result
    };
    emit(Event {
        kind: "network_probe",
        status: result.name(),
        count: 0,
        ms: start.elapsed().as_secs_f64() * 1000.,
    });
    if result == Probe::NoAnswer && !cancel.is_cancelled() {
        Err(FsError {
            kind: ErrorKind::ServerNoAnswer,
            raw_code: 121,
        })
    } else {
        Ok(result)
    }
}
/// In-memory only; safe from F5 on the UI thread. A hung native call remains the
/// single flight even after failure memory is cleared, so F5 cannot leak threads.
pub fn forget(path: &Path) {
    let host = unc_server(path).or_else(|| {
        drive_key(path).and_then(|drive| {
            cache()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .1
                .get(&drive)
                .cloned()
        })
    });
    if let Some(host) = host {
        cache()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear(&host);
        gate().forget(&host);
    }
}

type Shares = Result<Vec<String>, FsError>;
struct Flight {
    result: Mutex<Option<Shares>>,
    ready: Condvar,
    started: Instant,
}
#[derive(Default)]
struct ServerState {
    flight: Option<Arc<Flight>>,
    failed: Option<Instant>,
}
#[derive(Default)]
struct ServerGate(Mutex<HashMap<String, ServerState>>);
fn failure_is_fresh(at: Instant, now: Instant) -> bool {
    now.saturating_duration_since(at) < Duration::from_secs(30)
}
impl ServerGate {
    fn forget(&self, host: &str) {
        if let Some(s) = self
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_mut(&host.to_lowercase())
        {
            s.failed = None;
        }
    }
    fn list(
        self: &Arc<Self>,
        host: &str,
        timeout: Duration,
        cancel: &CancellationToken,
        run: impl FnOnce() -> Shares + Send + 'static,
    ) -> Result<Option<Vec<String>>, FsError> {
        let key = host.to_lowercase();
        let flight = {
            let mut states = self.0.lock().unwrap_or_else(|e| e.into_inner());
            let state = states.entry(key.clone()).or_default();
            if state
                .failed
                .is_some_and(|at| failure_is_fresh(at, Instant::now()))
            {
                return Err(network_error());
            }
            if let Some(flight) = &state.flight {
                flight.clone()
            } else {
                let flight = Arc::new(Flight {
                    result: Mutex::new(None),
                    ready: Condvar::new(),
                    started: Instant::now(),
                });
                state.flight = Some(flight.clone());
                let output = flight.clone();
                let owner = self.clone();
                let worker_key = key.clone();
                if std::thread::Builder::new()
                    .name("net-shares".into())
                    .spawn(move || {
                        let result = run();
                        let failed = result.is_err();
                        *output.result.lock().unwrap_or_else(|e| e.into_inner()) = Some(result);
                        let mut states = owner.0.lock().unwrap_or_else(|e| e.into_inner());
                        if let Some(state) = states.get_mut(&worker_key) {
                            state.flight = None;
                            if failed {
                                state.failed = Some(Instant::now());
                            }
                        }
                        output.ready.notify_all();
                    })
                    .is_err()
                {
                    state.flight = None;
                    state.failed = Some(Instant::now());
                    return Err(network_error());
                }
                flight
            }
        };
        let deadline = flight.started + timeout;
        let mut result = flight.result.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if cancel.is_cancelled() {
                return Ok(None);
            }
            if let Some(result) = result.as_ref() {
                return result.clone().map(Some);
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                drop(result);
                if let Some(state) = self
                    .0
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .get_mut(&key)
                {
                    state.failed = Some(Instant::now());
                }
                return Err(network_error());
            }
            result = flight
                .ready
                .wait_timeout(result, left.min(Duration::from_millis(20)))
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }
}
fn gate() -> &'static Arc<ServerGate> {
    static GATE: OnceLock<Arc<ServerGate>> = OnceLock::new();
    GATE.get_or_init(Arc::default)
}
pub(crate) fn disk_share(name: &str, kind: u32) -> bool {
    kind == 0 && !name.ends_with('$') && !name.is_empty()
}
/// Worker-only listing with a shared per-server flight and a five-second limit.
pub fn shares(
    location: &VirtualLocation,
    cancel: &CancellationToken,
) -> Result<Option<Vec<String>>, FsError> {
    if location.kind() != LocationKind::Server {
        return Err(network_error());
    }
    probe_path(Path::new(location.uri_prefix()), cancel)?;
    enumerate_shares(location, cancel)
}
/// Worker-only NetAPI enumeration after the caller's reachability decision.
/// The Dev exit smoke uses this on the explicitly authorized TEST-NET address
/// to exercise shutdown while NetShareEnum itself is blocked.
pub fn enumerate_shares(
    location: &VirtualLocation,
    cancel: &CancellationToken,
) -> Result<Option<Vec<String>>, FsError> {
    if location.kind() != LocationKind::Server {
        return Err(network_error());
    }
    if cancel.is_cancelled() {
        return Ok(None);
    }
    let server = location.uri_prefix().to_owned();
    let host = server.trim_start_matches('\\').to_owned();
    let start = Instant::now();
    let result = gate().list(&host, Duration::from_secs(5), cancel, move || {
        native::shares(&server)
    });
    emit(Event {
        kind: "network_shares",
        status: if result.is_ok() { "ok" } else { "failed" },
        count: result
            .as_ref()
            .ok()
            .and_then(|v| v.as_ref())
            .map_or(0, Vec::len),
        ms: start.elapsed().as_secs_f64() * 1000.,
    });
    result
}
pub(crate) fn folder_list(names: Vec<String>, elapsed: Duration) -> FolderListing {
    FolderListing {
        entries: names
            .into_iter()
            .map(|s| Entry::unkeyed(&s.encode_utf16().collect::<Vec<_>>(), 0x10, 0, 0))
            .collect(),
        directory_mtime: 0,
        timings: crate::Timings {
            enumerate: elapsed,
            total: elapsed,
            ..Default::default()
        },
    }
}
struct Provider;
impl crate::route::Provider for Provider {
    fn list(
        &self,
        l: &VirtualLocation,
        _: LoadOptions,
        cancel: &CancellationToken,
        _: u64,
    ) -> Result<Option<FolderListing>, FsError> {
        let start = Instant::now();
        shares(l, cancel).map(|names| names.map(|names| folder_list(names, start.elapsed())))
    }
}
pub fn ensure_registered() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        crate::route::Registry::shared().register(LocationKind::Server, Arc::new(Provider));
        crate::route::Registry::shared()
            .register(LocationKind::Wsl, Arc::new(crate::wsl::Provider::default()));
    });
}

#[derive(Clone, Debug)]
pub struct Computer {
    pub name: String,
    pub path: String,
}
/// WNet containers and handles stay on the worker. On timeout the receiver is
/// dropped; neither this function nor the window joins the abandoned worker.
pub fn computers() -> Vec<Computer> {
    let start = Instant::now();
    let (tx, rx) = mpsc::channel();
    let deadline = start + Duration::from_secs(5);
    let _ = std::thread::Builder::new()
        .name("net-computers".into())
        .spawn(move || {
            let _ = tx.send(native::computers(deadline));
        });
    let result = rx.recv_timeout(deadline.saturating_duration_since(Instant::now()));
    let status = if result.is_ok() { "ok" } else { "timed_out" };
    let rows = result.unwrap_or_default();
    emit(Event {
        kind: "network_computers",
        status,
        count: rows.len(),
        ms: start.elapsed().as_secs_f64() * 1000.,
    });
    rows
}
#[derive(Clone, Debug)]
pub struct Event {
    pub kind: &'static str,
    pub status: &'static str,
    pub count: usize,
    pub ms: f64,
}
type Listener = (mpsc::Sender<Event>, Arc<dyn Fn() + Send + Sync>);
fn listeners() -> &'static Mutex<HashMap<u64, Listener>> {
    static LISTENERS: OnceLock<Mutex<HashMap<u64, Listener>>> = OnceLock::new();
    LISTENERS.get_or_init(Mutex::default)
}
pub struct Events {
    pub receiver: mpsc::Receiver<Event>,
    id: u64,
}
impl Drop for Events {
    fn drop(&mut self) {
        listeners()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.id);
    }
}
pub fn subscribe(wake: Arc<dyn Fn() + Send + Sync>) -> Events {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let (tx, receiver) = mpsc::channel();
    listeners()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(id, (tx, wake));
    Events { receiver, id }
}
pub(crate) fn emit(event: Event) {
    let callbacks: Vec<_> = {
        let mut listeners = listeners().lock().unwrap_or_else(|e| e.into_inner());
        listeners.retain(|_, (tx, _)| tx.send(event.clone()).is_ok());
        listeners.values().map(|(_, wake)| wake.clone()).collect()
    };
    for wake in callbacks {
        wake();
    }
}
