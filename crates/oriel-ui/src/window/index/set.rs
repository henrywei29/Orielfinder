//! All indexes of this program: the main one and any number of others. Each has a file and a
//! service of its own, so one can start, stop or change without a trace in the others.

use super::{
    cache::{self, Kind},
    lock,
    slot::{IndexId, IndexSlot, Notice, Report},
    StatusLine,
};
use oriel_fs::{
    index::{IndexConfig, IndexEvent, IndexService, IndexSnapshot},
    CancellationToken,
};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, Weak,
    },
};

/// What the rest of the program gets to know.
#[derive(Debug)]
pub(super) enum Change {
    /// Of all indexes together.
    Status(StatusLine),
    /// There is one more index or one less.
    Members,
    Index(IndexId, Notice),
}

pub(super) type Announce = Box<dyn Fn(Change) + Send + Sync>;

impl Change {
    pub fn affects_search(&self) -> bool {
        match self {
            // The first ready report can precede installation of a service with a saved index.
            Self::Members | Self::Status(_) | Self::Index(_, Notice::Replaced { .. }) => true,
            // A rename on a removable drive can leave the aggregate count and state unchanged.
            Self::Index(id, Notice::Event(IndexEvent::State(state))) => {
                *id != IndexId::MAIN && state.ready && !state.scanning
            }
            _ => false,
        }
    }
}

struct Other {
    name: Box<str>,
    slot: Arc<IndexSlot>,
}

pub(super) struct Indexes {
    main: Arc<IndexSlot>,
    /// A removed index leaves its slot behind. If it comes back, it has to wait there until the
    /// old service no longer writes the file.
    others: Mutex<Vec<Other>>,
    announced: Mutex<StatusLine>,
    is_stopping: Arc<AtomicBool>,
    report: Report,
    announce: Announce,
}

impl Indexes {
    pub fn new(announce: Announce) -> Arc<Self> {
        Arc::new_cyclic(|indexes: &Weak<Self>| {
            let indexes = indexes.clone();
            let report: Report = Arc::new(move |id, notice| {
                if let Some(indexes) = indexes.upgrade() {
                    indexes.accept(id, notice);
                }
            });
            let is_stopping = Arc::<AtomicBool>::default();
            Self {
                main: IndexSlot::new(IndexId::MAIN, is_stopping.clone(), report.clone()),
                others: Mutex::default(),
                announced: Mutex::new(StatusLine::IDLE),
                is_stopping,
                report,
                announce,
            }
        })
    }

    /// `None` switches it off.
    pub fn replace_main(&self, config: Option<IndexConfig>) {
        self.main.replace(config);
    }

    /// An index with this name is replaced.
    pub fn add(&self, name: &str, config: IndexConfig) -> IndexId {
        let slot = self.slot_named(name);
        slot.replace(Some(config));
        (self.announce)(Change::Members);
        slot.id()
    }

    /// Its file stays, so that the drive need not be read again when it comes back.
    pub fn remove(&self, name: &str) {
        let slot = {
            let others = lock(&self.others);
            let other = others.iter().find(|other| *other.name == *name);
            other.map(|other| other.slot.clone())
        };
        self.switch_off(slot);
    }

    pub fn finish_drive_stops(&self, kind: Kind) {
        for slot in self.drive_slots(Some(kind)) {
            slot.finish_stop();
        }
    }

    fn drive_slots(&self, kind: Option<Kind>) -> Vec<Arc<IndexSlot>> {
        lock(&self.others)
            .iter()
            .filter(|other| {
                cache::id(Path::new(&*other.name)).is_some_and(|id| kind.is_none_or(|k| k == id.0))
            })
            .map(|other| other.slot.clone())
            .collect()
    }

    pub fn remove_drives(&self, keep_late: bool) {
        self.switch_off(self.drive_slots(keep_late.then_some(Kind::External)));
    }

    /// All indexes that are switched on, the main one first.
    pub fn ids(&self) -> Vec<IndexId> {
        let slots = self.slots().into_iter();
        slots
            .filter(|slot| slot.id() == IndexId::MAIN || slot.is_enabled())
            .map(|slot| slot.id())
            .collect()
    }

