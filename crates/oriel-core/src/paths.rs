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
