use crate::{csv, markdown::*, quicklook::*, PreviewType};
use std::time::Duration;

#[test]
fn title_counts_unicode_and_keeps_extension() {
    let stem = format!("{}{}", "甲".repeat(32), "乙".repeat(32));
    let title = title_name(&format!("{stem}.jpeg"));
    assert_eq!(
        title,
        format!("{}…{}.jpeg", "甲".repeat(22), "乙".repeat(22))
    );
    assert_eq!(title_name("假期.jpeg"), "假期.jpeg");
    assert_eq!(title_name(&"中".repeat(50)), "中".repeat(50));
    assert_eq!(
        title_name(&format!("a.{}", "中".repeat(60)))
            .chars()
            .count(),
        50
    );
    assert!(title_name(&format!(".{}", "中".repeat(60))).ends_with('中'));
}

fn rect(left: i32, top: i32, right: i32, bottom: i32) -> Rect {
    Rect {
        left,
        top,
        right,
        bottom,
    }
}

#[test]
fn geometry_centers_scaled_size_and_clamps_to_work_area() {
    let work = rect(-2000, 0, 0, 1200);
    assert_eq!(
        window_rect(Some(rect(-1800, 200, -800, 1000)), work, 1.25),
        rect(-1800, 200, -800, 1000)
    );
    assert_eq!(
        window_rect(Some(rect(-1900, 100, -1700, 300)), work, 1.5),
        rect(-2000, 0, -1250, 600)
    );
    assert_eq!(window_rect(None, work, 1.25), rect(-1500, 225, -500, 975));
    let small = rect(20, 50, 320, 250);
    assert_eq!(window_rect(None, small, 2.0), small);
    assert_eq!(
        window_rect(Some(rect(400, 400, 500, 500)), small, 1.0),
        small
    );
}

#[test]
fn siblings_stop_at_ends_and_select_successor_after_delete() {
    assert_eq!(Siblings::new(0, 0), None);
    let only = Siblings::new(0, 1).unwrap();
    assert!(!only.show_buttons());
    assert_eq!(
        (only.previous(), only.next(), only.after_delete()),
        (None, None, None)
    );
    let first = Siblings::new(0, 3).unwrap();
    assert!(first.show_buttons());
    assert_eq!((first.previous(), first.next()), (None, Some(1)));
    let middle = Siblings::new(1, 3).unwrap();
    assert_eq!((middle.index(), middle.total()), (1, 3));
    assert_eq!((middle.previous(), middle.next()), (Some(0), Some(2)));
    assert_eq!(middle.after_delete(), Siblings::new(1, 2));
    let last = Siblings::new(2, 3).unwrap();
    assert_eq!((last.previous(), last.next()), (Some(1), None));
    assert_eq!(last.after_delete(), Siblings::new(1, 2));
}

#[test]
fn keys_route_vertical_input_by_content_type() {
    use Key::*;
    use KeyAction::*;
    use PreviewType::*;
    for (kinds, up, down) in [
        (
            &[Text, HexBinary, Markdown, Csv, Archive, Pdf, Office][..],
            Scroll(crate::panel::Scroll::Line(-1.0)),
            Scroll(crate::panel::Scroll::Line(1.0)),
        ),
        (
            &[None, Image, Folder, Media, Font, Generic][..],
            Previous,
            Next,
        ),
    ] {
        for &kind in kinds {
            for (key, action) in [
                (Left, Previous),
                (Right, Next),
                (Up, up),
                (Down, down),
                (PageUp, Scroll(crate::panel::Scroll::Page(-1.0))),
                (PageDown, Scroll(crate::panel::Scroll::Page(1.0))),
                (Home, Scroll(crate::panel::Scroll::Start)),
                (End, Scroll(crate::panel::Scroll::End)),
                (Space, Close),
                (Escape, Close),
            ] {
                assert_eq!(key_action(key, kind), action, "{key:?} with {kind:?}");
            }
        }
    }
}

