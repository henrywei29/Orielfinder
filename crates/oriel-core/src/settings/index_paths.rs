//! Which folders can be indexed, and which of them are on another computer.

use std::path::{Component, Path, PathBuf, Prefix};
use windows::{
    core::{HSTRING, PCWSTR},
    Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS},
        Storage::FileSystem::QueryDosDeviceW,
        System::Registry::{RegGetValueW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_ANY},
    },
};

/// The folders that the user has selected.
#[derive(Debug, PartialEq, Eq)]
pub struct IndexFolders {
    /// `None` stands for the usual drives. Whoever adds only a share still wants to search them.
    pub local: Option<Vec<PathBuf>>,
    pub network: Vec<PathBuf>,
}

pub fn index_folders(selected: Option<Vec<PathBuf>>) -> IndexFolders {
    split(selected, is_network_folder)
}

fn split(selected: Option<Vec<PathBuf>>, is_network: impl Fn(&Path) -> bool) -> IndexFolders {
    let Some(selected) = selected else {
        return IndexFolders {
            local: None,
            network: Vec::new(),
        };
    };
    // Only a developer can ask for no folder at all, with the variable for the tests.
    let wants_none = selected.is_empty();
    let usable = selected
        .into_iter()
        .filter(|folder| valid_index_path(folder));
    let (network, local): (Vec<_>, Vec<_>) = usable.partition(|folder| is_network(folder));
    let use_default = local.is_empty() && !wants_none;
    IndexFolders {
        local: (!use_default).then_some(local),
        network,
    }
}

/// A folder on a drive or below a share. Neither a computer without a share nor a place that
/// only this program can open, such as an archive.
pub fn valid_index_path(path: &Path) -> bool {
    let is_plain = path.is_absolute()
        && super::schema::valid_startup_path(&path.to_string_lossy())
        && !path.components().any(|part| part == Component::ParentDir);
    is_plain
        && match prefix(path) {
            Some(Prefix::Disk(_) | Prefix::VerbatimDisk(_)) => true,
            Some(Prefix::UNC(server, share) | Prefix::VerbatimUNC(server, share)) => {
                !server.is_empty() && !share.is_empty() && share != ".."
            }
            _ => false,
        }
}

/// Asks only this computer. The server could take a minute to answer.
pub fn is_network_folder(path: &Path) -> bool {
    match prefix(path) {
        Some(Prefix::UNC(..) | Prefix::VerbatimUNC(..)) => true,
        Some(Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) => is_mapped(char::from(letter)),
        _ => false,
    }
}

fn prefix(path: &Path) -> Option<Prefix<'_>> {
    match path.components().next()? {
        Component::Prefix(prefix) => Some(prefix.kind()),
        _ => None,
    }
}

fn is_mapped(letter: char) -> bool {
    match device_of(letter) {
        Some(device) => is_redirected(&device),
        None => {
            // The letter stands for nothing now. Windows remembers a share only if it is to be
            // connected again at the next logon, but it remembers every drive that was here.
            let is_remembered = has_value(
                HKEY_CURRENT_USER,
                &format!(r"Network\{letter}"),
                "RemotePath",
            );
            let was_drive = has_value(
                HKEY_LOCAL_MACHINE,
                r"SYSTEM\MountedDevices",
                &format!(r"\DosDevices\{}:", letter.to_ascii_uppercase()),
            );
            is_absent_share(is_remembered, was_drive)
        }
    }
}

/// `None` stands for an answer that Windows has not given.
fn is_absent_share(is_remembered: Option<bool>, was_drive: Option<bool>) -> bool {
    is_remembered == Some(true) || was_drive == Some(false)
}

/// What a drive letter stands for.
fn device_of(letter: char) -> Option<String> {
    let name = HSTRING::from(format!("{letter}:"));
    let mut buffer = [0; 2048];
    // SAFETY: the name ends with 0, and the buffer is writable during the call.
    let length = unsafe { QueryDosDeviceW(PCWSTR(name.as_ptr()), Some(&mut buffer)) };
    let device = &buffer[..length as usize];
    let end = device.iter().position(|&unit| unit == 0)?;
    Some(String::from_utf16_lossy(&device[..end]))
}

fn is_redirected(device: &str) -> bool {
    let device = device.to_ascii_lowercase();
    [
        r"\device\mup\",
        r"\device\lanmanredirector\",
        r"\device\webdavredirector\",
        r"\device\rdpdr\",
        // `subst` with a folder of a share.
        r"\??\unc\",
    ]
    .iter()
    .any(|redirector| device.starts_with(redirector))
}

