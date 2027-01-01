//! The thread of the search window. It owns the window and everything on it, and sleeps
//! while nothing happens. The first opening starts it; then it stays for the next one.
//!
//! Keys, the mouse and timers are handled here, before Windows passes them on. For
//! everything else the window procedure takes notes (`native::Events`).

use super::{
    actions::Actions,
    choosing::CutFile,
    control::{self, Request},
    deletion::Deleted,
    engine::Engine,
    footer::{Footer, FooterAction},
    icons::{RowIcons, RowSource},
    list::List,
    native::{self, Events},
    opening::{Closing, Phase},
    pending::{PendingAction, ShownResults},
    pointer::Pointer,
    preview::{Preview, CHANGE_PREVIEW, CHECK_FRONT},
    recent::is_blank_query,
    report_failure,
    rows::{suggestion_count, IndexStatus, Results, Row},
    search_box::SearchBox,
    shortcut::Shortcuts,
    surface::{Content, Surface},
};
use crate::{
    pane::shell::Poster,
    window::{
        appearance, frame_pump,
        hub::{self, hub_event},
        platform::{self, strings},
        startup,
    },
};
use oriel_core::{catalogue::Key, settings::SettingsStore};
use oriel_shell::{IconService, ShellResult};
use std::{
    rc::Rc,
    sync::{
        atomic::{AtomicIsize, Ordering},
        mpsc, Arc,
    },
    time::Instant,
};
use windows::{
    core::{Error, Result},
    Win32::{
        Foundation::{E_FAIL, HWND},
        Graphics::Gdi::HMONITOR,
        System::Ole::{OleInitialize, OleUninitialize},
        UI::WindowsAndMessaging::*,
    },
};

/// Timers of the window. `platform::set_timer` treats some small numbers specially.
pub(super) const SCROLL: usize = 0x5C02;
pub(super) const SHOW_AT_LAST: usize = 0x5C03;
pub(super) const MENU_TIMEOUT: usize = 0x5C06;

pub(super) fn run() {
    if let Some(shared) = hub::shared() {
        if let Err(error) = run_with_ole(shared.store) {
            report_failure(&error.to_string());
        }
    }
    control::stopped();
}

pub(super) fn run_with_ole(store: SettingsStore) -> Result<()> {
    // SAFETY: a new thread without any COM objects yet.
    unsafe { OleInitialize(None) }?;
    let result = run_window(store);
    // SAFETY: everything that uses OLE has been released with the window.
    unsafe { OleUninitialize() };
    result
}

fn run_window(store: SettingsStore) -> Result<()> {
    let mut window = SearchWindow::new(store)?;
    // Tells it when the colors, fonts or settings change.
    let registration = hub::register_picker(window.hwnd);
    control::started(window.hwnd);
    let result = window.run();
    drop(registration);
    window.destroy();
    result
}

pub(super) struct SearchWindow {
    pub hwnd: HWND,
    /// For other threads that send messages to the window. 0 once it is gone.
    slot: Arc<AtomicIsize>,
    pub store: SettingsStore,
    pub engine: Engine,
    pub search_box: SearchBox,
    shortcuts: Shortcuts,
    pub surface: Surface,
    icons: RowIcons,
    pub actions: Actions,
    pub cut_file: CutFile,
    pub deleted: Deleted,
    shell_answers: mpsc::Receiver<ShellResult>,
    shell_wake: Poster,

    pub query: Query,
    pub results: Option<Results>,
    /// Counts what was on the screen, so that a click only acts on what was clicked.
    pub shown_results: u64,
    pub list: List,
    pub pending: PendingAction,
    /// Why something could not be opened. Shown instead of the list.
    pub failure: Option<String>,

    pub phase: Phase,
    /// The first opening has to build everything and takes longer.
    pub was_open_before: bool,
    /// The window that was in front before this one.
    pub front_before: HWND,
    pub pointer: Pointer,
    pub preview: Preview,
    pub outdated: Outdated,
    pub scroll_frames: frame_pump::Frames,
    pub wheel_lines: u32,
    pub animate: bool,
    started: Instant,
    pub dirty: bool,
    quit: bool,
}

