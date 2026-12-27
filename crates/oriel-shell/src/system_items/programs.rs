//! The programs of the start menu, also those from the Store.

use super::{read_items, text_of, ItemId};
use crate::recycle::native::owned_text;
use std::path::PathBuf;
use windows::{
    core::{Interface, Result, GUID},
    Win32::{
        Storage::EnhancedStorage::PKEY_Link_TargetParsingPath,
        UI::Shell::{
            FOLDERID_AppsFolder, FOLDERID_CommonPrograms, FOLDERID_Programs, IShellItem,
            IShellItem2, SHGetKnownFolderItem, SHGetKnownFolderPath, KF_FLAG_DEFAULT,
            KF_FLAG_DONT_VERIFY, SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING,
        },
    },
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    pub name: String,
    /// Stays the same when the program is updated.
    pub app_id: String,
    /// The file that is started. Programs from the Store have none.
    pub file: Option<PathBuf>,
    pub item: ItemId,
}

#[derive(Debug, Default)]
pub struct Programs {
    pub programs: Vec<Program>,
    /// The folders with the shortcuts from which Windows makes this list.
    pub shortcut_folders: Vec<PathBuf>,
}

pub(super) fn list() -> Result<Programs> {
    // SAFETY: a folder that every Windows has; the object stays on this thread.
    let folder: IShellItem =
        unsafe { SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None) }?;
    Ok(Programs {
        programs: read_items(&folder, read)?,
        shortcut_folders: [FOLDERID_Programs, FOLDERID_CommonPrograms]
            .iter()
            .filter_map(folder_path)
            .collect(),
    })
}

fn read(item: &IShellItem) -> Option<Program> {
    Some(Program {
        name: text_of(item, SIGDN_NORMALDISPLAY)?,
        app_id: text_of(item, SIGDN_PARENTRELATIVEPARSING)?,
        file: started_file(item),
        item: ItemId::of(item).ok()?,
    })
}

/// Some entries of the start menu lead to a web page. That is no file.
fn started_file(item: &IShellItem) -> Option<PathBuf> {
    let item: IShellItem2 = item.cast().ok()?;
    // SAFETY: a known property; the text is freed by the helper.
    let text = unsafe { item.GetString(&PKEY_Link_TargetParsingPath) }.ok()?;
    let path = PathBuf::from(owned_text(text));
    path.is_absolute().then_some(path)
}

fn folder_path(id: &GUID) -> Option<PathBuf> {
    // SAFETY: a known folder; the text is freed by the helper.
    let text = unsafe { SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY, None) }.ok()?;
    Some(owned_text(text).into())
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    /// Prints only how many there are and how long it takes, no names.
    #[test]
    #[ignore = "reads the start menu of this computer"]
    fn the_start_menu_of_this_computer() {
        let started = Instant::now();
        let all = std::thread::spawn(crate::system_items::programs)
            .join()
            .unwrap()
            .unwrap();
        let with_file = all.programs.iter().filter(|p| p.file.is_some()).count();
        println!(
            "{} programs, {with_file} with a file, {} folders, {} ms",
            all.programs.len(),
            all.shortcut_folders.len(),
            started.elapsed().as_millis()
        );
        assert!(!all.programs.is_empty());
        assert_eq!(all.shortcut_folders.len(), 2);
    }
}
