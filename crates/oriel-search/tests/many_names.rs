//! With many names a search uses threads, looks at the cheap things first and goes on from
//! the search before it. It has to find the same as looking at one entry after the other.

use oriel_search::{
    AppendEntry, Corpus, EntryFacts, EntryFlags, EntryId, LocalDateTime, MatchClass, NameScorer,
    PreparedName, SearchHooks, SearchQuery, SearchResult, Session, Threading, THREAD_THRESHOLD,
};

fn now() -> LocalDateTime {
    LocalDateTime::midnight(2026, 7, 15).unwrap()
}

struct Random(u64);

impl Random {
    fn below(&mut self, end: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % end as u64) as usize
    }

    fn one_of<T: Copy>(&mut self, values: &[T]) -> T {
        values[self.below(values.len())]
    }
}

const FOLDERS: [&str; 7] = ["C:", "D:", "src", "ui", "Reports", "工作", "My Projects"];

struct ManyNames {
    corpus: Corpus,
    /// In the order of the entries.
    names: Vec<PreparedName>,
}

impl ManyNames {
    fn new() -> Self {
        let mut random = Random(20_261_225);
        let mut many = Self {
            corpus: Corpus::default(),
            names: Vec::new(),
        };
        many.add(AppendEntry::new(FOLDERS[0], None), &mut random, true);
        for index in 1..60 {
            let parent = (index > 1).then(|| EntryId(random.below(index) as u32));
            let folder = AppendEntry::new(random.one_of(&FOLDERS), parent);
            many.add(folder, &mut random, true);
        }
        for number in 0..THREAD_THRESHOLD + 3000 {
            let name = file_name(&mut random, number);
            let parent = Some(EntryId(random.below(60) as u32));
            many.add(AppendEntry::new(name.as_str(), parent), &mut random, false);
        }
        many
    }

    fn add(&mut self, mut entry: AppendEntry<'_>, random: &mut Random, is_dir: bool) {
        const DAYS: [(i32, u8, u8); 4] =
            [(2024, 2, 29), (2026, 1, 10), (2026, 6, 20), (2026, 7, 12)];
        let (year, month, day) = random.one_of(&DAYS);
        entry.modified = LocalDateTime::midnight(year, month, day);
        entry.size = random.one_of(&[0, 500, 20 << 20, 2 << 30]);
        if is_dir {
            entry.flags = EntryFlags::DIRECTORY;
        }
        let id = self.corpus.append_batch([entry]).unwrap()[0];
        let name = self.name_of(id).to_owned();
        self.names.push(PreparedName::new(&name));
    }

    fn name_of(&self, id: EntryId) -> &str {
        let entry = self.corpus.entry(id).unwrap();
        self.corpus.name_text(entry.name).unwrap()
    }

    /// One entry after the other, with nothing but the rules.
    fn expected(&self, text: &str) -> Vec<(EntryId, MatchClass)> {
        let query = SearchQuery::parse(text, now());
        let scorer = NameScorer::new(query.name_filter().unwrap_or_default());
        let folders = query.path_terms();
        let folders: Vec<_> = folders.into_iter().map(FolderRule::new).collect();
        let mut found = Vec::new();
        for (index, name) in self.names.iter().enumerate() {
            let id = EntryId(index as u32);
            let Some(class) = scorer.score(name) else {
                continue;
            };
            let entry = self.corpus.entry(id).unwrap();
            let facts = EntryFacts {
                name: name.as_str(),
                is_dir: entry.flags.is_dir(),
                size: entry.size,
                modified: entry.modified,
            };
            if query.matches_metadata(&facts) && self.is_inside(id, &folders) {
                found.push((id, class));
            }
        }
        found
    }

    /// Whether the folders are above the entry, the last one nearest to it.
    fn is_inside(&self, id: EntryId, folders: &[FolderRule]) -> bool {
        let mut left = folders;
        let mut above = self.corpus.entry(id).unwrap().parent;
        while let (Some(id), Some((nearest, rest))) = (above, left.split_last()) {
            if nearest.allows(&self.names[id.0 as usize]) {
                left = rest;
            }
            above = self.corpus.entry(id).unwrap().parent;
        }
        left.is_empty()
    }
}

enum FolderRule {
    Drive(String),
    Words(NameScorer),
}

impl FolderRule {
    fn new(folder: &str) -> Self {
        if folder.ends_with(':') {
            Self::Drive(folder.to_uppercase())
        } else {
            Self::Words(NameScorer::new(folder))
        }
    }

    fn allows(&self, name: &PreparedName) -> bool {
        match self {
            Self::Drive(drive) => name.as_str() == drive,
            Self::Words(words) => words.score(name).is_some(),
        }
    }
}

fn file_name(random: &mut Random, number: usize) -> String {
    const WORDS: [&str; 14] = [
        "report",
        "Report",
        "reprot",
        "airport",
        "报告",
        "重庆",
        "草稿",
        "draft",
        "Visual Studio Code",
        "budget",
        "2024",
        "main",
        "café",
        "x",
    ];
    const ENDS: [&str; 8] = [".pdf", ".PDF", ".docx", ".log", ".tar.gz", ".", "", ".bak"];
    let (first, second) = (random.one_of(&WORDS), random.one_of(&WORDS));
    let between = random.one_of(&["", " ", "-", "_"]);
    format!("{first}{between}{second}-{number}{}", random.one_of(&ENDS))
}

fn hooks(threading: Threading) -> SearchHooks<'static> {
    SearchHooks {
        limit: usize::MAX,
        ranked: 0,
        threading,
        ..SearchHooks::default()
    }
}

fn in_order_of_entries(results: &[SearchResult]) -> Vec<(EntryId, MatchClass)> {
    let mut results: Vec<_> = results.iter().map(|r| (r.entry, r.class)).collect();
    results.sort_unstable_by_key(|(entry, _)| *entry);
    results
}

#[test]
fn a_fast_search_finds_the_same_as_a_simple_one() {
    let many = ManyNames::new();
    for text in [
        "",
        "report",
        "rpeort",
        "baogao",
        "bg",
        "vsc",
        "report 2024",
        "*.pdf",
        "*report*",
        "kind:doc 2024",
        "ext:log;gz report",
        "folder: src",
        "report -draft",
        "report -*.pdf -ext:log",
        "*.pdf 报告",
        "date:2026-01..2026-06 report",
        "size:10mb..1gb cafe",
        r"D:\report",
        r"src\ ui\ main",
        r#""My Projects\" report"#,
        "nothing is called this",
    ] {
        let expected = many.expected(text);
        for threading in [Threading::Single, Threading::Parallel] {
            let mut session = Session::default();
            let results = session.update(&many.corpus, text, now(), &hooks(threading));
            assert!(
                in_order_of_entries(results) == expected,
                "{text:?} with {threading:?} is not the same"
            );
        }
    }
}

#[test]
fn typing_finds_the_same_as_a_simple_search() {
    let many = ManyNames::new();
    for text in [
        "rpeort",
        "baogao 2024",
        r"D:\src\main",
        "*.pdf bg",
        "report -dra",
    ] {
        let mut session = Session::default();
        for (start, character) in text.char_indices() {
            let typed = &text[..start + character.len_utf8()];
            let results = session.update(&many.corpus, typed, now(), &hooks(Threading::Parallel));
            assert!(
                in_order_of_entries(results) == many.expected(typed),
                "{typed:?} is not the same"
            );
        }
    }
}
