//! Settings cards group existing flat controls without changing bindings or Tab order.
use super::{Control, ControlText, Kind, RowStyle};

pub struct CardRow {
    pub controls: Vec<usize>,
    pub label: bool,
    pub description: bool,
    /// Two text boxes side by side.
    pair: bool,
}
impl CardRow {
    pub fn new(controls: Vec<usize>) -> Self {
        Self {
            controls,
            label: true,
            description: true,
            pair: false,
        }
    }
    pub fn buttons(controls: Vec<usize>) -> Self {
        Self {
            controls,
            label: false,
            description: false,
            pair: false,
        }
    }
    pub fn pair(left: usize, right: usize) -> Self {
        Self {
            pair: true,
            ..Self::buttons(vec![left, right])
        }
    }
    pub fn description(mut self) -> Self {
        self.description = true;
        self
    }
}
pub struct Card {
    pub header: usize,
    pub rows: Vec<CardRow>,
    /// Non-interactive ids whose content is presented by the header.
    pub hidden: Vec<usize>,
}
impl Card {
    pub fn new(header: usize) -> Self {
        Self {
            header,
            rows: Vec::new(),
            hidden: Vec::new(),
        }
    }
    pub fn row(mut self, row: CardRow) -> Self {
        self.rows.push(row);
        self
    }
    pub fn hide(mut self, control: usize) -> Self {
        self.hidden.push(control);
        self
    }
}
#[derive(Clone, Copy)]
pub struct ControlSlot {
    pub rect: [f32; 4],
    pub hit: [f32; 4],
    pub group: usize,
    pub visible: bool,
    pub style: RowStyle,
}
pub struct CardBounds {
    pub header: usize,
    pub rect: [f32; 4],
    pub grouped: bool,
}
#[derive(Default)]
pub struct PageLayout {
    pub slots: Vec<ControlSlot>,
    pub cards: Vec<CardBounds>,
    pub dividers: Vec<[f32; 4]>,
    pub height: f32,
}
impl PageLayout {
    /// Button widths are cached text measurements, including horizontal padding.
    pub fn new(
        controls: &[Control],
        groups: &[Card],
        button_widths: &[f32],
        width: f32,
        level: f32,
        density: f32,
    ) -> Self {
        Self::with_text(controls, groups, button_widths, &[], width, level, density)
    }
    pub fn with_text(
        controls: &[Control],
        groups: &[Card],
        button_widths: &[f32],
        text: &[ControlText],
        width: f32,
        level: f32,
        density: f32,
    ) -> Self {
        let content_height = |i: usize, label, description| {
            text.get(i)
                .map_or(0., |t| t.content_height(&controls[i], label, description))
        };
        let mut layout = Self {
            slots: vec![
                ControlSlot {
                    rect: [0.; 4],
                    hit: [0.; 4],
                    group: 0,
                    visible: false,
                    style: RowStyle::default()
                };
                controls.len()
            ],
            ..Self::default()
        };
        let mut owner = vec![None; controls.len()];
        for card in groups {
            for i in std::iter::once(&card.header)
                .chain(&card.hidden)
                .chain(card.rows.iter().flat_map(|r| &r.controls))
            {
                if let Some(owner) = owner.get_mut(*i) {
                    *owner = Some(card.header);
                }
            }
        }
        let mut top = 0.;
        for (i, control) in controls.iter().enumerate() {
            if !control.visible {
                continue;
            }
            if owner[i].is_some_and(|header| header != i) {
                continue;
            }
            let start = top;
            let height = control
                .height(width, level, density)
                .max(content_height(i, true, true));
            let header = [0., top, width, top + height];
            let group = groups.iter().find(|g| g.header == i);
            layout.slots[i] = ControlSlot {
                rect: header,
                hit: header,
                group: i,
                visible: true,
                style: RowStyle {
                    card: group.is_none(),
                    ..RowStyle::default()
                },
            };
            top = header[3];
            if let Some(card) = group {
                let header_slot = layout.slots[i];
                for alias in &card.hidden {
                    if let Some(slot) = layout.slots.get_mut(*alias) {
                        *slot = ControlSlot {
                            visible: false,
                            ..header_slot
                        };
                    }
                }
                for row in &card.rows {
                    if !row
                        .controls
                        .iter()
                        .any(|&i| controls.get(i).is_some_and(|c| c.visible))
                    {
                        continue;
                    }
                    layout
                        .dividers
                        .push([16., top, (width - 16.).max(16.), top + 1.]);
                    top += 1.;
                    let height = row
                        .controls
                        .iter()
                        .filter_map(|&i| controls.get(i))
                        .filter(|c| matches!(c.kind, Kind::ColorBox(_)))
                        .map(|c| c.height(width, level, density))
                        .fold(64. + level * 3. + density, f32::max);
                    // Only the first slot of a shared row draws its label and description.
                    let height =
                        height.max(content_height(row.controls[0], row.label, row.description));
                    let bottom = top + height;
                    if row.pair {
                        layout.place_pair(row, i, width, [top, bottom]);
                        top = bottom;
                        continue;
                    }
                    let mut right = width;
                    let all_buttons = row.controls.iter().all(|&i| {
                        controls
                            .get(i)
                            .is_some_and(|c| matches!(c.kind, Kind::Button(_)))
                    });
                    let button_scale = if all_buttons {
                        let total = row
                            .controls
                            .iter()
                            .map(|&i| button_widths.get(i).copied().unwrap_or(234.).max(1.))
                            .sum::<f32>();
                        ((width - 32. - 8. * row.controls.len().saturating_sub(1) as f32).max(1.)
                            / total.max(1.))
                        .min(1.)
                    } else {
                        1.
                    };
                    for (position, &index) in row.controls.iter().enumerate().rev() {
                        let Some(control) = controls.get(index) else {
                            continue;
                        };
                        let button = matches!(control.kind, Kind::Button(_));
                        let w = (button_widths.get(index).copied().unwrap_or(234.).max(1.)
                            * button_scale)
                            .min((width - 32.).max(1.));
                        let rect = [
                            if button && !(position == 0 && (row.label || row.description)) {
                                (right - w - 32.).max(0.)
                            } else {
                                0.
                            },
                            top,
                            right,
                            bottom,
                        ];
                        let hit = if button {
                            [
                                right - 16. - w,
                                (top + bottom) * 0.5 - 18.,
                                right - 16.,
                                (top + bottom) * 0.5 + 18.,
                            ]
                        } else {
                            [
                                0.,
                                top,
                                right - if row.controls.len() > 1 { 16. } else { 0. },
                                bottom,
                            ]
                        };
                        layout.slots[index] = ControlSlot {
                            rect,
                            hit,
                            group: i,
                            visible: control.visible,
                            style: RowStyle {
                                card: false,
                                label: position == 0 && row.label,
                                description: position == 0 && row.description,
                            },
                        };
                        right -= w + 8.;
                    }
                    top = bottom;
                }
            }
            layout.cards.push(CardBounds {
                header: i,
                rect: [0., start, width, top],
                grouped: group.is_some(),
            });
            top += 12.;
        }
        layout.height = top + 20.;
        layout
    }
    /// The left box has three tenths of the width.
    fn place_pair(&mut self, row: &CardRow, group: usize, width: f32, [top, bottom]: [f32; 2]) {
        // A window can be so narrow that the usual distances leave no room for the boxes.
        let inset = (width * 0.1).min(16.);
        let gap = (width * 0.05).min(8.);
        let split = inset + (width - 2. * inset - gap) * 0.3;
        let bounds = [(inset, split), (split + gap, width - inset)];
        for (&index, (left, right)) in row.controls.iter().zip(bounds) {
            let rect = [left, top, right, bottom];
            self.slots[index] = ControlSlot {
                rect,
                hit: rect,
                group,
                visible: true,
                style: RowStyle {
                    card: false,
                    label: false,
                    description: false,
                },
            };
        }
    }

