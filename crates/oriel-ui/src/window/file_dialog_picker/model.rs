use super::*;
use crate::views::scroll;
use oriel_core::file_dialog::{
    matches_filter_spec, resolve_save_file_name, switch_filter_file_name,
};
use oriel_fs::{Entry, SortColumn, SortDirection, SortOrder};
use std::{
    collections::{BTreeSet, HashSet},
    ffi::OsString,
    os::windows::ffi::OsStringExt,
};

pub(super) struct Model {
    pub req: PickerRequest,
    pub folder: PathBuf,
    pub(super) entries: Vec<Entry>,
    pub(super) icons: file_icons::FileIcons,
    pub sort: SortOrder,
    pub rows: Vec<u32>,
    pub selected: BTreeSet<usize>,
    pub focus: Option<usize>,
    anchor: Option<usize>,
}

impl Model {
    pub fn new(mut req: PickerRequest, default: PathBuf) -> Self {
        req.file_type_index = req
            .file_type_index
            .clamp(1, (req.file_types.len() as u32).max(1));
        let folder = req
            .initial_folder
            .clone()
            .filter(|p| p.is_absolute())
            .unwrap_or(default);
        Self {
            req,
            folder,
            entries: vec![],
            icons: Default::default(),
            sort: Default::default(),
            rows: vec![],
            selected: BTreeSet::new(),
            focus: None,
            anchor: None,
        }
    }
    pub fn replace(&mut self, entries: Vec<Entry>) {
        self.icons.new_listing();
        self.entries = entries;
        self.filter();
    }
    pub fn entry(&self, row: usize) -> Option<&Entry> {
        self.entries.get(*self.rows.get(row)? as usize)
    }
    pub fn row_named(&self, name: &str) -> Option<usize> {
        let is_it = |row: &usize| self.entry(*row).is_some_and(|e| e.name_string() == name);
        (0..self.rows.len()).find(is_it)
    }
    pub fn filters(&self) -> bool {
        self.req.mode != PickerMode::PickFolders && !self.req.file_types.is_empty()
    }
    pub fn folder_label(&self) -> std::borrow::Cow<'_, str> {
        self.folder
            .file_name()
            .unwrap_or(self.folder.as_os_str())
            .to_string_lossy()
    }
    pub fn clear_selection(&mut self) {
        self.selected.clear();
        self.focus = None;
        self.anchor = None;
    }
    pub fn focus_near(&mut self, row: usize) -> Option<usize> {
        let last = self.rows.len().checked_sub(1)?;
        let row = row.min(last);
        self.focus = Some(row);
        self.anchor = Some(row);
        Some(row)
    }
    fn filter(&mut self) {
        self.clear_selection();
        let spec = self
            .req
            .file_types
            .get(self.req.file_type_index as usize - 1)
            .map_or("*", |f| f.spec.as_str());
        self.rows = self
            .entries
            .iter()
            .enumerate()
            .filter_map(|(i, e)| {
                (e.is_dir()
                    || (self.req.mode != PickerMode::PickFolders
                        && (matches!(spec, "*" | "*.*")
                            || matches_filter_spec(&e.name_string(), spec))))
                .then_some(i as u32)
            })
            .collect();
        // read_folder already returns natural Name order with folders first.
        if self.sort != SortOrder::default() {
            self.sort_rows();
        }
    }
    fn sort_rows(&mut self) {
        let entries = &self.entries;
        self.rows.sort_unstable_by(|&i, &j| {
            match (entries.get(i as usize), entries.get(j as usize)) {
                (Some(a), Some(b)) => oriel_fs::compare_entries(a, b, self.sort),
                _ => i.cmp(&j),
            }
        });
    }
    pub fn sort_by(&mut self, column: SortColumn) {
        let direction =
            if self.sort.column == column && self.sort.direction == SortDirection::Ascending {
                SortDirection::Descending
            } else {
                SortDirection::Ascending
            };
        self.sort = SortOrder { column, direction };
        // Row indices change, entry indices remain stable across a header click.
        let id = |r: usize| self.rows.get(r).copied();
        let focus = self.focus.and_then(id);
        let anchor = self.anchor.and_then(id);
        let selected: HashSet<_> = self.selected.iter().filter_map(|&r| id(r)).collect();
        self.sort_rows();
        self.clear_selection();
        for (r, &i) in self.rows.iter().enumerate() {
            if Some(i) == focus {
                self.focus = Some(r);
            }
            if Some(i) == anchor {
                self.anchor = Some(r);
            }
            if selected.contains(&i) {
                self.selected.insert(r);
            }
        }
    }
    pub fn change_filter(&mut self, index: u32, text: &str) -> String {
        let old = self.req.file_type_index;
        self.req.file_type_index = index.clamp(1, (self.req.file_types.len() as u32).max(1));
        self.filter();
        if self.req.mode == PickerMode::Save {
            switch_filter_file_name(
                text,
                old,
                self.req.file_type_index,
                self.req.default_ext.as_deref(),
                &self.req.file_types,
            )
        } else {
            text.into()
        }
    }
    pub fn select(&mut self, row: usize, ctrl: bool, shift: bool) -> Option<String> {
        let dir = self.entry(row)?.is_dir();
        if ctrl && !shift && self.selected.len() == 1 && self.selected.contains(&row) {
            self.clear_selection();
            return (!dir || self.req.mode == PickerMode::PickFolders).then(String::new);
        }
        let multiple = self.req.mode == PickerMode::OpenMulti && !dir;
        self.focus = Some(row);
        if multiple && shift {
            let a = self.anchor.unwrap_or(row);
            self.selected = (a.min(row)..=a.max(row))
                .filter(|&r| self.entry(r).is_some_and(|e| !e.is_dir()))
                .collect();
        } else {
            self.anchor = Some(row);
            if !multiple || !ctrl {
                self.selected.clear();
            } else {
                self.selected.retain(|&r| {
                    self.rows
                        .get(r)
                        .and_then(|&i| self.entries.get(i as usize))
                        .is_some_and(|e| !e.is_dir())
                });
            }
            if !self.selected.insert(row) {
                self.selected.remove(&row);
            }
        }
        if dir && self.req.mode != PickerMode::PickFolders {
            return None;
        }
        Some(self.selection_text())
    }
    fn selection_text(&self) -> String {
        let mut names = self
            .selected
            .iter()
            .filter_map(|&r| self.entry(r))
            .map(Entry::name_string);
        if self.selected.len() > 1 {
            names
                .map(|n| format!("\"{n}\""))
                .collect::<Vec<_>>()
                .join(" ")
        } else {
            names.next().unwrap_or_default()
        }
    }
    pub fn entry_path(&self, row: usize) -> Option<PathBuf> {
        Some(
            self.folder
                .join(OsString::from_wide(self.entry(row)?.name())),
        )
    }
    pub fn targets(&self, text: &str) -> Option<Vec<PathBuf>> {
        let text = text.trim();
        if text.is_empty() {
            return (self.req.mode == PickerMode::PickFolders).then(|| vec![self.folder.clone()]);
        }
        if self.req.mode != PickerMode::Save
            && !self.selected.is_empty()
            && self.selection_text() == text
        {
            return self.selected.iter().map(|&r| self.entry_path(r)).collect();
        }
        let names = parse_names(text)?;
        if names.len() > 1 && self.req.mode != PickerMode::OpenMulti {
            return None;
        }
        names
            .iter()
            .map(|n| oriel_fs::resolve_path_with(n, &self.folder, |_| None).ok())
            .collect()
    }
    pub fn fallback(&self, file_name: String) -> PickerResponse {
        PickerResponse::FallbackToNative {
            folder: Some(self.folder.clone()),
            file_name,
            file_type_index: self.req.file_type_index,
        }
    }
}

