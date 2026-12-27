//! Sidebar contents for the unit tests of this folder.
use super::*;

pub(super) fn drive(letter: char) -> DriveInfo {
    DriveInfo {
        root: format!(r"{letter}:\").into(),
        letter,
        kind: oriel_shell::home::DriveKind::Fixed,
        label: "disk".into(),
        unc: None,
        total: Some(100),
        free: Some(50),
    }
}

pub(super) fn favorite(name: &str, depth: usize) -> favorite_rows::Row {
    favorite_rows::Row {
        folder: oriel_core::favorites::QuickFolder {
            name: name.into(),
            path: name.into(),
        },
        depth,
    }
}

/// Everything is shown and expanded: the favorites `a` and `b`, the labels, the
/// drives C and D, the cloud drive S and the network drive Z.
pub(super) fn full_sidebar() -> SidebarState {
    let mut side = SidebarState::new(&Settings::default());
    side.show.favorites = true;
    side.show.labels_expanded = true;
    side.favorites.rows = vec![favorite("a", 0), favorite("b", 0)];
    side.drives = vec![drive('C'), drive('D')];
    side.cloud_drives = vec![drive('S')];
    side.network_drives = vec![drive('Z')];
    side
}

/// The entries a group lists, such as `drives:C:\`. `None` if it is not there.
pub(super) fn listed(side: &SidebarState, section: Section) -> Option<Vec<String>> {
    let groups = side.groups();
    let group = groups.iter().find(|group| group.section == section)?;
    let ids = group.rows.iter().filter_map(|row| side.entry_id(row.hit));
    Some(ids.map(|id| id.to_string()).collect())
}
