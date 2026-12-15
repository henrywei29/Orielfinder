//! Batch-rename dialog (06 §批量重命名, prd decisions 10 / 11; M4.4): an in-window
//! modal on the M4.2 dialog pieces with three tabs (查找替换 / 前缀后缀 / 编号),
//! eight native EDITs mirrored by `window::batch` (IME works), check boxes,
//! numeric fields with ▲▼ and clamping, a live preview with per-row errors and the
//! "重命名" button enabled only per the planner. Pure state, layout and keys here;
//! the job and the native children live in `pane::ops` / `window::batch`.
use crate::{pane::edit_ops::Item, strings::Strings};
use oriel_ops::batch_rename::{
    self as planner, Mode, Preview, Source, State, DIGITS_MAX, DIGITS_MIN, START_MAX, STEP_MAX,
};
use oriel_render::{Frame, TextEngine, TextLayout, TextStyle};
use std::{collections::HashSet, path::PathBuf};
use windows::Win32::UI::WindowsAndMessaging::WM_APP;

// +30..32 belong to ops / clipboard / delete confirmation.
/// Mirror the dialog onto its native EDITs (create / move / show / focus / text).
pub(crate) const WM_BATCH_SYNC: u32 = WM_APP + 33;
/// A key or focus change inside one of the dialog's EDITs (posted by its subclass).
pub(crate) const WM_BATCH_KEY: u32 = WM_APP + 34;
/// The folder's names were read (exists-in-folder check).
pub(crate) const WM_BATCH_SIBLINGS: u32 = WM_APP + 35;
/// Control ids of the eight EDITs: `EDIT_BASE + Field as usize`.
pub(crate) const EDIT_BASE: usize = 110;

