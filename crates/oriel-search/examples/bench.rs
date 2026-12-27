//! Run with `cargo run --release -p oriel-search --example bench --offline`.
use oriel_search::{
    AppendEntry, Corpus, Entry, EntryFacts, EntryFlags, EntryId, LocalDateTime, MatchScratch,
    SearchHooks, SearchQuery, Session, Threading, THREAD_THRESHOLD,
};
use std::{hint::black_box, time::Instant};

fn main() {
    let now = LocalDateTime::midnight(2024, 7, 4).unwrap();
    const PARSES: u32 = 100_000;
    let start = Instant::now();
    for _ in 0..PARSES {
        black_box(SearchQuery::parse(
            black_box("kind:doc size:>1mb report 2024"),
            now,
        ));
    }
    println!(
        "parse: {:.1} ns/query ({PARSES} iterations)",
        start.elapsed().as_nanos() as f64 / f64::from(PARSES)
    );

    // Generate outside the timed loops: varied ordinary names, including matches,
    // misses, punctuation, non-ASCII, and terms in both orders.
    let names: Vec<String> = (0..1_000_000)
        .map(|i| {
            let year = 2020 + i % 7;
            match i % 8 {
                0 => format!("annual-report-{year}-{:06}.pdf", i / 8),
                1 => format!("project_budget_{year}_{:06}.xlsx", i / 8),
                2 => format!("server-{year}-{:06}.log", i / 8),
                3 => format!("IMG_{year}_{:06}.jpg", i / 8),
                4 => format!("{year}_report_final_{:06}.docx", i / 8),
                5 => format!("会议记录-{year}-{:06}.txt", i / 8),
                6 => format!("source-module-{:06}.rs", i / 8),
                _ => format!("archive-backup-{year}-{:06}.zip", i / 8),
            }
        })
        .collect();

    for text in ["report", "reprot 2024", "*.log"] {
        let query = SearchQuery::parse(text, now);
        let mut scratch = MatchScratch::default();
        let start = Instant::now();
        let mut matches = 0_usize;
        for name in &names {
            matches += usize::from(query.matches_with_scratch(
                &EntryFacts {
                    name: black_box(name),
                    is_dir: false,
                    size: 2_000_000,
                    modified: Some(now),
                },
                &mut scratch,
            ));
        }
        let elapsed = start.elapsed();
        black_box(matches);
        println!(
            "{text:?}: {:.0} names/sec ({} names, {matches} matches, {:.3} s)",
            names.len() as f64 / elapsed.as_secs_f64(),
            names.len(),
            elapsed.as_secs_f64()
        );
    }
    drop(names);
    matching_bench(now);
}

