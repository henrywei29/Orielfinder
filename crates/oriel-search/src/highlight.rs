use crate::{
    compact,
    name::scalar_eq_ignore_case,
    scoring::{
        find, initials_start, pinyin_match, tolerant_word_match, NameView, ScoreScratch, Term,
    },
    tokenize, NameScorer, PreparedName, SearchQuery, WildcardMatcher,
};
use std::ops::Range;
use unicode_normalization::{char::canonical_combining_class, UnicodeNormalization};

/// Byte ranges in `name` matched by `query`, suitable for UI result highlighting.
/// Returned ranges lie on UTF-8 character boundaries, are sorted, and merge touching spans.
pub fn matched_ranges(query: &SearchQuery, name: &str) -> Vec<Range<usize>> {
    if name.is_empty() {
        return Vec::new();
    }
    if let Some(wildcard) = query.wildcard_matcher() {
        return merge_ranges(wildcard_ranges(wildcard, name));
    }
    let scorer = NameScorer::from_query(query);
    if scorer.raw().is_empty() {
        return Vec::new();
    }

    let prepared = PreparedName::new(name);
    let view = prepared.view();
    let spans = compact_spans(name);
    // Guard against any hypothetical normalization mismatch so indexing never panics.
    if spans.len() != view.scalars.len() {
        return merge_ranges(
            find_raw_ignore_case(name, scorer.raw())
                .into_iter()
                .collect(),
        );
    }

    let mut ranges = Vec::new();
    let mut scratch = ScoreScratch::default();
    for term in scorer.terms() {
        if let Some(found) = term_ranges(term, name, view, &spans, &mut scratch) {
            ranges.extend(found);
        }
    }

    // Punctuation- or emoji-only tokens disappear from compact terms; highlight them verbatim.
    for token in tokenize(scorer.raw()) {
        if !token.is_empty() && compact(token).is_empty() {
            if let Some(span) = find_raw_ignore_case(name, token) {
                ranges.push(span);
            }
        }
    }

    if ranges.is_empty() {
        if let Some(span) = find_raw_ignore_case(name, scorer.raw()) {
            ranges.push(span);
        }
    }
    merge_ranges(ranges)
}

fn term_ranges(
    term: &Term,
    raw_name: &str,
    view: NameView<'_>,
    spans: &[Range<usize>],
    scratch: &mut ScoreScratch,
) -> Option<Vec<Range<usize>>> {
    let len = term.scalars.len();
    if len == 0 {
        return None;
    }

    // 1. Verbatim / compact substring (covers case, fullwidth, and inner punctuation like v2.0.5).
    if let Some(pos) = find(view.scalars, term) {
        return Some(vec![compact_range_to_bytes(spans, pos..pos + len)]);
    }
    if let Some(raw_span) = find_raw_ignore_case(raw_name, &term.text) {
        return Some(vec![raw_span]);
    }

    // 2. Pinyin (full, initials, or mixed, reusing scoring.rs rules).
    if term.pinyin && view.han.len() != 0 {
        if let Some((_, han_span)) = pinyin_match(term, view, scratch) {
            return Some(vec![compact_range_to_bytes(spans, han_span)]);
        }
    }

    // 3. Word initials / CamelCase acronyms (highlights each initial separately).
    if let Some(first_pos) = initials_start(term, view) {
        let initial_ranges: Vec<_> = view
            .initials()
            .skip_while(|&(pos, _)| pos < first_pos)
            .take(len)
            .map(|(pos, _)| spans[pos].clone())
            .collect();
        if initial_ranges.len() == len {
            return Some(initial_ranges);
        }
    }

    // 4. One-edit tolerance against an entire word (highlights that whole word).
    if let Some(word_span) = tolerant_word_match(term, view) {
        return Some(vec![compact_range_to_bytes(spans, word_span)]);
    }

    None
}

fn compact_range_to_bytes(spans: &[Range<usize>], range: Range<usize>) -> Range<usize> {
    spans[range.start].start..spans[range.end - 1].end
}

