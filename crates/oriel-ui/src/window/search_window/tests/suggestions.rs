//! The fake service holds each reply until the test releases it. No network or window.
use super::*;
use crate::window::search_window::suggestions::Source;
use oriel_core::settings::KEY_SEARCH_WINDOW_SUGGESTIONS;
use oriel_shell::suggestions::CancelToken;

struct Call {
    words: String,
    cancel: CancelToken,
    answer: mpsc::Sender<Option<Vec<String>>>,
}

struct Search {
    h: Harness,
    clock: Arc<TestClock>,
    calls: mpsc::Receiver<Call>,
    log: PerfLog,
    store: SettingsStore,
}

impl Search {
    fn new(settings: Settings, wanted: Wanted) -> Self {
        Self::with_config(settings, wanted, without_index())
    }

    fn with_config(mut settings: Settings, wanted: Wanted, config: EngineConfig) -> Self {
        let clock = TestClock::new();
        let log = PerfLog::default();
        let (send, calls) = mpsc::channel();
        let source: Source = Arc::new(move || {
            let send = send.clone();
            Box::new(move |query, cancel| {
                let (answer, reply) = mpsc::channel();
                send.send(Call {
                    words: query.words().into(),
                    cancel: cancel.clone(),
                    answer,
                })
                .ok()?;
                reply.recv_timeout(TIMEOUT).ok()?
            })
        });
        let config = EngineConfig {
            suggestion_source: Some(source),
            clock: clock.clock_fn(),
            perf_sink: log.sink(),
            ..config
        };
        if settings
            .string_value(KEY_SEARCH_WINDOW_COMMANDS_JSON)
            .is_none_or(str::is_empty)
        {
            settings.set_string(KEY_SEARCH_WINDOW_COMMANDS_JSON, "[]");
        }
        let store = SettingsStore::new(&settings, PathBuf::new());
        let mut h = Harness::new(store.clone(), config);
        h.engine.opened_for(wanted, clock.now()).unwrap();
        h.step();
        Self {
            h,
            clock,
            calls,
            log,
            store,
        }
    }

    fn usual() -> Self {
        Self::new(Settings::default(), Wanted::Everything)
    }

    fn edit(&mut self, text: &str, composing: bool) -> u64 {
        let generation = self.h.engine.edit(text, self.clock.now(), composing);
        self.h.step();
        generation
    }

    fn wait(&mut self, ms: u64) {
        self.clock.advance(Duration::from_millis(ms));
        self.h.step();
    }

    fn call(&self) -> Call {
        self.calls.recv_timeout(TIMEOUT).unwrap()
    }

    /// Another thread asks, so a request takes a moment to arrive.
    fn asks_nothing(&self) -> bool {
        self.calls.recv_timeout(Duration::from_millis(50)).is_err()
    }

    fn start(&mut self, text: &str) -> Call {
        self.edit(text, false);
        self.wait(150);
        self.call()
    }

    fn finish(&mut self, call: Call, answer: Option<Vec<String>>) {
        self.h.step_after(|| call.answer.send(answer).unwrap());
    }
}

#[test]
fn only_committed_words_after_a_pause_are_sent() {
    let mut s = Search::usual();
    for text in ["r", "re", "rea", "read", "readm", "readme", "g", "g "] {
        s.edit(text, false);
        s.wait(500);
    }
    s.edit("g 天", false);
    s.wait(149);
    assert!(s.asks_nothing(), "too early");
    for text in ["g 天", "g 天qi", "g 天气"] {
        s.edit(text, true);
        s.wait(1000);
        assert!(s.asks_nothing(), "still composing");
    }
    s.edit("g 天气", false);
    s.wait(149);
    assert!(s.asks_nothing(), "too early");
    s.wait(1);
    let call = s.call();
    assert_eq!(call.words, "天气");
    s.finish(call, None);
    s.wait(3000);
    assert!(s.asks_nothing());
}

