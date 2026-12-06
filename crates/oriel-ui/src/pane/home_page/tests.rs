use super::*;
use crate::strings::{EN, ZH};
use oriel_shell::home::QuickFolder;
fn drive(letter: char, kind: DriveKind) -> DriveInfo {
    DriveInfo {
        root: format!("{letter}:\\").into(),
        letter,
        kind,
        label: String::new(),
        unc: None,
        total: None,
        free: None,
    }
}
fn page() -> HomePage {
    let mut p = HomePage::default();
    p.data.drives = vec![
        drive('C', DriveKind::Fixed),
        drive('D', DriveKind::Removable),
        drive('Z', DriveKind::Network),
    ];
    p.data.favorites = (0..5)
        .map(|i| QuickFolder {
            name: format!("F{i}"),
            path: format!("D:\\F{i}").into(),
        })
        .collect();
    p.layout([0., 0., 600., 300.], 96, Metrics::new(0., 0.));
    p
}

#[test]
fn shared_favorites_drive_card_order_names_colors_and_icon_repaint() {
    use oriel_shell::quick_access::KnownFolder;
    use std::sync::Arc;

    let mut shared = crate::window::favorites::View::default();
    shared.items = Arc::new(vec![
        QuickFolder {
            path: r"D:\Custom".into(),
            name: "Project".into(),
        },
        QuickFolder {
            path: r"D:\Redirected".into(),
            name: "Shell label".into(),
        },
    ]);
    shared.known = Arc::new(vec![(KnownFolder::Downloads, r"d:\redirected".into())]);
    let mut page = HomePage::default();
    assert!(page.sync_favorites(shared.clone()));
    page.layout([0., 0., 600., 300.], 96, Metrics::new(0., 0.));
    assert_eq!(page.cards.len(), 2);
    for (card, folder) in page.cards.iter().zip(shared.items.iter()) {
        assert_eq!(card.section(), SectionKind::Favorites);
        assert_eq!(card.path, folder.path);
    }
    assert_eq!(
        page.favorite_style(&page.cards[0], &ZH),
        ("Project", 0xffc857)
    );
    assert_eq!(
        page.favorite_style(&page.cards[1], &EN),
        ("Downloads", 0xffa066)
    );
    assert_eq!(page.favorite_style(&page.cards[1], &ZH), ("下载", 0xffa066));
    assert!(!page.sync_favorites(shared.clone()));
    Arc::make_mut(&mut shared.icons).insert(
        shared.items[0].path.clone(),
        Some(oriel_shell::IconBitmap {
            width: 1,
            height: 1,
            stride: 4,
            pixels: vec![255; 4].into(),
        }),
    );
    assert!(page.sync_favorites(shared));
}
#[test]
fn layout_wraps_at_both_dpis_and_hides_only_optional_sections() {
    let mut p = page();
    assert_eq!(
        p.sections.iter().map(|s| s.kind).collect::<Vec<_>>(),
        [
            SectionKind::Devices,
            SectionKind::Network,
            SectionKind::Favorites
        ]
    );
    assert_eq!(p.cards[0].rect, [32., 56., 252., 136.]);
    assert_eq!(p.cards[1].rect, [260., 56., 480., 136.]);
    let cards = p.cards.iter().map(|c| c.rect).collect::<Vec<_>>();
    p.layout([0., 0., 900., 450.], 144, Metrics::new(0., 0.));
    assert_eq!(cards, p.cards.iter().map(|c| c.rect).collect::<Vec<_>>());
    p.layout([0., 0., 400., 300.], 96, Metrics::new(0., 0.));
    assert_eq!(p.cards[1].rect[1], 144.);
    let mut empty = HomePage::default();
    empty.layout([0., 0., 600., 300.], 96, Metrics::new(0., 0.));
    assert_eq!(empty.sections.len(), 2);
    assert!(empty.cards.is_empty());
}
#[test]
fn keyboard_crosses_rows_and_sections_and_scrolls_focus_into_view() {
    let mut p = page();
    p.key(0x28);
    assert_eq!(p.focus, Some(0));
    p.key(0x27);
    assert_eq!(p.focus, Some(1));
    p.key(0x28);
    assert_eq!(p.focus, Some(2));
    p.key(0x28);
    assert_eq!(p.focus, Some(3));
    p.key(0x23);
    assert_eq!(p.focus, Some(7));
    assert!(p.scroll > 0.);
    let r = p.screen_rect(7);
    assert!(r[1] >= p.rect[1] && r[3] <= p.rect[3]);
    assert_eq!(p.hit(r[0] + 2., r[1] + 2.), Some(7));
    assert_eq!(p.key(13), Some(p.cards[7].path.clone()));
    assert_eq!(p.key(32), Some(p.cards[7].path.clone()));
    p.key(0x24);
    assert_eq!(p.focus, Some(0));
    assert_eq!(p.scroll, 0.);
    p.key(0x22);
    assert!(p.focus.unwrap() > 0);
    p.key(0x21);
    assert_eq!(p.focus, Some(0));
    p.scroll = 10000.;
    p.clamp_scroll();
    assert_eq!(p.scroll, p.max_scroll());
    assert_eq!(p.hit(0., 0.), None);
}
#[test]
fn drive_formatting_sizes_and_usage_visibility() {
    let mut d = drive('C', DriveKind::Fixed);
    assert_eq!(drive_name(&d, &EN), "Local Disk (C:)");
    assert_eq!(drive_name(&d, &ZH), "本地磁盘 (C:)");
    d.label = "Work".into();
    assert_eq!(drive_name(&d, &EN), "Work (C:)");
    assert_eq!(size_text(&d, &EN), None);
    d.free = Some(1024_u64.pow(3));
    d.total = Some(2 * 1024_u64.pow(3));
    assert_eq!(size_text(&d, &EN).as_deref(), Some("1.0 GB free of 2.0 GB"));
    assert_eq!(
        size_text(&d, &ZH).as_deref(),
        Some("可用 1.0 GB，共 2.0 GB")
    );
    assert_eq!(usage(&d, SectionKind::Devices), Some(50.));
    d.kind = DriveKind::Network;
    d.letter = 'Z';
    d.unc = Some("\\\\server\\share".into());
    assert_eq!(drive_name(&d, &EN), "share (\\\\server\\share) (Z:)");
    assert_eq!(usage(&d, SectionKind::Network), None);
}
#[test]
fn hover_curve_press_single_owner_and_immediate_clear() {
    let mut h = Hover::default();
    h.point(Some(0), 0.);
    assert_eq!(h.value, 0.);
    h.tick(75.);
    assert!((h.value - 0.875).abs() < 0.0001);
    h.tick(150.);
    assert_eq!(h.value, 1.);
    assert!(!h.animating());
    h.press(Some(0), 150.);
    h.tick(300.);
    assert_eq!(h.value, 0.55);
    h.point(Some(1), 300.);
    assert_eq!(h.shadow, Some(1));
    assert_eq!(h.value, 0.);
    h.press(None, 310.);
    assert_eq!(h.shadow, None);
    assert_eq!(h.value, 0.);
    h.point(Some(2), 400.);
    h.tick(550.);
    h.point(None, 550.);
    h.tick(700.);
    assert_eq!(h.shadow, None);
    assert_eq!(h.value, 0.);
    h.point(Some(1), 800.);
    h.clear();
    assert!(!h.animating());
    assert_eq!(h.hovered, None);
    let hc = card_colors(Some(0xffffff), true);
    assert!(!hc.shadow);
    assert_eq!(hc.border, 0xffffff);
    assert_eq!(hc.focus, 0xffffff);
}