/// Map every compact alphanumeric scalar of `PreparedName` back to its UTF-8 byte span in `name`.
fn compact_spans(name: &str) -> Vec<Range<usize>> {
    if name.is_ascii() {
        return name
            .bytes()
            .enumerate()
            .filter(|(_, b)| b.is_ascii_alphanumeric())
            .map(|(i, _)| i..i + 1)
            .collect();
    }

    // Keep combining marks and Hangul conjoining vowels/trails attached to their starter
    // so NFKC composition never crosses a cluster boundary.
    let mut clusters: Vec<Range<usize>> = Vec::new();
    for (byte, ch) in name.char_indices() {
        let end = byte + ch.len_utf8();
        let attaches = canonical_combining_class(ch) != 0 || matches!(ch, '\u{1160}'..='\u{11ff}');
        if attaches {
            if let Some(last) = clusters.last_mut() {
                last.end = end;
                continue;
            }
        }
        clusters.push(byte..end);
    }

    if !clusters
        .iter()
        .flat_map(|r| name[r.clone()].nfkc())
        .eq(name.nfkc())
    {
        let mut merged: Vec<Range<usize>> = Vec::with_capacity(clusters.len());
        for range in clusters {
            if let Some(last) = merged.last_mut() {
                let combined = last.start..range.end;
                let separate = name[last.clone()].nfkc().chain(name[range.clone()].nfkc());
                if !name[combined].nfkc().eq(separate) {
                    last.end = range.end;
                    continue;
                }
            }
            merged.push(range);
        }
        clusters = merged;
    }

    let mut spans = Vec::new();
    for range in clusters {
        let count = name[range.clone()]
            .nfkc()
            .flat_map(char::to_uppercase)
            .filter(|c| c.is_alphanumeric())
            .count();
        for _ in 0..count {
            spans.push(range.clone());
        }
    }
    spans
}

fn find_raw_ignore_case(haystack: &str, needle: &str) -> Option<Range<usize>> {
    if needle.is_empty() {
        return None;
    }
    if haystack.is_ascii() && needle.is_ascii() {
        return haystack
            .as_bytes()
            .windows(needle.len())
            .position(|w| w.eq_ignore_ascii_case(needle.as_bytes()))
            .map(|start| start..start + needle.len());
    }
    for (start, _) in haystack.char_indices() {
        let mut iter = haystack[start..].chars();
        if needle
            .chars()
            .all(|q| iter.next().is_some_and(|c| scalar_eq_ignore_case(c, q)))
        {
            let end = haystack.len() - iter.as_str().len();
            return Some(start..end);
        }
    }
    None
}

fn wildcard_ranges(wildcard: &WildcardMatcher, name: &str) -> Vec<Range<usize>> {
    if !wildcard.matches(name) {
        return Vec::new();
    }
    let pattern = wildcard.pattern();
    let chars: Vec<(Range<usize>, char)> = name
        .char_indices()
        .map(|(i, c)| (i..i + c.len_utf8(), c))
        .collect();
    let m = pattern.len();
    let n = chars.len();
    let stride = n + 1;

    // Suffix reachability table: reachable[pi * stride + ni] means pattern[pi..] matches chars[ni..].
    let mut reachable = vec![false; (m + 1) * stride];
    reachable[m * stride + n] = true;
    for pi in (0..m).rev() {
        let pat = pattern[pi];
        if pat == '*' {
            for ni in (0..=n).rev() {
                reachable[pi * stride + ni] = reachable[(pi + 1) * stride + ni]
                    || (ni < n && reachable[pi * stride + ni + 1]);
            }
        } else {
            for ni in 0..n {
                let single = pat == '?' || scalar_eq_ignore_case(pat, chars[ni].1);
                reachable[pi * stride + ni] = single && reachable[(pi + 1) * stride + ni + 1];
            }
        }
    }

    let mut ranges = Vec::new();
    let (mut pi, mut ni) = (0, 0);
    while pi < m {
        if pattern[pi] == '*' {
            if reachable[(pi + 1) * stride + ni] {
                pi += 1;
            } else if ni < n {
                ni += 1;
            } else {
                break;
            }
        } else if ni < n {
            ranges.push(chars[ni].0.clone());
            pi += 1;
            ni += 1;
        } else {
            break;
        }
    }
    ranges
}

