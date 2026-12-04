//! Virtual sources use the same entries as local enumeration. A provider returns
//! immediate child names (one component), FILETIME timestamps and file attributes.
use crate::{CancellationToken, FolderListing, FsError, LoadOptions};
use oriel_core::location::{LocationKind, VirtualLocation};
use std::{
    collections::HashMap,
    sync::{Arc, OnceLock, RwLock},
};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Capabilities {
    pub read_only: bool,
    pub watcher: bool,
    pub folder_size: bool,
    pub child_counts: bool,
    pub shell_icons_thumbnails: bool,
    pub shell_menu: bool,
    pub preview: bool,
    pub rename: bool,
    pub delete: bool,
    pub new: bool,
}
impl Capabilities {
    pub fn for_kind(kind: LocationKind) -> Self {
        Self {
            read_only: matches!(
                kind,
                LocationKind::Archive | LocationKind::Server | LocationKind::Wsl
            ),
            ..Default::default()
        }
    }
}
pub trait Provider: Send + Sync {
    /// A pure in-memory query, safe on the UI thread.
    fn capabilities(&self, location: &VirtualLocation) -> Capabilities {
        Capabilities::for_kind(location.kind())
    }
    /// Worker only. None means cancelled. FsError.kind is the localized message key.
    fn list(
        &self,
        location: &VirtualLocation,
        options: LoadOptions,
        cancel: &CancellationToken,
        generation: u64,
    ) -> Result<Option<FolderListing>, FsError>;
}
#[derive(Default)]
pub struct Registry(RwLock<HashMap<LocationKind, Arc<dyn Provider>>>);
impl Registry {
    pub fn shared() -> &'static Self {
        static REGISTRY: OnceLock<Registry> = OnceLock::new();
        REGISTRY.get_or_init(Self::default)
    }
    pub fn register(&self, kind: LocationKind, provider: Arc<dyn Provider>) {
        self.0
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(kind, provider);
    }
    pub fn get(&self, kind: LocationKind) -> Option<Arc<dyn Provider>> {
        self.0
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(&kind)
            .cloned()
    }
    pub fn capabilities(&self, l: &VirtualLocation) -> Capabilities {
        self.get(l.kind())
            .map_or_else(|| Capabilities::for_kind(l.kind()), |p| p.capabilities(l))
    }
    pub fn list(
        &self,
        l: &VirtualLocation,
        opts: LoadOptions,
        cancel: &CancellationToken,
        generation: u64,
    ) -> Result<Option<FolderListing>, FsError> {
        if matches!(l.kind(), LocationKind::Server | LocationKind::Wsl) {
            crate::network::ensure_registered();
        }
        let p = self.get(l.kind()).ok_or(FsError {
            kind: crate::ErrorKind::ProviderUnavailable,
            raw_code: 0,
        })?;
        let Some(mut listing) = p.list(l, opts, cancel, generation)? else {
            return Ok(None);
        };
        if cancel.is_cancelled() {
            return Ok(None);
        }
        if listing
            .entries
            .iter()
            .any(|e| l.child(&e.name_string()).is_none())
        {
            return Err(FsError::from_win32(123, false));
        }
        listing
            .entries
            .retain(|e| opts.show_hidden || !e.is_hidden());
        crate::sort_entries(&mut listing.entries, opts.sort)?;
        Ok(Some(listing))
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteRefusal {
    ArchiveReadOnly,
    RootReadOnly,
    Unsupported,
}
/// Remote writes require a connected operation backend. Other virtual roots stay read-only.
pub fn write_gate(path: &std::path::Path) -> Result<(), WriteRefusal> {
    let Some(l) = VirtualLocation::from_path(path) else {
        return Ok(());
    };
    provider_write(l.kind(), Registry::shared().capabilities(&l))
}
fn provider_write(kind: LocationKind, caps: Capabilities) -> Result<(), WriteRefusal> {
    if matches!(
        kind,
        LocationKind::Ftp | LocationKind::Ftps | LocationKind::Sftp
    ) && !caps.read_only
        && caps.rename
        && caps.delete
        && caps.new
    {
        return Ok(());
    }
    Err(if caps.read_only {
        if kind == LocationKind::Archive {
            WriteRefusal::ArchiveReadOnly
        } else {
            WriteRefusal::RootReadOnly
        }
    } else {
        WriteRefusal::Unsupported
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn refusal_table() {
        use LocationKind::*;
        use WriteRefusal::*;
        for (path, expected) in [
            (r"D:\work", Ok(())),
            (r"\\server\share", Ok(())),
            (r"archive://D:\a.zip/x", Err(ArchiveReadOnly)),
            (r"\\server", Err(RootReadOnly)),
            (r"\\wsl.localhost", Err(RootReadOnly)),
            ("ftp://user@host/dir", Err(Unsupported)),
            ("ftps://user@host/dir", Err(Unsupported)),
            ("sftp://user@host/dir", Err(Unsupported)),
        ] {
            assert_eq!(write_gate(std::path::Path::new(path)), expected);
        }
        for (k, err) in [
            (Archive, ArchiveReadOnly),
            (Wsl, RootReadOnly),
            (Server, RootReadOnly),
            (Ftp, Unsupported),
            (Ftps, Unsupported),
            (Sftp, Unsupported),
            (DevFake, Unsupported),
        ] {
            assert_eq!(provider_write(k, Capabilities::for_kind(k)), Err(err));
        }
        assert_eq!(
            provider_write(
                DevFake,
                Capabilities {
                    read_only: true,
                    ..Default::default()
                }
            ),
            Err(RootReadOnly)
        );
    }
}