/// The text in the text box and the search that belongs to it.
#[derive(Default)]
pub(super) struct Query {
    pub text: String,
    pub composing: bool,
    pub generation: u64,
    /// Results from before the window was opened are never shown.
    pub first_generation: u64,
    /// Until its results are on the screen.
    pub asked_at: Option<Instant>,
}

/// Changes that arrived while the window was hidden wait for the next opening.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Outdated {
    pub settings: bool,
    pub system: bool,
}

impl SearchWindow {
    pub fn new(store: SettingsStore) -> Result<Self> {
        let hwnd = native::create()?;
        // The window goes away together with everything that was made for it so far.
        Self::with_window(hwnd, store).inspect_err(|_| native::destroy(hwnd))
    }

    fn with_window(hwnd: HWND, store: SettingsStore) -> Result<Self> {
        let slot = Arc::new(AtomicIsize::new(hwnd.0 as isize));
        let shell_wake = Poster::new(slot.clone(), native::WM_SHELL_ANSWER);
        let (sender, shell_answers) = mpsc::channel();
        let wake = shell_wake.clone();
        let service = IconService::start(sender, Arc::new(move || wake.post()))
            .map_err(|error| Error::new(E_FAIL, error.to_string()))?;
        let service = Rc::new(service);
        Ok(Self {
            hwnd,
            engine: Engine::new(store.clone(), slot.clone()),
            search_box: SearchBox::new(hwnd, native::dpi(hwnd))?,
            shortcuts: Shortcuts::read(&store.snapshot()),
            surface: Surface::new(hwnd)?,
            icons: RowIcons::new(service.clone()),
            actions: Actions::new(store.clone(), service, shell_wake.clone()),
            cut_file: CutFile::default(),
            deleted: Deleted::default(),
            shell_answers,
            shell_wake,
            slot,
            store,
            query: Query::default(),
            results: None,
            shown_results: 0,
            list: List::default(),
            pending: PendingAction::default(),
            failure: None,
            phase: Phase::Hidden,
            was_open_before: false,
            front_before: HWND::default(),
            pointer: Pointer::default(),
            preview: Preview::default(),
            outdated: Outdated {
                settings: true,
                system: false,
            },
            scroll_frames: frame_pump::Frames::new(SCROLL),
            wheel_lines: platform::wheel_lines(),
            animate: true,
            started: Instant::now(),
            dirty: false,
            quit: false,
        })
    }

    pub fn destroy(mut self) {
        self.actions.cancel_menu();
        self.scroll_frames.stop(self.hwnd);
        frame_pump::forget(self.hwnd);
        self.slot.store(0, Ordering::Release);
        self.surface.close();
        native::destroy(self.hwnd);
        // The text box is gone with the window, so its font can go now too.
    }

    fn run(&mut self) -> Result<()> {
        // Nobody could wake the window for the requests that came before it was there.
        self.answer_requests()?;
        self.finish_turn()?;
        let mut message = MSG::default();
        while !self.quit {
            // SAFETY: this thread's queue, and a message on the stack.
            match unsafe { GetMessageW(&mut message, None, 0, 0) }.0 {
                -1 => return Err(Error::from_win32()),
                0 => break,
                _ => {}
            }
            let is_frame = matches!(
                message.message,
                frame_pump::WM_FRAME_PUMP | WM_MOUSEWHEEL | WM_POINTERWHEEL
            );
            self.dispatch(&message);
            startup::finish_turn(
                self.hwnd,
                is_frame,
                false,
                |message| self.dispatch(message),
                || {},
            );
            self.finish_turn()?;
        }
        Ok(())
    }

