//! The bottom bar: what is in it and where. Drawing and clicks use the same boxes.

use super::{
    layout::{BoxDip, SIDE_PADDING},
    rows::SETTINGS_GLYPH,
};
use crate::strings::Strings;
use oriel_core::{catalogue::Key, view_mode::Metrics};

pub(super) const ICON_FONT: f32 = 16.0;
/// A glyph can be a little wider than its font size.
const ICON_BOX: f32 = 20.0;
const KEYCAP_HEIGHT: f32 = 20.0;

const ITEM_GAP: f32 = 12.0;
/// Between the icon, the label and the key of one item.
const PART_GAP: f32 = 6.0;
/// On both sides of the text on a key.
const KEYCAP_PADDING: f32 = 6.0;
/// Between the background of a hovered item and its content.
const HIT_PADDING: f32 = 4.0;
/// Between that background and the edges of the bar.
const HIT_MARGIN: f32 = 5.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FooterAction {
    OpenSettings,
    OpenMenu,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Side {
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct FooterItem {
    pub action: FooterAction,
    pub side: Side,
    pub icon: Option<char>,
    pub label: Option<&'static str>,
    /// The key that does the same.
    pub keycap: Option<&'static str>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct PlacedFooterItem {
    pub action: FooterAction,
    pub hit_box: BoxDip,
    pub icon_box: Option<BoxDip>,
    pub label_box: Option<BoxDip>,
    pub keycap_box: Option<BoxDip>,
}

pub(super) fn items(strings: &'static Strings, has_results: bool) -> Vec<FooterItem> {
    let settings = FooterItem {
        action: FooterAction::OpenSettings,
        side: Side::Left,
        icon: Some(SETTINGS_GLYPH),
        label: None,
        keycap: None,
    };
    let menu = FooterItem {
        action: FooterAction::OpenMenu,
        side: Side::Right,
        icon: None,
        label: Some(strings.t(Key::SearchWindow_Actions)),
        keycap: Some("→"),
    };
    if has_results {
        vec![settings, menu]
    } else {
        vec![settings]
    }
}

/// `text_width` measures the labels and the keys. The items of each side stay in their order
/// from left to right.
pub(super) fn place(
    bar: BoxDip,
    metrics: Metrics,
    items: &[FooterItem],
    text_width: impl Fn(&str) -> f32,
) -> Vec<PlacedFooterItem> {
    let widths: Vec<_> = items
        .iter()
        .map(|item| PartWidths::new(item, metrics, &text_width))
        .collect();
    let heights = Heights::new(bar, metrics);
    items
        .iter()
        .zip(&widths)
        .zip(left_edges(bar, items, &widths))
        .map(|((item, widths), left)| placed(item.action, widths, &heights, left))
        .collect()
}

/// `None` for a part that the item does not have.
struct PartWidths {
    icon: Option<f32>,
    label: Option<f32>,
    keycap: Option<f32>,
}

impl PartWidths {
    fn new(item: &FooterItem, metrics: Metrics, text_width: &impl Fn(&str) -> f32) -> Self {
        Self {
            icon: item.icon.map(|_| metrics.chrome_font(ICON_BOX)),
            label: item.label.map(text_width),
            keycap: item
                .keycap
                .map(|text| text_width(text) + 2.0 * KEYCAP_PADDING),
        }
    }

    fn total(&self) -> f32 {
        let parts = [self.icon, self.label, self.keycap].into_iter().flatten();
        let gaps = parts.clone().count().saturating_sub(1);
        parts.sum::<f32>() + gaps as f32 * PART_GAP
    }
}

/// Top and bottom edges, which are the same for every item.
struct Heights {
    hit: [f32; 2],
    keycap: [f32; 2],
}

impl Heights {
    fn new([_, top, _, bottom]: BoxDip, metrics: Metrics) -> Self {
        let in_the_middle = |height: f32| {
            let top = (top + bottom - height) / 2.0;
            [top, top + height]
        };
        let hit = (bottom - top - 2.0 * HIT_MARGIN).max(0.0);
        let keycap = metrics.chrome_font(KEYCAP_HEIGHT).min(hit);
        Self {
            hit: in_the_middle(hit),
            keycap: in_the_middle(keycap),
        }
    }
}

/// Where the content of each item starts.
fn left_edges(
    [bar_left, _, bar_right, _]: BoxDip,
    items: &[FooterItem],
    widths: &[PartWidths],
) -> Vec<f32> {
    let width_of_side = |side: Side| {
        let widths = items.iter().zip(widths);
        widths
            .filter(|(item, _)| item.side == side)
            .map(|(_, widths)| widths.total() + ITEM_GAP)
            .sum::<f32>()
            - ITEM_GAP
    };
    let mut next_on_left = bar_left + SIDE_PADDING;
    let mut next_on_right = bar_right - SIDE_PADDING - width_of_side(Side::Right);
    let edges = items.iter().zip(widths).map(|(item, widths)| {
        let next = match item.side {
            Side::Left => &mut next_on_left,
            Side::Right => &mut next_on_right,
        };
        let left = *next;
        *next += widths.total() + ITEM_GAP;
        left
    });
    edges.collect()
}

fn placed(
    action: FooterAction,
    widths: &PartWidths,
    heights: &Heights,
    left: f32,
) -> PlacedFooterItem {
    let mut next = left;
    let mut part = |width: f32, [top, bottom]: [f32; 2]| {
        let part_left = next;
        next += width + PART_GAP;
        [part_left, top, part_left + width, bottom]
    };
    let [hit_top, hit_bottom] = heights.hit;
    PlacedFooterItem {
        action,
        hit_box: [
            left - HIT_PADDING,
            hit_top,
            left + widths.total() + HIT_PADDING,
            hit_bottom,
        ],
        icon_box: widths.icon.map(|width| part(width, heights.hit)),
        label_box: widths.label.map(|width| part(width, heights.hit)),
        keycap_box: widths.keycap.map(|width| part(width, heights.keycap)),
    }
}

pub(super) fn action_at<'a>(
    items: impl IntoIterator<Item = &'a PlacedFooterItem>,
    point: [f32; 2],
) -> Option<FooterAction> {
    let mut items = items.into_iter();
    let item = items.find(|item| contains(item.hit_box, point))?;
    Some(item.action)
}

pub(super) fn contains([left, top, right, bottom]: BoxDip, [x, y]: [f32; 2]) -> bool {
    x >= left && x < right && y >= top && y < bottom
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window::platform::strings;

    const BAR: BoxDip = [0.0, 534.0, 680.0, 574.0];

    fn placed_in_bar(items: &[FooterItem]) -> Vec<PlacedFooterItem> {
        let text_width = |text: &str| text.chars().count() as f32 * 7.0;
        place(BAR, Metrics::default(), items, text_width)
    }

    fn center([left, top, right, bottom]: BoxDip) -> [f32; 2] {
        [(left + right) / 2.0, (top + bottom) / 2.0]
    }

    #[test]
    fn the_menu_is_offered_only_with_results() {
        let actions = |has_results| {
            let items = items(strings(), has_results);
            items.iter().map(|item| item.action).collect::<Vec<_>>()
        };
        assert_eq!(actions(false), [FooterAction::OpenSettings]);
        assert_eq!(
            actions(true),
            [FooterAction::OpenSettings, FooterAction::OpenMenu]
        );
    }

    #[test]
    fn a_click_finds_the_item_below_it() {
        let placed = placed_in_bar(&items(strings(), true));
        for item in &placed {
            assert_eq!(action_at(&placed, center(item.hit_box)), Some(item.action));
        }
        assert_eq!(action_at(&placed, center(BAR)), None);
    }

    #[test]
    fn both_sides_keep_the_margin_and_the_order_of_their_items() {
        let on_right = |label| FooterItem {
            action: FooterAction::OpenMenu,
            side: Side::Right,
            icon: None,
            label: Some(label),
            keycap: Some("→"),
        };
        let list = [
            on_right("All results"),
            items(strings(), false)[0],
            on_right("Actions"),
        ];
        let [all_results, settings, actions] = placed_in_bar(&list).try_into().unwrap();
        assert_eq!(settings.icon_box.unwrap()[0], SIDE_PADDING);
        assert_eq!(actions.keycap_box.unwrap()[2], 680.0 - SIDE_PADDING);
        assert!(settings.hit_box[2] < all_results.hit_box[0]);
        assert!(all_results.hit_box[2] < actions.hit_box[0]);
    }

    #[test]
    fn the_parts_of_an_item_are_beside_each_other_inside_its_hit_box() {
        let placed = placed_in_bar(&items(strings(), true));
        let menu = placed[1];
        let (label, keycap) = (menu.label_box.unwrap(), menu.keycap_box.unwrap());
        assert_eq!(keycap[0] - label[2], PART_GAP);
        for part in [label, keycap] {
            assert!(part[0] > menu.hit_box[0] && part[2] < menu.hit_box[2]);
            assert!(part[1] >= menu.hit_box[1] && part[3] <= menu.hit_box[3]);
        }
    }
}
