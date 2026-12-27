use oriel_search::{
    compact, one_edit_apart, split_words, tokenize, CompareOp as Op, EntryFacts, FileKind,
    LocalDateTime, MatchScratch, NameMatcher, SearchQuery, WildcardMatcher,
};
use std::time::{Duration, Instant};

fn day(year: i32, month: u8, day: u8) -> LocalDateTime {
    LocalDateTime::midnight(year, month, day).unwrap()
}

fn now() -> LocalDateTime {
    LocalDateTime::new(2024, 7, 4, 15, 30, 20, 123).unwrap()
}

fn parse(text: &str) -> SearchQuery {
    SearchQuery::parse(text, now())
}

fn entry(name: &str) -> EntryFacts<'_> {
    EntryFacts {
        name,
        is_dir: false,
        size: 0,
        modified: Some(now()),
    }
}

#[test]
fn empty_and_each_individual_filter() {
    // C# null has no equivalent in the borrow-only &str API.
    for text in ["", "   ", "\t\n", "\u{2003}"] {
        let q = parse(text);
        assert!(q.is_empty());
        assert_eq!(q.name_filter(), None);
        assert_eq!(q.kind_filter(), None);
        assert_eq!(q.size_filter(), None);
        assert_eq!(q.date_filter(), None);
        assert_eq!(q.extensions(), None);
        assert!(q.matches(&entry("anything")));
    }
    assert!(SearchQuery::default().is_empty());
    for text in ["test", "kind:image", "size:>100", "date:today", "ext:txt"] {
        assert!(!parse(text).is_empty(), "{text}");
    }
}

#[test]
fn a_plain_name_has_words_and_nothing_else() {
    for text in [
        "report",
        "quarterly report",
        "\"final report\"",
        "报告",
        "size:abc",
    ] {
        assert!(parse(text).is_plain_name(), "{text}");
    }
    for text in [
        "",
        "  ",
        "kind:image",
        "report kind:image",
        "report size:>1mb",
        "report date:today",
        "report ext:pdf",
        "report file:",
        "content:budget",
        "report content:budget",
        r"work\ report",
        "rep*",
        "rep?rt",
    ] {
        assert!(!parse(text).is_plain_name(), "{text}");
    }
}

#[test]
fn content_filters_preserve_literal_tokens() {
    for text in [
        r#"content:"multi word""#,
        "content:'multi word'",
        r#""content:multi word""#,
    ] {
        let q = SearchQuery::parse(text, now());
        assert_eq!(q.content_filter(), Some("multi word"));
        assert_eq!(q.name_filter(), None);
        assert!(!q.is_empty());
    }
    for text in ["content:", r#"content:"""#, r#"content:"   ""#] {
        let q = SearchQuery::parse(text, now());
        assert_eq!(q.content_filter(), None);
        assert_eq!(q.name_filter(), Some(text));
    }
    assert_eq!(
        SearchQuery::parse("content:foo", now()).content_filter(),
        Some("foo")
    );
    assert_eq!(
        SearchQuery::parse("content:a CONTENT:b", now()).content_filter(),
        Some("b")
    );
}

#[test]
fn tokenizer_and_name_groups() {
    for (input, expected) in [
        ("hello", "hello"),
        ("my file", "my file"),
        ("\"hello world\"", "hello world"),
        ("'hello world'", "hello world"),
        ("  my\tfile\n", "my file"),
        ("\"hello world", "hello world"),
        ("'hello world", "hello world"),
        ("\"a'b\"", "a'b"),
        ("'a\"b'", "a\"b"),
        ("\"a\"b", "a b"),
        ("ab\"cd ef", "ab\"cd ef"),
        ("\"a\\\"b", "a\\ b"),
    ] {
        assert_eq!(parse(input).name_filter(), Some(expected), "{input}");
    }
    assert_eq!(tokenize("\"\" 'a b' c"), ["", "a b", "c"]);
    assert_eq!(parse("\"kind:image\"").kind_filter(), Some(FileKind::Image));
    assert_eq!(parse("'KiNd: IMAGE'").kind_filter(), Some(FileKind::Image));
    assert_eq!(
        parse("\"annual report\"").name_matcher().unwrap().terms(),
        &["ANNUALREPORT"]
    );
    assert_eq!(
        parse("annual report").name_matcher().unwrap().terms(),
        &["ANNUAL", "REPORT"]
    );
    assert!(parse("project budget").matches(&entry("budget_for_project.xlsx")));
    assert!(!parse("\"project budget\"").matches(&entry("budget_for_project.xlsx")));
}