const WIDTH: f32 = 640.0;
const PAD: f32 = 24.0;
const ROW_H: f32 = 24.0;
const LIST_MAX: f32 = 300.0;
const FIELDS_H: f32 = 116.0;
const EDIT_H: f32 = 30.0;
/// Every height of the card except the preview list.
const FIXED_H: f32 =
    PAD + 24.0 + 12.0 + 32.0 + 16.0 + FIELDS_H + 8.0 + 32.0 + 8.0 + 20.0 + 4.0 + 16.0 + 32.0 + PAD;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Field {
    Find,
    Replace,
    Prefix,
    Suffix,
    Pattern,
    Start,
    Step,
    Digits,
}
impl Field {
    pub const ALL: [Field; 8] = [
        Field::Find,
        Field::Replace,
        Field::Prefix,
        Field::Suffix,
        Field::Pattern,
        Field::Start,
        Field::Step,
        Field::Digits,
    ];
    pub fn tab(self) -> usize {
        match self {
            Self::Find | Self::Replace => 0,
            Self::Prefix | Self::Suffix => 1,
            _ => 2,
        }
    }
    pub fn numeric(self) -> bool {
        matches!(self, Self::Start | Self::Step | Self::Digits)
    }
    pub fn index(self) -> usize {
        self as usize
    }
    pub fn from_index(i: usize) -> Option<Self> {
        Self::ALL.get(i).copied()
    }
    pub fn id(self) -> usize {
        EDIT_BASE + self as usize
    }
    /// `(min, max, default)` of a numeric field.
    fn bounds(self) -> (u64, u64, u64) {
        match self {
            Self::Start => (0, START_MAX, 1),
            Self::Step => (1, STEP_MAX, 1),
            _ => (DIGITS_MIN as u64, DIGITS_MAX as u64, 2),
        }
    }
    /// Clamped value of a numeric text: empty / garbage → default, too large → max.
    pub fn value(self, text: &str) -> u64 {
        let (min, max, default) = self.bounds();
        let t = text.trim();
        if t.is_empty() || !t.chars().all(|c| c.is_ascii_digit()) {
            return default;
        }
        t.parse::<u64>().unwrap_or(max).clamp(min, max)
    }
    fn fields_of(tab: usize) -> &'static [Field] {
        match tab {
            0 => &[Field::Find, Field::Replace],
            1 => &[Field::Prefix, Field::Suffix],
            _ => &[Field::Pattern, Field::Start, Field::Step, Field::Digits],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Tab(usize),
    Field(Field),
    Case,
    Regex,
    Spin(Field, bool),
    List,
    Rename,
    Cancel,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Rename,
    Cancel,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Tab { back: bool, ctrl: bool },
    Left,
    Right,
    Up,
    Down,
    Space,
    Enter,
    Esc,
}

#[derive(Default)]
struct Texts {
    title: Option<TextLayout>,
    counter: Option<TextLayout>,
    tabs: Vec<TextLayout>,
    labels: Vec<TextLayout>,
    case: Option<TextLayout>,
    regex: Option<TextLayout>,
    hints: Vec<TextLayout>,
    header: Option<TextLayout>,
    rename: Option<TextLayout>,
    cancel: Option<TextLayout>,
    check: Option<TextLayout>,
    up: Option<TextLayout>,
    down: Option<TextLayout>,
    arrow: Option<TextLayout>,
    warn: Option<TextLayout>,
}
struct RowText {
    index: usize,
    old: TextLayout,
    new: TextLayout,
    reason: Option<TextLayout>,
}

pub struct BatchDialog {
    pub serial: u64,
    /// The one parent folder of every item (captured at F2 time, prd decision 12).
    pub folder: PathBuf,
    pub items: Vec<Item>,
    sources: Vec<Source>,
    /// `fold_key`s of the folder's unselected items; None while being read.
    unselected: Option<HashSet<String>>,
    pub tab: usize,
    pub texts: [String; 8],
    pub case_sensitive: bool,
    pub regex: bool,
    pub preview: Preview,
    generation: u64,
    pub focus: Control,
    pub keyboard: bool,
    pub hover: Option<Control>,
    pub pressed: Option<Control>,
    /// Client area (DIP) the card centres in.
    pub area: [f32; 4],
    pub scroll: f32,
    /// Requests for the window layer (consumed by `window::batch::sync`).
    pub focus_request: bool,
    pub set_text: Vec<(Field, String)>,
    layouts: Texts,
    layouts_key: String,
    info: Option<(String, TextLayout)>,
    rows: Vec<RowText>,
    rows_key: (u64, usize, usize),
}

impl BatchDialog {
    pub(crate) fn relocalize(&mut self) {
        self.layouts_key.clear();
        self.info = None;
        self.rows_key = (u64::MAX, 0, 0);
        self.rows.clear();
    }
    pub fn new(serial: u64, folder: PathBuf, items: Vec<Item>) -> Self {
        crate::window::uia::dialogs_changed();
        let sources = items
            .iter()
            .map(|i| Source {
                name: i
                    .path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                is_dir: i.is_dir,
            })
            .collect();
        let mut d = Self {
            serial,
            folder,
            items,
            sources,
            unselected: None,
            tab: 0,
            texts: [
                String::new(),
                String::new(),
                String::new(),
                String::new(),
                planner::DEFAULT_PATTERN.into(),
                "1".into(),
                "1".into(),
                "2".into(),
            ],
            case_sensitive: false,
            regex: false,
            preview: Preview::default(),
            generation: 0,
            focus: Control::Field(Field::Find),
            keyboard: false,
            hover: None,
            pressed: None,
            area: [0.0; 4],
            scroll: 0.0,
            focus_request: true,
            set_text: vec![],
            layouts: Texts::default(),
            layouts_key: String::new(),
            info: None,
            rows: vec![],
            rows_key: (u64::MAX, 0, 0),
        };
        d.recompute();
        d
    }
    /// The folder's names arrived (`fold_key`s of every item in the folder).
    pub fn set_folder_names(&mut self, all: HashSet<String>) {
        let selected: HashSet<String> = self
            .sources
            .iter()
            .map(|s| planner::fold_key(&s.name))
            .collect();
        self.unselected = Some(all.difference(&selected).cloned().collect());
        self.recompute();
    }
    pub fn checking(&self) -> bool {
        self.unselected.is_none()
    }
    pub fn mode(&self) -> Mode {
        let t = &self.texts;
        match self.tab {
            0 => Mode::FindReplace {
                find: t[0].clone(),
                replace: t[1].clone(),
                case_sensitive: self.case_sensitive,
                regex: self.regex,
            },
            1 => Mode::PrefixSuffix {
                prefix: t[2].clone(),
                suffix: t[3].clone(),
            },
            _ => Mode::Numbering {
                pattern: t[4].clone(),
                start: Field::Start.value(&t[5]),
                step: Field::Step.value(&t[6]),
                digits: Field::Digits.value(&t[7]) as usize,
            },
        }
    }
    fn recompute(&mut self) {
        crate::window::uia::dialogs_changed();
        let empty = HashSet::new();
        self.preview = planner::preview(
            &self.sources,
            &self.mode(),
            self.unselected.as_ref().unwrap_or(&empty),
        );
        self.generation += 1;
        self.clamp_scroll();
        if self.focus == Control::Rename && !self.can_rename() {
            self.focus = Control::Cancel;
        }
    }
    /// The planner's rule plus "the folder's names are known".
    pub fn can_rename(&self) -> bool {
        !self.checking() && self.preview.can_rename()
    }
    /// `(index into items, new name)` of every changed row.
    pub fn changes(&self) -> Vec<(usize, String)> {
        self.preview.changes()
    }
    /// EN_CHANGE of a field's EDIT.
    pub fn set_field(&mut self, field: Field, text: String) -> bool {
        if self.texts[field.index()] == text {
            return false;
        }
        self.texts[field.index()] = text;
        self.recompute();
        true
    }
    /// Dev hook / programmatic change: also pushes the text into the EDIT.
    pub fn put_field(&mut self, field: Field, text: String) {
        self.set_text.push((field, text.clone()));
        self.set_field(field, text);
    }
    /// A numeric field left: show the clamped value.
    pub fn normalize(&mut self, field: Field) {
        if !field.numeric() {
            return;
        }
        let v = field.value(&self.texts[field.index()]).to_string();
        if v != self.texts[field.index()] {
            self.put_field(field, v);
        }
    }
    pub fn spin(&mut self, field: Field, up: bool) {
        if !field.numeric() {
            return;
        }
        let (min, max, _) = field.bounds();
        let v = field.value(&self.texts[field.index()]);
        let v = if up {
            v.saturating_add(1).min(max)
        } else {
            v.saturating_sub(1).max(min)
        };
        self.put_field(field, v.to_string());
    }
    pub fn set_tab(&mut self, tab: usize) {
        let tab = tab.min(2);
        if tab != self.tab {
            self.tab = tab;
            self.scroll = 0.0;
            self.recompute();
        }
        self.focus_request = true;
    }
    pub fn toggle(&mut self, regex: bool) {
        if regex {
            self.regex = !self.regex;
        } else {
            self.case_sensitive = !self.case_sensitive;
        }
        self.recompute();
    }
    /// Tab stops of the current tab: the tab strip, its fields, the check boxes,
    /// "重命名" (only when enabled) and "取消".
    pub fn stops(&self) -> Vec<Control> {
        let mut v = vec![Control::Tab(self.tab)];
        v.extend(
            Field::fields_of(self.tab)
                .iter()
                .map(|f| Control::Field(*f)),
        );
        if self.tab == 0 {
            v.extend([Control::Case, Control::Regex]);
        }
        if self.can_rename() {
            v.push(Control::Rename);
        }
        v.push(Control::Cancel);
        v
    }
    fn set_focus(&mut self, c: Control) {
        if let Control::Field(f) = self.focus {
            if Control::Field(f) != c {
                self.normalize(f);
            }
        }
        self.focus = c;
        self.focus_request = true;
    }
    /// The native focus entered a field's EDIT (click).
    pub fn field_focused(&mut self, field: Field) {
        crate::window::uia::dialogs_changed();
        if self.focus != Control::Field(field) {
            if let Control::Field(f) = self.focus {
                self.normalize(f);
            }
            self.focus = Control::Field(field);
        }
    }
    pub fn key(&mut self, key: Key) -> Option<Outcome> {
        crate::window::uia::dialogs_changed();
        self.keyboard = true;
        match key {
            Key::Esc => return Some(Outcome::Cancel),
            Key::Enter => {
                if self.focus == Control::Cancel {
                    return Some(Outcome::Cancel);
                }
                if let Control::Field(f) = self.focus {
                    self.normalize(f);
                }
                return self.can_rename().then_some(Outcome::Rename);
            }
            Key::Tab { ctrl: true, back } => {
                self.set_tab(if back {
                    (self.tab + 2) % 3
                } else {
                    (self.tab + 1) % 3
                });
                self.set_focus(Control::Tab(self.tab));
            }
            Key::Tab { back, .. } => {
                let stops = self.stops();
                let at = stops.iter().position(|c| *c == self.focus).unwrap_or(0);
                let n = stops.len();
                let next = if back { (at + n - 1) % n } else { (at + 1) % n };
                self.set_focus(stops[next]);
            }
            Key::Left | Key::Right => {
                if let Control::Tab(_) = self.focus {
                    let tab = if key == Key::Left {
                        (self.tab + 2) % 3
                    } else {
                        (self.tab + 1) % 3
                    };
                    self.set_tab(tab);
                    self.set_focus(Control::Tab(tab));
                }
            }
            Key::Up | Key::Down => {
                if let Control::Field(f) = self.focus {
                    self.spin(f, key == Key::Up);
                }
            }
            Key::Space => return self.activate(self.focus, false),
        }
        None
    }
    /// A click (`mouse`) or Space on a control.
    pub fn activate(&mut self, control: Control, mouse: bool) -> Option<Outcome> {
        crate::window::uia::dialogs_changed();
        match control {
            Control::Tab(i) => {
                self.set_tab(i);
                let first = Field::fields_of(self.tab)[0];
                self.set_focus(if mouse {
                    Control::Field(first)
                } else {
                    Control::Tab(self.tab)
                });
            }
            Control::Case | Control::Regex => {
                self.toggle(control == Control::Regex);
                self.set_focus(control);
            }
            Control::Spin(f, up) => {
                self.spin(f, up);
                self.set_focus(Control::Field(f));
            }
            Control::Field(f) => self.set_focus(Control::Field(f)),
            Control::List => {}
            Control::Rename => {
                if self.can_rename() {
                    return Some(Outcome::Rename);
                }
            }
            Control::Cancel => return Some(Outcome::Cancel),
        }
        None
    }

