use super::*;
use oriel_core::language::Lang;

struct UiLanguageRestore {
    previous: Lang,
    _process: crate::test_language::ProcessLanguage,
}
impl UiLanguageRestore {
    fn capture() -> Self {
        Self {
            _process: crate::test_language::ProcessLanguage::capture(),
            previous: language::strings().lang(),
        }
    }
}
impl Drop for UiLanguageRestore {
    fn drop(&mut self) {
        let mut settings = Settings::default();
        settings.set_string("Language", self.previous.code());
        language::initialize(&settings);
        // The process guard then restores its independent language/pseudo state.
    }
}

#[test]
fn language_scopes_restore_distinct_ui_and_process_state_after_panic() {
    use oriel_core::catalogue::{current, lookup, set_language, Key};
    let _original = UiLanguageRestore::capture();
    let mut settings = Settings::default();
    settings.set_string("Language", "de");
    language::initialize(&settings);
    set_language(Lang::Ko, true);
    let result = std::panic::catch_unwind(|| {
        let _scope = UiLanguageRestore::capture();
        let mut settings = Settings::default();
        settings.set_string("Language", "pl");
        language::initialize(&settings);
        panic!("exercise UI language scope unwinding");
    });
    assert!(result.is_err());
    assert_eq!(language::strings().lang(), Lang::De);
    assert_eq!(current(Key::Home), lookup(Lang::Ko, Key::Home, true));
}

#[test]
fn first_present_layout_cost_page_zero_and_all_pages() {
    let _language = UiLanguageRestore::capture();
    let engine = TextEngine::new().unwrap();
    let settings = Settings::default();
    language::initialize(&settings);
    let bindings = crate::command::Bindings::default();
    // Measurements, not a hardware-dependent timing gate. Keep both scenes alive
    // until the clock has been read so destruction is excluded in both cases.
    for pass in 0..3 {
        let started = Instant::now();
        let welcome = pages::build(
            &engine,
            0,
            [1200., 708.],
            0.,
            crate::theme::Palette::light(None),
            &settings,
            &bindings,
            true,
        )
        .unwrap();
        let bar = pages::navigation(&engine, 1200., 708., 0, 0.).unwrap();
        let page_zero_ms = started.elapsed().as_secs_f64() * 1000.;
        let started = Instant::now();
        let all: Vec<_> = (0..PAGES)
            .map(|page| {
                pages::build(
                    &engine,
                    page,
                    [1200., 708.],
                    0.,
                    crate::theme::Palette::light(None),
                    &settings,
                    &bindings,
                    true,
                )
                .unwrap()
            })
            .collect();
        let all_bar = pages::navigation(&engine, 1200., 708., 0, 0.).unwrap();
        println!(
            "onboarding_layout pass={pass} page0_bar_ms={page_zero_ms:.3} all6_bar_ms={:.3}",
            started.elapsed().as_secs_f64() * 1000.
        );
        std::hint::black_box((welcome, bar, all, all_bar));
    }
}

#[test]
fn moving_theme_card_uses_displayed_bounds_when_hit_tested() {
    let engine = TextEngine::new().unwrap();
    let scene = pages::build(
        &engine,
        4,
        [1200., 708.],
        0.,
        crate::theme::Palette::light(None),
        &Settings::default(),
        &crate::command::Bindings::default(),
        true,
    )
    .unwrap();
    let card = &scene.widgets[0];
    let point = [
        card.rect[2] + 40.,
        (card.rect[1] + card.rect[3]) * 0.5 + scene.origin,
    ];
    assert_eq!(
        scene.hit(
            point,
            0.,
            model::Pose {
                x: 80.,
                opacity: 0.5
            }
        ),
        Some(Target::Theme(0))
    );
    assert_eq!(
        scene.hit(
            point,
            0.,
            model::Pose {
                x: 80.,
                opacity: 0.
            }
        ),
        None
    );
}