#[test]
fn all_kind_aliases_and_exact_extension_sets() {
    let cases = [
        (FileKind::Image, "image images photo photos picture pictures pic img", ".jpg .jpeg .png .gif .bmp .webp .ico .tiff .tif .svg .raw .cr2 .nef .heic .heif .avif .jxl"),
        (FileKind::Video, "video videos movie movies film", ".mp4 .avi .mkv .mov .wmv .flv .webm .m4v .mpg .mpeg .3gp .ogv .ts"),
        (FileKind::Audio, "audio music sound sounds song songs", ".mp3 .wav .flac .aac .ogg .wma .m4a .opus .aiff .ape .alac"),
        (FileKind::Document, "document documents doc docs text", ".pdf .doc .docx .xls .xlsx .ppt .pptx .txt .rtf .odt .ods .odp .csv .md .epub"),
        (FileKind::Archive, "archive archives zip compressed", ".zip .rar .7z .tar .gz .bz2 .xz .zst .cab .dmg .tgz"),
        (FileKind::Code, "code source script scripts program", ".cs .js .ts .py .java .cpp .c .h .hpp .go .rs .rb .php .swift .kt .scala .lua .html .htm .css .scss .less .json .xml .yaml .yml .toml .ini .cfg .sh .bat .ps1 .sql"),
        (FileKind::Executable, "executable executables exe app application", ".exe .msi .dll .sys .com .bat .cmd .ps1 .sh .app .apk .deb .rpm"),
        (FileKind::Font, "font fonts", ".ttf .otf .woff .woff2 .eot .fon"),
    ];
    for (kind, aliases, extensions) in cases {
        let expected: Vec<_> = extensions.split_whitespace().collect();
        assert_eq!(kind.extensions(), expected);
        for alias in aliases.split_whitespace() {
            let q = parse(&format!("KiNd:{}", alias.to_uppercase()));
            assert_eq!(q.kind_filter(), Some(kind));
            assert_eq!(q.name_filter(), None);
            for ext in &expected {
                let name = format!("file{}", ext.to_uppercase());
                assert!(q.matches(&entry(&name)), "{alias} {name}");
                assert!(!q.matches(&EntryFacts {
                    is_dir: true,
                    ..entry(&name)
                }));
            }
            for name in ["extensionless", "file.", "file.unknown"] {
                assert!(!q.matches(&entry(name)), "{alias} {name}");
            }
        }
    }
    assert!(parse("kind:image").matches(&entry("file.Png")));
    for ext in ["ts", "bat", "ps1", "sh"] {
        assert!(parse("kind:code").matches(&entry(&format!("file.{ext}"))));
        let other = if ext == "ts" { "video" } else { "exe" };
        assert!(parse(&format!("kind:{other}")).matches(&entry(&format!("file.{ext}"))));
    }
    assert!(parse("kind:archive").matches(&entry("a.tar.gz")));
}

#[test]
fn size_presets_numeric_units_operators_and_decimals() {
    let cases = [
        ("empty", Op::Equals, 0),
        ("tiny", Op::LessThan, 16 * 1024),
        ("small", Op::LessThan, 1024 * 1024),
        ("medium", Op::GreaterOrEqual, 1024 * 1024),
        ("large", Op::GreaterThan, 128 * 1024 * 1024),
        ("huge", Op::GreaterThan, 1024 * 1024 * 1024),
        ("gigantic", Op::GreaterThan, 1024 * 1024 * 1024),
        (">1MB", Op::GreaterThan, 1_048_576),
        ("<100KB", Op::LessThan, 102_400),
        (">=500B", Op::GreaterOrEqual, 500),
        ("<=2GB", Op::LessOrEqual, 2_147_483_648),
        ("=10MB", Op::Equals, 10_485_760),
        ("1GB", Op::GreaterOrEqual, 1_073_741_824),
        (">1mb", Op::GreaterThan, 1_048_576),
        (">1024", Op::GreaterThan, 1024),
        (">1TB", Op::GreaterThan, 1_099_511_627_776),
        (">1.5MB", Op::GreaterThan, 1_572_864),
        ("1.9b", Op::GreaterOrEqual, 1),
        ("0.001kb", Op::GreaterOrEqual, 1),
        ("0", Op::GreaterOrEqual, 0),
        ("18446744073709551615", Op::GreaterOrEqual, u64::MAX),
    ];
    for (value, op, bytes) in cases {
        let q = parse(&format!("SIZE:{value}"));
        assert_eq!(q.size_filter(), Some((op, bytes)), "{value}");
        for size in [
            bytes.saturating_sub(1),
            bytes,
            bytes.saturating_add(1),
            u64::MAX,
        ] {
            let expected = match op {
                Op::Equals => size == bytes,
                Op::LessThan => size < bytes,
                Op::LessOrEqual => size <= bytes,
                Op::GreaterThan => size > bytes,
                Op::GreaterOrEqual => size >= bytes,
            };
            let file = EntryFacts { size, ..entry("a") };
            assert_eq!(q.matches(&file), expected, "{value} {size}");
            assert!(!q.matches(&EntryFacts {
                is_dir: true,
                ..file
            }));
        }
    }
    assert_eq!(
        parse("'size:1.5 MB'").size_filter(),
        Some((Op::GreaterOrEqual, 1_572_864))
    );
    assert_eq!(
        parse("size:1 MB").size_filter(),
        Some((Op::GreaterOrEqual, 1))
    );
    assert_eq!(parse("size:1 MB").name_filter(), Some("MB"));
}