    /// Keep a full-width introduction followed by two columns of flat cards.
    /// The control vector stays in keyboard order. The caller reshapes text at slot width.
    pub(crate) fn split_columns(&mut self, width: f32) {
        let count = self.cards.len().saturating_sub(1);
        if count < 2 {
            return;
        }
        let split = count.div_ceil(2);
        let column = (width - 12.) * 0.5;
        let mut top = [self.cards[1].rect[1]; 2];
        for (i, card) in self.cards.iter_mut().skip(1).enumerate() {
            let side = usize::from(i >= split);
            let x = side as f32 * (column + 12.);
            let y = top[side];
            let bottom = y + (card.rect[3] - card.rect[1]);
            card.rect = [x, y, x + column, bottom];
            let slot = &mut self.slots[card.header];
            slot.rect = card.rect;
            slot.hit = card.rect;
            top[side] = bottom + 12.;
        }
        self.height = top[0].max(top[1]) + 20.;
    }
    pub fn hit(&self, controls: &[Control], point: [f32; 2]) -> Option<usize> {
        self.slots
            .iter()
            .enumerate()
            .find(|(i, slot)| {
                slot.visible
                    && controls.get(*i).is_some_and(Control::focusable)
                    && point[0] >= slot.hit[0]
                    && point[0] < slot.hit[2]
                    && point[1] >= slot.hit[1]
                    && point[1] < slot.hit[3]
            })
            .map(|(i, _)| i)
    }
}

#[cfg(test)]
mod tests;
