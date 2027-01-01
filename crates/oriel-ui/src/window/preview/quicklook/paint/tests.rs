use super::*;

#[test]
fn quicklook_content_insets_follow_the_reader() {
    use PreviewType::*;
    for (kind, margin) in [
        (Image, 6.),
        (Pdf, 0.),
        (Office, 0.),
        (Text, 20.),
        (HexBinary, 20.),
        (Archive, 12.),
        (Font, 20.),
        (Media, 16.),
        (Csv, 0.),
        (Markdown, 0.),
    ] {
        assert_eq!(
            content_rect([500., 400.], kind, false),
            [margin, 32. + margin, 500. - margin, 354. - margin]
        );
    }
    assert_eq!(
        content_rect([500., 400.], Image, true),
        [4., 36., 496., 350.]
    );
    assert_eq!(
        content_rect([500., 400.], Folder, false),
        [0., 32., 500., 400.]
    );
}

#[test]
fn quicklook_target_glyph_uses_file_type_and_keeps_fallbacks() {
    let glyph = |path: &str, folder| {
        target_glyph(&Target {
            path: path.into(),
            folder,
            entry_meta: None,
            show_hidden: false,
        })
    };
    assert_eq!(glyph("album.png", true), "\u{e8b7}");
    assert_eq!(glyph("notes.unknown", false), "\u{e7c3}");
    assert_eq!(glyph("LICENSE", false), "\u{e7c3}");
    assert_eq!(glyph("album.PNG", false), "\u{eb9f}");
    assert_eq!(glyph("album.zip", false), "\u{f012}");
    assert_eq!(glyph("album.pdf", false), "\u{ea90}");
}

#[test]
#[cfg(not(feature = "release"))]
fn quicklook_chevron_pixels_on_light_and_dark_images() {
    // SAFETY: private, never visible, and destroyed here after the software target.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("STATIC"),
            w!(""),
            WS_POPUP,
            0,
            0,
            40,
            40,
            None,
            None,
            None,
            None,
        )
        .unwrap()
    };
    // SAFETY: this thread owns the hidden HWND throughout drawing.
    let gfx = unsafe { Gfx::new_quick_look(hwnd, 192) }.unwrap();
    let mut palette = Palette::new(true);
    palette.ink = 0xffffff;
    palette.background = 0;
    // At 200%, sample across the middle of one diagonal, away from the joint.
    let stroke = |background, hover, enabled| {
        let pixels = gfx
            .draw_in_memory([40, 40], |frame| {
                frame.fill([0., 0., 20., 20.], background);
                draw_chevron(frame, palette, [10., 10.], 1., hover, enabled);
            })
            .unwrap();
        let contrast = pixels[14 * 160..15 * 160]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|pixel| pixel[0].abs_diff(background as u8));
        (
            contrast.clone().filter(|&v| v > 5).count(),
            contrast.max().unwrap(),
        )
    };
    let light = stroke(0xffffff, false, true);
    let dark = stroke(0, false, true);
    let hover = stroke(0, true, true);
    let disabled = stroke(0xffffff, false, false);
    gfx.shutdown_quick_look(None);
    // SAFETY: the target has been released on the creating thread.
    unsafe { DestroyWindow(hwnd).unwrap() };
    assert!((4..=7).contains(&light.0) && light.1 >= 40, "{light:?}");
    assert!(
        (4..=7).contains(&dark.0) && (95..=110).contains(&dark.1),
        "{dark:?}"
    );
    assert!((4..=6).contains(&hover.0) && hover.1 == 255, "{hover:?}");
    assert!(
        (10..=12).contains(&disabled.0) && (35..=45).contains(&disabled.1),
        "{disabled:?}"
    );
}

#[test]
fn quicklook_arrows_clear_the_panel_at_all_scales() {
    for dpi in [96., 120., 144., 192.] {
        let size = [500., 400.].map(|dip| (dip * dpi / 96.0_f32).round() * 96. / dpi);
        let right = arrow_rect(size, true);
        assert_eq!(arrow_rect(size, false), [4., 170., 40., 230.]);
        assert_eq!(right, [460., 170., 496., 230.]);
        assert!(ink::anchor(size[0], true)[0] + 8. <= right[0]);
        assert_eq!(ink::anchor(size[0], false), [484., 44.]);
    }
}

#[test]
fn quicklook_folder_actions_align_with_card_and_skip_empty_separator() {
    use Act::*;
    let size = [500., 400.];
    let row = ActionRow::new(size, &[NewTab, Terminal, CopyPath, Open, Properties], true);
    assert_eq!(row.split, Some(2));
    assert!(row.left - 88. > arrow_rect(size, false)[2]);
    assert!(row.rect(4)[2] < arrow_rect(size, true)[0]);
    assert!(ActionRow::new(size, &[CopyPath, Open, Properties], true)
        .split
        .is_none());
}

#[test]
fn quicklook_footer_keeps_one_row_of_buttons_and_two_lines_of_text() {
    assert_eq!(INFO_BAR, 46.);
    assert_eq!(ACTION_STEP, ACTION_SIZE + 2.);
    use Act::*;
    let row = ActionRow::new(
        [500., 400.],
        &[Rotate, SaveRotation, CopyPath, Open, OpenWith, Properties],
        false,
    );
    assert_eq!(row.rect(5), [462., 362., 492., 392.]);
    assert_eq!(row.rect(2)[0] - row.rect(1)[2], 13.);
    assert!(row.left > 250.);
}

#[test]
fn bug088_disabled_quick_look_actions_keep_their_tooltips() {
    let rect = [12., 80., 42., 110.];
    for act in [Act::Rotate, Act::SaveRotation] {
        let action = Button::Action(act);
        assert!(action.hit(false, rect, [20., 90.]));
        assert!(action.hit(true, rect, [20., 90.]));
        assert!(!action.hit(false, rect, [20., 60.]));
    }
    assert!(!Button::Previous.hit(false, rect, [20., 90.]));
}
