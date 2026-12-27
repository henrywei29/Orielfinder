//! Where a search in a main window looks.

use crate::strings::Strings;
use oriel_core::settings::{
    decode_search_picks, Settings, SettingsStore, SEARCH_PICKS_JSON, SEARCH_WINDOW_PICKS_JSON,
};
use oriel_search::{Corpus, Picks};
use std::{
    borrow::Cow,
    io,
    path::{Path, PathBuf},
};

const MAX_REMEMBERED_PICKS: usize = 256;

/// Stands for the current folder of a pane while there is none. Windows refuses all names below
/// it, so a command that is not switched off there fails, and does not end up in some folder.
const NO_FOLDER: &str = "computer://";

/// False for what stands in for the folder of a pane that has none.
pub(crate) fn is_a_folder_path(path: &Path) -> bool {
    path != Path::new(NO_FOLDER)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SearchScope {
    /// Also an archive.
    Folder(PathBuf),
    Computer,
}

impl Default for SearchScope {
    fn default() -> Self {
        Self::Folder(PathBuf::new())
    }
}

/// Which list of chosen results a search uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PickDomain {
    Folder,
    /// Shared with the search window, which also looks at the whole computer.
    Computer,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct QueuedPick {
    pub domain: PickDomain,
    pub query: String,
    pub key: String,
}

impl QueuedPick {
    pub(crate) fn save(&self, store: &SettingsStore) -> io::Result<()> {
        match self.domain {
            PickDomain::Folder => store.save_search_pick(&self.query, &self.key),
            PickDomain::Computer => store.save_search_window_pick(&self.query, &self.key),
        }
    }
}

impl SearchScope {
    pub(crate) fn is_computer(&self) -> bool {
        matches!(self, Self::Computer)
    }

    pub(crate) fn folder(&self) -> Option<&Path> {
        match self {
            Self::Folder(path) => Some(path),
            Self::Computer => None,
        }
    }

    /// What the pane has as its current folder during the search.
    pub(crate) fn current_folder(&self) -> PathBuf {
        self.folder().unwrap_or(Path::new(NO_FOLDER)).to_owned()
    }

    /// `path` as seen from the top of the scope. In the whole computer that is above the drives.
    pub(crate) fn path_within<'a>(&self, path: &'a Path) -> Option<&'a Path> {
        match self {
            Self::Folder(root) => path.strip_prefix(root).ok(),
            Self::Computer => Some(path),
        }
    }

    /// Whether a change in `folder` can change the results.
    pub(crate) fn contains(&self, folder: &Path) -> bool {
        match self {
            Self::Folder(root) => folder.starts_with(root),
            Self::Computer => oriel_core::settings::valid_index_path(folder),
        }
    }

    /// Its name, also that of the tab.
    pub(crate) fn label<'a>(&'a self, strings: &'a Strings) -> Cow<'a, str> {
        match self {
            Self::Folder(root) => root
                .file_name()
                .unwrap_or(root.as_os_str())
                .to_string_lossy(),
            Self::Computer => Cow::Borrowed(strings.whole_computer()),
        }
    }

    /// The text in place of the address.
    pub(crate) fn search_title(&self, strings: &Strings) -> String {
        strings.search_title_for(&self.label(strings))
    }

    /// For the performance log.
    pub(crate) fn diagnostic_label(&self) -> Cow<'_, str> {
        match self {
            Self::Folder(root) if oriel_core::settings::is_network_folder(root) => {
                Cow::Borrowed("network")
            }
            Self::Folder(root) => root.to_string_lossy(),
            Self::Computer => Cow::Borrowed("computer"),
        }
    }

    /// The index of the whole computer brings the drives and all parent folders with it.
    pub(crate) fn empty_corpus(&self) -> Corpus {
        match self {
            Self::Folder(root) => corpus_for_root(root),
            Self::Computer => Corpus::default(),
        }
    }

    pub(crate) fn pick_domain(&self) -> PickDomain {
        match self {
            Self::Folder(_) => PickDomain::Folder,
            Self::Computer => PickDomain::Computer,
        }
    }

    /// How to remember that the user has chosen `path` for `query`.
    pub(crate) fn pick_for(&self, query: &str, path: &Path) -> Option<QueuedPick> {
        let query = normalize_pick_query(query);
        if query.is_empty() {
            return None;
        }
        let key = pick_key(&self.path_within(path)?.to_string_lossy());
        (!key.is_empty()).then_some(QueuedPick {
            domain: self.pick_domain(),
            query,
            key,
        })
    }

    pub(crate) fn load_picks(&self, settings: &Settings) -> Picks {
        let settings_key = match self {
            Self::Folder(_) => SEARCH_PICKS_JSON,
            Self::Computer => SEARCH_WINDOW_PICKS_JSON,
        };
        Picks::from_entries(
            MAX_REMEMBERED_PICKS,
            decode_search_picks(settings.string_value(settings_key).unwrap_or("[]")),
        )
    }
}

