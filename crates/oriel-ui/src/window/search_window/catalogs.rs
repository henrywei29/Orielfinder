//! One catalog for each index. If an index has changed, only its own catalog is built again.

use super::{
    boosts::BoostTrie,
    catalog::{Catalog, CatalogKey, RankedFiles},
    engine::Wanted,
    found::Found,
};
use crate::window::index::IndexId;
use oriel_fs::index::IndexSnapshot;
use oriel_search::{LocalDateTime, Picks, SavedFilters};
use std::{
    collections::HashSet,
    sync::{Arc, Weak},
    time::{Duration, Instant},
};

#[derive(Default)]
pub(super) struct FoundFiles {
    /// The best ones, in order.
    pub files: Vec<Found>,
    pub total_matches: usize,
}

/// A catalog that has just been completed, for the log.
pub(super) struct Built {
    pub entries: usize,
    pub ms: f64,
    pub bytes: usize,
}

struct IndexCatalog {
    id: IndexId,
    // The same drive gets its old id back, but none of its outstanding loads.
    lifetime: Arc<()>,
    /// Answers, even while it is still being built.
    active: Option<Catalog>,
    /// Newer. Takes the place of `active` as soon as it is complete.
    replacement: Option<Catalog>,
    is_loading: bool,
    has_to_load_again: bool,
}

impl IndexCatalog {
    fn new(id: IndexId) -> Self {
        Self {
            id,
            lifetime: Arc::new(()),
            active: None,
            replacement: None,
            is_loading: false,
            has_to_load_again: false,
        }
    }

    fn is_building(&self) -> bool {
        self.active.as_ref().is_some_and(|cat| !cat.is_complete())
    }

    /// Nothing more comes from this index, unless it changes.
    fn is_complete(&self) -> bool {
        match &self.active {
            Some(catalog) => catalog.is_complete(),
            None => !self.is_loading,
        }
    }
}

#[derive(Default)]
pub(super) struct Catalogs {
    all: Vec<IndexCatalog>,
}

impl Catalogs {
    /// Forgets the catalogs of all other indexes. Returns whether there was one.
    pub fn set_indexes(&mut self, ids: &[IndexId]) -> bool {
        let count = self.all.len();
        self.all.retain(|index| ids.contains(&index.id));
        let has_lost_one = self.all.len() < count;
        for &id in ids {
            if self.all.iter().all(|index| index.id != id) {
                self.all.push(IndexCatalog::new(id));
            }
        }
        has_lost_one
    }

    pub fn ids(&self) -> Vec<IndexId> {
        self.all.iter().map(|index| index.id).collect()
    }

    pub fn ids_without_catalog(&self) -> Vec<IndexId> {
        let missing = self.all.iter().filter(|index| index.active.is_none());
        missing.map(|index| index.id).collect()
    }

    pub fn has_catalog_of(&self, id: IndexId) -> bool {
        let mut all = self.all.iter();
        all.any(|index| index.id == id && index.active.is_some())
    }

    pub fn is_empty(&self) -> bool {
        self.active().next().is_none()
    }

    /// A reply is usable only while this catalog still exists.
    pub fn begin_loading(&mut self, id: IndexId) -> Option<Weak<()>> {
        let index = self.index(id)?;
        index.has_to_load_again = index.is_loading;
        if std::mem::replace(&mut index.is_loading, true) {
            return None;
        }
        Some(Arc::downgrade(&index.lifetime))
    }

    /// Returns whether it changed in the meantime and has to be loaded again.
    pub fn end_loading(&mut self, id: IndexId) -> bool {
        let Some(index) = self.index(id) else {
            return false;
        };
        index.is_loading = false;
        std::mem::take(&mut index.has_to_load_again)
    }

    pub fn do_not_load_again(&mut self) {
        for index in &mut self.all {
            index.has_to_load_again = false;
        }
    }

