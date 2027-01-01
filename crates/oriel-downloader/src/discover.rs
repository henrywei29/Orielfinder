//! Background discovery of installed external download managers.
//! Checks only Uninstall metadata, `App Paths` and fixed install paths;
//! never scans drives, never reads external settings/history/secrets and never launches binaries.

use super::*;
use oriel_shell::external_downloaders::{
    read_app_path, read_exe_version, read_uninstall_entries, UninstallEntry,
};
use std::{
    collections::HashMap,
    env, fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KnownDownloader {
    Idm,
    MisterDm,
    Aria2,
    FreeDownloadManager,
    XtremeDownloadManager,
    JDownloader,
    AbDownloadManager,
    Motrix,
}

impl KnownDownloader {
    pub const ALL: [Self; 8] = [
        Self::Idm,
        Self::MisterDm,
        Self::Aria2,
        Self::FreeDownloadManager,
        Self::XtremeDownloadManager,
        Self::JDownloader,
        Self::AbDownloadManager,
        Self::Motrix,
    ];

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Idm => "Internet Download Manager",
            Self::MisterDm => "Mister DM",
            Self::Aria2 => "aria2",
            Self::FreeDownloadManager => "Free Download Manager",
            Self::XtremeDownloadManager => "Xtreme Download Manager",
            Self::JDownloader => "JDownloader",
            Self::AbDownloadManager => "AB Download Manager",
            Self::Motrix => "Motrix",
        }
    }

    pub fn integration(self) -> Integration {
        match self {
            Self::Idm => Integration::IdmCommand,
            Self::MisterDm => Integration::MisterDm,
            Self::Aria2 => Integration::Aria2Rpc,
            Self::FreeDownloadManager
            | Self::XtremeDownloadManager
            | Self::JDownloader
            | Self::AbDownloadManager
            | Self::Motrix => Integration::ManualOnly,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Integration {
    /// Verified `/d /p [/f] /n` command line.
    IdmCommand,
    /// Verified `/d /p [/f] /n` command line, or aria2 JSON-RPC once a secret is supplied.
    MisterDm,
    /// Verified aria2 JSON-RPC once port and secret are supplied.
    Aria2Rpc,
    /// Unverified command-line/protocol; requires user-supplied custom arguments or aria2 RPC.
    ManualOnly,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstalledDownloader {
    pub kind: KnownDownloader,
    pub name: String,
    pub version: Option<String>,
    pub path: PathBuf,
    pub integration: Integration,
}

impl InstalledDownloader {
    /// Returns a ready-to-use command-line `Selection` only for downloaders whose
    /// command-line parameters have been verified (IDM and Mister DM). Never guesses
    /// parameters for `Aria2Rpc` or `ManualOnly` entries.
    pub fn default_command_selection(&self) -> Option<Selection> {
        match self.integration {
            Integration::IdmCommand => Idm::new(self.path.clone(), false).ok().map(Selection::Idm),
            Integration::MisterDm => Idm::new(self.path.clone(), true).ok().map(Selection::Idm),
            Integration::Aria2Rpc | Integration::ManualOnly => None,
        }
    }
}

pub(crate) struct DiscoverySources {
    pub uninstall: Vec<UninstallEntry>,
    pub app_paths: HashMap<String, PathBuf>,
    pub program_files: Option<PathBuf>,
    pub program_files_x86: Option<PathBuf>,
    pub local_app_data: Option<PathBuf>,
    pub version_reader: fn(&Path) -> Option<String>,
}

impl DiscoverySources {
    fn system() -> Self {
        let mut app_paths = HashMap::new();
        for kind in KnownDownloader::ALL {
            for exe in spec(kind).executables {
                let lower = exe.to_ascii_lowercase();
                if app_paths.contains_key(&lower) {
                    continue;
                }
                if let Some(path) = read_app_path(exe) {
                    app_paths.insert(lower, path);
                }
            }
        }
        Self {
            uninstall: read_uninstall_entries(),
            app_paths,
            program_files: env::var_os("ProgramFiles").map(PathBuf::from),
            program_files_x86: env::var_os("ProgramFiles(x86)").map(PathBuf::from),
            local_app_data: env::var_os("LOCALAPPDATA").map(PathBuf::from),
            version_reader: read_exe_version,
        }
    }
}

/// Discovers installed first-batch downloaders synchronously. Call on a worker thread.
pub fn discover_installed() -> Vec<InstalledDownloader> {
    discover_from(&DiscoverySources::system())
}

/// Runs `discover_installed` once on a dedicated background thread.
pub fn discover_in_background(
    on_done: impl FnOnce(Vec<InstalledDownloader>) + Send + 'static,
) -> io::Result<JoinHandle<()>> {
    thread::Builder::new()
        .name("download-discover".into())
        .spawn(move || on_done(discover_installed()))
}

#[derive(Clone, Copy)]
enum Root {
    ProgramFiles,
    ProgramFilesX86,
    LocalAppData,
}

struct Spec {
    executables: &'static [&'static str],
    name_patterns: &'static [&'static str],
    fixed_paths: &'static [(Root, &'static str)],
}

