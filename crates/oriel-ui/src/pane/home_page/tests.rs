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
fn recent_layout_counts_hits_names_and_empty_geometry() {
    use oriel_core::settings::{Settings, SettingsStore};
    assert_eq!(
        recent_name(std::path::Path::new(r"\\server\share\")),
        "share"
    );
    assert_eq!(recent_name(std::path::Path::new(r"D:\")), "D:");
    for dpi in [96, 144, 192] {
        for width in [230., 450., 1000.] {
            for zoom in [0., 6.] {
                let scale = dpi as f32 / 96.;
                let rect = [0., 0., width * scale, 300. * scale];
                let metrics = Metrics::new(zoom, 2.);
                let mut p = page();
                p.layout(rect, dpi, metrics);
                let geometry = |p: &HomePage| {
                    (
                        p.sections
                            .iter()
                            .map(|s| (s.kind, s.rect))
                            .collect::<Vec<_>>(),
                        p.cards
                            .iter()
                            .map(|c| (c.section, c.rect, c.path.clone()))
                            .collect::<Vec<_>>(),
                        p.content_bottom,
                        p.max_scroll(),
                    )
                };
                let original = geometry(&p);
                let store = SettingsStore::new(&Settings::default(), PathBuf::new());
                for n in [0, 1, 20, 40] {
                    for i in store.recent_folders().len()..n {
                        store.note_recent_folder(&PathBuf::from(format!(r"D:\{i}\Same")));
                    }
                    p.sync_recent(&store);
                    assert!(!p.sync_recent(&store));
                    p.layout(rect, dpi, metrics);
                    assert_eq!(p.cards.len(), 8 + n.min(20));
                    if n == 0 {
                        assert_eq!(geometry(&p), original);
                        continue;
                    }
                    assert_eq!(p.sections.last().unwrap().kind, SectionKind::Recent);
                    assert_eq!(geometry(&p).0[..original.0.len()], original.0);
                    assert_eq!(geometry(&p).1[..8], original.1);
                    for (i, c) in p.cards[8..].iter().enumerate() {
                        assert_eq!(c.name(), "Same");
                        assert_eq!(c.path, PathBuf::from(format!(r"D:\{}\Same", n - 1 - i)));
                        assert_eq!(c.rect[2] - c.rect[0], width - 64.);
                        assert_eq!(c.rect[3] - c.rect[1], metrics.row);
                        assert_eq!(c.rect[1], p.cards[8].rect[1] + metrics.row * i as f32);
                    }
                    for i in 0..p.cards.len() {
                        p.focus = Some(i);
                        p.ensure_focus();
                        let [x, y, r, b] = p.screen_rect(i);
                        assert_eq!(p.hit((x + r) / 2., (y + b) / 2.), Some(i));
                    }
                    let [x, y, _, _] = p.recent_heading().unwrap();
                    assert!(p.hit_recent_heading(x + 1., y + 1.) || y < p.rect[1]);
                }
                store.clear_recent_folders();
                p.sync_recent(&store);
                p.layout(rect, dpi, metrics);
                assert_eq!(geometry(&p), original);
            }
        }
    }
}

#[test]
fn recent_focus_keys_scroll_and_stale_press() {
    use oriel_core::settings::{Settings, SettingsStore};
    let store = SettingsStore::new(&Settings::default(), PathBuf::new());
    let mut p = page();
    let refresh = |p: &mut HomePage| {
        assert!(p.sync_recent(&store));
        p.layout([0., 0., 600., 300.], 96, Metrics::new(0., 0.));
    };
    for i in [2, 1, 0] {
        store.note_recent_folder(&PathBuf::from(format!(r"D:\F{i}")));
    }
    refresh(&mut p);
    assert_eq!(p.cards[3].path, p.cards[8].path);
    p.hover.point(Some(3), 0.);
    assert!(p.recent_hover().is_none());
    p.hover.point(Some(8), 1.);
    assert_eq!(p.recent_hover().unwrap().path, p.cards[8].path);
    p.hover.tip_pending = true;
    p.hover.point(Some(9), 2.);
    assert!(!p.hover.tip_pending);
    p.focus = Some(7);
    for (key, expected) in [
        (39, 8),
        (37, 7),
        (40, 8),
        (38, 7),
        (40, 8),
        (40, 9),
        (38, 8),
    ] {
        p.key(key);
        assert_eq!(p.focus, Some(expected));
    }
    for key in [13, 32] {
        assert_eq!(p.key(key), Some(p.cards[8].path.clone()));
    }
    p.hover.press(Some(8), 3.);
    assert!(p.recent_hover().is_none());
    let scroll = p.scroll;
    store.note_recent_folder(&PathBuf::from(r"D:\F2"));
    refresh(&mut p);
    assert_eq!(p.scroll, scroll);
    assert_eq!(p.focus, Some(9));
    assert_eq!(p.hover.release(Some(8), 4.), None);
    for (i, focus) in [(0, Some(9)), (1, Some(8)), (2, None)] {
        store.remove_recent_folder(&PathBuf::from(format!(r"D:\F{i}")));
        refresh(&mut p);
        assert_eq!(p.focus, focus);
    }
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
fn hover_curve_press_cross_fade_and_immediate_clear() {
    let mut h = Hover::default();
    h.point(Some(0), 0.);
    assert_eq!(h.shadow_of(0), 0.);
    h.tick(75.);
    assert!((h.shadow_of(0) - 0.875).abs() < 0.0001);
    h.tick(150.);
    assert_eq!(h.shadow_of(0), 1.);
    assert!(!h.animating());
    h.press(Some(0), 150.);
    h.tick(300.);
    assert_eq!(h.shadow_of(0), 0.55);
    // Moving to another card: the old shadow fades out from where it was,
    // the new one fades in from zero.
    h.point(Some(1), 300.);
    assert_eq!(h.shadow_of(0), 0.55);
    assert_eq!(h.shadow_of(1), 0.);
    // Pressing empty space clears at once.
    h.press(None, 310.);
    assert!(!h.has_shadow());
    h.point(Some(2), 400.);
    h.tick(550.);
    h.point(None, 550.);
    h.tick(700.);
    assert!(!h.has_shadow());
    assert_eq!(h.shadow_of(2), 0.);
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
    assert_eq!(p.hover.shadow_of(0), 1.);
    assert!(p.wheel(-120, 3));
    assert!(!p.hover.has_shadow());
}

/// A11 (M9.13): moving across cards cross-fades the shadows; several cards
/// fade at once instead of the new card waiting for the old one.
#[test]
fn hover_shadows_cross_fade_across_several_cards() {
    crate::anim::set_enabled(true);
    let mut h = Hover::default();
    h.point(Some(0), 0.);
    h.tick(150.);
    assert_eq!(h.shadow_of(0), 1.);
    // To card 1: card 0 fades out while card 1 fades in, both visible.
    h.point(Some(1), 150.);
    h.tick(180.);
    let (a, b) = (h.shadow_of(0), h.shadow_of(1));
    assert!(a > 0. && a < 1., "card 0 still fading out: {a}");
    assert!(b > 0. && b < 1., "card 1 already fading in: {b}");
    // Fast sweep: three cards carry a shadow at the same time.
    h.point(Some(2), 190.);
    h.tick(200.);
    assert!((0..3).all(|i| h.shadow_of(i) > 0.));
    assert!(h.animating());
    // Paint order: the hovered card last (on top).
    assert_eq!(h.shadow_order().last().map(|s| s.0), Some(2));
    // Everything settles: only the hovered card keeps its shadow.
    assert!(!h.tick(400.));
    assert_eq!(
        (h.shadow_of(0), h.shadow_of(1), h.shadow_of(2)),
        (0., 0., 1.)
    );
    // Press dims to 0.55, leaving clears it.
    h.press(Some(2), 400.);
    h.tick(600.);
    assert_eq!(h.shadow_of(2), 0.55);
    h.release(None, 600.);
    h.tick(800.);
    assert!(!h.has_shadow());
    // Switch off: instant.
    crate::anim::set_enabled(false);
    h.point(Some(4), 900.);
    assert_eq!(h.shadow_of(4), 1.);
    assert!(!h.animating());
    h.point(Some(5), 900.);
    h.tick(900.);
    assert_eq!((h.shadow_of(4), h.shadow_of(5)), (0., 1.));
    crate::anim::set_enabled(true);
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

#[test]
fn recent_late_files_keep_scroll_and_cancel_pressed_rows() {
    use oriel_core::settings::RecentItem;
    let mut p = page();
    let rect = [0., 0., 600., 240.];
    let metrics = Metrics::new(0., 2.);
    let file = RecentItem {
        path: r"D:\parent\sample.zip".into(),
        time: 1700000000000,
        is_dir: false,
    };
    p.layout(rect, 96, metrics);
    p.scroll = p.max_scroll();
    let before = p.scroll;
    p.set_recent(vec![file.clone()]);
    p.layout(rect, 96, metrics);
    assert_eq!(before, p.scroll);
    assert!(!p.cards[8].is_dir());
    assert_eq!(p.cards[8].name(), "sample.zip");
    assert!(p.cards[8].help().contains(r"D:\parent"));
    assert!(!p.cards[8].date.is_empty());
    p.hover.press(Some(8), 1.);
    assert!(!p.set_recent(vec![file.clone()]));
    assert_eq!(p.hover.pressed, Some(8));
    assert!(p.set_recent(vec![
        RecentItem {
            path: r"D:\two.txt".into(),
            time: 0,
            is_dir: false
        },
        file
    ]));
    p.show_extensions(false);
    p.layout(rect, 96, metrics);
    assert_eq!(p.cards[9].name(), "sample");
    assert!(p.cards[8].date.is_empty());
    assert_eq!(p.hover.release(Some(8), 2.), None);
    for (width, time, parent) in [
        (160., false, false),
        (420., true, false),
        (900., true, true),
    ] {
        let columns = recent_columns(width, metrics);
        assert_eq!(columns[1] > 0., time);
        assert_eq!(columns[2] > 0., parent);
        assert!(columns[0] > 0.);
    }
    p.prepare(&TextEngine::new().unwrap(), &EN).unwrap();
}
