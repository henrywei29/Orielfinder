use oriel_search::{
    AppendEntry, Corpus, EntryFlags, EntryId, LocalDateTime, MatchClass, NameScorer, Picks,
    PreparedName, SearchHooks, SearchQuery, Session, Threading,
};

fn now() -> LocalDateTime {
    LocalDateTime::midnight(2024, 7, 4).unwrap()
}

#[test]
fn streaming_counts_are_before_top_k_and_reset_on_keystrokes() {
    let mut corpus = Corpus::default();
    for i in 0..10_005 {
        add(&mut corpus, "report", None, i < 3);
    }
    let mut session = Session::default();
    session.update(&corpus, "report", now(), &SearchHooks::default());
    assert_eq!(session.results().len(), 10_000);
    assert_eq!(session.match_counts(), (10_005, 3));
    add(&mut corpus, "report", None, true);
    session.update(&corpus, "report", now(), &SearchHooks::default());
    assert_eq!(session.match_counts(), (10_006, 4));
    session.update(&corpus, "absent", now(), &SearchHooks::default());
    assert_eq!(session.match_counts(), (0, 0));
}

fn add(c: &mut Corpus, name: &str, parent: Option<EntryId>, dir: bool) -> EntryId {
    c.append_batch([AppendEntry {
        name: name.into(),
        parent,
        flags: if dir {
            EntryFlags::DIRECTORY
        } else {
            EntryFlags::default()
        },
        size: 123,
        modified: Some(now()),
    }])
    .unwrap()[0]
}

fn search(c: &Corpus, text: &str) -> Vec<oriel_search::SearchResult> {
    Session::default()
        .update(c, text, now(), &SearchHooks::default())
        .to_vec()
}

#[test]
fn pinyin_and_acronyms_and_standalone_classes() {
    for (text, name, yes) in [
        ("baogao", "报告.docx", true),
        ("BAOGAO", "报告.docx", true),
        ("qiu", "㐀", true),
        ("bg", "报告.docx", true),
        ("baog", "报告.docx", true),
        ("bgao", "报告.docx", true),
        ("baoga", "报告.docx", true),
        ("baga", "报告.docx", false),
        ("zhongqing", "重庆", true),
        ("chongqing", "重庆", true),
        ("chq", "重庆", true),
        ("zhq", "重庆", true),
        ("lv", "绿", true),
        ("lu", "绿", true),
        ("baogao", "报告Report.pdf", true),
        ("report bg", "报告Report.pdf", true),
        ("baogao", "报-告", false),
        ("baogao", "报x告", false),
        ("bag", "报告", false),
        ("b-g", "报告", false),
        ("baogao", "ＢＡＯＧＡＯ.txt", true),
        ("li", "\u{2f800}", false),
        ("bg", "cafe\u{301}-报告", true),
        ("baogao", "report.pdf", false),
        ("jijia", "𠮷家", false),
        ("vsc", "Visual Studio Code", true),
        ("ofd", "oriel-folder-dev", true),
        ("ofd", "oriel_folder_dev", true),
        ("ofd", "oriel.folder.dev", true),
        ("of", "OrielFolder", true),
        ("v2c", "Visual2Code", true),
        ("vc", "Visual Studio Code", false),
        ("sc", "Visual Studio Code", true),
        ("rpeort", "report.pdf", true),
        ("---", "abc---def", true),
        ("---", "abc.txt", false),
        ("😀", "abc😀def", true),
    ] {
        assert_eq!(
            NameScorer::new(text)
                .score(&PreparedName::new(name))
                .is_some(),
            yes,
            "{text} / {name}"
        );
    }
    for (text, name, class) in [
        ("report", "report.pdf", MatchClass::Exact),
        ("report", "report-final.pdf", MatchClass::Prefix),
        ("report", "annual-report.pdf", MatchClass::WordStart),
        ("report", "myreport.pdf", MatchClass::Substring),
        ("rpeort", "report.pdf", MatchClass::Tolerant),
        ("bg", "报告.pdf", MatchClass::Prefix),
        ("bg", "年度-报告.pdf", MatchClass::WordStart),
        ("bg", "年度报告.pdf", MatchClass::Substring),
        ("sc", "Visual Studio Code", MatchClass::WordStart),
        ("a", "foo A\u{301}", MatchClass::WordStart),
        ("report 2024", "2024-report.pdf", MatchClass::WordStart),
        ("report 2024", "report-2025.pdf", MatchClass::Tolerant),
        ("*.pdf", "report.pdf", MatchClass::Substring),
    ] {
        assert_eq!(
            NameScorer::new(text).score(&PreparedName::new(name)),
            Some(class),
            "{text}/{name}"
        );
    }
}

