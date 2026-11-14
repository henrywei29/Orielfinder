//! View drop-down of the nav bar (03 §1.1 view menu, 03 §15 density / text size)
//! and the Details header menu (03 §5.5 show / hide columns): an in-window
//! overlay in the D2D scene (no extra HWND), styled like the M2 tooltip.
//! Coordinates are DIP. Pure state + layout; actions are applied by the pane.
use crate::{pane::group::GroupBy, strings::Strings, theme, views::details::columns::Column};
use oriel_core::view_mode::{Density, ViewMode};
use oriel_render::{DisplayList, DrawCmd, Frame, TextEngine, TextLayout, TextStyle};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MenuAction {
    View(ViewMode),
    Density(Density),
    /// Text size step: −1 smaller, +1 larger (zoom level 0..5).
    Zoom(i8),
    /// Details header menu: show / hide a column.
    Column(Column),
    /// Details header menu: group by (03 §8).
    GroupBy(GroupBy),
    /// Opens the Action Log page (04 §操作日志视图; before tabs, M3.6).
    ActionLog,
    /// Recycle Bin context menu (04 § 回收站 右键菜单, M3.7).
    Bin(BinAction),
    Home,
    RecycleBin,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinAction {
    Restore,
    Delete,
    OpenLocation,
    Properties,
    Empty,
    Refresh,
}
impl BinAction {
    /// Index into `Strings::bin_menu()`.
    pub fn index(self) -> usize {
        self as usize
    }
    /// Segoe Fluent / MDL2 glyph (legacy map).
    pub fn glyph(self) -> u16 {
        match self {
            BinAction::Restore => 0xE845,
            BinAction::Delete | BinAction::Empty => 0xE74D,
            BinAction::OpenLocation => 0xED25,
            BinAction::Properties => 0xE946,
            BinAction::Refresh => 0xE72C,
        }
    }
    /// A separator goes before this row (spec item / empty-area layouts).
    fn separated(self) -> bool {
        matches!(
            self,
            BinAction::OpenLocation | BinAction::Properties | BinAction::Refresh
        )
    }
}
const BIN_WIDTH: f32 = 240.0;
#[derive(Clone, Copy, Debug, PartialEq)]
enum Row {
    Action(MenuAction),
    /// Index into `Strings::menu()`.
    Header(usize),
    /// Index into `Strings::header_menu()`.
    Title(usize),
    Separator,
}
const WIDTH: f32 = 260.0;
const HEADER_WIDTH: f32 = 220.0;
const ACTION: f32 = 28.0;
const HEADER: f32 = 24.0;
const SEPARATOR: f32 = 9.0;
const PAD: f32 = 4.0;

fn row_height(row: Row) -> f32 {
    match row {
        Row::Action(_) => ACTION,
        Row::Header(_) | Row::Title(_) => HEADER,
        Row::Separator => SEPARATOR,
    }
}
fn menu_height(rows: &[Row]) -> f32 {
    rows.iter().map(|&r| row_height(r)).sum::<f32>() + 2.0 * PAD
}
fn rows() -> Vec<Row> {
    let mut rows: Vec<Row> = [
        ViewMode::MillerColumns,
        ViewMode::Details,
        ViewMode::List,
        ViewMode::IconExtraLarge,
        ViewMode::IconLarge,
        ViewMode::IconMedium,
        ViewMode::IconSmall,
    ]
    .iter()
    .map(|&m| Row::Action(MenuAction::View(m)))
    .collect();
    rows.push(Row::Separator);
    rows.push(Row::Header(0));
    rows.extend(
        Density::ALL
            .iter()
            .map(|&d| Row::Action(MenuAction::Density(d))),
    );
    rows.push(Row::Separator);
    rows.push(Row::Header(4));
    rows.push(Row::Action(MenuAction::Zoom(-1)));
    rows.push(Row::Action(MenuAction::Zoom(1)));
    rows.push(Row::Separator);
    rows.push(Row::Action(MenuAction::Home));
    rows.push(Row::Action(MenuAction::RecycleBin));
    rows.push(Row::Action(MenuAction::ActionLog));
    rows
}

struct Texts {
    labels: Vec<Option<TextLayout>>,
    shortcuts: Vec<Option<TextLayout>>,
    check: Option<TextLayout>,
    /// Bin context menu glyphs, parallel to `rows`.
    glyphs: Vec<Option<TextLayout>>,
}

#[cfg(test)]
mod special_tests {
    use super::*;
    #[test]
    fn special_entries_follow_separator_in_order_and_have_no_view_check() {
        let rows = rows();
        assert_eq!(
            &rows[rows.len() - 4..],
            &[
                Row::Separator,
                Row::Action(MenuAction::Home),
                Row::Action(MenuAction::RecycleBin),
                Row::Action(MenuAction::ActionLog)
            ]
        );
        let mut menu = ViewMenu::default();
        menu.open(
            [0., 0., 800., 30.],
            [800., 900.],
            MenuState {
                mode: ViewMode::Details,
                density: None,
                zoom: 0.,
            },
        );
        menu.step(i32::MAX);
        assert_eq!(menu.current(), Some(MenuAction::ActionLog));
        menu.step(-1);
        assert_eq!(menu.current(), Some(MenuAction::RecycleBin));
        assert!(!menu.checked(menu.hover.unwrap()));
        menu.step(-1);
        assert_eq!(menu.current(), Some(MenuAction::Home));
    }
}

/// State shown by the check marks and the text-size header.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MenuState {
    pub mode: ViewMode,
    pub density: Option<Density>,
    pub zoom: f32,
}

