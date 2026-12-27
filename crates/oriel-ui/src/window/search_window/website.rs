//! The first row while the user writes a search on the web or an address.

use super::rows::Row;
use crate::strings::Strings;
use oriel_core::{
    catalogue::Key,
    settings::Settings,
    web_search::{web_target, WebSearch, WebTarget},
};

pub(super) struct Websites {
    searches: Vec<WebSearch>,
    strings: &'static Strings,
}

impl Websites {
    /// `None` if the user has switched it off.
    pub fn from_settings(settings: &Settings, strings: &'static Strings) -> Option<Self> {
        settings.search_window_web_enabled().then(|| Self {
            searches: settings.web_searches(strings.lang()),
            strings,
        })
    }

    pub fn row_for(&self, text: &str) -> Option<Row> {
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
