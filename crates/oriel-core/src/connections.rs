//! Remote connection descriptions and JSON only. Secrets and I/O belong to fs::remote.
use crate::location::VirtualLocation;
use serde_json::{json, Value};
use std::{
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Protocol {
    #[default]
    Sftp,
    Ftp,
    Ftps,
    Smb,
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum FtpsMode {
    #[default]
    Explicit,
    Implicit,
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum AuthMethod {
    #[default]
    Password,
    SshKey,
}
impl Protocol {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sftp => "sftp",
            Self::Ftp => "ftp",
            Self::Ftps => "ftps",
            Self::Smb => "smb",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "sftp" => Some(Self::Sftp),
            "ftp" => Some(Self::Ftp),
            "ftps" => Some(Self::Ftps),
            "smb" => Some(Self::Smb),
            _ => None,
        }
    }
    pub fn default_port(self, mode: FtpsMode) -> u16 {
        match (self, mode) {
            (Self::Sftp, _) => 22,
            (Self::Ftp, _) | (Self::Ftps, FtpsMode::Explicit) => 21,
            (Self::Ftps, FtpsMode::Implicit) => 990,
            (Self::Smb, _) => 445,
        }
    }
    pub fn sidebar_order(self) -> u8 {
        match self {
            Self::Smb => 0,
            Self::Ftp => 1,
            Self::Ftps => 2,
            Self::Sftp => 3,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ConnectionInfo {
    pub id: String,
    pub display_name: String,
    pub protocol: Protocol,
    pub ftps_mode: FtpsMode,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub auth_method: AuthMethod,
    pub ssh_key_path: Option<String>,
    pub remote_path: String,
    /// Unix seconds. Zero means never connected.
    pub last_connected: u64,
    pub unc_path: Option<String>,
    pub trusted_cert_thumbprint: Option<String>,
    pub trusted_host_key_fingerprint: Option<String>,
}
impl Default for ConnectionInfo {
    fn default() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        Self {
            id: format!(
                "{:016x}{:08x}{:08x}",
                nanos as u64,
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed) as u32
            ),
            display_name: String::new(),
            protocol: Protocol::Sftp,
            ftps_mode: FtpsMode::Explicit,
            host: String::new(),
            port: 22,
            username: String::new(),
            auth_method: AuthMethod::Password,
            ssh_key_path: None,
            remote_path: "/".into(),
            last_connected: 0,
            unc_path: None,
            trusted_cert_thumbprint: None,
            trusted_host_key_fingerprint: None,
        }
    }
}
fn escape(s: &str) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
            out.push(b as char);
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}
impl ConnectionInfo {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.host.trim().is_empty() && self.protocol != Protocol::Smb {
            return Err(crate::catalogue::current(
                crate::catalogue::Key::Connection_HostRequired,
            ));
        }
        if self.port == 0 {
            return Err(crate::catalogue::current(
                crate::catalogue::Key::Connection_PortRange,
            ));
        }
        if self.protocol != Protocol::Sftp && self.auth_method != AuthMethod::Password {
            return Err(crate::catalogue::current(
                crate::catalogue::Key::Connection_SftpKeyOnly,
            ));
        }
        if [
            &self.trusted_cert_thumbprint,
            &self.trusted_host_key_fingerprint,
        ]
        .iter()
        .filter_map(|p| p.as_deref())
        .any(|pin| pin.len() != 64 || !pin.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Err(crate::catalogue::current(
                crate::catalogue::Key::Connection_FingerprintInvalid,
            ));
        }
        if [
            &self.host,
            &self.username,
            &self.remote_path,
            &self.display_name,
        ]
        .iter()
        .any(|s| s.chars().any(char::is_control))
            || self.host.contains(['/', '\\', '@', '?', '#', ' ', '"'])
            || self.username.contains(':')
        {
            return Err(crate::catalogue::current(
                crate::catalogue::Key::Connection_DetailsInvalid,
            ));
        }
        if self.protocol == Protocol::Smb {
            if !self.unc_path.as_deref().is_some_and(|p| {
                p.starts_with(r"\\")
                    && (p[2..].contains('\\')
                        || VirtualLocation::parse(p).is_some_and(|location| {
                            location.kind() == crate::location::LocationKind::Server
                        }))
            }) {
                return Err(crate::catalogue::current(
                    crate::catalogue::Key::Connection_ShareInvalid,
                ));
            }
        } else if VirtualLocation::parse(&self.uri()).is_none() {
            return Err(crate::catalogue::current(
                crate::catalogue::Key::Connection_DetailsInvalid,
            ));
        }
        Ok(())
    }
    fn uri(&self) -> String {
        let host = self.host.trim();
        let host = if host.contains(':') && !host.starts_with('[') {
            format!("[{host}]")
        } else {
            host.into()
        };
        let user = if self.username.is_empty() {
            String::new()
        } else {
            format!("{}@", escape(&self.username).replace('/', "%2F"))
        };
        format!(
            "{}://{user}{host}:{}{}",
            self.protocol.as_str(),
            self.port,
            escape(&format!("/{}", self.remote_path.trim_start_matches('/')))
        )
    }
    pub fn to_uri(&self) -> Result<String, &'static str> {
        self.validate()?;
        if self.protocol == Protocol::Smb {
            return Ok(self.unc_path.clone().unwrap_or_default());
        }
        VirtualLocation::parse(&self.uri())
            .map(|v| v.identity())
            .ok_or(crate::catalogue::current(
                crate::catalogue::Key::Connection_DetailsInvalid,
            ))
    }
    pub fn prefix(&self) -> Result<String, &'static str> {
        let uri = self.to_uri()?;
        Ok(VirtualLocation::parse(&uri).map_or(uri.clone(), |v| v.uri_prefix().into()))
    }
    pub fn name(&self) -> String {
        if self.display_name.trim().is_empty() {
            format!("{}:{}", self.host, self.port)
        } else {
            self.display_name.clone()
        }
    }
    pub fn to_json(&self) -> Value {
        json!({"id": self.id, "displayName": self.display_name, "protocol": self.protocol.as_str(),
            "ftpsMode": match self.ftps_mode { FtpsMode::Explicit => "explicit", FtpsMode::Implicit => "implicit" },
            "host": self.host, "port": self.port, "username": self.username,
            "authMethod": match self.auth_method { AuthMethod::Password => "Password", AuthMethod::SshKey => "SshKey" },
            "sshKeyPath": self.ssh_key_path, "remotePath": self.remote_path, "lastConnected": self.last_connected,
            "uncPath": self.unc_path, "trustedCertThumbprint": self.trusted_cert_thumbprint,
            "trustedHostKeyFingerprint": self.trusted_host_key_fingerprint})
    }
    pub fn from_json(v: &Value) -> Result<Self, &'static str> {
        // Reject misplaced secrets, including in Dev hook input. Never return the input.
        let object = v.as_object().ok_or(crate::catalogue::current(
            crate::catalogue::Key::Connection_DetailsInvalid,
        ))?;
        if object.keys().any(|k| {
            ["password", "passphrase", "secret", "credential"]
                .iter()
                .any(|s| k.to_ascii_lowercase().contains(s))
        }) {
            return Err("请通过凭据输入框提供密码");
        }
        let mut row = Self::default();
        row.protocol = match v.get("protocol") {
            Some(v) => v
                .as_str()
                .and_then(Protocol::parse)
                .ok_or(crate::catalogue::current(
                    crate::catalogue::Key::Connection_ProtocolInvalid,
                ))?,
            None => Protocol::default(),
        };
        row.ftps_mode = match v.get("ftpsMode").and_then(Value::as_str) {
            Some(s) if s.eq_ignore_ascii_case("implicit") => FtpsMode::Implicit,
            _ => FtpsMode::Explicit,
        };
        row.port = match v.get("port") {
            Some(p) => p
                .as_u64()
                .and_then(|p| u16::try_from(p).ok())
                .filter(|p| *p != 0)
                .ok_or(crate::catalogue::current(
                    crate::catalogue::Key::Connection_PortRange,
                ))?,
            None => row.protocol.default_port(row.ftps_mode),
        };
        let text = |key| v.get(key).and_then(Value::as_str).map(str::to_owned);
        row.id = text("id").filter(|s| !s.is_empty()).unwrap_or(row.id);
        row.display_name = text("displayName").unwrap_or_default();
        row.host = text("host").unwrap_or_default();
        row.username = text("username").unwrap_or_default();
        row.auth_method = if text("authMethod")
            .or_else(|| text("auth"))
            .is_some_and(|s| s.eq_ignore_ascii_case("sshkey") || s.eq_ignore_ascii_case("key"))
        {
            AuthMethod::SshKey
        } else {
            AuthMethod::Password
        };
        row.ssh_key_path = text("sshKeyPath").or_else(|| text("key"));
        row.remote_path = text("remotePath").unwrap_or_else(|| "/".into());
        row.last_connected = v.get("lastConnected").and_then(Value::as_u64).unwrap_or(0);
        row.unc_path = text("uncPath");
        row.trusted_cert_thumbprint = text("trustedCertThumbprint");
        row.trusted_host_key_fingerprint = text("trustedHostKeyFingerprint");
        row.validate()?;
        Ok(row)
    }
}
pub fn encode(rows: &[ConnectionInfo]) -> Result<Vec<u8>, &'static str> {
    serde_json::to_vec_pretty(&rows.iter().map(ConnectionInfo::to_json).collect::<Vec<_>>())
        .map_err(|_| "无法保存连接")
}
pub fn decode(bytes: &[u8]) -> Result<Vec<ConnectionInfo>, &'static str> {
    let value: Value = serde_json::from_slice(bytes).map_err(|_| "连接文件损坏")?;
    let rows = value.as_array().ok_or("连接文件损坏")?;
    rows.iter().map(ConnectionInfo::from_json).collect()
}
#[derive(Debug, PartialEq, Eq)]
pub enum LoadState {
    Current,
    Recovered,
    ReadOnly,
}

