//! Input and asynchronous reads for the Action Log tool window.
use super::log_page::{today, Focus, Hit, KeyResult, ENTRY_LIMIT};
use super::{Pane, PaneContext};
use crate::command::KeyChord;
use crate::window::{error, hub, platform, record, tool};
use oriel_ops::action_log::LogEvent;
use windows::Win32::UI::WindowsAndMessaging::WM_CLOSE;

#[derive(Default)]
pub(crate) enum LogWork {
    #[default]
    Idle,
    Reading {
        rerun: bool,
        clear: bool,
    },
    Clearing,
}

impl LogWork {
    fn request(&mut self) -> bool {
        match self {
            Self::Idle => {
                *self = Self::Reading {
                    rerun: false,
                    clear: false,
                };
                true
            }
            Self::Reading { rerun, .. } => {
                *rerun = true;
                false
            }
            // The read after clear will include all changes posted meanwhile.
            Self::Clearing => false,
        }
    }

    fn clear(&mut self) -> bool {
        match self {
            Self::Idle => {
                *self = Self::Clearing;
                true
            }
            Self::Reading { clear, .. } => {
                *clear = true;
                false
            }
            Self::Clearing => false,
        }
    }
}

impl Pane<'_> {
    pub(crate) fn open_action_log(&mut self, ctx: &mut PaneContext<'_>) {
        if self.s.search.active() {
            self.cancel_search(ctx, false);
        }
        tool::request_action_log(ctx.hwnd);
    }

    pub(crate) fn show_action_log(&mut self, ctx: &mut PaneContext<'_>) {
        self.s.log_page.show(today());
        self.reload_action_log(ctx);
        self.layout(ctx);
        record(ctx.diag, "action_log_open", &[]);
    }

    pub(crate) fn prepare_action_log(&mut self, ctx: &mut PaneContext<'_>) {
        if ctx.text.is_none() {
            match oriel_render::TextEngine::new() {
                Ok(text) => *ctx.text = Some(text),
                Err(e) => error(ctx.diag, &format!("log DirectWrite: {e}")),
            }
        }
        if let Some(text) = &*ctx.text {
            if let Err(e) = self.s.log_page.prepare(text, self.s.model.strings) {
                error(ctx.diag, &format!("action log page: {e}"));
            }
        }
    }

    fn close_action_log(&self, ctx: &mut PaneContext<'_>) {
        let _ = platform::post(ctx.hwnd, WM_CLOSE);
    }

    pub(crate) fn reload_action_log(&mut self, ctx: &mut PaneContext<'_>) {
        if self.w.log_work.request() {
            self.s.log_page.today = today();
            self.rename_log().request(ENTRY_LIMIT);
            ctx.changed(true);
        }
    }

    fn clear_action_log(&mut self, ctx: &mut PaneContext<'_>) {
        if self.w.log_work.clear() {
            self.rename_log().clear();
            record(ctx.diag, "action_log_clear", &[]);
        }
    }

    pub(crate) fn action_log_clear_written(&mut self, ctx: &mut PaneContext<'_>) {
        if matches!(self.w.log_work, LogWork::Clearing) {
            self.s.log_page.clear_entries(today());
            self.w.log_work = LogWork::Idle;
            self.reload_action_log(ctx);
        }
    }

    pub(crate) fn log_page_key(&mut self, ctx: &mut PaneContext<'_>, chord: KeyChord) {
        if chord.vk == 0x0d {
            if let Some(Focus::Entry(row)) = self.s.log_page.focus {
                if let Some(path) = self.s.log_page.open_target_of(row) {
                    hub::open_in_main(path);
                    return;
                }
            }
        }
        match self.s.log_page.key(chord.vk) {
            KeyResult::Pass => return,
            KeyResult::Close => self.close_action_log(ctx),
            KeyResult::Handled | KeyResult::Filtered => {}
        }
        ctx.ui.input.keyboard_cues = true;
        ctx.changed(true);
    }

    pub(crate) fn log_page_press(&mut self, ctx: &mut PaneContext<'_>, x: f32, y: f32) {
        match self.s.log_page.hit(x, y) {
            Some(Hit::Back) => self.close_action_log(ctx),
            Some(Hit::Clear) => self.clear_action_log(ctx),
            Some(Hit::Filter(f)) => {
                self.s.log_page.set_filter(f);
                self.s.log_page.focus = Some(Focus::Filters);
            }
            Some(Hit::Expand(row)) => {
                self.s.log_page.toggle(row);
                self.s.log_page.focus = Some(Focus::Entry(row));
            }
            Some(Hit::OpenFolder(row)) => {
                if let Some(path) = self.s.log_page.open_target_of(row) {
                    hub::open_in_main(path);
                }
            }
            Some(Hit::Entry(row)) => self.s.log_page.focus = Some(Focus::Entry(row)),
            None => {}
        }
        ctx.changed(true);
    }

    pub(crate) fn log_page_wheel(&mut self, ctx: &mut PaneContext<'_>, delta: i16) {
        let moved = self.s.log_page.wheel(delta, platform::wheel_lines());
        ctx.changed(moved);
    }

    /// The tool serializes its own clear and read, so a failed worker command
    /// always belongs to the current operation. Main windows only report errors.
    pub(crate) fn poll_action_log(&mut self, ctx: &mut PaneContext<'_>) {
        let Some(log) = &self.w.action_log else {
            return;
        };
        let results = log.take_results();
        if results.is_empty() {
            return;
        }
        for event in results {
            match event {
                LogEvent::Entries(entries) if self.s.log_page.open => {
                    let count = entries.len().to_string();
                    self.s.log_page.set_entries(entries, today());
                    record(ctx.diag, "action_log_entries", &[("count", &count)]);
                }
                LogEvent::Failed(message) => {
                    error(ctx.diag, &message);
                    if self.s.log_page.open && !self.s.log_page.loaded {
                        self.s.log_page.set_failed();
                    }
                }
                LogEvent::Entries(_) => {}
            }
        }
        match std::mem::take(&mut self.w.log_work) {
            LogWork::Reading { clear: true, .. } => self.clear_action_log(ctx),
            LogWork::Reading { rerun: true, .. } | LogWork::Clearing => self.reload_action_log(ctx),
            _ => {}
        }
        ctx.changed(self.s.log_page.open);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_changes_during_read_queue_only_one_followup() {
        let mut work = LogWork::default();
        assert!(work.request());
        for _ in 0..10 {
            assert!(!work.request());
        }
        assert!(matches!(
            std::mem::take(&mut work),
            LogWork::Reading {
                rerun: true,
                clear: false
            }
        ));
        assert!(work.request());
        assert!(matches!(
            std::mem::take(&mut work),
            LogWork::Reading {
                rerun: false,
                clear: false
            }
        ));
    }

    #[test]
    fn clear_is_serialized_with_read_and_refreshes_after_it_writes() {
        let mut work = LogWork::default();
        assert!(work.request());
        assert!(!work.clear());
        assert!(!work.request());
        assert!(matches!(
            std::mem::take(&mut work),
            LogWork::Reading {
                rerun: true,
                clear: true
            }
        ));
        assert!(work.clear());
        assert!(!work.request());
        assert!(!work.clear());
        assert!(matches!(std::mem::take(&mut work), LogWork::Clearing));
        assert!(work.request());
    }
}
