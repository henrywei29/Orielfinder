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
// Timer 17 was the A11 home hover frame timer; M9.13 moved it onto the window
// animation clock (timer 52). Id 17 stays reserved.
pub(crate) struct Home {
    pub(super) from_bin: bool,
    service: Option<HomeService>,
    poster: Poster,
    navigation: Option<std::sync::mpsc::Receiver<(std::path::PathBuf, bool)>>,
}
impl Home {
    pub(crate) fn new(wake: crate::workspace::Wake) -> Self {
        Self {
            from_bin: false,
            service: None,
            navigation: None,
            poster: Poster::for_pane(wake, WM_HOME),
        }
    }
    fn request(&mut self) -> u64 {
        let poster = self.poster.clone();
        self.service
            .get_or_insert_with(|| HomeService::drives_only(move || poster.post()))
            .request()
    }
    pub(super) fn cancel_navigation(&mut self) {
        self.navigation = None;
    }
    pub(crate) fn shutdown(&mut self) {
        if let Some(service) = self.service.take() {
            service.shutdown(Duration::from_millis(50));
        }
    }
}
impl Pane<'_> {
    pub(crate) fn enter_special(&mut self, ctx: &mut PaneContext<'_>, location: Location) {
        self.leave_password(ctx);
        let closed = ctx.nav_popup.close();
        ctx.changed(closed);
        if self.s.search.active() {
            self.cancel_search(ctx, false);
        }
        if self.s.location == location {
            return;
        }
        self.s.home.from_bin =
            location == Location::Home && self.s.location == Location::RecycleBin;
        self.s.home.navigation = None;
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
            if ctx.first_frame {
                self.reload_home();
            }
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
        let fallback = (self.s.location == Location::Home && self.s.model.listing.is_none())
            .then(|| oriel_core::view_mode::ViewPrefs::home_fallback(ctx.settings));
        self.record_special_leave(ctx);
        self.clear_home_hover(ctx);
        if self.s.location == Location::RecycleBin {
            self.leave_bin(ctx);
        }
        self.s.location = Location::Folder;
        if let Some(mode) = fallback {
            self.s.prefs.mode = mode;
            self.s.views.set_mode(mode);
        }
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
    pub(crate) fn open_favorite(&mut self, path: std::path::PathBuf, middle: bool) {
        let (tx, rx) = std::sync::mpsc::channel();
        let poster = self.s.home.poster.clone();
        self.s.home.navigation = Some(rx);
        let _ = std::thread::Builder::new()
            .name("oriel-favorite-navigation".into())
            .spawn(move || {
                if path.is_dir() && tx.send((path, middle)).is_ok() {
                    poster.post();
                }
            });
    }
    pub(crate) fn poll_home(&mut self, ctx: &mut PaneContext<'_>) {
        self.s.home.poster.clear();
        if let Some((path, middle)) = self
            .s
            .home
            .navigation
            .as_ref()
            .and_then(|r| r.try_recv().ok())
        {
            self.s.home.navigation = None;
            if middle {
                self.open_path_tab(path);
            } else {
                self.open_sidebar_drive(ctx, path);
            }
        }
        let mut changed = false;
        if let Some(service) = &self.s.home.service {
            for mut event in service.take_results() {
                if let oriel_shell::home::HomeEvent::Drives { cloud, drives, .. } = &mut event {
                    *cloud = crate::window::cloud::drives();
                    drives.retain(|d| d.kind != oriel_shell::home::DriveKind::Network);
                    drives.extend(crate::window::network::drives());
                }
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
        if self.s.location == Location::Home && ctx.first_frame {
            let view = crate::window::favorites::view();
            if ctx.settings.folder_custom_icons_enabled()
                && view.items.iter().any(|f| !view.icons.contains_key(&f.path))
            {
                crate::window::favorites::icons(true, view.items.iter().map(|f| f.path.clone()));
            }
            if self.s.home_page.sync_favorites(view) {
                self.layout(ctx);
            }
            if self.s.home_page.generation == 0 {
                self.reload_home();
            }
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
                .and_then(|_| self.s.menu.prepare(text, self.s.model.strings));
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
                    crate::window::favorites::refresh();
                    crate::window::network::refresh(ctx.hwnd);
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
                        if self
                            .s
                            .home_page
                            .focus
                            .and_then(|i| self.s.home_page.cards.get(i))
                            .is_some_and(|c| c.drive().is_none())
                        {
                            self.open_favorite(path, false);
                        } else {
                            self.open_sidebar_drive(ctx, path);
                        }
                    }
                    ctx.ui.input.keyboard_cues = true;
                    ctx.changed(true);
                }
            }
        }
    }
    pub(crate) fn leave_home_for_address(&mut self, ctx: &mut PaneContext<'_>) {
        if self.s.location == Location::Home {
            self.leave_special_view(ctx, oriel_core::view_mode::ViewMode::MillerColumns, "key");
        }
    }

    pub(crate) fn special_key(&mut self, ctx: &mut PaneContext<'_>, chord: KeyChord) -> bool {
        if ctx.ui.input.focused != Some(ctx.ui.content) {
            return false;
        }
        if self.s.location == Location::RecycleBin {
            return self.bin_key(ctx, chord).unwrap_or(false);
        }
        if !chord.ctrl && !chord.alt && matches!(chord.vk, 13 | 32 | 33..=40) {
            self.special_action(ctx, Action::CardKey(chord.vk));
            return true;
        }
        false
    }
    pub(crate) fn clear_home_hover(&mut self, ctx: &mut PaneContext<'_>) {
        let dirty = self.s.home_page.hover.has_shadow();
        self.s.home_page.hover.clear();
        ctx.changed(dirty);
    }
    /// M9.13: the A11 frames come from the window's animation clock (timer 52,
    /// armed after the paint this change requests); timer 17 is retired.
    pub(crate) fn sync_home_timer(&self, ctx: &mut PaneContext<'_>) {
        if self.s.location == Location::Home && self.s.home_page.hover.animating() {
            ctx.changed(true);
        }
    }
    pub(crate) fn home_move(&mut self, ctx: &mut PaneContext<'_>, x: f32, y: f32) {
        let card = self.s.home_page.hit(x, y);
        let now = crate::anim::now_ms();
        let dirty = self.s.home_page.hover.point(card, now);
        self.sync_home_timer(ctx);
        ctx.changed(dirty);
    }
    pub(crate) fn home_press(&mut self, ctx: &mut PaneContext<'_>, x: f32, y: f32) -> bool {
        let card = self.s.home_page.hit(x, y);
        let now = crate::anim::now_ms();
        self.s.home_page.hover.press(card, now);
        self.s.home_page.focus = card;
        self.sync_home_timer(ctx);
        ctx.changed(true);
        card.is_some()
    }
    pub(crate) fn home_release(&mut self, ctx: &mut PaneContext<'_>, x: f32, y: f32) {
        let card = self.s.home_page.hit(x, y);
        let now = crate::anim::now_ms();
        if let Some(i) = self.s.home_page.hover.release(card, now) {
            if let Some(c) = self.s.home_page.cards.get(i) {
                if c.drive().is_none() {
                    self.open_favorite(c.path.clone(), false);
                } else {
                    self.open_sidebar_drive(ctx, c.path.clone());
                }
            }
        }
        self.sync_home_timer(ctx);
        ctx.changed(true);
    }
    /// Dev (M9.13 perf): hover card `index` (or none) as a pointer move would.
    #[cfg(not(feature = "release"))]
    pub(crate) fn test_home_hover(&mut self, ctx: &mut PaneContext<'_>, index: Option<usize>) {
        if self.s.location != Location::Home {
            return;
        }
        let card = index.filter(|&i| i < self.s.home_page.cards.len());
        let dirty = self.s.home_page.hover.point(card, crate::anim::now_ms());
        self.sync_home_timer(ctx);
        ctx.changed(dirty);
    }
}