#[test]
fn invalid_values_are_whole_name_tokens() {
    for input in [
        "kind:unknown",
        "kind:",
        "size:",
        "date:notadate",
        "date:",
        "ext:",
        "ext:;;",
        "size:abc",
        "size:-1",
        "size:>",
        "size:1kib",
        "size:1.",
        "size:.5mb",
        "size:1e3",
        "size:1,5mb",
        "size:>>1",
        "size:1mb2",
        "size:18446744073709551616",
        "size:18446744073709551615tb",
        "date:2024/01/01",
        "date:20240101",
        "date:2024-13-01",
        "date:2024-02-30",
        "date:2023-02-29",
        "date:1900-02-29",
        "date:0000-01-01",
        "date:2024-00-01",
        "date:2024-01-00",
        "date:2024-1-01",
        "date:>2024-01-01junk",
        "modified:today",
        "created:today",
        "type:image",
        "OR",
        "AND",
        "NOT",
        "-foo",
        "!bar",
        "(foo)",
        "1..2",
    ] {
        let q = parse(input);
        assert_eq!(q.name_filter(), Some(input), "{input}");
        assert_eq!(q.kind_filter(), None);
        assert_eq!(q.size_filter(), None);
        assert_eq!(q.date_filter(), None);
        assert_eq!(q.extensions(), None);
    }
}

#[test]
fn date_presets_monday_sunday_month_year_and_leap_boundaries() {
    for (today, yesterday, monday, last_monday, month, last_month, year, last_year) in [
        (
            (2024, 7, 4),
            (2024, 7, 3),
            (2024, 7, 1),
            (2024, 6, 24),
            (2024, 7, 1),
            (2024, 6, 1),
            (2024, 1, 1),
            (2023, 1, 1),
        ),
        (
            (2024, 7, 1),
            (2024, 6, 30),
            (2024, 7, 1),
            (2024, 6, 24),
            (2024, 7, 1),
            (2024, 6, 1),
            (2024, 1, 1),
            (2023, 1, 1),
        ),
        (
            (2024, 7, 7),
            (2024, 7, 6),
            (2024, 7, 1),
            (2024, 6, 24),
            (2024, 7, 1),
            (2024, 6, 1),
            (2024, 1, 1),
            (2023, 1, 1),
        ),
        (
            (2023, 1, 1),
            (2022, 12, 31),
            (2022, 12, 26),
            (2022, 12, 19),
            (2023, 1, 1),
            (2022, 12, 1),
            (2023, 1, 1),
            (2022, 1, 1),
        ),
        (
            (2024, 3, 1),
            (2024, 2, 29),
            (2024, 2, 26),
            (2024, 2, 19),
            (2024, 3, 1),
            (2024, 2, 1),
            (2024, 1, 1),
            (2023, 1, 1),
        ),
        (
            (2000, 3, 1),
            (2000, 2, 29),
            (2000, 2, 28),
            (2000, 2, 21),
            (2000, 3, 1),
            (2000, 2, 1),
            (2000, 1, 1),
            (1999, 1, 1),
        ),
    ] {
        for (preset, expected) in [
            ("today", today),
            ("yesterday", yesterday),
            ("thisweek", monday),
            ("lastweek", last_monday),
            ("thismonth", month),
            ("lastmonth", last_month),
            ("thisyear", year),
            ("lastyear", last_year),
        ] {
            let now =
                LocalDateTime::new(today.0, today.1, today.2, 23, 59, 59, 999_999_999).unwrap();
            let q = SearchQuery::parse(&format!("DATE:{}", preset.to_uppercase()), now);
            assert_eq!(
                q.date_filter(),
                Some((Op::GreaterOrEqual, day(expected.0, expected.1, expected.2))),
                "{today:?} {preset}"
            );
            assert!(q.matches(&EntryFacts {
                modified: Some(day(2099, 1, 1)),
                ..entry("future")
            }));
        }
    }
}

