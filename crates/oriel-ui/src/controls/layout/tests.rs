use super::*;
use crate::controls::{next_focus, ButtonStyle, Kind, TextBox};

fn fixture() -> (Vec<Control>, Vec<Card>) {
    let mut controls = vec![
        Control::new("startup", "Startup", Kind::Toggle(false)),
        Control::new("path", "Path", Kind::TextBox(TextBox::new(""))),
        Control::new("pick", "…", Kind::Button(ButtonStyle::Normal)),
        Control::new("view", "View", Kind::Toggle(false)),
        Control::new("backup", "Backup", Kind::Group),
        Control::new("export", "Export…", Kind::Button(ButtonStyle::Normal)),
        Control::new("import", "Import…", Kind::Button(ButtonStyle::Normal)),
    ];
    controls[5].enabled = false;
    controls[6].enabled = false;
    let cards = vec![
        Card::new(0)
            .row(CardRow::new(vec![1, 2]))
            .row(CardRow::new(vec![3])),
        Card::new(4).row(CardRow::buttons(vec![5, 6])),
    ];
    (controls, cards)
}

#[test]
fn subrows_share_a_card_have_dividers_and_disjoint_control_hits_at_two_scales() {
    let (controls, cards) = fixture();
    for (level, density, scale) in [(0., 0., 1.), (5., 12., 2.)] {
        let layout = PageLayout::new(&controls, &cards, &[100.; 7], 700., level, density);
        assert_eq!(layout.cards.len(), 2);
        assert_eq!(layout.dividers.len(), 3);
        for (i, slot) in layout.slots.iter().enumerate() {
            let card = layout
                .cards
                .iter()
                .find(|card| card.header == slot.group)
                .unwrap();
            assert!(
                slot.rect[0] >= card.rect[0] && slot.rect[2] <= card.rect[2],
                "{i}"
            );
            assert!(
                slot.rect[1] >= card.rect[1] && slot.rect[3] <= card.rect[3],
                "{i}"
            );
        }
        for divider in &layout.dividers {
            assert_eq!(divider[3] - divider[1], 1.);
            assert!(layout
                .slots
                .iter()
                .all(|slot| !(slot.hit[1] < divider[1] && slot.hit[3] > divider[3])));
        }
        for i in 0..4 {
            let r = layout.slots[i].hit.map(|v| v * scale);
            let point = [(r[0] + r[2]) * 0.5 / scale, (r[1] + r[3]) * 0.5 / scale];
            assert_eq!(layout.hit(&controls, point), Some(i));
        }
        assert_eq!(layout.slots[1].rect[1], layout.slots[2].rect[1]);
        assert!(layout.slots[1].hit[2] <= layout.slots[2].hit[0]);
        assert!(layout.slots[5].hit[2] < layout.slots[6].hit[0]);
        assert!(!layout.slots[5].style.label && !layout.slots[6].style.label);
    }
}

#[test]
fn grouped_controls_keep_flat_tab_order_and_disabled_rows_cannot_be_hit_or_changed() {
    let (mut controls, cards) = fixture();
    let mut focus = None;
    let mut order = Vec::new();
    for _ in 0..4 {
        focus = next_focus(&controls, focus, false);
        order.push(focus.unwrap());
    }
    assert_eq!(order, [0, 1, 2, 3]);
    controls[1].enabled = false;
    controls[2].enabled = false;
    assert_eq!(next_focus(&controls, Some(0), false), Some(3));
    let layout = PageLayout::new(&controls, &cards, &[100.; 7], 700., 3., 2.);
    for i in [1, 2, 5, 6] {
        let r = layout.slots[i].hit;
        let point = [(r[0] + r[2]) * 0.5, (r[1] + r[3]) * 0.5];
        assert_eq!(layout.hit(&controls, point), None);
        assert!(!controls[i].click(point, layout.slots[i].rect, 0));
    }
}

#[test]
fn pages_without_groups_keep_the_existing_row_geometry() {
    let (controls, _) = fixture();
    let layout = PageLayout::new(&controls, &[], &[], 700., 3., 2.);
    for i in 0..controls.len() {
        assert_eq!(
            layout.slots[i].rect,
            crate::controls::row_rect(&controls, i, 700., 3., 2.)
        );
        assert!(layout.slots[i].style.card);
    }
    assert_eq!(
        layout.height,
        crate::controls::content_height(&controls, 700., 3., 2.)
    );
}

#[test]
fn button_row_can_keep_secondary_text_on_the_left_without_repeating_its_caption() {
    let (controls, _) = fixture();
    let cards = [Card::new(4).row(CardRow::buttons(vec![5]).description())];
    let layout = PageLayout::new(&controls, &cards, &[100.; 7], 700., 3., 2.);
    let slot = layout.slots[5];
    assert_eq!(slot.rect[0], 0.);
    assert!(slot.hit[0] > 500.);
    assert!(!slot.style.label && slot.style.description);
}

#[test]
fn round3_paired_buttons_use_free_card_space_before_truncating() {
    let controls = [
        Control::new("header", "Logs", Kind::Group),
        Control::new(
            "open",
            "Long translated action",
            Kind::Button(ButtonStyle::Normal),
        ),
        Control::new("copy", "Copy", Kind::Button(ButtonStyle::Normal)),
    ];
    let cards = [Card::new(0).row(CardRow::buttons(vec![1, 2]))];
    for width in [700_f32, 300.] {
        let layout = PageLayout::new(&controls, &cards, &[0., 420., 64.], width, 0., 0.);
        let a = layout.slots[1].hit;
        let b = layout.slots[2].hit;
        assert!(a[0] >= 15.99 && b[2] <= width - 15.99 && a[2] < b[0]);
        if width == 700. {
            assert_eq!(a[2] - a[0], 420.);
            assert_eq!(b[2] - b[0], 64.);
        }
    }
}