    /// Returns whether the index gets its first catalog.
    pub fn accept(
        &mut self,
        id: IndexId,
        snapshot: Arc<IndexSnapshot>,
        show_hidden: bool,
        boosts: BoostTrie,
        now: Instant,
    ) -> bool {
        // The index can be gone by now.
        let Some(index) = self.index(id) else {
            return false;
        };
        let wanted = CatalogKey {
            content_version: snapshot.content_version(),
            show_hidden,
        };
        let is_wanted = |catalog: &Catalog| catalog.key() == wanted;
        let build = || Catalog::new(snapshot, show_hidden, boosts, now);
        match &index.active {
            None => {
                index.active = Some(build());
                index.replacement = None;
                return true;
            }
            Some(active) if is_wanted(active) => index.replacement = None,
            Some(_) if index.replacement.as_ref().is_some_and(is_wanted) => {}
            Some(_) => index.replacement = Some(build()),
        }
        false
    }

    pub fn is_building(&self) -> bool {
        self.all.iter().any(IndexCatalog::is_building)
    }

    pub fn has_replacement(&self) -> bool {
        self.all.iter().any(|index| index.replacement.is_some())
    }

    pub fn are_complete(&self) -> bool {
        self.all.iter().all(IndexCatalog::is_complete)
    }

    /// All catalogs grow at the same pace, so a small one is soon there and the others do not
    /// wait for a large one.
    pub fn build_active(&mut self, budget: Duration, clock: &dyn Fn() -> Instant) -> Option<Built> {
        let building = self.all.iter_mut().filter(|index| index.is_building());
        let building = building.filter_map(|index| index.active.as_mut());
        let smallest = building.min_by_key(|catalog| catalog.entry_count())?;
        smallest.ingest_slice(budget, clock);
        built(smallest, clock)
    }

    /// Returns something if a catalog was replaced.
    pub fn build_replacement(
        &mut self,
        budget: Duration,
        clock: &dyn Fn() -> Instant,
    ) -> Option<Built> {
        let mut all = self.all.iter_mut();
        let index = all.find(|index| index.replacement.is_some())?;
        let replacement = index.replacement.as_mut()?;
        replacement.ingest_slice(budget, clock);
        let built = built(replacement, clock)?;
        index.active = index.replacement.take();
        Some(built)
    }

    pub fn recompute_boosts(&mut self, boosts: &BoostTrie) {
        for catalog in self
            .all
            .iter_mut()
            .filter_map(|index| index.active.as_mut())
        {
            catalog.recompute_boosts(boosts.clone());
        }
    }

    /// Returns `None` when `superseded()` becomes true in the middle.
    pub fn evaluate(
        &mut self,
        text: &str,
        now: LocalDateTime,
        picks: &Picks,
        filters: &SavedFilters,
        wanted: Wanted,
        superseded: impl Fn() -> bool,
    ) -> Option<FoundFiles> {
        let mut found = Vec::with_capacity(self.all.len());
        for catalog in self
            .all
            .iter_mut()
            .filter_map(|index| index.active.as_mut())
        {
            found.push(catalog.evaluate(text, now, picks, filters, wanted, &superseded)?);
        }
        Some(mixed(found))
    }

    pub fn entry_count(&self) -> usize {
        self.active().map(Catalog::entry_count).sum()
    }

    pub fn heap_bytes(&self) -> usize {
        self.active().map(Catalog::corpus_heap_bytes).sum()
    }

    /// The indexes stay known, and what is being loaded still arrives.
    pub fn release(&mut self) {
        for index in &mut self.all {
            index.active = None;
            index.replacement = None;
        }
    }

    fn active(&self) -> impl Iterator<Item = &Catalog> {
        self.all.iter().filter_map(|index| index.active.as_ref())
    }

    fn index(&mut self, id: IndexId) -> Option<&mut IndexCatalog> {
        self.all.iter_mut().find(|index| index.id == id)
    }
}

fn built(catalog: &Catalog, clock: &dyn Fn() -> Instant) -> Option<Built> {
    catalog.is_complete().then(|| Built {
        entries: catalog.entry_count(),
        ms: catalog.build_elapsed_ms(clock()),
        bytes: catalog.corpus_heap_bytes(),
    })
}

