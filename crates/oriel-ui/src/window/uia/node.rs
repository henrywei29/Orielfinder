//! Pure identities. Entry keys belong to an immutable listing, never to a
//! visual position. Scrolling changes realization, not identity.
use crate::workspace::PaneId;
use std::{collections::HashMap, path::PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(i32)]
pub(super) enum ViewKind {
    Details = 1,
    List,
    Icons,
    Miller,
    Home,
    Recycle,
    Disk,
    Log,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Kind {
    Root,
    Pane,
    View(ViewKind),
    Header,
    HeaderItem(u32),
    Group {
        index: u32,
        revision: u64,
    },
    Row {
        key: u32,
        tree: bool,
    },
    Cell {
        key: u32,
        column: u32,
    },
    Chrome {
        surface: Surface,
        index: u32,
        sub: u32,
    },
}

/// Separate runtime-id namespace from content, including nested chrome parts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub(in crate::window) enum Surface {
    Tabs,
    CommandBar,
    AddressBar,
    Sidebar,
    StatusBar,
    GitBar,
    Preview,
    Palette,
    Help,
    Shelf,
    NavPopup,
    Toast,
    Progress,
    Dialog,
    Search,
    Settings,
    Onboarding,
    QuickLook,
    ArchivePassword,
    DiskUsage,
    IconPicker,
}
impl Surface {
    pub const ALL: [Self; 21] = [
        Self::Tabs,
        Self::CommandBar,
        Self::AddressBar,
        Self::Sidebar,
        Self::StatusBar,
        Self::GitBar,
        Self::Preview,
        Self::Palette,
        Self::Help,
        Self::Shelf,
        Self::NavPopup,
        Self::Toast,
        Self::Progress,
        Self::Dialog,
        Self::Search,
        Self::Settings,
        Self::Onboarding,
        Self::QuickLook,
        Self::ArchivePassword,
        Self::DiskUsage,
        Self::IconPicker,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct Node {
    pub pane: PaneId,
    pub view: ViewKind,
    pub column: u32,
    pub generation: u64,
    pub kind: Kind,
}
impl Node {
    pub fn chrome(surface: Surface, index: u32, sub: u32) -> Self {
        Self {
            kind: Kind::Chrome {
                surface,
                index,
                sub,
            },
            ..Self::ROOT
        }
    }
    pub fn row(self, key: u32, tree: bool) -> Self {
        Self {
            kind: Kind::Row { key, tree },
            ..self
        }
    }
    pub const ROOT: Self = Self {
        pane: PaneId::WINDOW,
        view: ViewKind::Details,
        column: 0,
        generation: 0,
        kind: Kind::Root,
    };

    pub fn runtime_id(self, window: u32) -> Vec<i32> {
        let (kind, key, sub) = match self.kind {
            Kind::Root => (0, 0, 0),
            Kind::Pane => (1, 0, 0),
            Kind::View(_) => (2, 0, 0),
            Kind::Header => (3, 0, 0),
            Kind::HeaderItem(c) => (4, 0, c),
            Kind::Row { key, tree } => (5, key, u32::from(tree)),
            Kind::Cell { key, column } => (6, key, column),
            Kind::Group { index, revision } => (7, index, revision as u32),
            Kind::Chrome {
                surface,
                index,
                sub,
            } => (32 + surface as i32, index, sub),
        };
        vec![
            3,
            window as i32,
            self.pane.0 as i32,
            self.view as i32,
            self.column as i32,
            self.generation as i32,
            (self.generation >> 32) as i32,
            kind,
            key as i32,
            sub as i32,
        ]
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Stamp {
    pub view: ViewKind,
    pub path: PathBuf,
    pub listing: u64,
    pub text: u64,
    pub column: u64,
}
#[derive(Default)]
pub(super) struct Generations {
    next: u64,
    scopes: HashMap<(PaneId, u32), (Stamp, u64)>,
}
impl Generations {
    pub fn get(&mut self, pane: PaneId, column: u32, stamp: Stamp) -> u64 {
        if let Some((_, generation)) = self
            .scopes
            .get(&(pane, column))
            .filter(|(old, _)| *old == stamp)
        {
            return *generation;
        }
        self.next = self.next.saturating_add(1);
        let generation = self.next;
        self.scopes.insert((pane, column), (stamp, generation));
        generation
    }
    pub fn retain(&mut self, visible: impl Fn(PaneId, u32) -> bool) {
        self.scopes.retain(|(p, c), _| visible(*p, *c));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn uia_chrome_runtime_ids_do_not_alias_content_or_other_parts() {
        let mut ids = std::collections::HashSet::new();
        for surface in Surface::ALL {
            for index in [0, 1, u32::MAX] {
                for sub in [0, 1, 2, u32::MAX] {
                    assert!(ids.insert(Node::chrome(surface, index, sub).runtime_id(1)));
                }
            }
        }
        for kind in [
            Kind::Root,
            Kind::Pane,
            Kind::View(ViewKind::Details),
            Kind::Header,
            Kind::HeaderItem(0),
            Kind::Row {
                key: 0,
                tree: false,
            },
            Kind::Cell { key: 0, column: 0 },
        ] {
            assert!(ids.insert(Node { kind, ..Node::ROOT }.runtime_id(1)));
        }
    }
    #[test]
    fn uia_identity_survives_virtualization_and_reorder() {
        let row = Node {
            pane: PaneId(9),
            generation: 17,
            kind: Kind::Row {
                key: 42,
                tree: false,
            },
            ..Node::ROOT
        };
        for realised in [vec![1, 42, 3], vec![42, 1], vec![9]] {
            let position = realised.iter().position(|&key| key == 42);
            assert_eq!(
                position.map(|i| realised[i]),
                realised.contains(&42).then_some(42)
            );
            if let Some(position) = position {
                let projected = Node {
                    kind: Kind::View(ViewKind::Details),
                    ..row
                }
                .row(realised[position], false);
                assert_eq!(row.runtime_id(7), projected.runtime_id(7));
            }
        }
        assert_ne!(
            row,
            Node {
                generation: 18,
                ..row
            }
        );
    }
    #[test]
    fn uia_runtime_ids_are_unique_across_all_identity_components() {
        let base = Node {
            pane: PaneId(2),
            generation: 1,
            kind: Kind::Row {
                key: 1,
                tree: false,
            },
            ..Node::ROOT
        };
        let nodes = [
            base,
            Node {
                pane: PaneId(3),
                ..base
            },
            Node { column: 1, ..base },
            Node {
                generation: 1 << 32,
                ..base
            },
            Node {
                view: ViewKind::List,
                ..base
            },
            Node {
                kind: Kind::Cell { key: 1, column: 0 },
                ..base
            },
        ];
        let ids: std::collections::HashSet<_> =
            nodes.into_iter().map(|n| n.runtime_id(1)).collect();
        assert_eq!(ids.len(), nodes.len());
        assert_ne!(base.runtime_id(1), base.runtime_id(2));
        assert_eq!(base.runtime_id(1)[0], 3); // UiaAppendRuntimeId
    }
    #[test]
    fn uia_generation_never_revives_after_reload_filter_view_or_column_replacement() {
        let mut generations = Generations::default();
        let initial = Stamp {
            view: ViewKind::Details,
            path: "folder-a".into(),
            listing: 1,
            text: 1,
            column: 0,
        };
        let first = generations.get(PaneId(1), 0, initial.clone());
        assert_eq!(first, generations.get(PaneId(1), 0, initial.clone()));
        let reloaded = generations.get(
            PaneId(1),
            0,
            Stamp {
                listing: 2,
                ..initial.clone()
            },
        );
        let filtered = generations.get(
            PaneId(1),
            0,
            Stamp {
                listing: 2,
                text: 3,
                ..initial.clone()
            },
        );
        let switched = generations.get(
            PaneId(1),
            0,
            Stamp {
                view: ViewKind::List,
                ..initial.clone()
            },
        );
        let replaced = generations.get(
            PaneId(1),
            0,
            Stamp {
                path: "folder-b".into(),
                ..initial.clone()
            },
        );
        let returned = generations.get(PaneId(1), 0, initial);
        let unique: std::collections::HashSet<_> =
            [first, reloaded, filtered, switched, replaced, returned]
                .into_iter()
                .collect();
        assert_eq!(unique.len(), 6);
    }
}