    /// False if the message loop has to end.
    fn dispatch(&mut self, message: &MSG) -> bool {
        let is_own = message.hwnd == self.hwnd;
        match message.message {
            WM_QUIT => self.quit = true,
            WM_KEYDOWN | WM_SYSKEYDOWN if self.key(message) => {}
            WM_MOUSEWHEEL | WM_POINTERWHEEL => self.wheel(message),
            WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP
                if is_own =>
            {
                self.mouse(message)
            }
            frame_pump::WM_FRAME_PUMP if is_own => {
                if frame_pump::due(self.hwnd).as_slice().contains(&SCROLL) {
                    self.scroll_on();
                }
            }
            WM_TIMER if is_own && message.wParam.0 == SCROLL => self.scroll_on(),
            WM_TIMER if is_own && message.wParam.0 == SHOW_AT_LAST => self.show_at_last(),
            WM_TIMER if is_own && message.wParam.0 == CHANGE_PREVIEW => self.change_preview(),
            WM_TIMER if is_own && message.wParam.0 == CHECK_FRONT => self.check_front_at_last(),
            WM_TIMER if is_own && message.wParam.0 == MENU_TIMEOUT => {
                // A choice may already be queued behind the timer.
                self.take_shell_answers();
                self.check_menu_timeout();
            }
            // SAFETY: the message came from this thread's queue. The window procedure
            // does not touch any state of this window.
            _ => unsafe {
                let _ = TranslateMessage(message);
                DispatchMessageW(message);
            },
        }
        !self.quit
    }

    /// What the window procedure noted, and then the picture.
    pub fn finish_turn(&mut self) -> Result<()> {
        while let Some(events) = native::take_events() {
            self.handle(events)?;
        }
        self.follow_selection();
        if self.dirty && self.phase != Phase::Hidden {
            self.paint()?;
        }
        Ok(())
    }

    fn handle(&mut self, events: Events) -> Result<()> {
        self.outdated.settings |= events.settings || events.system;
        self.outdated.system |= events.system;
        self.dirty |= events.repaint;
        if events.request {
            self.answer_requests()?;
        }
        if events.screen {
            // It would be in the wrong place now.
            self.close_preview();
        }
        if self.phase != Phase::Hidden && (self.outdated.settings || events.screen) {
            self.follow_changes(self.surface.screen())?;
        }
        if events.graphics_ready {
            self.surface.use_graphics_card();
            self.dirty = true;
        }
        if events.pointer_left {
            self.pointer.left();
            self.dirty = true;
        }
        // The text comes first: results that arrived with it belong to the text before.
        if events.text {
            self.notice_text();
        }
        if events.results {
            self.take_results();
        }
        if events.close {
            self.close(Closing::Dismissed);
        }
        if events.shell_answer {
            self.take_shell_answers();
        }
        if events.deactivated {
            self.check_front();
        }
        Ok(())
    }

    pub fn answer_requests(&mut self) -> Result<()> {
        while let Some(request) = control::next_request() {
            match request {
                Request::ShortcutPressed(asked_at) if self.phase == Phase::Hidden => {
                    self.open(asked_at)?;
                }
                Request::ShortcutPressed(pressed) if self.phase.was_visible_at(pressed) => {
                    self.run_footer(FooterAction::AllResults);
                }
                Request::ShortcutPressed(_) => self.close(Closing::Dismissed),
                Request::IndexChanged => self.engine.index_changed(),
                Request::DeleteAnswered { ticket, answer } => {
                    self.delete_answered(ticket, answer);
                }
                Request::Preview { ticket, answer } => self.preview_answered(ticket, answer),
                Request::Quit => {
                    self.close(Closing::Dismissed);
                    self.quit = true;
                }
            }
        }
        Ok(())
    }

    /// Searches again if the text has changed.
    pub fn notice_text(&mut self) {
        let text = self.search_box.text();
        let composing = self.search_box.composing();
        if text == self.query.text && composing == self.query.composing {
            return;
        }
        let now = Instant::now();
        self.query.generation = self.engine.edit(&text, now, composing);
        self.query.composing = composing;
        self.query.asked_at = Some(now);
        // The footer changes immediately, even if the worker has no rows to show yet.
        self.dirty |= is_blank_query(&self.query.text) != is_blank_query(&text);
        self.query.text = text;
        self.pending.cancel();
        self.remove_suggestions();
        self.list.text_changed();
        self.dismiss_failure();
    }

    fn remove_suggestions(&mut self) {
        if suggestion_count(self.rows()) == 0 {
            return;
        }
        if let Some(mut results) = self.results.take() {
            results.remove_suggestions();
            self.list.show(&results.rows, &self.surface.layout);
            self.display_results(results);
        }
    }

