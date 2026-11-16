//! Batch rename (06 §批量重命名, prd decision 10): the pure preview planner (three
//! modes, per-row states, case-insensitive conflicts within the batch and against
//! unselected items) and the two-phase executor through temporary names in the
//! same folder (chains, swaps and case-only renames work; nothing is overwritten).
use crate::{
    jobs::OpError,
    name::{self, NameError},
    rename::{move_item, RenameError, RenameRecord},
};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

pub const DEFAULT_PATTERN: &str = "{name}_{n}";
pub const START_MAX: u64 = 9_999_999_999;
pub const STEP_MAX: u64 = 999_999;
pub const DIGITS_MIN: usize = 1;
pub const DIGITS_MAX: usize = 10;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Works on the full name including the extension. Empty `find` = unchanged.
    FindReplace {
        find: String,
        replace: String,
        case_sensitive: bool,
        regex: bool,
    },
    /// Files: prefix + stem + suffix + ext; folders: prefix + name + suffix.
    PrefixSuffix { prefix: String, suffix: String },
    /// `{name}` stem, `{n}` padded number, `{ext}` extension without the dot; files
    /// with an extension whose pattern has no `{ext}` keep their extension.
    Numbering {
        pattern: String,
        start: u64,
        step: u64,
        digits: usize,
    },
}
impl Mode {
    pub fn numbering_default() -> Self {
        Self::Numbering {
            pattern: DEFAULT_PATTERN.into(),
            start: 1,
            step: 1,
            digits: 2,
        }
    }
}