#[test]
fn onboarding_singleton_reservation_never_becomes_a_main_dispatch_target() {
    use registry::{open_tool, Kind, OpenTool, Registry, ToolKind};
    let mut r = Registry::<()>::default();
    r.register(1, 10, 1, true, Kind::Main);
    assert_eq!(open_tool(&r, ToolKind::Onboarding), OpenTool::Spawn);
    r.register(2, 0, 0, false, Kind::Tool(ToolKind::Onboarding));
    assert_eq!(open_tool(&r, ToolKind::Onboarding), OpenTool::Starting);
    r.register(2, 20, 2, false, Kind::Tool(ToolKind::Onboarding));
    r.activated(2);
    assert_eq!(open_tool(&r, ToolKind::Onboarding), OpenTool::Activate(20));
    assert_eq!(r.targets().len(), 1);
    assert_eq!(r.most_recent().unwrap().no, 1);
}

#[test]
fn transition_frame_statistics_measure_paint_cpu_and_handle_empty_or_full_buffers() {
    let mut frames = FrameTimes::default();
    assert_eq!(frames.p95(), 0.);
    for i in 1..=100 {
        frames.push(i as f64);
    }
    assert_eq!(frames.frames, 100);
    assert_eq!(frames.max, 100.);
    assert_eq!(frames.p95(), 95.);
    for _ in 0..512 {
        frames.push(2.);
    }
    assert_eq!(frames.p95(), 2.);
    assert_eq!(frames.max, 100.);
}

#[test]
fn static_pages_measure_without_clipping_at_both_dpis_and_max_font_scale() {
    let _language = UiLanguageRestore::capture();
    let engine = TextEngine::new().unwrap();
    let bindings = crate::command::Bindings::default();
    for lang in Lang::ALL {
        let mut settings = Settings::default();
        settings.set_string("Language", lang.code());
        language::initialize(&settings);
        for dpi in [96., 144.] {
            let scale = dpi / 96.;
            for level in [0., 5.] {
                for page in 0..PAGES {
                    let scene = pages::build(
                        &engine,
                        page,
                        [1200., 708.],
                        level,
                        crate::theme::Palette::light(None),
                        &settings,
                        &bindings,
                        true,
                    )
                    .unwrap();
                    pages::assert_fits(
                        &scene,
                        [1200., 708.],
                        scale,
                        &format!("{} page={page} dpi={dpi} level={level}", lang.code()),
                    );
                }
            }
        }
    }
}

#[test]
fn imp014_theme_cards_preserve_custom_none_selected_and_dev_toggle_cannot_receive_focus() {
    let engine = TextEngine::new().unwrap();
    let bindings = crate::command::Bindings::default();
    let mut settings = Settings::default();
    for theme in ["dracula", "system", "light", "dark"] {
        settings.set_string("Theme", theme);
        let scene = pages::build(
            &engine,
            4,
            [1200., 708.],
            5.,
            crate::theme::Palette::light(None),
            &settings,
            &bindings,
            true,
        )
        .unwrap();
        let selected: Vec<_> = scene
            .widgets
            .iter()
            .filter_map(|w| match &w.control.kind {
                crate::controls::Kind::Radio(r) if r.selected == 0 => Some(w.target),
                _ => None,
            })
            .collect();
        let expected = match theme {
            "system" => vec![Target::Theme(0)],
            "light" => vec![Target::Theme(1)],
            "dark" => vec![Target::Theme(2)],
            _ => vec![],
        };
        assert_eq!(selected, expected);
        let fm = scene
            .widgets
            .iter()
            .find(|w| w.target == Target::DefaultFM)
            .unwrap();
        use oriel_core::catalogue::Key;
        let s = language::strings();
        assert_eq!(fm.control.name, s.t(Key::Settings_ExplorerTakeover));
        assert_eq!(
            fm.control.description,
            s.t(if model::default_fm_enabled() {
                Key::Onboarding_DefaultFMNote
            } else {
                Key::Settings_DefaultFMDevDisabled
            })
        );
        #[cfg(not(feature = "release"))]
        {
            assert!(!fm.control.enabled);
            assert!(!fm.control.focusable());
        }
        #[cfg(feature = "release")]
        {
            assert!(fm.control.enabled);
        }
    }
}