fn generated_corpus(size: usize, now: LocalDateTime) -> Corpus {
    let mut corpus = Corpus::default();
    let mut group = 0;
    while corpus.len() < size {
        let depth = 2 + group % 7;
        let mut parent = None;
        for level in 0..depth {
            if corpus.len() == size {
                break;
            }
            let name = match level {
                0 => format!("project-{group:05}"),
                1 => "src".to_owned(),
                2 => "ui".to_owned(),
                3 => "资料".to_owned(),
                _ => format!("module-{level}"),
            };
            let id = EntryId(corpus.len() as u32);
            corpus
                .append_batch([AppendEntry {
                    name: name.as_str().into(),
                    parent,
                    flags: EntryFlags::DIRECTORY,
                    size: 0,
                    modified: Some(now),
                }])
                .unwrap();
            parent = Some(id);
        }
        // Around ten percent common leaf names, plus shared folder components.
        let count = 120.min(size - corpus.len());
        let names: Vec<_> = (0..count)
            .map(|j| {
                let i = group * 120 + j;
                if i.is_multiple_of(10) {
                    return ["index.js", "README.md", "新建文件夹"][(i / 10) % 3].to_owned();
                }
                let year = 2020 + i % 10;
                match i % 12 {
                    0 => format!("report-{year}-{i:07}.pdf"),
                    1 => format!("annual-report-{year}-{i:07}.docx"),
                    2 => format!("报告-{year}-{i:07}.docx"),
                    3 => format!("年度报告-{year}-{i:07}.pdf"),
                    4 => format!("Visual Studio Code-{i:07}.txt"),
                    5 => format!("main-{i:07}.rs"),
                    6 => format!("server-{i:07}.log"),
                    7 => format!("IMG-{year}-{i:07}.jpg"),
                    8 => format!("重庆-资料-{i:07}.txt"),
                    9 => format!("budget-{year}-{i:07}.xlsx"),
                    10 => format!("archive-{year}-{i:07}.zip"),
                    _ => format!("orielFolderDev-{i:07}.json"),
                }
            })
            .collect();
        corpus
            .append_batch(names.iter().map(|name| AppendEntry {
                name: name.as_str().into(),
                parent,
                flags: if name == "新建文件夹" {
                    EntryFlags::DIRECTORY
                } else {
                    EntryFlags::default()
                },
                size: 2_000_000,
                modified: Some(now),
            }))
            .unwrap();
        group += 1;
    }
    corpus
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

fn keystroke(corpus: &Corpus, text: &str, now: LocalDateTime, threading: Threading) -> f64 {
    measure(corpus, text, now, threading)[0]
}

fn measure(corpus: &Corpus, text: &str, now: LocalDateTime, threading: Threading) -> [f64; 4] {
    let mut timings: [Vec<f64>; 4] = std::array::from_fn(|_| Vec::new());
    for _ in 0..5 {
        let mut session = Session::default();
        let start = Instant::now();
        black_box(session.update(
            black_box(corpus),
            black_box(text),
            now,
            &SearchHooks {
                threading,
                ..SearchHooks::default()
            },
        ));
        timings[0].push(start.elapsed().as_secs_f64() * 1000.0);
        let stats = session.stats();
        timings[1].push(stats.name_time.as_secs_f64() * 1000.0);
        timings[2].push(stats.entry_time.as_secs_f64() * 1000.0);
        timings[3].push(stats.top_k_time.as_secs_f64() * 1000.0);
    }
    timings.map(median)
}

fn matching_bench(now: LocalDateTime) {
    println!("\nM7.3 full keystroke medians (5 runs, parse + match + top-K; sandbox indicative)");
    println!(
        "packed row={} bytes, public Entry={} bytes, name header={} bytes, thread threshold={} distinct candidates, available cores={}",
        Corpus::row_bytes(), std::mem::size_of::<Entry>(),Corpus::name_header_bytes(),
        THREAD_THRESHOLD,
        std::thread::available_parallelism().map_or(1, |n| n.get())
    );
    println!("threshold probe: entries / distinct / single-ms / parallel-ms (rpeort)");
    for size in [4096, 8192, 10000, 16384, 20000, 32768, 40000, 65536] {
        let c = generated_corpus(size, now);
        println!(
            "{size:>7} / {:>7} / {:>9.3} / {:>11.3}",
            c.name_count(),
            keystroke(&c, "rpeort", now, Threading::Single),
            keystroke(&c, "rpeort", now, Threading::Parallel)
        );
    }
    for size in [100_000, 1_000_000] {
        let start = Instant::now();
        let corpus = generated_corpus(size, now);
        let build = start.elapsed();
        println!("\nentries={} distinct={} build={:.3}s heap={} bytes ({:.1}/entry, {:.1}/distinct incl rows)",
            corpus.len(),corpus.name_count(),build.as_secs_f64(),corpus.heap_bytes(),
            corpus.heap_bytes() as f64/corpus.len() as f64,corpus.heap_bytes() as f64/corpus.name_count() as f64);
        println!("query                single-ms parallel-ms  parallel name / entry / top-K ms");
        for query in [
            "report",
            "rpeort",
            "baogao",
            "bg",
            "vsc",
            "src\\ main",
            "kind:doc 2024",
            "*.log",
            "report -draft",
            "*.pdf report",
            "ui\\ src\\ main",
        ] {
            let single = measure(&corpus, query, now, Threading::Single);
            let parallel = measure(&corpus, query, now, Threading::Parallel);
            println!(
                "{query:<20} {:>9.3} {:>11.3} {:>9.3} / {:>7.3} / {:>7.3}",
                single[0], parallel[0], parallel[1], parallel[2], parallel[3]
            );
        }
        let sequence = ["r", "re", "rep", "repo", "repor", "report"];
        let mut refine: Vec<Vec<f64>> = vec![Vec::new(); sequence.len()];
        for _ in 0..5 {
            let mut session = Session::default();
            for (i, text) in sequence.iter().enumerate() {
                let start = Instant::now();
                black_box(session.update(&corpus, text, now, &SearchHooks::default()));
                refine[i].push(start.elapsed().as_secs_f64() * 1000.0);
            }
        }
        println!("typing               full-ms   refine-ms  evaluated-names");
        let mut session = Session::default();
        for (text, timings) in sequence.iter().zip(refine) {
            session.update(&corpus, text, now, &SearchHooks::default());
            println!(
                "{text:<20} {:>9.3} {:>11.3} {:>10}",
                keystroke(&corpus, text, now, Threading::Auto),
                median(timings),
                session.stats().evaluated_names
            );
        }
    }
}