/// An archive or a share is not below a drive, so there `D:\work\` can find nothing.
pub(crate) fn corpus_for_root(root: &Path) -> Corpus {
    if !oriel_fs::is_local_drive_path(root) {
        return Corpus::default();
    }
    let path = root.to_string_lossy();
    let local = path.strip_prefix(r"\\?\").unwrap_or(&path);
    Corpus::with_ancestors(local.split(['\\', '/']).filter(|part| !part.is_empty()))
}

pub(crate) fn normalize_pick_query(query: &str) -> String {
    query
        .split_whitespace()
        .map(|token| {
            token
                .chars()
                .flat_map(char::to_uppercase)
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The form in which the address of a chosen row is remembered.
pub(crate) fn pick_key(address: &str) -> String {
    address.replace('/', "\\").trim_end_matches('\\').to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::strings::{EN, ZH};

    #[test]
    fn nothing_can_be_made_below_the_whole_computer() {
        let inside = SearchScope::Computer.current_folder().join("new");
        assert!(oriel_core::location::VirtualLocation::from_path(&inside).is_none());
        assert!(!inside.is_absolute());
        assert!(std::fs::create_dir(&inside).is_err());
        assert!(std::fs::create_dir_all(&inside).is_err());
        assert!(std::fs::write(&inside, b"x").is_err());
    }

    #[test]
    fn network_diagnostics_do_not_disclose_the_location() {
        let scope = SearchScope::Folder(r"\\localhost\D$\reports".into());
        assert_eq!(scope.diagnostic_label(), "network");
    }

    #[test]
    fn scope_contains_titles_and_picks_distinguish_folder_from_computer() {
        let folder = SearchScope::Folder(PathBuf::from(r"D:\Work\Docs"));
        assert!(!folder.is_computer());
        assert!(folder.contains(Path::new(r"D:\Work\Docs\sub")));
        assert!(!folder.contains(Path::new(r"D:\Work\Other")));
        assert_eq!(folder.label(&ZH), "Docs");
        assert_eq!(folder.search_title(&ZH), "搜索结果: Docs");
        assert_eq!(
            folder.pick_for("  RePoRt  q1 ", Path::new(r"D:\Work\Docs\sub/a.pdf")),
            Some(QueuedPick {
                domain: PickDomain::Folder,
                query: "REPORT Q1".into(),
                key: r"sub\a.pdf".into(),
            })
        );
        assert!(folder
            .pick_for("report", Path::new(r"D:\Other\a.pdf"))
            .is_none());

        let computer = SearchScope::Computer;
        assert!(computer.is_computer());
        assert!(computer.contains(Path::new(r"C:\Users")));
        assert!(computer.contains(Path::new(r"D:\Work\Docs")));
        assert!(computer.contains(Path::new(r"\\server\share\dir")));
        assert!(!computer.contains(Path::new(r"archive://D:\a.zip/dir")));
        assert_eq!(computer.label(&ZH), "整台电脑");
        assert_eq!(computer.label(&EN), "Whole computer");
        assert_eq!(computer.search_title(&ZH), "搜索结果: 整台电脑");
        assert_eq!(computer.diagnostic_label(), "computer");
        assert_eq!(
            computer.pick_for("  RePoRt ", Path::new("D:/Work/Docs/a.pdf\\")),
            Some(QueuedPick {
                domain: PickDomain::Computer,
                query: "REPORT".into(),
                key: r"D:\Work\Docs\a.pdf".into(),
            })
        );
        assert!(computer.pick_for("   ", Path::new(r"D:\a.pdf")).is_none());
    }
}
