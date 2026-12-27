//! The folder with the icons taken from `.ico`, `.exe` and `.dll` files. Each
//! is a copy, so an icon stays when its source file is gone.
use crate::path_records;
use std::{
    collections::HashSet,
    fmt::{self, Write},
    fs, io,
    path::PathBuf,
};
use windows::Win32::Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE};

const EXTENSION: &str = ".ico";
const HASH_LENGTH: usize = 64;

/// The file name of a kept icon: the hash of its contents.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ImageName(String);

impl ImageName {
    /// `None` for any name this module does not give out, so that a damaged
    /// record can never point outside the folder.
    pub(super) fn parse(name: &str) -> Option<Self> {
        let hash = name.strip_suffix(EXTENSION)?;
        let valid = hash.len() == HASH_LENGTH
            && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        valid.then(|| Self(name.to_owned()))
    }

    fn of_contents(bytes: &[u8]) -> io::Result<Self> {
        let mut digest = [0; HASH_LENGTH / 2];
        // SAFETY: the SHA-256 pseudo-handle needs no release; both slices stay
        // valid through the synchronous call.
        unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, bytes, &mut digest) }
            .ok()
            .map_err(io::Error::other)?;
        let mut name = String::with_capacity(HASH_LENGTH + EXTENSION.len());
        for byte in digest {
            let _ = write!(name, "{byte:02x}");
        }
        name.push_str(EXTENSION);
        Ok(Self(name))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ImageName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

pub(super) struct ImageFolder(pub PathBuf);

impl ImageFolder {
    pub fn path_of(&self, image: &ImageName) -> PathBuf {
        self.0.join(image.as_str())
    }

    /// Keeps a copy of an icon. The same contents are kept only once.
    pub fn add(&self, ico: &[u8]) -> io::Result<ImageName> {
        let name = ImageName::of_contents(ico)?;
        let path = self.path_of(&name);
        // Compare the contents, so that a damaged copy is repaired.
        if fs::read(&path).ok().as_deref() != Some(ico) {
            path_records::replace_contents(&path, ico)?;
        }
        Ok(name)
    }

    /// Deletes the icons nobody uses any more. One that cannot be deleted now
    /// is tried again after the next change.
    pub fn remove_unused(&self, used: &HashSet<&ImageName>) {
        let Ok(files) = fs::read_dir(&self.0) else {
            return;
        };
        for file in files.flatten() {
            let name = file.file_name();
            let image = name.to_str().and_then(ImageName::parse);
            if image.is_some_and(|image| !used.contains(&image)) {
                let _ = fs::remove_file(file.path());
            }
        }
    }
}