fn spec(kind: KnownDownloader) -> Spec {
    use Root::*;
    match kind {
        KnownDownloader::Idm => Spec {
            executables: &["IDMan.exe"],
            name_patterns: &["internet download manager"],
            fixed_paths: &[
                (ProgramFilesX86, r"Internet Download Manager\IDMan.exe"),
                (ProgramFiles, r"Internet Download Manager\IDMan.exe"),
            ],
        },
        KnownDownloader::MisterDm => Spec {
            executables: &[
                "MisterDM.exe",
                "misterdownloadmanager.exe",
                "Mister Download Manager.exe",
            ],
            name_patterns: &["mister download manager", "mister dm", "misterdm"],
            fixed_paths: &[
                (
                    LocalAppData,
                    r"Programs\Mister Download Manager\Mister Download Manager.exe",
                ),
                (
                    LocalAppData,
                    r"Programs\Mister Download Manager\MisterDM.exe",
                ),
                (
                    LocalAppData,
                    r"Programs\Mister Download Manager\misterdownloadmanager.exe",
                ),
                (
                    LocalAppData,
                    r"Programs\misterdownloadmanager\misterdownloadmanager.exe",
                ),
                (
                    ProgramFiles,
                    r"Mister Download Manager\Mister Download Manager.exe",
                ),
                (ProgramFiles, r"Mister Download Manager\MisterDM.exe"),
            ],
        },
        KnownDownloader::Aria2 => Spec {
            executables: &["aria2c.exe"],
            name_patterns: &["aria2"],
            fixed_paths: &[
                (ProgramFiles, r"aria2\aria2c.exe"),
                (ProgramFilesX86, r"aria2\aria2c.exe"),
                (LocalAppData, r"Microsoft\WinGet\Links\aria2c.exe"),
            ],
        },
        KnownDownloader::FreeDownloadManager => Spec {
            executables: &["fdm.exe"],
            name_patterns: &["free download manager"],
            fixed_paths: &[
                (
                    LocalAppData,
                    r"Programs\Softdeluxe\Free Download Manager\fdm.exe",
                ),
                (ProgramFiles, r"Softdeluxe\Free Download Manager\fdm.exe"),
                (ProgramFiles, r"Free Download Manager\fdm.exe"),
            ],
        },
        KnownDownloader::XtremeDownloadManager => Spec {
            executables: &["xdm-app.exe", "xdman.exe"],
            name_patterns: &["xtreme download manager"],
            fixed_paths: &[
                (ProgramFiles, r"XDM\xdm-app.exe"),
                (ProgramFilesX86, r"XDM\xdm-app.exe"),
                (LocalAppData, r"Programs\XDM\xdm-app.exe"),
            ],
        },
        KnownDownloader::JDownloader => Spec {
            executables: &["JDownloader2.exe", "JDownloader.exe"],
            name_patterns: &["jdownloader"],
            fixed_paths: &[
                (LocalAppData, r"JDownloader 2.0\JDownloader2.exe"),
                (LocalAppData, r"JDownloader 2\JDownloader2.exe"),
                (ProgramFiles, r"JDownloader\JDownloader2.exe"),
                (ProgramFilesX86, r"JDownloader\JDownloader2.exe"),
            ],
        },
        KnownDownloader::AbDownloadManager => Spec {
            executables: &["ABDownloadManager.exe"],
            name_patterns: &["ab download manager", "abdownloadmanager"],
            fixed_paths: &[
                (
                    LocalAppData,
                    r"Programs\ABDownloadManager\ABDownloadManager.exe",
                ),
                (LocalAppData, r"ABDownloadManager\ABDownloadManager.exe"),
                (ProgramFiles, r"ABDownloadManager\ABDownloadManager.exe"),
            ],
        },
        KnownDownloader::Motrix => Spec {
            executables: &["Motrix.exe"],
            name_patterns: &["motrix"],
            fixed_paths: &[
                (LocalAppData, r"Programs\Motrix\Motrix.exe"),
                (ProgramFiles, r"Motrix\Motrix.exe"),
            ],
        },
    }
}

