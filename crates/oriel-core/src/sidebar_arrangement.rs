//! Which group shows each sidebar entry, and in what order.
//!
//! An entry keeps its own kind wherever the user puts it: a drive listed under
//! Favorites is still a drive. Entries that are missing for now (an unplugged
//! drive, a disconnected server) keep their place until they come back.

use crate::settings::{schema::valid_startup_path, Settings, SettingsStore};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    fmt,
    hash::{Hash, Hasher},
    path::Path,
};

const LAYOUT: &str = "SidebarLayoutJson";
/// Written by versions that could only reorder entries inside their own group.
/// Read until `LAYOUT` has a value and never written, so going back to such a
/// version finds its order untouched.
const OLD_SECTIONS: &str = "SidebarSectionOrderJson";
const OLD_LABELS: &str = "SidebarLabelOrderJson";
const OLD_DRIVES: &str = "SidebarDriveOrderJson";
const OLD_CLOUD: &str = "SidebarCloudOrderJson";
const OLD_NETWORK: &str = "SidebarNetworkOrderJson";
/// Shared with the home page and the file dialogs.
const FAVORITES: &str = "FavoritesOrderJson";

const OLD_KEYS: [&str; 5] = [OLD_SECTIONS, OLD_LABELS, OLD_DRIVES, OLD_CLOUD, OLD_NETWORK];
const EMPTY: &str = "[]";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Section {
    Favorites,
    Labels,
    Drives,
    Cloud,
    Network,
}

impl Section {
    pub const ALL: [Self; 5] = [
        Self::Favorites,
        Self::Labels,
        Self::Drives,
        Self::Cloud,
        Self::Network,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::Favorites => "favorites",
            Self::Labels => "labels",
            Self::Drives => "drives",
            Self::Cloud => "cloud",
            Self::Network => "network",
        }
    }
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.name() == name)
    }
}

/// A stable name for one entry: the section it belongs to and its id there.
/// Saved as `drives:C:\` or `labels:Red`, so a favorite and a drive with the
/// same path stay two different entries.
#[derive(Clone, Debug)]
pub struct EntryId {
    home: Section,
    id: String,
    /// `id` in the form used to compare, because Windows paths ignore case.
    key: String,
}

impl EntryId {
    pub fn new(home: Section, id: impl Into<String>) -> Self {
        let id = id.into();
        let key = if id.contains("://") {
            id.clone()
        } else {
            crate::favorites::path_key(Path::new(&id))
        };
        Self { home, id, key }
    }

    /// `connection` is the id of the saved connection behind `root`, if any.
    /// The user name in an address must never reach the settings file.
    pub fn network(root: &str, connection: Option<&str>) -> Self {
        Self::new(Section::Network, without_user_name(root, connection))
    }

    /// The section the entry belongs to, wherever it is shown.
    pub fn home(&self) -> Section {
        self.home
    }

    fn parse(text: &str) -> Option<Self> {
        let (home, id) = text.split_once(':')?;
        let valid = !id.trim().is_empty() && valid_startup_path(id);
        valid.then_some(Self::new(Section::from_name(home)?, id))
    }
}

impl fmt::Display for EntryId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.home.name(), self.id)
    }
}
impl PartialEq for EntryId {
    fn eq(&self, other: &Self) -> bool {
        self.home == other.home && self.key == other.key
    }
}
impl Eq for EntryId {}
impl Hash for EntryId {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.home.hash(state);
        self.key.hash(state);
    }
}

/// The one rule for keeping user names out of the files OrielFolder saves.
pub(crate) fn without_user_name(root: &str, connection: Option<&str>) -> String {
    if let Some((scheme, rest)) = root.split_once("://") {
        let end = rest.find(['/', '\\', '?', '#']).unwrap_or(rest.len());
        if let Some((_, host)) = rest[..end].rsplit_once('@') {
            return match connection {
                Some(id) => format!("connection:{id}"),
                None => format!("{scheme}://{host}{}", &rest[end..]),
            };
        }
    }
    root.into()
}

#[derive(Clone, Debug, PartialEq)]
struct SavedGroup {
    section: Section,
    entries: Vec<EntryId>,
}

