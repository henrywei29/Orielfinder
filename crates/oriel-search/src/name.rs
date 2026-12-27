use unicode_normalization::UnicodeNormalization;

// Windows file names usually fit here. Long inputs spill into reusable storage.
pub(crate) struct ScalarBuffer {
    inline: [char; 256],
    overflow: Vec<char>,
    len: usize,
}

impl Default for ScalarBuffer {
    fn default() -> Self {
        Self {
            inline: ['\0'; 256],
            overflow: Vec::new(),
            len: 0,
        }
    }
}

impl ScalarBuffer {
    pub(crate) fn clear(&mut self) {
        self.len = 0;
        self.overflow.clear();
    }

    pub(crate) fn push(&mut self, c: char) {
        if self.len < self.inline.len() {
            self.inline[self.len] = c;
        } else {
            if self.len == self.inline.len() {
                self.overflow.extend_from_slice(&self.inline);
            }
            self.overflow.push(c);
        }
        self.len += 1;
    }

    pub(crate) fn as_slice(&self) -> &[char] {
        if self.len <= self.inline.len() {
            &self.inline[..self.len]
        } else {
            &self.overflow
        }
    }
}

/// Caller-owned reusable candidate buffers. Ordinary names use inline storage for
/// 256 normalized Unicode scalars; longer names grow buffers retained for reuse.
/// Use one per walker/ranking worker. No candidate facts or query state are retained.
#[derive(Default)]
pub struct MatchScratch {
    pub(crate) normalized: ScalarBuffer,
    compact: ScalarBuffer,
}

/// NFKC, then Unicode uppercase, then removal of non-alphanumeric scalars.
/// This allocating helper is intended for preparing query/ranking data once.
pub fn compact(text: &str) -> String {
    text.nfkc()
        .flat_map(char::to_uppercase)
        .filter(|c| c.is_alphanumeric())
        .collect()
}

