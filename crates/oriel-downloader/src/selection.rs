use super::*;
use serde_json::Value;
use std::path::Path;

#[derive(Clone, Default)]
pub enum Selection {
    #[default]
    BuiltIn,
    Aria2(Aria2),
    Idm(Idm),
    Custom(Custom),
}

impl Selection {
    /// The program is local to this identity and is excluded from settings backups.
    pub fn load(paths: &AppPaths) -> Self {
        let read = || {
            let bytes = std::fs::read(paths.downloader_program()).ok()?;
            let value: Value = serde_json::from_slice(&bytes).ok()?;
            let selected = Self::decode((!value.is_null()).then_some(&value))?;
            if let Self::Aria2(endpoint) = &selected {
                endpoint.check_secret().ok()?;
            }
            Some(selected)
        };
        read().unwrap_or_default()
    }

    pub fn save(&self, paths: &AppPaths) -> io::Result<()> {
        paths.save_downloader_program(&serde_json::to_vec(&self.row())?)
    }

    pub(super) fn for_url(&self, url: &str, allow_loopback: bool) -> Self {
        if eligible_url_inner(url, allow_loopback) {
            self.clone()
        } else {
            Self::BuiltIn
        }
    }

    pub(super) fn backend<'a>(&'a self, built_in: &'a dyn Backend) -> &'a dyn Backend {
        match self {
            Self::BuiltIn => built_in,
            Self::Aria2(config) => config,
            Self::Idm(config) => config,
            Self::Custom(config) => config,
        }
    }

    pub fn label(&self) -> &str {
        match self {
            Self::BuiltIn => "OrielFolder",
            Self::Aria2(config) => config.label(),
            Self::Idm(config) => config.label(),
            Self::Custom(config) => config.label(),
        }
    }

    pub(super) fn row(&self) -> Option<Value> {
        match self {
            Self::BuiltIn => None,
            Self::Aria2(config) => Some(config.row()),
            Self::Idm(config) => Some(config.row()),
            Self::Custom(config) => Some(config.row()),
        }
    }

    pub(super) fn decode(row: Option<&Value>) -> Option<Self> {
        let Some(row) = row else {
            return Some(Self::BuiltIn);
        };
        match row.get("kind")?.as_str()? {
            "aria2" => Aria2::decode(row).map(Self::Aria2),
            "idm" => Idm::decode(row).map(Self::Idm),
            "custom" => Custom::decode(row).map(Self::Custom),
            _ => None,
        }
    }
}

pub(super) fn valid_local_exe(path: &Path) -> bool {
    let Some(text) = path.to_str() else {
        return false;
    };
    if !path.is_absolute() || text.chars().any(char::is_control) {
        return false;
    }
    let bytes = text.as_bytes();
    let local_drive = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/');
    local_drive
        && path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
}

pub(super) fn eligible_work(work: &Work) -> bool {
    #[cfg(test)]
    let allow_loopback = work.allow_loopback;
    #[cfg(not(test))]
    let allow_loopback = false;
    eligible_url_inner(&work.url, allow_loopback)
}

pub(super) fn eligible_url_inner(url: &str, allow_loopback: bool) -> bool {
    if url
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '\'' | '"'))
    {
        return false;
    }
    if let Some((_, rest)) = url.split_once("://") {
        let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
        if authority.contains('@') {
            return false;
        }
    }
    let Ok(host) = fetch::host(url) else {
        return false;
    };
    if allow_loopback && host == "127.0.0.1" {
        return true;
    }
    let host = host.trim_end_matches('.');
    // Only a named Internet host can be passed on. An external app can apply its
    // own redirects, so a browser trial separately checks the first response.
    !host.starts_with('[')
        && host.contains('.')
        && host.bytes().any(|b| b.is_ascii_alphabetic())
        && !host.ends_with(".local")
        && !host.ends_with(".localhost")
        && !host.ends_with(".internal")
}

impl std::fmt::Debug for Selection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}
