//! Process-language scopes for serial tests; never compiled into the product.
use oriel_core::{
    catalogue::{current, lookup, set_language, Key},
    language::Lang,
};

pub struct ProcessLanguage {
    previous: (Lang, bool),
}

impl ProcessLanguage {
    pub fn capture() -> Self {
        // There is no public state getter. Match the observable catalogue to an
        // explicit selection, including pseudo mode, without adding a product API.
        let previous = Lang::ALL
            .into_iter()
            .flat_map(|lang| [false, true].map(|pseudo| (lang, pseudo)))
            .find(|&(lang, pseudo)| {
                Key::ALL
                    .iter()
                    .all(|&key| current(key) == lookup(lang, key, pseudo))
            })
            .expect("serial test has a valid process language");
        Self { previous }
    }

    pub fn set(lang: Lang, pseudo: bool) -> Self {
        let restore = Self::capture();
        set_language(lang, pseudo);
        restore
    }
}

impl Drop for ProcessLanguage {
    fn drop(&mut self) {
        set_language(self.previous.0, self.previous.1);
    }
}