#[test]
fn corpus_batches_paths_filters_and_parent_invariant() {
    let mut c = Corpus::default();
    let src = add(&mut c, "src", None, true);
    let ui = add(&mut c, "ui", Some(src), true);
    let file = add(&mut c, "main.rs", Some(ui), false);
    add(&mut c, "main.rs", None, false);
    let prepared = PreparedName::new("main.rs");
    c.append_batch([AppendEntry {
        name: (&prepared).into(),
        parent: Some(src),
        flags: EntryFlags::HIDDEN,
        size: 8,
        modified: None,
    }])
    .unwrap();
    assert_eq!(c.name_count(), 3);
    assert_eq!(c.entry_path(file, '/'), "src/ui/main.rs");
    assert_eq!(c.find_relative("SRC\\UI/main.rs"), Some(file));
    assert!(c.heap_bytes() > c.len() * std::mem::size_of::<oriel_search::Entry>());
    for q in ["src\\ main", "src/ui\\ main", "src/ ui/ main", "ui\\ main"] {
        assert!(search(&c, q).iter().any(|r| r.entry == file), "{q}");
    }
    assert_eq!(search(&c, "src/ ui/ main").len(), 1);
    assert_eq!(
        search(&c, "src/ ui/")
            .iter()
            .map(|r| r.entry)
            .collect::<Vec<_>>(),
        [file]
    );
    assert!(search(&c, "main/ main").is_empty());
    assert!(search(&c, "ui/src/ main").is_empty());
    assert!(search(&c, "src/ src/ main").is_empty());
    assert_eq!(
        search(&c, "src/ kind:code size:>100 date:today ext:rs").len(),
        1
    );
    let q = SearchQuery::parse("src/ui\\ / \\ main", now());
    assert_eq!(q.path_terms(), &["src", "ui"]);
    assert_eq!(q.name_filter(), Some("main"));
    assert!(!SearchQuery::parse("src/", now()).is_empty());
    assert!(c
        .append_batch([AppendEntry::new("bad", Some(EntryId(999)))])
        .is_err());
    let next = EntryId(c.len() as u32);
    let ids = c
        .append_batch([
            AppendEntry {
                flags: EntryFlags::DIRECTORY,
                ..AppendEntry::new("batch", None)
            },
            AppendEntry::new("child", Some(next)),
        ])
        .unwrap();
    assert_eq!(c.entry_path(ids[1], '/'), "batch/child");
    assert!(c
        .append_batch([AppendEntry::new("bad", Some(file))])
        .is_err());
}

#[test]
fn ranking_classes_boost_pick_length_depth_name_and_lru() {
    let mut c = Corpus::default();
    let exact = add(&mut c, "report.pdf", None, false);
    let prefix = add(&mut c, "report-final.pdf", None, false);
    let word = add(&mut c, "annual-report.pdf", None, false);
    let sub = add(&mut c, "myreport.pdf", None, false);
    let tolerant = add(&mut c, "reprot.pdf", None, false);
    assert_eq!(
        search(&c, "report")
            .iter()
            .map(|r| r.entry)
            .collect::<Vec<_>>(),
        [exact, prefix, word, sub, tolerant]
    );
    let mut picks = Picks::with_capacity(2);
    picks.record(" REPORT ", c.entry_path(tolerant, '/'));
    let boost = |id| if id == word { 100.0 } else { 0.0 };
    let hooks = SearchHooks {
        picks: Some(&picks),
        boost: &boost,
        ..SearchHooks::default()
    };
    assert_eq!(
        Session::default().update(&c, "report", now(), &hooks)[0].entry,
        tolerant
    );
    assert_eq!(picks.lookup("report"), Some("reprot.pdf"));
    picks.record("a  B", "one".into());
    picks.record("a b", "two".into());
    picks.record("third", "three".into());
    assert!(picks.lookup("report").is_none());
    assert_eq!(
        Picks::from_entries(2, picks.entries()).lookup(" A B "),
        Some("two")
    );
    let mut c = Corpus::default();
    let folder = add(&mut c, "folder", None, true);
    let deep = add(&mut c, "report-a", Some(folder), false);
    let z = add(&mut c, "report-z", None, false);
    let a = add(&mut c, "report-a", None, false);
    let long = add(&mut c, "report-long", None, false);
    assert_eq!(
        search(&c, "report")
            .iter()
            .map(|r| r.entry)
            .collect::<Vec<_>>(),
        [a, z, deep, long]
    );
    let boost = |id| if id == long { 1.0 } else { 0.0 };
    assert_eq!(
        Session::default().update(
            &c,
            "report",
            now(),
            &SearchHooks {
                boost: &boost,
                ..SearchHooks::default()
            }
        )[0]
        .entry,
        long
    );
}

