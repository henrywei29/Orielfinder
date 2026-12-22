use std::fmt;

/// The six local/UNC folder error states from spec 03/13. Cancellation is not an error.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ErrorKind {
    AccessDenied,
    PathTooLong,
    FolderNotFound,
    NetworkPathNotFound,
    NetworkDisconnected,
    ServerNoAnswer,
    LoadFailed,
    ProviderUnavailable,
    ConnectionNotFound,
    RemoteNotBuiltYet,
    RemoteAuthentication,
    RemoteKeyNotFound,
    RemoteKeyPassphrase,
    RemoteKeyUnsupported,
    RemoteKeyInvalid,
    RemoteKeyAuthentication,
    RemoteCannotConnect,
    RemoteTimeout,
    RemoteTls,
    RemoteFingerprintChanged,
    RemoteFailed,
    ArchiveCorrupt,
    ArchiveEncrypted,
    ArchiveTooLarge,
    ArchiveLocked,
    ArchiveUnsupported,
    ArchiveMissingVolume,
    ArchiveDiskFull,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FsError {
    pub kind: ErrorKind,
    /// Unmodified Win32 error code, for the caller's log.
    pub raw_code: u32,
}

impl FsError {
    pub fn from_win32(raw_code: u32, network: bool) -> Self {
        let kind = match raw_code {
            5 | 65 => ErrorKind::AccessDenied,
            206 => ErrorKind::PathTooLong,
            2 | 3 | 67 if network => ErrorKind::NetworkPathNotFound,
            2 | 3 | 267 => ErrorKind::FolderNotFound,
            53 | 54 | 55 | 59 | 64 | 121 | 1201 | 1222 | 1231 | 1232 | 1326 | 2250 => {
                ErrorKind::NetworkDisconnected
            }
            _ => ErrorKind::LoadFailed,
        };
        Self { kind, raw_code }
    }

    pub(crate) fn windows(error: windows::core::Error, network: bool) -> Self {
        Self::from_win32(error.code().0 as u32 & 0xffff, network)
    }
}

impl fmt::Display for FsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?} (Win32 {})", self.kind, self.raw_code)
    }
}

impl std::error::Error for FsError {}
