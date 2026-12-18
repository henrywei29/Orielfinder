//! Transfer workers publish only complete files. Journal transactions hold no
//! network handles or UI locks. An exclusive, delete-on-close lease distinguishes
//! abandoned parts from uploads still owned by another window or Dev instance.
use super::{check_path, store, RemoteError, Session, Table};
use crate::CancellationToken;
use oriel_core::{
    json::{self, json, Value},
    location::VirtualLocation,
};
use std::{
    fs::{self, File, OpenOptions},
    io,
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};
use windows::{
    core::PCWSTR,
    Win32::Storage::FileSystem::{
        MoveFileExW, FILE_FLAG_DELETE_ON_CLOSE, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    },
};

pub const PART_MARKER: &str = ".oriel-part-";
const DIGITS: usize = 16;
const JOURNAL: &str = "transfers-pending.json";

pub fn is_part(name: &[u16]) -> bool {
    let n = PART_MARKER.len() + DIGITS;
    name.len() > n
        && name[name.len() - n] == b'.' as u16
        && name[name.len() - n..name.len() - DIGITS]
            .iter()
            .copied()
            .eq(PART_MARKER.encode_utf16())
        && name[name.len() - DIGITS..]
            .iter()
            .all(|&c| c <= 127 && (c as u8).is_ascii_hexdigit())
}

pub fn publish_download(part: &Path, target: &Path, replace: bool) -> io::Result<()> {
    let (src, dst) = (store::wide(part), store::wide(target));
    let mut flags = MOVEFILE_WRITE_THROUGH;
    if replace {
        flags |= MOVEFILE_REPLACE_EXISTING;
    }
    // SAFETY: both terminated buffers live until this synchronous move returns.
    unsafe { MoveFileExW(PCWSTR(src.as_ptr()), PCWSTR(dst.as_ptr()), flags) }
        .map_err(io::Error::from)
}

fn load(path: &Path) -> io::Result<Vec<Value>> {
    match fs::read(path) {
        Ok(bytes) => Ok(json::from_slice(&bytes).unwrap_or_default()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

pub struct Pending {
    path: PathBuf,
    row: Value,
    _lease: File,
}
impl Pending {
    fn acquire(data: &Path, row: Value) -> io::Result<Self> {
        let path = row["path"].as_str().ok_or(io::ErrorKind::InvalidData)?;
        let name = path.rsplit(['/', '\\']).next().unwrap_or_default();
        if !is_part(&name.encode_utf16().collect::<Vec<_>>()) || path.contains('\0') {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let id = &name[name.len() - DIGITS..];
        let lease = OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .custom_flags(FILE_FLAG_DELETE_ON_CLOSE.0)
            .open(data.join(format!("transfer-{id}.lock")))?;
        Ok(Self {
            path: data.join(JOURNAL),
            row,
            _lease: lease,
        })
    }

    fn update(&self, add: bool) -> io::Result<()> {
        let lock = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.path.with_extension("lock"))?;
        lock.lock()?;
        let mut rows = load(&self.path)?;
        if add {
            rows.push(self.row.clone());
        } else {
            rows.retain(|v| v != &self.row);
        }
        store::atomic(&self.path, &json::to_vec(&rows)?, false)
            .map_err(|_| io::Error::other("cannot save transfer journal"))
    }

    pub fn completed(self) -> io::Result<()> {
        self.update(false)
    }
}

impl Table {
    pub fn register_part(&self, part: &Path) -> io::Result<Pending> {
        store::writable(&self.data).map_err(|_| io::ErrorKind::InvalidInput)?;
        fs::create_dir_all(&self.data)?;
        let row = if let Some(location) = VirtualLocation::from_path(part) {
            let connection = self
                .get(&location.identity())
                .ok_or(io::ErrorKind::NotConnected)?;
            let prefix = connection
                .info()
                .prefix()
                .map_err(|_| io::ErrorKind::InvalidInput)?;
            json!({"connection": prefix, "path": location.remote_path().ok_or(io::ErrorKind::InvalidInput)?})
        } else {
            store::writable(part).map_err(|_| io::ErrorKind::InvalidInput)?;
            json!({"path":part.to_str().ok_or(io::ErrorKind::InvalidInput)?})
        };
        let entry = Pending::acquire(&self.data, row)?;
        entry.update(true)?;
        Ok(entry)
    }
}

pub(super) fn recover_local(data: &Path) {
    for row in load(&data.join(JOURNAL)).unwrap_or_default() {
        if row.get("connection").is_some() {
            continue;
        }
        let Ok(part) = Pending::acquire(data, row) else {
            continue;
        };
        let path = Path::new(part.row["path"].as_str().unwrap_or_default());
        if path
            .file_name()
            .is_none_or(|name| name.to_string_lossy().contains(':'))
            || store::writable(path).is_err()
            || path
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            continue;
        }
        if fs::remove_file(path).map_or_else(|e| e.kind() == io::ErrorKind::NotFound, |()| true) {
            let _ = part.completed();
        }
    }
}

pub(super) fn recover_remote(
    data: &Path,
    prefix: &str,
    session: &mut dyn Session,
    stop: &CancellationToken,
) {
    for row in load(&data.join(JOURNAL)).unwrap_or_default() {
        if stop.is_cancelled() {
            break;
        }
        if row["connection"].as_str() != Some(prefix) {
            continue;
        }
        let Ok(part) = Pending::acquire(data, row) else {
            continue;
        };
        let path = part.row["path"].as_str().unwrap_or_default();
        if check_path(path, stop).is_err() {
            continue;
        }
        // FTP 550 is ambiguous. Confirm absence before retiring a failed DELE.
        if matches!(
            session.remove_partial(path, stop),
            Ok(()) | Err(RemoteError::NoSuchFile)
        ) || matches!(session.stat(path, stop), Ok(None))
        {
            let _ = part.completed();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn abandoned_download_is_recovered_but_live_and_unregistered_files_survive() {
        let root_guard = oriel_core::test_root::TestDir::new("tmp", "pending");
        let root = root_guard.path().to_owned();
        let table = Table::with_data_dir(root.clone());
        let target = root.join("example");
        let path = root.join("example.oriel-part-1122334455667788");
        let other = root.join("other.oriel-part-0101010101010101");
        let journal = root.join(JOURNAL);
        let pending = table.register_part(&path).unwrap();
        assert!(!path.exists());
        fs::write(&path, b"part").unwrap();
        fs::write(&other, b"unregistered").unwrap();
        let visible = crate::read_folder(&root, true, &CancellationToken::default())
            .unwrap()
            .unwrap();
        assert!(visible.entries.iter().all(|e| !is_part(e.name())));
        recover_local(&root);
        assert!(path.exists());
        drop(pending);
        assert!(!target.exists());
        assert_eq!(load(&journal).unwrap().len(), 1);
        recover_local(&root);
        assert!(!path.exists() && other.exists());
        assert!(load(&journal).unwrap().is_empty());
        fs::write(&target, b"old").unwrap();
        fs::write(&journal, b"{").unwrap();
        recover_local(&root);
        fs::write(&journal, json!([{"path":target}]).to_string()).unwrap();
        recover_local(&root);
        assert_eq!(fs::read(&target).unwrap(), b"old");
        fs::write(&path, b"complete").unwrap();
        assert!(publish_download(&path, &target, false).is_err());
        publish_download(&path, &target, true).unwrap();
        assert_eq!(fs::read(target).unwrap(), b"complete");
        assert!(!path.exists());
    }
}