#[test]
fn only_release_on_pressed_card_activates_and_resize_clamps_scroll() {
    let mut h = Hover::default();
    h.press(Some(0), 0.);
    assert_eq!(h.release(Some(1), 10.), None);
    h.press(Some(1), 20.);
    assert_eq!(h.release(Some(1), 30.), Some(1));
    h.press(Some(1), 40.);
    assert_eq!(h.release(None, 50.), None);
    let mut p = page();
    p.key(0x23);
    assert!(p.scroll > 0.);
    p.layout([0., 0., 1200., 1000.], 96, Metrics::new(4., 5.));
    assert_eq!(p.scroll, 0.);
    assert_eq!(p.cards[0].rect[2] - p.cards[0].rect[0], 220.);
    assert_eq!(p.cards[1].rect[0] - p.cards[0].rect[2], 12.);
}

#[test]
fn wheel_at_boundary_keeps_hover_until_content_actually_moves() {
    let mut p = page();
    p.hover.point(Some(0), 0.);
    p.hover.tick(150.);
    assert!(!p.wheel(120, 3));
    assert_eq!(p.hover.hovered, Some(0));
    assert_eq!(p.hover.shadow, Some(0));
    assert_eq!(p.hover.value, 1.);
    assert!(p.wheel(-120, 3));
    assert_eq!(p.hover.shadow, None);
}
#[test]
fn data_events_update_progressively_and_drop_stale_generations() {
    let mut p = HomePage {
        generation: 2,
        ..Default::default()
    };
    assert!(!p.apply(HomeEvent::Drives {
        generation: 1,
        drives: vec![drive('C', DriveKind::Fixed)],
        complete: false,
        cloud: vec![]
    }));
    assert!(p.data.drives.is_empty());
    assert!(p.apply(HomeEvent::Drives {
        generation: 2,
        drives: vec![drive('C', DriveKind::Fixed)],
        complete: false,
        cloud: vec![]
    }));
    assert_eq!(p.data.drives.len(), 1);
    let mut d = drive('C', DriveKind::Fixed);
    d.label = "New".into();
    p.apply(HomeEvent::Drives {
        generation: 2,
        drives: vec![d],
        complete: true,
        cloud: vec![],
    });
    assert_eq!(p.data.drives[0].label, "New");
    p.apply(HomeEvent::Favorites {
        generation: 2,
        favorites: vec![QuickFolder {
            path: "D:\\F".into(),
            name: "F".into(),
        }],
        source: FavoritesSource::QuickAccess,
    });
    assert_eq!(p.data.favorites.len(), 1);
}