#[test]
fn date_operators_midnight_same_day_missing_time_and_folders() {
    for (text, op, expected) in [
        (">2024-01-01", Op::GreaterThan, day(2024, 1, 1)),
        ("<2024-12-31", Op::LessThan, day(2024, 12, 31)),
        (">=2024-06-15", Op::GreaterOrEqual, day(2024, 6, 15)),
        ("<=2023-03-20", Op::LessOrEqual, day(2023, 3, 20)),
        ("=2024-07-04", Op::Equals, day(2024, 7, 4)),
        ("2024-01-01", Op::GreaterOrEqual, day(2024, 1, 1)),
    ] {
        assert_eq!(
            parse(&format!("date:{text}")).date_filter(),
            Some((op, expected))
        );
    }
    for (op, expected) in [
        ("=", true),
        (">", true),
        ("<", false),
        (">=", true),
        ("<=", false),
    ] {
        let q = parse(&format!("date:{op}2024-07-04"));
        for is_dir in [true, false] {
            assert_eq!(
                q.matches(&EntryFacts {
                    is_dir,
                    ..entry("x")
                }),
                expected,
                "{op}"
            );
            assert!(!q.matches(&EntryFacts {
                is_dir,
                modified: None,
                ..entry("x")
            }));
        }
    }
    for (op, expected) in [
        ("=", true),
        (">", false),
        ("<", false),
        (">=", true),
        ("<=", true),
    ] {
        assert_eq!(
            parse(&format!("date:{op}2024-07-04")).matches(&EntryFacts {
                modified: Some(day(2024, 7, 4)),
                ..entry("x")
            }),
            expected
        );
    }
    assert!(parse("date:>2024-07-04").matches(&EntryFacts {
        modified: Some(LocalDateTime::new(2024, 7, 4, 0, 0, 0, 1).unwrap()),
        ..entry("x")
    }));
    assert!(!parse("date:=2024-07-04").matches(&EntryFacts {
        modified: Some(day(2024, 7, 5)),
        ..entry("x")
    }));
    assert!(LocalDateTime::midnight(2000, 2, 29).is_some());
    assert!(LocalDateTime::midnight(1900, 2, 29).is_none());
    for (h, m, s, n) in [
        (24, 0, 0, 0),
        (0, 60, 0, 0),
        (0, 0, 60, 0),
        (0, 0, 0, 1_000_000_000),
    ] {
        assert!(LocalDateTime::new(2024, 1, 1, h, m, s, n).is_none());
    }
    for preset in ["yesterday", "lastweek", "lastmonth", "lastyear"] {
        let text = format!("date:{preset}");
        assert_eq!(
            SearchQuery::parse(&text, day(1, 1, 1)).name_filter(),
            Some(text.as_str())
        );
    }
}

#[test]
fn extensions_normalization_last_segment_and_directories() {
    for (text, expected) in [
        ("ext:.pdf", ".pdf"),
        ("ext:txt", ".txt"),
        ("EXT:.docx", ".docx"),
        ("ext:jpg;png;gif", ".jpg;.png;.gif"),
        ("ext:.jpg;.png;.gif", ".jpg;.png;.gif"),
        ("ext:jpg;.png;gif", ".jpg;.png;.gif"),
        ("ext:doc;docx", ".doc;.docx"),
        ("ext:jpg; png; gif", ".jpg"),
        ("'ext: jpg; png; gif '", ".jpg;.png;.gif"),
    ] {
        assert_eq!(
            parse(text).extensions().unwrap().join(";"),
            expected,
            "{text}"
        );
    }
    assert_eq!(parse("ext:jpg; png; gif").name_filter(), Some("png; gif"));
    for name in ["a.JPG", "a.pNg", "a.gif"] {
        let q = parse("ext:jpg;png;gif");
        assert!(q.matches(&entry(name)));
        assert!(!q.matches(&EntryFacts {
            is_dir: true,
            ..entry(name)
        }));
    }
    assert!(!parse("ext:jpg;png;gif").matches(&entry("a.pdf")));
    assert!(parse("ext:gz").matches(&entry("a.tar.gz")));
    assert!(!parse("ext:tar.gz").matches(&entry("a.tar.gz")));
    assert!(!parse("ext:txt").matches(&entry("txt")));
    assert!(!parse("ext:.").matches(&entry("file.")));
}