/// NFKC and Unicode uppercase, split into maximal alphanumeric runs.
/// Punctuation separates words; case changes do not. Allocates owned words for reuse.
pub fn split_words(text: &str) -> Vec<String> {
    let normalized: String = text.nfkc().flat_map(char::to_uppercase).collect();
    normalized
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Whether two scalar sequences are equal or differ by one insertion, deletion,
/// substitution or adjacent transposition. Linear time, no allocation, no folding.
/// Callers comparing prepared terms should normalize/case-fold beforehand.
pub fn one_edit_apart(left: &str, right: &str) -> bool {
    one_edit(left.chars(), right.chars())
}

pub(crate) fn one_edit<
    T: Copy + Eq,
    I: Iterator<Item = T> + Clone,
    J: Iterator<Item = T> + Clone,
>(
    mut left: I,
    mut right: J,
) -> bool {
    let left_len = left.clone().count();
    let right_len = right.clone().count();
    if left_len.abs_diff(right_len) > 1 {
        return false;
    }
    loop {
        match (left.next(), right.next()) {
            (Some(a), Some(b)) if a == b => {}
            (Some(a), Some(b)) => {
                return if left_len == right_len {
                    left.clone().eq(right.clone())
                        || (left.next() == Some(b) && right.next() == Some(a) && left.eq(right))
                } else if left_len > right_len {
                    left.eq(std::iter::once(b).chain(right))
                } else {
                    std::iter::once(a).chain(left).eq(right)
                };
            }
            _ => return true,
        }
    }
}

pub(crate) fn scalar_eq_ignore_case(a: char, b: char) -> bool {
    a == b || a.to_uppercase().eq(b.to_uppercase())
}

pub(crate) fn eq_ignore_case(a: &str, b: &str) -> bool {
    if a.is_ascii() && b.is_ascii() {
        return a.eq_ignore_ascii_case(b);
    }
    let mut a = a.chars();
    let mut b = b.chars();
    loop {
        match (a.next(), b.next()) {
            (Some(a), Some(b)) if scalar_eq_ignore_case(a, b) => {}
            (None, None) => return true,
            _ => return false,
        }
    }
}

/// Where `needle` is, just as it is written apart from upper and lower case.
pub(crate) fn find_ignore_case(haystack: &str, needle: &str) -> Option<std::ops::Range<usize>> {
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

fn contains(haystack: &[char], needle: &[char]) -> bool {
    needle.is_empty()
        || haystack
            .windows(needle.len())
            .any(|window| window == needle)
}

/// Prepared tolerant name predicate, independent of metadata and wildcard syntax.
/// Matching order: raw case-insensitive substring, compact substring, then all
/// distinct compact terms as substrings or (length >= 4) one edit from a whole word.
#[derive(Clone, Debug)]
pub struct NameMatcher {
    raw: String,
    raw_scalars: Vec<char>,
    compact: String,
    compact_scalars: Vec<char>,
    terms: Vec<String>,
    term_scalars: Vec<Vec<char>>,
}

impl NameMatcher {
    /// Prepare the joined query and its original token/quoted-group boundaries once.
    /// `terms` must correspond to the name tokens used to form `query`.
    pub fn new(query: &str, terms: &[&str]) -> Self {
        let compact = compact(query);
        let mut distinct = Vec::new();
        for term in terms {
            let term = self::compact(term);
            if !term.is_empty() && !distinct.contains(&term) {
                distinct.push(term);
            }
        }
        Self {
            raw: query.to_owned(),
            raw_scalars: query.chars().collect(),
            compact_scalars: compact.chars().collect(),
            compact,
            term_scalars: distinct.iter().map(|t| t.chars().collect()).collect(),
            terms: distinct,
        }
    }

    /// Full compact query, useful to later ranking/prefilter layers.
    pub fn compact_query(&self) -> &str {
        &self.compact
    }

    /// Distinct nonempty compact terms in their first-occurrence order.
    pub fn terms(&self) -> &[String] {
        &self.terms
    }

    /// Match with inline scratch for ordinary names; no query preprocessing is repeated.
    pub fn matches(&self, name: &str) -> bool {
        self.matches_with_scratch(name, &mut MatchScratch::default())
    }

    /// Match while retaining candidate storage across calls. ASCII candidates bypass
    /// NFKC (already normalized); the common path does not allocate per candidate.
    /// Unusually long Unicode normalization runs may allocate inside the NFKC iterator.
    pub fn matches_with_scratch(&self, name: &str, scratch: &mut MatchScratch) -> bool {
        if self.raw.is_empty() {
            return true;
        }
        if self.raw.is_ascii() && name.is_ascii() {
            if name
                .as_bytes()
                .windows(self.raw.len())
                .any(|w| w.eq_ignore_ascii_case(self.raw.as_bytes()))
            {
                return true;
            }
        } else if name.char_indices().any(|(start, _)| {
            let mut candidate = name[start..].chars();
            self.raw_scalars.iter().all(|&q| {
                candidate
                    .next()
                    .is_some_and(|c| scalar_eq_ignore_case(c, q))
            })
        }) {
            return true;
        }
        if self.compact_scalars.is_empty() {
            return false;
        }
        scratch.normalized.clear();
        scratch.compact.clear();
        if name.is_ascii() {
            for c in name.chars() {
                scratch.normalized.push(c.to_ascii_uppercase());
            }
        } else {
            for c in name.nfkc().flat_map(char::to_uppercase) {
                scratch.normalized.push(c);
            }
        }
        let normalized = scratch.normalized.as_slice();
        for &c in normalized {
            if c.is_alphanumeric() {
                scratch.compact.push(c);
            }
        }
        let compact = scratch.compact.as_slice();
        if contains(compact, &self.compact_scalars) {
            return true;
        }
        !self.term_scalars.is_empty()
            && self.term_scalars.iter().all(|term| {
                contains(compact, term)
                    || (term.len() >= 4
                        && normalized
                            .split(|c| !c.is_alphanumeric())
                            .filter(|w| !w.is_empty())
                            .any(|word| one_edit(term.iter().copied(), word.iter().copied())))
            })
    }
}
