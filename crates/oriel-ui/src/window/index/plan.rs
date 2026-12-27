//! Only changes in membership or scope require a new service.

use super::cache::Kind;
use oriel_fs::index::drives::Volume;
use std::collections::BTreeMap;

type Id = (Kind, u32);
pub(super) type Volumes = BTreeMap<Id, Volume>;

pub(super) struct Changes {
    pub remove: Vec<Id>,
    pub add: Vec<(Kind, Volume)>,
}

pub(super) fn changes(current: &Volumes, found: Vec<(Kind, Volume)>) -> Changes {
    let mut wanted = Volumes::new();
    for (kind, drive) in found {
        // Prefer the already connected drive over a later clone, even with a lower letter.
        let id = (kind, drive.serial);
        if current.get(&id).is_some_and(|old| old.root == drive.root) {
            wanted.insert(id, drive);
        } else {
            wanted.entry(id).or_insert(drive);
        }
    }
    let remove = current
        .keys()
        .filter(|id| !wanted.contains_key(id))
        .copied()
        .collect();
    let add = wanted
        .into_iter()
        .filter(|(id, drive)| current.get(id) != Some(drive))
        .map(|((kind, _), drive)| (kind, drive));
    Changes {
        remove,
        add: add.collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drive(serial: u32, root: &str) -> (Kind, Volume) {
        let volume = Volume {
            serial,
            root: root.into(),
            folders: vec![root.into()],
        };
        (Kind::External, volume)
    }

    #[test]
    fn a_clone_with_an_earlier_letter_cannot_displace_the_original() {
        let original = drive(7, "Z");
        let current = Volumes::from([((Kind::External, 7), original.1.clone())]);
        let result = changes(&current, vec![drive(7, "E"), original]);
        assert!(result.remove.is_empty() && result.add.is_empty());
    }

    #[test]
    fn unlock_lock_resume_and_exchange() {
        let original = drive(7, "E");
        let current = Volumes::from([((Kind::External, 7), original.1.clone())]);
        let absent = Volumes::new();
        assert!(changes(&absent, vec![]).add.is_empty());
        let unlock = changes(&absent, vec![original.clone()]);
        assert_eq!(unlock.add, std::slice::from_ref(&original));
        let resume = changes(&current, vec![original]);
        assert!(resume.add.is_empty() && resume.remove.is_empty());
        assert_eq!(changes(&current, vec![]).remove, [(Kind::External, 7)]);
        let swap = changes(&current, vec![drive(8, "E")]);
        assert_eq!(swap.remove, [(Kind::External, 7)]);
        assert_eq!(swap.add, [drive(8, "E")]);
        let moved = changes(&current, vec![drive(7, "F")]);
        assert_eq!(moved.add, [drive(7, "F")]);
        assert!(moved.remove.is_empty());
    }
}
