//! Puts the entries that exist now into the groups the user arranged.
use super::*;
use crate::{
    pane::context_menu::Cmd,
    sidebar::{Group, GroupRow},
};
use oriel_core::{
    catalogue::Key,
    sidebar_arrangement::{self, Arrangement, EntryId},
};

pub(super) fn offers_restore_order(hit: Option<SideHit>, settings: &Settings) -> bool {
    let in_arrangement_area = match hit {
        None => true,
        Some(hit) => hit.section().is_some(),
    };
    in_arrangement_area && sidebar_arrangement::is_customized(settings)
}

/// An entry that exists now. Made anew from the current lists each time, because
/// a stored index could name another entry later.
struct Entry {
    hit: SideHit,
    id: EntryId,
}

impl SidebarState {
    /// Names what a row stands for now. Unlike its index, the name stays the
    /// same when the lists change.
    pub(super) fn entry_id(&self, hit: SideHit) -> Option<EntryId> {
        let section = hit.section()?;
        let index = hit.index()?;
        let root = |drives: &[DriveInfo]| {
            let drive = drives.get(index)?;
            Some(EntryId::new(section, drive.root.to_string_lossy()))
        };
        match section {
            Section::Favorites => {
                let row = self.favorites.rows.get(index)?;
                Some(EntryId::new(section, row.folder.path.to_string_lossy()))
            }
            Section::Labels => Some(EntryId::new(section, COLORS.get(index)?.as_str())),
            Section::Drives => root(&self.drives),
            Section::Cloud => root(&self.cloud_drives),
            Section::Network => {
                let root = &self.network_drives.get(index)?.root;
                let connection = network::saved_for_path(root);
                Some(EntryId::network(
                    &root.to_string_lossy(),
                    connection.as_ref().map(|c| c.id.as_str()),
                ))
            }
        }
    }

    pub(super) fn is_nested(&self, hit: SideHit) -> bool {
        let SideHit::Favorite(index) = hit else {
            return false;
        };
        let row = self.favorites.rows.get(index);
        row.is_some_and(|row| row.depth > 0)
    }

    fn entry_count(&self, section: Section) -> usize {
        match section {
            Section::Favorites => self.favorites.rows.len(),
            Section::Labels => COLORS.len(),
            Section::Drives => self.drives.len(),
            Section::Cloud => self.cloud_drives.len(),
            Section::Network => self.network_drives.len(),
        }
    }

    /// Names an entry that is not in the group it belongs to.
    pub(super) fn moved_entry(&self, hit: SideHit) -> Option<EntryId> {
        if self.is_nested(hit) {
            return None;
        }
        let entry = self.entry_id(hit)?;
        let groups = self.groups();
        let lists = |group: &&Group| group.rows.iter().any(|row| row.hit == hit);
        let group = groups.iter().find(lists)?;
        (group.section != entry.home()).then_some(entry)
    }

    /// Every entry of the given sections in its natural order. Folders inside an
    /// open favorite are left out, because they are not entries of their own.
    fn entries(&self, sections: impl Iterator<Item = Section>) -> Vec<Entry> {
        let hits = sections.flat_map(|section| {
            (0..self.entry_count(section)).map(move |i| SideHit::entry(section, i))
        });
        hits.filter(|&hit| !self.is_nested(hit))
            .filter_map(|hit| {
                Some(Entry {
                    hit,
                    id: self.entry_id(hit)?,
                })
            })
            .collect()
    }

    pub(super) fn present_ids(&self) -> Vec<EntryId> {
        let entries = self.entries(Section::ALL.into_iter());
        entries.into_iter().map(|entry| entry.id).collect()
    }

