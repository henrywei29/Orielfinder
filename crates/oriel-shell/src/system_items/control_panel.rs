//! The control panel and the tasks in it, such as "Edit the system environment variables".

use super::{read_items, text_of, ItemId};
use crate::recycle::native::parse;
use std::{collections::HashSet, ffi::OsStr};
use windows::{
    core::{Interface, Result},
    Win32::UI::Shell::{IShellItem, SIGDN_DESKTOPABSOLUTEPARSING, SIGDN_NORMALDISPLAY},
};

/// All pages of the control panel in one list, and then all tasks.
const FOLDERS: [&str; 2] = [
    r"::{26EE0668-A00A-44D7-9371-BEB064C98683}\0",
    "shell:::{ED7BA470-8E54-465E-825C-99712043E01C}",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ControlPanelItem {
    pub name: String,
    /// The same on every computer, in every language.
    pub address: String,
    pub item: ItemId,
}

pub(super) fn list() -> Result<Vec<ControlPanelItem>> {
    let mut all = Vec::new();
    for folder in FOLDERS {
        let folder: IShellItem = parse(OsStr::new(folder))?.cast()?;
        all.extend(read_items(&folder, read)?);
    }
    Ok(without_repeated_names(all))
}

fn read(item: &IShellItem) -> Option<ControlPanelItem> {
    Some(ControlPanelItem {
        name: text_of(item, SIGDN_NORMALDISPLAY)?,
        address: text_of(item, SIGDN_DESKTOPABSOLUTEPARSING)?,
        item: ItemId::of(item).ok()?,
    })
}

/// "Device Manager" is a page and also a task. The user could not tell the two apart.
fn without_repeated_names(items: Vec<ControlPanelItem>) -> Vec<ControlPanelItem> {
    let mut seen = HashSet::new();
    items
        .into_iter()
        .filter(|item| seen.insert(item.name.to_lowercase()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::Arc, time::Instant};

    #[test]
    fn of_two_with_the_same_name_the_page_stays() {
        let item = |name: &str, address: &str| ControlPanelItem {
            name: name.into(),
            address: address.into(),
            item: ItemId(Arc::from([0, 0])),
        };
        let left = without_repeated_names(vec![
            item("Device Manager", "page"),
            item("Sound", "sound"),
            item("Device manager", "task"),
        ]);
        let addresses: Vec<_> = left.iter().map(|item| item.address.as_str()).collect();
        assert_eq!(addresses, ["page", "sound"]);
    }

    /// Prints only how many there are and how long it takes.
    #[test]
    #[ignore = "reads the control panel of this computer"]
    fn the_control_panel_of_this_computer() {
        let started = Instant::now();
        let all = std::thread::spawn(crate::system_items::control_panel)
            .join()
            .unwrap()
            .unwrap();
        println!("{} items, {} ms", all.len(), started.elapsed().as_millis());
        assert!(all.len() > 50);
        let addresses: HashSet<_> = all.iter().map(|item| &item.address).collect();
        assert_eq!(addresses.len(), all.len());
    }
}