pub(super) fn parse_names(text: &str) -> Option<Vec<&str>> {
    let mut rest = text.trim();
    if !rest.starts_with('"') {
        return (!rest.is_empty() && !rest.contains('"')).then_some(vec![rest]);
    }
    let mut names = Vec::new();
    while !rest.is_empty() {
        let (name, tail) = rest.strip_prefix('"')?.split_once('"')?;
        if name.is_empty() || (!tail.is_empty() && !tail.starts_with(char::is_whitespace)) {
            return None;
        }
        names.push(name);
        rest = tail.trim_start();
    }
    Some(names)
}

pub(super) fn unique_dirs(
    paths: impl IntoIterator<Item = PathBuf>,
    valid: impl Fn(&Path) -> bool,
) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    paths
        .into_iter()
        .filter(|p| p.is_absolute() && seen.insert(oriel_core::favorites::path_key(p)) && valid(p))
        .collect()
}

pub(super) fn wheel(
    axis: &mut scroll::Axis,
    delta: i16,
    lines: u32,
    viewport: (f32, f32),
    count: usize,
    now: f64,
    animate: bool,
) {
    let (page, row) = viewport;
    let max = (count as f32 * row - page).max(0.);
    let target = scroll::wheel_target(axis.target, delta, lines, row, page, max);
    if animate {
        axis.wheel(target, delta, now, max)
    } else {
        axis.jump(target, max)
    }
}

