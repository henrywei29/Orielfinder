//! Pane routing for special locations; Home's worker starts only on first use.
use super::{home_page::SectionKind, shell::Poster, special::*, Pane, PaneContext};
use crate::{
    command::{Command, KeyChord},
    window::{error, platform, record},
};
use oriel_core::view_mode::ViewMode;
use oriel_shell::home::HomeService;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Debug, PartialEq, Eq)]
enum Visit {
    Open,
    File,
    Missing,
    Unavailable,
}

fn check_recent(path: &Path, is_dir: impl Fn(&Path) -> std::io::Result<bool>) -> Visit {
    match is_dir(path) {
        Ok(true) => return Visit::Open,
        Ok(false) => return Visit::File,
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Visit::Unavailable,
        _ => {}
    }
    // The last ancestor includes the entire UNC share, not just the server.
    if path
        .ancestors()
        .last()
        .is_some_and(|root| root != path && is_dir(root).unwrap_or(false))
    {
        Visit::Missing
    } else {
        Visit::Unavailable
    }
}

#[test]
fn recent_missing_only_removed_when_root_is_reachable() {
    for (path, root) in [
        (r"D:\gone", r"D:\"),
        (r"\\server\share\gone", r"\\server\share\"),
    ] {
        let path = Path::new(path);
        assert_eq!(check_recent(path, |_| Ok(true)), Visit::Open);
        assert_eq!(check_recent(path, |_| Ok(false)), Visit::File);
        assert_eq!(
            check_recent(path, |p| {
                if p == path {
                    Err(std::io::ErrorKind::NotFound.into())
                } else {
                    Ok(false)
                }
            }),
            Visit::Unavailable
        );
        assert_eq!(
            check_recent(path, |p| if p == Path::new(root) {
                Ok(true)
            } else {
                Err(std::io::ErrorKind::NotFound.into())
            }),
            Visit::Missing
        );
        assert_eq!(
            check_recent(path, |_| Err(std::io::ErrorKind::PermissionDenied.into())),
            Visit::Unavailable
        );
    }
}

#[test]
fn recent_cancel_drops_a_queued_navigation_without_changing_favorites() {
    let mut home = Home::new(crate::workspace::test_wake());
    let (tx, rx) = std::sync::mpsc::channel();
    home.navigation = Some(rx);
    tx.send((PathBuf::from(r"D:\gone"), false, Visit::Missing))
        .unwrap();
    home.cancel_recent();
    assert!(home.navigation.is_some());
    home.checking_recent = true;
    home.cancel_recent();
    assert!(home.navigation.is_none());
}

#[test]
fn imp072_home_search_supersedes_pending_favorite_navigation() {
    crate::window::marquee_tests::with_pane(|owned, ctx| {
        let mut pane = owned.as_pane();
        pane.s.location = Location::Home;
        let (tx, rx) = std::sync::mpsc::channel();
        pane.s.home.navigation = Some(rx);
        pane.search_text(ctx, "notes", false, std::time::Instant::now());
        assert!(tx.send(("D:/test".into(), false, Visit::Open)).is_err());

        pane.execute(ctx, &Command::Back, false);
        let (tx, rx) = std::sync::mpsc::channel();
        pane.s.home.navigation = Some(rx);
        pane.execute(ctx, &Command::Forward, false);
        assert!(pane.s.search.is_whole_computer());
        assert!(tx.send(("D:/test".into(), false, Visit::Open)).is_err());
    });
}

pub(crate) const WM_HOME: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 27;
// Timer 17 was the A11 home hover frame timer; M9.13 moved it onto the window
// animation clock (timer 52). Id 17 stays reserved.
pub(crate) struct Home {
    pub(super) from_bin: bool,
    /// Only Back from results makes a query available to Forward on this Home page.
    pub(super) forward_search: Option<String>,
    // Share the shell.message status segment, keeping the error local to this pane.
    pub(super) message: Option<String>,
    service: Option<HomeService>,
    poster: Poster,
    navigation: Option<std::sync::mpsc::Receiver<(PathBuf, bool, Visit)>>,
    checking_recent: bool,
    recent_result: Option<(
        u64,
        std::sync::mpsc::Receiver<Vec<oriel_core::settings::RecentItem>>,
    )>,
    pub(crate) refresh_recent: bool,
}
impl Home {
    pub(crate) fn new(wake: crate::workspace::Wake) -> Self {
        Self {
            from_bin: false,
            forward_search: None,
            message: None,
            service: None,
            navigation: None,
            checking_recent: false,
            recent_result: None,
            refresh_recent: true,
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
        self.checking_recent = false;
    }
    pub(crate) fn cancel_recent(&mut self) {
        if self.checking_recent {
            self.cancel_navigation();
        }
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
        if location == Location::Home && ctx.first_frame {
            self.reload_home();
        }
        self.show_special(ctx, location);
    }

    /// Returning from search keeps the existing Home cards and Back destination.
    pub(super) fn show_special(&mut self, ctx: &mut PaneContext<'_>, location: Location) {
        if location != Location::DiskUsage {
            self.s.disk = None;
        }
        self.s.home.message = None;
        self.s.home.cancel_navigation();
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
        if location == Location::RecycleBin {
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
    fn record_special_leave(&mut self, ctx: &mut PaneContext<'_>) {
        self.s.home.forward_search = None;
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
        self.s.home.cancel_recent();
        self.clear_home_hover(ctx);
        if self.s.location == Location::RecycleBin {
            self.leave_bin(ctx);
        }
        self.s.location = Location::Folder;
        // Leaving the page stops its scan and frees the results.
        self.s.disk = None;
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
        self.s.home.refresh_recent = true;
    }
    pub(crate) fn open_favorite(&mut self, path: PathBuf, middle: bool) {
        self.check_home_folder(path, middle, false);
    }
    pub(crate) fn check_home_folder(&mut self, path: PathBuf, middle: bool, recent: bool) {
        self.s.home.message = None;
        let (tx, rx) = std::sync::mpsc::channel();
        let poster = self.s.home.poster.clone();
        self.s.home.navigation = Some(rx);
        self.s.home.checking_recent = recent;
        let _ = std::thread::Builder::new()
            .name("oriel-favorite-navigation".into())
            .spawn(move || {
                let result = if recent {
                    check_recent(&path, |p| p.metadata().map(|m| m.is_dir()))
                } else if path.is_dir() {
                    Visit::Open
                } else {
                    return;
                };
                if tx.send((path, middle, result)).is_ok() {
                    poster.post();
                }
            });
    }
    fn open_home_card(&mut self, ctx: &mut PaneContext<'_>, index: usize) {
        let Some(card) = self.s.home_page.cards.get(index) else {
            return;
        };
        let path = card.path.clone();
        match card.section() {
            SectionKind::Recent => self.check_home_folder(path, false, true),
            SectionKind::Favorites => self.open_favorite(path, false),
            _ => self.open_sidebar_drive(ctx, path),
        }
    }
    pub(super) fn forget_recent(&mut self, ctx: &PaneContext<'_>, path: Option<&Path>) {
        let Some(store) = ctx.store else { return };
        self.s.home.cancel_recent();
        match path {
            Some(p) => store.remove_recent_item(p),
            None => store.clear_recent_items(),
        }
        crate::window::hub::recent_changed();
    }
    pub(crate) fn refresh_recent(&mut self, ctx: &PaneContext<'_>) {
        if self.s.location != Location::Home || self.s.log_page.open {
            return;
        }
        self.s.home.refresh_recent = true;
        let (Some(service), Some(store)) = (&self.s.home.service, ctx.store) else {
            return;
        };
        let generation = store.recent_items_generation();
        let (tx, rx) = std::sync::mpsc::channel();
        self.s.home.recent_result = Some((generation, rx));
        self.s.home.refresh_recent = false;
        let poster = self.s.home.poster.clone();
        service.request_recent(store.recent_items(), move |items| {
            if tx.send(items).is_ok() {
                poster.post();
            }
        });
    }
    #[cfg(not(feature = "release"))]
    fn log_recent_count(&self, ctx: &PaneContext<'_>) {
        if oriel_core::identity::instance_scope().is_some_and(|s| s.starts_with("imp008-")) {
            let count = self
                .s
                .home_page
                .cards
                .iter()
                .filter(|c| c.section() == SectionKind::Recent)
                .count();
            let _ = platform::post_with(ctx.hwnd, crate::window::hub::WM_RECENT, count + 1);
        }
    }
    pub(crate) fn poll_home(&mut self, ctx: &mut PaneContext<'_>) {
        self.s.home.poster.clear();
        if let Some((path, middle, result)) = self
            .s
            .home
            .navigation
            .as_ref()
            .and_then(|r| r.try_recv().ok())
        {
            self.s.home.cancel_navigation();
            match result {
                Visit::File if !middle => {
                    let name = path
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned();
                    self.open_file(ctx, name, path);
                }
                Visit::File => {}
                Visit::Open if middle => self.open_path_tab(path),
                Visit::Open => self.open_sidebar_drive(ctx, path),
                Visit::Missing | Visit::Unavailable => {
                    let strings = self.s.model.strings;
                    self.s.home.message = Some(strings.open_failed(
                        &path.to_string_lossy(),
                        strings.t(oriel_core::catalogue::Key::Op_PathNotFoundShort),
                    ));
                    if result == Visit::Missing {
                        self.forget_recent(ctx, Some(&path));
                    }
                    ctx.changed(true);
                }
            }
        }
        let mut recent_changed = false;
        if let Some((generation, items)) = self
            .s
            .home
            .recent_result
            .as_ref()
            .and_then(|(g, rx)| rx.try_recv().ok().map(|items| (*g, items)))
        {
            self.s.home.recent_result = None;
            if self.s.location == Location::Home
                && ctx
                    .store
                    .is_some_and(|store| store.recent_items_generation() == generation)
            {
                self.s.home_page.recent_generation = Some(generation);
                recent_changed = self.s.home_page.set_recent(items);
            }
        }
        let mut changed = recent_changed;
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
        if changed && self.s.location == Location::Home && self.s.visible && !self.s.log_page.open {
            self.layout(ctx);
            #[cfg(not(feature = "release"))]
            if recent_changed {
                self.log_recent_count(ctx);
            }
            self.sync_home_timer(ctx);
            ctx.changed(true);
        }
    }
    pub(crate) fn prepare_special(&mut self, ctx: &mut PaneContext<'_>) -> bool {
        if self.s.location != Location::RecycleBin {
            crate::window::uia::disk_changed();
        }
        if self.s.location == Location::Home {
            let initial = self.s.home_page.recent_generation.is_none() && ctx.store.is_some();
            let local = initial && ctx.store.is_some_and(|s| self.s.home_page.sync_recent(s));
            if self
                .s
                .home_page
                .show_extensions(self.s.model.show_file_extensions())
                || local
            {
                self.layout(ctx);
            }
            #[cfg(not(feature = "release"))]
            if initial {
                self.log_recent_count(ctx);
            }
        }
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
            let stale = ctx.store.is_some_and(|s| {
                let generation = s.recent_items_generation();
                self.s.home_page.recent_generation != Some(generation)
                    && !self
                        .s
                        .home
                        .recent_result
                        .as_ref()
                        .is_some_and(|(g, _)| *g == generation)
            });
            if self.s.home.refresh_recent || stale {
                self.refresh_recent(ctx);
            }
        }
        self.poll_home(ctx);
        if self.s.location != Location::RecycleBin && ctx.first_frame {
            self.prepare_shell(ctx);
        }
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
                .and_then(|_| match &mut self.s.disk {
                    Some(disk) => disk.prepare(text, self.s.model.strings),
                    None => Ok(()),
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
        if self.s.location == Location::Home
            && self.s.home.forward_search.is_some()
            && matches!(command, Command::Forward)
        {
            return false;
        }
        match route_command(self.s.location, command) {
            Route::Pass => false,
            Route::Inert => true,
            Route::Leave(LeaveTo::FolderView(mode)) => {
                let mode = if let Command::SwitchView(digit) = command {
                    self.s.prefs.shortcut(*digit).unwrap_or(mode)
                } else {
                    mode
                };
                // The page's root folder was never listed underneath it.
                let root = self.s.disk.as_ref().map(|d| d.root.clone());
                self.leave_special_view(ctx, mode, "key");
                if let Some(root) = root {
                    self.open_disk_root(ctx, root);
                }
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
            Action::DiskParent => self.disk_parent(ctx),
            Action::Refresh => {
                if self.s.location == Location::DiskUsage {
                    self.start_disk(ctx);
                } else if self.s.location == Location::Home {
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
                    self.hide_tooltip(ctx);
                    if self.s.home_page.key(vk).is_some() {
                        if let Some(i) = self.s.home_page.focus {
                            self.open_home_card(ctx, i);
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
        if self.s.location == Location::DiskUsage {
            return self.disk_key(ctx, chord);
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
        let button = self.s.home_page.hit_disk(x, y);
        let dirty =
            self.s.home_page.hover.point(card, now) | self.s.home_page.hover.point_disk(button);
        if dirty && (self.s.home_page.recent_hover().is_some() || button.is_some()) {
            self.s.home_page.hover.tip_pending = true;
            platform::set_timer(
                ctx.hwnd,
                super::TIMER_TOOLTIP,
                crate::window::tooltip::DELAY_MS,
            );
        }
        self.sync_home_timer(ctx);
        ctx.changed(dirty);
    }
    pub(crate) fn home_press(&mut self, ctx: &mut PaneContext<'_>, x: f32, y: f32) -> bool {
        let card = self.s.home_page.hit(x, y);
        if card.is_some() {
            self.s.home.cancel_recent();
        }
        let now = crate::anim::now_ms();
        self.s.home_page.hover.press(card, now);
        self.s.home_page.hover.disk_pressed = self.s.home_page.hit_disk(x, y);
        self.s.home_page.focus = card;
        self.sync_home_timer(ctx);
        ctx.changed(true);
        card.is_some()
    }
    pub(crate) fn home_release(&mut self, ctx: &mut PaneContext<'_>, x: f32, y: f32) {
        // The hub wake can still be queued behind this button-up.
        if ctx.store.is_some_and(|s| {
            self.s.home_page.recent_generation != Some(s.recent_items_generation())
        }) {
            self.clear_home_hover(ctx);
            return;
        }
        let card = self.s.home_page.hit(x, y);
        let now = crate::anim::now_ms();
        let button = self.s.home_page.hover.disk_pressed.take();
        let released = self.s.home_page.hover.release(card, now);
        if button.is_some() {
            // A press on the button never opens the drive, even when released elsewhere.
            if button == self.s.home_page.hit_disk(x, y) {
                self.open_home_disk(button);
            }
        } else if let Some(i) = released {
            self.open_home_card(ctx, i);
        }
        self.sync_home_timer(ctx);
        ctx.changed(true);
    }
    pub(crate) fn open_home_disk(&mut self, card: Option<usize>) {
        if let Some(card) = card.and_then(|i| self.s.home_page.cards.get(i)) {
            self.open_disk_tab(card.path.clone());
        }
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
