//! The programs of the start menu and the settings of Windows as results of the search.
//!
//! Windows takes seconds to list them, so the search goes on without the lists until they
//! are there. They are only in memory.

use super::{
    engine::{normalize_pick_query, pick_key},
    found::{Found, ProgramRank},
    name_list::{NameList, SearchName},
    rows::{FileTarget, Row, Setting},
};
use oriel_search::{LocalDateTime, MatchClass, Picks, SavedFilters, SearchQuery};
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

    pub fn is_waiting_for_programs(&self) -> bool {
        self.loading_programs.wait_until.is_some()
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
    pub fn find(
        &mut self,
        text: &str,
        now: LocalDateTime,
        picks: &Picks,
        filters: &SavedFilters,
    ) -> FoundItems {
        let query = SearchQuery::parse_with_filters(text, now, filters);
        if !query.is_plain_name() || query.is_content_query() {
            return FoundItems::default();
        }
        let picked = picks.lookup(text);
        let normalized_text = normalize_pick_query(text);
        let found = |row: Row, class: MatchClass, program: Option<ProgramRank>| Found {
            is_picked: picked == Some(pick_key(&row.address()).as_str()),
            row,
            class,
            program,
        };
        let programs = self
            .programs
            .search(text, now)
            .into_iter()
            .map(|(program, class)| {
                let rank = program_rank(&program, &normalized_text, class);
                found(Row::program(program, &query), class, Some(rank))
            });
        let settings = self.settings.search(text, now).into_iter();
        let settings = settings.map(|(setting, class)| {
            found(Row::setting(setting, &query), rank_of_setting(class), None)
        });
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

fn program_rank(program: &Program, normalized_query: &str, class: MatchClass) -> ProgramRank {
    if class == MatchClass::Tolerant {
        ProgramRank::Tolerant
    } else if is_uninstaller(program) || is_setup_or_removal(&program.name) {
        ProgramRank::SetupOrRemoval
    } else if !normalized_query.is_empty()
        && normalize_pick_query(&program.name) == normalized_query
    {
        ProgramRank::ExactName
    } else {
        ProgramRank::Matching
    }
}

/// The same labels occur on Start menu entries and on downloaded files.
pub(super) fn is_setup_or_removal(name: &str) -> bool {
    name.contains("安装")
        || name.contains("卸载")
        || name.split(|ch: char| !ch.is_alphanumeric()).any(|word| {
            ["setup", "install", "installer"]
                .iter()
                .any(|label| word.eq_ignore_ascii_case(label))
                || strip_prefix_ignore_case(word, "unins").is_some()
        })
}

pub(super) fn is_uninstaller(program: &Program) -> bool {
    has_uninstaller_file(program.file.as_deref()) || has_uninstaller_name(&program.name)
}

fn has_uninstaller_file(file: Option<&Path>) -> bool {
    let Some(name) = file.and_then(Path::file_name) else {
        return false;
    };
    let name = name.to_string_lossy();
    strip_prefix_ignore_case(&name, "unins").is_some()
}

fn has_uninstaller_name(name: &str) -> bool {
    let name = name.trim_start();
    ["uninstall", "卸载", "解除安装"]
        .into_iter()
        .any(|prefix| strip_prefix_ignore_case(name, prefix).is_some())
}

/// The name of the program being uninstalled, so "卸载微信输入法" ranks before
/// "卸载企业微信" when searching for "微信".
fn uninstaller_subject(name: &str) -> Option<&str> {
    let name = name.trim_start();
    for prefix in ["卸载", "解除安装"] {
        if let Some(rest) = strip_prefix_ignore_case(name, prefix) {
            let subject = trim_leading_separators(rest);
            return (!subject.is_empty()).then_some(subject);
        }
    }
    let rest = strip_prefix_ignore_case(name, "uninstall")?;
    // In "Uninstaller", "er" is part of the word, not a program name.
    if rest.chars().next().is_some_and(char::is_alphanumeric) {
        return None;
    }
    let subject = trim_leading_separators(rest);
    (!subject.is_empty()).then_some(subject)
}

fn strip_prefix_ignore_case<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let mut chars = text.chars();
    for expected in prefix.chars() {
        let actual = chars.next()?;
        if !actual.to_lowercase().eq(expected.to_lowercase()) {
            return None;
        }
    }
    Some(chars.as_str())
}

fn trim_leading_separators(text: &str) -> &str {
    text.trim_start_matches(|ch: char| ch.is_whitespace() || matches!(ch, '-' | '–' | '—' | ':'))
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
    if is_uninstaller(program) {
        let mut names = Vec::new();
        if let Some(subject) = uninstaller_subject(&program.name) {
            names.push(SearchName {
                text: subject,
                weight: 0.0,
                worst_match: MatchClass::Substring,
            });
        }
        names.push(SearchName {
            text: &program.name,
            weight: 0.0,
            worst_match: MatchClass::Tolerant,
        });
        return names;
    }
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