pub fn recover(
    primary: Option<&[u8]>,
    backup: impl FnOnce() -> Option<Vec<u8>>,
) -> Result<(Vec<ConnectionInfo>, LoadState), &'static str> {
    let Some(bytes) = primary else {
        return Ok((Vec::new(), LoadState::Current));
    };
    match serde_json::from_slice::<Value>(bytes) {
        Ok(Value::Array(values)) => {
            let rows: Vec<_> = values
                .iter()
                .filter_map(|v| ConnectionInfo::from_json(v).ok())
                .collect();
            let state = if rows.len() == values.len() {
                LoadState::Current
            } else {
                LoadState::ReadOnly
            };
            Ok((rows, state))
        }
        Ok(_) => Err("连接文件损坏"),
        Err(_) => backup()
            .and_then(|b| decode(&b).ok())
            .map(|rows| (rows, LoadState::Recovered))
            .ok_or("连接文件及备份均已损坏"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_uri_have_explicit_ports() {
        for (protocol, mode, port) in [
            (Protocol::Sftp, FtpsMode::Explicit, 22),
            (Protocol::Ftp, FtpsMode::Explicit, 21),
            (Protocol::Ftps, FtpsMode::Explicit, 21),
            (Protocol::Ftps, FtpsMode::Implicit, 990),
            (Protocol::Smb, FtpsMode::Explicit, 445),
        ] {
            let info = ConnectionInfo {
                protocol,
                ftps_mode: mode,
                port: protocol.default_port(mode),
                host: "HOST".into(),
                username: "a b".into(),
                remote_path: "/中文目录/a b".into(),
                unc_path: Some(r"\\host\share".into()),
                ..Default::default()
            };
            assert_eq!(info.port, port);
            let uri = info.to_uri().unwrap();
            if protocol == Protocol::Smb {
                assert_eq!(uri, r"\\host\share");
            } else {
                let location = crate::location::VirtualLocation::parse(&uri).unwrap();
                assert!(location.uri_prefix().ends_with(&format!("@host:{port}")));
                assert_eq!(location.remote_path().as_deref(), Some("/中文目录/a b"));
            }
        }
    }

    #[test]
    fn smb_bookmarks_accept_server_roots_as_well_as_shares() {
        for path in [
            r"\\localhost",
            r"\\LOCALHOST",
            r"\\localhost\",
            r"\\localhost\public",
        ] {
            let info = ConnectionInfo {
                protocol: Protocol::Smb,
                port: 445,
                display_name: path.trim_start_matches('\\').into(),
                unc_path: Some(path.into()),
                ..Default::default()
            };
            assert_eq!(info.validate(), Ok(()), "{path}");
            assert_eq!(info.to_uri().unwrap(), path);
            assert_eq!(
                decode(&encode(std::slice::from_ref(&info)).unwrap()).unwrap(),
                [info]
            );
        }
        for path in [
            r"\",
            r"\\",
            r"\localhost",
            r"\\.",
            r"\\?",
            r"D:\localhost",
            "ftp://localhost",
        ] {
            let info = ConnectionInfo {
                protocol: Protocol::Smb,
                port: 445,
                unc_path: Some(path.into()),
                ..Default::default()
            };
            assert!(info.validate().is_err(), "{path}");
        }
    }

    #[test]
    fn round_trip_and_recovery_do_not_drop_trust() {
        let info = ConnectionInfo {
            host: "localhost".into(),
            trusted_cert_thumbprint: Some("A1".repeat(32)),
            trusted_host_key_fingerprint: Some("B2".repeat(32)),
            ..Default::default()
        };
        let rows = vec![info];
        let bytes = encode(&rows).unwrap();
        assert_eq!(decode(&bytes).unwrap(), rows);
        let (recovered, backup) = recover(Some(b"broken"), || Some(bytes.clone())).unwrap();
        assert_eq!(backup, LoadState::Recovered);
        assert_eq!(recovered, rows);
        assert!(recover(Some(b"broken"), || Some(b"broken".to_vec())).is_err());
        assert_eq!(
            recover(None, || None).unwrap(),
            (vec![], LoadState::Current)
        );
        assert!(!String::from_utf8(bytes).unwrap().contains("password"));
    }

    #[test]
    fn validation_and_ids() {
        let _language =
            crate::test_language::ProcessLanguage::set(crate::language::Lang::En, false);
        let mut info = ConnectionInfo::default();
        assert_eq!(info.validate(), Err("Host is required"));
        info.host = "host".into();
        info.username = "u\r\nPASS".into();
        assert!(info.validate().is_err());
        assert_eq!(info.id.len(), 32);
        assert_ne!(info.id, ConnectionInfo::default().id);
    }
    #[test]
    fn sftp_hook_key_arguments_are_metadata_only() {
        let info = ConnectionInfo::from_json(&json!({
            "protocol": "sftp", "host": "localhost", "auth": "key", "key": "D:/fixture/key.pem"
        }))
        .unwrap();
        assert_eq!(info.auth_method, AuthMethod::SshKey);
        assert_eq!(info.ssh_key_path.as_deref(), Some("D:/fixture/key.pem"));
        assert_eq!(info.port, 22);
        assert!(ConnectionInfo::from_json(&json!({
            "protocol": "sftp", "host": "localhost", "passphrase": ""
        }))
        .is_err());
    }
    #[test]
    fn usernames_are_escaped_as_authority_components() {
        let info = ConnectionInfo {
            protocol: Protocol::Ftp,
            host: "host".into(),
            port: 21,
            username: "user/name@example.test".into(),
            ..Default::default()
        };
        assert_eq!(
            info.to_uri().unwrap(),
            "ftp://user%2Fname%40example.test@host:21/"
        );
    }
    #[cfg(not(feature = "release"))]
    #[test]
    fn remote_json_is_one_unquoted_hook_token() {
        let raw = r#"OrielFolderDev.exe --test-hook ops=remote:connect:{"protocol":"ftp","host":"127.0.0.1","username":"a+b;c","remotePath":"/a+b;c"}+remote:state;no_watch"#;
        let cli =
            crate::cli::Cli::parse_command_line(&raw.encode_utf16().collect::<Vec<_>>(), &|_| None)
                .unwrap();
        let hook = cli.test_hook.unwrap();
        assert_eq!(hook.ops.len(), 2);
        assert_eq!(hook.ops[1], "remote:state");
        let value: Value =
            serde_json::from_str(hook.ops[0].strip_prefix("remote:connect:").unwrap()).unwrap();
        assert_eq!(value["username"], "a+b;c");
        assert!(hook.no_watch);
    }
}
