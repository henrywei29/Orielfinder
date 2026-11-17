//! Pane routing for special locations; Home's worker starts only on first use.
use super::{shell::Poster, special::*, Pane, PaneContext};
use crate::{
    command::{Command, KeyChord},
    window::{error, platform, record},
};
use oriel_core::view_mode::ViewMode;
use oriel_shell::home::HomeService;
use std::time::Duration;
pub(crate) const WM_HOME: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 27;
pub(crate) const TIMER_HOME_HOVER: usize = 17;
pub(crate) struct Home {
    service: Option<HomeService>,
    poster: Poster,
}
impl Home {
    pub(crate) fn new(wake: crate::workspace::Wake) -> Self {
        Self {
            service: None,
            poster: Poster::for_pane(wake, WM_HOME),
        }
    }
    fn request(&mut self) -> u64 {
        let poster = self.poster.clone();
        self.service
            .get_or_insert_with(|| HomeService::start(move || poster.post()))
            .request()
    }
    pub(crate) fn shutdown(&mut self) {
        if let Some(service) = self.service.take() {
            service.shutdown(Duration::from_millis(50));
        }
    }
}
impl Pane<'_> {
    pub(crate) fn enter_special(&mut self, ctx: &mut PaneContext<'_>, location: Location) {
        let entry = enter(self.s.location, location, self.s.log_page.open);
        if entry == Entry::Noop {
            return;
        }
        self.close_action_log(ctx);
        if entry == Entry::CloseLog {
            return;
        }
        self.finish_rename(ctx, false, false);
        self.clear_rename_error(ctx);
        self.finish_marquee(ctx);
        self.cancel_miller_open(ctx);
        self.hide_tooltip(ctx);
        self.s.menu.close();
        self.clear_home_hover(ctx);
        if self.s.location == Location::RecycleBin {
            self.leave_bin(ctx);
        }
        if self.s.location != Location::Folder {
            self.record_special_leave(ctx);
        }
        self.s.location = location;
        // Close its native bar, keeping the folder model unchanged underneath.
        self.s.filter_bar.open = false;
        self.s.filter_bar.rect = None;
        platform::kill_timer(ctx.hwnd, super::filter_bar::TIMER_FILTER);
        self.s.filter_bar.focus = Some(false);
        let _ = platform::post(ctx.hwnd, super::filter_bar::WM_FILTER_SYNC);
        if location == Location::Home {
            self.reload_home();
        } else {
            self.enter_bin(ctx);
        }
        let cues = ctx.ui.input.keyboard_cues;
        ctx.ui.input.focus(&ctx.ui.tree, Some(ctx.ui.content), cues);
        self.layout(ctx);
        self.sync_navigation_buttons(ctx);
        self.post_path_display(ctx);
        record(
            ctx.diag,
            "special_enter",
            &[("location", location.address().unwrap_or("folder"))],
        );
        ctx.changed(true);
    }
    fn record_special_leave(&self, ctx: &mut PaneContext<'_>) {
        record(
            ctx.diag,
            "special_leave",
            &[("location", self.s.location.address().unwrap_or("folder"))],
        );
    }
    pub(crate) fn leave_special(&mut self, ctx: &mut PaneContext<'_>) -> bool {
        if self.s.location == Location::Folder {
            return false;
        }
        self.record_special_leave(ctx);
        self.clear_home_hover(ctx);
        if self.s.location == Location::RecycleBin {
            self.leave_bin(ctx);
        }
        self.s.location = Location::Folder;
        self.layout(ctx);
        self.sync_navigation_buttons(ctx);
        self.post_path_display(ctx);
        ctx.changed(true);
        true
    }
    /// The underlying folder mode is the complete v2 ResolveViewModeFromHome.
    /// Ctrl+1–4 / a view row / Ctrl+L leave to the folder in that view: an explicit
    /// view switch like any other (persisted as such); entering / leaving a special
    /// location alone never touches `prefs`.
    pub(crate) fn leave_special_view(
        &mut self,
        ctx: &mut PaneContext<'_>,
        mode: ViewMode,
        source: &str,
    ) {
        self.leave_special(ctx);
        self.switch_view(ctx, mode, source);
    }
    fn reload_home(&mut self) {
        self.s.home_page.generation = self.s.home.request();
    }
    pub(crate) fn poll_home(&mut self, ctx: &mut PaneContext<'_>) {
        self.s.home.poster.clear();
        let mut changed = false;
        if let Some(service) = &self.s.home.service {
            for event in service.take_results() {
                changed |= self.s.home_page.apply(event);
            }
        }
        if changed && self.s.location != Location::Folder {
            self.layout(ctx);
            self.sync_home_timer(ctx);
            ctx.changed(true);
        }
    }
    pub(crate) fn prepare_special(&mut self, ctx: &mut PaneContext<'_>) -> bool {
        if self.s.location == Location::Home && self.s.home_page.generation == 0 {
            self.reload_home();
        }
        self.poll_home(ctx);
        if ctx.text.is_none() {
            match oriel_render::TextEngine::new() {
                Ok(text) => *ctx.text = Some(text),
                Err(e) => {
                    error(ctx.diag, &format!("special text: {e}"));
                    return false;
                }
            }
        }
        if let Some(text) = &*ctx.text {
            let result = self
                .s
                .home_page
                .prepare(text, self.s.model.strings)
                .and_then(|_| {
                    if self.s.location == Location::RecycleBin {
                        self.s.recycle.prepare(text, self.s.model.strings)
                    } else {
                        Ok(())
                    }
                })
                .and_then(|_| self.s.menu.prepare(text, self.s.model.strings))
                .and_then(|_| self.s.log_page.prepare(text, self.s.model.strings));
            if self.s.location == Location::RecycleBin {
                self.prepare_filter_bar(text);
            }
            if let Err(e) = result {
                error(ctx.diag, &format!("special page: {e}"));
                return false;
            }
        }
        self.prepare_status(ctx);
        true
    }
    pub(crate) fn special_command(&mut self, ctx: &mut PaneContext<'_>, command: &Command) -> bool {
        match route_command(self.s.location, command) {
            Route::Pass => false,
            Route::Inert => true,
            Route::Leave(LeaveTo::FolderView(mode)) => {
                let mode = if let Command::SwitchView(digit) = command {
                    self.s.prefs.shortcut(*digit).unwrap_or(mode)
                } else {
                    mode
                };
                self.leave_special_view(ctx, mode, "key");
                true
            }
            Route::Special(action) => {
                self.special_action(ctx, action);
                true
            }
        }
    }
    fn special_action(&mut self, ctx: &mut PaneContext<'_>, action: Action) {
        match action {
            Action::Enter(location) => self.enter_special(ctx, location),
            Action::Refresh => {
                if self.s.location == Location::Home {
                    self.reload_home();
                } else {
                    self.s.bin.message = None;
                    self.reload_bin(ctx);
                }
                ctx.changed(true);
            }
            Action::CardKey(vk) => {
                if self.s.location == Location::Home {
                    if let Some(path) = self.s.home_page.key(vk) {
                        self.request_folder(ctx, path, None);
                    }
                    ctx.ui.input.keyboard_cues = true;
                    ctx.changed(true);
                }
            }
        }
    }
    pub(crate) fn special_key(&mut self, ctx: &mut PaneContext<'_>, chord: KeyChord) -> bool {
        // While an EDIT has focus, its normal typing/IME stays native.
        let address_chord =
            (chord.ctrl && chord.vk == 0x4c) || (chord.alt && chord.vk == 0x44) || chord.vk == 0x73;
        if ctx.ui.input.focused == Some(ctx.ui.path) && !address_chord {
            return false;
        }
        if self.s.location == Location::RecycleBin && ctx.ui.input.focused == Some(ctx.ui.content) {
            if let Some(handled) = self.bin_key(ctx, chord) {
                return handled;
            }
        }
        match route_focused_key(
            self.s.location,
            chord,
            ctx.ui.input.focused == Some(ctx.ui.content),
        ) {
            Route::Pass => false,
            Route::Inert => true,
            Route::Leave(LeaveTo::FolderView(mode)) => {
                let address = chord.ctrl && chord.vk == 0x4c;
                let mode = if (0x31..=0x34).contains(&chord.vk) {
                    self.s
                        .prefs
                        .shortcut((chord.vk - 0x30) as u8)
                        .unwrap_or(mode)
                } else {
                    mode
                };
                self.leave_special_view(ctx, mode, "key");
                !address // Ctrl+L continues to the global FocusPath / native EDIT.
            }
            Route::Special(action) => {
                self.special_action(ctx, action);
                true
            }
        }
    }
    pub(crate) fn clear_home_hover(&mut self, ctx: &mut PaneContext<'_>) {
        let dirty = self.s.home_page.hover.shadow.is_some();
        self.s.home_page.hover.clear();
        platform::kill_timer(ctx.hwnd, TIMER_HOME_HOVER);
        ctx.changed(dirty);
    }
    pub(crate) fn sync_home_timer(&self, ctx: &mut PaneContext<'_>) {
        if self.s.location == Location::Home
            && !self.s.log_page.open
            && self.s.home_page.hover.animating()
        {
            platform::set_timer(ctx.hwnd, TIMER_HOME_HOVER, 16);
        } else {
            platform::kill_timer(ctx.hwnd, TIMER_HOME_HOVER);
        }
    }
    pub(crate) fn home_hover_tick(&mut self, ctx: &mut PaneContext<'_>) {
        let now = self.now_ms(ctx) as f64;
        let dirty = self.s.home_page.hover.tick(now);
        self.sync_home_timer(ctx);
        ctx.changed(dirty);
    }
    pub(crate) fn home_move(&mut self, ctx: &mut PaneContext<'_>, x: f32, y: f32) {
        let card = self.s.home_page.hit(x, y);
        let now = self.now_ms(ctx) as f64;
        let dirty = self.s.home_page.hover.point(card, now);
        self.sync_home_timer(ctx);
        ctx.changed(dirty);
    }
    pub(crate) fn home_press(&mut self, ctx: &mut PaneContext<'_>, x: f32, y: f32) -> bool {
        let card = self.s.home_page.hit(x, y);
        let now = self.now_ms(ctx) as f64;
        self.s.home_page.hover.press(card, now);
        self.s.home_page.focus = card;
        self.sync_home_timer(ctx);
        ctx.changed(true);
        card.is_some()
    }
    pub(crate) fn home_release(&mut self, ctx: &mut PaneContext<'_>, x: f32, y: f32) {
        let card = self.s.home_page.hit(x, y);
        let now = self.now_ms(ctx) as f64;
        if let Some(i) = self.s.home_page.hover.release(card, now) {
            if let Some(c) = self.s.home_page.cards.get(i) {
                self.request_folder(ctx, c.path.clone(), None);
            }
        }
        self.sync_home_timer(ctx);
        ctx.changed(true);
    }
}
