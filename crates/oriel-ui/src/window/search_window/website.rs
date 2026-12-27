//! The first row while the user writes a search on the web or an address.

use super::rows::Row;
use crate::strings::Strings;
use oriel_core::{
    catalogue::Key,
    settings::Settings,
    web_search::{suggestion_query, web_target, SuggestionQuery, WebSearch, WebTarget},
};

pub(super) struct Websites {
    searches: Vec<WebSearch>,
    strings: &'static Strings,
    enabled: bool,
    suggestions: bool,
}

impl Websites {
    pub fn from_settings(settings: &Settings, strings: &'static Strings) -> Self {
        Self {
            searches: settings.web_searches(strings.lang()),
            strings,
            enabled: settings.search_window_web_enabled(),
            suggestions: settings.search_window_suggestions_enabled(),
        }
    }

    pub fn refresh(&mut self, settings: &Settings) -> bool {
        let updated = Self::from_settings(settings, self.strings);
        let changed = self.enabled != updated.enabled
            || self.suggestions != updated.suggestions
            || self.searches != updated.searches;
        *self = updated;
        changed
    }

    pub fn suggestions_for(&self, text: &str) -> Option<SuggestionQuery> {
        if !self.enabled || !self.suggestions {
            return None;
        }
        suggestion_query(text, &self.searches)
    }

    pub fn row_for(&self, text: &str) -> Option<Row> {
        if !self.enabled {
            return None;
        }
        let target = web_target(text, &self.searches, self.strings.lang())?;
        Some(match target {
            WebTarget::Address(address) => Row::website(address.clone(), address),
            WebTarget::Search {
                site,
                words,
                address,
            } => {
                let key = Key::SearchWindow_SearchWeb;
                Row::website(self.strings.fmt(key, &[&site, &words]), address)
            }
        })
    }
}
