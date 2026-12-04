//! Only the explicitly supplied local M8.5 fixture. No credentials are printed.
use oriel_core::{
    connections::{AuthMethod, ConnectionInfo, FtpsMode, Protocol},
    json::{self, Value},
    location::VirtualLocation,
};
use oriel_fs::{
    remote::{transport, Connection, RemoteError, Secret, Table, Timeouts},
    route::Provider,
    CancellationToken, LoadOptions,
};
use std::{
    io::{BufRead, BufReader, Write},
    net::{SocketAddr, TcpStream},
    path::PathBuf,
    sync::{mpsc, Arc, Mutex, MutexGuard, Once},
    time::{Duration, Instant},
};
const SKIP: &str = "SKIP: local M8.5 test servers not running (set ORIEL_M85_SERVERS)";

#[test]
fn remote_file_operations_stream_and_cancel() {
    let Some((_guard, servers)) = fixture() else {
        return;
    };
    for protocol in ["ftp", "sftp"] {
        stream_case(&servers, protocol);
    }
}
#[test]
fn ftps_explicit_file_operations() {
    let Some((_guard, servers)) = fixture() else {
        return;
    };
    stream_case(&servers, "ftps_explicit");
}
#[test]
fn ftps_implicit_file_operations() {
    let Some((_guard, servers)) = fixture() else {
        return;
    };
    stream_case(&servers, "ftps_implicit");
}
fn stream_case(servers: &Servers, protocol: &str) {
    let cancel = CancellationToken::default();
    let mut session = transport(servers.info(protocol).protocol);
    session
        .connect(
            &servers.info(protocol),
            &servers.password,
            &Secret::default(),
            Timeouts::default(),
            &cancel,
        )
        .unwrap();
    let dir = format!("/m86-stream-{}-{protocol}", std::process::id());
    session.mkdir(&dir, &cancel).unwrap();
    let path = format!("{dir}/a.txt");
    session.open_write(&path, &cancel).unwrap();
    session.write_chunk(b"streamed contents", &cancel).unwrap();
    session.finish_file(&cancel).unwrap();
    assert_eq!(session.stat(&path, &cancel).unwrap().unwrap().size, 17);
    session.open_read(&path, &cancel).unwrap();
    let mut buf = [0; 32];
    let n = session.read_chunk(&mut buf, &cancel).unwrap();
    assert_eq!(&buf[..n], b"streamed contents");
    assert_eq!(session.read_chunk(&mut buf, &cancel).unwrap(), 0);
    session.finish_file(&cancel).unwrap();
    let renamed = format!("{dir}/renamed.txt");
    session.rename(&path, &renamed, &cancel).unwrap();
    assert!(session.stat(&path, &cancel).unwrap().is_none());
    session.remove_file(&renamed, &cancel).unwrap();
    session.remove_dir(&dir, &cancel).unwrap();
    cancel.cancel();
    assert!(matches!(
        session.mkdir(&dir, &cancel),
        Err(RemoteError::Cancelled)
    ));
}
fn skip() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| println!("{SKIP}"));
}
fn fixture() -> Option<(MutexGuard<'static, ()>, Servers)> {
    static LOCK: Mutex<()> = Mutex::new(());
    let guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    Some((guard, Servers::read()?))
}
struct Servers {
    host: String,
    user: String,
    password: Secret,
    passphrase: Secret,
    keys: Value,
    ports: Value,
    count: usize,
}
impl Servers {
    fn read() -> Option<Self> {
        let Some(path) = std::env::var_os("ORIEL_M85_SERVERS") else {
            skip();
            return None;
        };
        let path = PathBuf::from(path);
        assert!(
            VirtualLocation::from_path(&path).is_none(),
            "server description must be local"
        );
        let bytes = Secret::from_bytes(
            std::fs::read(path).unwrap_or_else(|_| panic!("cannot read M8.5 server description")),
        );
        let mut value: Value = json::from_slice(bytes.expose())
            .unwrap_or_else(|_| panic!("invalid M8.5 server description"));
        let password = match value.get_mut("password").map(Value::take) {
            Some(Value::String(s)) => Secret::new(s),
            _ => panic!("missing test credential"),
        };
        let passphrase = match value.get_mut("passphrase").map(Value::take) {
            Some(Value::String(s)) => Secret::new(s),
            _ => Secret::default(),
        };
        let servers = Self {
            host: value["host"].as_str().unwrap_or("").into(),
            user: value["user"].as_str().unwrap_or("").into(),
            password,
            passphrase,
            keys: value["keys"].take(),
            ports: value["ports"].take(),
            count: value["files_in_big"].as_u64().unwrap_or(1000) as usize,
        };
        assert_eq!(servers.host, "127.0.0.1", "M8.5 tests only use loopback");
        if TcpStream::connect_timeout(&servers.address("control"), Duration::from_millis(300))
            .is_err()
        {
            skip();
            return None;
        }
        Some(servers)
    }
    fn port(&self, name: &str) -> u16 {
        self.ports[name]
            .as_u64()
            .and_then(|p| u16::try_from(p).ok())
            .unwrap_or_else(|| panic!("missing fixture port"))
    }
    fn address(&self, name: &str) -> SocketAddr {
        SocketAddr::from(([127, 0, 0, 1], self.port(name)))
    }
    fn info(&self, name: &str) -> ConnectionInfo {
        ConnectionInfo {
            host: self.host.clone(),
            username: self.user.clone(),
            port: self.port(name),
            protocol: if name.starts_with("ftps") {
                Protocol::Ftps
            } else if name == "sftp" {
                Protocol::Sftp
            } else {
                Protocol::Ftp
            },
            ftps_mode: if name == "ftps_implicit" {
                FtpsMode::Implicit
            } else {
                FtpsMode::Explicit
            },
            ..Default::default()
        }
    }
    fn rotate(&self) {
        let mut stream =
            TcpStream::connect_timeout(&self.address("control"), Duration::from_secs(1))
                .unwrap_or_else(|_| panic!("control port unavailable"));
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        stream.write_all(b"rotate\n").unwrap();
        let mut response = String::new();
        BufReader::new(stream).read_line(&mut response).unwrap();
        assert!(response.starts_with("OK "), "fixture rotation failed");
    }
}
fn connected(table: &Arc<Table>, info: ConnectionInfo, secret: Secret) -> Arc<Connection> {
    let (send, receive) = mpsc::channel();
    let handle = table
        .connect(
            info,
            secret,
            Secret::default(),
            Timeouts::default(),
            move |result| {
                let _ = send.send(result);
            },
            Arc::new(|_, _| {}),
        )
        .unwrap_or_else(|e| panic!("worker start: {}", e.key()));
    let info = receive
        .recv_timeout(Duration::from_secs(25))
        .unwrap_or_else(|_| panic!("worker result timed out"))
        .unwrap_or_else(|e| panic!("worker connect: {}", e.key()));
    table.register(&info.prefix().unwrap(), handle.clone());
    handle
}
fn list_case(servers: &Servers, protocol: &str) {
    list_round(servers, protocol, true);
    list_round(servers, protocol, false);
}
fn list_round(servers: &Servers, protocol: &str, warmup: bool) {
    let table = Arc::new(Table::default());
    let connect_start = Instant::now();
    let handle = connected(&table, servers.info(protocol), servers.password.duplicate());
    let connect_elapsed = connect_start.elapsed();
    let info = handle.info();
    let path = VirtualLocation::parse(&format!("{}/big", info.prefix().unwrap())).unwrap();
    let start = Instant::now();
    let listing = Provider::list(
        &*table,
        &path,
        LoadOptions::default(),
        &CancellationToken::default(),
        1,
    )
    .unwrap_or_else(|_| panic!("remote LIST failed"))
    .unwrap();
    let elapsed = start.elapsed();
    println!(
        "{protocol} {}: connect {:.3} ms; LIST /big {:.3} ms ({} entries); total {:.3} ms",
        if warmup { "warm-up" } else { "measured" },
        connect_elapsed.as_secs_f64() * 1000.,
        elapsed.as_secs_f64() * 1000.,
        listing.entries.len(),
        (connect_elapsed + elapsed).as_secs_f64() * 1000.
    );
    assert_eq!(listing.entries.len(), servers.count);
    assert!(
        warmup || elapsed <= Duration::from_millis(300),
        "LIST exceeded 300 ms"
    );
    let locked = VirtualLocation::parse(&format!("{}/locked", info.prefix().unwrap())).unwrap();
    let locked = Provider::list(
        &*table,
        &locked,
        LoadOptions::default(),
        &CancellationToken::default(),
        2,
    );
    if protocol == "sftp" {
        assert!(
            matches!(locked, Ok(Some(_)))
                || matches!(locked, Err(ref error) if error.kind == oriel_fs::ErrorKind::AccessDenied),
            "SFTP /locked must list or report access denied"
        );
        let missing =
            VirtualLocation::parse(&format!("{}/does-not-exist-m85", info.prefix().unwrap()))
                .unwrap();
        assert_eq!(
            Provider::list(
                &*table,
                &missing,
                LoadOptions::default(),
                &CancellationToken::default(),
                3
            )
            .unwrap_err()
            .kind,
            oriel_fs::ErrorKind::FolderNotFound
        );
    } else {
        assert_eq!(locked.unwrap_err().kind, oriel_fs::ErrorKind::AccessDenied);
    }
    table.disconnect(&info.prefix().unwrap());
    table.shutdown();
}
#[test]
fn sftp_password_list_1000() {
    if let Some((_guard, servers)) = fixture() {
        list_case(&servers, "sftp");
    }
}
#[test]
fn sftp_all_fixture_key_formats() {
    let Some((_guard, servers)) = fixture() else {
        return;
    };
    for (name, protected) in [
        ("rsa_plain_pem", false),
        ("rsa_plain_openssh", false),
        ("rsa_pass_pem", true),
        ("rsa_pass_openssh", true),
        ("ecdsa_plain_pem", false),
    ] {
        let mut info = servers.info("sftp");
        info.auth_method = AuthMethod::SshKey;
        info.ssh_key_path = Some(
            servers.keys[name]
                .as_str()
                .unwrap_or_else(|| panic!("missing fixture key path"))
                .into(),
        );
        let mut session = transport(Protocol::Sftp);
        let empty = Secret::default();
        session
            .connect(
                &info,
                &empty,
                if protected {
                    &servers.passphrase
                } else {
                    &empty
                },
                Timeouts::default(),
                &CancellationToken::default(),
            )
            .unwrap_or_else(|e| panic!("{name} connect failed: {}", e.key()));
        let entries = session
            .list("/big", &CancellationToken::default())
            .unwrap_or_else(|e| panic!("{name} list failed: {}", e.key()));
        assert_eq!(entries.len(), servers.count);
        session.cancel();
    }
}
#[test]
fn sftp_wrong_password_passphrase_refused_and_timeout() {
    let Some((_guard, servers)) = fixture() else {
        return;
    };
    let mut session = transport(Protocol::Sftp);
    let cancel = CancellationToken::default();
    let incorrect = Secret::new("synthetic intentionally incorrect credential".into());
    let empty = Secret::default();
    assert_eq!(
        session.connect(
            &servers.info("sftp"),
            &incorrect,
            &empty,
            Timeouts::default(),
            &cancel
        ),
        Err(RemoteError::Authentication)
    );
    for name in ["rsa_pass_pem", "rsa_pass_openssh"] {
        let mut info = servers.info("sftp");
        info.auth_method = AuthMethod::SshKey;
        info.ssh_key_path = Some(
            servers.keys[name]
                .as_str()
                .unwrap_or_else(|| panic!("missing fixture key path"))
                .into(),
        );
        assert_eq!(
            session.connect(&info, &empty, &incorrect, Timeouts::default(), &cancel),
            Err(RemoteError::KeyPassphrase)
        );
    }
    let mut info = servers.info("sftp");
    info.port = servers.port("refused");
    assert_eq!(
        session.connect(
            &info,
            &servers.password,
            &empty,
            Timeouts::default(),
            &cancel
        ),
        Err(RemoteError::Refused)
    );
    info.port = servers.port("hang");
    let short = Timeouts {
        connect: Duration::from_millis(200),
        read: Duration::from_millis(200),
        data: Duration::from_millis(200),
    };
    assert_eq!(
        session.connect(&info, &servers.password, &empty, short, &cancel),
        Err(RemoteError::Timeout)
    );
}
#[test]
fn sftp_host_key_rotation_and_retrust() {
    let Some((_guard, servers)) = fixture() else {
        return;
    };
    let cancel = CancellationToken::default();
    let mut info = servers.info("sftp");
    let mut session = transport(Protocol::Sftp);
    let empty = Secret::default();
    session
        .connect(
            &info,
            &servers.password,
            &empty,
            Timeouts::default(),
            &cancel,
        )
        .unwrap_or_else(|e| panic!("initial SSH trust failed: {}", e.key()));
    info.trusted_host_key_fingerprint = session.fingerprint();
    session.cancel();
    servers.rotate();
    let changed = session.connect(
        &info,
        &servers.password,
        &empty,
        Timeouts::default(),
        &cancel,
    );
    let Err(RemoteError::FingerprintChanged {
        kind: oriel_fs::remote::FingerprintKind::SshHostKey,
        old,
        new,
    }) = changed
    else {
        panic!("expected typed SSH host key change");
    };
    assert_eq!(old.len(), 64);
    assert_eq!(new.len(), 64);
    assert_ne!(old, new);
    info.trusted_host_key_fingerprint = Some(new);
    session
        .connect(
            &info,
            &servers.password,
            &empty,
            Timeouts::default(),
            &cancel,
        )
        .unwrap_or_else(|e| panic!("SSH re-trust failed: {}", e.key()));
    session.cancel();
}
#[test]
fn ftp_list_1000_and_access_denied() {
    if let Some((_guard, servers)) = fixture() {
        list_case(&servers, "ftp");
    }
}
#[test]
fn ftps_explicit_list_1000() {
    if let Some((_guard, servers)) = fixture() {
        list_case(&servers, "ftps_explicit");
    }
}
#[test]
fn ftps_implicit_list_1000() {
    if let Some((_guard, servers)) = fixture() {
        list_case(&servers, "ftps_implicit");
    }
}
#[test]
fn wrong_password_refused_and_timeout() {
    let Some((_guard, servers)) = fixture() else {
        return;
    };
    let mut session = transport(Protocol::Ftp);
    let cancel = CancellationToken::default();
    let incorrect = Secret::new("synthetic intentionally incorrect credential".into());
    assert_eq!(
        session.connect(
            &servers.info("ftp"),
            &incorrect,
            &Secret::default(),
            Timeouts::default(),
            &cancel
        ),
        Err(RemoteError::Authentication)
    );
    assert_eq!(
        session.connect(
            &servers.info("refused"),
            &servers.password,
            &Secret::default(),
            Timeouts::default(),
            &cancel
        ),
        Err(RemoteError::Refused)
    );
    let short = Timeouts {
        connect: Duration::from_millis(200),
        read: Duration::from_millis(200),
        data: Duration::from_millis(200),
    };
    assert_eq!(
        session.connect(
            &servers.info("hang"),
            &servers.password,
            &Secret::default(),
            short,
            &cancel
        ),
        Err(RemoteError::Timeout)
    );
}
#[test]
fn certificate_rotation_and_retrust() {
    let Some((_guard, servers)) = fixture() else {
        return;
    };
    let cancel = CancellationToken::default();
    let mut info = servers.info("ftps_explicit");
    let mut tls = transport(Protocol::Ftps);
    tls.connect(
        &info,
        &servers.password,
        &Secret::default(),
        Timeouts::default(),
        &cancel,
    )
    .unwrap_or_else(|e| panic!("initial trust failed: {}", e.key()));
    info.trusted_cert_thumbprint = tls.fingerprint();
    tls.cancel();
    servers.rotate();
    let changed = tls.connect(
        &info,
        &servers.password,
        &Secret::default(),
        Timeouts::default(),
        &cancel,
    );
    let Err(RemoteError::FingerprintChanged { old, new, .. }) = changed else {
        panic!("expected typed fingerprint change");
    };
    assert_eq!(old.len(), 64);
    assert_eq!(new.len(), 64);
    assert_ne!(old, new);
    info.trusted_cert_thumbprint = Some(new);
    tls.connect(
        &info,
        &servers.password,
        &Secret::default(),
        Timeouts::default(),
        &cancel,
    )
    .unwrap_or_else(|e| panic!("re-trust failed: {}", e.key()));
    tls.cancel();
}