#[test]
fn overrides_and_combined_examples() {
    let q =
        parse("kind:doc kind:video size:>1mb size:<10mb date:today date:yesterday ext:txt ext:mp4");
    assert_eq!(q.kind_filter(), Some(FileKind::Video));
    assert_eq!(q.size_filter(), Some((Op::LessThan, 10_485_760)));
    assert_eq!(q.date_filter(), Some((Op::GreaterOrEqual, day(2024, 7, 3))));
    assert_eq!(q.extensions().unwrap(), &[".mp4"]);
    let q = parse("kind:image kind:unknown");
    assert_eq!(q.kind_filter(), Some(FileKind::Image));
    assert_eq!(q.name_filter(), Some("kind:unknown"));
    assert_eq!(parse("kind:image photo").name_filter(), Some("photo"));
    assert_eq!(
        parse("my vacation kind:image photos").name_filter(),
        Some("my vacation photos")
    );
    let q = parse("kind:video size:>1MB ext:.mp4 vacation");
    assert_eq!(q.kind_filter(), Some(FileKind::Video));
    assert_eq!(q.size_filter(), Some((Op::GreaterThan, 1_048_576)));
    assert_eq!(q.extensions().unwrap(), &[".mp4"]);
    assert_eq!(q.name_filter(), Some("vacation"));
    assert!(q.matches(&EntryFacts {
        size: 2_000_000,
        ..entry("vacation.mp4")
    }));
    assert!(!q.matches(&EntryFacts {
        size: 2_000_000,
        ..entry("vacation.avi")
    }));
    assert!(!q.matches(&EntryFacts {
        size: 2_000_000,
        ..entry("work.mp4")
    }));
    assert!(!q.matches(&entry("vacation.mp4")));
    let q = parse("size:large date:thisweek");
    assert_eq!(q.size_filter(), Some((Op::GreaterThan, 134_217_728)));
    assert_eq!(q.date_filter(), Some((Op::GreaterOrEqual, day(2024, 7, 1))));
    assert!(parse("kind:image size:large ext:.jpg")
        .name_filter()
        .is_none());
    let q = parse("kind:document \"annual report\"");
    assert_eq!(q.kind_filter(), Some(FileKind::Document));
    assert_eq!(q.name_filter(), Some("annual report"));
    let q = parse("kind:doc size:>1mb date:today ext:pdf budjet");
    let good = EntryFacts {
        size: 2_000_000,
        ..entry("budget.pdf")
    };
    assert!(q.matches(&good));
    assert!(!q.matches(&EntryFacts {
        modified: Some(day(2024, 7, 3)),
        ..good
    }));
}

#[test]
fn every_legacy_matching_row_and_additional_unicode() {
    for (query, name, expected) in [
        ("财务", "年度财务报告.pdf", true),
        ("年度 报告", "年度财务报告.pdf", true),
        ("project budget", "budget_for_project_2026.xlsx", true),
        ("comfyui shared", "ComfyUI-Shared", true),
        ("ｒｅｐｏｒｔ", "Report.pdf", true),
        ("repotr", "report.pdf", true),
        ("budjet", "budget.pdf", true),
        ("reort", "report.pdf", true),
        ("reeport", "report.pdf", true),
        ("ax", "abc.txt", false),
        ("报告", "报表.docx", false),
        ("invoice", "landscape.png", false),
        ("budjet ext:pdf", "budget.xlsx", false),
        ("budjet ext:pdf", "budget.pdf", true),
        ("budjet kind:image", "budget.pdf", false),
        ("*.txt", "report.txt", true),
        ("*.txt", "report.txt.bak", false),
        ("report*", "my-report.pdf", false),
        ("file?.txt", "file12.txt", false),
        ("预算 报告", "项目预算-年度报告.pdf", true),
        ("𠮷野家", "野家预算.xlsx", false),
        ("𠮷 野家", "𠮷-野家.txt", true),
        ("野𠮷家店", "野家店.txt", true),
        ("reprot", "myreport.pdf", false),
        ("reprot", "report.pdf", true),
        ("---", "abc.txt", false),
        ("---", "abc---def.txt", true),
        ("report report ---", "Report.pdf", true),
        ("report", "Ｒｅｐｏｒｔ.pdf", true),
        ("café", "cafe\u{301}.txt", true),
        ("𐐀", "𐐨.txt", true),
        ("𠮷ab店", "𠮷ba店.txt", true),
        ("😀", "abc😀def", true),
        ("reprot", "reporting.pdf", false),
        ("invoice", "invoicing.pdf", false),
    ] {
        let q = parse(query);
        assert_eq!(q.matches(&entry(name)), expected, "{query} / {name}");
        let mut scratch = MatchScratch::default();
        assert_eq!(q.matches_with_scratch(&entry(name), &mut scratch), expected);
        if q.kind_filter().is_none() && q.extensions().is_none() {
            assert_eq!(
                q.matches(&EntryFacts {
                    is_dir: true,
                    ..entry(name)
                }),
                expected
            );
        }
    }
}