#[test]
fn disabled_switches_and_dialogs_never_ask() {
    for key in [KEY_SEARCH_WINDOW_WEB_ENABLED, KEY_SEARCH_WINDOW_SUGGESTIONS] {
        let mut settings = Settings::default();
        settings.set_bool(key, false);
        let mut s = Search::new(settings, Wanted::Everything);
        s.edit("g secret", false);
        s.wait(1000);
        assert!(s.asks_nothing());
    }
    let mut s = Search::new(Settings::default(), Wanted::Files);
    s.edit("g secret", false);
    s.wait(1000);
    assert!(s.h.engine.take().unwrap().rows.is_empty());
    assert!(s.asks_nothing());
}

#[test]
fn a_shared_command_keyword_never_sends_arguments() {
    let mut settings = Settings::default();
    settings.set_string(
        KEY_SEARCH_WINDOW_COMMANDS_JSON,
        r#"[["g","tool.exe {query}"]]"#,
    );
    let mut s = Search::new(settings, Wanted::Everything);
    s.edit("g argument", false);
    s.wait(500);
    let results = s.h.engine.take().unwrap();
    assert!(matches!(results.rows[0].target, Target::Command(_)));
    assert!(matches!(results.rows[1].target, Target::Website(_)));
    assert!(s.asks_nothing());
}

#[test]
fn a_reply_waiting_for_the_ui_disappears_on_an_edit_or_switch_change() {
    let to_a_file: fn(&mut Search) = |s| {
        s.h.engine.search("readme", s.clock.now());
    };
    let to_other_words: fn(&mut Search) = |s| {
        s.h.engine.search("g 天空", s.clock.now());
    };
    let switch_off: fn(&mut Search) = |s| {
        s.store
            .set(KEY_SEARCH_WINDOW_SUGGESTIONS, false.into())
            .unwrap();
        s.h.engine.settings_changed();
    };
    for change in [to_a_file, to_other_words, switch_off] {
        let mut s = Search::usual();
        let call = s.start("g 天");
        assert_eq!(call.words, "天");
        s.finish(call, Some(vec!["天气".into()]));
        change(&mut s);
        assert_eq!(s.h.engine.take().unwrap().rows.len(), 1);
    }
}

#[test]
fn suggestions_precede_files_and_the_web_query_stays_out_of_saved_picks() {
    let snapshot = snapshot_of(r"D:\Docs", &[file("g report.txt")], 1);
    let mut s = Search::with_config(
        Settings::default(),
        Wanted::Everything,
        ready_config(snapshot),
    );
    s.h.run_until_idle();
    let call = s.start("g report");
    let before = s.h.engine.take().unwrap();
    assert_eq!(names(&before)[1..], ["g report.txt"]);
    assert!(before.query_for_history().is_none());
    s.finish(call, Some(vec!["report template".into()]));
    let mut after = s.h.engine.take().unwrap();
    assert_eq!(names(&after)[1..], ["report template", "g report.txt"]);
    assert_eq!(after.rows[0], before.rows[0]);
    assert!(after.query_for_history().is_none());
    after.remove_suggestions();
    assert_eq!(after.rows, before.rows);
    s.edit("report", false);
    assert_eq!(
        s.h.engine.take().unwrap().query_for_history(),
        Some("report")
    );
}

#[test]
fn enter_opens_the_web_row_even_while_programs_and_suggestions_are_pending() {
    let (lists, source) = slow_lists();
    let config = EngineConfig {
        system_source: Some(source),
        ..without_index()
    };
    let mut s = Search::with_config(Settings::default(), Wanted::Everything, config);
    let mut pending = PendingAction::default();
    let generation = s.edit("g report", false);
    assert_eq!(pending.press(Action::Open, generation, None, 0), None);
    let first = s.h.engine.take().unwrap();
    assert!(!first.complete && first.first_is_settled);
    let action = pending
        .results_shown(generation, shown(&first), 0..1)
        .unwrap();
    assert_eq!(action.row, 0);
    assert_eq!(
        first.rows[action.row].address(),
        "https://www.google.com/search?q=report"
    );
    lists.programs.send(programs(&[])).unwrap();
    lists.settings.send(Vec::new()).unwrap();
    assert!(s.h.wait_for_everything().complete);
}