pub(crate) fn discover_from(sources: &DiscoverySources) -> Vec<InstalledDownloader> {
    let mut found = Vec::new();
    for kind in KnownDownloader::ALL {
        if let Some(entry) = probe_one(kind, sources) {
            found.push(entry);
        }
    }
    found
}

fn probe_one(kind: KnownDownloader, sources: &DiscoverySources) -> Option<InstalledDownloader> {
    let info = spec(kind);
    let mut uninstall_name = None;
    let mut uninstall_version = None;
    let mut candidate_exe = None;

    for record in &sources.uninstall {
        let lower_name = record.display_name.to_ascii_lowercase();
        let lower_key = record.key_name.to_ascii_lowercase();
        let matches = info
            .name_patterns
            .iter()
            .any(|pat| lower_name.contains(pat) || lower_key.contains(pat));
        if !matches {
            continue;
        }
        if uninstall_name.is_none() {
            uninstall_name = clean_label(&record.display_name);
        }
        if uninstall_version.is_none() {
            uninstall_version = record.display_version.as_deref().and_then(clean_version);
        }
        if candidate_exe.is_none() {
            candidate_exe = exe_from_uninstall(record, info.executables);
        }
    }

    if candidate_exe.is_none() {
        for exe in info.executables {
            if let Some(path) = sources.app_paths.get(&exe.to_ascii_lowercase()) {
                if usable_exe(path, info.executables) {
                    candidate_exe = Some(path.clone());
                    break;
                }
            }
        }
    }

    if candidate_exe.is_none() {
        for &(root, relative) in info.fixed_paths {
            let base = match root {
                Root::ProgramFiles => sources.program_files.as_deref(),
                Root::ProgramFilesX86 => sources.program_files_x86.as_deref(),
                Root::LocalAppData => sources.local_app_data.as_deref(),
            };
            let Some(base) = base else { continue };
            let path = base.join(relative);
            if usable_exe(&path, info.executables) {
                candidate_exe = Some(path);
                break;
            }
        }
    }

    let path = candidate_exe?;
    let version = uninstall_version
        .or_else(|| (sources.version_reader)(&path).and_then(|v| clean_version(&v)));
    let name = uninstall_name.unwrap_or_else(|| kind.display_name().to_owned());
    Some(InstalledDownloader {
        kind,
        name,
        version,
        path,
        integration: kind.integration(),
    })
}

fn exe_from_uninstall(record: &UninstallEntry, expected_exes: &[&str]) -> Option<PathBuf> {
    if let Some(dir) = &record.install_location {
        for exe in expected_exes {
            let candidate = dir.join(exe);
            if usable_exe(&candidate, expected_exes) {
                return Some(candidate);
            }
        }
    }
    if let Some(icon) = &record.display_icon {
        if let Some(path) = parse_icon_exe(icon) {
            if usable_exe(&path, expected_exes) {
                return Some(path);
            }
        }
    }
    None
}

fn parse_icon_exe(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    let without_index = match trimmed.rsplit_once(',') {
        Some((before, index))
            if !index.trim().is_empty()
                && index
                    .trim()
                    .strip_prefix('-')
                    .unwrap_or(index.trim())
                    .bytes()
                    .all(|b| b.is_ascii_digit()) =>
        {
            before
        }
        _ => trimmed,
    };
    let cleaned = without_index.trim().trim_matches('"').trim();
    (!cleaned.is_empty()).then(|| PathBuf::from(cleaned))
}

fn usable_exe(path: &Path, expected_exes: &[&str]) -> bool {
    if !selection::valid_local_exe(path) {
        return false;
    }
    let Some(file_name) = path.file_name().and_then(|s| s.to_str()) else {
        return false;
    };
    if !expected_exes
        .iter()
        .any(|expected| file_name.eq_ignore_ascii_case(expected))
    {
        return false;
    }
    fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file() && !meta.file_type().is_symlink())
}

fn clean_label(text: &str) -> Option<String> {
    let trimmed = text.trim();
    (!trimmed.is_empty() && trimmed.len() <= 128 && !trimmed.chars().any(char::is_control))
        .then(|| trimmed.to_owned())
}

fn clean_version(text: &str) -> Option<String> {
    let trimmed = text.trim();
    (!trimmed.is_empty() && trimmed.len() <= 64 && !trimmed.chars().any(char::is_control))
        .then(|| trimmed.to_owned())
}