    fn take_results(&mut self) {
        let Some(mut results) = self.engine.take() else {
            return;
        };
        if results.generation < self.query.first_generation {
            return;
        }
        self.deleted.remove_from(&mut results);
        self.list.show(&results.rows, &self.surface.layout);
        self.display_results(results);
        let (scroll, count) = (self.list.scroll(), self.list.count());
        let numbered_rows = self.surface.layout.numbered_rows(scroll, count);
        let current = self.query.generation;
        let shown = self.results.as_ref().map(shown);
        let action =
            shown.and_then(|shown| self.pending.results_shown(current, shown, numbered_rows));
        if let Some(action) = action {
            self.act(action);
        }
    }

    pub fn display_results(&mut self, results: Results) {
        let source = if is_blank_query(&results.text) {
            RowSource::Recent
        } else {
            RowSource::Index
        };
        self.icons.show(&results.rows, source);
        self.results = Some(results);
        self.shown_results += 1;
        self.dirty = true;
    }

    pub fn forget_results(&mut self) {
        self.results = None;
        self.shown_results += 1;
        self.list = List::default();
        self.icons.show(&[], RowSource::Recent);
    }

    pub fn has_results(&self) -> bool {
        self.results.is_some()
    }

    pub fn rows(&self) -> &[Row] {
        rows_in(&self.results)
    }

    fn take_shell_answers(&mut self) {
        self.shell_wake.clear();
        // The icons for all files and all folders arrive without an answer of their own.
        self.dirty |= self.icons.generic_missing();
        let mut failure = None;
        while let Ok(answer) = self.shell_answers.try_recv() {
            match answer {
                ShellResult::Icon {
                    generation,
                    key,
                    bitmap,
                    ..
                } => self.dirty |= self.icons.accept(generation, key, bitmap),
                ShellResult::Opened { key, result, .. } => {
                    failure = self.actions.program_started(key, result).or(failure);
                }
                ShellResult::TypeName { .. } | ShellResult::WorkerError { .. } => {}
            }
        }
        let answers = self.actions.answers();
        if let Some(outcome) = answers.menu_closed {
            platform::kill_timer(self.hwnd, MENU_TIMEOUT);
            if control::menu_closed(&outcome) {
                self.continue_search();
            } else {
                self.menu_closed(outcome);
            }
        }
        if let Some(text) = answers.failure.or(failure) {
            self.show_failure(text);
        }
    }

    /// True if there was a message in place of the list.
    pub fn dismiss_failure(&mut self) -> bool {
        self.dirty |= self.failure.is_some();
        self.failure.take().is_some()
    }

    pub fn footer(&self) -> Footer {
        Footer::new(
            &self.query.text,
            hub::is_file_dialog(self.front_before),
            self.failure.is_none() && !self.rows().is_empty(),
            self.shortcuts.hint(super::trigger::is_taken()),
        )
    }

    pub fn paint(&mut self) -> Result<()> {
        let rows = rows_in(&self.results);
        let visible = self
            .surface
            .layout
            .visible_rows(self.list.scroll(), rows.len());
        self.icons.request(visible, self.surface.icon_size());
        let nothing_to_list = self.results.as_ref().and_then(text_without_rows);
        let content = Content {
            footer: self.footer(),
            rows,
            cut: self
                .cut_file
                .path_if_current(oriel_shell::clipboard::sequence),
            list: &self.list,
            icons: &self.icons,
            pointer: self.pointer.position(),
            message: self.failure.as_deref().or(nothing_to_list.as_deref()),
        };
        self.dirty = false;
        if !self.surface.paint(&content)? {
            native::repaint(self.hwnd);
        }
        self.after_painting();
        Ok(())
    }

    fn after_painting(&mut self) {
        self.uncover_if_ready();
        let Some(results) = &self.results else {
            return;
        };
        if results.generation != self.query.generation {
            return;
        }
        if let Some(asked_at) = self.query.asked_at.take() {
            hub_event(
                "search_window_shown",
                &[
                    ("ms", &milliseconds_since(asked_at)),
                    ("rows", &results.rows.len().to_string()),
                ],
            );
        }
    }