#[test]
fn prepared_texts_are_reused_during_hover_and_scroll_and_sections_include_cloud() {
    let engine = TextEngine::new().unwrap();
    let mut p = page();
    p.data.cloud = vec![drive('X', DriveKind::Other)];
    p.geometry_dirty = true;
    p.layout([0., 0., 600., 300.], 96, Metrics::new(0., 0.));
    assert_eq!(
        p.sections.iter().map(|s| s.kind).collect::<Vec<_>>(),
        [
            SectionKind::Devices,
            SectionKind::Cloud,
            SectionKind::Network,
            SectionKind::Favorites
        ]
    );
    p.prepare(&engine, &EN).unwrap();
    let text = std::ptr::from_ref(&p.texts.as_ref().unwrap().cards[0].name);
    p.hover.point(Some(0), 0.);
    p.hover.tick(75.);
    p.wheel(-120, 3);
    p.prepare(&engine, &EN).unwrap();
    assert_eq!(
        std::ptr::from_ref(&p.texts.as_ref().unwrap().cards[0].name),
        text
    );
    p.layout([0., 0., 600., 300.], 96, Metrics::new(4., 0.));
    p.prepare(&engine, &EN).unwrap();
    assert_eq!(
        std::ptr::from_ref(&p.texts.as_ref().unwrap().cards[0].name),
        text
    );
    assert!(!card_colors(Some(1), false).shadow);
    assert_eq!(
        card_colors(Some(1), false).border,
        theme::palette().text_primary.rgb
    );
    assert_eq!(card_colors(None, true).focus, theme::palette().accent.rgb);
}
