use oriel_core::catalogue::{current, Key};
use std::{fmt, io};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FingerprintKind {
    TlsCertificate,
    SshHostKey,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RemoteError {
    Cancelled,
    ConnectionNotFound,
    NotBuiltYet,
    AccessDenied,
    Authentication,
    KeyNotSpecified,
    KeyNotFound,
    KeyPassphrase,
    KeyUnsupported,
    KeyInvalid,
    KeyAuthentication,
    NoSuchFile,
    Refused,
    Timeout,
    Dns,
    Tls,
    Disconnected,
    ConnectionFailed,
    InvalidInput,
    Store,
    FingerprintChanged {
        kind: FingerprintKind,
        old: String,
        new: String,
    },
}
impl RemoteError {
    pub fn key(&self) -> &'static str {
        match self {
            Self::ConnectionNotFound => "Error_ConnectionNotFound",
            Self::AccessDenied => "Error_AccessDenied",
            Self::Authentication => "Error_AuthFailed",
            Self::KeyNotSpecified => "Error_SshKeyNotSpecified",
            Self::KeyNotFound => "Error_SshKeyNotFound",
            Self::KeyPassphrase => "Error_SshKeyPassphrase",
            Self::KeyUnsupported => "Error_SshKeyUnsupported",
            Self::KeyInvalid => "Error_SshKeyInvalid",
            Self::KeyAuthentication => "Error_SshKeyAuthFailed",
            Self::NoSuchFile => "Error_FolderNotFoundGeneric",
            Self::Timeout => "Error_Timeout",
            Self::Dns | Self::Refused => "Error_CannotConnect",
            Self::Tls => "Error_TlsFailure",
            Self::FingerprintChanged { .. } => "Error_FingerprintChanged",
            Self::NotBuiltYet => "Error_RemoteNotBuiltYet",
            Self::Disconnected => "Error_Disconnected",
            _ => "Error_ConnectionFailed",
        }
    }
    pub fn text(&self) -> &'static str {
        match self {
            Self::ConnectionNotFound => current(Key::Ui_strings_folder_error_1),
            Self::NotBuiltYet => current(Key::Text_error_1),
            Self::AccessDenied => current(Key::Error_AccessDenied),
            Self::Authentication => current(Key::Text_error_2),
            Self::KeyNotSpecified => current(Key::Text_error_3),
            Self::KeyNotFound => current(Key::Text_error_4),
            Self::KeyPassphrase => current(Key::Text_error_5),
            Self::KeyUnsupported => current(Key::Text_error_6),
            Self::KeyInvalid => current(Key::Text_error_7),
            Self::KeyAuthentication => current(Key::Text_error_8),
            Self::NoSuchFile => current(Key::Text_error_9),
            Self::Refused => current(Key::Text_error_10),
            Self::Timeout => current(Key::Ui_strings_folder_error_10),
            Self::Dns => current(Key::Text_error_11),
            Self::Tls => current(Key::Text_error_12),
            Self::Disconnected => current(Key::Error_Disconnected),
            Self::FingerprintChanged { .. } => current(Key::Text_error_13),
            Self::Cancelled => current(Key::Text_error_14),
            Self::InvalidInput => current(Key::Text_error_15),
            Self::Store => current(Key::Text_error_16),
            Self::ConnectionFailed => current(Key::Ui_strings_folder_error_13),
        }
    }
    pub fn from_io(e: &io::Error) -> Self {
        match e.kind() {
            io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => Self::Timeout,
            io::ErrorKind::ConnectionRefused => Self::Refused,
            io::ErrorKind::PermissionDenied => Self::AccessDenied,
            io::ErrorKind::NotFound => Self::NoSuchFile,
            io::ErrorKind::ConnectionAborted
            | io::ErrorKind::ConnectionReset
            | io::ErrorKind::BrokenPipe
            | io::ErrorKind::UnexpectedEof => Self::Disconnected,
            _ => Self::ConnectionFailed,
        }
    }
    pub(crate) fn fs_error(&self) -> crate::FsError {
        use crate::ErrorKind as E;
        crate::FsError {
            raw_code: 0,
            kind: match self {
                Self::ConnectionNotFound => E::ConnectionNotFound,
                Self::NotBuiltYet => E::RemoteNotBuiltYet,
                Self::AccessDenied => E::AccessDenied,
                Self::Authentication => E::RemoteAuthentication,
                Self::KeyNotSpecified | Self::KeyNotFound => E::RemoteKeyNotFound,
                Self::KeyPassphrase => E::RemoteKeyPassphrase,
                Self::KeyUnsupported => E::RemoteKeyUnsupported,
                Self::KeyInvalid => E::RemoteKeyInvalid,
                Self::KeyAuthentication => E::RemoteKeyAuthentication,
                Self::NoSuchFile => E::FolderNotFound,
                Self::Refused | Self::Dns => E::RemoteCannotConnect,
                Self::Timeout => E::RemoteTimeout,
                Self::Tls => E::RemoteTls,
                Self::FingerprintChanged { .. } => E::RemoteFingerprintChanged,
                Self::Disconnected => E::NetworkDisconnected,
                _ => E::RemoteFailed,
            },
        }
    }
}
impl fmt::Display for RemoteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.text())
    }
}
impl std::error::Error for RemoteError {}

