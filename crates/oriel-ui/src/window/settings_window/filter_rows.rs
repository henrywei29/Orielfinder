//! Search conditions also apply in the main window when the search window is off.
use super::{
    pair_list::{Editing, Pair, PairList, Parsed},
    *,
};
use oriel_core::{
    search_filter::{filters_to_json, SearchFilter},
    settings::KEY_SEARCH_FILTERS_JSON,
};

impl Pair for SearchFilter {
    const LIST: PairList = PairList {
        title: Some(TextKey::Settings_Filters),
        edit: "search.filtersEdit",
        reset: "search.filtersReset",
        prefix: "search.filters.",
        names: [TextKey::Name, TextKey::Settings_FilterCondition],
        number: 3,
    };
    const SETTING: &'static str = KEY_SEARCH_FILTERS_JSON;

    fn parse([name, condition]: [&str; 2]) -> Parsed<Self> {
        if !oriel_search::is_filter_name(name) {
            return Err([true, false]);
        }
        // A whitespace-only condition is still a draft. The hint is only about names.
        Self::from_fields(name, condition).map_err(|_| [false, false])
    }

    fn texts(&self) -> [&str; 2] {
        self.fields()
    }

    fn is_called(&self, name: &str) -> bool {
        self.is_called(name)
    }

    fn saved_in(settings: &Settings) -> Vec<Self> {
        settings.search_filters()
    }

    fn to_json(entries: &[Self]) -> String {
        filters_to_json(entries)
    }

    fn is_shown(_: &Settings) -> bool {
        true
    }

    fn is_enabled(_: &Settings) -> bool {
        true
    }

    fn example() -> Self {
        let strings = language::strings();
        Self::from_fields(
            strings.t(TextKey::Settings_FilterNameExample),
            strings.t(TextKey::Settings_FilterConditionExample),
        )
        .expect("the filter example has both fields")
    }

    fn help() -> String {
        language::strings()
            .t(TextKey::Settings_FilterFormat)
            .to_owned()
    }

    fn editing(state: &mut State) -> &mut Editing<Self> {
        &mut state.search_filters
    }
}