impl SavedGroup {
    /// `{"section":"favorites","entries":["favorites:D:\\Docs","drives:C:\\"]}`
    fn to_json(&self) -> Value {
        let entries: Vec<_> = self.entries.iter().map(EntryId::to_string).collect();
        json!({ "section": self.section.name(), "entries": entries })
    }

    fn parse(value: &Value) -> Option<Self> {
        let entries = value.get("entries")?.as_array()?.iter();
        Some(Self {
            section: Section::from_name(value.get("section")?.as_str()?)?,
            entries: entries
                .map(|entry| EntryId::parse(entry.as_str()?))
                .collect::<Option<_>>()?,
        })
    }
}

/// `None` when any part is wrong: half an arrangement would lose places
/// without telling anyone.
fn parse(value: &Value) -> Option<Vec<SavedGroup>> {
    let mut groups: Vec<SavedGroup> = Vec::new();
    for value in value.as_array()? {
        let group = SavedGroup::parse(value)?;
        if groups.iter().any(|g| g.section == group.section) {
            return None;
        }
        groups.push(group);
    }
    Some(groups)
}

pub(crate) fn is_valid(value: &Value) -> bool {
    parse(value).is_some()
}

/// The ids in one of the old settings; none if it is damaged.
fn old_ids(settings: &Settings, key: &str) -> Vec<String> {
    let saved = settings.string_value(key).unwrap_or(EMPTY);
    let ids: Vec<String> = serde_json::from_str(saved).unwrap_or_default();
    let valid = |id: &String| !id.trim().is_empty() && valid_startup_path(id);
    if ids.iter().all(valid) {
        ids
    } else {
        Vec::new()
    }
}

/// The saved order of the groups and of the entries in each of them.
#[derive(Clone, Debug, PartialEq)]
pub struct Arrangement {
    /// Every section exactly once.
    groups: Vec<SavedGroup>,
}

impl Arrangement {
    pub fn from_settings(settings: &Settings) -> Self {
        let saved = settings
            .string_value(LAYOUT)
            .and_then(|text| serde_json::from_str(text).ok())
            .and_then(|value| parse(&value))
            .filter(|groups| !groups.is_empty());
        let mut groups = saved.unwrap_or_else(|| Self::old_groups(settings));
        for section in Section::ALL {
            if groups.iter().all(|g| g.section != section) {
                groups.push(SavedGroup {
                    section,
                    entries: Vec::new(),
                });
            }
        }
        Self { groups }
    }

    /// Favorites are left out: their order comes with the list of favorites.
    fn old_groups(settings: &Settings) -> Vec<SavedGroup> {
        let mut sections: Vec<Section> = Vec::new();
        let saved = old_ids(settings, OLD_SECTIONS);
        let saved = saved.iter().filter_map(|name| Section::from_name(name));
        for section in saved.chain(Section::ALL) {
            if !sections.contains(&section) {
                sections.push(section);
            }
        }
        let group = |section| {
            let key = match section {
                Section::Favorites => None,
                Section::Labels => Some(OLD_LABELS),
                Section::Drives => Some(OLD_DRIVES),
                Section::Cloud => Some(OLD_CLOUD),
                Section::Network => Some(OLD_NETWORK),
            };
            let ids = key.map_or_else(Vec::new, |key| old_ids(settings, key));
            SavedGroup {
                section,
                entries: ids
                    .into_iter()
                    .map(|id| EntryId::new(section, id))
                    .collect(),
            }
        };
        sections.into_iter().map(group).collect()
    }

    pub fn save(&self, settings: &mut Settings) {
        let groups = self.groups.iter().map(SavedGroup::to_json);
        settings.set_string(LAYOUT, &Value::Array(groups.collect()).to_string());
    }

