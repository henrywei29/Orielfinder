//! Identity-scoped local data paths; construction does not create directories.

use std::{env, fs, io, path::PathBuf};

use crate::identity;

#[derive(Clone)]
pub struct AppPaths {
    pub data: PathBuf,
}

impl AppPaths {
    pub fn new() -> io::Result<Self> {
        let base = env::var_os("LOCALAPPDATA")
            .filter(|v| !v.is_empty())
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "LOCALAPPDATA is not set"))?;
        Ok(Self::from_local_app_data(base))
    }

    /// Supply a local-app-data root explicitly for tests, without changing the environment.
    pub fn from_local_app_data(base: impl Into<PathBuf>) -> Self {
        Self {
            data: base.into().join(identity::CURRENT.data_dir_name),
        }
    }

    pub fn logs(&self) -> PathBuf {
        self.data.join("logs")
    }

    pub fn dumps(&self) -> PathBuf {
        self.data.join("dumps")
    }

    pub fn settings(&self) -> PathBuf {
        self.data.join("settings.json")
    }

    pub fn favorites_snapshot(&self) -> PathBuf {
        self.data
            .join(identity::CURRENT.favorites_snapshot_file_name)
    }

    pub fn name_index(&self) -> PathBuf {
        self.data.join(identity::CURRENT.name_index_file_name)
    }

    /// The folder with one file for each index beside the main one.
    pub fn other_name_indexes(&self) -> PathBuf {
        self.data
            .join(identity::CURRENT.other_name_indexes_dir_name)
    }

    pub fn folder_tags(&self) -> PathBuf {
        self.data.join(identity::CURRENT.folder_tags_file_name)
    }

    pub fn folder_icons(&self) -> PathBuf {
        self.data.join(identity::CURRENT.folder_icons_file_name)
    }

    /// Icons taken from `.ico`, `.exe` and `.dll` files for `folder_icons`.
    pub fn folder_icon_images(&self) -> PathBuf {
        self.data
            .join(identity::CURRENT.folder_icon_images_dir_name)
    }

    pub fn connections(&self) -> PathBuf {
        self.data
            .join("RemoteV2")
            .join(identity::CURRENT.connections_file_name)
    }
    pub fn credentials(&self) -> PathBuf {
        self.data
            .join("RemoteV2")
            .join(identity::CURRENT.credentials_file_name)
    }

    pub fn action_log(&self) -> PathBuf {
        self.data.join("ActionLogV2").join("action_log.json")
    }

    pub fn updates(&self) -> PathBuf {
        self.data.join("updates")
    }

    pub fn ensure_logs(&self) -> io::Result<PathBuf> {
        let path = self.logs();
        fs::create_dir_all(&path)?;
        Ok(path)
    }

    pub fn ensure_dumps(&self) -> io::Result<PathBuf> {
        let path = self.dumps();
        fs::create_dir_all(&path)?;
        Ok(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn action_log_is_isolated_and_lazy() {
        let base_guard = oriel_core::test_root::TestDir::new("tmp", "oriel-paths");
        let base = base_guard.path().to_owned();
        let paths = AppPaths::from_local_app_data(&base);
        assert_eq!(
            paths.action_log(),
            paths.data.join("ActionLogV2/action_log.json")
        );
        assert_eq!(
            paths.favorites_snapshot(),
            base.join(identity::CURRENT.data_dir_name)
                .join("favorites-snapshot.json")
        );
        assert_eq!(paths.folder_tags(), paths.data.join("folder-tags.json"));
        assert_eq!(paths.folder_icons(), paths.data.join("folder-icons.json"));
        assert_eq!(paths.folder_icon_images(), paths.data.join("folder-icons"));
        assert_eq!(paths.name_index(), paths.data.join("name-index.bin"));
        assert_eq!(paths.other_name_indexes(), paths.data.join("name-indexes"));
        assert_eq!(
            paths.connections(),
            paths.data.join("RemoteV2/connections.json")
        );
        assert_eq!(
            paths.credentials(),
            paths.data.join("RemoteV2/credentials.dat")
        );
        assert!(!paths.data.exists());
        assert_ne!(paths.action_log(), paths.data.join("action_log.json"));
        assert!(!paths.action_log().parent().unwrap().exists());
    }
}
