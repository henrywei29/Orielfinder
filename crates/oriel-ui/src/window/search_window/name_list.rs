//! A list of things that are found by their names, although they are not files.

use oriel_search::{AppendEntry, Corpus, LocalDateTime, MatchClass, SearchHooks, Session};
use std::{collections::HashSet, sync::Arc};

/// More are never shown, not even while the user scrolls.
const MOST_NAMES: usize = 500;

/// One of the texts that lead to an item.
pub(super) struct SearchName<'a> {
    pub text: &'a str,
    /// Among equally good matches, the heavier one comes first.
    pub weight: f32,
    /// Matches that are worse than this do not count.
    pub worst_match: MatchClass,
}

struct NameInfo {
    item: usize,
    weight: f32,
    worst_match: MatchClass,
}

pub(super) struct NameList<T> {
    items: Vec<Arc<T>>,
    /// In the order of the names in `corpus`.
    names: Vec<NameInfo>,
    corpus: Corpus,
    session: Session,
}

impl<T> Default for NameList<T> {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            names: Vec::new(),
            corpus: Corpus::default(),
            session: Session::default(),
        }
    }
}

impl<T> NameList<T> {
    pub fn new(items: Vec<T>, names_of: impl Fn(&T) -> Vec<SearchName<'_>>) -> Self {
        let mut list = Self::default();
        for (item, names) in items.iter().map(names_of).enumerate() {
            let texts = names.iter().map(|name| AppendEntry::new(name.text, None));
            // This fails only after four billion names.
            if list.corpus.append_batch(texts).is_err() {
                break;
            }
            list.names.extend(names.iter().map(|name| NameInfo {
                item,
                weight: name.weight,
                worst_match: name.worst_match,
            }));
        }
        list.items = items.into_iter().map(Arc::new).collect();
        list
    }

    /// The best matches first. Each item is there once, however many of its names match.
    pub fn search(&mut self, text: &str, now: LocalDateTime) -> Vec<(Arc<T>, MatchClass)> {
        let Self {
            items,
            names,
            corpus,
            session,
        } = self;
        let hooks = SearchHooks {
            boost: &|id| names[id.0 as usize].weight,
            limit: MOST_NAMES,
            ranked: MOST_NAMES,
            ..SearchHooks::default()
        };
        let mut seen = HashSet::new();
        let matches = session.update(corpus, text, now, &hooks).iter();
        matches
            .map(|found| (&names[found.entry.0 as usize], found.class))
            .filter(|(name, class)| *class <= name.worst_match && seen.insert(name.item))
            .map(|(name, class)| (items[name.item].clone(), class))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window::search::worker::now;

    /// The first text is the name, the others are other words for it.
    type Item = &'static [&'static str];

    fn list(items: &[Item]) -> NameList<Item> {
        NameList::new(items.to_vec(), |item| {
            let name = |(index, text): (usize, &&'static str)| SearchName {
                text,
                weight: if index == 0 { 1.0 } else { 0.0 },
                worst_match: if index == 0 {
                    MatchClass::Tolerant
                } else {
                    MatchClass::WordStart
                },
            };
            item.iter().enumerate().map(name).collect()
        })
    }

    fn found(items: &[Item], text: &str) -> Vec<(&'static str, MatchClass)> {
        let found = list(items).search(text, now());
        found
            .iter()
            .map(|(item, class)| (item[0], *class))
            .collect()
    }

    #[test]
    fn an_item_is_found_once_with_its_best_name() {
        let items: &[Item] = &[&["Bluetooth settings", "bluetooth", "blue"]];
        assert_eq!(
            found(items, "bluetooth"),
            [("Bluetooth settings", MatchClass::Exact)]
        );
    }

    #[test]
    fn names_come_before_other_words() {
        let items: &[Item] = &[&["Display", "sound"], &["Sound"]];
        let names: Vec<_> = found(items, "sound")
            .iter()
            .map(|(name, _)| *name)
            .collect();
        assert_eq!(names, ["Sound", "Display"]);
    }

    #[test]
    fn matches_that_are_too_weak_do_not_count() {
        let items: &[Item] = &[&["Network", "adapter"], &["Adapter options"]];
        assert_eq!(
            found(items, "dapter"),
            [("Adapter options", MatchClass::Substring)]
        );
        assert_eq!(found(items, "adap").len(), 2);
    }

    #[test]
    fn letters_of_pinyin_find_chinese_names() {
        let items: &[Item] = &[&["记事本"], &["画图"]];
        assert_eq!(found(items, "jsb").len(), 1);
        assert_eq!(found(items, "huatu").len(), 1);
    }

    #[test]
    fn an_empty_list_finds_nothing() {
        assert!(found(&[], "a").is_empty());
    }
}