/// Puts the files of all indexes in the order that they would have in a single one.
fn mixed(lists: Vec<RankedFiles>) -> FoundFiles {
    let is_mixed = lists.len() > 1;
    let mut total_matches = lists.iter().map(|list| list.total_matches).sum();
    let mut files: Vec<_> = lists.into_iter().flat_map(|list| list.files).collect();
    if is_mixed {
        files.sort_by(|(a, _), (b, _)| a.cmp(b));
        // The indexes are not to overlap. If they do, nobody wants to see a file twice.
        let count = files.len();
        let mut addresses = HashSet::with_capacity(count);
        files.retain(|(_, found)| addresses.insert(found.row.address().to_uppercase()));
        total_matches -= count - files.len();
    }
    FoundFiles {
        files: files.into_iter().map(|(_, found)| found).collect(),
        total_matches,
    }
}

#[cfg(test)]
impl Catalogs {
    pub(super) fn is_loading(&self) -> bool {
        self.all.iter().any(|index| index.is_loading)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oriel_fs::index::SyntheticRow;
    use std::path::Path;

    const OTHER: IndexId = IndexId(1);

    fn accept(catalogs: &mut Catalogs, id: IndexId, version: u64) -> bool {
        let rows: [SyntheticRow; 0] = [];
        let roots = [(Path::new(r"E:\"), &rows[..])];
        let snapshot = Arc::new(IndexSnapshot::synthetic_for_test(&roots, version));
        catalogs.accept(id, snapshot, false, BoostTrie::default(), Instant::now())
    }

    #[test]
    fn what_arrives_for_an_index_that_is_gone_is_dropped() {
        let mut catalogs = Catalogs::default();
        assert!(!catalogs.set_indexes(&[IndexId::MAIN, OTHER]));
        let loading = catalogs.begin_loading(OTHER).unwrap();
        assert!(catalogs.set_indexes(&[IndexId::MAIN]));
        assert!(loading.upgrade().is_none());
        assert!(!catalogs.end_loading(OTHER));
        assert!(!accept(&mut catalogs, OTHER, 1));
        assert!(catalogs.is_empty());
        assert!(catalogs.begin_loading(OTHER).is_none());
    }

    #[test]
    fn an_index_is_loaded_once_more_if_it_changes_while_it_is_loaded() {
        let mut catalogs = Catalogs::default();
        catalogs.set_indexes(&[IndexId::MAIN, OTHER]);
        assert!(catalogs.begin_loading(OTHER).is_some());
        assert!(catalogs.begin_loading(OTHER).is_none());
        assert!(catalogs.begin_loading(OTHER).is_none());
        // The other indexes do not wait for this one.
        assert!(catalogs.begin_loading(IndexId::MAIN).is_some());
        assert!(!catalogs.end_loading(IndexId::MAIN));
        assert!(catalogs.end_loading(OTHER));
        assert!(catalogs.begin_loading(OTHER).is_some());
        assert!(!catalogs.end_loading(OTHER));

        assert!(catalogs.begin_loading(OTHER).is_some());
        assert!(catalogs.begin_loading(OTHER).is_none());
        catalogs.do_not_load_again();
        assert!(!catalogs.end_loading(OTHER));
    }

    #[test]
    fn known_content_is_not_built_again() {
        let mut catalogs = Catalogs::default();
        catalogs.set_indexes(&[OTHER]);
        assert!(accept(&mut catalogs, OTHER, 1));
        assert!(!accept(&mut catalogs, OTHER, 1));
        assert!(!catalogs.has_replacement());
        assert!(!accept(&mut catalogs, OTHER, 2));
        assert!(catalogs.has_replacement());
        // What is already built of it stays: one more step completes it.
        let clock = Instant::now;
        assert!(catalogs.build_replacement(Duration::ZERO, &clock).is_none());
        assert!(!accept(&mut catalogs, OTHER, 2));
        assert!(catalogs.build_replacement(Duration::ZERO, &clock).is_some());

        assert!(!accept(&mut catalogs, OTHER, 3));
        assert!(catalogs.has_replacement());
        // It is the old content again, so nothing has to take its place any more.
        assert!(!accept(&mut catalogs, OTHER, 2));
        assert!(!catalogs.has_replacement());
    }
}