pub(super) enum Action {
    Navigate(PathBuf),
    Accept(Vec<PathBuf>, bool),
    Error(&'static str, PathBuf),
}

// Called only on the file worker. The dialog stays responsive even if a share goes offline.
pub(super) fn validate(
    req: &PickerRequest,
    folder: &Path,
    text: &str,
    mut paths: Vec<PathBuf>,
    labels: &PickerText,
) -> Action {
    const OVERWRITE: u32 = 2;
    const PATH_EXISTS: u32 = 0x800;
    const FILE_EXISTS: u32 = 0x1000;
    let Some(first) = paths.first_mut() else {
        return Action::Error(labels.invalid_file_name, folder.into());
    };
    if req.mode == PickerMode::PickFolders {
        if req.options & PATH_EXISTS != 0 && !first.is_dir() {
            return Action::Error(labels.path_not_found, first.clone());
        }
        return Action::Accept(paths, false);
    }
    if first.is_dir() {
        return Action::Navigate(first.clone());
    }
    if req.mode == PickerMode::Save {
        let Some(leaf) = first.file_name().and_then(|s| s.to_str()) else {
            return Action::Error(labels.invalid_file_name, first.clone());
        };
        let raw = if text.trim().starts_with('"') {
            format!("\"{leaf}\"")
        } else {
            leaf.into()
        };
        let Ok(name) = resolve_save_file_name(
            &raw,
            req.default_ext.as_deref(),
            &req.file_types,
            req.file_type_index,
        ) else {
            return Action::Error(labels.invalid_file_name, first.clone());
        };
        first.set_file_name(name);
        if !folder.is_dir() {
            return Action::Error(labels.path_not_found, folder.into());
        }
        if first.is_dir() {
            return Action::Navigate(first.clone());
        }
    }
    for p in &paths {
        if (req.mode == PickerMode::Save || req.options & PATH_EXISTS != 0)
            && !p.parent().is_some_and(Path::is_dir)
        {
            return Action::Error(labels.path_not_found, p.clone());
        }
        if req.mode != PickerMode::Save
            && (p.is_dir() || (req.options & FILE_EXISTS != 0 && !p.is_file()))
        {
            return Action::Error(labels.file_not_found, p.clone());
        }
    }
    let ask = req.mode == PickerMode::Save
        && req.options & OVERWRITE != 0
        && paths.first().is_some_and(|p| p.exists());
    Action::Accept(paths, ask)
}
