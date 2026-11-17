//! Pane side of the Action Log page: open / close, routing of commands, keys,
//! pointer and wheel while it is shown, and the store's read results.
use super::log_page::{today, Hit, KeyResult, ENTRY_LIMIT};
use super::{Pane, PaneContext};
use crate::command::{Command, KeyChord};
use crate::window::{error, platform, record};
use oriel_ops::action_log::LogEvent;

impl Pane<'_> {
    /// View menu "Action Log" / `Command::OpenActionLog` (no default shortcut).
    pub(crate) fn open_action_log(&mut self, ctx: &mut PaneContext<'_>) {
        self.w
            .tab_requests
            .push(crate::window::tabs::TabRequest::OpenLog);
        ctx.changed(true);
    }
    pub(crate) fn show_action_log(&mut self, ctx: &mut PaneContext<'_>) {
        if self.s.log_page.open {
            return;
        }
        self.finish_rename(ctx, false, false);
        self.clear_rename_error(ctx);
        self.finish_marquee(ctx);
        self.clear_home_hover(ctx);
        self.hide_tooltip(ctx);
        self.s.menu.close();
        self.s.log_page.show(today());
        self.rename_log().request(ENTRY_LIMIT);
        let cues = ctx.ui.input.keyboard_cues;
        ctx.ui.input.focus(&ctx.ui.tree, Some(ctx.ui.content), cues);
        record(ctx.diag, "action_log_open", &[]);
        // Hides the filter bar EDIT while the page covers the content.
        self.layout(ctx);
        ctx.changed(true);
    }
    /// Esc / back / Backspace / navigation: the folder view underneath is unchanged.
    pub(crate) fn close_action_log(&mut self, ctx: &mut PaneContext<'_>) {
        if !self.s.log_page.open {
            return;
        }
        self.w
            .tab_requests
            .push(crate::window::tabs::TabRequest::ClosePane(self.s.id));
        record(ctx.diag, "action_log_close", &[]);
        self.layout(ctx);
        ctx.changed(true);
    }
    fn reload_action_log(&mut self, ctx: &mut PaneContext<'_>) {
        self.s.log_page.today = today();
        self.rename_log().request(ENTRY_LIMIT);
        ctx.changed(true);
    }
    /// Commands while the page is open. Returns true when the command is done
    /// (handled or inert); false lets the normal command run afterwards.
    pub(crate) fn log_page_command(
        &mut self,
        ctx: &mut PaneContext<'_>,
        command: &Command,
    ) -> bool {
        if !self.s.log_page.open {
            return false;
        }
        match command {
            Command::Back => self.close_action_log(ctx),
            Command::Refresh => self.reload_action_log(ctx),
            Command::OpenActionLog => self.open_action_log(ctx),
            Command::NavigatePath(path) => self.open_path_tab(path.into()),
            Command::OpenHome => self
                .w
                .tab_requests
                .push(crate::window::tabs::TabRequest::NewHome),
            Command::OpenRecycleBin => {
                self.w
                    .tab_requests
                    .push(crate::window::tabs::TabRequest::OpenSpecial(
                        super::special::Location::RecycleBin,
                    ))
            }
            Command::ViewMenu => return false,
            // Up / Forward / F2 / filter bar / hidden / extensions are inert here.
            _ => {}
        }
        true
    }
    /// Keys while the page is open (after the view menu had its chance).
    pub(crate) fn log_page_key(&mut self, ctx: &mut PaneContext<'_>, chord: KeyChord) -> bool {
        if chord.alt {
            // Alt+Left reaches the keymap (Back = close); Alt+Up is inert here.
            return chord.vk == 0x26;
        }
        if chord.ctrl || ctx.ui.input.focused != Some(ctx.ui.content) {
            return false;
        }
        match self.s.log_page.key(chord.vk) {
            KeyResult::Pass => return false,
            KeyResult::Close => self.close_action_log(ctx),
            KeyResult::Handled | KeyResult::Filtered => {}
        }
        ctx.ui.input.keyboard_cues = true;
        ctx.changed(true);
        true
    }
    /// A press inside the page (DIP).
    pub(crate) fn log_page_press(&mut self, ctx: &mut PaneContext<'_>, x: f32, y: f32) {
        match self.s.log_page.hit(x, y) {
            Some(Hit::Back) => self.close_action_log(ctx),
            Some(Hit::Clear) => {
                let log = self.rename_log();
                log.clear();
                log.request(ENTRY_LIMIT);
                self.s.log_page.clear_entries(today());
                record(ctx.diag, "action_log_clear", &[]);
            }
            Some(Hit::Filter(f)) => {
                self.s.log_page.set_filter(f);
                self.s.log_page.focus = Some(super::log_page::Focus::Filters);
            }
            Some(Hit::Expand(row)) => {
                self.s.log_page.toggle(row);
                self.s.log_page.focus = Some(super::log_page::Focus::Entry(row));
            }
            Some(Hit::OpenFolder(row)) => {
                if let Some(path) = self.s.log_page.open_target_of(row) {
                    self.open_path_tab(path);
                }
            }
            Some(Hit::Entry(row)) => {
                self.s.log_page.focus = Some(super::log_page::Focus::Entry(row))
            }
            None => {}
        }
        ctx.changed(true);
    }
    pub(crate) fn log_page_wheel(&mut self, ctx: &mut PaneContext<'_>, delta: i16) {
        let moved = self.s.log_page.wheel(delta, platform::wheel_lines());
        ctx.changed(moved);
    }
    /// `WM_ACTION_LOG`: read results (entries newest first) and worker failures.
    pub(crate) fn poll_action_log(&mut self, ctx: &mut PaneContext<'_>) {
        let Some(log) = self.w.action_log.clone() else {
            return;
        };
        for event in log.take_results() {
            match event {
                LogEvent::Entries(entries) => {
                    if self.s.log_page.open {
                        let count = entries.len().to_string();
                        self.s.log_page.set_entries(entries, today());
                        record(ctx.diag, "action_log_entries", &[("count", &count)]);
                    }
                }
                LogEvent::Failed(message) => {
                    error(ctx.diag, &message);
                    if self.s.log_page.open && !self.s.log_page.loaded {
                        self.s.log_page.set_failed();
                    }
                }
            }
        }
        ctx.changed(true);
    }
}