#[test]
fn reusable_public_matching_pieces() {
    assert_eq!(compact("Ｒｅｐｏｒｔ-2024.pdf"), "REPORT2024PDF");
    assert_eq!(
        split_words("Ｒｅｐｏｒｔ-2024.pdf"),
        ["REPORT", "2024", "PDF"]
    );
    let matcher = NameMatcher::new("report REPORT ---", &["report", "REPORT", "---"]);
    assert_eq!(matcher.compact_query(), "REPORTREPORT");
    assert_eq!(matcher.terms(), &["REPORT"]);
    for (a, b, expected) in [
        ("", "", true),
        ("A", "", true),
        ("", "A", true),
        ("AB", "", false),
        ("REPORT", "REPORT", true),
        ("REPOTR", "REPORT", true),
        ("REORT", "REPORT", true),
        ("REEPORT", "REPORT", true),
        ("BUDJET", "BUDGET", true),
        ("ABC", "CBA", false),
        ("ABC", "BCA", false),
        ("𠮷野家店", "野家店", true),
        ("ABCD", "ABDC", true),
    ] {
        assert_eq!(one_edit_apart(a, b), expected, "{a} / {b}");
        assert_eq!(one_edit_apart(b, a), expected);
    }
    let mut scratch = MatchScratch::default();
    let matcher = NameMatcher::new("reprot 2024", &["reprot", "2024"]);
    for _ in 0..3 {
        assert!(matcher.matches_with_scratch("report-2024.pdf", &mut scratch));
        assert!(!matcher.matches_with_scratch("other.pdf", &mut scratch));
        assert!(matcher.matches_with_scratch(
            &format!("{}-report-2024.pdf", "x".repeat(500)),
            &mut scratch
        ));
        assert!(matcher.matches_with_scratch("2024_report.txt", &mut scratch));
    }
    fn shareable<T: Send + Sync>() {}
    shareable::<SearchQuery>();
    shareable::<NameMatcher>();
}