    /// The number of entries is the one of all indexes. The state is the one of the main index:
    /// while another drive is read for the first time, the search works as usual.
    pub fn status(&self) -> StatusLine {
        let entries = self.slots().iter().map(|slot| slot.status().entries).sum();
        StatusLine {
            entries,
            ..self.main.status()
        }
    }

    /// Of the index that covers `root`.
    pub fn snapshot_for(
        &self,
        root: &Path,
        cancel: &CancellationToken,
    ) -> Option<Arc<IndexSnapshot>> {
        let mut services = self.services().into_iter();
        services.find_map(|service| service.snapshot_for(root, cancel))
    }

    pub fn snapshot_of(&self, id: IndexId) -> Option<Arc<IndexSnapshot>> {
        let slot = self.slots().into_iter().find(|slot| slot.id() == id)?;
        slot.service()?.snapshot()
    }

    /// Everything that can be searched now, or `None` while the main index is not ready: most
    /// files would be missing without anybody seeing why.
    pub fn full_snapshots(&self, cancel: &CancellationToken) -> Option<Vec<Arc<IndexSnapshot>>> {
        let main = self.main.service()?.snapshot_until(cancel)?;
        let others = self.slots().into_iter().skip(1);
        let others = others.filter_map(|slot| slot.service()?.snapshot_until(cancel));
        Some(std::iter::once(main).chain(others).collect())
    }

    pub fn rebuild(&self) {
        for service in self.services() {
            service.rebuild();
        }
    }

    pub fn folders_changed(&self, folders: &[PathBuf]) {
        for service in self.services() {
            service.folders_changed(folders);
        }
    }

    /// The program ends. Nothing starts any more.
    pub fn stop(&self) {
        self.is_stopping.store(true, Ordering::Release);
        for slot in self.slots() {
            slot.stop();
        }
    }

    pub fn release(&self) {
        for slot in self.slots() {
            slot.release();
        }
    }

    #[cfg(not(feature = "release"))]
    pub fn main(&self) -> &IndexSlot {
        &self.main
    }

    pub(super) fn slot_named(&self, name: &str) -> Arc<IndexSlot> {
        let mut others = lock(&self.others);
        if let Some(other) = others.iter().find(|other| *other.name == *name) {
            return other.slot.clone();
        }
        let id = IndexId(others.len() + 1);
        let slot = IndexSlot::new(id, self.is_stopping.clone(), self.report.clone());
        others.push(Other {
            name: name.into(),
            slot: slot.clone(),
        });
        slot
    }

    fn switch_off(&self, slots: impl IntoIterator<Item = Arc<IndexSlot>>) {
        let mut has_changed = false;
        for slot in slots {
            if slot.is_enabled() {
                slot.replace(None);
                has_changed = true;
            }
        }
        if has_changed {
            (self.announce)(Change::Members);
        }
    }

    /// The main one is the first.
    fn slots(&self) -> Vec<Arc<IndexSlot>> {
        let others = lock(&self.others);
        let others = others.iter().map(|other| other.slot.clone());
        std::iter::once(self.main.clone()).chain(others).collect()
    }

    fn services(&self) -> Vec<Arc<IndexService>> {
        let slots = self.slots();
        slots.iter().filter_map(|slot| slot.service()).collect()
    }

    fn accept(&self, id: IndexId, notice: Notice) {
        match notice {
            Notice::StatusChanged => self.announce_status(),
            notice => (self.announce)(Change::Index(id, notice)),
        }
    }

