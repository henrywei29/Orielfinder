//! Read-only Git CLI integration. Every service method is worker-only; UI callers
//! retain immutable Status/Bar snapshots. No discovery occurs in the constructor.
use oriel_core::{
    catalogue::{format_pattern, t, Key},
    language::Lang,
};
mod process;
use oriel_core::location::VirtualLocation;
pub use process::{Control, Event};
use std::{
    collections::{HashMap, VecDeque},
    io,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex, OnceLock},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const TTL: Duration = Duration::from_secs(30);
const INDEX_LIMIT: u64 = 5 * 1024 * 1024;
/// Exceeding a limit fails the entire request; never publish truncated states.
pub const OUTPUT_LIMIT: usize = 64 * 1024 * 1024;
const RECORD_LIMIT: usize = 1024 * 1024;
#[derive(Default)]
struct Discovery {
    executable: OnceLock<Option<PathBuf>>,
    // None until probed, then cache both success and failure across settings workers.
    version: Mutex<Option<Option<String>>>,
}
static DISCOVERY: LazyLock<Discovery> = LazyLock::new(Discovery::default);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum State {
    #[default]
    Clean,
    Ignored,
    Untracked,
    Renamed,
    Deleted,
    Added,
    Modified,
    Conflicted,
}
impl State {
    pub fn from_xy([x, y]: [u8; 2]) -> Self {
        if x == b'U' || y == b'U' || [x, y] == *b"AA" || [x, y] == *b"DD" {
            Self::Conflicted
        } else if y == b'M' {
            Self::Modified
        } else if y == b'D' {
            Self::Deleted
        } else {
            match x {
                b'M' => Self::Modified,
                b'A' => Self::Added,
                b'D' => Self::Deleted,
                b'R' => Self::Renamed,
                b'?' if y == b'?' => Self::Untracked,
                b'!' if y == b'!' => Self::Ignored,
                _ => Self::Clean,
            }
        }
    }
    pub fn aggregate(self, other: Self) -> Self {
        self.max(other)
    }
    pub fn glyph(self) -> &'static str {
        match self {
            Self::Modified => "M",
            Self::Added => "A",
            Self::Deleted => "D",
            Self::Renamed => "R",
            Self::Untracked => "?",
            Self::Conflicted => "!",
            _ => "",
        }
    }
    pub fn color(self) -> u32 {
        match self {
            Self::Modified => 0xE2A52E,
            Self::Added => 0x73C991,
            Self::Deleted => 0xF44747,
            Self::Renamed => 0xC586C0,
            Self::Untracked => 0x6A99DC,
            Self::Conflicted => 0xFF0000,
            _ => 0x62626A,
        }
    }
}
#[derive(Clone, Debug)]
pub struct Change {
    pub path: String,
    pub state: State,
}
impl Change {
    pub fn new(path: &str, state: State) -> Self {
        Self {
            path: path.into(),
            state,
        }
    }
}

#[derive(Default)]
struct Parser {
    record: Vec<u8>,
    source: bool,
    changes: Vec<Change>,
}
impl Parser {
    fn push(&mut self, bytes: &[u8]) -> io::Result<()> {
        for &b in bytes {
            if b != 0 {
                if self.record.len() >= RECORD_LIMIT {
                    return Err(io::Error::other("Git record exceeds 1 MiB"));
                }
                self.record.push(b);
                continue;
            }
            if self.source {
                self.source = false;
            } else {
                if self.record.len() < 4 || self.record[2] != b' ' {
                    return Err(io::Error::other("invalid Git porcelain record"));
                }
                let [x, y] = [self.record[0], self.record[1]];
                let path = std::str::from_utf8(&self.record[3..]).map_err(io::Error::other)?;
                if path.is_empty() {
                    return Err(io::Error::other("empty Git path"));
                }
                self.changes.push(Change::new(path, State::from_xy([x, y])));
                self.source = matches!(x, b'R' | b'C') || matches!(y, b'R' | b'C');
            }
            self.record.clear();
        }
        Ok(())
    }
    fn finish(self) -> io::Result<Vec<Change>> {
        if !self.record.is_empty() || self.source {
            Err(io::Error::other("incomplete Git porcelain stream"))
        } else {
            Ok(self.changes)
        }
    }
}
pub fn key(path: &Path) -> String {
    path.to_string_lossy()
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_lowercase()
}
fn git_path(base: &Path, text: &str) -> PathBuf {
    let joined = base.join(text.replace('/', "\\"));
    if !joined.is_absolute() {
        return joined;
    }
    let mut path = PathBuf::new();
    for component in joined.components() {
        if component == std::path::Component::ParentDir {
            path.pop();
        } else {
            path.push(component);
        }
    }
    path
}
fn relative_key(path: &str) -> String {
    path.replace('\\', "/").trim_matches('/').to_lowercase()
}
fn within(path: &str, parent: &str) -> bool {
    parent.is_empty()
        || path == parent
        || path
            .strip_prefix(parent)
            .is_some_and(|s| s.starts_with('/'))
}
fn relative(path: &Path, repo: &Path) -> Option<String> {
    if !within(&key(path), &key(repo)) {
        return None;
    }
    let mut components = path.components();
    for _ in repo.components() {
        components.next()?;
    }
    Some(components.as_path().to_string_lossy().replace('\\', "/"))
}

