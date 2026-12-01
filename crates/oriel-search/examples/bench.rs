//! Run with `cargo run --release -p oriel-search --example bench --offline`.
use oriel_search::{EntryFacts, LocalDateTime, MatchScratch, SearchQuery};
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
}
