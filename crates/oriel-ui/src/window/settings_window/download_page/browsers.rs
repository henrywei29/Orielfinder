//! The page owns a timer only while instructions are visible. Workers never own the HWND.
use super::*;
use oriel_browserhost::{self as host, Browser};
use oriel_core::paths::AppPaths;
use std::time::{Duration, Instant};

pub(in crate::window::settings_window) const BROWSER_TIMER: usize = 60;
const BROWSERS: [Browser; 2] = [Browser::Edge, Browser::Chrome];
const NAMES: [&str; 2] = ["Edge", "Chrome"];
const PAGES: [&str; 2] = ["edge://extensions", "chrome://extensions"];

#[derive(Default)]
pub(super) struct CardState {
    rows: [Row; 2],
    setup: bool,
    checking: bool,
    timer: bool,
}

#[derive(Default)]
struct Row {
    installed: bool,
    connected: bool,
    open: bool,
    removed: bool,
    busy: bool,
    copied: Option<(Key, Instant)>,
    error: Option<Key>,
}

#[derive(Clone, Copy)]
enum Job {
    Detect,
    Poll,
    CopyUrl(usize),
    Copy(usize),
    Remove(usize),
    CleanupPage(usize),
}

impl Job {
    fn prepares(self) -> bool {
        matches!(self, Self::CopyUrl(_) | Self::Copy(_))
    }
}

pub(in crate::window) enum Reply {
    Installed([bool; 2], [bool; 2]),
    Seen([bool; 2]),
    Action(usize, std::result::Result<Done, Key>),
}

pub(in crate::window) enum Done {
    Removed,
    Copied(Key),
}

fn seen(paths: &AppPaths) -> [bool; 2] {
    ["edge", "chrome"].map(|name| host::status(paths, name).seen.is_some())
}

fn action(paths: &AppPaths, job: Job, i: usize, hwnd: isize) -> std::result::Result<Done, Key> {
    let browser = BROWSERS[i];
    let root = downloads::browser_root();
    if matches!(job, Job::Remove(_)) {
        host::remove(paths, root, browser).map_err(|_| Key::Browser_RemoveFailed)?;
        return Ok(Done::Removed);
    }
    let mut text = PAGES[i].to_owned();
    if job.prepares() {
        let exe = downloads::browser_host().ok_or(Key::Browser_PrepareFailed)?;
        let folder =
            host::prepare(paths, root, browser, &exe).map_err(|_| Key::Browser_PrepareFailed)?;
        downloads::browser::ensure_started(paths);
        if matches!(job, Job::Copy(_)) {
            text = folder.display().to_string();
        }
    }
    oriel_shell::clipboard::set_text(hwnd, &text)
        .map_err(|_| Key::Ui_preview_quick_look_toasts_4)?;
    Ok(Done::Copied(if matches!(job, Job::Copy(_)) {
        Key::Browser_Copy
    } else {
        Key::Browser_CopyUrl
    }))
}

fn dispatch(paths: &AppPaths, job: Job, hwnd: isize) -> Reply {
    match job {
        Job::Detect => Reply::Installed(
            BROWSERS.map(|b| host::browser_path(b).is_some()),
            seen(paths),
        ),
        Job::Poll => Reply::Seen(seen(paths)),
        Job::CopyUrl(i) | Job::Copy(i) | Job::Remove(i) | Job::CleanupPage(i) => {
            Reply::Action(i, action(paths, job, i, hwnd))
        }
    }
}

impl CardState {
    #[cfg(all(test, not(feature = "release")))]
    pub(super) fn sample(&mut self, state: &str) {
        self.detect([true; 2], [state == "connected"; 2]);
        self.rows[0].open = matches!(state, "expanded" | "failure");
        self.rows[1].open = state == "expanded";
        self.rows[0].removed = state == "removed";
        self.rows[0].error = (state == "failure").then_some(Key::Browser_PrepareFailed);
    }

    fn detect(&mut self, installed: [bool; 2], connected: [bool; 2]) -> Option<String> {
        self.connect(connected);
        let setup = std::mem::take(&mut self.setup);
        let mut focus = None;
        for (i, row) in self.rows.iter_mut().enumerate() {
            row.installed = installed[i];
            if setup && row.installed && !row.connected {
                row.open = true;
                row.removed = false;
                focus.get_or_insert_with(|| format!("dl.browser.toggle.{i}"));
            }
        }
        focus
    }

    fn connect(&mut self, connected: [bool; 2]) -> bool {
        let mut changed = false;
        for (row, yes) in self.rows.iter_mut().zip(connected) {
            if row.busy || row.connected == yes {
                continue;
            }
            row.connected = yes;
            row.copied = None;
            row.open = false;
            row.removed = false;
            row.error = None;
            changed = true;
        }
        changed
    }

