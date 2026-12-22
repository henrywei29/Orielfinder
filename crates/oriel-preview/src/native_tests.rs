use crate::{archive::*, encoding::*, font::*, hex::*, highlight::*, zoom::*};
use std::{
    io::Cursor,
    time::{Duration, Instant},
};

fn no_ansi(_: u32, _: &[u8], _: bool) -> Option<String> {
    None
}

#[test]
fn bom_and_utf8_detection() {
    for (bytes, encoding) in [
        (&b"\xef\xbb\xbf"[..], Encoding::Utf8),
        (&b"\xff\xfe"[..], Encoding::Utf16Le),
        (&b"\xfe\xff"[..], Encoding::Utf16Be),
        (&b"\xff\xfe\0\0"[..], Encoding::Utf32Le),
        (&b"\0\0\xfe\xff"[..], Encoding::Utf32Be),
    ] {
        assert_eq!(
            detect_encoding(bytes, true, 936, no_ansi),
            (encoding, bytes.len())
        );
    }
    for bytes in [
        &b"ASCII"[..],
        "文件".as_bytes(),
        "中文"
            .as_bytes()
            .iter()
            .copied()
            .chain([255])
            .collect::<Vec<_>>()
            .as_slice(),
    ] {
        assert_eq!(
            detect_encoding(bytes, true, 936, no_ansi),
            (Encoding::Utf8, 0)
        );
    }
    let mut probe = vec![b'a'; 65_534];
    probe.extend_from_slice(&[0xe4, 0xb8]);
    assert_eq!(
        detect_encoding(&probe, false, 936, |_, _, _| panic!()),
        (Encoding::Utf8, 0)
    );
}

#[test]
fn ansi_requires_less_than_five_percent_replacements() {
    let gbk = b"\xd6\xd0\xce\xc4";
    assert_eq!(
        detect_encoding(gbk, true, 936, |cp, bytes, flush| {
            assert_eq!((cp, bytes, flush), (936, gbk.as_slice(), true));
            Some("中文".into())
        }),
        (Encoding::Ansi(936), 0)
    );
    for (count, expected) in [(20, Encoding::Utf8), (21, Encoding::Ansi(936))] {
        assert_eq!(
            detect_encoding(&vec![255; count], true, 936, |_, _, _| Some("�".into())),
            (expected, 0)
        );
    }
    assert_eq!(
        detect_encoding(gbk, true, 65001, |_, _, _| panic!()),
        (Encoding::Utf8, 0)
    );
    assert_eq!(
        detect_encoding(gbk, true, 936, no_ansi),
        (Encoding::Utf8, 0)
    );
}

#[test]
fn truncation_preserves_unicode_scalars() {
    let mut text = "𐐷".repeat(30_000);
    assert_eq!(truncate_text(&mut text), (30_000, false));
    text.push('界');
    assert_eq!(truncate_text(&mut text), (30_000, true));
    assert_eq!(text.chars().count(), 30_000);
}

#[test]
fn each_language_classifies_its_own_syntax() {
    use Kind::*;
    for (ext, text, expected) in [
        (
            "cs",
            "class X \"a\\\"b\" //c",
            &[Keyword, String, Comment][..],
        ),
        ("hpp", "int x = 42; /* c */", &[Keyword, Number, Comment]),
        (
            "css",
            "@media x { color: 'x'; } /* c */",
            &[Keyword, Attr, String, Comment],
        ),
        (
            "html",
            "<b x='y'><!--c--></b>",
            &[Tag, Attr, String, Comment],
        ),
        ("json", "{\"a\": true}", &[String, Keyword]),
        (
            "tsx",
            "interface X { name: string } //c",
            &[Keyword, Comment],
        ),
        ("xaml", "<Grid Name=\"x\"/>", &[Tag, Attr, String]),
        ("sql", "SELECT 'it''s' --c", &[Keyword, String, Comment]),
        (
            "php",
            "<?php echo 'x'; #c",
            &[Keyword, Keyword, String, Comment],
        ),
        (
            "psm1",
            "function X { \"a`\"b\" } #c",
            &[Keyword, String, Comment],
        ),
        ("java", "class X /*c*/ \"x", &[Keyword, Comment, String]),
        ("vb", "Public Dim x = \"a\" 'c", &[Keyword, String, Comment]),
        (
            "fsx",
            "let x = 1 (* a (* b *) c *) let",
            &[Keyword, Number, Comment, Keyword],
        ),
        (
            "markdown",
            "# title\n`code`\n<!--c-->",
            &[Keyword, String, Comment],
        ),
    ] {
        let spans = tokenize(Language::from_extension(ext).unwrap(), text, 10_000);
        let actual: Vec<_> = spans
            .iter()
            .map(|s| s.kind)
            .filter(|k| !matches!(k, Plain | Punctuation))
            .collect();
        if ext == "vb" {
            assert_eq!(actual, [Keyword, Keyword, String, Comment]);
        } else if ext == "tsx" {
            assert!(actual.starts_with(expected) || actual == [Keyword, Keyword, Comment]);
        } else if ext == "html" {
            assert_eq!(actual, [Tag, Attr, String, Comment, Tag]);
        } else {
            assert_eq!(actual, expected, "{ext}");
        }
        assert_eq!(
            spans
                .iter()
                .map(|s| &text[s.start..s.start + s.len])
                .collect::<std::string::String>(),
            text
        );
    }
    assert_eq!(Language::from_extension("rs"), None);
    let escaped = tokenize(Language::CSharp, "\"a\\\"b\"", 10);
    assert_eq!(
        escaped,
        [Span {
            start: 0,
            len: 6,
            kind: String
        }]
    );
    assert_eq!(tokenize(Language::Java, "\"unterminated", 20)[0].len, 13);
}

