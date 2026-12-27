//! The programs of the start menu and the settings of Windows as results of the search.
//!
//! Windows takes seconds to list them, so the search goes on without the lists until they
//! are there. They are only in memory.

use super::{
    catalog::is_content_query,
    engine::pick_key,
    found::Found,
    name_list::{NameList, SearchName},
    rows::{FileTarget, Row, Setting},
};
use oriel_search::{LocalDateTime, MatchClass, Picks, SearchQuery};
use oriel_shell::system_items::{self, Program, Programs};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

/// Settings are not to push the files out of the window. One more letter brings the others.
const MOST_SETTINGS: usize = 3;

/// How old the list of programs may get before opening the window renews it.
const PROGRAMS_ARE_NEW_FOR: Duration = Duration::from_secs(5 * 60);

/// A program that registered itself badly can block Windows. After this time the results
/// count as complete without the missing list.
const LONGEST_WAIT: Duration = Duration::from_secs(3);

/// Each function runs on a thread of its own.
#[derive(Clone)]
pub(super) struct SystemSource {
    pub programs: Arc<dyn Fn() -> Programs + Send + Sync>,
    pub settings: Arc<dyn Fn() -> Vec<Setting> + Send + Sync>,
}

impl SystemSource {
    pub fn of_this_computer() -> Self {
        Self {
            programs: Arc::new(|| system_items::programs().unwrap_or_default()),
            settings: Arc::new(all_settings),
        }
    }
}

/// The control panel comes second: Settings is what Microsoft is moving everything to.
fn all_settings() -> Vec<Setting> {
    let control_panel = std::thread::spawn(system_items::control_panel);
    let windows = system_items::windows_settings().unwrap_or_default();
    let control_panel = control_panel.join().ok().and_then(Result::ok);
    let windows = windows.into_iter().map(Setting::Windows);
    let control_panel = control_panel.into_iter().flatten();
    windows
        .chain(control_panel.map(Setting::ControlPanel))
        .collect()
}

/// A list that has arrived.
pub(super) enum SystemList {
    Programs(Programs),
    Settings(Vec<Setting>),
}

impl SystemList {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Programs(_) => "programs",
            Self::Settings(_) => "settings",
        }
    }

    pub fn entry_count(&self) -> usize {
        match self {
            Self::Programs(list) => list.programs.len(),
            Self::Settings(list) => list.len(),
        }
    }
}

pub(super) type LoadList = Box<dyn FnOnce() -> SystemList + Send>;

/// The state of one list.
#[derive(Default)]
struct Loading {
    asked_at: Option<Instant>,
    is_running: bool,
    /// Until then the results wait for the first version of the list.
    wait_until: Option<Instant>,
}

impl Loading {
    fn begin(&mut self, now: Instant) {
        if self.asked_at.is_none() {
            self.wait_until = Some(now + LONGEST_WAIT);
        }
        self.asked_at = Some(now);
        self.is_running = true;
    }

    fn finish(&mut self) {
        self.is_running = false;
        self.wait_until = None;
    }

    /// True if the time for waiting has just passed.
    fn give_up(&mut self, now: Instant) -> bool {
        self.wait_until.take_if(|end| *end <= now).is_some()
    }
}

#[derive(Default)]
pub(super) struct SystemItems {
    source: Option<SystemSource>,
    programs: NameList<Program>,
    /// Lower-case, with a `\` at the end.
    shortcut_folders: Vec<String>,
    settings: NameList<Setting>,
    loading_programs: Loading,
    loading_settings: Loading,
}

#[derive(Default)]
pub(super) struct FoundItems {
    pub programs: Vec<Found>,
    pub settings: Vec<Found>,
}

impl SystemItems {
    /// Without a source there are only files.
    pub fn new(source: Option<SystemSource>) -> Self {
        Self {
            source,
            ..Self::default()
        }
    }

    /// What has to be loaded now. The settings change only with Windows itself.
    pub fn lists_to_load(&mut self, now: Instant) -> Vec<LoadList> {
        let Some(source) = &self.source else {
            return Vec::new();
        };
        let mut lists: Vec<LoadList> = Vec::new();
        let (programs, settings) = (&mut self.loading_programs, &mut self.loading_settings);
        let are_programs_old = programs
            .asked_at
            .is_none_or(|asked| now.saturating_duration_since(asked) >= PROGRAMS_ARE_NEW_FOR);
        if are_programs_old && !programs.is_running {
            programs.begin(now);
            let load = source.programs.clone();
            lists.push(Box::new(move || SystemList::Programs(load())));
        }
        if settings.asked_at.is_none() {
            settings.begin(now);
            let load = source.settings.clone();
            lists.push(Box::new(move || SystemList::Settings(load())));
        }
        lists
    }

    pub fn accept(&mut self, list: SystemList) {
        match list {
            SystemList::Programs(list) => {
                self.loading_programs.finish();
                // If Windows could not list them this time, the old ones are better than none.
                if !list.programs.is_empty() {
                    self.programs = NameList::new(list.programs, names_of_program);
                    self.shortcut_folders = folder_prefixes(&list.shortcut_folders);
                }
            }
            SystemList::Settings(list) => {
                self.loading_settings.finish();
                self.settings = NameList::new(list, names_of_setting);
            }
        }
    }