fn random(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

#[test]
fn top_k_matches_full_sort_and_tail_is_class_then_id() {
    let mut c = Corpus::default();
    let mut seed = 731_u64;
    for _ in 0..2000 {
        add(
            &mut c,
            &format!(
                "{}report-{:05}",
                if random(&mut seed).is_multiple_of(2) {
                    ""
                } else {
                    "x"
                },
                random(&mut seed) % 10000
            ),
            None,
            false,
        );
    }
    let boost = |id: EntryId| ((id.0 * 7919) % 23) as f32;
    let all = SearchHooks {
        limit: usize::MAX,
        ranked: usize::MAX,
        boost: &boost,
        ..SearchHooks::default()
    };
    let full = Session::default()
        .update(&c, "report", now(), &all)
        .to_vec();
    for k in [0, 1, 7, 500, 1999, 2000, 3000] {
        let actual = Session::default()
            .update(
                &c,
                "report",
                now(),
                &SearchHooks {
                    limit: k,
                    ranked: k,
                    ..all
                },
            )
            .to_vec();
        assert_eq!(actual, full[..k.min(full.len())]);
    }
    let tail = Session::default()
        .update(
            &c,
            "report",
            now(),
            &SearchHooks {
                limit: 1000,
                ranked: 10,
                ..all
            },
        )
        .to_vec();
    assert_eq!(&tail[..10], &full[..10]);
    assert!(tail[10..]
        .windows(2)
        .all(|w| (w[0].class, w[0].entry) <= (w[1].class, w[1].entry)));
    let mut ids: Vec<_> = tail.iter().map(|r| r.entry).collect();
    ids.sort();
    let mut expected: Vec<_> = full[..1000].iter().map(|r| r.entry).collect();
    expected.sort();
    assert_eq!(ids, expected);
}

#[test]
fn refine_and_streaming_equal_full_seeded() {
    let mut c = Corpus::default();
    let mut seed = 730031_u64;
    for i in 0..500 {
        let name = [
            "report.pdf",
            "报告.docx",
            "重庆",
            "Visual Studio Code",
            "2024-report.txt",
            "rpeor.pdf",
            "新建文件夹",
            "budget.xlsx",
        ][(random(&mut seed) % 8) as usize];
        add(&mut c, &format!("{name}-{i}"), None, false);
    }
    let mut session = Session::default();
    for sequence in [
        &["rpe", "rpeo", "rpeor", "rpeort"][..],
        &["rep", "repo", "repor", "report"][..],
        &["b", "ba", "bao", "baog", "baoga", "baogao"][..],
    ] {
        for q in sequence {
            assert_eq!(
                session.update(&c, q, now(), &SearchHooks::default()),
                search(&c, q),
                "{q}"
            );
        }
    }
    for _ in 0..100 {
        let text = [
            "report",
            "rpeort",
            "baogao",
            "bgao",
            "chongqing",
            "vsc",
            "2024 report",
            "kind:doc report",
            "报告",
            "café",
            "*.pdf",
        ][(random(&mut seed) % 11) as usize];
        for end in text.char_indices().map(|(i, c)| i + c.len_utf8()) {
            let q = &text[..end];
            assert_eq!(
                session.update(&c, q, now(), &SearchHooks::default()),
                search(&c, q),
                "{q}"
            );
        }
    }
    for _ in 0..100 {
        let mut text = String::new();
        for _ in 0..15 {
            if random(&mut seed).is_multiple_of(4) {
                text.pop();
            } else {
                text.push(b"reportbagcq024 "[(random(&mut seed) % 14) as usize] as char);
            }
            assert_eq!(
                session.update(&c, &text, now(), &SearchHooks::default()),
                search(&c, &text),
                "{text}"
            );
        }
    }
    let mut c = Corpus::default();
    let root = add(&mut c, "src", None, true);
    let mut sessions: Vec<_> = (0..4).map(|_| Session::default()).collect();
    for batch in 0..5 {
        for (s, q) in sessions
            .iter_mut()
            .zip(["report", "bg", "src/ report", "kind:doc 2024"])
        {
            s.update(&c, q, now(), &SearchHooks::default());
        }
        let added = add(&mut c, "报告-report-2024.pdf", Some(root), false);
        add(
            &mut c,
            &format!("report-2025-{batch}.pdf"),
            Some(root),
            false,
        );
        for (s, q) in sessions
            .iter_mut()
            .zip(["report", "bg", "src/ report", "kind:doc 2024"])
        {
            assert_eq!(
                s.update(&c, q, now(), &SearchHooks::default()),
                search(&c, q),
                "{q}"
            );
            assert_eq!(s.stats().evaluated_entries, 2);
            assert!(s.stats().evaluated_names <= 2);
        }
        assert!(c.entry(added).is_some());
    }
    // A session must also reset when switched to a different corpus of the same size.
    let mut other = Corpus::default();
    add(&mut other, "nope", None, false);
    assert_eq!(
        sessions[0].update(&other, "report", now(), &SearchHooks::default()),
        search(&other, "report")
    );
}

#[test]
fn packed_storage_decodes_without_read_allocations() {
    assert!(Corpus::row_bytes() <= 32);
    let mut c = Corpus::default();
    assert_eq!(c.iter().count(), 0);
    assert!(c.entry(EntryId(u32::MAX)).is_none());
    assert!(c.name_text(oriel_search::NameId(u32::MAX)).is_none());
    let mut ids = Vec::new();
    for i in 0..260 {
        ids.push(add(&mut c, &format!("报告Report-{i}.txt"), None, false));
    }
    let before = c.heap_bytes();
    for id in [ids[0], ids[255], ids[259]] {
        let row = c.entry(id).unwrap();
        assert_eq!(
            c.name_text(row.name),
            Some(format!("报告Report-{}.txt", id.0).as_str())
        );
        assert_eq!(row.modified, Some(now()));
    }
    assert_eq!(c.heap_bytes(), before);
    add(&mut c, "after.txt", None, false);
    let before = c.heap_bytes();
    let rows: Vec<_> = c.iter().collect();
    assert_eq!(rows.len(), 261);
    assert!(rows
        .iter()
        .enumerate()
        .all(|(i, (id, row))| id.0 as usize == i && row.modified == Some(now())));
    assert_eq!(c.entry(ids[259]).unwrap().size, 123);
    assert_eq!(
        c.name_text(c.entry(EntryId(260)).unwrap().name),
        Some("after.txt")
    );
    assert_eq!(c.heap_bytes(), before);
    // Large standalone names retain their exact public API behavior via overflow storage.
    let long = "x".repeat(9000);
    let id = add(&mut c, &long, None, false);
    assert_eq!(c.name_text(c.entry(id).unwrap().name), Some(long.as_str()));
    assert_eq!(search(&c, &long)[0].entry, id);
    let early = LocalDateTime::new(1, 1, 1, 0, 0, 0, 1).unwrap();
    let late = LocalDateTime::new(9999, 12, 31, 23, 59, 59, 999_999_999).unwrap();
    for time in [early, late] {
        let id = c
            .append_batch([AppendEntry {
                modified: Some(time),
                ..AppendEntry::new("dated", None)
            }])
            .unwrap()[0];
        assert_eq!(c.entry(id).unwrap().modified, Some(time));
        assert_eq!(
            c.iter().find(|(entry, _)| *entry == id).unwrap().1.modified,
            Some(time)
        );
    }
}

#[test]
fn prefix_envelope_retains_later_tolerant_hits_and_prunes_unrelated_names() {
    let mut c = Corpus::default();
    for i in 0..300 {
        add(&mut c, &format!("invoice-{i}.pdf"), None, false);
    }
    let hit = add(&mut c, "report.pdf", None, false);
    for sequence in [
        ["rep", "repo", "repor", "report"],
        ["rpe", "rpeo", "rpeor", "rpeort"],
    ] {
        let mut s = Session::default();
        for q in sequence {
            assert_eq!(
                s.update(&c, q, now(), &SearchHooks::default()),
                search(&c, q)
            );
        }
        assert_eq!(s.results()[0].entry, hit);
        assert!(s.stats().refined);
        assert!(s.stats().evaluated_names < 10);
    }
}

#[test]
fn unicode_order_and_ascii_byte_edits_match_independent_reference() {
    let mut c = Corpus::default();
    let names = [
        "报告a",
        "报告B",
        "报告b",
        "Σxx",
        "σxx",
        "ßxx",
        "SSx",
        "Ａxx",
        "ａxx",
        "éxx",
        "Éxx",
        "e\u{301}x",
        "ixx",
        "İxx",
    ];
    let mut expected: Vec<_> = names
        .iter()
        .enumerate()
        .map(|(i, n)| {
            (
                n.chars().count(),
                n.chars().flat_map(char::to_uppercase).collect::<String>(),
                EntryId(i as u32),
            )
        })
        .collect();
    for name in names {
        add(&mut c, name, None, false);
    }
    expected.sort();
    assert_eq!(
        search(&c, "*").iter().map(|r| r.entry).collect::<Vec<_>>(),
        expected.iter().map(|v| v.2).collect::<Vec<_>>()
    );
    let mut words = vec![String::new()];
    for _ in 0..5 {
        let level: Vec<_> = words
            .iter()
            .filter(|w| w.len() == words.last().unwrap().len())
            .flat_map(|w| ['a', 'b'].map(|c| format!("{w}{c}")))
            .collect();
        words.extend(level);
    }
    for q in &words {
        let scorer = NameScorer::new(q);
        let legacy = SearchQuery::parse(q, now());
        for word in &words {
            assert_eq!(
                scorer.score(&PreparedName::new(word)).is_some(),
                legacy.matches(&oriel_search::EntryFacts {
                    name: word,
                    is_dir: false,
                    size: 0,
                    modified: None
                }),
                "{q}/{word}"
            );
        }
    }
}

#[test]
fn utf8_wildcards_keep_scalar_case_folding_and_question_semantics() {
    for (pattern, name, yes) in [
        ("*.log", "年度报告.LoG", true),
        ("i*", "ıabc", true),
        ("*s", "abcſ", true),
        ("*?.log", "报告.log", true),
        ("file?.txt", "file报告.txt", false),
        ("a*b*c", "a报告b重庆c", true),
        ("a*b*c", "a报告b重庆x", false),
        ("*z*", "报告", false),
    ] {
        assert_eq!(
            oriel_search::WildcardMatcher::new(pattern).matches(name),
            yes,
            "{pattern}/{name}"
        );
        assert_eq!(
            NameScorer::new(pattern)
                .score(&PreparedName::new(name))
                .is_some(),
            yes,
            "{pattern}/{name}"
        );
        let mut c = Corpus::default();
        add(&mut c, name, None, false);
        assert_eq!(!search(&c, pattern).is_empty(), yes, "{pattern}/{name}");
    }
}

#[test]
fn cached_name_metadata_matches_m72_with_unicode_extensions_and_directories() {
    let names = [
        "x.ıco",
        "x.ICO",
        "报告.docx",
        "folder.docx",
        "a.txt",
        "x.ß",
        "x.SS",
        "file.ＴＸＴ",
        "noext",
        "file.",
    ];
    let mut c = Corpus::default();
    for name in names {
        for dir in [false, true] {
            add(&mut c, name, None, dir);
        }
    }
    for text in [
        "kind:doc",
        "kind:doc ext:txt;docx",
        "kind:image ext:ıco",
        "ext:ico",
        "ext:ıco",
        "ext:SS",
        "ext:ß",
        "ext:txt",
        "size:>100",
        "kind:doc size:>100 date:today",
    ] {
        let q = SearchQuery::parse(text, now());
        let mut expected = Vec::new();
        for i in 0..c.len() {
            let id = EntryId(i as u32);
            let row = c.entry(id).unwrap();
            if q.matches_metadata(&oriel_search::EntryFacts {
                name: c.name_text(row.name).unwrap(),
                is_dir: row.flags.is_dir(),
                size: row.size,
                modified: row.modified,
            }) {
                expected.push(id);
            }
        }
        let mut actual: Vec<_> = search(&c, text).iter().map(|r| r.entry).collect();
        actual.sort();
        assert_eq!(actual, expected, "{text}");
    }
}

#[test]
fn streaming_folder_name_first_seen_as_file_and_changed_hooks() {
    let mut c = Corpus::default();
    add(&mut c, "src", None, false);
    let mut session = Session::default();
    session.update(&c, "src/ report", now(), &SearchHooks::default());
    let dir = add(&mut c, "src", None, true);
    let file = add(&mut c, "report.pdf", Some(dir), false);
    assert_eq!(
        session.update(&c, "src/ report", now(), &SearchHooks::default()),
        search(&c, "src/ report")
    );
    assert_eq!(session.results()[0].entry, file);
    let other = add(&mut c, "report-extra.pdf", Some(dir), false);
    let mut picks = Picks::default();
    picks.record("src/ report", c.entry_path(other, '/'));
    assert_eq!(
        session.update(
            &c,
            "src/ report",
            now(),
            &SearchHooks {
                picks: Some(&picks),
                ..SearchHooks::default()
            }
        )[0]
        .entry,
        other
    );
    assert_eq!(session.stats().evaluated_names, 1);
    let boost = |id| if id == file { 2.0 } else { 0.0 };
    assert_eq!(
        session.update(
            &c,
            "src/ report",
            now(),
            &SearchHooks {
                boost: &boost,
                ..SearchHooks::default()
            }
        )[0]
        .entry,
        file
    );
    assert_eq!(session.stats().evaluated_names, 0);
    assert_eq!(session.stats().evaluated_entries, 0);
}

#[test]
fn seeded_parallel_typing_matches_fresh_serial_ranking() {
    let mut corpus = Corpus::default();
    let mut seed = 37;
    for i in 0..oriel_search::THREAD_THRESHOLD + 2000 {
        let word = ["report", "reporting", "airport", "repo"][(random(&mut seed) % 4) as usize];
        add(
            &mut corpus,
            &format!("{word}-{}-{i}.pdf", random(&mut seed)),
            None,
            false,
        );
    }
    let mut session = Session::default();
    for query in [
        "rep",
        "repo",
        "repor",
        "report",
        "rep",
        "kind:doc rep",
        "kind:image rep",
    ] {
        let single = Session::default()
            .update(
                &corpus,
                query,
                now(),
                &SearchHooks {
                    threading: Threading::Single,
                    ..Default::default()
                },
            )
            .to_vec();
        let parallel = session.update(
            &corpus,
            query,
            now(),
            &SearchHooks {
                threading: Threading::Parallel,
                ..Default::default()
            },
        );
        assert_eq!(parallel, single, "{query}");
    }
}

#[test]
fn threads_match_single_and_shared_types() {
    fn shared<T: Send + Sync>() {}
    shared::<Corpus>();
    shared::<Session>();
    shared::<Picks>();
    shared::<PreparedName>();
    shared::<SearchQuery>();
    shared::<oriel_search::SearchResult>();
    let mut c = Corpus::default();
    for i in 0..oriel_search::THREAD_THRESHOLD + 1000 {
        add(&mut c, &format!("report-{i}"), None, false);
    }
    let single = Session::default()
        .update(
            &c,
            "report",
            now(),
            &SearchHooks {
                threading: Threading::Single,
                ..SearchHooks::default()
            },
        )
        .to_vec();
    let parallel = Session::default()
        .update(
            &c,
            "report",
            now(),
            &SearchHooks {
                threading: Threading::Parallel,
                ..SearchHooks::default()
            },
        )
        .to_vec();
    assert_eq!(single, parallel);
}

#[test]
fn prepared_predicate_preserves_legacy_unicode_and_raw_matches() {
    let names = [
        "Report.pdf",
        "myreport.pdf",
        "Ｒｅｐｏｒｔ.pdf",
        "cafe\u{301}.txt",
        "A\u{301}.txt",
        "Straße.txt",
        "𐐨.txt",
        "---😀---",
        "\u{0345}.txt",
        "报告-2024.pdf",
        "野家店.txt",
    ];
    for text in [
        "report",
        "reprot",
        "report report ---",
        "café",
        "a",
        "ß",
        "SS",
        "𐐀",
        "---",
        "😀",
        "\u{0345}",
        "野𠮷家店",
        "reprot 2024",
        "'report report'",
        "ｒｅｐｏｒｔ",
    ] {
        let q = SearchQuery::parse(text, now());
        let scorer = NameScorer::new(text);
        for name in names {
            let legacy = q.matches(&oriel_search::EntryFacts {
                name,
                is_dir: false,
                size: 0,
                modified: None,
            });
            if legacy {
                assert!(
                    scorer.score(&PreparedName::new(name)).is_some(),
                    "{text}/{name}"
                );
            }
        }
    }
}

#[test]
fn query_grouping_and_normalized_picks_do_not_reuse_wrong_results() {
    let mut c = Corpus::default();
    add(&mut c, "budget-for-project", None, false);
    let mut s = Session::default();
    for q in [
        "project budget",
        "'project budget'",
        "project budget",
        "'project budgetx'",
        "project budgetx",
        "project/ budget",
        "project/ budjet",
        "project/ budgetx",
    ] {
        assert_eq!(
            s.update(&c, q, now(), &SearchHooks::default()),
            search(&c, q),
            "{q}"
        );
    }
    let q = SearchQuery::parse("'src/' main", now());
    assert!(q.path_terms().is_empty());
    assert_eq!(q.name_filter(), Some("src/ main"));
    let mut s = Session::default();
    s.update(&c, "invoic", now(), &SearchHooks::default());
    s.update(&c, "invoice", now(), &SearchHooks::default());
    assert!(s.stats().refined);
    assert_eq!(s.stats().evaluated_names, 0);
}

#[test]
fn session_transitions_across_folder_file_and_shorthand_kind_filters_match_fresh_sessions() {
    let mut c = Corpus::default();
    let work_dir = add(&mut c, "工作", None, true);
    let report_dir = add(&mut c, "报告", None, true);
    let nested_report_dir = add(&mut c, "年度报告", Some(work_dir), true);
    let report_doc = add(&mut c, "年度报告.pdf", Some(work_dir), false);
    let report_pic = add(&mut c, "报告封面.png", None, false);
    let report_video = add(&mut c, "报告录像.mp4", None, false);
    let report_audio = add(&mut c, "报告录音.mp3", None, false);
    let repo_dir = add(&mut c, "repository", None, true);
    let repo_file = add(&mut c, "report_notes.txt", None, false);

    let mut session = Session::default();
    let transitions = [
        "报告",
        "folder:报告",
        "报告",
        "file:报告",
        "doc:报告",
        "pic:报告",
        "video:报告",
        "audio:报告",
        r"folder:工作\ 报告",
        "folder:",
        "file:",
        "报告",
        "rep",
        "folder:repo",
        "file:repo",
        "repo",
    ];
    for query in transitions {
        let actual = session
            .update(&c, query, now(), &SearchHooks::default())
            .to_vec();
        let fresh = search(&c, query);
        assert_eq!(actual, fresh, "{query}");
    }

    let folder_hits: Vec<_> = search(&c, "folder:报告").iter().map(|r| r.entry).collect();
    assert_eq!(folder_hits, [report_dir, nested_report_dir]);

    let work_folder_hits: Vec<_> = search(&c, r"folder:工作\ 报告")
        .iter()
        .map(|r| r.entry)
        .collect();
    assert_eq!(work_folder_hits, [nested_report_dir]);

    let file_hits: Vec<_> = search(&c, "file:报告").iter().map(|r| r.entry).collect();
    assert_eq!(
        file_hits,
        [report_pic, report_video, report_audio, report_doc]
    );
    assert_eq!(
        search(&c, "folder:repo")
            .iter()
            .map(|r| r.entry)
            .collect::<Vec<_>>(),
        [repo_dir]
    );
    assert_eq!(
        search(&c, "file:repo")
            .iter()
            .map(|r| r.entry)
            .collect::<Vec<_>>(),
        [repo_file]
    );
}

fn add_entry(
    c: &mut Corpus,
    name: &str,
    parent: Option<EntryId>,
    dir: bool,
    size: u64,
    modified: Option<LocalDateTime>,
) -> EntryId {
    c.append_batch([AppendEntry {
        name: name.into(),
        parent,
        flags: if dir {
            EntryFlags::DIRECTORY
        } else {
            EntryFlags::default()
        },
        size,
        modified,
    }])
    .unwrap()[0]
}

fn ids_of(c: &Corpus, text: &str) -> Vec<EntryId> {
    search(c, text).into_iter().map(|r| r.entry).collect()
}

#[test]
fn drive_letter_in_path_matches_only_that_drive_root() {
    let mut c = Corpus::default();
    let c_drive = add(&mut c, "C:", None, true);
    let c_docs = add(&mut c, "Documents", Some(c_drive), true);
    let _c_report = add(&mut c, "报告.pdf", Some(c_docs), false);
    let c_d_folder = add(&mut c, "D_Backup", Some(c_drive), true);
    let _c_d_report = add(&mut c, "报告.pdf", Some(c_d_folder), false);

    let d_drive = add(&mut c, "D:", None, true);
    let d_work = add(&mut c, "工作", Some(d_drive), true);
    let d_report = add(&mut c, "报告.pdf", Some(d_work), false);

    for query in [r"D:\报告", "d:/报告", r"D:\工作\报告"] {
        assert_eq!(ids_of(&c, query), [d_report], "{query}");
    }
}

#[test]
fn unquoted_and_quoted_folder_paths_match_inside_the_tree() {
    let mut c = Corpus::default();
    let d = add(&mut c, "D:", None, true);
    let my_projects = add(&mut c, "My Projects", Some(d), true);
    let phrase_hit = add(&mut c, "报告 2026.pdf", Some(my_projects), false);
    let swapped_words = add(&mut c, "2026 报告.pdf", Some(my_projects), false);
    let other_team = add(&mut c, "Projects of My Team", Some(d), true);
    let _wrong_folder = add(&mut c, "报告 2026.pdf", Some(other_team), false);

    let work = add(&mut c, "工作", Some(d), true);
    let work_sub = add(&mut c, "子报告", Some(work), true);
    let work_pdf = add(&mut c, "年度报告.pdf", Some(work), false);
    let work_invoice = add(&mut c, "发票.pdf", Some(work), false);
    let _work_txt = add(&mut c, "年度报告.txt", Some(work), false);

    assert_eq!(
        ids_of(&c, r#""D:\My Projects\" 报告"#),
        [phrase_hit, swapped_words]
    );
    assert_eq!(ids_of(&c, r#""D:\My Projects\报告 2026""#), [phrase_hit]);
    assert_eq!(ids_of(&c, r#""D:\My Pro"#), [my_projects]);
    assert_eq!(ids_of(&c, r"folder:工作\报告"), [work_sub]);
    assert_eq!(ids_of(&c, r"工作\*.pdf"), [work_invoice, work_pdf]);
    assert_eq!(ids_of(&c, r"工作\*.pdf 发票"), [work_invoice]);
}

#[test]
fn connected_folders_keep_order_while_separate_paths_ignore_order_and_repeats_nest() {
    let mut c = Corpus::default();
    let a1 = add(&mut c, "a", None, true);
    let b1 = add(&mut c, "b", Some(a1), true);
    let c1 = add(&mut c, "c", Some(b1), true);
    let abc = add(&mut c, "target.txt", Some(c1), false);

    let c2 = add(&mut c, "c", None, true);
    let a2 = add(&mut c, "a", Some(c2), true);
    let b2 = add(&mut c, "b", Some(a2), true);
    let cab = add(&mut c, "target.txt", Some(b2), false);

    // Only half of `a\b\` is present on this branch.
    let c_half = add(&mut c, "c", Some(a1), true);
    let _ac_only = add(&mut c, "target.txt", Some(c_half), false);

    let ab_then_c = ids_of(&c, r"a\b\ c\ target");
    assert_eq!(ab_then_c, [abc, cab]);
    assert_eq!(ids_of(&c, r"c\ a\b\ target"), ab_then_c);
    assert!(ids_of(&c, r"b\a\ target").is_empty());
    assert!(ids_of(&c, r"b\a\ c\ target").is_empty());

    let src1 = add(&mut c, "src", None, true);
    let _one_src = add(&mut c, "main.rs", Some(src1), false);
    let mid = add(&mut c, "pkg", Some(src1), true);
    let src2 = add(&mut c, "src", Some(mid), true);
    let two_srcs = add(&mut c, "main.rs", Some(src2), false);
    assert_eq!(ids_of(&c, r"src\ src\ main"), [two_srcs]);
}

#[test]
fn sixty_fourth_folder_bit_matches_and_sixty_fifth_becomes_name_text() {
    let mut c = Corpus::default();
    let mut parent = None;
    let mut folder_63 = None;
    for i in 1..=64 {
        parent = Some(add(&mut c, &format!("d{i:02}"), parent, true));
        if i == 63 {
            folder_63 = parent;
        }
    }
    let _at_63 = add(&mut c, "leaf.txt", folder_63, false);
    let at_64 = add(&mut c, "leaf.txt", parent, false);

    let chain_64: String = (1..=64).map(|i| format!(r"d{i:02}\")).collect();
    let separate_64: String = (1..=64).map(|i| format!(r"d{i:02}\ ")).collect();
    assert_eq!(ids_of(&c, &format!("{chain_64}leaf")), [at_64]);
    assert_eq!(ids_of(&c, &format!("{separate_64}leaf")), [at_64]);
    assert!(ids_of(&c, &format!(r"{separate_64}d65\leaf")).is_empty());
}

fn rich_filter_corpus() -> (Corpus, LocalDateTime) {
    let ref_now = LocalDateTime::new(2026, 7, 15, 12, 0, 0, 0).unwrap();
    let d_jan = Some(LocalDateTime::midnight(2026, 1, 10).unwrap());
    let d_jun = Some(LocalDateTime::midnight(2026, 6, 20).unwrap());
    let d_jul = Some(LocalDateTime::midnight(2026, 7, 12).unwrap());
    let d_old = Some(LocalDateTime::midnight(2025, 3, 1).unwrap());
    let mb = 1_048_576_u64;

    let mut c = Corpus::default();
    let c_drive = add_entry(&mut c, "C:", None, true, 0, d_jul);
    let c_docs = add_entry(&mut c, "Documents", Some(c_drive), true, 0, d_jul);
    add_entry(&mut c, "报告.pdf", Some(c_docs), false, 20 * mb, d_jul);

    let d_drive = add_entry(&mut c, "D:", None, true, 0, d_jul);
    let work = add_entry(&mut c, "工作", Some(d_drive), true, 0, d_jul);
    add_entry(&mut c, "年度报告.pdf", Some(work), false, 25 * mb, d_jun);
    add_entry(
        &mut c,
        "年度报告-草稿.pdf",
        Some(work),
        false,
        25 * mb,
        d_jun,
    );
    add_entry(&mut c, "发票汇总.pdf", Some(work), false, 500, d_jul);
    add_entry(&mut c, "发票明细.docx", Some(work), false, 15 * mb, d_jan);
    add_entry(&mut c, "无日期报告.pdf", Some(work), false, 20 * mb, None);

    let projects = add_entry(&mut c, "My Projects", Some(d_drive), true, 0, d_jul);
    add_entry(
        &mut c,
        "report_2026.pdf",
        Some(projects),
        false,
        30 * mb,
        d_jun,
    );
    add_entry(
        &mut c,
        "report_draft.pdf",
        Some(projects),
        false,
        30 * mb,
        d_jun,
    );
    add_entry(
        &mut c,
        "report 第一 稿.docx",
        Some(projects),
        false,
        30 * mb,
        d_jun,
    );
    add_entry(
        &mut c,
        "report_clean.docx",
        Some(projects),
        false,
        30 * mb,
        d_jan,
    );
    add_entry(&mut c, "report.tmp", Some(projects), false, 30 * mb, d_jun);
    add_entry(&mut c, "report.bak", Some(projects), false, 30 * mb, d_jun);
    add_entry(
        &mut c,
        "huge_report.pdf",
        Some(projects),
        false,
        2048 * mb,
        d_old,
    );

    let src = add_entry(&mut c, "src", Some(d_drive), true, 0, d_jul);
    let ui = add_entry(&mut c, "ui", Some(src), true, 0, d_jul);
    add_entry(&mut c, "main.rs", Some(ui), false, 4_000, d_jul);
    let inner_src = add_entry(&mut c, "src", Some(ui), true, 0, d_jul);
    add_entry(
        &mut c,
        "main_nested.rs",
        Some(inner_src),
        false,
        8_000,
        d_jul,
    );
    (c, ref_now)
}

#[test]
fn character_by_character_typing_and_deleting_across_new_filters_matches_fresh_search() {
    let (c, ref_now) = rich_filter_corpus();
    let hooks = SearchHooks::default();
    let fresh = |q: &str| Session::default().update(&c, q, ref_now, &hooks).to_vec();

    let queries = [
        "报告 -草稿",
        r#"report -"第一 稿" -ext:tmp;bak -*.bak"#,
        "date:week",
        "date:2026-01..2026-06",
        "date:>2026-06",
        "size:10mb..1gb",
        "'size:10 mb..1 gb'",
        "ext:pdf ext:docx report",
        "*.pdf 发票",
        "*.pdf *.docx",
        r"D:\工作\报告",
        r"ui\ src\ main",
        r"src\ src\ main",
        r#""D:\My Projects\" ext:pdf ext:docx date:2026-01..2026-06 size:10mb..1gb report -draft -"第一 稿""#,
    ];

    let mut session = Session::default();
    for query in queries {
        let ends: Vec<usize> = query
            .char_indices()
            .map(|(i, ch)| i + ch.len_utf8())
            .collect();
        for &end in &ends {
            let prefix = &query[..end];
            assert_eq!(
                session.update(&c, prefix, ref_now, &hooks),
                fresh(prefix),
                "{prefix:?}"
            );
        }
        for &end in ends.iter().rev() {
            let prefix = &query[..end];
            assert_eq!(
                session.update(&c, prefix, ref_now, &hooks),
                fresh(prefix),
                "del {prefix:?}"
            );
        }
        assert_eq!(session.update(&c, "", ref_now, &hooks), fresh(""));
    }

    // Backspacing or replacing filters mid-session must never retain stale matches.
    let edits = [
        "report",
        "report -d",
        "report -dr",
        "report -",
        "report",
        "*.pdf",
        "*.pdf ",
        "*.pdf 发票",
        "*.pdf",
        "size:10mb..1gb",
        "size:10mb..",
        "date:2026-01..2026-06",
        "date:>2026-06",
        r"D:\工作\报告",
        r"C:\Documents\报告",
    ];
    for step in edits {
        assert_eq!(
            session.update(&c, step, ref_now, &hooks),
            fresh(step),
            "step {step:?}"
        );
    }
}

fn append_streaming_batch(c: &mut Corpus, d_drive: EntryId, batch: usize) -> usize {
    let before = c.len();
    let d_jun = Some(LocalDateTime::midnight(2026, 6, 15).unwrap());
    let mb = 1_048_576_u64;

    let work_branch = add_entry(c, "工作", Some(d_drive), true, 0, d_jun);
    add_entry(
        c,
        &format!("新增报告_{batch}.pdf"),
        Some(work_branch),
        false,
        20 * mb,
        d_jun,
    );
    add_entry(
        c,
        &format!("新增报告_草稿_{batch}.pdf"),
        Some(work_branch),
        false,
        20 * mb,
        d_jun,
    );

    let proj_branch = add_entry(c, "My Projects", Some(d_drive), true, 0, d_jun);
    add_entry(
        c,
        &format!("stream_report_{batch}.docx"),
        Some(proj_branch),
        false,
        40 * mb,
        d_jun,
    );
    add_entry(
        c,
        &format!("stream_report_draft_{batch}.pdf"),
        Some(proj_branch),
        false,
        40 * mb,
        d_jun,
    );

    let outer_src = add_entry(c, "src", Some(d_drive), true, 0, d_jun);
    let ui = add_entry(c, "ui", Some(outer_src), true, 0, d_jun);
    let inner_src = add_entry(c, "src", Some(ui), true, 0, d_jun);
    add_entry(
        c,
        &format!("main_stream_{batch}.rs"),
        Some(inner_src),
        false,
        12 * mb,
        d_jun,
    );
    c.len() - before
}

#[test]
fn streaming_new_files_and_folders_while_searching_new_filters_matches_fresh_search() {
    let (mut c, ref_now) = rich_filter_corpus();
    let hooks = SearchHooks::default();
    let queries = [
        "report -draft -ext:tmp -*.bak",
        "date:2026-01..2026-06",
        "size:10mb..1gb",
        "ext:pdf ext:docx *.xlsx",
        r"ui\ src\ main",
        r"src\ src\ main",
        r"D:\工作\报告 -草稿",
        r#""D:\My Projects\" *.pdf ext:docx date:2026-01..2026-07 size:10mb..1gb report -draft"#,
    ];
    let mut sessions: Vec<Session> = (0..queries.len()).map(|_| Session::default()).collect();
    for (s, q) in sessions.iter_mut().zip(queries) {
        assert_eq!(
            s.update(&c, q, ref_now, &hooks),
            Session::default().update(&c, q, ref_now, &hooks),
            "initial {q}"
        );
    }

    let d_drive = c.find_relative("D:").unwrap();
    for batch in 0..4 {
        let added = append_streaming_batch(&mut c, d_drive, batch);
        for (s, q) in sessions.iter_mut().zip(queries) {
            let actual = s.update(&c, q, ref_now, &hooks).to_vec();
            let expected = Session::default().update(&c, q, ref_now, &hooks).to_vec();
            assert_eq!(actual, expected, "batch {batch} query {q:?}");
            assert_eq!(
                s.stats().evaluated_entries,
                added,
                "batch {batch} query {q:?}"
            );
        }
    }
}
