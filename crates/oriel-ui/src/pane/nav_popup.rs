//! Shared navigation popup model. DIP geometry, no HWND or filesystem access.
use crate::workspace::PaneId;
use std::{path::PathBuf, time::Instant};
pub const ROW_HEIGHT: f32 = 28.0;
pub const PAD: f32 = 4.0;
pub const MAX_VISIBLE: usize = 12;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    HistoryBack,
    HistoryForward,
    Crumb,
    Suggest,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    Loading,
    #[default]
    Ready,
    Empty,
}
#[derive(Clone, Debug)]
pub struct Row {
    pub label: String,
    pub full_path: PathBuf,
    pub icon: Option<u16>,
    pub checked: bool,
    pub enabled: bool,
    pub separator: bool,
    pub history_index: Option<usize>,
}
impl Row {
    pub fn history(label: String, full_path: PathBuf, index: usize) -> Self {
        Self {
            label,
            full_path,
            icon: Some(0xe8b7),
            checked: false,
            enabled: true,
            separator: false,
            history_index: Some(index),
        }
    }
    pub fn current(label: String, full_path: PathBuf) -> Self {
        Self {
            checked: true,
            enabled: false,
            history_index: None,
            ..Self::history(label, full_path, 0)
        }
    }
    pub fn separator() -> Self {
        Self {
            label: String::new(),
            full_path: PathBuf::new(),
            icon: None,
            checked: false,
            enabled: false,
            separator: true,
            history_index: None,
        }
    }
    /// Rows with an icon show a folder, unless a check mark takes its place.
    pub fn shows_folder(&self) -> bool {
        self.icon.is_some() && !self.checked
    }
    pub fn height(&self) -> f32 {
        if self.separator {
            9.
        } else {
            ROW_HEIGHT
        }
    }
}
#[derive(Clone, Copy)]
pub enum Move {
    Up,
    Down,
    Home,
    End,
}
pub fn move_index(rows: &[Row], current: Option<usize>, movement: Move) -> Option<usize> {
    let first = rows.iter().position(|r| r.enabled)?;
    let last = rows.iter().rposition(|r| r.enabled)?;
    Some(match movement {
        Move::Home => first,
        Move::End => last,
        Move::Down => current
            .and_then(|i| (i + 1..rows.len()).find(|&i| rows[i].enabled))
            .unwrap_or(if current.is_some() { last } else { first }),
        Move::Up => current
            .and_then(|i| (0..i).rev().find(|&i| rows[i].enabled))
            .unwrap_or(if current.is_some() { first } else { last }),
    })
}
pub fn place(anchor: [f32; 4], client: [f32; 2], size: [f32; 2]) -> [f32; 4] {
    let [cw, ch] = client.map(|v| v.max(0.));
    let w = size[0].min(cw).max(0.);
    let h = size[1].min(ch).max(0.);
    let x = if anchor[0] + w > cw {
        anchor[2] - w
    } else {
        anchor[0]
    }
    .clamp(0., cw - w);
    let y = if anchor[3] + h > ch {
        anchor[1] - h
    } else {
        anchor[3]
    }
    .clamp(0., ch - h);
    [x, y, x + w, y + h]
}
#[derive(Default)]
pub struct Popup {
    pub kind: Option<Kind>,
    pub pane: Option<PaneId>,
    pub anchor: [f32; 4],
    pub rect: [f32; 4],
    pub rows: Vec<Row>,
    pub hot: Option<usize>,
    pub state: State,
    pub generation: u64,
    pub scroll: f32,
    pub opened_at: Option<Instant>,
    pub painted: bool,
    pub revision: u64,
}
impl Popup {
    pub fn is_open(&self) -> bool {
        self.kind.is_some()
    }
    pub fn open(
        &mut self,
        kind: Kind,
        pane: PaneId,
        anchor: [f32; 4],
        rows: Vec<Row>,
        state: State,
    ) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.kind = Some(kind);
        self.pane = Some(pane);
        self.anchor = anchor;
        self.rows = rows;
        self.state = state;
        self.hot = None;
        self.scroll = 0.;
        self.opened_at = Some(Instant::now());
        self.painted = false;
        self.revision += 1;
        self.generation
    }
    pub fn close(&mut self) -> bool {
        let open = self.kind.take().is_some();
        self.pane = None;
        self.generation = self.generation.wrapping_add(1);
        self.hot = None;
        self.opened_at = None;
        self.rows.clear();
        self.revision += u64::from(open);
        open
    }
    /// A window-owned inbox delivers a worker's generation-tagged rows.
    pub fn deliver(&mut self, generation: u64, rows: Vec<Row>) -> bool {
        if !self.is_open() || generation != self.generation {
            return false;
        }
        self.state = if rows.is_empty() {
            State::Empty
        } else {
            State::Ready
        };
        self.rows = rows;
        self.hot = None;
        self.scroll = 0.;
        self.revision += 1;
        true
    }
    pub fn content_height(&self) -> f32 {
        self.rows.iter().map(Row::height).sum()
    }
    pub fn layout(&mut self, client: [f32; 2]) {
        let height = if self.state == State::Ready {
            self.content_height()
        } else {
            ROW_HEIGHT
        };
        self.rect = place(
            self.anchor,
            client,
            [
                // Suggestions show whole paths: as wide as the address box.
                if self.kind == Some(Kind::Suggest) {
                    (self.anchor[2] - self.anchor[0]).max(320.)
                } else {
                    320.
                },
                (height + 2. * PAD).min(if self.kind == Some(Kind::Suggest) {
                    240.
                } else {
                    MAX_VISIBLE as f32 * ROW_HEIGHT + 2. * PAD
                }),
            ],
        );
        self.scroll_by(0.);
    }
    pub fn row_rect(&self, index: usize) -> Option<[f32; 4]> {
        let row = self.rows.get(index)?;
        let y = self.rect[1] + PAD - self.scroll
            + self.rows[..index].iter().map(Row::height).sum::<f32>();
        Some([self.rect[0] + PAD, y, self.rect[2] - PAD, y + row.height()])
    }
    pub fn hit(&self, point: [f32; 2]) -> Option<usize> {
        if !crate::views::scroll::contains(self.rect, point[0], point[1]) {
            return None;
        }
        self.visible_rows().find_map(|(i, row, r)| {
            (!row.separator && crate::views::scroll::contains(r, point[0], point[1])).then_some(i)
        })
    }
    /// A single walk, with no allocation or quadratic row_rect prefix sums.
    pub fn visible_rows(&self) -> impl Iterator<Item = (usize, &Row, [f32; 4])> {
        self.rows
            .iter()
            .enumerate()
            .scan(self.rect[1] + PAD - self.scroll, move |y, (i, row)| {
                let r = [
                    self.rect[0] + PAD,
                    *y,
                    self.rect[2] - PAD,
                    *y + row.height(),
                ];
                *y = r[3];
                Some((i, row, r))
            })
            .take_while(|(_, _, r)| r[1] < self.rect[3] - PAD)
            .filter(|(_, _, r)| r[3] > self.rect[1] + PAD)
    }
    pub fn scroll_by(&mut self, delta: f32) {
        self.scroll = (self.scroll + delta).clamp(
            0.,
            (self.content_height() - (self.rect[3] - self.rect[1] - 2. * PAD).max(0.)).max(0.),
        );
    }
    pub fn move_hot(&mut self, movement: Move) {
        self.hot = move_index(&self.rows, self.hot, movement);
        if let Some(r) = self.hot.and_then(|i| self.row_rect(i)) {
            if r[1] < self.rect[1] + PAD {
                self.scroll_by(r[1] - self.rect[1] - PAD);
            }
            if r[3] > self.rect[3] - PAD {
                self.scroll_by(r[3] - self.rect[3] + PAD);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn suggestion_popup_respects_the_240_dip_limit() {
        let mut p = Popup::default();
        p.open(
            Kind::Suggest,
            PaneId(1),
            [0., 0., 28., 28.],
            (0..15)
                .map(|i| Row::history(i.to_string(), format!("C:\\{i}").into(), i))
                .collect(),
            State::Ready,
        );
        p.layout([800., 900.]);
        assert!(p.rect[3] - p.rect[1] <= 240.);
    }
    #[test]
    fn suggestion_popup_is_as_wide_as_the_address_box() {
        let mut p = Popup::default();
        let rows = || vec![Row::history("a".into(), "C:\\a".into(), 0)];
        p.open(
            Kind::Suggest,
            PaneId(1),
            [100., 0., 700., 28.],
            rows(),
            State::Ready,
        );
        p.layout([800., 900.]);
        assert_eq!(p.rect[2] - p.rect[0], 600.);
        p.open(
            Kind::Suggest,
            PaneId(1),
            [100., 0., 200., 28.],
            rows(),
            State::Ready,
        );
        p.layout([800., 900.]);
        assert_eq!(p.rect[2] - p.rect[0], 320.);
        p.open(
            Kind::Crumb,
            PaneId(1),
            [100., 0., 700., 28.],
            rows(),
            State::Ready,
        );
        p.layout([800., 900.]);
        assert_eq!(p.rect[2] - p.rect[0], 320.);
    }
    #[test]
    fn placement_flips_left_and_above_and_clips_to_client() {
        assert_eq!(
            place([780., 570., 800., 598.], [800., 600.], [300., 200.]),
            [500., 370., 800., 570.]
        );
        assert_eq!(
            place([10., 10., 30., 38.], [800., 600.], [300., 200.]),
            [10., 38., 310., 238.]
        );
        assert_eq!(
            place([0., 0., 20., 28.], [80., 60.], [300., 200.]),
            [0., 0., 80., 60.]
        );
    }
    #[test]
    fn keyboard_skips_disabled_rows_and_respects_boundaries() {
        let rows = vec![
            Row::current("now".into(), "C:\\now".into()),
            Row::separator(),
            Row::history("a".into(), "C:\\a".into(), 0),
            Row::history("b".into(), "C:\\b".into(), 1),
        ];
        assert_eq!(move_index(&rows, None, Move::Down), Some(2));
        assert_eq!(move_index(&rows, Some(2), Move::Up), Some(2));
        assert_eq!(move_index(&rows, Some(2), Move::End), Some(3));
        assert_eq!(move_index(&rows, Some(3), Move::Home), Some(2));
    }
    #[test]
    fn deliveries_ignore_closed_and_superseded_generations() {
        let mut p = Popup::default();
        let pane = crate::workspace::PaneId(1);
        let old = p.open(Kind::Suggest, pane, [0.; 4], Vec::new(), State::Loading);
        let generation = p.open(Kind::Suggest, pane, [0.; 4], Vec::new(), State::Loading);
        assert!(!p.deliver(old, Vec::new()));
        assert!(p.deliver(generation, Vec::new()));
        assert_eq!(p.state, State::Empty);
        p.close();
        assert!(!p.deliver(generation, Vec::new()));
    }
    #[test]
    fn scrolling_keeps_keyboard_target_inside_small_clients() {
        let mut p = Popup::default();
        let rows = (0..30)
            .map(|i| Row::history(i.to_string(), format!("C:\\{i}").into(), i))
            .collect();
        p.open(
            Kind::HistoryBack,
            PaneId(1),
            [0., 0., 28., 28.],
            rows,
            State::Ready,
        );
        p.layout([240., 160.]);
        p.move_hot(Move::End);
        let r = p.row_rect(29).unwrap();
        assert!(r[1] >= p.rect[1] + PAD && r[3] <= p.rect[3] - PAD);
        assert_eq!(p.hit([r[0] + 1., r[1] + 1.]), Some(29));
        p.move_hot(Move::Home);
        assert_eq!(p.scroll, 0.);
    }
}