    fn announce_status(&self) {
        let status = {
            let mut announced = lock(&self.announced);
            let status = self.status();
            if *announced == status {
                return;
            }
            *announced = status;
            status
        };
        (self.announce)(Change::Status(status));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oriel_core::test_root::TestDir;
    use oriel_fs::index::{IndexState, IndexUpdates};
    use std::{
        fs,
        time::{Duration, Instant},
    };

    /// Only against a hang: every wait ends as soon as what it waits for is there.
    const HANG: Duration = Duration::from_secs(120);

    /// Indexes of small folders, and what they have announced.
    struct Fixture {
        indexes: Arc<Indexes>,
        changes: Arc<Mutex<Vec<Change>>>,
        base: PathBuf,
        _dir: TestDir,
    }

    impl Fixture {
        fn new(name: &str) -> Self {
            let dir = TestDir::new("imp019-indexes", name);
            let base = dir.path().canonicalize().unwrap();
            let base = PathBuf::from(base.to_string_lossy().trim_start_matches(r"\\?\"));
            let changes: Arc<Mutex<Vec<Change>>> = Arc::default();
            let log = changes.clone();
            Self {
                indexes: Indexes::new(Box::new(move |change| lock(&log).push(change))),
                changes,
                base,
                _dir: dir,
            }
        }

        fn folder(&self, name: &str) -> PathBuf {
            self.base.join(name)
        }

        fn add_file(&self, folder: &str, name: &str) {
            fs::create_dir_all(self.folder(folder)).unwrap();
            fs::write(self.folder(folder).join(name), b"x").unwrap();
        }

        /// Of the folder with the same name. It has one file.
        fn config(&self, name: &str) -> IndexConfig {
            self.add_file(name, &format!("{name}.txt"));
            IndexConfig {
                roots: Some(vec![self.folder(name)]),
                file: self.base.join("files").join(format!("{name}.bin")),
                updates: IndexUpdates::OnRequest,
                ..Default::default()
            }
        }

        fn wait(&self, what: &str, done: impl Fn(&Self) -> bool) {
            let started = Instant::now();
            while !done(self) {
                assert!(started.elapsed() < HANG, "{what}");
                std::thread::sleep(Duration::from_millis(2));
            }
        }

        fn wait_until_ready(&self, ids: &[IndexId]) {
            self.wait("not all indexes got ready", |fixture| {
                let indexes = &fixture.indexes;
                ids.iter().all(|id| indexes.snapshot_of(*id).is_some())
            });
        }

        fn with_main_and_two_others(name: &str) -> (Self, [IndexId; 2]) {
            let fixture = Self::new(name);
            fixture.indexes.replace_main(Some(fixture.config("main")));
            let ids = ["one", "two"].map(|name| fixture.indexes.add(name, fixture.config(name)));
            fixture.wait_until_ready(&[IndexId::MAIN, ids[0], ids[1]]);
            (fixture, ids)
        }

        fn count(&self, counts: impl Fn(&Change) -> bool) -> usize {
            let changes = lock(&self.changes);
            changes.iter().filter(|change| counts(change)).count()
        }

        fn scans_of(&self, id: IndexId) -> usize {
            self.count(|change| {
                matches!(change, Change::Index(of, Notice::Event(IndexEvent::Scan { .. })) if *of == id)
            })
        }

        fn names(&self, snapshots: &[Arc<IndexSnapshot>]) -> Vec<String> {
            let rows = snapshots.iter().flat_map(|snapshot| {
                let mut rows = snapshot.everything(false);
                std::iter::from_fn(move || rows.next_batch(snapshot)).flatten()
            });
            let names = rows.map(|row| row.name.as_str().to_owned());
            names.filter(|name| name.ends_with(".txt")).collect()
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            self.indexes.stop();
        }
    }

    #[test]
    fn a_ready_external_index_notifies_even_if_the_count_is_unchanged() {
        let ready = |id| {
            let state = IndexState {
                ready: true,
                ..Default::default()
            };
            Change::Index(id, Notice::Event(IndexEvent::State(state))).affects_search()
        };
        assert!(ready(IndexId(1)));
        assert!(!ready(IndexId::MAIN));
    }

    #[test]
    fn a_change_of_one_index_leaves_the_others_alone() {
        let (fixture, [one, two]) = Fixture::with_main_and_two_others("alone");
        let indexes = &fixture.indexes;
        let untouched = |id: IndexId| {
            let before = indexes.snapshot_of(id).unwrap();
            let scans = fixture.scans_of(id);
            let fixture = &fixture;
            move |what: &str| {
                let now = fixture.indexes.snapshot_of(id).unwrap();
                assert!(Arc::ptr_eq(&before, &now), "{what}");
                assert_eq!(fixture.scans_of(id), scans, "{what}");
            }
        };
        let (main_is_untouched, two_is_untouched) = (untouched(IndexId::MAIN), untouched(two));

        fixture.add_file("one", "new.txt");
        assert_eq!(indexes.add("one", fixture.config("one")), one);
        fixture.wait_until_ready(&[one]);
        main_is_untouched("another was replaced");
        two_is_untouched("another was replaced");

        indexes.remove("one");
        assert!(indexes.snapshot_of(one).is_none());
        main_is_untouched("another was removed");
        two_is_untouched("another was removed");

        let three = indexes.add("three", fixture.config("three"));
        fixture.wait_until_ready(&[three]);
        main_is_untouched("another was added");
        two_is_untouched("another was added");

        let mut other_roots = fixture.config("main");
        other_roots.roots = Some(vec![fixture.folder("one")]);
        indexes.replace_main(Some(other_roots));
        fixture.wait("the main index was not replaced", |fixture| {
            let main = fixture.indexes.snapshot_of(IndexId::MAIN);
            main.is_some_and(|main| fixture.names(&[main]).contains(&"one.txt".into()))
        });
        two_is_untouched("the main index was replaced");
    }

    #[test]
    fn all_indexes_are_read_again_when_the_user_asks_for_it() {
        let (fixture, [one, two]) = Fixture::with_main_and_two_others("rebuild");
        let ids = [IndexId::MAIN, one, two];
        assert_eq!(ids.map(|id| fixture.scans_of(id)), [1, 1, 1]);
        fixture.indexes.rebuild();
        fixture.wait("not all indexes were read again", |fixture| {
            ids.iter().all(|id| fixture.scans_of(*id) == 2)
        });
    }

    #[test]
    fn a_folder_is_searched_in_the_index_that_covers_it() {
        let (fixture, [one, _]) = Fixture::with_main_and_two_others("covers");
        let cancel = CancellationToken::default();
        let covering = |folder| {
            let indexes = &fixture.indexes;
            indexes.snapshot_for(&fixture.folder(folder), &cancel)
        };
        let of_one = fixture.indexes.snapshot_of(one).unwrap();
        assert!(Arc::ptr_eq(&covering("one").unwrap(), &of_one));
        assert_eq!(fixture.names(&[covering("main").unwrap()]), ["main.txt"]);
        assert!(covering("elsewhere").is_none());
    }

    #[test]
    fn everything_is_searched_only_with_the_main_index() {
        let fixture = Fixture::new("everything");
        let cancel = CancellationToken::default();
        let one = fixture.indexes.add("one", fixture.config("one"));
        fixture.wait_until_ready(&[one]);
        assert!(fixture.indexes.full_snapshots(&cancel).is_none());

        fixture.indexes.replace_main(Some(fixture.config("main")));
        fixture.wait_until_ready(&[IndexId::MAIN]);
        let all = fixture.indexes.full_snapshots(&cancel).unwrap();
        assert_eq!(fixture.names(&all), ["main.txt", "one.txt"]);

        fixture.indexes.remove("one");
        let all = fixture.indexes.full_snapshots(&cancel).unwrap();
        assert_eq!(fixture.names(&all), ["main.txt"]);
    }

    #[test]
    fn the_status_counts_all_entries_but_only_the_main_index_decides_the_state() {
        let fixture = Fixture::new("status");
        let indexes = &fixture.indexes;
        let state = |ready, scanning, entries| {
            IndexEvent::State(IndexState {
                ready,
                scanning,
                entries,
                ..Default::default()
            })
        };
        let is = |state, entries| indexes.status() == StatusLine { state, entries };
        indexes.main.accept_for_test(state(true, false, 1000));
        assert!(is("ready", 1000));

        let one = indexes.slot_named("00000001.bin");
        one.accept_for_test(state(false, true, 20));
        assert!(is("ready", 1020), "another index is read the first time");
        one.accept_for_test(IndexEvent::Error);
        assert!(is("ready", 1000), "another index has failed");
        one.accept_for_test(state(true, false, 30));
        indexes.main.accept_for_test(state(true, true, 1000));
        assert!(is("building", 1030), "the main index is read again");

        assert_eq!(indexes.ids(), [IndexId::MAIN, one.id()]);
        indexes.remove_drives(false);
        assert!(is("building", 1000));
        assert_eq!(indexes.ids(), [IndexId::MAIN]);
        indexes.replace_main(None);
        assert!(is("disabled", 0));
        assert_eq!(indexes.ids(), [IndexId::MAIN]);
    }

    #[test]
    fn a_status_is_announced_once_and_every_new_member_as_well() {
        let (fixture, _) = Fixture::with_main_and_two_others("announced");
        fixture.indexes.remove("one");
        fixture.indexes.remove("one");
        fixture.indexes.remove("never added");
        let changes = lock(&fixture.changes);
        let mut statuses = Vec::new();
        let mut members = 0;
        for change in changes.iter() {
            match change {
                Change::Status(status) => statuses.push(*status),
                Change::Members => members += 1,
                Change::Index(..) => {}
            }
        }
        assert!(statuses.windows(2).all(|pair| pair[0] != pair[1]));
        assert_eq!(statuses.last(), Some(&fixture.indexes.status()));
        assert_eq!(members, 3);
    }

    #[test]
    fn a_removed_index_closes_its_folder_and_reads_its_file_when_it_comes_back() {
        let (fixture, [one, _]) = Fixture::with_main_and_two_others("comes-back");
        let scans = fixture.scans_of(one);
        assert_eq!(scans, 1);
        fixture.wait("the file was not written", |fixture| {
            fixture.count(|change| {
                matches!(change, Change::Index(id, Notice::Event(IndexEvent::Save { .. })) if *id == one)
            }) > 0
        });
        let slot = fixture.indexes.slot_named("one");
        let previous = Arc::downgrade(&slot.service().unwrap());
        fixture.indexes.remove("one");
        let moved = fixture.folder("moved");
        fixture.wait("the folder is still open", |fixture| {
            fs::rename(fixture.folder("one"), &moved).is_ok()
        });
        fs::rename(&moved, fixture.folder("one")).unwrap();

        assert_eq!(fixture.indexes.add("one", fixture.config("one")), one);
        fixture.wait_until_ready(&[one]);
        assert!(
            previous.upgrade().is_none(),
            "the old service still owns its snapshot"
        );
        assert_eq!(fixture.scans_of(one), scans);
    }

    /// The old and the new service write the same file, so they must never run together.
    #[test]
    fn of_many_changes_in_a_row_the_last_one_counts() {
        let fixture = Fixture::new("last-one");
        for _ in 0..20 {
            fixture.indexes.add("one", fixture.config("one"));
            fixture.indexes.remove("one");
        }
        let mut last = fixture.config("two");
        last.file = fixture.config("one").file;
        let id = fixture.indexes.add("one", last);
        fixture.wait_until_ready(&[id]);
        let snapshot = fixture.indexes.snapshot_of(id).unwrap();
        assert_eq!(fixture.names(&[snapshot]), ["two.txt"]);
    }

    #[test]
    fn nothing_starts_or_is_announced_after_the_end() {
        let (fixture, [one, two]) = Fixture::with_main_and_two_others("end");
        fixture.indexes.stop();
        // What was on its way when it ended may still arrive.
        let services = fixture.indexes.services();
        assert_eq!(services.len(), 3);
        assert!(services.iter().all(|service| service.snapshot().is_none()));
        drop(services);
        fixture.indexes.release();
        assert!(fixture.indexes.services().is_empty());

        let count = lock(&fixture.changes).len();
        fixture.indexes.replace_main(Some(fixture.config("main")));
        fixture.indexes.remove_drives(false);
        for id in [IndexId::MAIN, one, two] {
            assert!(fixture.indexes.snapshot_of(id).is_none());
        }
        let new = lock(&fixture.changes)
            .drain(count..)
            .filter(|change| !matches!(change, Change::Members))
            .count();
        assert_eq!(new, 0);
    }

    #[test]
    fn changes_made_by_this_program_reach_every_index() {
        let fixture = Fixture::new("own-changes");
        let watched = |name: &str| IndexConfig {
            updates: IndexUpdates::Watched,
            ..fixture.config(name)
        };
        fixture.indexes.replace_main(Some(watched("main")));
        let one = fixture.indexes.add("one", watched("one"));
        fixture.wait_until_ready(&[IndexId::MAIN, one]);
        for (id, name) in [(IndexId::MAIN, "main"), (one, "one")] {
            fixture.add_file(name, "new.txt");
            fixture.indexes.folders_changed(&[fixture.folder(name)]);
            // The next search waits for it.
            let snapshot = fixture.indexes.snapshot_of(id).unwrap();
            let names = fixture.names(&[snapshot]);
            assert!(names.contains(&"new.txt".into()), "{name}: {names:?}");
        }
    }
}