    /// Uses the current settings and colors on that screen. The window always gets its
    /// place and size again, because the text size may be another one.
    pub fn follow_changes(&mut self, screen: HMONITOR) -> Result<()> {
        let Outdated { settings, system } = self.outdated;
        self.outdated = Outdated {
            settings: false,
            system: false,
        };
        let current = self.store.snapshot();
        if settings {
            // Opening already asks the worker to read the latest settings.
            if self.phase != Phase::Hidden {
                self.engine.settings_changed();
                if !current.search_window_suggestions_enabled()
                    || !current.search_window_web_enabled()
                {
                    self.remove_suggestions();
                }
            }
            self.surface.follow_settings(&current, system)?;
            self.shortcuts = Shortcuts::read(&current);
            self.animate = appearance::animations_enabled(&current);
            self.wheel_lines = platform::wheel_lines();
        }
        self.surface.place(
            screen,
            self.preview.is_on(),
            current.search_window_position(),
        )?;
        self.move_preview();
        let dpi = self.surface.dpi();
        self.search_box.follow_settings(&current, dpi)?;
        self.search_box.place(&self.surface.layout, dpi)?;
        self.dirty = true;
        Ok(())
    }

    pub fn start_graphics_card(&mut self) {
        self.surface.start_graphics_card(&self.slot);
    }

    pub fn now_ms(&self) -> f64 {
        self.started.elapsed().as_secs_f64() * 1000.0
    }
}

/// Borrows nothing but the results, so the rest of the window can still be changed.
pub(super) fn rows_in(results: &Option<Results>) -> &[Row] {
    results.as_ref().map_or(&[], |results| &results.rows)
}

pub(super) fn milliseconds_since(start: Instant) -> String {
    format!("{:.3}", start.elapsed().as_secs_f64() * 1000.0)
}

pub(super) fn shown(results: &Results) -> ShownResults {
    ShownResults {
        generation: results.generation,
        rows: results.rows.len(),
        first_is_settled: results.first_is_settled,
        complete: results.complete,
    }
}

/// What to say in place of an empty list.
fn text_without_rows(results: &Results) -> Option<String> {
    if !results.rows.is_empty() || is_blank_query(&results.text) {
        return None;
    }
    let strings = strings();
    let text = match results.status {
        IndexStatus::Ready if results.complete => strings.palette_no_results(),
        IndexStatus::Ready => return None,
        IndexStatus::Building { entries } => {
            return Some(strings.fmt(Key::Settings_IndexBuilding, &[&entries]))
        }
        IndexStatus::Disabled => strings.t(Key::Settings_IndexDisabled),
        IndexStatus::Error => strings.t(Key::Settings_IndexError),
        IndexStatus::Idle => strings.t(Key::Settings_IndexIdle),
    };
    Some(text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window::search_window::rows::IndexStatus;

    fn nothing_found(text: &str, status: IndexStatus, complete: bool) -> Option<String> {
        text_without_rows(&Results {
            generation: 1,
            text: text.into(),
            rows: Vec::new(),
            total_matches: 0,
            status,
            complete,
            first_is_settled: true,
            elapsed_ms: 0.0,
        })
    }

    #[test]
    fn an_empty_list_says_why_it_is_empty() {
        let nothing = strings().palette_no_results();
        assert_eq!(
            nothing_found("abc", IndexStatus::Ready, true).as_deref(),
            Some(nothing)
        );
        let building = IndexStatus::Building { entries: 1234 };
        assert!(nothing_found("abc", building, false)
            .is_some_and(|text| text.contains("1234") || text.contains("1,234")));
        for status in [IndexStatus::Disabled, IndexStatus::Error, IndexStatus::Idle] {
            assert!(nothing_found("abc", status, true).is_some_and(|text| text != nothing));
        }
    }

    #[test]
    fn it_does_not_say_that_nothing_was_found_too_early() {
        assert_eq!(nothing_found("abc", IndexStatus::Ready, false), None);
        assert_eq!(nothing_found("", IndexStatus::Ready, true), None);
        assert_eq!(nothing_found("  ", IndexStatus::Disabled, true), None);
    }
}
