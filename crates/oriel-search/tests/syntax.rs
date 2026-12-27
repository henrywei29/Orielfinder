use oriel_search::{
    is_content_filter, matched_ranges, CompareOp as Op, EntryFacts, FileKind, LocalDateTime,
    NameScorer, PreparedName, SearchQuery,
};

fn now() -> LocalDateTime {
    LocalDateTime::new(2026, 7, 15, 18, 45, 12, 345_678_901).unwrap()
}

fn moment(year: i32, month: u8, day: u8, h: u8, m: u8, s: u8, ns: u32) -> LocalDateTime {
    LocalDateTime::new(year, month, day, h, m, s, ns).unwrap()
}

fn start_of(year: i32, month: u8, day: u8) -> LocalDateTime {
    LocalDateTime::midnight(year, month, day).unwrap()
}

fn end_of(year: i32, month: u8, day: u8) -> LocalDateTime {
    moment(year, month, day, 23, 59, 59, 999_999_999)
}

fn parse(text: &str) -> SearchQuery {
    SearchQuery::parse(text, now())
}

fn file(name: &str) -> EntryFacts<'_> {
    EntryFacts {
        name,
        is_dir: false,
        size: 1024,
        modified: Some(now()),
    }
}

fn folder(name: &str) -> EntryFacts<'_> {
    EntryFacts {
        is_dir: true,
        size: 0,
        ..file(name)
    }
}

fn dated(is_dir: bool, modified: Option<LocalDateTime>) -> EntryFacts<'static> {
    EntryFacts {
        name: "item.txt",
        is_dir,
        size: 1024,
        modified,
    }
}

fn sized(is_dir: bool, size: u64) -> EntryFacts<'static> {
    EntryFacts {
        name: "item.bin",
        is_dir,
        size,
        modified: Some(now()),
    }
}

fn assert_plain_name_token(input: &str) {
    let q = parse(input);
    assert!(q.is_plain_name(), "{input} should be a plain name");
    assert_eq!(q.name_filter(), Some(input), "{input}");
    assert!(q.path_terms().is_empty(), "{input}");
    assert_eq!(q.directory_filter(), None, "{input}");
    assert_eq!(q.kind_filter(), None, "{input}");
    assert_eq!(q.size_filter(), None, "{input}");
    assert_eq!(q.size_range(), None, "{input}");
    assert_eq!(q.date_filter(), None, "{input}");
    assert_eq!(q.date_range(), None, "{input}");
    assert_eq!(q.extensions(), None, "{input}");
    assert_eq!(q.content_filter(), None, "{input}");
}

