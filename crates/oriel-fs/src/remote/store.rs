//! Worker-only persistence. No legacy filenames or locations are probed.
use super::{
    secret::{protect, unprotect},
    RemoteError, Secret,
};
use oriel_core::{
    connections::{self, ConnectionInfo},
    location::VirtualLocation,
    paths::AppPaths,
};
use std::{
    cell::Cell,
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
};
use windows::{
    core::PCWSTR,
    Win32::Storage::FileSystem::{
        MoveFileExW, ReplaceFileW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
        REPLACE_FILE_FLAGS,
    },
};

pub(crate) fn local(path: &Path) -> Result<(), RemoteError> {
    if VirtualLocation::from_path(path).is_some() || !path.is_absolute() {
        Err(RemoteError::Store)
    } else {
        Ok(())
    }
}
pub(crate) fn writable(path: &Path) -> Result<(), RemoteError> {
    local(path)?;
    crate::route::write_gate(path).map_err(|_| RemoteError::Store)
}
pub(super) fn wide(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}
/// Same-directory temp + atomic replacement. A failed write never replaces the primary.
pub(super) fn atomic(path: &Path, bytes: &[u8], backup: bool) -> Result<(), RemoteError> {
    writable(path)?;
    let parent = path.parent().ok_or(RemoteError::Store)?;
    writable(parent)?;
    fs::create_dir_all(parent).map_err(|_| RemoteError::Store)?;
    let temp = path.with_extension(format!(
        "{}.tmp",
        path.extension().unwrap_or_default().to_string_lossy()
    ));
    let bak = path.with_extension(format!(
        "{}.bak",
        path.extension().unwrap_or_default().to_string_lossy()
    ));
    writable(&temp)?;
    writable(&bak)?;
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(&temp)
        .map_err(|_| RemoteError::Store)?;
    file.write_all(bytes)
        .and_then(|_| file.sync_all())
        .map_err(|_| RemoteError::Store)?;
    drop(file);
    let (p, t, b) = (wide(path), wide(&temp), wide(&bak));
    // SAFETY: all paths are terminated, same-volume local paths; no pointers retained.
    let result = unsafe {
        if path.try_exists().map_err(|_| RemoteError::Store)? {
            ReplaceFileW(
                PCWSTR(p.as_ptr()),
                PCWSTR(t.as_ptr()),
                if backup {
                    PCWSTR(b.as_ptr())
                } else {
                    PCWSTR::null()
                },
                REPLACE_FILE_FLAGS(0),
                None,
                None,
            )
        } else {
            MoveFileExW(
                PCWSTR(t.as_ptr()),
                PCWSTR(p.as_ptr()),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        }
    };
    result.map_err(|_| RemoteError::Store)
}
pub struct Store {
    connections: PathBuf,
    credentials: PathBuf,
    read_only: Cell<bool>,
    credentials_failed: Cell<bool>,
}
impl Store {
    /// Pure construction; callers start load after the first frame on the store worker.
    pub fn new(paths: &AppPaths) -> Self {
        Self {
            connections: paths.connections(),
            credentials: paths.credentials(),
            read_only: Cell::new(false),
            credentials_failed: Cell::new(false),
        }
    }
    pub fn read_only(&self) -> bool {
        self.read_only.get()
    }
    pub fn load(&self) -> Result<Vec<ConnectionInfo>, RemoteError> {
        local(&self.connections)?;
        let bak = self.connections.with_extension("json.bak");
        local(&bak)?;
        let read = |path: &Path| match fs::read(path) {
            Ok(b) => Ok(Some(b)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(_) => Err(RemoteError::Store),
        };
        let primary = read(&self.connections)?;
        let (rows, state) = connections::recover(primary.as_deref(), || {
            if self.read_only() {
                None
            } else {
                read(&bak).ok().flatten()
            }
        })
        .map_err(|_| RemoteError::Store)?;
        if state == connections::LoadState::ReadOnly {
            self.read_only.set(true);
        }
        if state == connections::LoadState::Recovered {
            atomic(
                &self.connections,
                &connections::encode(&rows).map_err(|_| RemoteError::Store)?,
                false,
            )?;
        }
        Ok(rows)
    }
    pub fn save(&self, rows: &[ConnectionInfo]) -> Result<(), RemoteError> {
        if self.read_only() {
            return Err(RemoteError::Store);
        }
        for row in rows {
            row.validate().map_err(|_| RemoteError::InvalidInput)?;
        }
        atomic(
            &self.connections,
            &connections::encode(rows).map_err(|_| RemoteError::Store)?,
            true,
        )
    }
    pub fn credential(&self, id: &str) -> Option<Secret> {
        self.read_credentials()?.remove(id)
    }
    pub fn set_credential(&self, id: &str, secret: Option<&Secret>) -> Result<(), RemoteError> {
        writable(&self.credentials)?;
        let mut rows = self.read_credentials().ok_or(RemoteError::Store)?;
        if let Some(secret) = secret.filter(|s| !s.is_empty()) {
            rows.insert(id.into(), secret.duplicate());
        } else {
            rows.remove(id);
        }
        if rows.is_empty() {
            return match fs::remove_file(&self.credentials) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(_) => Err(RemoteError::Store),
            };
        }
        // Length-delimited data avoids building non-wiping JSON string copies of secrets.
        let capacity = rows
            .iter()
            .try_fold(0usize, |n, (id, secret)| {
                n.checked_add(8)?
                    .checked_add(id.len())?
                    .checked_add(secret.expose().len())
            })
            .ok_or(RemoteError::Store)?;
        let mut bytes = Vec::with_capacity(capacity);
        for (id, secret) in rows {
            for part in [id.as_bytes(), secret.expose()] {
                let n = u32::try_from(part.len()).map_err(|_| RemoteError::Store)?;
                bytes.extend_from_slice(&n.to_le_bytes());
                bytes.extend_from_slice(part);
            }
        }
        let plaintext = Secret::from_bytes(bytes);
        let blob = protect(&plaintext)?;
        atomic(&self.credentials, blob.expose(), false)
    }
    fn read_credentials(&self) -> Option<BTreeMap<String, Secret>> {
        if self.credentials_failed.get() {
            return None;
        }
        let read = || -> Option<BTreeMap<String, Secret>> {
            local(&self.credentials).ok()?;
            let encrypted = match fs::read(&self.credentials) {
                Ok(bytes) => Secret::from_bytes(bytes),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Some(BTreeMap::new()),
                Err(_) => return None,
            };
            let decrypted = unprotect(encrypted.expose())?;
            let mut bytes = decrypted.expose();
            let mut rows = BTreeMap::new();
            fn part<'a>(bytes: &mut &'a [u8]) -> Option<&'a [u8]> {
                let (head, tail) = bytes.split_at_checked(4)?;
                let length = u32::from_le_bytes(head.try_into().ok()?) as usize;
                let (data, tail) = tail.split_at_checked(length)?;
                *bytes = tail;
                Some(data)
            }
            while !bytes.is_empty() {
                let id = std::str::from_utf8(part(&mut bytes)?).ok()?.to_owned();
                let value = part(&mut bytes)?;
                std::str::from_utf8(value).ok()?;
                rows.insert(id, Secret::from_bytes(value.to_vec()));
            }
            Some(rows)
        };
        let rows = read();
        if rows.is_none() {
            self.credentials_failed.set(true);
            oriel_core::log::warn(
                "Remote credential store unreadable. Changes disabled for this session.",
            );
        }
        rows
    }
}
#[cfg(test)]
pub(super) fn test_dir(name: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "oriel-fs-remote-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    writable(&root).unwrap();
    fs::create_dir(&root).unwrap();
    root
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unreadable_credentials_disable_changes_for_store_lifetime() {
        let paths = AppPaths::from_local_app_data(&test_dir("credentials"));
        let store = Store::new(&paths);
        let secret = Secret::new("fixture".into());
        store.set_credential("a", Some(&secret)).unwrap();
        store.set_credential("b", Some(&secret)).unwrap();
        fs::write(paths.credentials(), b"broken").unwrap();
        assert!(store.credential("a").is_none());
        assert!(store.set_credential("c", Some(&secret)).is_err());
        assert!(store.set_credential("a", None).is_err());
        assert_eq!(fs::read(paths.credentials()).unwrap(), b"broken");
        fs::remove_file(paths.credentials()).unwrap();
        assert!(store.set_credential("a", Some(&secret)).is_err());
    }

    #[test]
    fn unknown_protocol_keeps_readable_rows_and_both_files() {
        let paths = AppPaths::from_local_app_data(&test_dir("unknown"));
        let store = Store::new(&paths);
        let row = ConnectionInfo {
            host: "localhost".into(),
            ..Default::default()
        };
        let bytes = format!(r#"[{}, {{"protocol":"future"}}]"#, row.to_json());
        let backup = paths.connections().with_extension("json.bak");
        store.save(&[]).unwrap();
        fs::write(&backup, b"[]").unwrap();
        fs::write(paths.connections(), &bytes).unwrap();
        assert_eq!(store.load().unwrap(), [row]);
        assert!(store.save(&[]).is_err());
        assert_eq!(fs::read(paths.connections()).unwrap(), bytes.as_bytes());
        assert_eq!(fs::read(&backup).unwrap(), b"[]");
        // An inaccessible backup must not hide readable primary rows, either.
        use std::os::windows::fs::OpenOptionsExt;
        let _lock = OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&backup)
            .unwrap();
        assert_eq!(Store::new(&paths).load().unwrap().len(), 1);
    }

    #[test]
    fn atomic_backup_recovery_and_empty_credentials() {
        let root = test_dir("store");
        let paths = AppPaths::from_local_app_data(&root);
        let store = Store::new(&paths);
        writable(&paths.data).unwrap();
        fs::create_dir_all(&paths.data).unwrap();
        let legacy_connections = paths
            .data
            .join(oriel_core::identity::CURRENT.connections_file_name);
        let legacy_credentials = paths
            .data
            .join(oriel_core::identity::CURRENT.credentials_file_name);
        writable(&legacy_connections).unwrap();
        writable(&legacy_credentials).unwrap();
        fs::write(&legacy_connections, b"legacy sentinel").unwrap();
        fs::write(&legacy_credentials, b"legacy sentinel").unwrap();
        assert!(store.load().unwrap().is_empty());
        let row = ConnectionInfo {
            host: "localhost".into(),
            ..Default::default()
        };
        store.save(std::slice::from_ref(&row)).unwrap();
        store.save(&[]).unwrap();
        writable(&paths.connections()).unwrap();
        fs::write(paths.connections(), b"broken").unwrap();
        assert_eq!(store.load().unwrap(), std::slice::from_ref(&row));
        assert_eq!(
            connections::decode(&fs::read(paths.connections()).unwrap()).unwrap(),
            [row]
        );
        let secret = Secret::new("synthetic DPAPI fixture".into());
        store.set_credential("test", Some(&secret)).unwrap();
        assert!(
            store
                .credential("test")
                .is_some_and(|s| s.expose() == secret.expose()),
            "credential round trip failed"
        );
        store.set_credential("test", None).unwrap();
        assert!(!paths.credentials().exists());
        assert!(fs::read(&legacy_connections).unwrap() == b"legacy sentinel");
        assert!(fs::read(&legacy_credentials).unwrap() == b"legacy sentinel");
        // Only this exclusively-named test tree is removed.
        writable(&root).unwrap();
        fs::remove_dir_all(root).unwrap();
    }
}
