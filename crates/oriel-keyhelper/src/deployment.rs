//! Read-only installation checks shared by the hub worker and the helper.
#[path = "deployment/scheduler.rs"]
pub mod scheduler;
#[path = "deployment/security.rs"]
pub mod security;

use std::{
    fs::{File, OpenOptions},
    io::Read,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
};
use windows::{
    core::{Error, Result},
    Win32::{
        Foundation::{E_ACCESSDENIED, HANDLE},
        Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE},
        Storage::FileSystem::{GetFinalPathNameByHandleW, FILE_NAME_NORMALIZED, FILE_SHARE_READ},
        System::Com::CoTaskMemFree,
        UI::Shell::{FOLDERID_ProgramFiles, SHGetKnownFolderPath, KF_FLAG_DEFAULT},
    },
};

pub const PRODUCT: &str = if cfg!(feature = "release") {
    "OrielFolder"
} else {
    "OrielFolderDev"
};
pub const VERSION: u32 = 1;

pub fn require(ok: bool) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err(E_ACCESSDENIED.into())
    }
}

pub fn digest(bytes: &[u8]) -> Result<String> {
    let mut hash = [0u8; 32];
    require(bytes.len() <= u32::MAX as usize)?;
    // SAFETY: the CNG pseudo-handle is borrowed and both slices live through the call.
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, bytes, &mut hash).ok()? };
    Ok(hash.iter().map(|b| format!("{b:02X}")).collect())
}

pub fn valid_hash(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn verify(bytes: &[u8], expected: &str) -> Result<()> {
    require(valid_hash(expected) && digest(bytes)? == expected)
}

pub fn locked(path: &Path) -> Result<File> {
    Ok(OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .open(path)?)
}

pub fn contents(file: &File) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    file.take(64 * 1024 * 1024 + 1).read_to_end(&mut bytes)?;
    require(!bytes.is_empty() && bytes.len() <= 64 * 1024 * 1024)?;
    Ok(bytes)
}

pub fn final_path(file: &File) -> Result<PathBuf> {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt};
    let mut path = vec![0; 32768];
    // SAFETY: file owns the handle; the binding passes the actual slice length.
    let len = unsafe {
        GetFinalPathNameByHandleW(
            HANDLE(file.as_raw_handle()),
            &mut path,
            FILE_NAME_NORMALIZED,
        )
    } as usize;
    require(len > 0 && len < path.len())?;
    let path = OsString::from_wide(&path[..len]);
    let path = path
        .to_str()
        .and_then(|s| s.strip_prefix(r"\\?\"))
        .ok_or_else(Error::empty)?;
    require(path.as_bytes().get(1..3) == Some(b":\\") && !path[2..].contains([':', '%']))?;
    Ok(path.into())
}

pub struct Location {
    pub sid: String,
    pub name: String,
    pub dir: PathBuf,
    pub exe: PathBuf,
}

impl Location {
    pub fn current() -> Result<Self> {
        // SAFETY: the returned known folder string is copied before CoTaskMemFree.
        let root = unsafe {
            let raw = SHGetKnownFolderPath(&FOLDERID_ProgramFiles, KF_FLAG_DEFAULT, None)?;
            let path = raw.to_string();
            CoTaskMemFree(Some(raw.0.cast()));
            PathBuf::from(path?)
        };
        require(root.is_absolute() && !root.to_string_lossy().contains('%'))?;
        security::check_root(&root)?;
        Ok(Self::new(&root, PRODUCT, security::current_sid()?))
    }

    fn new(root: &Path, product: &str, sid: String) -> Self {
        let name = format!("{product}.KeyHelper-{sid}");
        let dir = root.join(&name);
        let exe = dir.join("KeyHelper.exe");
        Self {
            sid,
            name,
            dir,
            exe,
        }
    }

    pub fn snapshot(&self, task: Option<Task>) -> Result<Snapshot> {
        let dir = security::check_path(&self.dir, true)?;
        let file = if dir && security::check_path(&self.exe, false)? {
            Some(contents(&locked(&self.exe)?)?)
        } else {
            None
        };
        Ok(Snapshot { dir, file, task })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Task {
    pub version: u32,
    pub hash: String,
    pub enabled: bool,
}

pub struct Snapshot {
    pub dir: bool,
    pub file: Option<Vec<u8>>,
    pub task: Option<Task>,
}

impl Snapshot {
    pub fn present(&self) -> bool {
        self.dir || self.task.is_some() || self.file.is_some()
    }

    pub fn active(&self) -> bool {
        match (&self.task, &self.file) {
            (Some(task), Some(bytes)) => {
                self.dir
                    && task.enabled
                    && task.version == VERSION
                    && verify(bytes, &task.hash).is_ok()
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_and_channel_have_no_shared_cleanup_paths() {
        let root = Path::new(r"D:\fixture");
        let first = Location::new(root, "OrielFolderDev", "S-1-5-21-1".into());
        for other in [
            Location::new(root, "OrielFolderDev", "S-1-5-21-2".into()),
            Location::new(root, "OrielFolder", first.sid.clone()),
        ] {
            assert_ne!(first.name, other.name);
            assert!(!other.exe.starts_with(&first.dir));
        }
    }
}