/// Classify untrusted server text, then discard it. It is never exposed to diagnostics.
pub fn classify(message: &str, code: Option<u32>) -> RemoteError {
    let m = message.to_ascii_lowercase();
    // Permission errors must precede authentication (#6).
    if code == Some(550)
        || [
            "permission denied",
            "access denied",
            "not enough privileges",
        ]
        .iter()
        .any(|s| m.contains(s))
    {
        RemoteError::AccessDenied
    } else if m.contains("no such file") || m.contains("no such directory") {
        RemoteError::NoSuchFile
    } else if m.contains("passphrase") || m.contains("key is encrypted") {
        RemoteError::KeyPassphrase
    } else if m.contains("unsupported key") || m.contains("unsupported ssh key") {
        RemoteError::KeyUnsupported
    } else if code == Some(530)
        || [
            "authentication",
            "not logged in",
            "login incorrect",
            "password",
        ]
        .iter()
        .any(|s| m.contains(s))
    {
        RemoteError::Authentication
    } else if m.contains("timed out") || m.contains("timeout") {
        RemoteError::Timeout
    } else if m.contains("no such host") || m.contains("name resolution") {
        RemoteError::Dns
    } else if m.contains("refused") || m.contains("unreachable") {
        RemoteError::Refused
    } else if m.contains("tls") || m.contains("ssl") || m.contains("certificate") {
        RemoteError::Tls
    } else if m.contains("disconnected") || m.contains("not connected") {
        RemoteError::Disconnected
    } else {
        RemoteError::ConnectionFailed
    }
}

pub fn check_trust(
    kind: FingerprintKind,
    trusted: Option<&str>,
    actual: &str,
) -> Result<(), RemoteError> {
    if let Some(old) = trusted.filter(|s| !s.is_empty()) {
        if !old.eq_ignore_ascii_case(actual) {
            return Err(RemoteError::FingerprintChanged {
                kind,
                old: old.into(),
                new: actual.into(),
            });
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn classification_order() {
        for (message, code, expected) in [
            ("Permission denied", None, RemoteError::AccessDenied),
            (
                "550 Not enough privileges.",
                Some(550),
                RemoteError::AccessDenied,
            ),
            (
                "530 Authentication failed",
                Some(530),
                RemoteError::Authentication,
            ),
            ("Connection refused", None, RemoteError::Refused),
            ("timed out", None, RemoteError::Timeout),
            ("No such host", None, RemoteError::Dns),
            ("TLS handshake failed", None, RemoteError::Tls),
        ] {
            assert_eq!(classify(message, code), expected);
        }
    }
    #[test]
    fn tofu_first_same_and_changed() {
        let kind = FingerprintKind::TlsCertificate;
        assert_eq!(check_trust(kind, None, "AB"), Ok(()));
        assert_eq!(check_trust(kind, Some("ab"), "AB"), Ok(()));
        assert!(
            matches!(check_trust(kind, Some("AA"), "BB"), Err(RemoteError::FingerprintChanged { old, new, .. }) if old == "AA" && new == "BB")
        );
    }
    #[test]
    fn ssh_host_key_tofu_and_error_rows() {
        let kind = FingerprintKind::SshHostKey;
        assert_eq!(check_trust(kind, None, "AA"), Ok(()));
        assert_eq!(check_trust(kind, Some("aa"), "AA"), Ok(()));
        assert_eq!(
            check_trust(kind, Some("AA"), "BB"),
            Err(RemoteError::FingerprintChanged {
                kind,
                old: "AA".into(),
                new: "BB".into()
            })
        );
        for (message, expected) in [
            (
                "Permission denied (password authentication)",
                RemoteError::AccessDenied,
            ),
            ("No such file", RemoteError::NoSuchFile),
            ("Incorrect passphrase", RemoteError::KeyPassphrase),
            ("Unsupported key type", RemoteError::KeyUnsupported),
        ] {
            assert_eq!(classify(message, None), expected);
        }
        assert_ne!(
            RemoteError::KeyPassphrase.key(),
            RemoteError::Authentication.key()
        );
        assert!(!RemoteError::KeyPassphrase
            .text()
            .contains(current(Key::AuthPassword)));
    }
}