    // -- layout (DIP) -------------------------------------------------------

    fn list_height(&self) -> f32 {
        let want = (self.preview.rows.len() as f32 * ROW_H).clamp(2.0 * ROW_H, LIST_MAX);
        let avail = self.area[3] - self.area[1] - 16.0 - FIXED_H;
        want.min(avail.max(3.0 * ROW_H))
    }
    pub fn card(&self) -> [f32; 4] {
        let h = FIXED_H + self.list_height();
        let width = WIDTH.min((self.area[2] - self.area[0] - 16.0).max(600.0));
        let cx = (self.area[0] + self.area[2]) / 2.0;
        let cy = (self.area[1] + self.area[3]) / 2.0;
        let top = (cy - h / 2.0).max(self.area[1] + 8.0);
        [cx - width / 2.0, top, cx + width / 2.0, top + h]
    }
    fn tabs_top(&self) -> f32 {
        self.card()[1] + PAD + 24.0 + 12.0
    }
    fn fields_top(&self) -> f32 {
        self.tabs_top() + 32.0 + 16.0
    }
    pub(crate) fn info_rect(&self) -> [f32; 4] {
        let c = self.card();
        let top = self.fields_top() + FIELDS_H + 8.0;
        [c[0] + PAD, top, c[2] - PAD, top + 32.0]
    }
    pub fn list_rect(&self) -> [f32; 4] {
        let c = self.card();
        let top = self.info_rect()[3] + 8.0 + 20.0 + 4.0;
        [c[0] + PAD, top, c[2] - PAD, top + self.list_height()]
    }
    /// Rect of a field's EDIT (DIP); None when it is not on the current tab.
    pub fn field_rect(&self, field: Field) -> Option<[f32; 4]> {
        if field.tab() != self.tab {
            return None;
        }
        let c = self.card();
        let (left, right) = (c[0] + PAD, c[2] - PAD);
        let half = (right - left - 16.0) / 2.0;
        let y = self.fields_top();
        Some(match field {
            Field::Find | Field::Prefix => [left, y + 20.0, left + half, y + 20.0 + EDIT_H],
            Field::Replace | Field::Suffix => [right - half, y + 20.0, right, y + 20.0 + EDIT_H],
            Field::Pattern => [left, y + 20.0, right, y + 20.0 + EDIT_H],
            Field::Start | Field::Step | Field::Digits => {
                let x = self.group_left(field) + 52.0;
                [x, y + 80.0, x + 80.0, y + 80.0 + EDIT_H]
            }
        })
    }
    fn group_left(&self, field: Field) -> f32 {
        let c = self.card();
        let g = (field.index() - Field::Start.index()) as f32;
        c[0] + PAD + g * 200.0
    }
    fn label_rect(&self, field: Field) -> [f32; 4] {
        let y = self.fields_top();
        if field.numeric() {
            let x = self.group_left(field);
            return [x, y + 80.0, x + 48.0, y + 80.0 + EDIT_H];
        }
        let r = self.field_rect(field).unwrap_or_default();
        [r[0], y, r[2], y + 18.0]
    }
    pub(crate) fn control_rect(&self, c: Control) -> [f32; 4] {
        let card = self.card();
        let (left, right) = (card[0] + PAD, card[2] - PAD);
        let y = self.fields_top();
        let buttons = card[3] - PAD - 32.0;
        match c {
            Control::Tab(i) => {
                let x = left + i as f32 * 120.0;
                let top = self.tabs_top();
                [x, top, x + 112.0, top + 32.0]
            }
            Control::Case => [left - 6.0, y + 60.0, left + 200.0, y + 88.0],
            Control::Regex => [left + 210.0, y + 60.0, left + 470.0, y + 88.0],
            Control::Spin(f, up) => {
                let x = self.group_left(f) + 134.0;
                let top = y + 80.0 + if up { 0.0 } else { EDIT_H / 2.0 };
                [x, top, x + 22.0, top + EDIT_H / 2.0]
            }
            Control::Field(f) => self.field_rect(f).unwrap_or_default(),
            Control::List => self.list_rect(),
            Control::Cancel => [right - 96.0, buttons, right, buttons + 32.0],
            Control::Rename => [right - 200.0, buttons, right - 104.0, buttons + 32.0],
        }
    }
    pub fn hit(&self, x: f32, y: f32) -> Option<Control> {
        let inside = |r: [f32; 4]| x >= r[0] && x < r[2] && y >= r[1] && y < r[3];
        let mut candidates = vec![Control::Tab(0), Control::Tab(1), Control::Tab(2)];
        if self.tab == 0 {
            candidates.extend([Control::Case, Control::Regex]);
        }
        if self.tab == 2 {
            for f in [Field::Start, Field::Step, Field::Digits] {
                candidates.extend([Control::Spin(f, true), Control::Spin(f, false)]);
            }
        }
        candidates.extend([Control::Rename, Control::Cancel, Control::List]);
        candidates
            .into_iter()
            .find(|c| inside(self.control_rect(*c)))
    }
    fn max_scroll(&self) -> f32 {
        (self.preview.rows.len() as f32 * ROW_H - self.list_height()).max(0.0)
    }
    fn clamp_scroll(&mut self) {
        self.scroll = self.scroll.clamp(0.0, self.max_scroll());
    }
    pub fn wheel(&mut self, dy: f32) {
        self.scroll -= dy;
        self.clamp_scroll();
    }
    /// EDIT rects in physical pixels for the window layer (current tab only).
    pub fn edit_rects(&self, scale: f32) -> Vec<(Field, Option<[i32; 4]>)> {
        Field::ALL
            .iter()
            .map(|f| {
                (
                    *f,
                    self.field_rect(*f)
                        .map(|r| r.map(|v| (v * scale).round() as i32)),
                )
            })
            .collect()
    }
    /// The EDIT that should hold the keyboard focus (None = the main window).
    pub fn focus_field(&self) -> Option<Field> {
        match self.focus {
            Control::Field(f) => Some(f),
            _ => None,
        }
    }

