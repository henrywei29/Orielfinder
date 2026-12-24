//! Cloud registration and attribute-only sync state. Detection is blocking and
//! belongs exclusively on a worker, after the first painted frame.
mod native;
use oriel_core::location::VirtualLocation;
use std::path::{Path, PathBuf};

pub use oriel_preview::RECALL_ATTRIBUTES;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloudState {
    CloudOnly,
    AlwaysAvailable,
    Synced,
}

pub fn state(attributes: u32) -> Option<CloudState> {
    if attributes & RECALL_ATTRIBUTES != 0 {
        Some(CloudState::CloudOnly)
    } else if attributes & 0x0018_0000 == 0x0018_0000 {
        // OneDrive-excluded desktop.ini / .lnk files can carry both flags.
        None
    } else if attributes & 0x0008_0000 != 0 {
        Some(CloudState::AlwaysAvailable)
    } else {
        Some(CloudState::Synced)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    SyncRootManager,
    NavigationPane,
    Provider,
    Injected,
}
impl Layer {
    pub fn name(self) -> &'static str {
        match self {
            Self::SyncRootManager => "SyncRootManager",
            Self::NavigationPane => "NavigationPane",
            Self::Provider => "Provider",
            Self::Injected => "Injected",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloudRoot {
    pub path: PathBuf,
    pub label: String,
    pub layer: Layer,
}
impl CloudRoot {
    pub fn new(path: PathBuf, label: String, layer: Layer) -> Self {
        Self { path, label, layer }
    }
}

fn normalized(path: &Path) -> String {
    let text = path.to_string_lossy().replace('/', "\\");
    let text = text.strip_prefix(r"\\?\").unwrap_or(&text);
    text.trim_end_matches('\\').to_lowercase()
}
fn local_path(path: &Path) -> bool {
    VirtualLocation::from_path(path).is_none()
        && crate::is_local_drive_path(Path::new(&path.to_string_lossy().replace('/', "\\")))
}

#[derive(Clone, Debug, Default)]
pub struct RootSet {
    pub roots: Vec<CloudRoot>,
    /// §5.2 fallback, discovered once on the worker even if not registered.
    pub one_drive: Option<PathBuf>,
    prefixes: Vec<String>,
}
impl RootSet {
    pub fn new(roots: Vec<CloudRoot>, physical: &[PathBuf], one_drive: Option<PathBuf>) -> Self {
        let drives: Vec<_> = physical.iter().map(|p| normalized(p)).collect();
        let mut result = Self::default();
        for mut root in roots {
            if !local_path(&root.path) {
                continue;
            }
            let key = normalized(&root.path);
            if key.is_empty() || drives.contains(&key) || result.prefixes.contains(&key) {
                continue;
            }
            // Keep a readable path, normalize separators/trailing separators without I/O.
            root.path = PathBuf::from(
                root.path
                    .to_string_lossy()
                    .replace('/', "\\")
                    .trim_end_matches('\\'),
            );
            result.prefixes.push(key);
            result.roots.push(root);
        }
        if let Some(path) = one_drive.filter(|p| local_path(p)) {
            let key = normalized(&path);
            if !drives.contains(&key) && !result.prefixes.contains(&key) {
                result.prefixes.push(key);
            }
            result.one_drive = Some(path);
        }
        result
    }
    pub fn is_root(&self, path: &Path) -> bool {
        self.prefixes.contains(&normalized(path))
    }

    /// One pure string classification per listing; never call this per row/frame.
    pub fn contains(&self, folder: &Path) -> bool {
        if !local_path(folder) {
            return false;
        }
        let key = normalized(folder);
        self.prefixes.iter().any(|root| {
            key == *root
                || key
                    .strip_prefix(root)
                    .is_some_and(|rest| rest.starts_with('\\'))
        })
    }
}

pub use native::{detect, detect_with, RegistryRoots, Sources};

#[cfg(test)]
#[path = "cloud/tests.rs"]
mod tests;
