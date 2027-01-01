//! Lazy shortcut UI. Timer 47 (unused M9.6 slot), one-shot frames only.
//! M9.13: move this time-based category tween to the unified animation clock.
use super::{shortcuts_model::*, *};
use crate::{
    command::{Bindings, Category, CommandEntry, Conflict, KeyChord, RecordOutcome, REGISTRY},
    controls::{Accessibility, ButtonStyle, Role},
    strings::Strings,
    theme::{PaintColor, Palette},
};
use oriel_render::Frame;

pub(super) const TIMER: usize = 47;
#[derive(Clone, Copy)]
enum Action {
    Category(usize),
    Record(&'static str),
    Reset(&'static str),
    Remove(&'static str, usize),
    Replace,
    Cancel,
    Save,
    Discard,
    ResetAll,
    Confirm,
}
struct Button {
    control: Control,
    label: String,
    action: Action,
    rect: [f32; 4],
    visible: bool,
    text: Option<TextLayout>,
    width: f32,
    category: Option<usize>,
}
struct CategoryRow {
    category: Category,
    id: &'static str,
    name: TextKey,
    glyph: u16,
    collapse: Collapse,
    bottom: f32,
    rect: [f32; 4],
    text: Option<TextLayout>,
    icon: Option<TextLayout>,
}
struct Row {
    entry: &'static CommandEntry,
    category: usize,
    name: String,
    data: Accessibility,
    keys: Vec<String>,
    modified: bool,
    rect: [f32; 4],
    badges: Vec<[f32; 4]>,
    key_widths: Vec<f32>,
    main_rect: [f32; 4],
    notice_rect: [f32; 4],
    notice_text_rect: [f32; 4],
    name_text: Option<TextLayout>,
    key_text: Vec<TextLayout>,
    notice: Option<String>,
    notice_text: Option<TextLayout>,
    record: usize,
    reset: usize,
    remove: Vec<usize>,
}
pub(super) struct View {
    pub editor: Editor,
    categories: Vec<CategoryRow>,
    rows: Vec<Row>,
    buttons: Vec<Button>,
    prompt_text: Option<TextLayout>,
    status_text: Option<TextLayout>,
    prompt_rect: [f32; 4],
    tokens: crate::theme::ShortcutTokens,
    cache: Option<(u64, u64, u32, u32, u32)>,
    pub height: f32,
    timer: bool,
    frame: [f32; 4],
    offset: f32,
    tip: Option<usize>,
    needs_reveal: bool,
}
fn category_data(category: Category) -> (&'static str, TextKey, u16) {
    use Category::*;
    match category {
        Navigation => ("navigation", TextKey::Settings_KeysNavigation, 0xe707),
        Edit => ("edit", TextKey::Settings_KeysEdit, 0xe70f),
        Selection => ("selection", TextKey::Settings_KeysSelection, 0xe762),
        View => ("view", TextKey::Settings_KeysView, 0xe7b3),
        Tab => ("tab", TextKey::Shortcuts_Tab, 0xe8a0),
        Window => ("window", TextKey::Shortcuts_Window, 0xe737),
        Help => ("help", TextKey::Settings_KeysHelp, 0xe713),
        QuickLook => ("quickLook", TextKey::Shortcuts_QuickLook, 0xe7b3),
        Workspace => ("workspace", TextKey::Shortcuts_Workspace, 0xe713),
        Shelf => ("shelf", TextKey::Settings_KeysShelf, 0xe713),
        _ => unreachable!("only registry-visible categories"),
    }
}
fn shape(engine: &TextEngine, text: &str, width: f32, size: f32) -> Result<TextLayout> {
    let mut layout = engine.layout_sized(
        &text.encode_utf16().collect::<Vec<_>>(),
        width.max(1.),
        48.,
        TextStyle::Name,
        false,
        Some(size),
    )?;
    layout.set_monochrome();
    Ok(layout)
}
fn opacity(mut color: PaintColor, a: f32) -> PaintColor {
    color.alpha = (f32::from(color.alpha) * a) as u8;
    color
}
fn contains(r: [f32; 4], point: [f32; 2]) -> bool {
    point[0] >= r[0] && point[0] < r[2] && point[1] >= r[1] && point[1] < r[3]
}
/// Why the keys cannot be used just like that, or `None` if they can.
pub(super) fn conflict_text(
    keys: KeyChord,
    conflict: &Conflict,
    strings: &Strings,
) -> Option<String> {
    let text = match conflict {
        Conflict::None => return None,
        Conflict::SystemReserved => strings.fmt(TextKey::Settings_KeysReserved, &[&keys]),
        Conflict::Structural => strings.fmt(TextKey::Settings_KeysStructural, &[&keys]),
        Conflict::AlreadyAssigned { display_name, .. } => {
            let values: [&dyn std::fmt::Display; 2] = [&keys, display_name];
            strings.fmt(TextKey::Settings_KeysConflict, &values)
        }
    };
    Some(text)
}

impl View {
    pub(super) fn uia_elements(
        &self,
        epoch: u32,
        active: bool,
        focus: Option<usize>,
    ) -> Vec<uia::chrome::ElementInfo> {
        use uia::chrome::{ElementInfo, Surface};
        use windows::Win32::UI::Accessibility::*;
        let mut out = Vec::new();
        let pane = crate::workspace::PaneId(epoch);
        let generation = 0;
        if let Some(prompt) = self.editor.prompt {
            let key = match prompt {
                Prompt::ResetAll => TextKey::Settings_KeysResetPrompt,
                Prompt::Discard => TextKey::Settings_KeysDiscardPrompt,
                Prompt::Leave(_) => TextKey::Settings_KeysLeavePrompt,
            };
            let mut e = ElementInfo::new(
                Surface::Settings,
                65534,
                0,
                UIA_WindowControlTypeId,
                language::strings().t(key),
                self.translated(self.prompt_rect, true),
            )
            .parent(Surface::Settings, 3, 0)
            .scoped(pane, generation);
            e.modal = true;
            out.push(e);
        } else {
            out.push(
                ElementInfo::new(
                    Surface::Settings,
                    65533,
                    0,
                    UIA_ListControlTypeId,
                    language::strings().t(Page::Shortcuts.title()),
                    self.frame,
                )
                .parent(Surface::Settings, 3, 0)
                .scoped(pane, generation),
            );
            for (i, row) in self.rows.iter().enumerate() {
                let rect = self.categories[row.category].clip(row.rect);
                if rect[3] <= rect[1] {
                    continue;
                }
                let mut r = self.translated(rect, false);
                if r[3] <= self.frame[1] || r[1] >= self.frame[3] {
                    r = [0.; 4];
                } else {
                    r[1] = r[1].max(self.frame[1]);
                    r[3] = r[3].min(self.frame[3]);
                }
                let recording = self.editor.recording() && self.editor.target == Some(row.entry.id);
                let mut e = ElementInfo::new(
                    Surface::Settings,
                    65535,
                    i as u32 + 1,
                    UIA_ListItemControlTypeId,
                    row.data.name.clone(),
                    r,
                )
                .parent(Surface::Settings, 65533, 0)
                .scoped(pane, generation);
                e.value = Some(row.data.value.clone());
                e.accel = row.keys.join("; ");
                out.push(e);
                if recording {
                    let mut editor = ElementInfo::new(
                        Surface::Settings,
                        65532,
                        i as u32 + 1,
                        UIA_DocumentControlTypeId,
                        row.data.name.clone(),
                        r,
                    )
                    .parent(Surface::Settings, 65535, i as u32 + 1)
                    .scoped(pane, generation);
                    editor.value = Some(row.data.value.clone());
                    editor.focused = active;
                    out.push(editor);
                }
            }
        }
        for (i, button) in self.buttons.iter().enumerate().filter(|(_, b)| b.visible) {
            let mut r = self.translated(self.button_rect(button), self.editor.prompt.is_some());
            if r[3] <= self.frame[1] || r[1] >= self.frame[3] {
                continue;
            }
            r[1] = r[1].max(self.frame[1]);
            r[3] = r[3].min(self.frame[3]);
            let mut e = ElementInfo::new(
                Surface::Settings,
                65536 + i as u32,
                0,
                UIA_ButtonControlTypeId,
                button.control.data().name,
                r,
            )
            .parent(Surface::Settings, 3, 0)
            .scoped(pane, generation);
            e.enabled = button.control.enabled;
            e.focusable = true;
            e.invoke = true;
            e.focused = active && !self.editor.recording() && focus == Some(i);
            e.help = button.control.tooltip_text().into();
            if self.editor.prompt.is_some() {
                e = e.parent(Surface::Settings, 65534, 0);
            }
            if let Action::Category(c) = button.action {
                e.expanded = Some(self.categories[c].collapse.fraction() > 0.);
            }
            out.push(e);
        }
        out
    }
    pub fn new() -> Self {
        let categories: Vec<_> = categories()
            .into_iter()
            .map(|category| {
                let (id, name, glyph) = category_data(category);
                CategoryRow {
                    category,
                    id,
                    name,
                    glyph,
                    collapse: Collapse::default(),
                    bottom: 0.,
                    rect: [0.; 4],
                    text: None,
                    icon: None,
                }
            })
            .collect();
        let rows = categories
            .iter()
            .enumerate()
            .flat_map(|(i, c)| {
                REGISTRY
                    .iter()
                    .filter(move |e| e.settings_visible && e.category == c.category)
                    .map(move |entry| Row {
                        entry,
                        category: i,
                        name: String::new(),
                        data: Accessibility {
                            role: Role::Group,
                            name: String::new(),
                            value: String::new(),
                            enabled: true,
                        },
                        keys: Vec::new(),
                        modified: false,
                        rect: [0.; 4],
                        badges: Vec::new(),
                        key_widths: Vec::new(),
                        main_rect: [0.; 4],
                        notice_rect: [0.; 4],
                        notice_text_rect: [0.; 4],
                        name_text: None,
                        key_text: Vec::new(),
                        notice: None,
                        notice_text: None,
                        record: 0,
                        reset: 0,
                        remove: Vec::new(),
                    })
            })
            .collect();
        let mut view = Self {
            editor: Editor::new((*hub::bindings()).clone(), hub::set_recording_shortcut),
            categories,
            rows,
            buttons: Vec::new(),
            prompt_text: None,
            status_text: None,
            prompt_rect: [0.; 4],
            tokens: crate::theme::palette().shortcut_tokens(),
            cache: None,
            height: 0.,
            timer: false,
            frame: [0.; 4],
            offset: 0.,
            tip: None,
            needs_reveal: false,
        };
        view.rebuild();
        view
    }
    fn button(
        &mut self,
        id: &str,
        label: &str,
        name: &str,
        enabled: bool,
        action: Action,
        category: Option<usize>,
    ) -> usize {
        let mut control = Control::new(id, name, Kind::Button(ButtonStyle::Normal));
        control.enabled = enabled;
        self.buttons.push(Button {
            control,
            label: label.into(),
            action,
            rect: [0.; 4],
            visible: false,
            text: None,
            width: 0.,
            category,
        });
        self.buttons.len() - 1
    }
    pub fn rebuild(&mut self) {
        self.needs_reveal = self.editor.recording();
        let strings = language::strings();
        let t = |key| strings.t(key);
        self.buttons.clear();
        self.prompt_text = None;
        self.status_text = None;
        let changed = self.editor.bindings.changed() && !self.editor.saving;
        let editable = self.editor.editable();
        self.button(
            "shortcuts.resetAll",
            t(TextKey::Settings_KeysResetAll),
            t(TextKey::Settings_KeysResetAll),
            editable,
            Action::ResetAll,
            None,
        );
        self.button(
            "shortcuts.save",
            t(TextKey::Settings_KeysSave),
            t(TextKey::Settings_KeysSave),
            editable && changed,
            Action::Save,
            None,
        );
        self.button(
            "shortcuts.discard",
            t(TextKey::Settings_KeysDiscard),
            t(TextKey::Settings_KeysDiscard),
            editable && changed,
            Action::Discard,
            None,
        );
        for i in 0..self.categories.len() {
            let c = &mut self.categories[i];
            c.text = None;
            c.icon = None;
            let (id, name) = (format!("shortcuts.cat.{}", c.id), t(c.name));
            self.button(&id, name, name, editable, Action::Category(i), Some(i));
        }
        let defaults = Bindings::default();
        for i in 0..self.rows.len() {
            let entry = self.rows[i].entry;
            let name = entry.display_name(strings);
            let keys: Vec<_> = self
                .editor
                .bindings
                .editing
                .keys(entry.id)
                .iter()
                .map(ToString::to_string)
                .collect();
            let modified = self.editor.bindings.editing.keys(entry.id) != defaults.keys(entry.id);
            let cat = Some(self.rows[i].category);
            let record = self.button(
                &format!("shortcuts.{}.record", entry.id),
                t(TextKey::Settings_KeysEditButton),
                &format!("{}, {}", t(TextKey::Settings_KeysRecord), name),
                editable && entry.remappable,
                Action::Record(entry.id),
                cat,
            );
            let reset = self.button(
                &format!("shortcuts.{}.reset", entry.id),
                "↺",
                &format!("{}, {}", t(TextKey::Settings_ShortcutsResetOne), name),
                editable && modified,
                Action::Reset(entry.id),
                cat,
            );
            self.buttons[reset].control.tooltip = t(TextKey::Settings_ShortcutsResetOne).into();
            let remove = keys
                .iter()
                .enumerate()
                .map(|(n, key)| {
                    self.button(
                        &format!("shortcuts.{}.remove:{n}", entry.id),
                        "×",
                        &format!("{} {}, {}", t(TextKey::Settings_KeysRemove), key, name),
                        editable && entry.remappable,
                        Action::Remove(entry.id, n),
                        cat,
                    )
                })
                .collect();
            let notice = if self.editor.target == Some(entry.id) {
                let conflict = self
                    .editor
                    .chord
                    .and_then(|chord| conflict_text(chord, &self.editor.conflict, strings));
                Some(conflict.unwrap_or_else(|| t(TextKey::Settings_KeysWaiting).into()))
            } else if !entry.remappable {
                Some(t(TextKey::Settings_KeysFixed).into())
            } else {
                None
            };
            let row = &mut self.rows[i];
            row.name = name.into();
            let key_names = if keys.is_empty() {
                t(TextKey::Settings_ShortcutsNone).into()
            } else {
                keys.join(", ")
            };
            row.data = Accessibility {
                role: Role::Group,
                name: format!("{name}, {key_names}"),
                value: key_names,
                enabled: editable,
            };
            row.keys = keys;
            row.modified = modified;
            row.record = record;
            row.reset = reset;
            row.remove = remove;
            row.notice = notice;
            row.badges.resize(row.keys.len(), [0.; 4]);
            row.key_widths.clear();
            row.key_widths.resize(row.keys.len(), 0.);
            row.name_text = None;
            row.key_text.clear();
            row.notice_text = None;
        }
        if self.editor.recording() {
            let category = self
                .rows
                .iter()
                .find(|row| Some(row.entry.id) == self.editor.target)
                .map(|row| row.category);
            if self.editor.pending.is_some() {
                self.button(
                    "shortcuts.replace",
                    t(TextKey::Settings_KeysReplace),
                    t(TextKey::Settings_KeysReplace),
                    true,
                    Action::Replace,
                    category,
                );
            }
            self.button(
                "shortcuts.cancel",
                t(TextKey::Settings_KeysCancel),
                t(TextKey::Settings_KeysCancel),
                true,
                Action::Cancel,
                category,
            );
        }
        if let Some(prompt) = self.editor.prompt {
            if matches!(prompt, Prompt::Leave(_)) {
                self.button(
                    "shortcuts.prompt.save",
                    t(TextKey::Settings_KeysSave),
                    t(TextKey::Settings_KeysSave),
                    !self.editor.saving,
                    Action::Save,
                    None,
                );
            }
            self.button(
                "shortcuts.confirm",
                if matches!(prompt, Prompt::ResetAll) {
                    t(TextKey::Settings_KeysResetAll)
                } else {
                    t(TextKey::Settings_KeysDiscard)
                },
                t(TextKey::Settings_KeysConfirm),
                !self.editor.saving,
                Action::Confirm,
                None,
            );
            self.button(
                "shortcuts.cancel",
                t(TextKey::Settings_KeysCancel),
                t(TextKey::Settings_KeysCancel),
                !self.editor.saving,
                Action::Cancel,
                None,
            );
        }
    }
    fn clear_text(&mut self) {
        self.prompt_text = None;
        self.status_text = None;
        for b in &mut self.buttons {
            b.text = None;
            b.width = 0.;
        }
        for c in &mut self.categories {
            c.text = None;
            c.icon = None;
        }
        for r in &mut self.rows {
            r.name_text = None;
            r.key_text.clear();
            r.notice_text = None;
            r.key_widths.fill(0.);
        }
    }
    fn translated(&self, r: [f32; 4], fixed: bool) -> [f32; 4] {
        let y = self.frame[1] - if fixed { 0. } else { self.offset };
        [
            self.frame[0] + r[0],
            y + r[1],
            self.frame[0] + r[2],
            y + r[3],
        ]
    }
    fn button_rect(&self, b: &Button) -> [f32; 4] {
        b.category
            .map_or(b.rect, |cat| self.categories[cat].clip(b.rect))
    }
    pub fn hit(&self, point: [f32; 2]) -> Option<usize> {
        if !contains(self.frame, point) {
            return None;
        }
        self.buttons
            .iter()
            .enumerate()
            .find(|(_, b)| {
                b.visible
                    && (b.control.enabled || !b.control.tooltip.is_empty())
                    && contains(
                        self.translated(self.button_rect(b), self.editor.prompt.is_some()),
                        point,
                    )
            })
            .map(|(i, _)| i)
    }
    pub fn default_focus(&self) -> Option<usize> {
        if self.editor.prompt.is_some() {
            return self
                .buttons
                .iter()
                .rposition(|b| b.control.id == "shortcuts.cancel");
        }
        self.buttons
            .iter()
            .position(|b| b.visible && b.control.enabled)
    }
    pub fn next_focus(&self, current: Option<usize>, reverse: bool) -> Option<usize> {
        let enabled = |&i: &usize| self.buttons[i].visible && self.buttons[i].control.enabled;
        if reverse {
            (0..current.unwrap_or(self.buttons.len()))
                .rev()
                .find(enabled)
        } else {
            (current.map_or(0, |i| i + 1)..self.buttons.len()).find(enabled)
        }
    }
    pub fn running(&self) -> bool {
        self.categories.iter().any(|c| c.collapse.running())
    }
    pub fn recording_rect(&self) -> Option<[f32; 4]> {
        self.rows
            .iter()
            .find(|r| self.editor.target == Some(r.entry.id))
            .map(|r| r.rect)
    }
    pub fn clear_tip(&mut self) {
        self.tip = None;
    }
    pub fn tooltip_rect(&self) -> Option<[f32; 4]> {
        self.tip
            .and_then(|i| self.buttons.get(i))
            .filter(|b| b.visible)
            .map(|b| self.translated(self.button_rect(b), false))
    }
    #[cfg(not(feature = "release"))]
    pub fn accessibility(&self) -> Vec<(String, Accessibility)> {
        self.rows
            .iter()
            .map(|r| (format!("shortcuts.{}", r.entry.id), r.data.clone()))
            .chain(
                self.buttons
                    .iter()
                    .map(|b| (b.control.id.clone(), b.control.data())),
            )
            .collect()
    }
    #[cfg(not(feature = "release"))]
    pub fn focused_id(&self, index: usize) -> String {
        self.buttons
            .get(index)
            .map_or_else(String::new, |b| b.control.id.clone())
    }
    pub fn settle(&mut self) {
        for c in &mut self.categories {
            c.collapse.tick(now_ms(), false);
        }
    }
    pub fn tick(&mut self, animations: bool) {
        for c in &mut self.categories {
            c.collapse.tick(now_ms(), animations);
        }
    }
}

impl State {
    pub(super) fn disabled_shortcut(&self, target: Option<Target>) -> bool {
        let Some(Target::Shortcut(i)) = target else {
            return false;
        };
        self.shortcuts
            .as_ref()
            .and_then(|view| view.buttons.get(i))
            .is_none_or(|button| !button.control.enabled)
    }
}

mod actions;
#[cfg(not(feature = "release"))]
mod hooks;

mod geometry;
mod layout;
mod paint;
#[cfg(test)]
mod tests;