    fn watching(&self, page: Page) -> bool {
        page == Page::Downloads && self.rows.iter().any(|r| r.installed && r.open)
    }

    fn clear_expired(&mut self, now: Instant) -> bool {
        let mut changed = false;
        for row in &mut self.rows {
            if row.copied.is_some_and(|(_, until)| now >= until) {
                row.copied = None;
                changed = true;
            }
        }
        changed
    }

    pub(super) fn append(&self, controls: &mut Vec<Control>) {
        let s = language::strings();
        controls.push(Control::new(
            "dl.browsers",
            s.t(Key::Browser_Title),
            Kind::Text,
        ));
        let mut takeover = Control::new(
            "dl.takeover",
            s.t(Key::Downloads_Takeover),
            Kind::Toggle(false),
        );
        takeover.binding = Some(KEY_DOWNLOAD_TAKEOVER);
        controls.push(takeover);
        for (i, row) in self.rows.iter().enumerate().filter(|(_, r)| r.installed) {
            let name = NAMES[i];
            let make = |action: &str, key, label: &str| {
                let label_key = if row.copied.is_some_and(|(copied, _)| copied == key) {
                    Key::Browser_Copied
                } else {
                    key
                };
                let mut c = button(&format!("dl.browser.{action}.{i}"), s.t(label_key));
                c.row_label = Some(label.into());
                c.spoken_name = Some(format!("{name} · {label} · {}", c.name));
                c.enabled = !row.busy;
                c
            };
            if row.connected {
                controls.push(Control::new(&format!("dl.connected.{i}"), name, Kind::Text));
                controls.push(make(
                    "remove",
                    Key::Settings_RemoveFolder,
                    s.t(Key::Browser_Connected),
                ));
            } else {
                let key = if row.open {
                    Key::Downloads_Collapse
                } else {
                    Key::Downloads_Expand
                };
                let mut toggle = make("toggle", key, name);
                toggle.button_icon = Some(if row.open { 0xe70e } else { 0xe70d });
                toggle.tooltip = format!("{} · {name}", toggle.name);
                toggle.spoken_name = Some(toggle.tooltip.clone());
                controls.push(toggle);
                if row.open {
                    let (mode, load) = if i == 0 {
                        (Key::Browser_EdgeMode, Key::Browser_EdgeLoad)
                    } else {
                        (Key::Browser_ChromeMode, Key::Browser_ChromeLoad)
                    };
                    controls.push(make(
                        "open",
                        Key::Browser_CopyUrl,
                        &format!("1. {}", s.t(mode)),
                    ));
                    controls.push(make(
                        "copy",
                        Key::Browser_Copy,
                        &format!("2. {}", s.t(load)),
                    ));
                } else if row.removed {
                    controls.push(make(
                        "cleanup",
                        Key::Browser_CopyUrl,
                        s.t(Key::Browser_Removed),
                    ));
                }
            }
            if let Some(key) = row.error {
                let mut error = note(&format!("dl.browserError.{i}"), key);
                error.spoken_name = Some(format!("{name} · {}", error.name));
                controls.push(error);
            }
        }
        if self.rows.iter().any(|row| row.installed && row.open) {
            controls.push(Control::new(
                "dl.browserAccess",
                s.t(Key::Browser_SiteDataAccess),
                Kind::Text,
            ));
        }
    }
}

impl State {
    pub(in crate::window::settings_window) fn visit_browsers(&mut self, page: Page) {
        if page == Page::Downloads {
            // Keep the bound toggle visible while refreshing the cached browser rows.
            if let Some(state) = &mut self.pages[Page::Downloads as usize] {
                if let Some(i) = state.controls.iter().position(|c| c.id == "dl.takeover") {
                    state.controls.truncate(i + 1);
                    state.text.clear();
                }
            }
            self.run_browser_job(Job::Detect);
        } else {
            let card = &mut self.downloads.browsers;
            card.setup = false;
            for row in &mut card.rows {
                row.copied = None;
                row.installed = false;
                row.open = false;
            }
            self.browser_timer();
        }
    }

    pub(in crate::window::settings_window) fn show_browser_setup(&mut self) {
        if self.navigation.page == Page::Downloads {
            self.downloads.browsers.setup = true;
            self.run_browser_job(Job::Detect);
        }
    }

    fn browser_timer(&mut self) {
        let card = &mut self.downloads.browsers;
        let watch = card.watching(self.navigation.page)
            || (self.navigation.page == Page::Downloads
                && card.rows.iter().any(|r| r.copied.is_some()));
        if watch == card.timer {
            return;
        }
        if watch {
            card.timer = platform::set_timer(self.hwnd, BROWSER_TIMER, 1000) != 0;
        } else {
            platform::kill_timer(self.hwnd, BROWSER_TIMER);
            card.timer = false;
        }
    }