/// One selected item, in the selection order of the view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub name: String,
    pub is_dir: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    Unchanged,
    Ok,
    /// The M3.6 validation result (`name::validate`).
    Invalid(NameError),
    /// Two or more new names of the batch are equal (case-insensitive).
    Duplicate,
    /// An unselected item of the folder already has this name (case-insensitive).
    Exists,
}
impl State {
    pub fn is_error(&self) -> bool {
        matches!(self, Self::Invalid(_) | Self::Duplicate | Self::Exists)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub old: String,
    /// The validated new name (trimmed); the raw text for invalid names.
    pub new: String,
    pub state: State,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Preview {
    pub rows: Vec<Row>,
    /// Regex mode with a syntax error: every name stays unchanged.
    pub invalid_pattern: bool,
    pub changed: usize,
    pub errors: usize,
}
impl Preview {
    /// Rename is allowed only with at least one change and no error.
    pub fn can_rename(&self) -> bool {
        !self.invalid_pattern && self.changed > 0 && self.errors == 0
    }
    /// `(index, new name)` of every changed row, for the job.
    pub fn changes(&self) -> Vec<(usize, String)> {
        self.rows
            .iter()
            .enumerate()
            .filter(|(_, r)| r.state == State::Ok)
            .map(|(i, r)| (i, r.new.clone()))
            .collect()
    }
}

/// Case-insensitive key of a file name: per-character simple upper case (what
/// the file system's upcase table does; multi-character mappings such as ß stay).
pub fn fold_key(name: &str) -> String {
    name.chars().map(fold_char).collect()
}
fn fold_char(c: char) -> char {
    let mut upper = c.to_uppercase();
    match (upper.next(), upper.next()) {
        (Some(u), None) => u,
        _ => c,
    }
}

/// `(stem, extension without the dot)`. Folders and names without a dot, with
/// only a leading dot (`.gitignore`) or a trailing dot have no extension.
pub fn split(name: &str, is_dir: bool) -> (&str, Option<&str>) {
    if is_dir {
        return (name, None);
    }
    match name.rfind('.') {
        Some(p) if p > 0 && p + 1 < name.len() => (&name[..p], Some(&name[p + 1..])),
        _ => (name, None),
    }
}

/// Non-regex replace: every occurrence left to right, continuing after the
/// inserted text; case-insensitive compares per character (ordinal ignore case).
pub fn replace_plain(name: &str, find: &str, replace: &str, case_sensitive: bool) -> String {
    if find.is_empty() {
        return name.to_owned();
    }
    if case_sensitive {
        return name.replace(find, replace);
    }
    let hay: Vec<char> = name.chars().collect();
    let needle: Vec<char> = find.chars().map(fold_char).collect();
    let mut out = String::with_capacity(name.len());
    let mut i = 0;
    while i < hay.len() {
        let hit = i + needle.len() <= hay.len()
            && hay[i..i + needle.len()]
                .iter()
                .zip(&needle)
                .all(|(h, n)| fold_char(*h) == *n);
        if hit {
            out.push_str(replace);
            i += needle.len();
        } else {
            out.push(hay[i]);
            i += 1;
        }
    }
    out
}

/// Numbering pattern, one pass (a `{n}` inside the original name is not replaced).
pub fn numbered(pattern: &str, source: &Source, number: u64, digits: usize) -> String {
    let (stem, ext) = split(&source.name, source.is_dir);
    let n = format!(
        "{number:0width$}",
        width = digits.clamp(DIGITS_MIN, DIGITS_MAX)
    );
    let mut out = String::new();
    let mut rest = pattern;
    let mut used_ext = false;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let tail = &rest[open..];
        if let Some(after) = tail.strip_prefix("{name}") {
            out.push_str(stem);
            rest = after;
        } else if let Some(after) = tail.strip_prefix("{n}") {
            out.push_str(&n);
            rest = after;
        } else if let Some(after) = tail.strip_prefix("{ext}") {
            out.push_str(ext.unwrap_or(""));
            used_ext = true;
            rest = after;
        } else {
            out.push('{');
            rest = &tail[1..];
        }
    }
    out.push_str(rest);
    if let (Some(ext), false) = (ext, used_ext) {
        out.push('.');
        out.push_str(ext);
    }
    out
}

/// Number of item `index` (0-based): start + index × step, saturating.
pub fn number(start: u64, step: u64, index: usize) -> u64 {
    start.saturating_add(step.saturating_mul(index as u64))
}

enum Compiled {
    None,
    Regex(regex_lite::Regex),
    Invalid,
}
fn compile(mode: &Mode) -> Compiled {
    match mode {
        Mode::FindReplace {
            find,
            case_sensitive,
            regex: true,
            ..
        } if !find.is_empty() => regex_lite::RegexBuilder::new(find)
            .case_insensitive(!case_sensitive)
            .build()
            .map_or(Compiled::Invalid, Compiled::Regex),
        _ => Compiled::None,
    }
}
fn raw_name(source: &Source, index: usize, mode: &Mode, re: &Compiled) -> String {
    match mode {
        Mode::FindReplace {
            find,
            replace,
            case_sensitive,
            ..
        } => match re {
            Compiled::Regex(re) => re.replace_all(&source.name, replace.as_str()).into_owned(),
            Compiled::Invalid => source.name.clone(),
            Compiled::None => replace_plain(&source.name, find, replace, *case_sensitive),
        },
        Mode::PrefixSuffix { prefix, suffix } => match split(&source.name, source.is_dir) {
            (stem, Some(ext)) => format!("{prefix}{stem}{suffix}.{ext}"),
            (name, None) => format!("{prefix}{name}{suffix}"),
        },
        Mode::Numbering {
            pattern,
            start,
            step,
            digits,
        } => numbered(pattern, source, number(*start, *step, index), *digits),
    }
}

/// Live preview. `unselected` holds `fold_key`s of the folder's items that are
/// not part of the batch (an empty set while they are still being read).
pub fn preview(sources: &[Source], mode: &Mode, unselected: &HashSet<String>) -> Preview {
    let re = compile(mode);
    let invalid_pattern = matches!(re, Compiled::Invalid);
    let mut rows: Vec<Row> = sources
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let raw = raw_name(s, i, mode, &re);
            if raw == s.name {
                return Row {
                    old: s.name.clone(),
                    new: raw,
                    state: State::Unchanged,
                };
            }
            match name::validate(&raw) {
                Err(e) => Row {
                    old: s.name.clone(),
                    new: raw,
                    state: State::Invalid(e),
                },
                Ok(valid) if valid == s.name => Row {
                    old: s.name.clone(),
                    new: valid,
                    state: State::Unchanged,
                },
                Ok(valid) => Row {
                    old: s.name.clone(),
                    new: valid,
                    state: State::Ok,
                },
            }
        })
        .collect();
    // Duplicates within the batch: unchanged items count too (spec).
    let mut counts: HashMap<String, usize> = HashMap::new();
    for r in rows
        .iter()
        .filter(|r| !matches!(r.state, State::Invalid(_)))
    {
        *counts.entry(fold_key(&r.new)).or_default() += 1;
    }
    for r in &mut rows {
        if matches!(r.state, State::Invalid(_)) {
            continue;
        }
        let key = fold_key(&r.new);
        if counts.get(&key).copied().unwrap_or(0) > 1 {
            r.state = State::Duplicate;
        } else if r.state == State::Ok && unselected.contains(&key) {
            r.state = State::Exists;
        }
    }
    let changed = rows.iter().filter(|r| r.state != State::Unchanged).count();
    let errors = rows.iter().filter(|r| r.state.is_error()).count();
    Preview {
        rows,
        invalid_pattern,
        changed,
        errors,
    }
}

