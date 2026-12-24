use super::*;
use crate::annotate::masks::{mask_chars, Mask};
use crate::pdf::copy_chars;

fn word(text: &str, rect: [f32; 4]) -> Word {
    Word {
        text: text.into(),
        rect,
    }
}

fn text(chars: &[TextChar]) -> String {
    chars.iter().filter_map(|c| c.unicode).collect()
}

#[test]
fn language_choice_table() {
    let never = || -> bool { panic!("profile asked although zh exists") };
    assert_eq!(
        choose_language(&["en-GB", "zh-Hans-CN"], never),
        LanguagePick::Index(1)
    );
    assert_eq!(
        choose_language(&["ZH-hant-TW"], never),
        LanguagePick::Index(0)
    );
    assert_eq!(
        choose_language(&["de-DE", "en-US"], || true),
        LanguagePick::UserProfile
    );
    assert_eq!(
        choose_language(&["de-DE", "en-US"], || false),
        LanguagePick::Index(1)
    );
    assert_eq!(choose_language(&["en"], || false), LanguagePick::Index(0));
    // "zhx" / "eng" are not zh / en tags.
    assert_eq!(
        choose_language(&["zhx-AA", "eng"], || false),
        LanguagePick::None
    );
    assert_eq!(choose_language(&[], || false), LanguagePick::None);
}

#[test]
fn errors_map_to_the_two_failure_texts() {
    assert_eq!(OcrError::NoLanguage.notice(), Notice::NoLanguage);
    for error in [
        OcrError::InvalidSource,
        OcrError::InvalidPage,
        OcrError::FileTooLarge,
        OcrError::Failed,
    ] {
        assert_eq!(error.notice(), Notice::Failed);
    }
    assert_eq!(check_file_size(0), Err(OcrError::InvalidSource));
    assert_eq!(check_file_size(MAX_FILE_BYTES), Ok(()));
    assert_eq!(
        check_file_size(MAX_FILE_BYTES + 1),
        Err(OcrError::FileTooLarge)
    );
    assert_eq!(OcrError::NoLanguage.id(), "no_language");
}

#[test]
fn page_bound_is_two_pixels_per_point_and_capped() {
    // A4 → ~1190 × 1684 (the 1700 px budget page).
    assert_eq!(page_bound([595., 842.], 10_000), Some([1190, 1684]));
    // Engine limit: the longest side fits.
    let [w, h] = page_bound([595., 842.], 1000).unwrap();
    assert!(h <= 1000 && w <= 1000 && h >= 999, "{w}×{h}");
    // Unknown limit falls back to the default side.
    assert!(page_bound([5000., 5000.], 0).unwrap()[0] <= DEFAULT_MAX_SIDE);
    // 16 MP render cap.
    let [w, h] = page_bound([3000., 3000.], 10_000).unwrap();
    assert!(u64::from(w) * u64::from(h) <= 16_000_000);
    assert_eq!(page_bound([0., 10.], 1000), None);
}

#[test]
fn words_become_chars_with_spaces_and_newlines() {
    let recognized = Recognized {
        lines: vec![
            vec![
                word("Hello", [10., 10., 60., 30.]),
                word("OCR", [80., 12., 110., 28.]),
            ],
            vec![word("world", [10., 50., 60., 70.])],
        ],
        size: [200, 100],
    };
    let chars = text_chars(&recognized, [100., 50.]);
    assert_eq!(text(&chars), "Hello OCR\nworld");
    // Pixels → points (scale 0.5), even split per character, line extent.
    assert_eq!(chars[0].bounds, Some([5., 5., 10., 15.]));
    assert_eq!(chars[4].bounds, Some([25., 5., 30., 15.]));
    // The space spans the gap between the words.
    assert_eq!(chars[5].unicode, Some(' '));
    assert_eq!(chars[5].bounds, Some([30., 5., 40., 15.]));
    // The newline has no box (never hit), generated like PDFium's.
    assert_eq!(chars[9].unicode, Some('\n'));
    assert!(chars[9].bounds.is_none() && chars[9].generated);
    assert_eq!(copy_chars(&chars), "Hello OCR\nworld");
    assert_eq!(recognized.word_count(), 3);
}

#[test]
fn cjk_words_join_without_spaces() {
    let recognized = Recognized {
        lines: vec![vec![
            word("扫", [0., 0., 10., 10.]),
            word("描", [10., 0., 20., 10.]),
            word("PDF", [25., 0., 40., 10.]),
            word("文", [45., 0., 55., 10.]),
        ]],
        size: [100, 100],
    };
    let chars = text_chars(&recognized, [100., 100.]);
    assert_eq!(text(&chars), "扫描 PDF 文");
    // Adjacent boxes: no gap → the space has no box.
    let touching = Recognized {
        lines: vec![vec![
            word("a", [0., 0., 10., 10.]),
            word("b", [10., 0., 20., 10.]),
        ]],
        size: [100, 100],
    };
    let chars = text_chars(&touching, [100., 100.]);
    assert_eq!(chars[1].unicode, Some(' '));
    assert!(chars[1].bounds.is_none());
}

#[test]
fn blank_words_lines_and_bad_boxes_are_skipped() {
    let recognized = Recognized {
        lines: vec![
            vec![word("  ", [0., 0., 5., 5.])],
            vec![
                word("x", [f32::NAN, 0., 5., 5.]),
                word("y", [0., 0., 500., 5.]),
            ],
        ],
        size: [100, 100],
    };
    let chars = text_chars(&recognized, [10., 10.]);
    assert_eq!(text(&chars), "y");
    // Clamped to the page.
    assert_eq!(chars[0].bounds, Some([0., 0., 10., 0.5]));
    assert!(text_chars(&Recognized::default(), [10., 10.]).is_empty());
}