#[test]
fn completion_does_not_wait_and_numbers_follow_the_displayed_rows() {
    let mut settings = Settings::default();
    settings.set_string(
        KEY_SEARCH_WINDOW_WEB_JSON,
        r#"["go https://www.google.co.uk/search?q={query}&hl=en"]"#,
    );
    let mut s = Search::new(settings, Wanted::Everything);
    let mut pending = PendingAction::default();
    let generation = s.edit("go secret", false);
    let before = s.h.engine.take().unwrap();
    assert!(before.complete && before.first_is_settled);
    assert_eq!(before.rows.len(), 1);
    s.wait(150);
    let call = s.call();
    let lines = (2..=9).map(|n| format!("a&{n}")).collect();
    s.finish(call, Some(lines));
    let after = s.h.engine.take().unwrap();
    assert_eq!(after.rows[0], before.rows[0]);
    assert!(after.complete && after.first_is_settled);
    for number in 2..=9 {
        let index = usize::from(number - 1);
        let action = pending
            .press_number(number, generation, Some(shown(&after)), Some(index))
            .unwrap();
        let row = &after.rows[action.row];
        assert_eq!(row.name, format!("a&{number}"));
        assert_eq!(row.glyph(), before.rows[0].glyph());
        assert_eq!(
            row.address(),
            format!("https://www.google.co.uk/search?q=a%26{number}&hl=en")
        );
    }
}

#[test]
fn performance_events_include_only_time_count_and_success() {
    let mut s = Search::usual();
    let call = s.start("g secret");
    s.finish(call, Some(vec!["a&2".into()]));
    let events = s.log.all();
    let log = format!("{events:?}").to_lowercase();
    for private in ["secret", "a&2", "google", "hl=en"] {
        assert!(!log.contains(private));
    }
    let (_, fields) = events
        .iter()
        .find(|(event, _)| event == "search_window_suggestions")
        .unwrap();
    assert_eq!(
        fields
            .iter()
            .map(|(key, _)| key.as_str())
            .collect::<Vec<_>>(),
        ["ms", "entries", "success"]
    );
}

#[test]
fn slow_service_keeps_only_the_last_request_and_late_answers_are_lost() {
    let mut s = Search::usual();
    let first = s.start("g old");
    s.edit("g intermediate", false);
    assert!(first.cancel.is_cancelled());
    s.wait(150);
    s.edit("readme", false);
    assert!(s.h.engine.take().unwrap().complete);
    s.edit("g current", false);
    s.wait(150);
    let current = s.h.engine.take().unwrap();
    first.answer.send(Some(vec!["obsolete".into()])).unwrap();
    let last = s.call();
    assert_eq!(last.words, "current");
    s.finish(last, Some(vec!["new".into()]));
    let results = s.h.engine.take().unwrap();
    assert_eq!(results.generation, current.generation);
    assert_eq!(names(&results)[1..], ["new"]);
    s.edit("g changed", false);
    assert_eq!(s.h.engine.take().unwrap().rows.len(), 1);
}

#[test]
fn timeout_switch_and_close_cancel_without_retrying() {
    let mut s = Search::usual();
    let first = s.start("g slow");
    s.h.engine.take();
    s.wait(2000);
    assert!(first.cancel.is_cancelled());
    first.answer.send(Some(vec!["late".into()])).unwrap();
    s.wait(3000);
    assert!(s.h.engine.take().is_none());
    let next = s.start("g another");
    assert_eq!(next.words, "another");
    s.store
        .set(KEY_SEARCH_WINDOW_SUGGESTIONS, false.into())
        .unwrap();
    s.h.engine.settings_changed();
    assert!(next.cancel.is_cancelled());
    next.answer.send(None).unwrap();
    s.wait(1000);
    assert!(s.asks_nothing());
}

#[test]
fn closing_cancels_with_no_wait_for_the_service() {
    let mut s = Search::usual();
    let last = s.start("g closing");
    s.h.engine.closed();
    assert!(last.cancel.is_cancelled());
}