#[test]
fn rotation_classifies_formats_and_composes_existing_exif() {
    use RotationSave::*;
    for ext in ["jpg", ".JPEG", "jfif"] {
        assert_eq!(rotation_save(ext), ExifOrientation);
    }
    for ext in ["png", "BMP", ".tif", "TIFF", "gif"] {
        assert_eq!(rotation_save(ext), LosslessReencode);
    }
    for ext in ["webp", "ico", "HEIC", "clip", "txt", ""] {
        assert_eq!(rotation_save(ext), Hidden);
    }
    for (current, clockwise) in [
        (1, 6),
        (2, 7),
        (3, 8),
        (4, 5),
        (5, 2),
        (6, 3),
        (7, 4),
        (8, 1),
    ] {
        assert_eq!(Rotation::new(1).exif_orientation(current), clockwise);
        assert_eq!(Rotation::new(4).exif_orientation(current), current);
    }
    let rotated = Rotation::new(5);
    assert_eq!(rotated.quarter_turns(), 1);
    assert_eq!(rotated.oriented_size([1024, 768]), [768, 1024]);
    assert_eq!(Rotation::new(2).oriented_size([1024, 768]), [1024, 768]);
    assert_eq!(Rotation::new(3).exif_orientation(0), 8);
}

#[test]
fn folder_cap_is_inclusive_and_preserves_lower_bound() {
    assert!(!folder_scan_capped(
        FOLDER_SCAN_MAX_ENTRIES - 1,
        Duration::ZERO
    ));
    assert!(folder_scan_capped(FOLDER_SCAN_MAX_ENTRIES, Duration::ZERO));
    assert!(!folder_scan_capped(
        0,
        FOLDER_SCAN_MAX_TIME - Duration::from_nanos(1)
    ));
    assert!(folder_scan_capped(0, FOLDER_SCAN_MAX_TIME));
    assert_eq!(FolderSize::from_scan(42, false), FolderSize::Exact(42));
    assert_eq!(FolderSize::from_scan(42, true), FolderSize::AtLeast(42));
}

#[test]
fn csv_reads_quoted_records_and_pads_only_visible_rows() {
    let table = csv::parse(
        "name,value\r\n\"a,b\",\"line\r\ntwo \"\"quoted\"\"\"\r\nshort\r\nlong,,extra,",
        ".csv",
    );
    assert_eq!(table.headers, ["name", "value", "", ""]);
    assert_eq!(table.rows[0], ["a,b", "line\r\ntwo \"quoted\"", "", ""]);
    assert_eq!(table.rows[1], ["short", "", "", ""]);
    assert_eq!(table.rows[2], ["long", "", "extra", ""]);
    let table = csv::parse("\u{feff}a\tb\nc\t\"猫\t狗\"\n\"\"", "TSV");
    assert_eq!(table.headers, ["a", "b"]);
    assert_eq!(table.rows, [["c", "猫\t狗"], ["", ""]]);
    assert!(csv::parse("", "").headers.is_empty());
    assert!(csv::parse("head\r\n", "").rows.is_empty());
}

#[test]
fn csv_footer_counts_records_after_the_display_cap() {
    let text = format!("header\n{}", "\"x\ny\"\n".repeat(200));
    let table = csv::parse(&text, "csv");
    assert_eq!(
        table.footer(),
        csv::Footer {
            displayed: 200,
            total: 200,
            has_more: false
        }
    );
    let table = csv::parse(&format!("{text}one,extra\r\ntwo\rthree"), "csv");
    assert_eq!(
        table.footer(),
        csv::Footer {
            displayed: 200,
            total: 203,
            has_more: true
        }
    );
    assert_eq!(table.headers, ["header"]);
}

fn plain(runs: &[Inline]) -> String {
    runs.iter().map(|run| run.text.as_str()).collect()
}

#[test]
fn markdown_parses_headings_paragraph_fences_and_rules() {
    let doc = parse("# one\r\n## two\n### three\n#### four\n##### five\n###### six ###\n\nfirst\nsecond\n\n\x60\x60\x60cpp\n<x>\n\x60\x60\x60\n~~~\ncode\n~~~\n---\n* * *\n___");
    for (block, (level, name)) in doc
        .iter()
        .zip((1..=6).zip(["one", "two", "three", "four", "five", "six"]))
    {
        assert!(
            matches!(block, Block::Heading { level: n, runs } if *n == level && plain(runs) == name)
        );
    }
    assert!(matches!(&doc[6], Block::Paragraph(runs) if plain(runs) == "first second"));
    assert_eq!(
        doc[7],
        Block::Code {
            language: Some("cpp".into()),
            text: "<x>\n".into()
        }
    );
    assert_eq!(
        doc[8],
        Block::Code {
            language: None,
            text: "code\n".into()
        }
    );
    assert_eq!(doc[9..], [Block::Rule, Block::Rule, Block::Rule]);
}