/// Only whether it is there. What it says can be the name of a server.
fn has_value(hive: HKEY, key: &str, name: &str) -> Option<bool> {
    let (key, name) = (HSTRING::from(key), HSTRING::from(name));
    // SAFETY: both names end with 0, and nothing is written without a buffer.
    let status = unsafe { RegGetValueW(hive, &key, &name, RRF_RT_ANY, None, None, None) };
    match status {
        ERROR_SUCCESS => Some(true),
        ERROR_FILE_NOT_FOUND => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_locations_cannot_enter_the_store_but_can_be_removed() {
        let dir = crate::test_root::TestDir::new("imp019-indexes", "invalid");
        let mut settings = super::super::Settings::default();
        let key = super::super::KEY_INDEX_ROOTS_JSON;
        settings.set_json(key, serde_json::json!([r"\\localhost"]));
        let store = super::super::SettingsStore::new(&settings, dir.path().join("settings.json"));
        assert!(store
            .change_index_path(key, "archive://sample.zip", true)
            .is_err());
        assert!(store
            .change_index_path(key, r"\\localhost", false)
            .unwrap()
            .is_some());
    }

    #[test]
    fn device_links_distinguish_shares_from_local_disks() {
        for share in [
            r"\Device\Mup\;LanmanRedirector\;Z:1\localhost\D$",
            r"\Device\LanmanRedirector\;Z:1\localhost\D$",
            r"\Device\Mup\localhost\D$",
            r"\??\UNC\localhost\D$\docs",
        ] {
            assert!(is_redirected(share), "{share}");
        }
        for disk in [r"\Device\HarddiskVolume2", r"\??\D:\docs"] {
            assert!(!is_redirected(disk), "{disk}");
        }
    }

    #[test]
    fn a_letter_without_a_drive_is_a_share_unless_windows_remembers_a_drive() {
        // A logon script connects it anew each time, so that Windows remembers nothing.
        assert!(is_absent_share(Some(false), Some(false)));
        assert!(is_absent_share(Some(true), Some(true)));
        // An external drive that is not connected.
        assert!(!is_absent_share(Some(false), Some(true)));
        assert!(!is_absent_share(None, None));
    }

    #[test]
    fn the_drive_with_the_tests_is_not_on_a_server() {
        assert!(!is_network_folder(&crate::test_root::runs(
            "imp019-indexes"
        )));
        assert!(is_network_folder(Path::new(r"\\localhost\D$\docs")));
    }

    #[test]
    fn only_drive_folders_and_complete_shares_are_supported() {
        for path in [
            r"C:\",
            r"Z:\资料",
            r"\\localhost\D$",
            r"\\localhost\D$\资料",
        ] {
            assert!(valid_index_path(Path::new(path)), "{path}");
        }
        for path in [
            "",
            r"Z:relative",
            r"\\localhost",
            r"\\localhost\",
            r"\\?\UNC\localhost\",
            r"\\?\UNC\\share",
            r"\\localhost\..",
            r"\\.\pipe",
            "ftp://localhost/data",
            "archive://a.zip",
            r"\\localhost\D$\..\x",
        ] {
            assert!(!valid_index_path(Path::new(path)), "{path}");
        }
    }

    #[test]
    fn the_usual_drives_stay_unless_a_local_folder_is_selected() {
        let split = |paths: &[&str]| {
            let selected = paths.iter().map(PathBuf::from).collect();
            split(Some(selected), |path| {
                path.starts_with(r"Z:\") || path.starts_with(r"\\localhost\D$")
            })
        };
        let folders = |local: Option<&[&str]>, network: &[&str]| IndexFolders {
            local: local.map(|paths| paths.iter().map(PathBuf::from).collect()),
            network: network.iter().map(PathBuf::from).collect(),
        };
        let shares = [r"Z:\docs", r"\\localhost\D$"];
        assert_eq!(split(&shares), folders(None, &shares));
        assert_eq!(
            split(&[shares[0], r"E:\docs", shares[1]]),
            folders(Some(&[r"E:\docs"]), &shares)
        );
        // An older version has accepted it, but there is nothing to index.
        assert_eq!(split(&[r"\\localhost"]), folders(None, &[]));
        assert_eq!(split(&[]), folders(Some(&[]), &[]));
        assert_eq!(index_folders(None), folders(None, &[]));
    }
}