    /// The groups to list, in order. Kinds that are switched off are missing
    /// everywhere, and so is a group whose entries were all moved away.
    pub(super) fn groups(&self) -> Vec<Group> {
        let shown_kinds = Section::ALL.into_iter();
        let entries = self.entries(shown_kinds.filter(|&s| self.show.entries_of(s)));
        let (hits, ids): (Vec<_>, Vec<_>) = entries.into_iter().map(|e| (e.hit, e.id)).unzip();
        let groups = self.arrangement.arrange(&ids).into_iter();
        groups
            .filter(|(section, placed)| {
                !placed.is_empty() || self.shows_empty_caption(*section, &ids)
            })
            .map(|(section, placed)| Group {
                section,
                expanded: self.show.expanded(section),
                rows: placed
                    .into_iter()
                    .flat_map(|index| self.with_nested_rows(hits[index]))
                    .collect(),
            })
            .collect()
    }

    /// Files can be dropped on the caption to make the first favorite, and the
    /// drives are still being read when the window opens.
    fn shows_empty_caption(&self, section: Section, entries: &[EntryId]) -> bool {
        matches!(section, Section::Favorites | Section::Drives)
            && self.show.entries_of(section)
            && entries.iter().all(|entry| entry.home() != section)
    }

    fn with_nested_rows(&self, hit: SideHit) -> impl Iterator<Item = GroupRow> + '_ {
        let inside = match hit {
            SideHit::Favorite(index) => index + 1..self.favorites.rows.len(),
            _ => 0..0,
        };
        let nested = inside
            .map(SideHit::Favorite)
            .take_while(|&hit| self.is_nested(hit))
            .map(|hit| GroupRow { hit, nested: true });
        std::iter::once(GroupRow { hit, nested: false }).chain(nested)
    }

    /// The favorites from top to bottom, wherever they are listed.
    fn favorite_order(&self) -> Vec<std::path::PathBuf> {
        let groups = self.groups();
        let rows = groups.iter().flat_map(|group| &group.rows);
        rows.filter(|row| !row.nested)
            .filter_map(|row| match row.hit {
                SideHit::Favorite(index) => self.favorites.rows.get(index),
                _ => None,
            })
            .map(|row| row.folder.path.clone())
            .collect()
    }
}

impl App {
    pub(super) fn apply_sidebar_order(&mut self) {
        let side = &mut self.sidebar;
        side.arrangement = Arrangement::from_settings(&self.settings);
        side.uia_key = None;
        side.text = None;
        self.keep_sidebar_scroll();
        self.refresh_sidebar_focusable();
        self.clear_sidebar_hover();
        changed(self, true);
    }

    /// Runs a command of a sidebar menu. Returns whether it was one.
    pub(in crate::window) fn sidebar_menu(&mut self, command: Option<&Cmd>) -> bool {
        let Some(Cmd::MoveHome(entry)) = command else {
            return false;
        };
        let mut arrangement = self.sidebar.arrangement.clone();
        arrangement.move_home(entry, &self.sidebar.present_ids());
        self.save_arrangement(&arrangement);
        true
    }

    pub(in crate::window) fn restore_sidebar_order_dialog(&self) -> [String; 5] {
        let strings = self.win.active().model.strings;
        [
            strings.t(Key::Settings_SidebarRestore).into(),
            strings.t(Key::Settings_SidebarRestorePrompt).into(),
            String::new(),
            strings.t(Key::Settings_SidebarRestoreConfirm).into(),
            strings.t(Key::Cancel).into(),
        ]
    }

    pub(in crate::window) fn restore_sidebar_order(&mut self) {
        // The settings broadcast notifies every open window, including this one.
        if let Err(e) = sidebar_arrangement::restore(&self.store) {
            error(&self.diag, &format!("restore sidebar order: {e}"));
        }
    }

    pub(super) fn save_arrangement(&mut self, arrangement: &Arrangement) {
        arrangement.save(&mut self.settings);
        self.save_sidebar_settings();
        self.apply_sidebar_order();
        // The home page and the file dialogs list the favorites in this order too.
        favorites::set_order(&self.sidebar.favorite_order());
    }
}

#[cfg(test)]
mod tests;