fn merge_ranges(mut ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    ranges.retain(|r| r.start < r.end);
    ranges.sort_unstable_by_key(|r| (r.start, r.end));
    let mut merged: Vec<Range<usize>> = Vec::with_capacity(ranges.len());
    for range in ranges {
        if let Some(last) = merged.last_mut() {
            if range.start <= last.end {
                last.end = last.end.max(range.end);
                continue;
            }
        }
        merged.push(range);
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LocalDateTime;

    fn now() -> LocalDateTime {
        LocalDateTime::midnight(2026, 12, 25).unwrap()
    }

    fn check_invariants<'a>(name: &'a str, ranges: &[Range<usize>]) -> Vec<&'a str> {
        for (index, range) in ranges.iter().enumerate() {
            assert!(range.start < range.end, "empty range {range:?} in {name:?}");
            assert!(
                range.end <= name.len(),
                "out-of-bounds range {range:?} for len {} in {name:?}",
                name.len()
            );
            assert!(
                name.is_char_boundary(range.start) && name.is_char_boundary(range.end),
                "non-char-boundary range {range:?} in {name:?}"
            );
            if index > 0 {
                assert!(
                    ranges[index - 1].end < range.start,
                    "overlapping or unmerged adjacent ranges {:?} and {:?} in {name:?}",
                    ranges[index - 1],
                    range
                );
            }
        }
        ranges.iter().map(|r| &name[r.clone()]).collect()
    }

    fn slices<'a>(query: &str, name: &'a str) -> Vec<&'a str> {
        let parsed = SearchQuery::parse(query, now());
        let ranges = matched_ranges(&parsed, name);
        check_invariants(name, &ranges)
    }

    #[test]
    fn highlights_each_source_in_priority_order() {
        // 1. Verbatim / compact (case, fullwidth, punctuation inside compact span).
        assert_eq!(slices("report", "Annual-Report.pdf"), ["Report"]);
        assert_eq!(slices("v205", "OrielFolder-v2.0.5.zip"), ["v2.0.5"]);
        assert_eq!(
            slices("report", "年度Ｒｅｐｏｒｔ汇总.pdf"),
            ["Ｒｅｐｏｒｔ"]
        );
        assert_eq!(slices("ｒｅｐｏｒｔ", "Annual-Report.pdf"), ["Report"]);
        assert_eq!(slices("ss", "Straße.txt"), ["ß"]);
        assert_eq!(slices("café", "cafe\u{301}.txt"), ["cafe\u{301}"]);

        // 2. Pinyin (full, initials, mixed, polyphonic, zh/ch/sh, ü -> v/u).
        assert_eq!(slices("baogao", "2026年度报告.docx"), ["报告"]);
        assert_eq!(slices("bg", "2026年度报告.docx"), ["报告"]);
        assert_eq!(slices("baog", "2026年度报告.docx"), ["报告"]);
        assert_eq!(slices("bgao", "2026年度报告.docx"), ["报告"]);
        assert_eq!(slices("chq", "重庆调研.md"), ["重庆"]);
        assert_eq!(slices("zhq", "重庆调研.md"), ["重庆"]);
        assert_eq!(slices("lv", "绿色主题.json"), ["绿"]);

        // 3. Word initials (CamelCase, hyphen/underscore words, digit transitions, touching initials merge).
        assert_eq!(slices("mvc", "ModelViewController.rs"), ["M", "V", "C"]);
        assert_eq!(slices("mvc", "model-view-controller.rs"), ["m", "v", "c"]);
        assert_eq!(slices("v2c", "Visual20Code.exe"), ["V", "2", "C"]);
        assert_eq!(slices("v2c", "Visual2Code.exe"), ["V", "2C"]);

        // 4. One-edit tolerance highlights the entire matched word.
        assert_eq!(slices("budjet", "annual-budget-2026.xlsx"), ["budget"]);
        assert_eq!(slices("rpeort", "draft_report_v1.pdf"), ["report"]);

        // Priority order: compact (1) beats pinyin (2), pinyin (2) beats initials (3).
        assert_eq!(slices("bg", "bg_报告.txt"), ["bg"]);
        assert_eq!(slices("bg", "BigGame_报告.txt"), ["报告"]);

        // Adjacent ranges from separate terms merge cleanly.
        assert_eq!(slices("report bg", "报告Report.pdf"), ["报告Report"]);
    }

    #[test]
    fn wildcards_mixed_scripts_emoji_long_names_and_empty_queries() {
        assert_eq!(slices("*.pdf", "年度报告.PDF"), [".PDF"]);
        assert_eq!(
            slices("report*2026?.pdf", "report_annual_2026A.pdf"),
            ["report", "2026A.pdf"]
        );
        assert_eq!(slices("file?.txt", "file😀.txt"), ["file😀.txt"]);
        assert!(slices("*", "anything.txt").is_empty());
        assert!(slices("*.jpg", "report.pdf").is_empty());

        for no_name in ["", "   ", "pic:", "folder:", r"工作\", "size:>1mb"] {
            assert!(slices(no_name, "报告.jpg").is_empty(), "{no_name}");
        }
        assert!(slices("absent", "报告.jpg").is_empty());
        assert!(slices("report", "").is_empty());

        assert_eq!(
            slices("😀 bg v205", "😀2026_Annual_年度报告_v2.0.5.pdf"),
            ["😀", "报告", "v2.0.5"]
        );

        let long_name = format!(
            "{}_报告_ModelViewController_v2.0.5_budget.txt",
            "长名字前缀a".repeat(80)
        );
        assert_eq!(
            slices("doc:bg mvc v205 budjet", &long_name),
            ["报告", "M", "V", "C", "v2.0.5", "budget"]
        );
    }

    #[test]
    fn non_wildcard_scorer_matches_always_yield_non_empty_valid_ranges() {
        let names = [
            "Report.pdf",
            "annual-report-v2.0.5.pdf",
            "Ｒｅｐｏｒｔ-2026.docx",
            "2026年度财务报告.pdf",
            "重庆项目_VisualStudioCode.rs",
            "model-view-controller_绿.txt",
            "Visual2Code_budget.xlsx",
            "cafe\u{301}-报告.txt",
            "foo A\u{301}",
            "Straße.txt",
            "SSx",
            "𐐨.txt",
            "---😀---",
            "\u{0345}.txt",
            "野家店.txt",
            "ıabc.ico",
            &format!("{}_年度报告_ModelViewController.pdf", "prefix9".repeat(60)),
        ];
        let queries = [
            "report",
            "rpeort",
            "v205",
            "ｒｅｐｏｒｔ",
            "baogao",
            "bg",
            "baog",
            "bgao",
            "chongqing",
            "chq",
            "zhq",
            "lv",
            "lu",
            "vsc",
            "mvc",
            "v2c",
            "budjet",
            "café",
            "a",
            "ß",
            "SS",
            "𐐀",
            "---",
            "😀",
            "\u{0345}",
            "野𠮷家店",
            "i",
            "report bg",
            "doc:报告",
            "folder:vsc",
            "\"annual report\"",
            "report report ---",
        ];

        for query_text in queries {
            let query = SearchQuery::parse(query_text, now());
            assert!(query.wildcard_matcher().is_none(), "{query_text}");
            let scorer = NameScorer::from_query(&query);
            for name in names {
                let ranges = matched_ranges(&query, name);
                check_invariants(name, &ranges);
                let matched = scorer.score(&PreparedName::new(name)).is_some();
                if matched && query.name_filter().is_some() {
                    assert!(
                        !ranges.is_empty(),
                        "NameScorer matched query={query_text:?} on name={name:?}, but matched_ranges returned empty"
                    );
                }
            }
        }
    }
}