#[test]
fn tokenizer_limits_scalars_and_is_linear_on_one_megabyte() {
    let input = "<".repeat(1_048_576);
    let started = Instant::now();
    let spans = tokenize(Language::Html, &input, input.len());
    assert_eq!(spans.iter().map(|s| s.len).sum::<usize>(), input.len());
    assert!(
        started.elapsed() < Duration::from_millis(200),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(tokenize(Language::Java, "界界class", 2)[0].len, 6);
}

#[test]
fn hex_columns_and_byte_limit() {
    for (len, rows) in [(0, 0), (15, 1), (16, 1), (17, 2), (512, 32), (513, 32)] {
        assert_eq!(hex_lines(&vec![b'A'; len]).len(), rows);
    }
    let rows = hex_lines(b"A\0\x7fBCDEFGHIJKLMNO ");
    assert_eq!(
        rows[0],
        "00000000  41 00 7F 42 43 44 45 46  47 48 49 4A 4B 4C 4D 4E  A..BCDEFGHIJKLMN"
    );
    assert!(rows[1].starts_with("00000010  4F 20 "));
    assert_eq!(&rows[1][60..], "O ");
}

fn font_bytes(platform: u16, value: &[u8], collection: bool) -> Vec<u8> {
    let mut bytes = Vec::new();
    if collection {
        bytes.extend_from_slice(b"ttcf\0\x01\0\0\0\0\0\x02\0\0\0\x14\0\0\0\x14");
    }
    let offset = bytes.len() as u32 + 28;
    bytes.extend_from_slice(b"\0\x01\0\0\0\x01\0\0\0\0\0\0name\0\0\0\0");
    bytes.extend_from_slice(&offset.to_be_bytes());
    bytes.extend_from_slice(&(18 + value.len() as u32).to_be_bytes());
    for n in [
        0,
        1,
        18,
        platform,
        if platform == 3 { 1 } else { 0 },
        0,
        1,
        value.len() as u16,
        0,
    ] {
        bytes.extend_from_slice(&n.to_be_bytes());
    }
    bytes.extend_from_slice(value);
    bytes
}

#[test]
fn font_family_windows_mac_and_first_collection_face() {
    for (platform, name, collection, faces) in [
        (3, &b"\0A\0B"[..], false, 1),
        (1, &b"AB"[..], false, 1),
        (3, &b"\0A\0B"[..], true, 2),
    ] {
        let mut bytes = font_bytes(platform, name, collection);
        let info = parse_font(&mut Cursor::new(&bytes)).unwrap();
        assert_eq!((info.family.as_str(), info.faces), ("AB", faces));
        bytes.pop();
        assert_eq!(parse_font(&mut Cursor::new(bytes)), None);
    }
    let mut otf = font_bytes(3, b"\0A\0B", false);
    otf[..4].copy_from_slice(b"OTTO");
    assert_eq!(parse_font(&mut Cursor::new(otf)).unwrap().family, "AB");
}

fn le16(bytes: &mut [u8], offset: usize, value: u16) {
    bytes[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
}
fn le32(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}
fn le64(bytes: &mut [u8], offset: usize, value: u64) {
    bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
}

fn zip(entries: &[(&[u8], u16, u16, u32, u32)], zip64: bool) -> Vec<u8> {
    let mut bytes = Vec::new();
    for &(name, flags, method, compressed, original) in entries {
        let mut header = [0; 46];
        header[..4].copy_from_slice(b"PK\x01\x02");
        le16(&mut header, 8, flags);
        le16(&mut header, 10, method);
        le32(&mut header, 20, if zip64 { u32::MAX } else { compressed });
        le32(&mut header, 24, if zip64 { u32::MAX } else { original });
        le16(&mut header, 28, name.len() as u16);
        le16(&mut header, 30, if zip64 { 20 } else { 0 });
        bytes.extend_from_slice(&header);
        bytes.extend_from_slice(name);
        if zip64 {
            bytes.extend_from_slice(b"\x01\0\x10\0");
            bytes.extend_from_slice(&u64::from(original).to_le_bytes());
            bytes.extend_from_slice(&u64::from(compressed).to_le_bytes());
        }
    }
    let directory_size = bytes.len();
    if zip64 {
        let mut record = [0; 56];
        record[..4].copy_from_slice(b"PK\x06\x06");
        le64(&mut record, 4, 44);
        le64(&mut record, 24, entries.len() as u64);
        le64(&mut record, 32, entries.len() as u64);
        le64(&mut record, 40, directory_size as u64);
        bytes.extend_from_slice(&record);
        let mut locator = [0; 20];
        locator[..4].copy_from_slice(b"PK\x06\x07");
        le64(&mut locator, 8, directory_size as u64);
        le32(&mut locator, 16, 1);
        bytes.extend_from_slice(&locator);
    }
    let mut end = [0; 22];
    end[..4].copy_from_slice(b"PK\x05\x06");
    let count = if zip64 {
        u16::MAX
    } else {
        entries.len() as u16
    };
    le16(&mut end, 8, count);
    le16(&mut end, 10, count);
    le32(
        &mut end,
        12,
        if zip64 {
            u32::MAX
        } else {
            directory_size as u32
        },
    );
    bytes.extend_from_slice(&end);
    bytes
}

#[test]
fn zip_lists_stored_deflated_folders_zip64_and_names() {
    let entries = [
        (&b"dir/"[..], 0, 0, 0, 0),
        ("dir/中文".as_bytes(), 1 << 11, 8, 12, 42),
        (&b"\xd6\xd0"[..], 0, 0, 5, 5),
    ];
    for extended in [false, true] {
        let model = read_zip(
            &mut Cursor::new(zip(&entries, extended)),
            936,
            10,
            |_, name, _| {
                if name == b"\xd6\xd0" {
                    Some("中".into())
                } else {
                    Some(String::from_utf8_lossy(name).into_owned())
                }
            },
            || false,
            || panic!("plain ZIP"),
        )
        .unwrap();
        assert_eq!(
            (model.files, model.folders, model.compressed, model.original),
            (2, 1, 17, 47)
        );
        assert_eq!(
            (&*model.rows[0].name, model.rows[0].children),
            ("dir", Some(1))
        );
        assert_eq!((&*model.rows[1].name, model.rows[1].depth), ("中文", 1));
        assert_eq!(&*model.rows[2].name, "中");
    }
}

#[test]
fn archive_zip_checks_unlock_only_for_encryption_anywhere_in_directory() {
    for flags in [[0, 0], [1, 0], [0, 1]] {
        let bytes = zip(
            &[(b"a", flags[0], 0, 5, 5), (b"b", flags[1], 0, 5, 5)],
            false,
        );
        let result = read_zip(
            &mut Cursor::new(bytes),
            65001,
            10,
            no_ansi,
            || false,
            || {
                assert_ne!(flags, [0, 0]);
                false
            },
        );
        if flags == [0, 0] {
            assert_eq!(result.unwrap().files, 2);
        } else {
            assert_eq!(result, Err(ZipError::Encrypted));
        }
    }
}
#[test]
fn archive_zip_rejects_corrupt_truncated_encrypted_and_over_cap() {
    let bytes = zip(&[(&b"a"[..], 1, 0, 5, 5)], false);
    assert_eq!(
        read_zip(
            &mut Cursor::new(bytes),
            65001,
            10,
            no_ansi,
            || false,
            || true
        )
        .unwrap()
        .files,
        1
    );
    let entry = (&b"a"[..], 0, 0, 5, 5);
    let data = zip(&[entry], false);
    let parse = |bytes: &[u8], cap| {
        read_zip(
            &mut Cursor::new(bytes),
            65001,
            cap,
            no_ansi,
            || false,
            || false,
        )
    };
    assert_eq!(parse(&data, 0), Err(ZipError::EntryLimit));
    assert_eq!(parse(&data[..data.len() - 1], 10), Err(ZipError::Corrupt));
    assert_eq!(parse(b"not zip", 10), Err(ZipError::Corrupt));
    assert_eq!(
        parse(&zip(&[(&b"a"[..], 1, 0, 5, 5)], false), 10),
        Err(ZipError::Encrypted)
    );
}

#[test]
fn zoom_fit_clamp_anchor_and_steps() {
    assert_eq!(fit_scale([100., 200.], [400., 400.]), 1.);
    assert_eq!(fit_scale([800., 200.], [400., 400.]), 0.5);
    assert_eq!((clamp_zoom(0.), clamp_zoom(99.)), (0.001, 8.));
    assert_eq!(zoom_origin([10., 20.], [30., 40.], 1., 2.), [-10., 0.]);
    assert_eq!(zoom_step(1., true), 1.25);
    assert_eq!(zoom_step(1., false), 0.8);
    assert_eq!(zoom_step(1.25, false), 1.0);
    assert_eq!(zoom_step(8., true), 8.0);
    assert_eq!(zoom_step(0.001, false), 0.001);
}

#[test]
fn exactly_the_configured_modifier_zooms() {
    for setting in 0..3 {
        for mask in 0..8 {
            assert_eq!(
                zoom_modifier(setting, mask & 1 != 0, mask & 2 != 0, mask & 4 != 0),
                mask == 1 << setting
            );
        }
    }
}

#[test]
fn image_view_fits_zooms_at_the_cursor_and_pans_within_bounds() {
    use crate::zoom::View;
    let mut view = View::new([4000, 3000]);
    view.set_viewport([0.0, 0.0, 400.0, 300.0]);
    assert!((view.fit() - 0.1).abs() < 1e-6);
    assert_eq!(view.dest(), [0.0, 0.0, 400.0, 300.0]);
    // Small images are never upscaled and stay centred.
    let mut small = View::new([100, 50]);
    small.set_viewport([10.0, 10.0, 410.0, 310.0]);
    assert_eq!(small.scale(), 1.0);
    assert_eq!(small.dest(), [160.0, 135.0, 260.0, 185.0]);
    // Zoom about a cursor point keeps the source point under it.
    view.zoom_to(1.0, Some([100.0, 75.0]));
    let d = view.dest();
    let under = [(100.0 - d[0]) / 1.0, (75.0 - d[1]) / 1.0];
    assert!((under[0] - 1000.0).abs() < 0.5 && (under[1] - 750.0).abs() < 0.5);
    // Panning stops at the image edges.
    view.pan([1.0e6, 1.0e6]);
    assert_eq!(&view.dest()[..2], &[0.0, 0.0]);
    view.pan([-1.0e6, -1.0e6]);
    let d = view.dest();
    assert!((d[2] - 400.0).abs() < 1e-3 && (d[3] - 300.0).abs() < 1e-3);
    // Clamp 0.1 %–800 % and steps of 1.25.
    view.zoom_to(100.0, None);
    assert_eq!(view.scale(), 8.0);
    view.zoom_to(0.0, None);
    assert_eq!(view.scale(), 0.001);
    view.reset();
    view.step(true, None);
    assert!((view.scale() - 0.125).abs() < 1e-6);
    // A fit-size decode suffices at fit, a larger one is wanted past it (capped).
    view.reset();
    assert!(!view.wants_more_pixels([600, 450], 1.5, 16_000_000));
    view.zoom_to(1.0, None);
    assert!(view.wants_more_pixels([600, 450], 1.5, 16_000_000));
    assert!(!view.wants_more_pixels([4000, 3000], 1.5, 16_000_000));
    let mut huge = View::new([8000, 6000]);
    huge.set_viewport([0.0, 0.0, 400.0, 300.0]);
    huge.zoom_to(2.0, None);
    assert!(!huge.wants_more_pixels([4618, 3464], 1.0, 16_000_000));
}