    pub fn sections(&self) -> impl Iterator<Item = Section> + '_ {
        self.groups.iter().map(|group| group.section)
    }

    /// Group and position of every saved entry. The first mention counts.
    fn places(&self) -> HashMap<&EntryId, (Section, usize)> {
        let mut places = HashMap::new();
        for group in &self.groups {
            for (position, entry) in group.entries.iter().enumerate() {
                places.entry(entry).or_insert((group.section, position));
            }
        }
        places
    }

    /// Sorts the entries that exist now, given in their natural order, into the
    /// groups. Returns indices into `present`. Entries that were never placed
    /// follow at the end of the section they belong to.
    pub fn arrange(&self, present: &[EntryId]) -> Vec<(Section, Vec<usize>)> {
        let places = self.places();
        let mut placed: Vec<_> = present
            .iter()
            .enumerate()
            .map(|(index, entry)| {
                let last = (entry.home, usize::MAX);
                let (section, position) = places.get(entry).copied().unwrap_or(last);
                (section, position, index)
            })
            .collect();
        placed.sort_by_key(|&(_, position, index)| (position, index));
        self.sections()
            .map(|section| {
                let entries = placed.iter().filter(|entry| entry.0 == section);
                (section, entries.map(|entry| entry.2).collect())
            })
            .collect()
    }

    /// Moves `entry` behind `after`, or to the start of the group without one.
    /// `present` are the entries that exist now, in their natural order.
    pub fn move_entry(
        &mut self,
        entry: &EntryId,
        to: Section,
        after: Option<&EntryId>,
        present: &[EntryId],
    ) {
        self.remember(to, present);
        self.take_out(entry);
        let entries = self.entries_mut(to);
        let position = after.map_or(0, |after| {
            let above = entries.iter().position(|e| e == after);
            above.map_or(entries.len(), |i| i + 1)
        });
        entries.insert(position, entry.clone());
    }

    /// Moves `entry` to the end of the section it belongs to.
    pub fn move_home(&mut self, entry: &EntryId, present: &[EntryId]) {
        self.remember(entry.home, present);
        self.take_out(entry);
        self.entries_mut(entry.home).push(entry.clone());
    }

    /// Saves the places of entries shown at the end of a group because they were
    /// never placed. Otherwise an entry could not be put between two of them.
    fn remember(&mut self, section: Section, present: &[EntryId]) {
        let places = self.places();
        let new: Vec<_> = present
            .iter()
            .filter(|entry| entry.home == section && !places.contains_key(entry))
            .cloned()
            .collect();
        self.entries_mut(section).extend(new);
    }

    fn take_out(&mut self, entry: &EntryId) {
        for group in &mut self.groups {
            group.entries.retain(|e| e != entry);
        }
    }

    /// Moves a whole group in front of `before`, or to the end without one.
    pub fn move_section(&mut self, section: Section, before: Option<Section>) {
        let position = |groups: &[SavedGroup], section| {
            let found = groups.iter().position(|g| g.section == section);
            found.expect("an arrangement has every section")
        };
        let group = self.groups.remove(position(&self.groups, section));
        let target = before.map_or(self.groups.len(), |s| position(&self.groups, s));
        self.groups.insert(target, group);
    }

    fn entries_mut(&mut self, section: Section) -> &mut Vec<EntryId> {
        let group = self.groups.iter_mut().find(|g| g.section == section);
        &mut group.expect("an arrangement has every section").entries
    }
}

fn all_keys() -> impl Iterator<Item = &'static str> {
    OLD_KEYS.into_iter().chain([LAYOUT, FAVORITES])
}

/// Whether there is anything to restore.
pub fn is_customized(settings: &Settings) -> bool {
    all_keys().any(|key| {
        let saved = settings.string_value(key).unwrap_or(EMPTY);
        !saved.is_empty() && saved != EMPTY
    })
}

fn reset(settings: &mut Settings) {
    for key in all_keys() {
        settings.set_string(key, EMPTY);
    }
}

/// Resets every sidebar and favorites order to the standard one in a single
/// settings broadcast.
pub fn restore(store: &SettingsStore) -> std::io::Result<()> {
    let mut settings = store.snapshot();
    reset(&mut settings);
    store.publish_merged(&mut settings, &[])
}

/// A backup made before `LAYOUT` existed carries only the old orders. They
/// would have no effect next to an arrangement that is already saved here.
pub(crate) fn replaced_by_old_backup(imported: &HashSet<&str>) -> bool {
    !imported.contains(LAYOUT) && OLD_KEYS.iter().any(|key| imported.contains(key))
}
pub(crate) fn forget_layout(settings: &mut Settings) {
    settings.set_string(LAYOUT, EMPTY);
}

#[cfg(test)]
mod tests;