#[derive(Debug)]
pub struct Status {
    pub repo: PathBuf,
    pub changes: Vec<Change>,
    pub created: Instant,
    pub badges: bool,
    states: HashMap<String, State>,
    folders: HashMap<String, State>,
}
impl Status {
    pub fn new(repo: PathBuf, changes: Vec<Change>, badges: bool) -> Self {
        let mut states = HashMap::new();
        let mut folders = HashMap::<String, State>::new();
        for change in &changes {
            let path = relative_key(&change.path);
            states.insert(path.clone(), change.state);
            if change.path.ends_with('/') {
                folders
                    .entry(path.clone())
                    .and_modify(|s| *s = s.aggregate(change.state))
                    .or_insert(change.state);
            }
            let mut parent = path.as_str();
            while let Some((next, _)) = parent.rsplit_once('/') {
                folders
                    .entry(next.into())
                    .and_modify(|s| *s = s.aggregate(change.state))
                    .or_insert(change.state);
                parent = next;
            }
        }
        Self {
            repo,
            changes,
            created: Instant::now(),
            badges,
            states,
            folders,
        }
    }
    pub fn state(&self, relative: &str, directory: bool) -> State {
        let key = relative_key(relative);
        let exact = self.states.get(&key).copied().unwrap_or_default();
        if directory {
            exact.aggregate(self.folders.get(&key).copied().unwrap_or_default())
        } else {
            exact
        }
    }
    /// Every changed entry contributes to all its ancestor folders in new().
    pub fn has_changes_under(&self, folder: &Path) -> bool {
        if self.changes.is_empty() {
            return false;
        }
        let path = key(folder);
        let repo = key(&self.repo);
        path == repo
            || path
                .strip_prefix(&repo)
                .and_then(|p| p.strip_prefix('/'))
                .is_some_and(|relative| self.folders.contains_key(relative))
    }
    pub fn state_at(&self, path: &Path, directory: bool) -> State {
        let path = key(path);
        let repo = key(&self.repo);
        path.strip_prefix(&repo)
            .filter(|s| s.starts_with('/'))
            .map_or(State::Clean, |p| self.state(p, directory))
    }
    pub fn counts(&self, folder: &str) -> Counts {
        let folder = relative_key(folder);
        let mut result = Counts::default();
        for change in &self.changes {
            if within(&relative_key(&change.path), &folder) {
                result.add(change.state);
            }
        }
        result
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub modified: usize,
    pub added: usize,
    pub deleted: usize,
    pub untracked: usize,
}
impl Counts {
    fn add(&mut self, state: State) {
        match state {
            State::Modified | State::Renamed | State::Conflicted => self.modified += 1,
            State::Added => self.added += 1,
            State::Deleted => self.deleted += 1,
            State::Untracked => self.untracked += 1,
            _ => {}
        }
    }
    pub fn total(self) -> usize {
        self.modified + self.added + self.deleted + self.untracked
    }
    fn text(self, detailed: bool, lang: Lang) -> String {
        if self.total() == 0 {
            return { t(lang, Key::Ui_mod_text_1) }.into();
        }
        if !detailed {
            return localized(lang, Key::Ui_mod_text_2, &[&(self.total())]);
        }
        [
            (self.modified, { t(lang, Key::Git_Modified) }),
            (self.added, { t(lang, Key::Ui_mod_text_3) }),
            (self.untracked, { t(lang, Key::GitStatus_Untracked) }),
            (self.deleted, { t(lang, Key::Git_Deleted) }),
        ]
        .into_iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, s)| format!("{n} {s}"))
        .collect::<Vec<_>>()
        .join(" · ")
    }
}
#[derive(Clone, Debug)]
pub struct Commit {
    pub hash: String,
    /// Raw Git %ct. Cached snapshots are shared across UI languages.
    pub when: String,
    pub subject: String,
}
#[derive(Clone, Debug)]
pub struct Bar {
    pub repo: PathBuf,
    pub relative: String,
    pub branch: String,
    pub status: Arc<Status>,
    pub commits: Vec<Commit>,
    pub folder_commits: Vec<Commit>,
    pub created: Instant,
}
impl Bar {
    pub fn folder_counts(&self) -> Counts {
        self.status.counts(&self.relative)
    }
    pub fn text(&self, width: f32, lang: Lang) -> String {
        if width < 350. {
            self.branch.clone()
        } else {
            format!(
                "{} · {}",
                self.branch,
                self.folder_counts().text(width >= 500., lang)
            )
        }
    }
    pub fn flyout(&self, lang: Lang) -> Vec<String> {
        let folder = if self.relative.is_empty() {
            self.repo.as_path()
        } else {
            Path::new(&self.relative)
        };
        let name = folder
            .file_name()
            .unwrap_or(folder.as_os_str())
            .to_string_lossy();
        let mut lines = vec![format!(
            "{}: {}",
            name,
            self.folder_counts().text(true, lang)
        )];
        let total = self.status.counts("");
        if total != self.folder_counts() {
            lines.push(format!(
                "{}: {}",
                { t(lang, Key::Ui_mod_flyout_1) },
                total.text(true, lang)
            ));
        }
        let now = unix_now();
        let mut commits = Vec::new();
        for commit in self.folder_commits.iter().chain(&self.commits) {
            if !commits.contains(&commit.hash) && commits.len() < 5 {
                let Ok(timestamp) = commit.when.parse() else {
                    continue;
                };
                lines.push(format!(
                    "{}  {}\n  {}",
                    commit.hash,
                    relative_time(lang, timestamp, now),
                    commit.subject
                ));
                commits.push(commit.hash.clone());
            }
        }
        let changed: Vec<_> = self
            .status
            .changes
            .iter()
            .filter(|c| !matches!(c.state, State::Ignored | State::Clean))
            .collect();
        for change in changed.iter().take(20) {
            lines.push(format!("{}  {}", change.state.glyph(), change.path));
        }
        if changed.len() > 20 {
            lines.push(localized(
                lang,
                Key::Ui_mod_flyout_2,
                &[&(changed.len() - 20)],
            ));
        }
        lines
    }
}
#[derive(Clone, Debug)]
pub struct LastCommit {
    /// Raw Git %ct, as in Commit.
    pub when: String,
    pub subject: String,
    pub author: String,
}

