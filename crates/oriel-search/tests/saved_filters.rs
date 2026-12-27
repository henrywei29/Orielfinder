use oriel_search::{
    is_filter_name, matched_ranges, AppendEntry, Corpus, EntryFlags, EntryId, LocalDateTime, Picks,
    SavedFilters, SearchHooks, SearchQuery, SearchResult, Session,
};

fn now() -> LocalDateTime {
    LocalDateTime::midnight(2026, 1, 1).unwrap()
}

fn filters() -> SavedFilters {
    SavedFilters::new([
        ("图纸", r"D:\工程\ ext:dwg;dxf"),
        ("合同", "-旧"),
        ("tz", "ext:pdf"),
        ("TZ", "ext:dwg"),
        ("甲", "施工"),
        ("未完", r#""3 号"#),
        ("引用", "甲:report"),
        ("文档", r#"doc: "report" *.pdf"#),
        ("正文", "content:"),
        ("全文", r#"content:"two words""#),
        ("d", "absent"),
        ("DOC", "absent"),
        ("ext", "absent"),
        ("size", "absent"),
    ])
}

fn folder(c: &mut Corpus, name: &str, parent: Option<EntryId>) -> EntryId {
    let mut entry = AppendEntry::new(name, parent);
    entry.flags = EntryFlags::DIRECTORY;
    c.append_batch([entry]).unwrap()[0]
}

fn files(c: &mut Corpus, parent: Option<EntryId>, names: &[&str]) {
    c.append_batch(names.iter().map(|name| AppendEntry::new(*name, parent)))
        .unwrap();
}

fn sample() -> Corpus {
    let mut c = Corpus::default();
    let drive = folder(&mut c, "D:", None);
    let project = folder(&mut c, "工程", Some(drive));
    files(
        &mut c,
        Some(project),
        &[
            "3号楼.dwg",
            "施工3 号楼.dxf",
            "旧3号楼.dwg",
            "3号楼.pdf",
            "report.pdf",
            "old report.pdf",
            "report.dwg",
            "甲:report.pdf",
        ],
    );
    files(
        &mut c,
        Some(drive),
        &["3号楼.dwg", "图纸:3.pdf", "我的图纸:3.pdf"],
    );
    c
}

fn search(c: &Corpus, text: &str) -> Vec<SearchResult> {
    Session::default()
        .update(c, text, now(), &SearchHooks::default())
        .to_vec()
}

fn assert_equivalent(typed: &str, full: &str) {
    let c = sample();
    let saved = filters();
    let hooks = SearchHooks {
        filters: &saved,
        ..Default::default()
    };
    let actual = SearchQuery::parse_with_filters(typed, now(), &saved);
    let expected = SearchQuery::parse(full, now());
    assert_eq!(actual.name_filter(), expected.name_filter());
    assert_eq!(actual.path_terms(), expected.path_terms());
    assert_eq!(actual.content_filter(), expected.content_filter());
    let mut session = Session::default();
    let results = session.update(&c, typed, now(), &hooks);
    assert_eq!(results, search(&c, full));
    for result in results {
        let name = c.name_text(c.entry(result.entry).unwrap().name).unwrap();
        assert_eq!(
            matched_ranges(&actual, name),
            matched_ranges(&expected, name)
        );
    }
}

#[test]
fn only_complete_available_names_are_allowed() {
    for name in [
        "", " ", "a b", "a\tb", "a：", ":b", "a'", "\"", "/", "\\", "-abc", "d", "Z",
    ] {
        assert!(!is_filter_name(name));
    }
    for name in ["甲", "abc", "a-b", "é", "tz", "3"] {
        assert!(is_filter_name(name));
    }
}

#[test]
fn built_in_prefixes_and_drives_keep_their_meaning() {
    for name in [
        "content", "DATE", "ext", "kind", "size", "folder", "file", "doc", "pic", "video", "audio",
    ] {
        assert!(!is_filter_name(name));
    }
    for text in [r"D:\工程\", "ext:pdf", "doc:report", "size:<1kb", "ext:"] {
        assert_equivalent(text, text);
    }
}

#[test]
fn first_name_wins_with_either_colon_and_any_case() {
    for text in ["TZ:report", "Tz：report", "tz: report"] {
        assert_equivalent(text, "ext:pdf report");
    }
}

#[test]
fn empty_tail_still_expands() {
    assert_equivalent("图纸:", r"D:\工程\ ext:dwg;dxf");
}

#[test]
fn a_quote_after_the_colon_opens_a_phrase() {
    assert_equivalent(r#"图纸:"3 号楼""#, r#"D:\工程\ ext:dwg;dxf "3 号楼""#);
}

#[test]
fn a_minus_after_the_colon_excludes() {
    assert_equivalent("图纸:-旧", r"D:\工程\ ext:dwg;dxf -旧");
}

#[test]
fn a_builtin_can_follow_a_filter() {
    assert_equivalent("图纸:ext:pdf", r"D:\工程\ ext:dwg;dxf ext:pdf");
}

#[test]
fn successive_user_prefixes_each_expand() {
    assert_equivalent("图纸:合同:3", r"D:\工程\ ext:dwg;dxf -旧 3");
    assert_equivalent("3 图纸: 合同:", r"3 D:\工程\ ext:dwg;dxf -旧");
}

#[test]
fn only_unquoted_word_starts_expand() {
    for text in [
        "我的图纸:3",
        "\"图纸:3\"",
        "'图纸:3'",
        "-图纸:3",
        "doc:图纸:3",
    ] {
        assert!(!SearchQuery::parse_with_filters(text, now(), &filters()).used_filter());
        assert_equivalent(text, text);
    }
}

#[test]
fn a_condition_cannot_take_words_from_the_tail() {
    assert_equivalent("未完:ext:dxf", r#""3 号" ext:dxf"#);
}

#[test]
fn names_inside_a_condition_never_expand() {
    assert_equivalent("引用:", "甲:report");
}

#[test]
fn builtins_phrases_and_patterns_inside_a_condition_work() {
    assert_equivalent("文档:", r#"doc: "report" *.pdf"#);
}

#[test]
fn a_plain_condition_is_still_a_file_search() {
    assert!(SearchQuery::parse("施工", now()).is_plain_name());
    assert!(!SearchQuery::parse_with_filters("甲:", now(), &filters()).is_plain_name());
    assert_equivalent("甲:", "施工");
}

#[test]
fn even_empty_content_prefixes_are_reported() {
    for text in ["正文:", "全文:", "合同:content:", "content：", "'content:'"] {
        assert!(SearchQuery::parse_with_filters(text, now(), &filters()).is_content_query());
    }
    assert_equivalent("全文:", r#"content:"two words""#);
    assert!(!SearchQuery::parse("-content:", now()).is_content_query());
}

#[test]
fn an_excluded_phrase_can_hold_the_content_prefix() {
    for text in [r#"-"old content:""#, r#"-"content:""#, "'-content:'"] {
        assert!(!SearchQuery::parse(text, now()).is_content_query());
    }
    for text in [r#"-"old"content:"#, "-'old'content:value"] {
        assert!(SearchQuery::parse(text, now()).is_content_query());
    }
}

#[test]
fn picks_are_looked_up_by_the_unexpanded_text() {
    let mut corpus = Corpus::default();
    files(&mut corpus, None, &["report.pdf", "old report.pdf"]);
    let mut picks = Picks::default();
    picks.record("tz:report", "old report.pdf".into());
    let hooks = SearchHooks {
        filters: &filters(),
        picks: Some(&picks),
        ..Default::default()
    };
    let mut session = Session::default();
    let picked = session.update(&corpus, "tz:report", now(), &hooks)[0];
    assert_eq!(picked.entry, EntryId(1));
    let full = session.update(&corpus, "ext:pdf report", now(), &hooks)[0];
    assert_eq!(full.entry, EntryId(0));
    assert_eq!(session.stats().evaluated_entries, 0);
}

#[test]
fn typing_each_character_matches_a_fresh_session() {
    let c = sample();
    let saved = filters();
    let hooks = SearchHooks {
        filters: &saved,
        ..Default::default()
    };
    let mut session = Session::default();
    for text in ["图纸:3号楼", "tz:report"] {
        for (start, ch) in text.char_indices() {
            let typed = &text[..start + ch.len_utf8()];
            let full = typed
                .replace("图纸:", r"D:\工程\ ext:dwg;dxf ")
                .replace("tz:", "ext:pdf ");
            assert_eq!(session.update(&c, typed, now(), &hooks), search(&c, &full));
        }
    }
}

#[test]
fn a_changed_condition_invalidates_cached_matches() {
    let c = sample();
    let mut session = Session::default();
    for condition in ["ext:pdf", "ext:dwg", "ext:dxf"] {
        let hooks = SearchHooks {
            filters: &SavedFilters::new([("tz", condition)]),
            ..Default::default()
        };
        assert_eq!(
            session.update(&c, "tz:", now(), &hooks),
            search(&c, condition)
        );
    }
}

fn subtree(ancestors: &[&str]) -> Corpus {
    let mut c = Corpus::with_ancestors(ancestors.iter().copied());
    files(&mut c, None, &["main.dwg", "main.pdf"]);
    c
}

#[test]
fn a_drive_path_can_be_satisfied_above_the_corpus() {
    let c = subtree(&["D:", "工程", "2026"]);
    assert_eq!(search(&c, r"D:\工程\ ext:dwg"), search(&c, "ext:dwg"));
}

#[test]
fn drive_paths_continue_below_the_root() {
    let mut c = subtree(&["D:"]);
    let project = folder(&mut c, "工程", None);
    files(&mut c, Some(project), &["next.dwg"]);
    assert_eq!(search(&c, r"D:\工程\ ext:dwg"), search(&c, "next"));
}

#[test]
fn another_drive_or_another_folder_cannot_match() {
    for ancestors in [["C:", "工程"], ["D:", "资料"]] {
        assert!(search(&subtree(&ancestors), r"D:\工程\ ext:dwg").is_empty());
    }
}

#[test]
fn relative_paths_only_see_folders_in_the_corpus() {
    let mut c = subtree(&["D:", "src"]);
    let nested = folder(&mut c, "src", None);
    files(&mut c, Some(nested), &["main.rs"]);
    assert_eq!(search(&c, r"src\ main"), search(&c, "ext:rs"));
}

#[test]
fn a_relative_path_cannot_borrow_a_matching_drive_ancestor() {
    let mut c = subtree(&["D:", "src", "工程"]);
    let nested = folder(&mut c, "src", None);
    files(&mut c, Some(nested), &["next.dwg"]);
    assert_eq!(search(&c, r"D:\工程\ src\ ext:dwg"), search(&c, "next"));
}

#[test]
fn ancestors_allow_gaps_wildcards_and_tolerant_names() {
    let c = subtree(&["D:", "work", "projects", "2026"]);
    for text in [r"d:\projecs\", r"D:\proj*\202?\"] {
        assert_eq!(search(&c, text).len(), 2);
    }
}

#[test]
fn repeating_a_drive_path_only_requires_it_once() {
    assert_equivalent("图纸:图纸:3", r"D:\工程\ ext:dwg;dxf 3");
    assert_equivalent(r"D:\工程\ D:\工程\", r"D:\工程\");
}

#[test]
fn repeated_relative_folders_still_require_two_levels() {
    let mut c = subtree(&["D:", "src"]);
    let outer = folder(&mut c, "src", None);
    let inner = folder(&mut c, "src", Some(outer));
    files(&mut c, Some(outer), &["main.rs"]);
    files(&mut c, Some(inner), &["next.rs"]);
    assert_eq!(search(&c, r"src\ src\"), search(&c, "next"));
}

#[test]
fn appended_batches_match_fresh_searches_with_ancestors() {
    let mut c = subtree(&["D:"]);
    let saved = filters();
    for (typed, full) in [
        ("图纸:3号楼", r"D:\工程\ ext:dwg;dxf 3号楼"),
        ("tz:report", "ext:pdf report"),
    ] {
        let mut session = Session::default();
        let hooks = SearchHooks {
            filters: &saved,
            ..Default::default()
        };
        let project = folder(&mut c, "工程", None);
        for parent in [None, Some(project), Some(project)] {
            files(&mut c, parent, &["3号楼.dwg", "report.pdf"]);
            assert_eq!(session.update(&c, typed, now(), &hooks), search(&c, full));
        }
    }
}