#[test]
fn wildcards_legacy_cases_anchoring_and_scalar_semantics() {
    for (pattern, yes, no) in [
        (
            "*.exe",
            vec!["notepad.exe", "calc.exe"],
            vec!["notepad.txt"],
        ),
        (
            "test?.doc",
            vec!["test1.doc", "testA.doc"],
            vec!["test12.doc", "test.doc"],
        ),
        (
            "report*2024?.pdf",
            vec!["report_annual_2024A.pdf"],
            vec!["report_2024AB.pdf"],
        ),
        (
            "*.EXE",
            vec!["notepad.exe", "NOTEPAD.EXE", "Calc.Exe"],
            vec!["x.exe.bak"],
        ),
        ("*", vec!["anything.txt", ""], vec![]),
        ("file[*].txt", vec!["file[test].txt"], vec!["fileX.txt"]),
        (
            "a* b",
            vec!["a b", "annual b"],
            vec!["ab", "annual_b", "xa b"],
        ),
        (
            "file?.txt",
            vec!["file𠮷.txt", "file😀.txt"],
            vec!["file12.txt"],
        ),
        ("*.txt", vec!["report.txt"], vec!["report.txt.bak"]),
        ("report*", vec!["report.pdf"], vec!["my-report.pdf"]),
        ("reprot*", vec!["reprot.pdf"], vec!["report.pdf"]),
        ("Ａ*", vec!["ａbc"], vec!["abc"]),
    ] {
        let q = parse(pattern);
        assert!(q.wildcard_matcher().is_some());
        assert!(q.name_matcher().is_none());
        assert_eq!(q.name_filter(), Some(pattern));
        for name in yes {
            assert!(q.matches(&entry(name)), "{pattern} / {name}");
        }
        for name in no {
            assert!(!q.matches(&entry(name)), "{pattern} / {name}");
        }
    }
    for text in ["hello", "file[1].txt"] {
        assert!(parse(text).wildcard_matcher().is_none());
    }
    for pattern in [
        "*.txt",
        "report*",
        "*a*",
        "**a",
        "file?.doc",
        "*?*",
        "a*b*c",
    ] {
        assert!(parse(pattern).wildcard_matcher().is_some());
    }
    assert!(!parse("*a*a*a*b").matches(&entry(&"a".repeat(200))));
    assert!(parse("a*b*c").matches(&entry("aaabbbccc")));
    let cjk: String = (0..255)
        .map(|i| char::from_u32(0x4e00 + i * 7).unwrap())
        .collect();
    let q = parse(&format!("*{cjk}"));
    assert!(q.matches(&entry(&format!("앞부분_{cjk}"))));
    assert!(!q.matches(&entry(&cjk[cjk.char_indices().nth(1).unwrap().0..])));
    let tail = "a".repeat(250);
    let q = parse(&format!("*x*{tail}"));
    for name in [format!("px{tail}"), format!("X{}", tail.to_uppercase())] {
        assert!(q.matches(&entry(&name)));
    }
    for name in [format!("x{}", &tail[1..]), format!("q{tail}")] {
        assert!(!q.matches(&entry(&name)));
    }
    let q = parse("*.pdf date:today");
    assert!(q.wildcard_matcher().unwrap().matches("report.pdf"));
    assert_eq!(q.date_filter(), Some((Op::GreaterOrEqual, day(2024, 7, 4))));
}

#[test]
fn pathological_wildcard_is_bounded() {
    let matcher = WildcardMatcher::new("*a*a*a*a*a*b");
    let name = "a".repeat(10_000);
    let start = Instant::now();
    assert!(!matcher.matches(&name));
    assert!(
        start.elapsed() < Duration::from_millis(50),
        "elapsed: {:?}",
        start.elapsed()
    );
}

#[test]
fn wildcard_matches_small_exhaustive_reference() {
    fn reference(p: &[char], n: &[char]) -> bool {
        match p.split_first() {
            None => n.is_empty(),
            Some(('*', tail)) => reference(tail, n) || (!n.is_empty() && reference(p, &n[1..])),
            Some((c, tail)) => {
                !n.is_empty() && (*c == '?' || *c == n[0]) && reference(tail, &n[1..])
            }
        }
    }
    fn strings(alphabet: &[char], max: usize) -> Vec<String> {
        let mut all = vec![String::new()];
        let mut level = vec![String::new()];
        for _ in 0..max {
            level = level
                .iter()
                .flat_map(|s| alphabet.iter().map(move |c| format!("{s}{c}")))
                .collect();
            all.extend(level.iter().cloned());
        }
        all
    }
    for pattern in strings(&['a', 'b', '*', '?'], 4) {
        let matcher = WildcardMatcher::new(&pattern);
        for name in strings(&['a', 'b'], 4) {
            assert_eq!(
                matcher.matches(&name),
                reference(
                    &pattern.chars().collect::<Vec<_>>(),
                    &name.chars().collect::<Vec<_>>()
                ),
                "{pattern} / {name}"
            );
        }
    }
}