#[test]
fn chinese_colon_works_for_every_known_prefix() {
    for text in [
        "content：预算",
        "CONTENT：预算",
        r#"content："两个 词""#,
        "content：'两个 词'",
        r#""content：两个 词""#,
    ] {
        let expected = if text.contains("两个") {
            "两个 词"
        } else {
            "预算"
        };
        let q = parse(text);
        assert_eq!(q.content_filter(), Some(expected), "{text}");
        assert_eq!(q.name_filter(), None, "{text}");
        assert!(!q.is_plain_name(), "{text}");
    }
    for word in ["content:", "content：", "CONTENT：预算", r#"content:"词"#] {
        assert!(is_content_filter(word), "{word}");
    }
    for word in ["报告：2026", "foo：bar", "-content：预算", "content"] {
        assert!(!is_content_filter(word), "{word}");
    }

    assert_eq!(
        parse("date：2026-07-15").date_filter(),
        Some((Op::Equals, start_of(2026, 7, 15)))
    );
    assert_eq!(
        parse("ext：pdf;docx").extensions(),
        Some(&[".pdf".to_owned(), ".docx".to_owned()][..])
    );
    assert_eq!(parse("kind：image").kind_filter(), Some(FileKind::Image));
    assert_eq!(
        parse(r#""kind：image""#).kind_filter(),
        Some(FileKind::Image)
    );
    assert_eq!(
        parse("size：>1mb").size_filter(),
        Some((Op::GreaterThan, 1_048_576))
    );
    assert_eq!(
        parse("'size：10 mb..1 gb'").size_range(),
        Some((10 * 1_048_576, 1_073_741_824))
    );

    let folder_q = parse(r"folder：工作\报告");
    assert_eq!(folder_q.directory_filter(), Some(true));
    assert_eq!(folder_q.path_terms(), ["工作"]);
    assert_eq!(folder_q.name_filter(), Some("报告"));

    let file_q = parse("file：报告");
    assert_eq!(file_q.directory_filter(), Some(false));
    assert_eq!(file_q.name_filter(), Some("报告"));

    for (query, kind) in [
        ("doc：发票", FileKind::Document),
        ("DOC：发票", FileKind::Document),
        ("pic：发票", FileKind::Image),
        ("video：发票", FileKind::Video),
        ("audio：发票", FileKind::Audio),
    ] {
        let q = parse(query);
        assert_eq!(q.kind_filter(), Some(kind), "{query}");
        assert_eq!(q.name_filter(), Some("发票"), "{query}");
        assert!(!q.is_plain_name(), "{query}");
    }
}

#[test]
fn chinese_colon_after_unknown_words_or_bad_values_stays_plain_name_text() {
    for input in [
        "报告：2026",
        "foo：bar",
        "会议纪要：第一版",
        "D：报告",
        "date：2024/01/01",
        "size：abc",
        "kind：unknown",
        "ext：",
        "content：",
        r#"content："""#,
    ] {
        assert_plain_name_token(input);
    }
    assert!(parse("报告：2026").matches(&file("年度报告：2026.docx")));

    for quoted in [r#""doc：报告""#, r#""folder：工作\""#] {
        let q = parse(quoted);
        assert!(q.is_plain_name(), "{quoted}");
        assert_eq!(q.name_filter(), Some(&quoted[1..quoted.len() - 1]));
    }
}

#[test]
fn unquoted_words_with_slashes_split_into_folders_and_trailing_name() {
    for query in [r"工作\报告", "工作/报告"] {
        let q = parse(query);
        assert_eq!(q.path_terms(), ["工作"], "{query}");
        assert_eq!(q.name_filter(), Some("报告"), "{query}");
        assert!(!q.is_plain_name(), "{query}");
    }

    let drive = parse(r"D:\工作\报告");
    assert_eq!(drive.path_terms(), ["D:", "工作"]);
    assert_eq!(drive.name_filter(), Some("报告"));

    let with_only = parse(r"folder:工作\报告");
    assert_eq!(with_only.directory_filter(), Some(true));
    assert_eq!(with_only.path_terms(), ["工作"]);
    assert_eq!(with_only.name_filter(), Some("报告"));

    // The trailing name still uses normal tolerant and pinyin matching.
    let typo = parse(r"工作\reprot");
    assert_eq!(typo.path_terms(), ["工作"]);
    assert!(typo.matches(&file("report.pdf")));
    let pinyin = parse(r"工作\baogao");
    assert_eq!(pinyin.path_terms(), ["工作"]);
    assert!(NameScorer::new(pinyin.name_filter().unwrap())
        .score(&PreparedName::new("年度报告.pdf"))
        .is_some());

    for bare_sep in [r"\", "/", r"\\", "//"] {
        let q = parse(bare_sep);
        assert!(q.is_empty(), "{bare_sep}");
        assert!(q.path_terms().is_empty(), "{bare_sep}");
        assert_eq!(q.name_filter(), None, "{bare_sep}");
    }

    let double_sep = parse(r"a\\b");
    assert_eq!(double_sep.path_terms(), ["a"]);
    assert_eq!(double_sep.name_filter(), Some("b"));

    let leading_sep = parse(r"\报告");
    assert!(leading_sep.path_terms().is_empty());
    assert_eq!(leading_sep.name_filter(), Some("报告"));

    // Recognized prefix with invalid value stays one literal word instead of splitting on `/`.
    assert_plain_name_token("date:2024/01/01");
}

#[test]
fn quoted_groups_with_backslashes_are_paths_while_forward_slashes_stay_names() {
    let spaced_folder = parse(r#""D:\My Projects\" 报告"#);
    assert_eq!(spaced_folder.path_terms(), ["D:", "My Projects"]);
    assert_eq!(spaced_folder.name_filter(), Some("报告"));
    assert!(!spaced_folder.is_plain_name());

    let folder_and_phrase = parse(r#""D:\My Projects\报告 2026""#);
    assert_eq!(folder_and_phrase.path_terms(), ["D:", "My Projects"]);
    assert_eq!(folder_and_phrase.name_filter(), Some("报告 2026"));
    assert!(folder_and_phrase.matches(&file("报告 2026.pdf")));
    assert!(!folder_and_phrase.matches(&file("2026 年度 报告.pdf")));

    let unclosed = parse(r#""D:\My Pro"#);
    assert_eq!(unclosed.path_terms(), ["D:"]);
    assert_eq!(unclosed.name_filter(), Some("My Pro"));

    let glued = parse(r#""a\"b"#);
    assert_eq!(glued.path_terms(), ["a"]);
    assert_eq!(glued.name_filter(), Some("b"));

    for content_with_backslash in [r#"content:"a\b""#, r#""content:a\b""#] {
        let q = parse(content_with_backslash);
        assert_eq!(q.content_filter(), Some(r"a\b"), "{content_with_backslash}");
        assert!(q.path_terms().is_empty(), "{content_with_backslash}");
        assert_eq!(q.name_filter(), None, "{content_with_backslash}");
    }

    let forward_slash = parse("'src/' main");
    assert!(forward_slash.is_plain_name());
    assert!(forward_slash.path_terms().is_empty());
    assert_eq!(forward_slash.name_filter(), Some("src/ main"));

    let quoted_only_prefix = parse(r#""folder:工作\""#);
    assert!(quoted_only_prefix.is_plain_name());
    assert!(quoted_only_prefix.path_terms().is_empty());
    assert_eq!(quoted_only_prefix.directory_filter(), None);
    assert_eq!(quoted_only_prefix.name_filter(), Some(r"folder:工作\"));
}

#[test]
fn more_than_sixty_four_folders_leaves_the_overflowing_word_as_name_text() {
    let sixty_four: String = (1..=64).map(|i| format!(r"f{i}\")).collect();
    let q64 = parse(&format!("{sixty_four} 报告"));
    assert_eq!(q64.path_terms().len(), 64);
    assert_eq!(q64.path_terms().last().copied(), Some("f64"));
    assert_eq!(q64.name_filter(), Some("报告"));

    let q65_next = parse(&format!(r"{sixty_four} f65\报告"));
    assert_eq!(q65_next.path_terms().len(), 64);
    assert_eq!(q65_next.name_filter(), Some(r"f65\报告"));

    let single_65 = format!(r"{sixty_four}f65\报告");
    assert_plain_name_token(&single_65);
}

#[test]
fn standalone_star_dot_extension_stays_wildcard_until_paired_with_other_words() {
    for alone in ["*.pdf", r"工作\*.pdf", "*.pdf date:2026"] {
        let q = parse(alone);
        assert_eq!(q.extensions(), None, "{alone}");
        assert!(q.wildcard_matcher().is_some(), "{alone}");
        assert!(q.matches(&file("发票.pdf")), "{alone}");
        assert!(q.matches(&folder("发票.pdf")), "{alone}");
    }
    assert_eq!(parse(r"工作\*.pdf").path_terms(), ["工作"]);

    for paired in ["*.pdf 发票", "发票 *.pdf", r"工作\*.pdf 发票"] {
        let q = parse(paired);
        assert_eq!(q.extensions(), Some(&[".pdf".to_owned()][..]), "{paired}");
        assert_eq!(q.name_filter(), Some("发票"), "{paired}");
        assert!(q.wildcard_matcher().is_none(), "{paired}");
        assert!(q.matches(&file("2026发票.pdf")), "{paired}");
        assert!(!q.matches(&folder("2026发票.pdf")), "{paired}");
        assert!(!q.matches(&file("2026发票.docx")), "{paired}");
    }

    let two_wildcards = parse("*.pdf *.doc");
    assert_eq!(
        two_wildcards.extensions(),
        Some(&[".pdf".to_owned(), ".doc".to_owned()][..])
    );
    assert_eq!(two_wildcards.name_filter(), None);
    assert!(two_wildcards.wildcard_matcher().is_none());
    assert!(two_wildcards.matches(&file("a.pdf")));
    assert!(two_wildcards.matches(&file("b.DOC")));
    assert!(!two_wildcards.matches(&folder("a.pdf")));

    let mixed = parse("*.pdf ext:doc 发票");
    assert_eq!(
        mixed.extensions(),
        Some(&[".doc".to_owned(), ".pdf".to_owned()][..])
    );
    assert_eq!(mixed.name_filter(), Some("发票"));
    assert!(mixed.matches(&file("发票.pdf")));
    assert!(mixed.matches(&file("发票.doc")));
    assert!(!mixed.matches(&file("发票.xlsx")));
}

#[test]
fn multi_dot_or_quoted_star_patterns_remain_whole_name_wildcards() {
    let tar_alone = parse("*.tar.gz");
    assert_eq!(tar_alone.extensions(), None);
    assert!(tar_alone.wildcard_matcher().is_some());
    assert!(tar_alone.matches(&file("备份.tar.gz")));
    assert!(!tar_alone.matches(&file("备份.gz")));

    let tar_with_word = parse("*.tar.gz 备份");
    assert_eq!(tar_with_word.extensions(), None);
    assert_eq!(tar_with_word.name_filter(), Some("*.tar.gz 备份"));
    assert!(tar_with_word.wildcard_matcher().is_some());
    assert!(tar_with_word.matches(&file("数据.tar.gz 备份")));
    assert!(!tar_with_word.matches(&file("备份.tar.gz")));

    let quoted_star = parse(r#""*.pdf" 发票"#);
    assert_eq!(quoted_star.extensions(), None);
    assert_eq!(quoted_star.name_filter(), Some("*.pdf 发票"));
    assert!(quoted_star.wildcard_matcher().is_some());
    assert!(quoted_star.matches(&file("合同.pdf 发票")));
    assert!(!quoted_star.matches(&file("发票.pdf")));
}

#[test]
fn leading_minus_excludes_literal_words_phrases_extensions_and_wildcards() {
    let word = parse("报告 -草稿");
    assert!(!word.is_plain_name());
    assert_eq!(word.name_filter(), Some("报告"));
    assert!(word.matches(&file("2026年度报告.pdf")));
    assert!(!word.matches(&file("2026年度报告-草稿.pdf")));

    let phrase = parse(r#"报告 -"第一 稿""#);
    assert!(!phrase.is_plain_name());
    assert!(phrase.matches(&file("报告-第一稿.docx")));
    assert!(!phrase.matches(&file("报告-第一 稿.docx")));

    for ext_query in ["报告 -ext:tmp;bak", "报告 -ext：.tmp;bak"] {
        let q = parse(ext_query);
        assert!(q.matches(&file("报告.pdf")), "{ext_query}");
        assert!(q.matches(&folder("报告")), "{ext_query}");
        assert!(!q.matches(&file("报告.tmp")), "{ext_query}");
        assert!(!q.matches(&file("报告.BAK")), "{ext_query}");
    }

    let star_ext = parse("报告 -*.bak");
    assert!(star_ext.matches(&file("报告.bak.pdf")));
    assert!(!star_ext.matches(&file("报告.bak")));
    assert!(!star_ext.matches(&folder("报告.BAK")));

    let prefix_glob = parse("报告 -草稿*");
    assert!(prefix_glob.matches(&file("年度草稿报告.pdf")));
    assert!(!prefix_glob.matches(&file("草稿年度报告.pdf")));

    let only_exclusion = parse("-草稿");
    assert!(!only_exclusion.is_empty());
    assert!(!only_exclusion.is_plain_name());
    assert_eq!(only_exclusion.name_filter(), None);
    assert!(only_exclusion.matches(&file("任意文件.txt")));
    assert!(only_exclusion.matches(&folder("任意文件夹")));
    assert!(!only_exclusion.matches(&file("草稿.txt")));
}

#[test]
fn exclusion_ignores_case_without_pinyin_or_typo_tolerance() {
    let case_fold = parse("report -DRAFT");
    assert!(case_fold.matches(&file("annual_report.pdf")));
    assert!(!case_fold.matches(&file("annual_draft_report.pdf")));
    assert!(!case_fold.matches(&file("年度Report_Draft.pdf")));

    let no_pinyin = parse("草稿 -caogao");
    assert!(no_pinyin.matches(&file("2026草稿.docx")));
    assert!(!no_pinyin.matches(&file("2026草稿_caogao.docx")));

    let no_typo = parse("report -reprot");
    assert!(no_typo.matches(&file("annual_report.pdf")));
    assert!(!no_typo.matches(&file("annual_reprot_report.pdf")));
}

#[test]
fn non_exclusion_dashes_and_unsupported_minus_prefixes_stay_plain_names() {
    for input in [
        "a-b",
        "2026-07",
        "报告 - 草稿",
        "-",
        "--",
        "---",
        r#"-"""#,
        r#"-"   ""#,
        r#"-""#,
        "-''",
        "-ext:",
        "-ext:;;",
        "-kind:image",
        "-date:2026",
        "-size:>1mb",
        r"-folder:工作\",
        r"-工作\",
    ] {
        assert_plain_name_token(input);
    }

    let spaced_dash = parse("报告 - 草稿");
    assert!(spaced_dash.matches(&file("报告-草稿.pdf")));

    let quoted_minus = parse(r#""-草稿""#);
    assert!(quoted_minus.is_plain_name());
    assert_eq!(quoted_minus.name_filter(), Some("-草稿"));
    assert!(quoted_minus.matches(&file("版本-草稿.pdf")));
}

#[test]
fn excluded_terms_are_never_highlighted() {
    let slices = |query: &str, name: &'static str| -> Vec<&'static str> {
        let q = parse(query);
        matched_ranges(&q, name)
            .into_iter()
            .map(|r| &name[r])
            .collect()
    };
    assert_eq!(slices("报告 -草稿", "2026年度报告.pdf"), ["报告"]);
    assert_eq!(slices("报告 -草稿", "草稿年度报告.pdf"), ["报告"]);
    assert!(slices("-草稿", "2026年度报告.pdf").is_empty());
    assert!(slices("-草稿", "草稿.pdf").is_empty());
}

#[test]
fn date_week_month_and_year_count_from_midnight_of_the_oldest_day() {
    for (preset, before, first_included) in [
        ("week", end_of(2026, 7, 7), start_of(2026, 7, 8)),
        ("month", end_of(2026, 6, 14), start_of(2026, 6, 15)),
        ("year", end_of(2025, 7, 14), start_of(2025, 7, 15)),
    ] {
        let q = parse(&format!("date:{preset}"));
        assert_eq!(q.date_filter(), Some((Op::GreaterOrEqual, first_included)));
        assert!(!q.matches(&dated(false, Some(before))), "{preset} before");
        assert!(
            q.matches(&dated(false, Some(first_included))),
            "{preset} start"
        );
        assert!(
            q.matches(&dated(true, Some(first_included))),
            "{preset} dir"
        );
        assert!(!q.matches(&dated(false, None)), "{preset} missing time");
    }

    // Across leap day 2024-02-29, 365 days before 2024-07-04 is 2023-07-05.
    let leap_now = moment(2024, 7, 4, 9, 0, 0, 0);
    let leap_year = SearchQuery::parse("date:year", leap_now);
    assert_eq!(
        leap_year.date_filter(),
        Some((Op::GreaterOrEqual, start_of(2023, 7, 5)))
    );
}

fn assert_date_window(
    query: &str,
    before: Option<LocalDateTime>,
    first: LocalDateTime,
    last: LocalDateTime,
    after: Option<LocalDateTime>,
) {
    let q = parse(query);
    assert!(q.matches(&dated(false, Some(first))), "{query} first");
    assert!(q.matches(&dated(false, Some(last))), "{query} last");
    assert!(q.matches(&dated(true, Some(first))), "{query} folder");
    assert!(!q.matches(&dated(false, None)), "{query} no mtime");
    assert!(!q.matches(&dated(true, None)), "{query} folder no mtime");
    if let Some(before) = before {
        assert!(!q.matches(&dated(false, Some(before))), "{query} -1ns");
    }
    if let Some(after) = after {
        assert!(!q.matches(&dated(false, Some(after))), "{query} +1ns");
    }
}

#[test]
fn date_years_months_days_and_ranges_include_exact_nanosecond_endpoints() {
    assert_date_window(
        "date:2026",
        Some(end_of(2025, 12, 31)),
        start_of(2026, 1, 1),
        end_of(2026, 12, 31),
        Some(start_of(2027, 1, 1)),
    );
    assert_date_window(
        "date:2026-07",
        Some(end_of(2026, 6, 30)),
        start_of(2026, 7, 1),
        end_of(2026, 7, 31),
        Some(start_of(2026, 8, 1)),
    );
    assert_date_window(
        "date:2026-07-15",
        Some(end_of(2026, 7, 14)),
        start_of(2026, 7, 15),
        end_of(2026, 7, 15),
        Some(start_of(2026, 7, 16)),
    );
    assert_date_window(
        "date:2026-01..2026-06",
        Some(end_of(2025, 12, 31)),
        start_of(2026, 1, 1),
        end_of(2026, 6, 30),
        Some(start_of(2026, 7, 1)),
    );
    assert_date_window(
        "date:2026-07-01..2026-07-15",
        Some(end_of(2026, 6, 30)),
        start_of(2026, 7, 1),
        end_of(2026, 7, 15),
        Some(start_of(2026, 7, 16)),
    );
    assert_date_window(
        "date:2026..2026",
        Some(end_of(2025, 12, 31)),
        start_of(2026, 1, 1),
        end_of(2026, 12, 31),
        Some(start_of(2027, 1, 1)),
    );
}

#[test]
fn date_february_leap_years_december_and_year_9999_boundaries() {
    assert_date_window(
        "date:2024-02",
        Some(end_of(2024, 1, 31)),
        start_of(2024, 2, 1),
        end_of(2024, 2, 29),
        Some(start_of(2024, 3, 1)),
    );
    assert_date_window(
        "date:2026-02",
        Some(end_of(2026, 1, 31)),
        start_of(2026, 2, 1),
        end_of(2026, 2, 28),
        Some(start_of(2026, 3, 1)),
    );
    assert_date_window(
        "date:2026-12",
        Some(end_of(2026, 11, 30)),
        start_of(2026, 12, 1),
        end_of(2026, 12, 31),
        Some(start_of(2027, 1, 1)),
    );
    assert_date_window(
        "date:9999",
        Some(end_of(9998, 12, 31)),
        start_of(9999, 1, 1),
        end_of(9999, 12, 31),
        None,
    );
}

#[test]
fn date_comparison_operators_work_on_years_and_months() {
    let may_end = end_of(2026, 5, 31);
    let jun_start = start_of(2026, 6, 1);
    let jun_end = end_of(2026, 6, 30);
    let jul_start = start_of(2026, 7, 1);

    for (query, expected) in [
        ("date:>2026-06", [false, false, false, true]),
        ("date:>=2026-06", [false, true, true, true]),
        ("date:<2026-06", [true, false, false, false]),
        ("date:<=2026-06", [true, true, true, false]),
        ("date:=2026-06", [false, true, true, false]),
    ] {
        let q = parse(query);
        let actual =
            [may_end, jun_start, jun_end, jul_start].map(|t| q.matches(&dated(false, Some(t))));
        assert_eq!(actual, expected, "{query}");
    }

    let y25_end = end_of(2025, 12, 31);
    let y26_start = start_of(2026, 1, 1);
    let y26_end = end_of(2026, 12, 31);
    let y27_start = start_of(2027, 1, 1);

    for (query, expected) in [
        ("date:>2026", [false, false, false, true]),
        ("date:>=2026", [false, true, true, true]),
        ("date:<2026", [true, false, false, false]),
        ("date:<=2026", [true, true, true, false]),
        ("date:=2026", [false, true, true, false]),
    ] {
        let q = parse(query);
        let actual =
            [y25_end, y26_start, y26_end, y27_start].map(|t| q.matches(&dated(false, Some(t))));
        assert_eq!(actual, expected, "{query}");
    }

    assert!(!parse("date:>9999").matches(&dated(false, Some(end_of(9999, 12, 31)))));
    assert!(parse("date:<=9999").matches(&dated(false, Some(end_of(9999, 12, 31)))));
}

#[test]
fn malformed_or_reversed_dates_fall_back_to_plain_name_text() {
    for input in [
        "date:2026-06..2026-01",
        "date:2027..2026",
        "date:2026-07-15..2026-07-01",
        "date:2026-01..",
        "date:..2026",
        "date:..",
        "date:2026-13",
        "date:2026-00",
        "date:2026-7",
        "date:26-07",
        "date:0000",
        "date:10000",
        "date:>2026..2027",
        "date:2026..<=2027",
    ] {
        assert_plain_name_token(input);
    }
}

#[test]
fn size_ranges_include_both_bounds_support_bytes_and_quoted_spaces_and_exclude_folders() {
    let mb10 = 10 * 1_048_576;
    let gb1 = 1_073_741_824;
    for query in [
        "size:10mb..1gb",
        "'size:10 mb..1 gb'",
        r#""size:10 MB..1 GB""#,
    ] {
        let q = parse(query);
        assert_eq!(q.size_range(), Some((mb10, gb1)), "{query}");
        assert_eq!(q.size_filter(), None, "{query}");
        assert!(!q.is_plain_name(), "{query}");
        assert!(!q.matches(&sized(false, mb10 - 1)), "{query} below");
        assert!(q.matches(&sized(false, mb10)), "{query} lower bound");
        assert!(q.matches(&sized(false, gb1)), "{query} upper bound");
        assert!(!q.matches(&sized(false, gb1 + 1)), "{query} above");
        assert!(!q.matches(&sized(true, mb10)), "{query} folder");
    }

    let bytes = parse("size:10..100");
    assert_eq!(bytes.size_range(), Some((10, 100)));
    assert!(!bytes.matches(&sized(false, 9)));
    assert!(bytes.matches(&sized(false, 10)));
    assert!(bytes.matches(&sized(false, 100)));
    assert!(!bytes.matches(&sized(false, 101)));
    assert!(!bytes.matches(&sized(true, 50)));
}

#[test]
fn reversed_or_incomplete_size_ranges_fall_back_to_plain_name_text() {
    for input in [
        "size:1gb..10mb",
        "size:100..10",
        "size:10mb..",
        "size:..10mb",
        "size:..",
        "size:>1mb..2mb",
        "size:1mb..<=2mb",
    ] {
        assert_plain_name_token(input);
    }
}