// ---------------------------------------------------------------------------
// Two-phase executor (worker only).

/// Result of a two-phase run: the records that ended renamed (in input order),
/// the failures, and whether a cancel stopped it before any final rename.
#[derive(Debug, Default)]
pub struct RunResult {
    pub done: Vec<RenameRecord>,
    /// Input index of each `done` record.
    pub done_index: Vec<usize>,
    pub errors: Vec<OpError>,
    pub cancelled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Slot {
    /// Not part of the run (missing source, phase-1 failure) or back home.
    Home,
    Temp,
    Final,
    /// Wants to go back to its original name.
    Failed,
}

struct Item {
    from: PathBuf,
    to: PathBuf,
    temp: Option<PathBuf>,
    is_dir: bool,
    slot: Slot,
}

fn error_of(e: &RenameError, path: &Path, undo: bool) -> OpError {
    let e = match (undo, e) {
        (true, RenameError::SourceMissing) => RenameError::UndoItemMissing,
        (true, RenameError::NameTaken) => RenameError::UndoNameTaken,
        (_, other) => other.clone(),
    };
    OpError::new(e.code().unwrap_or(1), path, format!("{e:?}"))
}

/// Moves `from` to a fresh temporary name in its folder (`~oriel-batch-…`).
fn to_temp(
    from: &Path,
    mv: &mut dyn FnMut(&Path, &Path) -> Result<(), RenameError>,
) -> Result<PathBuf, RenameError> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let parent = from.parent().ok_or(RenameError::Other(87))?;
    for _ in 0..1000 {
        let temp = parent.join(format!(
            "~oriel-batch-{}-{}.tmp",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        match mv(from, &temp) {
            Err(RenameError::NameTaken) => continue,
            Err(e) => return Err(e),
            Ok(()) => return Ok(temp),
        }
    }
    Err(RenameError::NameTaken)
}

/// Two-phase rename of `pairs` (`from` → `to`, both full paths in one folder):
/// every item first to a unique temporary name, then to its final name, never
/// replacing an existing item. A failing item goes back to its original name;
/// when that name was taken by another item of the batch (a chain), that item is
/// rolled back too. `undo` maps missing / taken errors to the undo variants.
/// `cancel` is checked in phase 1 only (a cancel puts every item back).
/// `step(done, total, current)` reports progress.
pub fn run(
    pairs: &[(PathBuf, PathBuf)],
    undo: bool,
    cancel: &dyn Fn() -> bool,
    step: &mut dyn FnMut(usize, usize, &Path),
) -> RunResult {
    run_with(pairs, undo, cancel, step, &mut |a, b| move_item(a, b))
}

pub(crate) fn run_with(
    pairs: &[(PathBuf, PathBuf)],
    undo: bool,
    cancel: &dyn Fn() -> bool,
    step: &mut dyn FnMut(usize, usize, &Path),
    mv: &mut dyn FnMut(&Path, &Path) -> Result<(), RenameError>,
) -> RunResult {
    let mut out = RunResult::default();
    let mut items: Vec<Item> = Vec::with_capacity(pairs.len());
    for (from, to) in pairs {
        let mut item = Item {
            from: from.clone(),
            to: to.clone(),
            temp: None,
            is_dir: false,
            slot: Slot::Home,
        };
        if from != to {
            match std::fs::symlink_metadata(from) {
                Ok(m) => {
                    item.is_dir = m.is_dir();
                    item.slot = Slot::Temp; // candidate for phase 1
                }
                Err(e) => out.errors.push(error_of(
                    &match e.raw_os_error() {
                        Some(2 | 3) | None => RenameError::SourceMissing,
                        Some(code) => RenameError::Other(code as u32),
                    },
                    from,
                    undo,
                )),
            }
        }
        items.push(item);
    }
    let total = 2 * items.iter().filter(|i| i.slot == Slot::Temp).count();
    let mut steps = 0;
    // Phase 1: everything to temporary names.
    for item in items.iter_mut().filter(|i| i.slot == Slot::Temp) {
        if out.cancelled || cancel() {
            out.cancelled = true;
            item.slot = Slot::Home;
            continue;
        }
        step(steps, total, &item.from);
        steps += 1;
        match to_temp(&item.from, mv) {
            Ok(temp) => item.temp = Some(temp),
            Err(e) => {
                out.errors.push(error_of(&e, &item.from, undo));
                item.slot = Slot::Home;
            }
        }
    }
    if out.cancelled {
        for item in items.iter_mut().filter(|i| i.slot == Slot::Temp) {
            item.slot = Slot::Failed;
        }
    } else {
        // Phase 2: temporary → final, never replacing.
        for item in items.iter_mut().filter(|i| i.slot == Slot::Temp) {
            step(steps, total, &item.to);
            steps += 1;
            let Some(temp) = &item.temp else {
                continue;
            };
            match mv(temp, &item.to) {
                Ok(()) => item.slot = Slot::Final,
                Err(e) => {
                    out.errors.push(error_of(&e, &item.from, undo));
                    item.slot = Slot::Failed;
                }
            }
        }
    }
    roll_back(&mut items, &mut out, undo, mv);
    for (index, item) in items.into_iter().enumerate() {
        if item.slot == Slot::Final {
            out.done.push(RenameRecord {
                old_path: item.from,
                new_path: item.to,
                is_dir: item.is_dir,
            });
            out.done_index.push(index);
        }
    }
    out
}

/// Phase 3: failed items go home; an item of the batch sitting on a failed
/// item's original name (a chain) is demoted (rolled back) first. Each item is
/// demoted at most once, so this ends. Items that cannot go home keep their
/// temporary name and are reported with it (no data is lost).
fn roll_back(
    items: &mut [Item],
    out: &mut RunResult,
    undo: bool,
    mv: &mut dyn FnMut(&Path, &Path) -> Result<(), RenameError>,
) {
    loop {
        let mut progress = false;
        for i in 0..items.len() {
            if items[i].slot != Slot::Failed {
                continue;
            }
            let Some(temp) = items[i].temp.clone() else {
                items[i].slot = Slot::Home;
                continue;
            };
            match mv(&temp, &items[i].from) {
                Ok(()) => {
                    items[i].slot = Slot::Home;
                    items[i].temp = None;
                    progress = true;
                }
                Err(RenameError::NameTaken) => {
                    let key = fold_key(&items[i].from.to_string_lossy());
                    let holder = items.iter().position(|y| {
                        y.slot == Slot::Final && fold_key(&y.to.to_string_lossy()) == key
                    });
                    let Some(y) = holder else {
                        continue;
                    };
                    if let Ok(t) = to_temp(&items[y].to.clone(), mv) {
                        items[y].temp = Some(t);
                        items[y].slot = Slot::Failed;
                        let from = items[y].from.clone();
                        out.errors
                            .push(error_of(&RenameError::NameTaken, &from, undo));
                        progress = true;
                    }
                }
                Err(_) => {}
            }
        }
        if !progress {
            break;
        }
    }
    for item in items.iter_mut().filter(|i| i.slot == Slot::Failed) {
        if let Some(temp) = &item.temp {
            let e = RenameError::RollbackFailed {
                temporary_path: temp.clone(),
                original_error: Box::new(RenameError::Other(1)),
                rollback_error: Box::new(RenameError::NameTaken),
            };
            out.errors.push(OpError::new(183, temp, format!("{e:?}")));
        }
        item.slot = Slot::Home;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn file(name: &str) -> Source {
        Source {
            name: name.into(),
            is_dir: false,
        }
    }
    fn dir(name: &str) -> Source {
        Source {
            name: name.into(),
            is_dir: true,
        }
    }
    fn fr(find: &str, replace: &str, case_sensitive: bool, regex: bool) -> Mode {
        Mode::FindReplace {
            find: find.into(),
            replace: replace.into(),
            case_sensitive,
            regex,
        }
    }
    fn names(p: &Preview) -> Vec<&str> {
        p.rows.iter().map(|r| r.new.as_str()).collect()
    }
    fn none() -> HashSet<String> {
        HashSet::new()
    }

    #[test]
    fn find_replace_plain_table() {
        for (name, find, replace, cs, want) in [
            ("aaa.txt", "a", "b", true, "bbb.txt"),
            ("aaaa", "aa", "a", true, "aa"),
            // Continues after the inserted text: no re-scan of the replacement.
            ("abab", "ab", "abab", true, "abababab"),
            (
                "Report REPORT report.txt",
                "report",
                "R",
                false,
                "R R R.txt",
            ),
            (
                "Report REPORT report.txt",
                "report",
                "R",
                true,
                "Report REPORT R.txt",
            ),
            ("photo.JPG", ".jpg", ".jpeg", false, "photo.jpeg"),
            ("文件一.txt", "一", "二", true, "文件二.txt"),
            ("ÄÖÜ.txt", "äöü", "aou", false, "aou.txt"),
            ("😀a😀", "😀", "x", true, "xax"),
            ("same.txt", "", "x", true, "same.txt"),
        ] {
            assert_eq!(
                replace_plain(name, find, replace, cs),
                want,
                "{name} {find}"
            );
        }
    }
    #[test]
    fn regex_groups_case_and_invalid_pattern() {
        let p = preview(
            &[file("IMG_2024_01.jpg"), file("img_2025_12.JPG")],
            &fr(r"img_(\d+)_(?P<m>\d+)", "${m}-$1", false, true),
            &none(),
        );
        assert_eq!(names(&p), ["01-2024.jpg", "12-2025.JPG"]);
        assert!(p.can_rename());
        let p = preview(
            &[file("IMG_1.jpg"), file("img_2.jpg")],
            &fr("img", "x", true, true),
            &none(),
        );
        assert_eq!(names(&p), ["IMG_1.jpg", "x_2.jpg"], "case-sensitive regex");
        let p = preview(
            &[file("a.txt"), file("b.txt")],
            &fr("(", "x", true, true),
            &none(),
        );
        assert!(p.invalid_pattern);
        assert_eq!(names(&p), ["a.txt", "b.txt"]);
        assert!(p.rows.iter().all(|r| r.state == State::Unchanged));
        assert!(!p.can_rename());
        // Empty find leaves names alone in regex mode too (no insertion everywhere).
        let p = preview(&[file("a.txt")], &fr("", "x", true, true), &none());
        assert_eq!(names(&p), ["a.txt"]);
        assert!(!p.invalid_pattern);
    }
    #[test]
    fn prefix_suffix_files_vs_folders() {
        let p = preview(
            &[
                file("a.txt"),
                file(".gitignore"),
                file("archive.tar.gz"),
                dir("my.folder"),
                file("noext"),
            ],
            &Mode::PrefixSuffix {
                prefix: "pre_".into(),
                suffix: "_s".into(),
            },
            &none(),
        );
        assert_eq!(
            names(&p),
            [
                "pre_a_s.txt",
                "pre_.gitignore_s",
                "pre_archive.tar_s.gz",
                "pre_my.folder_s",
                "pre_noext_s"
            ]
        );
    }
    #[test]
    fn numbering_padding_start_step_and_ext_rules() {
        let sources = [file("b.txt"), file("a.jpg"), dir("d.x"), file("README")];
        let p = preview(&sources, &Mode::numbering_default(), &none());
        assert_eq!(names(&p), ["b_01.txt", "a_02.jpg", "d.x_03", "README_04"]);
        let p = preview(
            &sources,
            &Mode::Numbering {
                pattern: "img{n}.{ext}".into(),
                start: 0,
                step: 5,
                digits: 3,
            },
            &none(),
        );
        // `{ext}` empty for folders / no extension (the dot is literal pattern text).
        assert_eq!(
            names(&p),
            ["img000.txt", "img005.jpg", "img010.", "img015."]
        );
        assert_eq!(p.rows[2].state, State::Invalid(NameError::TrailingDot));
        let p = preview(
            &[file("x.png"), file("y.png")],
            &Mode::Numbering {
                pattern: "photo {n}".into(),
                start: 9,
                step: 1,
                digits: 1,
            },
            &none(),
        );
        assert_eq!(names(&p), ["photo 9.png", "photo 10.png"], "width grows");
        // `{n}` inside the original name is not substituted (one pass).
        assert_eq!(numbered("{name}-{n}", &file("{n}.txt"), 7, 2), "{n}-07.txt");
        assert_eq!(numbered("{x}{name", &file("a.b"), 1, 2), "{x}{name.b");
        assert_eq!(number(START_MAX, STEP_MAX, usize::MAX), u64::MAX);
    }
    #[test]
    fn conflict_states() {
        let mut others = HashSet::new();
        others.insert(fold_key("Taken.txt"));
        let p = preview(
            &[
                file("one.txt"),
                file("two.txt"),
                file("Same.txt"),
                file("bad.txt"),
                file("keep.txt"),
            ],
            &Mode::FindReplace {
                find: "(one|two)|Same|bad|xyz".into(),
                replace: "".into(),
                case_sensitive: true,
                regex: true,
            },
            &others,
        );
        // one/two → ".txt" duplicates (case-insensitive), Same → ".txt" too.
        assert_eq!(p.rows[0].state, State::Duplicate);
        assert_eq!(p.rows[1].state, State::Duplicate);
        assert_eq!(p.rows[4].state, State::Unchanged);
        assert!(!p.can_rename());
        // Exists: an unselected item, case-insensitive; a case-only change is fine.
        let p = preview(
            &[file("taken.TXT"), file("a.txt"), file("Free.txt")],
            &fr("taken.TXT", "TAKEN.txt", true, false),
            &others,
        );
        assert_eq!(p.rows[0].state, State::Exists);
        let p = preview(
            &[file("a.txt"), file("b.txt")],
            &fr("a", "A", true, false),
            &others,
        );
        assert_eq!(p.rows[0].state, State::Ok, "case-only change");
        assert_eq!(p.rows[1].state, State::Unchanged);
        assert_eq!((p.changed, p.errors), (1, 0));
        assert!(p.can_rename());
        // Unchanged items count in duplicates: b → a while a stays.
        let p = preview(&[file("a"), file("b")], &fr("b", "A", true, false), &none());
        assert_eq!(p.rows[0].state, State::Duplicate);
        assert_eq!(p.rows[1].state, State::Duplicate);
        // Invalid names carry the M3.6 validation error.
        let p = preview(
            &[file("a.txt"), file("b.txt"), file("c.txt")],
            &Mode::FindReplace {
                find: "^(a|b|c)".into(),
                replace: "$1:".into(),
                case_sensitive: true,
                regex: true,
            },
            &none(),
        );
        assert!(p
            .rows
            .iter()
            .all(|r| r.state == State::Invalid(NameError::IllegalChar(':'))));
        let p = preview(
            &[file("con"), file("x")],
            &fr("x", "nul", true, false),
            &none(),
        );
        assert_eq!(p.rows[1].state, State::Invalid(NameError::Reserved));
        // A swap is allowed: every new name is unique, the old names are selected.
        let p = preview(
            &[file("a"), file("b")],
            &Mode::FindReplace {
                find: "^(a|b)$".into(),
                replace: "x$1".into(),
                case_sensitive: true,
                regex: true,
            },
            &none(),
        );
        assert!(p.can_rename());
        // Nothing changed → no rename.
        let p = preview(
            &[file("a"), file("b")],
            &fr("zz", "y", true, false),
            &none(),
        );
        assert_eq!(p.changed, 0);
        assert!(!p.can_rename());
        // Whitespace-only change is trimmed back to unchanged.
        let p = preview(
            &[file("a")],
            &Mode::PrefixSuffix {
                prefix: " ".into(),
                suffix: String::new(),
            },
            &none(),
        );
        assert_eq!(p.rows[0].state, State::Unchanged);
    }
    #[test]
    fn fold_key_and_split() {
        assert_eq!(fold_key("aBc.Txt"), "ABC.TXT");
        assert_eq!(fold_key("straße"), "STRAßE");
        assert_eq!(split("a.b.c", false), ("a.b", Some("c")));
        assert_eq!(split(".x", false), (".x", None));
        assert_eq!(split("x.", false), ("x.", None));
        assert_eq!(split("a.b", true), ("a.b", None));
    }

    use crate::test_support::Temp;
    use std::fs;
    fn pairs(dir: &Path, list: &[(&str, &str)]) -> Vec<(PathBuf, PathBuf)> {
        list.iter()
            .map(|(a, b)| (dir.join(a), dir.join(b)))
            .collect()
    }
    fn listing(dir: &Path) -> Vec<(String, String)> {
        let mut v: Vec<(String, String)> = fs::read_dir(dir)
            .unwrap()
            .map(|e| {
                let e = e.unwrap();
                let content = fs::read_to_string(e.path()).unwrap_or_default();
                (e.file_name().to_string_lossy().into_owned(), content)
            })
            .collect();
        v.sort();
        v
    }
    fn no_cancel() -> bool {
        false
    }
    #[test]
    fn chain_swap_and_case_only() {
        let t = Temp::new();
        for n in ["a", "b", "c", "x.txt"] {
            fs::write(t.0.join(n), n).unwrap();
        }
        // Chain a→b, b→c; swap? c→a closes the cycle; case-only x.txt → X.TXT.
        let r = run(
            &pairs(
                &t.0,
                &[("a", "b"), ("b", "c"), ("c", "a"), ("x.txt", "X.TXT")],
            ),
            false,
            &no_cancel,
            &mut |_, _, _| {},
        );
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        assert_eq!(r.done.len(), 4);
        assert_eq!(
            listing(&t.0),
            [
                ("X.TXT".into(), "x.txt".into()),
                ("a".into(), "c".into()),
                ("b".into(), "a".into()),
                ("c".into(), "b".into()),
            ]
        );
        // Undo = reverse two-phase.
        let back: Vec<(PathBuf, PathBuf)> = r
            .done
            .iter()
            .map(|d| (d.new_path.clone(), d.old_path.clone()))
            .collect();
        let u = run(&back, true, &no_cancel, &mut |_, _, _| {});
        assert!(u.errors.is_empty());
        assert_eq!(
            listing(&t.0),
            [
                ("a".into(), "a".into()),
                ("b".into(), "b".into()),
                ("c".into(), "c".into()),
                ("x.txt".into(), "x.txt".into()),
            ]
        );
    }
    #[test]
    fn locked_item_stays_and_its_chain_rolls_back() {
        use std::os::windows::fs::OpenOptionsExt;
        let t = Temp::new();
        for n in ["a", "b", "z"] {
            fs::write(t.0.join(n), n).unwrap();
        }
        let held = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(t.0.join("b"))
            .unwrap();
        // a→b depends on b leaving; b is locked; z→y is independent.
        let r = run(
            &pairs(&t.0, &[("a", "b"), ("b", "c"), ("z", "y")]),
            false,
            &no_cancel,
            &mut |_, _, _| {},
        );
        drop(held);
        assert_eq!(r.done.len(), 1);
        assert_eq!(r.done_index, [2]);
        assert_eq!(r.done[0].new_path, t.0.join("y"));
        assert_eq!(r.errors.len(), 2, "{:?}", r.errors);
        assert_eq!(
            listing(&t.0),
            [
                ("a".into(), "a".into()),
                ("b".into(), "b".into()),
                ("y".into(), "z".into()),
            ]
        );
    }
    #[test]
    fn never_overwrites_an_item_created_between_plan_and_commit() {
        let t = Temp::new();
        fs::write(t.0.join("a"), "a").unwrap();
        fs::write(t.0.join("b"), "b").unwrap();
        let mut calls = 0;
        let r = run_with(
            &pairs(&t.0, &[("a", "new"), ("b", "other")]),
            false,
            &no_cancel,
            &mut |_, _, _| {},
            &mut |from, to| {
                calls += 1;
                if calls == 3 {
                    // Someone creates "new" right before phase 2.
                    fs::write(t.0.join("new"), "foreign").unwrap();
                }
                move_item(from, to)
            },
        );
        assert_eq!(r.done.len(), 1);
        assert_eq!(r.errors[0].kind, crate::jobs::ErrorKind::Exists);
        assert_eq!(
            listing(&t.0),
            [
                ("a".into(), "a".into()),
                ("new".into(), "foreign".into()),
                ("other".into(), "b".into()),
            ]
        );
    }
    #[test]
    fn failed_final_step_rolls_back_the_chain_holding_its_name() {
        let t = Temp::new();
        for n in ["a", "b"] {
            fs::write(t.0.join(n), n).unwrap();
        }
        // a→b, b→c; c appears before b's final move: b must go home, so a
        // (which took "b") is rolled back as well.
        let mut calls = 0;
        let r = run_with(
            &pairs(&t.0, &[("a", "b"), ("b", "c")]),
            false,
            &no_cancel,
            &mut |_, _, _| {},
            &mut |from, to| {
                calls += 1;
                if calls == 4 {
                    fs::write(t.0.join("c"), "foreign").unwrap();
                }
                move_item(from, to)
            },
        );
        assert!(r.done.is_empty());
        assert_eq!(
            listing(&t.0),
            [
                ("a".into(), "a".into()),
                ("b".into(), "b".into()),
                ("c".into(), "foreign".into()),
            ]
        );
    }
    #[test]
    fn cancel_in_phase_one_puts_everything_back_and_missing_sources_report() {
        let t = Temp::new();
        for n in ["a", "b", "c"] {
            fs::write(t.0.join(n), n).unwrap();
        }
        let count = std::cell::Cell::new(0);
        let r = run(
            &pairs(&t.0, &[("a", "x"), ("b", "y"), ("c", "z"), ("gone", "w")]),
            false,
            &|| {
                count.set(count.get() + 1);
                count.get() > 2
            },
            &mut |_, _, _| {},
        );
        assert!(r.cancelled);
        assert!(r.done.is_empty());
        assert_eq!(r.errors.len(), 1, "only the missing source");
        assert_eq!(r.errors[0].kind, crate::jobs::ErrorKind::NotFound);
        assert_eq!(listing(&t.0).len(), 3);
        assert!(t.0.join("a").exists() && t.0.join("b").exists());
    }
    #[test]
    fn stuck_item_keeps_its_temporary_name_and_is_reported() {
        let t = Temp::new();
        fs::write(t.0.join("a"), "a").unwrap();
        let r = run_with(
            &pairs(&t.0, &[("a", "b")]),
            false,
            &no_cancel,
            &mut |_, _, _| {},
            &mut |from, to| {
                if to == t.0.join("b") {
                    // Final step fails, and someone takes "a" meanwhile.
                    fs::write(t.0.join("a"), "foreign").unwrap();
                    return Err(RenameError::AccessDenied);
                }
                move_item(from, to)
            },
        );
        assert!(r.done.is_empty());
        assert_eq!(r.errors.len(), 2);
        assert!(r.errors[1].message.contains("RollbackFailed"));
        let files = listing(&t.0);
        assert_eq!(files.len(), 2);
        assert!(files
            .iter()
            .any(|(n, c)| n.starts_with("~oriel-batch-") && c == "a"));
    }
}