impl LastCommit {
    pub fn text(&self, lang: Lang) -> String {
        let Ok(timestamp) = self.when.parse() else {
            return String::new();
        };
        let when = relative_time(lang, timestamp, unix_now());
        format!("{when} · {} · {}", self.subject, self.author)
    }
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn relative_time(lang: Lang, timestamp: u64, now: u64) -> String {
    const HOUR: u64 = 3600;
    const DAY: u64 = 24 * HOUR;
    let age = now.saturating_sub(timestamp);
    if age < 60 {
        return t(lang, Key::GitJustNow).into();
    }
    let (count, one, few, other) = if age < HOUR {
        (
            age / 60,
            Key::GitMinuteOne,
            Key::GitMinuteFew,
            Key::GitMinuteOther,
        )
    } else if age < DAY {
        (
            age / HOUR,
            Key::GitHourOne,
            Key::GitHourFew,
            Key::GitHourOther,
        )
    } else if age < 30 * DAY {
        (
            age / DAY,
            Key::GitDayOne,
            Key::GitDayOther,
            Key::GitDayOther,
        )
    } else if age < 365 * DAY {
        (
            age / (30 * DAY),
            Key::GitMonthOne,
            Key::GitMonthFew,
            Key::GitMonthOther,
        )
    } else {
        (
            age / (365 * DAY),
            Key::GitYearOne,
            Key::GitYearFew,
            Key::GitYearOther,
        )
    };
    let key = if count == 1 {
        one
    } else if lang == Lang::Pl && matches!(count % 10, 2..=4) && !matches!(count % 100, 12..=14) {
        few
    } else {
        other
    };
    localized(lang, key, &[&count])
}

struct Cache<T> {
    items: VecDeque<(String, Instant, T)>,
    capacity: usize,
}
impl<T: Clone> Cache<T> {
    fn new(capacity: usize) -> Self {
        Self {
            items: VecDeque::new(),
            capacity,
        }
    }
    fn get_at(&mut self, key: &str, now: Instant) -> Option<T> {
        let i = self.items.iter().position(|e| e.0 == key)?;
        let item = self.items.remove(i)?;
        if now.saturating_duration_since(item.1) >= TTL {
            return None;
        }
        let result = item.2.clone();
        self.items.push_back(item);
        Some(result)
    }
    fn get(&mut self, key: &str) -> Option<T> {
        self.get_at(key, Instant::now())
    }
    fn put_at(&mut self, key: String, value: T, now: Instant) {
        self.items.retain(|e| e.0 != key);
        self.items.push_back((key, now, value));
        while self.items.len() > self.capacity {
            self.items.pop_front();
        }
    }
    fn put(&mut self, key: String, value: T) {
        self.put_at(key, value, Instant::now());
    }
}
#[derive(Clone, Debug)]
struct Repo {
    root: PathBuf,
    git_dir: PathBuf,
    common_dir: PathBuf,
}
#[derive(Clone, Debug)]
struct Failure {
    kind: io::ErrorKind,
    message: String,
}
impl Failure {
    fn capture(error: io::Error) -> Self {
        Self {
            kind: error.kind(),
            message: error.to_string(),
        }
    }
    fn error(self) -> io::Error {
        io::Error::new(self.kind, self.message)
    }
}
pub struct Service {
    control: Arc<Control>,
    discovery: &'static Discovery,
    #[cfg(test)]
    fake_git: Option<fn(&[std::ffi::OsString]) -> &'static str>,
    observer: Arc<dyn Fn(Event) + Send + Sync>,
    discovered: bool,
    pub executable: Option<PathBuf>,
    pub version: Option<String>,
    drives: HashMap<u8, bool>,
    repos: Cache<Option<Repo>>,
    status: Cache<Result<Arc<Status>, Failure>>,
    bars: Cache<Result<Option<Arc<Bar>>, Failure>>,
    commits: Cache<Result<Option<LastCommit>, Failure>>,
    watchers: HashMap<String, crate::Watcher>,
}
impl Service {
    /// Advanced settings needs a verified version. Repository commands only need the path.
    pub fn discover(&mut self) -> io::Result<bool> {
        self.detect();
        let Some(path) = &self.executable else {
            return Ok(false);
        };
        let mut version = self
            .discovery
            .version
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if version.is_none() {
            *version = Some(match self.run(path, &["--version".into()], |_| Ok(())) {
                Ok(text) => Some(text.trim().into()),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => return Err(e),
                Err(_) => None,
            });
        }
        self.version = version.clone().flatten();
        Ok(self.version.is_some())
    }
    pub fn new(control: Arc<Control>, observer: impl Fn(Event) + Send + Sync + 'static) -> Self {
        Self {
            control,
            discovery: &DISCOVERY,
            #[cfg(test)]
            fake_git: None,
            observer: Arc::new(observer),
            discovered: false,
            executable: None,
            version: None,
            drives: HashMap::new(),
            repos: Cache::new(256),
            status: Cache::new(64),
            bars: Cache::new(128),
            commits: Cache::new(256),
            watchers: HashMap::new(),
        }
    }
    fn local(&mut self, path: &Path) -> bool {
        if VirtualLocation::from_path(path).is_some() {
            return false;
        }
        let normalized = path.to_string_lossy().replace('/', "\\");
        if !crate::is_local_drive_path(Path::new(&normalized)) {
            return false;
        }
        let letter = normalized.as_bytes()[0].to_ascii_uppercase();
        *self.drives.entry(letter).or_insert_with(|| {
            let root = [letter as u16, b':' as u16, b'\\' as u16, 0];
            // SAFETY: stack-owned NUL-terminated drive root; query only, on this worker.
            unsafe {
                windows::Win32::Storage::FileSystem::GetDriveTypeW(windows::core::PCWSTR(
                    root.as_ptr(),
                )) == 3
            }
        })
    }
    fn detect(&mut self) -> bool {
        if self.discovered {
            return self.executable.is_some();
        }
        let started = Instant::now();
        let discovery = self.discovery;
        let find_executable = || {
            #[cfg(test)]
            if self.fake_git.is_some() {
                return Some("git.exe".into());
            }
            let mut candidates: Vec<PathBuf> = std::env::var_os("PATH")
                .map(|p| {
                    std::env::split_paths(&p)
                        .map(|p| p.join("git.exe"))
                        .collect()
                })
                .unwrap_or_default();
            for (var, suffix) in [
                ("ProgramFiles", r"Git\cmd\git.exe"),
                ("ProgramFiles(x86)", r"Git\cmd\git.exe"),
                ("LOCALAPPDATA", r"Programs\Git\cmd\git.exe"),
            ] {
                if let Some(root) = std::env::var_os(var) {
                    candidates.push(PathBuf::from(root).join(suffix));
                }
            }
            candidates
                .into_iter()
                .find(|path| self.local(path) && path.is_file())
        };
        self.executable = discovery.executable.get_or_init(find_executable).clone();
        // Diagnostics can use a cached version, but must never wait for a probe.
        if let Ok(version) = discovery.version.try_lock() {
            self.version = version.clone().flatten();
        }
        self.discovered = true;
        (self.observer)(Event::Discovery {
            path: self.executable.clone(),
            version: self.version.clone(),
            ms: started.elapsed().as_secs_f64() * 1000.,
        });
        self.executable.is_some()
    }
    fn repo(&mut self, folder: &Path) -> io::Result<Option<Repo>> {
        if !self.local(folder) || !self.detect() {
            return Ok(None);
        }
        // The public service also accepts a selected file. Classification above
        // precedes this worker-only metadata lookup.
        let folder = if std::fs::metadata(folder).is_ok_and(|m| m.is_file()) {
            let Some(parent) = folder.parent() else {
                return Ok(None);
            };
            parent
        } else {
            folder
        };
        let cache_key = key(folder);
        if let Some(repo) = self.repos.get(&cache_key) {
            return Ok(repo);
        }
        let mut current = folder;
        let mut found = None;
        for _ in 0..15 {
            let marker = current.join(".git");
            if !self.local(&marker) {
                break;
            }
            if let Ok(metadata) = std::fs::metadata(&marker) {
                let git_dir = if metadata.is_dir() {
                    Some(marker)
                } else if metadata.len() <= 16 * 1024 {
                    std::fs::read_to_string(&marker).ok().and_then(|s| {
                        s.trim_end_matches(['\r', '\n'])
                            .strip_prefix("gitdir: ")
                            .filter(|s| !s.is_empty())
                            .map(|s| git_path(current, s))
                    })
                } else {
                    None
                };
                if let Some((git_dir, common_dir)) =
                    git_dir.and_then(|p| self.git_directory(&p).map(|common| (p, common)))
                {
                    found = Some(Repo {
                        root: current.into(),
                        git_dir,
                        common_dir,
                    });
                    break;
                }
            }
            let Some(parent) = current.parent() else {
                break;
            };
            current = parent;
        }
        self.repos.put(cache_key, found.clone());
        Ok(found)
    }
    fn small_text(&mut self, path: &Path) -> Option<String> {
        if !self.local(path) {
            return None;
        }
        let metadata = std::fs::metadata(path).ok()?;
        if !metadata.is_file() || metadata.len() > 16 * 1024 {
            return None;
        }
        std::fs::read_to_string(path).ok()
    }
    /// Git setup.c validates HEAD in the worktree gitdir and objects/refs in
    /// its common directory. An empty/broken marker does not stop discovery.
    fn git_directory(&mut self, git_dir: &Path) -> Option<PathBuf> {
        if !self.local(git_dir) {
            return None;
        }
        let head = git_dir.join("HEAD");
        if !self.local(&head) {
            return None;
        }
        let valid_head = if let Ok(target) = std::fs::read_link(&head) {
            target
                .to_string_lossy()
                .replace('\\', "/")
                .starts_with("refs/")
        } else {
            let text = self.small_text(&head)?;
            text.strip_prefix("ref:")
                .is_some_and(|s| s.trim_start().starts_with("refs/"))
                || [40, 64].into_iter().any(|n| {
                    text.as_bytes()
                        .get(..n)
                        .is_some_and(|s| s.iter().all(u8::is_ascii_hexdigit))
                })
        };
        if !valid_head {
            return None;
        }
        let common_path = git_dir.join("commondir");
        if !self.local(&common_path) {
            return None;
        }
        let common = match std::fs::metadata(&common_path) {
            Ok(_) => {
                let text = self.small_text(&common_path)?;
                let text = text.trim_end_matches(['\r', '\n']);
                if text.is_empty() {
                    return None;
                }
                git_path(git_dir, text)
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => git_dir.to_path_buf(),
            Err(_) => return None,
        };
        for name in ["objects", "refs"] {
            let path = common.join(name);
            if !self.local(&path) || !std::fs::metadata(&path).is_ok_and(|m| m.is_dir()) {
                return None;
            }
        }
        Some(common)
    }
    fn command(
        &self,
        repo: &Path,
        args: &[&str],
        sink: impl FnMut(&[u8]) -> io::Result<()>,
    ) -> io::Result<String> {
        let Some(exe) = &self.executable else {
            return Err(io::Error::other("Git unavailable"));
        };
        let mut command: Vec<std::ffi::OsString> = [
            "--no-optional-locks",
            "--literal-pathspecs",
            "-c",
            "core.quotepath=false",
            "-c",
            "core.fsmonitor=false",
            "-C",
        ]
        .map(Into::into)
        .to_vec();
        command.push(repo.as_os_str().into());
        command.extend(args.iter().map(Into::into));
        self.run(exe, &command, sink)
    }
    fn run(
        &self,
        exe: &Path,
        args: &[std::ffi::OsString],
        sink: impl FnMut(&[u8]) -> io::Result<()>,
    ) -> io::Result<String> {
        #[cfg(test)]
        if let Some(fake) = self.fake_git {
            let output = fake(args);
            let mut sink = sink;
            sink(output.as_bytes())?;
            return Ok(output.into());
        }
        process::run(
            exe,
            args,
            &self.control,
            Duration::from_secs(8),
            &*self.observer,
            sink,
        )
    }
    pub fn status(&mut self, folder: &Path) -> io::Result<Option<Arc<Status>>> {
        let Some(repo) = self.repo(folder)? else {
            return Ok(None);
        };
        let k = key(&repo.root);
        if let Some(status) = self.status.get(&k) {
            return status.map(Some).map_err(Failure::error);
        }
        let result = (|| -> io::Result<Arc<Status>> {
            let started = Instant::now();
            let index = repo.git_dir.join("index");
            if !self.local(&index) {
                return Err(io::Error::other("non-local Git index"));
            }
            let badges = std::fs::metadata(index).map_or(true, |m| m.len() <= INDEX_LIMIT);
            let mut parser = Parser::default();
            // The bar reads its own -sb snapshot when the badge index guard applies.
            if badges {
                self.command(&repo.root, &["status", "--porcelain=v1", "-z"], |bytes| {
                    parser.push(bytes)
                })?;
            }
            let result = Arc::new(Status::new(repo.root.clone(), parser.finish()?, badges));
            (self.observer)(Event::Status {
                repo: repo.root,
                entries: result.changes.len(),
                ms: started.elapsed().as_secs_f64() * 1000.,
            });
            Ok(result)
        })()
        .map_err(Failure::capture);
        self.status.put(k, result.clone());
        result.map(Some).map_err(Failure::error)
    }
    pub fn bar(&mut self, folder: &Path) -> io::Result<Option<Arc<Bar>>> {
        let Some(repo) = self.repo(folder)? else {
            return Ok(None);
        };
        let root = key(&repo.root);
        let relative = relative(folder, &repo.root).unwrap_or_default();
        let k = format!("{root}|{}", relative.to_lowercase());
        if let Some(bar) = self.bars.get(&k) {
            return bar.map_err(Failure::error);
        }
        let result = (|| -> io::Result<Option<Arc<Bar>>> {
            let Some(status) = self.status(folder)? else {
                return Ok(None);
            };
            let text = self.command(&status.repo, &["status", "-sb", "-z"], |_| Ok(()))?;
            let (header, records) = text.split_once('\0').unwrap_or((&text, ""));
            let branch = header
                .strip_prefix("## ")
                .unwrap_or("")
                .split("...")
                .next()
                .unwrap_or("")
                .to_owned();
            let unborn = branch.starts_with("No commits yet on ")
                || branch.starts_with("Initial commit on ");
            let branch = branch
                .strip_prefix("No commits yet on ")
                .or_else(|| branch.strip_prefix("Initial commit on "))
                .unwrap_or(&branch)
                .to_owned();
            if branch.is_empty() {
                return Ok(None);
            }
            let status = if !status.badges {
                let mut parser = Parser::default();
                parser.push(records.as_bytes())?;
                Arc::new(Status::new(status.repo.clone(), parser.finish()?, false))
            } else {
                status
            };
            let log = |args: &[&str]| -> io::Result<Vec<Commit>> {
                let text = self.command(&status.repo, args, |_| Ok(()))?;
                Ok(text
                    .lines()
                    .filter_map(|l| {
                        let mut p = l.splitn(3, '|');
                        let hash = p.next()?;
                        if hash.is_empty() || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
                            return None;
                        }
                        let when = p.next()?;
                        when.parse::<u64>().ok()?;
                        Some(Commit {
                            hash: hash.into(),
                            when: when.into(),
                            subject: p.next()?.into(),
                        })
                    })
                    .collect())
            };
            // An unborn repository legitimately has no log. Other command failures hide the bar.
            let commits = if unborn {
                vec![]
            } else {
                log(&["log", "-5", "--format=%h|%ct|%s"])?
            };
            let folder_commits = if relative.is_empty() || unborn {
                vec![]
            } else {
                log(&["log", "-5", "--format=%h|%ct|%s", "--", &relative])?
            };
            let bar = Arc::new(Bar {
                repo: status.repo.clone(),
                relative,
                branch,
                status,
                commits,
                folder_commits,
                created: Instant::now(),
            });
            (self.observer)(Event::Bar {
                repo: bar.repo.clone(),
                folder: folder.into(),
            });
            Ok(Some(bar))
        })()
        .map_err(Failure::capture);
        self.bars.put(k, result.clone());
        result.map_err(Failure::error)
    }
    pub fn last_commit(&mut self, path: &Path) -> io::Result<Option<LastCommit>> {
        if !self.local(path) {
            return Ok(None);
        }
        let k = key(path);
        if let Some(commit) = self.commits.get(&k) {
            return commit.map_err(Failure::error);
        }
        let result = (|| -> io::Result<Option<LastCommit>> {
            let Some(parent) = path.parent() else {
                return Ok(None);
            };
            let Some(repo) = self.repo(parent)? else {
                return Ok(None);
            };
            let relative = relative(path, &repo.root).unwrap_or_default();
            let text = self.command(
                &repo.root,
                &["log", "-1", "--format=%ct%x00%s%x00%an", "--", &relative],
                |_| Ok(()),
            )?;
            // Both the author and the subject can contain literal pipes.
            let line = text.trim_end_matches(['\r', '\n']);
            let Some((when, rest)) = line.split_once('\0') else {
                return Ok(None);
            };
            let Some((subject, author)) = rest.split_once('\0') else {
                return Ok(None);
            };
            if when.parse::<u64>().is_err() || author.contains('\0') || line.contains(['\r', '\n'])
            {
                return Ok(None);
            }
            Ok(Some(LastCommit {
                when: when.into(),
                subject: subject.into(),
                author: author.into(),
            }))
        })()
        .map_err(Failure::capture);
        self.commits.put(k, result.clone());
        result.map_err(Failure::error)
    }
    pub fn invalidate(&mut self, paths: &[PathBuf]) {
        self.repos.items.clear();
        let affected = |repo: &str| {
            paths.is_empty()
                || paths
                    .iter()
                    .any(|p| within(&key(p), repo) || within(repo, &key(p)))
        };
        self.status.items.retain(|(repo, _, _)| !affected(repo));
        self.bars.items.retain(|(key, _, _)| {
            !affected(key.split_once('|').map_or(key.as_str(), |(repo, _)| repo))
        });
        // File commits share the repo's invalidation lifetime, including external commits.
        self.commits.items.clear();
    }
    /// The UI supplies its visible folders. Retire inactive watchers without a
    /// join; re-entering a repository invalidates cached data collected while it
    /// was unwatched. Status queries for hidden loaded tabs remain cacheable.
    pub fn watch_folders(&mut self, folders: &[PathBuf]) -> io::Result<()> {
        let mut roots = HashMap::new();
        let mut entered = Vec::new();
        for folder in folders {
            let Some(repo) = self.repo(folder)? else {
                continue;
            };
            if !self
                .watchers
                .contains_key(&format!("tree:{}", key(&repo.root)))
            {
                entered.push(repo.root.clone());
            }
            let mut paths = vec![(repo.root.clone(), false)];
            if !within(&key(&repo.git_dir), &key(&repo.root)) {
                paths.push((repo.git_dir.clone(), true));
                if key(&repo.common_dir) != key(&repo.git_dir) {
                    paths.push((repo.common_dir.clone(), true));
                }
            }
            for (root, metadata) in paths {
                let k = format!("{}:{}", if metadata { "meta" } else { "tree" }, key(&root));
                roots.insert(k, (root, metadata, repo.root.clone()));
            }
        }
        if !entered.is_empty() {
            self.invalidate(&entered);
        }
        self.watchers.retain(|k, _| roots.contains_key(k));
        for (k, (root, metadata, repo)) in roots {
            if self.watchers.contains_key(&k) {
                continue;
            }
            let observer = self.observer.clone();
            let stopping = self.control.clone();
            if let Ok(watcher) = crate::Watcher::start_with_scope(
                root.clone(),
                move |event| {
                    let changed = match event {
                        crate::WatchEvent::Changes(changes) => {
                            changes.iter().any(|c| watched_change(&root, c, metadata))
                        }
                        crate::WatchEvent::Reload => true,
                        _ => false,
                    };
                    if changed && !stopping.stopped() {
                        observer(Event::Invalidated { repo: repo.clone() });
                    }
                },
                true,
            ) {
                self.watchers.insert(k, watcher);
            }
        }
        Ok(())
    }
}
/// Directory watchers may report Git's read noise; only metadata that changes
/// status invalidates the cache. Component matching also covers nested repos.
pub fn affects_status(path: &Path) -> bool {
    let k = key(path);
    let components: Vec<_> = k.split('/').collect();
    let Some(i) = components.iter().position(|s| *s == ".git") else {
        return true;
    };
    match components.get(i + 1).copied() {
        None => true,
        Some("index" | "head" | "packed-refs" | "config" | "commondir") => {
            components.len() == i + 2
        }
        Some("refs") => !k.ends_with(".lock"),
        _ => false,
    }
}
fn watched_change(root: &Path, change: &crate::Change, metadata: bool) -> bool {
    let logical = if metadata {
        Path::new(".git").join(&change.name)
    } else {
        change.name.clone()
    };
    if !affects_status(&logical) {
        return false;
    }
    if change.kind == crate::ChangeKind::Modified {
        let path = root.join(&change.name);
        if VirtualLocation::from_path(&path).is_some() || !crate::is_local_drive_path(&path) {
            return false;
        }
        // NTFS can report directory attribute changes while Git scans untracked
        // directories. Descendant file/name events carry the real changes.
        // This metadata lookup runs on the recursive watcher thread, never UI.
        if std::fs::metadata(path).is_ok_and(|m| m.is_dir()) {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests;

fn localized(lang: Lang, key: Key, values: &[&dyn std::fmt::Display]) -> String {
    format_pattern(t(lang, key), values)
}