    /// Something may still be missing in the results.
    pub fn is_waiting(&self) -> bool {
        self.waits_until().is_some()
    }

    pub fn waits_until(&self) -> Option<Instant> {
        let lists = [&self.loading_programs, &self.loading_settings];
        lists.iter().filter_map(|list| list.wait_until).min()
    }

    /// True if the results no longer wait for a list that is late.
    pub fn give_up_late_lists(&mut self, now: Instant) -> bool {
        let gave_up =
            [&mut self.loading_programs, &mut self.loading_settings].map(|list| list.give_up(now));
        gave_up.contains(&true)
    }

    /// Whoever writes a filter, a folder or a wildcard is looking for files.
    pub fn find(&mut self, text: &str, now: LocalDateTime, picks: &Picks) -> FoundItems {
        let query = SearchQuery::parse(text, now);
        if !query.is_plain_name() || is_content_query(text, &query) {
            return FoundItems::default();
        }
        let picked = picks.lookup(text);
        let found = |row: Row, class: MatchClass| Found {
            is_picked: picked == Some(pick_key(&row.address()).as_str()),
            row,
            class,
        };
        let programs = self.programs.search(text, now).into_iter();
        let programs = programs
            .map(|(program, class)| found(Row::program(program, &query), rank_of_program(class)));
        let settings = self.settings.search(text, now).into_iter();
        let settings = settings
            .map(|(setting, class)| found(Row::setting(setting, &query), rank_of_setting(class)));
        FoundItems {
            programs: programs.collect(),
            settings: best_settings(settings.collect()),
        }
    }

    /// Takes away the files that would show one of these programs a second time.
    pub fn remove_repeats(&self, files: &mut Vec<Found>, programs: &[Found]) {
        let shown = ShownPrograms::new(programs);
        files.retain(|found| {
            let is_repeat = |file| shown.is_started_file(file) || self.is_shortcut(file, &shown);
            !found.row.file().is_some_and(is_repeat)
        });
    }

    /// Windows makes its list of programs from the shortcuts in these folders.
    fn is_shortcut(&self, file: &FileTarget, shown: &ShownPrograms) -> bool {
        file.extension.eq_ignore_ascii_case("lnk")
            && shown.names.contains(&lower_case(file.path.file_stem()))
            && self.is_in_shortcut_folder(&file.path)
    }

    fn is_in_shortcut_folder(&self, path: &Path) -> bool {
        let path = lower_case(Some(path));
        let mut folders = self.shortcut_folders.iter();
        folders.any(|folder| path.starts_with(folder))
    }
}

/// Whoever types "code" most likely wants Visual Studio Code, even if there are folders with
/// exactly this name. So the beginning of any word counts as much as the whole name.
fn rank_of_program(class: MatchClass) -> MatchClass {
    if class <= MatchClass::WordStart {
        MatchClass::Exact
    } else {
        class
    }
}

/// Settings are needed less often: a file with exactly this name stays before them.
fn rank_of_setting(class: MatchClass) -> MatchClass {
    if class <= MatchClass::WordStart {
        class.min(MatchClass::Prefix)
    } else {
        class
    }
}

fn best_settings(mut settings: Vec<Found>) -> Vec<Found> {
    settings.sort_by_key(|found| !found.is_picked);
    settings.truncate(MOST_SETTINGS);
    settings
}

fn names_of_program(program: &Program) -> Vec<SearchName<'_>> {
    vec![SearchName {
        text: &program.name,
        weight: 0.0,
        worst_match: MatchClass::Tolerant,
    }]
}

/// Whole pages come first and other words for a setting last.
fn names_of_setting(setting: &Setting) -> Vec<SearchName<'_>> {
    let (is_page, keywords) = match setting {
        Setting::Windows(setting) => (setting.is_page, setting.keywords.as_slice()),
        Setting::ControlPanel(_) => (false, [].as_slice()),
    };
    let name = SearchName {
        text: setting.name(),
        weight: if is_page { 2.0 } else { 1.0 },
        worst_match: MatchClass::Tolerant,
    };
    let other_words = keywords.iter().map(|word| SearchName {
        text: word,
        weight: 0.0,
        // The user does not see this word, so half of it would look like a mistake.
        worst_match: MatchClass::WordStart,
    });
    std::iter::once(name).chain(other_words).collect()
}

/// The programs among the results, in lower case.
struct ShownPrograms {
    names: HashSet<String>,
    files: HashSet<String>,
}

impl ShownPrograms {
    fn new(programs: &[Found]) -> Self {
        let programs = || programs.iter().filter_map(|found| found.row.as_program());
        Self {
            names: programs().map(|p| p.name.to_lowercase()).collect(),
            files: programs()
                .filter_map(|p| p.file.as_deref())
                .map(|file| lower_case(Some(file)))
                .collect(),
        }
    }

    fn is_started_file(&self, file: &FileTarget) -> bool {
        self.files.contains(&lower_case(Some(&file.path)))
    }
}

fn folder_prefixes(folders: &[PathBuf]) -> Vec<String> {
    let prefix = |folder: &PathBuf| {
        let folder = lower_case(Some(folder));
        format!(r"{}\", folder.trim_end_matches('\\'))
    };
    folders.iter().map(prefix).collect()
}

fn lower_case(path: Option<impl AsRef<Path>>) -> String {
    path.map(|path| path.as_ref().to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests;