#[derive(Default)]
pub struct ViewMenu {
    open: bool,
    /// The Details header menu (03 §5.5) instead of the view drop-down.
    header: bool,
    /// The Recycle Bin context menu (flags = (false, enabled)).
    bin: bool,
    rows: Vec<(Row, [f32; 4])>,
    /// Header menu rows: (checked, enabled), parallel to `rows`.
    flags: Vec<(bool, bool)>,
    width: f32,
    rect: [f32; 4],
    /// Hovered / keyboard-selected row (always an action row).
    pub hover: Option<usize>,
    state: Option<MenuState>,
    texts: Option<Texts>,
}
impl ViewMenu {
    pub fn is_open(&self) -> bool {
        self.open
    }
    /// The open menu is the Details header menu.
    pub fn is_header(&self) -> bool {
        self.open && self.header
    }
    fn place(&mut self, rows: Vec<Row>, origin: [f32; 2]) {
        let mut top = origin[1] + PAD;
        let x = origin[0];
        self.rows = rows
            .into_iter()
            .map(|row| {
                let h = row_height(row);
                let r = [x + PAD, top, x + self.width - PAD, top + h];
                top += h;
                (row, r)
            })
            .collect();
        self.texts = None;
        self.open = true;
    }
    /// Opens under `anchor` (the view button, DIP), right-aligned, kept in `client`.
    pub fn open(&mut self, anchor: [f32; 4], client: [f32; 2], state: MenuState) {
        let rows = rows();
        self.header = false;
        self.bin = false;
        self.flags.clear();
        self.width = WIDTH;
        let height = menu_height(&rows);
        let x = (anchor[2] - WIDTH).clamp(0.0, (client[0] - WIDTH).max(0.0));
        let y = (anchor[3] + 4.0).min((client[1] - height).max(0.0));
        self.rect = [x, y, x + WIDTH, y + height];
        self.place(rows, [x, y]);
        self.hover = self
            .rows
            .iter()
            .position(|(row, _)| *row == Row::Action(MenuAction::View(state.mode)));
        self.state = None;
        self.set_state(state);
    }
    /// Details header menu at the pointer (DIP), kept inside `client`:
    /// `columns` = (column, checked, enabled) from `Preferences::menu_columns`,
    /// then the group-by choices with `group` checked.
    pub fn open_header(
        &mut self,
        at: [f32; 2],
        client: [f32; 2],
        columns: &[(Column, bool, bool)],
        group: GroupBy,
    ) {
        let mut rows = vec![Row::Title(0)];
        self.flags = vec![(false, false)];
        for &(column, checked, enabled) in columns {
            rows.push(Row::Action(MenuAction::Column(column)));
            self.flags.push((checked, enabled));
        }
        rows.push(Row::Separator);
        rows.push(Row::Title(1));
        self.flags.extend([(false, false), (false, false)]);
        for g in GroupBy::ALL {
            rows.push(Row::Action(MenuAction::GroupBy(g)));
            self.flags.push((g == group, true));
        }
        self.header = true;
        self.bin = false;
        self.width = HEADER_WIDTH;
        let height = menu_height(&rows);
        let x = at[0].clamp(0.0, (client[0] - HEADER_WIDTH).max(0.0));
        let y = at[1].clamp(0.0, (client[1] - height).max(0.0));
        self.rect = [x, y, x + HEADER_WIDTH, y + height];
        self.place(rows, [x, y]);
        self.hover = None;
        self.state = None;
    }
    /// Recycle Bin context menu at the pointer (DIP), kept inside `client`;
    /// `rows` = (action, enabled) in order, separators inserted per spec.
    pub fn open_bin(&mut self, rows: &[(BinAction, bool)], at: [f32; 2], client: [f32; 2]) {
        let mut list = Vec::new();
        self.flags.clear();
        for &(action, enabled) in rows {
            if action.separated() && !list.is_empty() {
                list.push(Row::Separator);
                self.flags.push((false, false));
            }
            list.push(Row::Action(MenuAction::Bin(action)));
            self.flags.push((false, enabled));
        }
        self.header = true;
        self.bin = true;
        self.width = BIN_WIDTH;
        let height = menu_height(&list);
        let x = at[0].clamp(0.0, (client[0] - BIN_WIDTH).max(0.0));
        let y = at[1].clamp(0.0, (client[1] - height).max(0.0));
        self.rect = [x, y, x + BIN_WIDTH, y + height];
        self.place(list, [x, y]);
        self.hover = None;
        self.state = None;
    }
    /// The open menu is the Recycle Bin context menu.
    pub fn is_bin(&self) -> bool {
        self.open && self.bin
    }
    pub fn close(&mut self) {
        self.open = false;
        self.hover = None;
    }
    fn enabled(&self, index: usize) -> bool {
        matches!(self.rows[index].0, Row::Action(_)) && self.flags.get(index).is_none_or(|f| f.1)
    }
    /// Updates check marks / the text-size header (rebuilds texts on change).
    pub fn set_state(&mut self, state: MenuState) {
        if self.state != Some(state) {
            self.state = Some(state);
            self.texts = None;
        }
    }
    pub fn rect(&self) -> [f32; 4] {
        self.rect
    }
    fn action_at(&self, x: f32, y: f32) -> Option<usize> {
        self.rows
            .iter()
            .position(|(_, r)| x >= r[0] && x < r[2] && y >= r[1] && y < r[3])
            .filter(|&i| self.enabled(i))
    }
    /// Pointer hover; returns true when a repaint is needed.
    pub fn hover(&mut self, x: f32, y: f32) -> bool {
        if !self.open {
            return false;
        }
        let hover = self.action_at(x, y);
        let inside = x >= self.rect[0] && x < self.rect[2] && y >= self.rect[1] && y < self.rect[3];
        if hover.is_none() && inside {
            return false;
        }
        std::mem::replace(&mut self.hover, hover) != hover
    }
    /// A press: the action under the pointer, or None (press outside / on a header).
    pub fn press(&mut self, x: f32, y: f32) -> Option<MenuAction> {
        self.action_at(x, y).map(|i| self.action(i))
    }
    fn action(&self, index: usize) -> MenuAction {
        match self.rows[index].0 {
            Row::Action(a) => a,
            _ => MenuAction::Zoom(0),
        }
    }
    /// Keyboard: moves the highlight among action rows (Up / Down wrap, Home / End).
    pub fn step(&mut self, delta: i32) {
        let actions: Vec<usize> = (0..self.rows.len()).filter(|&i| self.enabled(i)).collect();
        if actions.is_empty() {
            return;
        }
        let current = self
            .hover
            .and_then(|h| actions.iter().position(|&i| i == h));
        let n = actions.len() as i32;
        let next = match (delta, current) {
            (i32::MIN, _) => 0,
            (i32::MAX, _) => n - 1,
            (d, Some(c)) => (c as i32 + d).rem_euclid(n),
            (d, None) => {
                if d < 0 {
                    n - 1
                } else {
                    0
                }
            }
        };
        self.hover = Some(actions[next as usize]);
    }
    /// The highlighted action (Enter / Space).
    pub fn current(&self) -> Option<MenuAction> {
        self.hover.map(|i| self.action(i))
    }
    pub fn prepare(&mut self, engine: &TextEngine, strings: &Strings) -> windows::core::Result<()> {
        if !self.open || self.texts.is_some() || (!self.header && self.state.is_none()) {
            return Ok(());
        }
        let zoom = self.state.map_or(0.0, |s| s.zoom);
        let menu = strings.menu();
        let titles = strings.header_menu();
        let wide = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        let mut labels = Vec::with_capacity(self.rows.len());
        let mut shortcuts = Vec::with_capacity(self.rows.len());
        for (row, _) in &self.rows {
            let (label, shortcut): (Option<String>, Option<&str>) = match row {
                Row::Action(MenuAction::View(m)) => {
                    (Some(strings.view_name(*m).into()), Some(m.shortcut_text()))
                }
                Row::Action(MenuAction::Density(d)) => (
                    Some(
                        match d {
                            Density::Compact => menu[1],
                            Density::Comfortable => menu[2],
                            Density::Spacious => menu[3],
                        }
                        .into(),
                    ),
                    None,
                ),
                Row::Action(MenuAction::Zoom(step)) => (
                    Some(if *step < 0 { menu[5] } else { menu[6] }.into()),
                    Some(if *step < 0 { "−" } else { "+" }),
                ),
                Row::Action(MenuAction::Column(c)) => {
                    (Some(strings.headers[c.index()].into()), None)
                }
                Row::Action(MenuAction::ActionLog) => (Some(strings.log_title().into()), None),
                Row::Action(MenuAction::Bin(a)) => {
                    (Some(strings.bin_menu()[a.index()].into()), None)
                }
                Row::Action(MenuAction::Home) => {
                    (Some(strings.view_name(ViewMode::Home).into()), None)
                }
                Row::Action(MenuAction::RecycleBin) => {
                    (Some(strings.view_name(ViewMode::RecycleBin).into()), None)
                }
                Row::Action(MenuAction::GroupBy(g)) => {
                    let i = GroupBy::ALL.iter().position(|x| x == g).unwrap_or(0);
                    (Some(strings.group_by()[i].into()), None)
                }
                Row::Header(i) if *i == 4 => {
                    (Some(format!("{}  {}", menu[4], zoom.round() as i32)), None)
                }
                Row::Header(i) => (Some(menu[*i].into()), None),
                Row::Title(i) => (Some(titles[*i].into()), None),
                Row::Separator => (None, None),
            };
            let style = if matches!(row, Row::Header(_) | Row::Title(_)) {
                TextStyle::Header
            } else {
                TextStyle::Name
            };
            labels.push(match label {
                Some(l) => {
                    Some(engine.layout(&wide(&l), self.width - 100.0, ACTION, style, false)?)
                }
                None => None,
            });
            shortcuts.push(match shortcut.filter(|s| !s.is_empty()) {
                Some(s) => {
                    Some(engine.layout(&wide(s), 80.0, ACTION, TextStyle::Secondary, true)?)
                }
                None => None,
            });
        }
        let check = Some(engine.layout(&[0xE73E], 20.0, ACTION, TextStyle::Icon, false)?);
        let mut glyphs = Vec::with_capacity(self.rows.len());
        for (row, _) in &self.rows {
            glyphs.push(match row {
                Row::Action(MenuAction::Bin(a)) => Some(engine.layout_sized(
                    &[a.glyph()],
                    20.0,
                    ACTION,
                    TextStyle::Icon,
                    false,
                    Some(14.0),
                )?),
                _ => None,
            });
        }
        self.texts = Some(Texts {
            labels,
            shortcuts,
            check,
            glyphs,
        });
        Ok(())
    }
    fn checked(&self, index: usize) -> bool {
        let row = self.rows[index].0;
        if self.header {
            return self.flags.get(index).is_some_and(|f| f.0);
        }
        let Some(state) = self.state else {
            return false;
        };
        match row {
            Row::Action(MenuAction::View(m)) => m == state.mode,
            Row::Action(MenuAction::Density(d)) => Some(d) == state.density,
            _ => false,
        }
    }
    pub fn draw(&self, frame: &Frame<'_>) {
        if !self.open {
            return;
        }
        let Some(texts) = &self.texts else {
            return;
        };
        frame.display_list(&DisplayList(vec![DrawCmd::FillRoundedRect {
            rect: self.rect,
            radius: 8.0,
            color: theme::SURFACE,
        }]));
        frame.outline(self.rect, theme::BORDER);
        for (i, (row, r)) in self.rows.iter().enumerate() {
            match row {
                Row::Separator => {
                    let y = (r[1] + r[3]) * 0.5;
                    frame.line([r[0] + 4.0, y], [r[2] - 4.0, y], theme::BORDER);
                    continue;
                }
                Row::Action(_) if self.hover == Some(i) => {
                    frame.display_list(&DisplayList(vec![DrawCmd::FillRoundedRect {
                        rect: *r,
                        radius: 4.0,
                        color: theme::HOVER,
                    }]));
                }
                _ => {}
            }
            if let Some(glyph) = texts.glyphs.get(i).and_then(Option::as_ref) {
                frame.text_layout(
                    glyph,
                    [r[0] + 6.0, r[1], r[0] + 26.0, r[3]],
                    if self.enabled(i) {
                        theme::TEXT
                    } else {
                        0xA4A4AA
                    },
                    1.0,
                );
            }
            if self.checked(i) {
                if let Some(check) = &texts.check {
                    frame.text_layout(
                        check,
                        [r[0] + 6.0, r[1], r[0] + 26.0, r[3]],
                        theme::TEXT,
                        1.0,
                    );
                }
            }
            let title = matches!(row, Row::Header(_) | Row::Title(_));
            let left = if title { r[0] + 8.0 } else { r[0] + 30.0 };
            if let Some(label) = texts.labels.get(i).and_then(Option::as_ref) {
                let color = if title {
                    0x62626A
                } else if !self.enabled(i) {
                    0xA4A4AA
                } else {
                    theme::TEXT
                };
                frame.text_layout(label, [left, r[1], r[2] - 84.0, r[3]], color, 1.0);
            }
            if let Some(shortcut) = texts.shortcuts.get(i).and_then(Option::as_ref) {
                frame.text_layout(
                    shortcut,
                    [r[2] - 88.0, r[1], r[2] - 8.0, r[3]],
                    0x62626A,
                    1.0,
                );
            }
        }
    }
}
