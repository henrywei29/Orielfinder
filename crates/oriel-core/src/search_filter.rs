//! Conditions of a search that the user has given a name. Which names can be used is up to
//! `oriel_search::is_filter_name`: only the search knows what already means something else.

use crate::pairs;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchFilter {
    name: String,
    condition: String,
}

impl SearchFilter {
    /// The error says which of the two fields is empty.
    pub fn from_fields(name: &str, condition: &str) -> Result<Self, [bool; 2]> {
        let missing = [name.trim().is_empty(), condition.trim().is_empty()];
        if missing.contains(&true) {
            return Err(missing);
        }
        Ok(Self {
            name: name.to_owned(),
            condition: condition.to_owned(),
        })
    }

    pub fn fields(&self) -> [&str; 2] {
        [&self.name, &self.condition]
    }

    pub fn is_called(&self, name: &str) -> bool {
        self.name.to_lowercase() == name.to_lowercase()
    }
}

/// Rows with an empty field are left out. `None` if it is no list at all.
pub fn filters_from_json(json: &str) -> Option<Vec<SearchFilter>> {
    pairs::from_json(json, |[name, condition]| {
        SearchFilter::from_fields(name, condition).ok()
    })
}

pub fn filters_to_json(filters: &[SearchFilter]) -> String {
    pairs::to_json(filters.iter().map(SearchFilter::fields))
}