#[test]
fn rotated_page_and_exif_oriented_image_use_displayed_size() {
    // A landscape (rotated 90°) letter page: the host renders the displayed
    // orientation, so boxes scale with the swapped size.
    let rotated = Recognized {
        lines: vec![vec![word("R", [1584. - 20., 0., 1584., 20.])]],
        size: [1584, 1224],
    };
    let chars = text_chars(&rotated, [792., 612.]);
    assert_eq!(chars[0].bounds, Some([782., 0., 792., 10.]));
    // EXIF orientation 6: raw 4000 × 3000 shows as 3000 × 4000; the decoder hands OCR
    // the oriented bitmap (here halved) and the page is the oriented original.
    let page = crate::annotate::geometry::oriented_size([4000, 3000], 6).map(|v| v as f32);
    assert_eq!(page, [3000., 4000.]);
    let image = Recognized {
        lines: vec![vec![word("E", [0., 1900., 100., 2000.])]],
        size: [1500, 2000],
    };
    let chars = text_chars(&image, page);
    assert_eq!(chars[0].bounds, Some([0., 3800., 200., 4000.]));
}

#[test]
fn masked_ocr_words_are_never_selectable() {
    let recognized = Recognized {
        lines: vec![vec![
            word("public", [0., 0., 60., 10.]),
            word("secret", [70., 0., 130., 10.]),
            word("text", [140., 0., 180., 10.]),
        ]],
        size: [200, 100],
    };
    let page = [200., 100.];
    let chars = text_chars(&recognized, page);
    // A redaction box over "secret" only (fractions).
    let masks = [Mask::Rect([0.36, 0.0, 0.64, 0.2])];
    let shown = mask_chars(&chars, page, &masks);
    assert_eq!(shown.len(), chars.len(), "indices are kept");
    let copied = copy_chars(&shown);
    assert!(
        !copied.contains('s') && !copied.contains("secret"),
        "{copied}"
    );
    assert!(copied.starts_with("public") && copied.ends_with("text"));
    assert!(shown[7..13]
        .iter()
        .all(|c| c.unicode.is_none() && c.bounds.is_none()));
    assert_eq!(mask_chars(&chars, page, &[]), chars);
}

#[test]
fn masked_first_and_last_lines_leave_no_stray_newlines() {
    let recognized = Recognized {
        lines: vec![
            vec![word("top", [0., 0., 30., 10.])],
            vec![word("middle", [0., 40., 60., 50.])],
            vec![word("bottom", [0., 80., 60., 90.])],
        ],
        size: [100, 100],
    };
    let page = [100., 100.];
    let chars = text_chars(&recognized, page);
    let masks = [
        Mask::Rect([0.0, 0.0, 1.0, 0.2]),
        Mask::Rect([0.0, 0.75, 1.0, 1.0]),
    ];
    assert_eq!(copy_chars(&mask_chars(&chars, page, &masks)), "middle");
}

#[test]
fn textless_pages() {
    let ch = |c| TextChar {
        unicode: Some(c),
        bounds: None,
        generated: false,
        unicode_error: false,
    };
    assert!(textless(&[]));
    assert!(textless(&[ch(' '), ch('\n')]));
    assert!(!textless(&[ch(' '), ch('a')]));
}

#[test]
fn only_the_current_flagged_page_is_recognised() {
    let mut pages = Pages::default();
    // Nothing flagged: nothing to do.
    assert_eq!(pages.step(0, true), Step::default());
    pages.flag(0);
    pages.flag(2);
    assert!(pages.waiting(0) && pages.waiting(2) && !pages.flagged(1));
    // Not on screen yet: nothing starts.
    assert_eq!(pages.step(0, false), Step::default());
    let step = pages.step(0, true);
    let (job0, page) = step.start.unwrap();
    assert_eq!((page, step.cancel), (0, None));
    // Same page again: keep the running job.
    assert_eq!(pages.step(0, true), Step::default());
    // Turning to a page with text: cancel, page 0 needs OCR again later.
    assert_eq!(
        pages.step(1, true),
        Step {
            cancel: Some(job0),
            start: None
        }
    );
    assert!(pages.waiting(0) && pages.active().is_none());
    // A late result of the cancelled job is ignored.
    assert_eq!(pages.finish(job0, true), None);
    // Turning to page 2 starts it; newest wins.
    let (job2, page) = pages.step(2, true).start.unwrap();
    assert_eq!(page, 2);
    assert!(job2 > job0);
    assert_eq!(pages.finish(job2, true), Some(2));
    assert!(!pages.waiting(2) && pages.flagged(2));
    // Cached: no second request for page 2.
    assert_eq!(pages.step(2, true), Step::default());
    // Back to page 0: recognised then, failure is final (at most once per page).
    let (job0b, _) = pages.step(0, true).start.unwrap();
    assert_eq!(pages.finish(job0b, false), Some(0));
    assert!(pages.failed(0) && !pages.waiting(0));
    assert_eq!(pages.step(0, true), Step::default());
    // Flagging again does not reset a finished page.
    pages.flag(0);
    assert!(pages.failed(0));
}

#[test]
fn interrupt_and_reset() {
    let mut pages = Pages::default();
    pages.flag(1);
    let (job, _) = pages.step(1, true).start.unwrap();
    assert_eq!(pages.interrupt(), Some(job));
    assert!(pages.waiting(1));
    let (job, _) = pages.step(1, true).start.unwrap();
    assert_eq!(pages.reset(), Some(job));
    assert!(!pages.flagged(1));
    assert_eq!(pages.reset(), None);
    assert_eq!(pages.interrupt(), None);
}