#[test]
fn listary_shorthand_filters_case_quotes_trailing_terms_and_overrides() {
    let dir_entry = |name| EntryFacts {
        is_dir: true,
        ..entry(name)
    };

    // Standalone `folder:` and `file:` are non-empty filters.
    let folder_only = parse("folder:");
    assert!(!folder_only.is_empty());
    assert_eq!(folder_only.directory_filter(), Some(true));
    assert_eq!(folder_only.name_filter(), None);
    assert!(folder_only.matches(&dir_entry("Projects")));
    assert!(folder_only.matches(&dir_entry("archive.pdf")));
    assert!(!folder_only.matches(&entry("Projects")));
    assert!(!folder_only.matches(&entry("archive.pdf")));

    let file_only = parse("file:");
    assert!(!file_only.is_empty());
    assert_eq!(file_only.directory_filter(), Some(false));
    assert_eq!(file_only.name_filter(), None);
    assert!(file_only.matches(&entry("README")));
    assert!(file_only.matches(&entry("archive.pdf")));
    assert!(!file_only.matches(&dir_entry("README")));
    assert!(!file_only.matches(&dir_entry("archive.pdf")));

    // `doc:`, `pic:`, `video:`, `audio:` match their corresponding FileKind and exclude folders.
    let kind_cases = [
        ("doc:", FileKind::Document, "report.pdf", "photo.png"),
        ("pic:", FileKind::Image, "photo.png", "report.pdf"),
        ("video:", FileKind::Video, "clip.mp4", "song.mp3"),
        ("audio:", FileKind::Audio, "song.mp3", "clip.mp4"),
    ];
    for (filter, expected_kind, hit, miss) in kind_cases {
        for candidate in [filter.to_owned(), filter.to_uppercase()] {
            let q = parse(&candidate);
            assert!(!q.is_empty(), "{candidate}");
            assert_eq!(q.kind_filter(), Some(expected_kind), "{candidate}");
            assert_eq!(q.name_filter(), None, "{candidate}");
            assert!(q.matches(&entry(hit)), "{candidate} hit {hit}");
            assert!(!q.matches(&entry(miss)), "{candidate} miss {miss}");
            assert!(!q.matches(&dir_entry(hit)), "{candidate} dir {hit}");
        }
    }

    // Case-insensitive prefixes and inline trailing text / path terms.
    for query in ["doc:报告", "doc: 报告", "DoC:报告", "DOC: 报告"] {
        let q = parse(query);
        assert_eq!(q.kind_filter(), Some(FileKind::Document), "{query}");
        assert_eq!(q.name_filter(), Some("报告"), "{query}");
        assert!(q.matches(&entry("年度报告.pdf")), "{query}");
        assert!(!q.matches(&entry("其他说明.pdf")), "{query}");
        assert!(!q.matches(&entry("年度报告.png")), "{query}");
    }

    let folder_path = parse(r"FoLdEr:工作\");
    assert_eq!(folder_path.directory_filter(), Some(true));
    assert_eq!(folder_path.path_terms(), &["工作"]);
    assert_eq!(folder_path.name_filter(), None);

    let file_path_and_name = parse(r"FILE:2026/预算\ 报表");
    assert_eq!(file_path_and_name.directory_filter(), Some(false));
    assert_eq!(file_path_and_name.path_terms(), &["2026", "预算"]);
    assert_eq!(file_path_and_name.name_filter(), Some("报表"));

    // Text after `:` is treated as an ordinary token, never re-parsed as another filter.
    for (input, expected_name) in [("folder:kind", "kind"), ("folder:kind:doc", "kind:doc")] {
        let q = parse(input);
        assert_eq!(q.directory_filter(), Some(true), "{input}");
        assert_eq!(q.kind_filter(), None, "{input}");
        assert_eq!(q.name_filter(), Some(expected_name), "{input}");
    }

    // Quoted tokens remain literal name queries.
    for quoted in [
        "\"doc:报告\"",
        "'doc:报告'",
        "\"folder:工作\\\"",
        "'file:report'",
        "\"pic:\"",
        "\"video:clip\"",
        "\"audio:song\"",
    ] {
        let q = parse(quoted);
        let unquoted = &quoted[1..quoted.len() - 1];
        assert_eq!(q.directory_filter(), None, "{quoted}");
        assert_eq!(q.kind_filter(), None, "{quoted}");
        assert!(q.path_terms().is_empty(), "{quoted}");
        assert_eq!(q.name_filter(), Some(unquoted), "{quoted}");
    }

    // Later filters of the same category override earlier ones.
    assert_eq!(parse("folder: file:").directory_filter(), Some(false));
    assert_eq!(parse("file: folder:").directory_filter(), Some(true));
    assert_eq!(
        parse("doc: pic: video: audio:").kind_filter(),
        Some(FileKind::Audio)
    );
    assert_eq!(
        parse("audio: kind:doc").kind_filter(),
        Some(FileKind::Document)
    );
    assert_eq!(
        parse("kind:video pic:").kind_filter(),
        Some(FileKind::Image)
    );

    // Combining `folder:` with file-only filters naturally matches nothing.
    for impossible in [
        "folder: doc:",
        "folder: kind:image",
        "folder: size:>0",
        "folder: ext:pdf",
    ] {
        let q = parse(impossible);
        assert!(!q.matches(&dir_entry("report.pdf")), "{impossible}");
        assert!(!q.matches(&entry("report.pdf")), "{impossible}");
    }
}