#[test]
fn markdown_keeps_styles_and_discards_link_destinations() {
    let doc = parse("*斜* _斜_ **粗 *斜*** ***两者*** ~~删~~ `<code>` [**click**](javascript:alert(1)) [remote](https://example.test) ![图](https://example.test/a) <a href=\"x&y\"> literal </a>");
    let Block::Paragraph(runs) = &doc[0] else {
        panic!("{doc:?}")
    };
    assert_eq!(plain(runs), "斜 斜 粗 斜 两者 删 <code> click remote [图] &lt;a href=&quot;x&amp;y&quot;&gt; literal &lt;/a&gt;");
    for (text, style) in [
        (
            "斜",
            Style {
                emphasis: true,
                ..Style::default()
            },
        ),
        (
            "粗 ",
            Style {
                strong: true,
                ..Style::default()
            },
        ),
        (
            "两者",
            Style {
                emphasis: true,
                strong: true,
                ..Style::default()
            },
        ),
        (
            "删",
            Style {
                strike: true,
                ..Style::default()
            },
        ),
        (
            "<code>",
            Style {
                code: true,
                ..Style::default()
            },
        ),
        (
            "click",
            Style {
                link: true,
                strong: true,
                ..Style::default()
            },
        ),
        (
            "remote",
            Style {
                link: true,
                ..Style::default()
            },
        ),
    ] {
        assert!(
            runs.iter()
                .any(|run| run.text == text && run.style == style),
            "{runs:?}"
        );
    }
}

#[test]
fn markdown_parses_quotes_and_nested_mixed_lists_with_a_limit() {
    let doc = parse("> quoted\n>\n> 3. first\n>    - child\n>    - second child\n> 4. last");
    let Block::Quote(blocks) = &doc[0] else {
        panic!("{doc:?}")
    };
    assert!(matches!(&blocks[0], Block::Paragraph(runs) if plain(runs) == "quoted"));
    let Block::List {
        start: Some(3),
        items,
    } = &blocks[1]
    else {
        panic!("{blocks:?}")
    };
    assert_eq!(items.len(), 2);
    assert!(matches!(&items[0][1], Block::List { start: None, items } if items.len() == 2));
    let text = (0..MAX_NESTING + 2)
        .map(|depth| format!("{}- item {depth}\n", "  ".repeat(depth)))
        .collect::<String>();
    let mut blocks = parse(&text);
    for _ in 0..MAX_NESTING {
        let Block::List { mut items, .. } = blocks.pop().unwrap() else {
            panic!("{blocks:?}")
        };
        blocks = items.pop().unwrap();
    }
    assert!(matches!(&blocks[0], Block::Paragraph(runs) if plain(runs).contains("- item")));
}

#[test]
fn markdown_tables_handle_alignment_and_escaped_pipes() {
    let doc = parse(
        "a | b | **c** | d\n:--- | :---: | ---: | ---\n| x\\|y | `z\\|w` | q | r |\n\na | b\n--",
    );
    let Block::Table {
        alignments,
        header,
        rows,
    } = &doc[0]
    else {
        panic!("{doc:?}")
    };
    assert_eq!(
        alignments,
        &[
            Alignment::Left,
            Alignment::Center,
            Alignment::Right,
            Alignment::Default
        ]
    );
    assert!(header[2][0].style.strong);
    assert_eq!(plain(&rows[0][0]), "x|y");
    assert_eq!(plain(&rows[0][1]), "z|w");
    assert!(rows[0][1][0].style.code);
    assert!(matches!(&doc[1], Block::Paragraph(runs) if plain(runs) == "a | b --"));
}

#[test]
fn markdown_native_text_keeps_html_literal_and_decodes_escapes_once() {
    let text = "<!-- don't style *this* --> <a title='> *literal*'> &lt; < ";
    let doc = parse(text);
    let Block::Paragraph(runs) = &doc[0] else {
        panic!("{doc:?}");
    };
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].style, Style::default());
    assert!(runs[0].text.contains("&lt;!-- don&#39;t"));
    assert_eq!(runs[0].display_text(), text.trim_end());
}

#[test]
fn markdown_malformed_delimiters_stay_literal() {
    let text = format!("{} `open **still open <broken", "[".repeat(30_000));
    let doc = parse(&text);
    assert!(matches!(&doc[0], Block::Paragraph(runs) if plain(runs) == text.replace('<', "&lt;")));
}
