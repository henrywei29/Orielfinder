//! View drop-down of the nav bar (03 §1.1 view menu, 03 §15 density / text size):
//! an in-window overlay in the D2D scene (no extra HWND), styled like the M2
//! tooltip. Coordinates are DIP. Pure state + layout; actions are applied by the pane.
use crate::{strings::Strings, theme};
use oriel_core::view_mode::{Density, ViewMode};
use oriel_render::{DisplayList, DrawCmd, Frame, TextEngine, TextLayout, TextStyle};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MenuAction {
    View(ViewMode),
    Density(Density),
    /// Text size step: −1 smaller, +1 larger (zoom level 0..5).
    Zoom(i8),
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Row {
    Action(MenuAction),
    /// Index into `Strings::menu()`.
    Header(usize),
    Separator,
}
const WIDTH: f32 = 260.0;
const ACTION: f32 = 28.0;
const HEADER: f32 = 24.0;
const SEPARATOR: f32 = 9.0;
const PAD: f32 = 4.0;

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
    rows
}

struct Texts {
    labels: Vec<Option<TextLayout>>,
    shortcuts: Vec<Option<TextLayout>>,
    check: Option<TextLayout>,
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
    rows: Vec<(Row, [f32; 4])>,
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
    /// Opens under `anchor` (the view button, DIP), right-aligned, kept in `client`.
    pub fn open(&mut self, anchor: [f32; 4], client: [f32; 2], state: MenuState) {
        let rows = rows();
        let height: f32 = rows
            .iter()
            .map(|r| match r {
                Row::Action(_) => ACTION,
                Row::Header(_) => HEADER,
                Row::Separator => SEPARATOR,
            })
            .sum::<f32>()
            + 2.0 * PAD;
        let x = (anchor[2] - WIDTH).clamp(0.0, (client[0] - WIDTH).max(0.0));
        let y = (anchor[3] + 4.0).min((client[1] - height).max(0.0));
        self.rect = [x, y, x + WIDTH, y + height];
        let mut top = y + PAD;
        self.rows = rows
            .into_iter()
            .map(|row| {
                let h = match row {
                    Row::Action(_) => ACTION,
                    Row::Header(_) => HEADER,
                    Row::Separator => SEPARATOR,
                };
                let r = [x + PAD, top, x + WIDTH - PAD, top + h];
                top += h;
                (row, r)
            })
            .collect();
        self.hover = self
            .rows
            .iter()
            .position(|(row, _)| *row == Row::Action(MenuAction::View(state.mode)));
        self.set_state(state);
        self.open = true;
    }
    pub fn close(&mut self) {
        self.open = false;
        self.hover = None;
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
        self.rows.iter().position(|(row, r)| {
            matches!(row, Row::Action(_)) && x >= r[0] && x < r[2] && y >= r[1] && y < r[3]
        })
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
        let actions: Vec<usize> = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, (row, _))| matches!(row, Row::Action(_)))
            .map(|(i, _)| i)
            .collect();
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
        if !self.open || self.texts.is_some() {
            return Ok(());
        }
        let Some(state) = self.state else {
            return Ok(());
        };
        let menu = strings.menu();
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
                Row::Header(i) if *i == 4 => (
                    Some(format!("{}  {}", menu[4], state.zoom.round() as i32)),
                    None,
                ),
                Row::Header(i) => (Some(menu[*i].into()), None),
                Row::Separator => (None, None),
            };
            let style = if matches!(row, Row::Header(_)) {
                TextStyle::Header
            } else {
                TextStyle::Name
            };
            labels.push(match label {
                Some(l) => Some(engine.layout(&wide(&l), WIDTH - 100.0, ACTION, style, false)?),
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
        self.texts = Some(Texts {
            labels,
            shortcuts,
            check,
        });
        Ok(())
    }
    fn checked(&self, row: Row) -> bool {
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
            if self.checked(*row) {
                if let Some(check) = &texts.check {
                    frame.text_layout(
                        check,
                        [r[0] + 6.0, r[1], r[0] + 26.0, r[3]],
                        theme::TEXT,
                        1.0,
                    );
                }
            }
            let left = if matches!(row, Row::Header(_)) {
                r[0] + 8.0
            } else {
                r[0] + 30.0
            };
            if let Some(label) = texts.labels.get(i).and_then(Option::as_ref) {
                let color = if matches!(row, Row::Header(_)) {
                    0x62626A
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
