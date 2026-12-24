//! Process-language scopes for concurrent tests; never compiled into the product.
use oriel_core::{
    catalogue::{current, lookup, set_language, Key},
    language::Lang,
};

use std::{
    cell::RefCell,
    marker::PhantomData,
    sync::{Mutex, MutexGuard},
};

static LANGUAGE: Mutex<()> = Mutex::new(());
thread_local! {
    static SCOPE: RefCell<(usize, Option<MutexGuard<'static, ()>>)> = const { RefCell::new((0, None)) };
}

pub struct ProcessLanguage {
    // Drop must run on the thread which acquired the mutex.
    _thread: PhantomData<MutexGuard<'static, ()>>,
    previous: (Lang, bool),
}

impl ProcessLanguage {
    pub fn capture() -> Self {
        SCOPE.with_borrow_mut(|(depth, guard)| {
            if *depth == 0 {
                *guard = Some(LANGUAGE.lock().unwrap_or_else(|e| e.into_inner()));
            }
            *depth += 1;
        });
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
        Self {
            previous,
            _thread: PhantomData,
        }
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
        SCOPE.with_borrow_mut(|(depth, guard)| {
            *depth -= 1;
            if *depth == 0 {
                *guard = None;
            }
        });
    }
}
