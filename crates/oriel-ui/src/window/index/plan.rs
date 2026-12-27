//! Only changes in membership or scope require a new service.

use oriel_fs::index::drives::Volume;
use std::collections::BTreeMap;

pub(super) type Volumes = BTreeMap<u32, Volume>;

pub(super) struct Changes {
    pub remove: Vec<u32>,
    pub add: Vec<Volume>,
}

pub(super) fn changes(current: &Volumes, found: Vec<Volume>) -> Changes {
    let mut wanted = Volumes::new();
    for drive in found {
        // Prefer the already connected drive over a later clone, even with a lower letter.
        let id = drive.serial;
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
        .into_values()
        .filter(|drive| current.get(&drive.serial) != Some(drive));
    Changes {
        remove,
        add: add.collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drive(serial: u32, root: &str) -> Volume {
        Volume {
            serial,
            root: root.into(),
            folders: vec![root.into()],
        }
    }

    #[test]
    fn a_clone_with_an_earlier_letter_cannot_displace_the_original() {
        let original = drive(7, "Z");
        let current = Volumes::from([(7, original.clone())]);
        let result = changes(&current, vec![drive(7, "E"), original]);
        assert!(result.remove.is_empty() && result.add.is_empty());
    }

    #[test]
    fn unlock_lock_resume_and_exchange() {
        let original = drive(7, "E");
        let current = Volumes::from([(7, original.clone())]);
        let absent = Volumes::new();
        assert!(changes(&absent, vec![]).add.is_empty());
        let unlock = changes(&absent, vec![original.clone()]);
        assert_eq!(unlock.add, std::slice::from_ref(&original));
        let resume = changes(&current, vec![original]);
        assert!(resume.add.is_empty() && resume.remove.is_empty());
        assert_eq!(changes(&current, vec![]).remove, [7]);
        let swap = changes(&current, vec![drive(8, "E")]);
        assert_eq!(swap.remove, [7]);
        assert_eq!(swap.add, [drive(8, "E")]);
        let moved = changes(&current, vec![drive(7, "F")]);
        assert_eq!(moved.add, [drive(7, "F")]);
        assert!(moved.remove.is_empty());
    }
}