    pub(in crate::window::settings_window) fn poll_browsers(&mut self) {
        if self.downloads.browsers.clear_expired(Instant::now()) {
            self.refresh_browsers(None);
        }
        let card = &self.downloads.browsers;
        if card.watching(self.navigation.page) && !card.rows.iter().any(|r| r.busy) {
            self.run_browser_job(Job::Poll);
        }
    }

    fn run_browser_job(&mut self, job: Job) {
        let Some(shared) = hub::shared() else { return };
        let card = &mut self.downloads.browsers;
        let index = match job {
            Job::Detect | Job::Poll => {
                if card.checking {
                    return;
                }
                card.checking = true;
                None
            }
            Job::CopyUrl(i) | Job::Copy(i) | Job::Remove(i) | Job::CleanupPage(i) => {
                card.rows[i].busy = true;
                Some(i)
            }
        };
        let no = self.no;
        let hwnd = self.hwnd.0 as isize;
        if std::thread::Builder::new()
            .name("browser-setup".into())
            .spawn(move || {
                let reply = dispatch(&shared.paths, job, hwnd);
                hub::settings_message(Message::Download(no, Update::Browser(reply)));
            })
            .is_err()
        {
            if let Some(i) = index {
                card.rows[i].busy = false;
                card.rows[i].error = Some(Key::Browser_PrepareFailed);
            } else {
                card.checking = false;
            }
        }
    }

    pub(super) fn browser_action(&mut self, rest: &str) {
        let Some((id, index)) = rest.rsplit_once('.') else {
            return;
        };
        let Ok(i) = index.parse::<usize>() else {
            return;
        };
        let Some(row) = self.downloads.browsers.rows.get_mut(i) else {
            return;
        };
        if !row.installed || row.busy {
            return;
        }
        row.error = None;
        row.copied = None;
        match id {
            "browser.toggle" if !row.connected => {
                row.open = !row.open;
                row.removed = false;
            }
            "browser.open" if row.open => self.run_browser_job(Job::CopyUrl(i)),
            "browser.copy" if row.open => self.run_browser_job(Job::Copy(i)),
            "browser.cleanup" if row.removed => self.run_browser_job(Job::CleanupPage(i)),
            "browser.remove" if row.connected => self.run_browser_job(Job::Remove(i)),
            _ => return,
        }
        self.refresh_browsers(None);
    }

    pub(super) fn browser_reply(&mut self, reply: Reply) {
        let card = &mut self.downloads.browsers;
        let mut focus = None;
        match reply {
            Reply::Installed(installed, connected) => {
                card.checking = false;
                if self.navigation.page != Page::Downloads {
                    return;
                }
                focus = card.detect(installed, connected);
            }
            Reply::Seen(connected) => {
                card.checking = false;
                if card.setup || !card.rows.iter().any(|r| r.installed) {
                    if self.navigation.page == Page::Downloads {
                        self.run_browser_job(Job::Detect);
                    }
                    return;
                }
                // A poll started before removal must not reconnect the removed row.
                let active = std::array::from_fn(|i| {
                    if card.rows[i].open {
                        connected[i]
                    } else {
                        card.rows[i].connected
                    }
                });
                if !card.watching(self.navigation.page) || !card.connect(active) {
                    return;
                }
            }
            Reply::Action(i, result) => {
                let row = &mut card.rows[i];
                row.busy = false;
                match result {
                    Ok(Done::Removed) => {
                        row.connected = false;
                        row.removed = true;
                    }
                    Ok(Done::Copied(key)) if self.navigation.page == Page::Downloads => {
                        row.copied = Some((key, Instant::now() + Duration::from_millis(1500)));
                    }
                    Ok(Done::Copied(_)) => {}
                    Err(key) => row.error = Some(key),
                }
            }
        }
        self.refresh_browsers(focus.as_deref());
    }