    // -- text + drawing -----------------------------------------------------

    pub(crate) fn info_text(&self, strings: &Strings) -> (String, bool) {
        let p = &self.preview;
        if p.invalid_pattern {
            (strings.batch_invalid_pattern().into(), true)
        } else if p.errors > 0 {
            (strings.batch_conflict().into(), true)
        } else if self.checking() {
            (strings.batch_checking().into(), false)
        } else if p.changed == 0 {
            (strings.batch_nothing().into(), false)
        } else {
            (strings.batch_ready(p.changed), false)
        }
    }
    pub(crate) fn reason(&self, state: &State, new: &str, strings: &Strings) -> Option<String> {
        Some(match state {
            State::Invalid(e) => {
                strings.rename_error(&oriel_ops::rename::RenameError::Invalid(e.clone()), new)
            }
            State::Duplicate => strings.batch_duplicate().into(),
            State::Exists => strings.batch_exists().into(),
            _ => return None,
        })
    }
    fn columns(&self) -> (f32, f32) {
        let r = self.list_rect();
        let inner = r[2] - r[0] - 16.0;
        let reason = if self.preview.errors > 0 { 170.0 } else { 0.0 };
        ((inner - 28.0 - reason) / 2.0, reason)
    }
    pub fn prepare(&mut self, engine: &TextEngine, strings: &Strings) -> windows::core::Result<()> {
        let w = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        let key = format!("{}|{}", strings.batch_title(), self.items.len());
        if key != self.layouts_key {
            let card_w = self.card()[2] - self.card()[0];
            let inner = card_w - 2.0 * PAD;
            let fields = strings.batch_fields();
            let mut t = Texts {
                title: Some(engine.layout(
                    &w(strings.batch_title()),
                    inner - 160.0,
                    24.0,
                    TextStyle::Title,
                    false,
                )?),
                counter: Some(engine.layout(
                    &w(&strings.batch_count(self.items.len())),
                    160.0,
                    24.0,
                    TextStyle::Secondary,
                    true,
                )?),
                case: Some(engine.layout(
                    &w(strings.batch_case()),
                    170.0,
                    20.0,
                    TextStyle::Name,
                    false,
                )?),
                regex: Some(engine.layout(
                    &w(strings.batch_regex()),
                    230.0,
                    20.0,
                    TextStyle::Name,
                    false,
                )?),
                header: Some(engine.layout(
                    &w(strings.batch_preview()),
                    inner,
                    20.0,
                    TextStyle::Strong,
                    false,
                )?),
                rename: Some(engine.layout(
                    &w(strings.batch_rename()),
                    96.0,
                    32.0,
                    TextStyle::Name,
                    false,
                )?),
                cancel: Some(engine.layout(
                    &w(strings.dialog_cancel()),
                    96.0,
                    32.0,
                    TextStyle::Name,
                    false,
                )?),
                check: Some(engine.layout_sized(
                    &[0xE73E],
                    16.0,
                    16.0,
                    TextStyle::Icon,
                    false,
                    Some(11.0),
                )?),
                up: Some(engine.layout_sized(
                    &[0xE70E],
                    22.0,
                    15.0,
                    TextStyle::Icon,
                    false,
                    Some(8.0),
                )?),
                down: Some(engine.layout_sized(
                    &[0xE70D],
                    22.0,
                    15.0,
                    TextStyle::Icon,
                    false,
                    Some(8.0),
                )?),
                arrow: Some(engine.layout(&w("→"), 28.0, ROW_H, TextStyle::Name, false)?),
                warn: Some(engine.layout_sized(
                    &[0xE783],
                    20.0,
                    32.0,
                    TextStyle::Icon,
                    false,
                    Some(14.0),
                )?),
                ..Texts::default()
            };
            for tab in strings.batch_tabs() {
                t.tabs
                    .push(engine.layout(&w(tab), 112.0, 32.0, TextStyle::Name, false)?);
            }
            for (i, label) in fields.iter().enumerate() {
                let f = Field::ALL[i];
                let width = if f.numeric() { 48.0 } else { inner };
                t.labels.push(engine.layout(
                    &w(label),
                    width,
                    if f.numeric() { EDIT_H } else { 18.0 },
                    TextStyle::Secondary,
                    false,
                )?);
            }
            for hint in strings.batch_hints() {
                t.hints
                    .push(engine.layout(&w(hint), inner, 18.0, TextStyle::Secondary, false)?);
            }
            for l in t.tabs.iter().chain(
                [&t.rename, &t.cancel, &t.arrow, &t.up, &t.down]
                    .into_iter()
                    .flatten(),
            ) {
                let _ = l.center();
            }
            self.layouts = t;
            self.layouts_key = key;
        }
        let (info, _) = self.info_text(strings);
        if self.info.as_ref().is_none_or(|(s, _)| *s != info) {
            let r = self.info_rect();
            let layout =
                engine.layout(&w(&info), r[2] - r[0] - 40.0, 32.0, TextStyle::Name, false)?;
            self.info = Some((info, layout));
        }
        let first = (self.scroll / ROW_H).floor() as usize;
        let visible = (self.list_height() / ROW_H).ceil() as usize + 1;
        let key = (self.generation, first, visible);
        if key != self.rows_key {
            let (cw, reason_w) = self.columns();
            let mut rows = vec![];
            for index in first..(first + visible).min(self.preview.rows.len()) {
                let row = &self.preview.rows[index];
                let reason = self.reason(&row.state, &row.new, strings);
                rows.push(RowText {
                    index,
                    old: engine.layout(&w(&row.old), cw, ROW_H, TextStyle::Name, false)?,
                    new: engine.layout(&w(&row.new), cw, ROW_H, TextStyle::Name, false)?,
                    reason: match reason {
                        Some(r) => Some(engine.layout(
                            &w(&r),
                            reason_w - 8.0,
                            ROW_H,
                            TextStyle::Secondary,
                            false,
                        )?),
                        None => None,
                    },
                });
            }
            self.rows = rows;
            self.rows_key = key;
        }
        Ok(())
    }
    pub fn draw(&self, frame: &Frame<'_>, client: [f32; 4]) {
        let contrast = crate::theme::marquee_highlight();
        let accent = contrast.unwrap_or(crate::theme::palette().accent.rgb);
        let danger = if contrast.is_some() {
            crate::theme::palette().text_primary.rgb
        } else {
            crate::theme::palette().danger_caption_close.rgb
        };
        frame.fill(client, crate::theme::palette().scrim_modal);
        let card = self.card();
        if contrast.is_none() {
            frame.rounded_shadow(card, crate::theme::metrics::CARD_RADIUS, 24.0, 0.3);
        }
        frame.rounded_fill(
            card,
            crate::theme::metrics::CARD_RADIUS,
            crate::theme::palette().content.rgb,
        );
        frame.rounded_outline(
            card,
            crate::theme::metrics::CARD_RADIUS,
            1.0,
            if contrast.is_some() {
                crate::theme::palette().text_primary
            } else {
                crate::theme::palette().border_subtle
            },
        );
        let t = &self.layouts;
        let (left, right) = (card[0] + PAD, card[2] - PAD);
        let top = card[1] + PAD;
        if let Some(l) = &t.title {
            frame.text_layout(
                l,
                [left, top, right - 160.0, top + 24.0],
                crate::theme::palette().text_primary.rgb,
                1.0,
            );
        }
        if let Some(l) = &t.counter {
            frame.text_layout(
                l,
                [right - 160.0, top, right, top + 24.0],
                crate::theme::palette().text_secondary.rgb,
                1.0,
            );
        }
        // Tab strip.
        let tabs_top = self.tabs_top();
        for (i, l) in t.tabs.iter().enumerate() {
            let r = self.control_rect(Control::Tab(i));
            if self.hover == Some(Control::Tab(i)) {
                frame.rounded_fill(
                    r,
                    crate::theme::metrics::CONTROL_RADIUS,
                    crate::theme::palette().bg_hover,
                );
            }
            let active = i == self.tab;
            frame.text_layout(
                l,
                r,
                if active {
                    crate::theme::palette().text_primary.rgb
                } else {
                    crate::theme::palette().text_secondary.rgb
                },
                1.0,
            );
            if active {
                frame.rounded_fill([r[0] + 16.0, r[3] - 3.0, r[2] - 16.0, r[3]], 1.5, accent);
            }
        }
        frame.fill(
            [left, tabs_top + 32.0, right, tabs_top + 33.0],
            crate::theme::palette().border_subtle,
        );
        // Labels, hints and check boxes of the current tab.
        for f in Field::fields_of(self.tab) {
            if let Some(rect) = self.field_rect(*f) {
                let p = crate::theme::palette();
                let radius = crate::theme::metrics::CONTROL_RADIUS;
                frame.rounded_fill(rect, radius, p.content);
                let focused = self.focus_field() == Some(*f);
                frame.rounded_outline(
                    rect,
                    radius,
                    if focused { p.focus_stroke_width } else { 1. },
                    if focused {
                        p.textbox_focus_border
                    } else {
                        p.border_control
                    },
                );
            }
            if let Some(l) = t.labels.get(f.index()) {
                frame.text_layout(
                    l,
                    self.label_rect(*f),
                    crate::theme::palette().text_secondary.rgb,
                    1.0,
                );
            }
        }
        let y = self.fields_top();
        let hint_top = match self.tab {
            0 => y + 94.0,
            1 => y + 60.0,
            _ => y + 54.0,
        };
        if let Some(l) = t.hints.get(self.tab) {
            frame.text_layout(
                l,
                [left, hint_top, right, hint_top + 18.0],
                crate::theme::palette().text_secondary.rgb,
                1.0,
            );
        }
        if self.tab == 0 {
            for (control, on, label) in [
                (Control::Case, self.case_sensitive, &t.case),
                (Control::Regex, self.regex, &t.regex),
            ] {
                let r = self.control_rect(control);
                if self.hover == Some(control) {
                    frame.rounded_fill(
                        r,
                        crate::theme::metrics::CONTROL_RADIUS,
                        crate::theme::palette().bg_hover,
                    );
                }
                let b = [r[0] + 6.0, r[1] + 6.0, r[0] + 22.0, r[1] + 22.0];
                if on {
                    frame.rounded_fill(b, crate::theme::metrics::CONTROL_RADIUS, accent);
                    if let Some(c) = &t.check {
                        frame.text_layout(c, b, crate::theme::palette().content.rgb, 1.0);
                    }
                } else {
                    frame.rounded_outline(
                        b,
                        crate::theme::metrics::CONTROL_RADIUS,
                        1.5,
                        crate::theme::palette().text_secondary.rgb,
                    );
                }
                if let Some(l) = label {
                    frame.text_layout(
                        l,
                        [r[0] + 32.0, r[1] + 4.0, r[2], r[1] + 24.0],
                        crate::theme::palette().text_primary.rgb,
                        1.0,
                    );
                }
            }
        }
        if self.tab == 2 {
            for f in [Field::Start, Field::Step, Field::Digits] {
                for up in [true, false] {
                    let c = Control::Spin(f, up);
                    let r = self.control_rect(c);
                    let fill = if self.pressed == Some(c) {
                        crate::theme::palette()
                            .bg_active
                            .blend_over(crate::theme::palette().content.rgb)
                    } else if self.hover == Some(c) {
                        crate::theme::palette()
                            .bg_hover
                            .blend_over(crate::theme::palette().content.rgb)
                    } else {
                        crate::theme::palette().bg_layer3.rgb
                    };
                    frame.rounded_fill([r[0], r[1] + 0.5, r[2], r[3] - 0.5], 3.0, fill);
                    if let Some(l) = if up { &t.up } else { &t.down } {
                        frame.text_layout(l, r, crate::theme::palette().text_primary.rgb, 1.0);
                    }
                }
            }
        }
        // Info bar: conflicts / invalid pattern in red, else a neutral summary.
        let info = self.info_rect();
        let error = self.preview.invalid_pattern || self.preview.errors > 0;
        if let Some((_, l)) = &self.info {
            if error {
                if contrast.is_some() {
                    frame.rounded_outline(info, 6.0, 1.5, crate::theme::palette().text_primary.rgb);
                } else {
                    frame.rounded_fill(info, 6.0, crate::theme::palette().danger_toast);
                }
                if let Some(icon) = &t.warn {
                    frame.text_layout(
                        icon,
                        [info[0] + 12.0, info[1], info[0] + 32.0, info[3]],
                        danger,
                        1.0,
                    );
                }
                frame.text_layout(
                    l,
                    [info[0] + 40.0, info[1], info[2], info[3]],
                    crate::theme::palette().text_primary.rgb,
                    1.0,
                );
            } else {
                frame.text_layout(
                    l,
                    [info[0], info[1], info[2], info[3]],
                    crate::theme::palette().text_secondary.rgb,
                    1.0,
                );
            }
        }
        // Preview list.
        let list = self.list_rect();
        if let Some(l) = &t.header {
            frame.text_layout(
                l,
                [left, list[1] - 24.0, right, list[1] - 4.0],
                crate::theme::palette().text_primary.rgb,
                1.0,
            );
        }
        frame.rounded_outline(list, 4.0, 1.0, crate::theme::palette().border_subtle);
        frame.clip([list[0] + 1.0, list[1] + 1.0, list[2] - 1.0, list[3] - 1.0]);
        let (cw, reason_w) = self.columns();
        for row in &self.rows {
            let ry = list[1] + row.index as f32 * ROW_H - self.scroll;
            if ry + ROW_H < list[1] || ry > list[3] {
                continue;
            }
            let Some(data) = self.preview.rows.get(row.index) else {
                continue;
            };
            if row.index % 2 == 1 && contrast.is_none() {
                frame.fill(
                    [list[0], ry, list[2], ry + ROW_H],
                    crate::theme::palette().zebra.rgb,
                );
            }
            let x = list[0] + 8.0;
            frame.text_layout(
                &row.old,
                [x, ry, x + cw, ry + ROW_H],
                crate::theme::palette().text_primary.rgb,
                1.0,
            );
            if let Some(a) = &t.arrow {
                frame.text_layout(
                    a,
                    [x + cw, ry, x + cw + 28.0, ry + ROW_H],
                    crate::theme::palette().text_primary.rgb,
                    0.5,
                );
            }
            let ink = if data.state.is_error() {
                danger
            } else if data.state == State::Unchanged {
                crate::theme::palette().text_secondary.rgb
            } else {
                crate::theme::palette().text_primary.rgb
            };
            let nx = x + cw + 28.0;
            frame.text_layout(&row.new, [nx, ry, nx + cw, ry + ROW_H], ink, 1.0);
            if let Some(r) = &row.reason {
                let rx = list[2] - reason_w;
                frame.text_layout(r, [rx, ry, list[2] - 8.0, ry + ROW_H], danger, 1.0);
            }
        }
        frame.unclip();
        let max = self.max_scroll();
        if max > 0.0 {
            let h = list[3] - list[1];
            let thumb = (h * h / (h + max)).max(24.0);
            let ty = list[1] + (h - thumb) * self.scroll / max;
            frame.rounded_fill(
                [list[2] - 5.0, ty + 2.0, list[2] - 2.0, ty + thumb - 2.0],
                1.5,
                crate::theme::palette().text_secondary.rgb,
            );
        }
        // Buttons.
        let enabled = self.can_rename();
        for (control, text, primary) in [
            (Control::Rename, &t.rename, true),
            (Control::Cancel, &t.cancel, false),
        ] {
            let r = self.control_rect(control);
            let pressed = self.pressed == Some(control);
            let hovered = self.hover == Some(control);
            if crate::theme::palette().is_high_contrast {
                let p = crate::controls::button_paint(
                    crate::theme::palette(),
                    if primary {
                        crate::controls::ButtonStyle::Accent
                    } else {
                        crate::controls::ButtonStyle::Normal
                    },
                    !primary || enabled,
                    crate::controls::Visual {
                        hover: hovered,
                        pressed,
                        focused: false,
                    },
                );
                frame.rounded_fill(r, crate::theme::metrics::CONTROL_RADIUS, p.fill);
                frame.rounded_outline(r, crate::theme::metrics::CONTROL_RADIUS, 1., p.border);
                if let Some(text) = text {
                    frame.text_layout(text, r, p.foreground, 1.);
                }
                continue;
            }
            let (fill, ink) = if primary && enabled {
                (accent, crate::theme::palette().content.rgb)
            } else if primary {
                (
                    crate::theme::palette().bg_layer3.rgb,
                    crate::theme::palette().text_secondary.rgb,
                )
            } else if pressed {
                (
                    crate::theme::palette()
                        .bg_active
                        .blend_over(crate::theme::palette().content.rgb),
                    crate::theme::palette().text_primary.rgb,
                )
            } else if hovered {
                (
                    crate::theme::palette()
                        .bg_hover
                        .blend_over(crate::theme::palette().content.rgb),
                    crate::theme::palette().text_primary.rgb,
                )
            } else {
                (
                    crate::theme::palette().bg_layer3.rgb,
                    crate::theme::palette().text_primary.rgb,
                )
            };
            frame.rounded_fill(r, crate::theme::metrics::CONTROL_RADIUS, fill);
            if primary && enabled && (hovered || pressed) {
                frame.rounded_fill_alpha(
                    r,
                    crate::theme::metrics::CONTROL_RADIUS,
                    crate::theme::badges::BLACK,
                    if pressed { 0.2 } else { 0.1 },
                );
            }
            if primary && !enabled && contrast.is_some() {
                frame.rounded_outline(
                    r,
                    crate::theme::metrics::CONTROL_RADIUS,
                    1.0,
                    crate::theme::palette().text_secondary.rgb,
                );
            }
            if let Some(text) = text {
                frame.text_layout(text, r, ink, 1.0);
            }
        }
        if self.keyboard && !matches!(self.focus, Control::Field(_)) {
            let r = self.control_rect(self.focus);
            frame.rounded_outline(
                [r[0] - 2.0, r[1] - 2.0, r[2] + 2.0, r[3] + 2.0],
                5.0,
                2.0,
                crate::theme::palette().text_primary.rgb,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn item(name: &str, is_dir: bool) -> Item {
        Item {
            id: 0,
            path: PathBuf::from(r"D:\f").join(name),
            is_dir,
        }
    }
    fn dialog() -> BatchDialog {
        let mut d = BatchDialog::new(
            1,
            PathBuf::from(r"D:\f"),
            vec![
                item("a.txt", false),
                item("b.txt", false),
                item("dir", true),
            ],
        );
        d.area = [0.0, 0.0, 1200.0, 900.0];
        d
    }
    fn loaded() -> BatchDialog {
        let mut d = dialog();
        d.set_folder_names(
            ["A.TXT", "B.TXT", "DIR", "TAKEN.TXT"]
                .into_iter()
                .map(String::from)
                .collect(),
        );
        d
    }
    #[test]
    fn rename_is_enabled_only_with_a_change_no_error_and_known_folder() {
        let mut d = dialog();
        assert_eq!(d.focus, Control::Field(Field::Find), "find field first");
        d.set_field(Field::Find, "a".into());
        d.set_field(Field::Replace, "x".into());
        assert!(d.preview.can_rename());
        assert!(!d.can_rename(), "folder names not read yet");
        d.set_folder_names(
            ["A.TXT", "B.TXT", "DIR"]
                .into_iter()
                .map(String::from)
                .collect(),
        );
        assert!(d.can_rename());
        assert_eq!(d.changes(), [(0, "x.txt".to_string())]);
        // Exists: an unselected item.
        let mut d = loaded();
        d.set_field(Field::Find, "a".into());
        d.set_field(Field::Replace, "taken".into());
        assert_eq!(d.preview.rows[0].state, State::Exists);
        assert!(!d.can_rename());
        // Enter in a field does nothing while disabled; Esc cancels.
        assert_eq!(d.key(Key::Enter), None);
        assert_eq!(d.key(Key::Esc), Some(Outcome::Cancel));
        d.set_field(Field::Replace, "c".into());
        assert_eq!(d.key(Key::Enter), Some(Outcome::Rename));
        d.focus = Control::Cancel;
        assert_eq!(d.key(Key::Enter), Some(Outcome::Cancel));
        // Regex toggle with an invalid pattern disables rename.
        let mut d = loaded();
        d.set_field(Field::Find, "(".into());
        d.activate(Control::Regex, true);
        assert!(d.preview.invalid_pattern);
        assert!(!d.can_rename());
        assert_eq!(d.activate(Control::Rename, true), None);
    }
    #[test]
    fn tab_order_skips_a_disabled_button_and_ctrl_tab_switches_tabs() {
        let mut d = loaded();
        assert_eq!(
            d.stops(),
            [
                Control::Tab(0),
                Control::Field(Field::Find),
                Control::Field(Field::Replace),
                Control::Case,
                Control::Regex,
                Control::Cancel
            ]
        );
        d.key(Key::Tab {
            back: false,
            ctrl: false,
        });
        assert_eq!(d.focus, Control::Field(Field::Replace));
        d.key(Key::Tab {
            back: true,
            ctrl: false,
        });
        d.key(Key::Tab {
            back: true,
            ctrl: false,
        });
        assert_eq!(d.focus, Control::Tab(0));
        d.key(Key::Right);
        assert_eq!((d.tab, d.focus), (1, Control::Tab(1)));
        d.key(Key::Left);
        d.key(Key::Left);
        assert_eq!(d.tab, 2, "wraps");
        d.key(Key::Tab {
            back: false,
            ctrl: true,
        });
        assert_eq!(d.tab, 0);
        // Numbering default changes every name: rename becomes a tab stop.
        d.set_tab(2);
        assert!(d.can_rename());
        assert_eq!(
            d.preview
                .rows
                .iter()
                .map(|r| r.new.as_str())
                .collect::<Vec<_>>(),
            ["a_01.txt", "b_02.txt", "dir_03"]
        );
        assert!(d.stops().contains(&Control::Rename));
        // Mouse on a tab focuses its first field.
        d.activate(Control::Tab(1), true);
        assert_eq!(d.focus, Control::Field(Field::Prefix));
        assert!(d.focus_request);
    }
    #[test]
    fn numeric_fields_clamp_spin_and_normalize_on_leave() {
        assert_eq!(Field::Start.value(""), 1);
        assert_eq!(Field::Start.value("0"), 0);
        assert_eq!(Field::Start.value("99999999999999999999"), START_MAX);
        assert_eq!(Field::Step.value("0"), 1);
        assert_eq!(Field::Digits.value("0"), 1);
        assert_eq!(Field::Digits.value("12"), 10);
        assert_eq!(Field::Digits.value("x"), 2);
        let mut d = loaded();
        d.set_tab(2);
        d.focus = Control::Field(Field::Step);
        d.set_field(Field::Step, "0".into());
        // The preview already uses the clamped value; leaving shows it.
        assert_eq!(d.preview.rows[1].new, "b_02.txt");
        d.key(Key::Tab {
            back: false,
            ctrl: false,
        });
        assert_eq!(d.texts[Field::Step.index()], "1");
        assert!(d.set_text.contains(&(Field::Step, "1".to_string())));
        d.focus = Control::Field(Field::Start);
        d.key(Key::Down);
        d.key(Key::Down);
        assert_eq!(d.texts[Field::Start.index()], "0", "start ≥ 0");
        d.activate(Control::Spin(Field::Digits, true), true);
        assert_eq!(d.texts[Field::Digits.index()], "3");
        assert_eq!(d.focus, Control::Field(Field::Digits));
        for _ in 0..10 {
            d.spin(Field::Digits, true);
        }
        assert_eq!(d.texts[Field::Digits.index()], "10", "digits ≤ 10");
        assert_eq!(d.preview.rows[0].new, "a_0000000000.txt");
    }
    #[test]
    fn layout_hits_every_control_inside_the_card_and_edits_follow_the_tab() {
        let mut d = loaded();
        let card = d.card();
        assert!(card[2] - card[0] >= 600.0, "min width 600");
        for tab in 0..3 {
            d.set_tab(tab);
            let mut controls = vec![Control::Tab(0), Control::Tab(1), Control::Tab(2)];
            if tab == 0 {
                controls.extend([Control::Case, Control::Regex]);
            }
            if tab == 2 {
                controls.extend([
                    Control::Spin(Field::Start, true),
                    Control::Spin(Field::Digits, false),
                ]);
            }
            controls.extend([Control::Rename, Control::Cancel]);
            for c in controls {
                let r = d.control_rect(c);
                assert!(
                    r[0] >= card[0] && r[2] <= card[2] && r[1] >= card[1] && r[3] <= card[3],
                    "{c:?}"
                );
                assert_eq!(d.hit((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0), Some(c));
            }
            let rects = d.edit_rects(1.5);
            for (f, r) in rects {
                assert_eq!(r.is_some(), f.tab() == tab, "{f:?}");
                if let Some(r) = r {
                    let dip = d.field_rect(f).unwrap();
                    assert_eq!(r[0], (dip[0] * 1.5).round() as i32);
                    assert!(dip[3] <= d.info_rect()[1], "EDIT above the info bar");
                }
            }
        }
        // The list is capped at 300 DIP and scrolls.
        let many = (0..40).map(|i| item(&format!("f{i}.txt"), false)).collect();
        let mut d = BatchDialog::new(2, PathBuf::from(r"D:\f"), many);
        d.area = [0.0, 0.0, 1200.0, 1000.0];
        let list = d.list_rect();
        assert_eq!(list[3] - list[1], LIST_MAX);
        d.wheel(-10_000.0);
        assert_eq!(d.scroll, 40.0 * ROW_H - LIST_MAX);
        d.wheel(10_000.0);
        assert_eq!(d.scroll, 0.0);
        // A short window shrinks the list, never the controls.
        d.area = [0.0, 0.0, 1200.0, 560.0];
        assert!(d.list_rect()[3] - d.list_rect()[1] < LIST_MAX);
    }
}