    fn refresh_browsers(&mut self, focus: Option<&str>) {
        self.browser_timer();
        if self.navigation.page == Page::Downloads {
            if let Some(page) = &self.pages[Page::Downloads as usize] {
                self.downloads.preserve(&page.controls);
            }
            let focus = focus.filter(|_| !self.downloads.pending_inline());
            self.rebuild_downloads(focus);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takeover_is_bound_before_detection_and_only_buttons_prepare() {
        let mut card = CardState::default();
        let mut controls = vec![];
        card.append(&mut controls);
        assert_eq!(controls.len(), 2);
        let toggle = &controls[1];
        assert_eq!(toggle.binding, Some(KEY_DOWNLOAD_TAKEOVER));
        assert!(toggle.focusable());
        assert_eq!(
            toggle.data().name,
            language::strings().t(Key::Downloads_Takeover)
        );
        let mut settings = Settings::default();
        assert_eq!(settings.get_bool(KEY_DOWNLOAD_TAKEOVER), Some(false));
        settings.set_bool(KEY_DOWNLOAD_TAKEOVER, true);
        Binding::default().load(&mut controls, &settings);
        assert!(matches!(controls[1].kind, Kind::Toggle(true)));
        card.detect([true, false], [false; 2]);
        controls.clear();
        card.append(&mut controls);
        assert_eq!(controls.len(), 3);
        assert!(controls[2].data().name.contains("Edge"));
        assert!(!Job::Detect.prepares());
        assert!(!Job::Poll.prepares());
        assert!(!Job::CleanupPage(0).prepares());
        assert!(Job::CopyUrl(0).prepares());
        assert!(Job::Copy(1).prepares());
    }

    #[test]
    fn only_hello_connects_and_stops_polling() {
        let dir = oriel_core::test_root::TestDir::new("browser", "handshake");
        let paths = AppPaths::from_local_app_data(dir.path());
        let mut card = CardState {
            setup: true,
            ..Default::default()
        };
        card.detect([true, false], seen(&paths));
        assert!(!paths.data.exists());
        assert!(card.watching(Page::Downloads));
        host::update_link(&paths, "edge", None, Some(true)).unwrap();
        assert_eq!(seen(&paths), [false; 2]);
        host::update_link(&paths, "edge", Some("1"), None).unwrap();
        card.connect(seen(&paths));
        assert!(card.rows[0].connected);
        assert!(!card.rows[0].open);
        assert!(!card.watching(Page::Downloads));
    }

    #[test]
    fn browser_timer_stops_on_page_exit_or_collapse() {
        let mut card = CardState::default();
        card.detect([true; 2], [false; 2]);
        card.rows[0].open = true;
        assert!(card.watching(Page::Downloads));
        assert!(!card.watching(Page::General));
        card.rows[0].open = false;
        assert!(!card.watching(Page::Downloads));
    }

    #[test]
    fn copied_label_expires_on_the_clicked_button_including_cleanup() {
        assert_eq!(PAGES, ["edge://extensions", "chrome://extensions"]);
        let mut card = CardState::default();
        card.detect([true; 2], [false; 2]);
        card.rows[0].open = true;
        card.rows[1].removed = true;
        let now = Instant::now();
        for row in &mut card.rows {
            row.copied = Some((Key::Browser_CopyUrl, now + Duration::from_secs(1)));
        }
        let mut controls = vec![];
        card.append(&mut controls);
        let copied = language::strings().t(Key::Browser_Copied);
        assert_eq!(controls.iter().filter(|c| c.name == copied).count(), 2);
        assert!(!card.clear_expired(now));
        assert!(card.clear_expired(now + Duration::from_secs(2)));
        controls.clear();
        card.append(&mut controls);
        assert!(!controls.iter().any(|c| c.name == copied));
    }

    #[test]
    fn setup_skips_connected_browsers_and_cleanup_never_registers() {
        let mut card = CardState {
            setup: true,
            ..Default::default()
        };
        assert_eq!(
            card.detect([true; 2], [true, false]).as_deref(),
            Some("dl.browser.toggle.1")
        );
        let mut controls = vec![];
        card.append(&mut controls);
        assert!(controls.iter().any(|c| c.id == "dl.browserAccess"));
        assert!(!card.rows[0].open);
        assert!(card.rows[1].open);
        card.rows[0].connected = false;
        card.rows[0].removed = true;
        controls.clear();
        card.append(&mut controls);
        assert!(controls.iter().any(|c| c.id == "dl.browser.cleanup.0"));
        let cleanup = controls
            .iter()
            .find(|c| c.id == "dl.browser.cleanup.0")
            .unwrap();
        assert_eq!(cleanup.name, language::strings().t(Key::Browser_CopyUrl));
        assert!(!controls.iter().any(|c| c.id == "dl.browser.open.0"));
        assert!(controls
            .iter()
            .filter(|c| c.id.starts_with("dl.browser."))
            .all(|c| {
                c.data().name.contains(if c.id.ends_with(".0") {
                    "Edge"
                } else {
                    "Chrome"
                })
            }));
    }

    #[test]
    fn browser_refresh_keeps_an_unsaved_site() {
        let settings = Settings::default();
        let mut model = Model::default();
        model.select_site("portal.test".into(), &settings.download_rules());
        model.browsers.detect([true; 2], [true, false]);
        let controls = model.build(&settings);
        assert!(controls
            .iter()
            .any(|c| matches!(&c.kind, Kind::TextBox(t) if t.text == "portal.test")));
        assert!(settings.download_rules().entries().is_empty());
        assert!(controls.iter().any(|c| c.id == "dl.browser.remove.0"));
        assert!(controls.iter().any(|c| c.id == "dl.browser.toggle.1"));
    }
}
