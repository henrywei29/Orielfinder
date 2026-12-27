use crate::{name::scalar_eq_ignore_case, MatchScratch};

/// Prepared case-insensitive full-name glob: `*` consumes zero or more scalars,
/// `?` exactly one scalar; all other characters are literal. No NFKC or tolerance.
/// One iterative last-star engine handles every pattern in O(name * pattern) worst
/// case, O(name + pattern) storage, with no recursion, regex or exponential search.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WildcardMatcher {
    pattern: Vec<char>,
    ascii: Option<Vec<u8>>,
    has_question: bool,
}

impl WildcardMatcher {
    /// Prepare a pattern once, collapsing adjacent stars without changing its meaning.
    pub fn new(pattern: &str) -> Self {
        let mut prepared = Vec::new();
        for c in pattern.chars() {
            if c != '*' || prepared.last() != Some(&'*') {
                prepared.push(c);
            }
        }
        let ascii = prepared
            .iter()
            .all(char::is_ascii)
            .then(|| prepared.iter().map(|&c| c as u8).collect());
        Self {
            pattern: prepared,
            ascii,
            has_question: pattern.contains('?'),
        }
    }

    /// Match the entire name, using inline storage for ordinary file names.
    pub fn matches(&self, name: &str) -> bool {
        self.matches_with_scratch(name, &mut MatchScratch::default())
    }

    /// Collapsed wildcard pattern characters, shared with highlight range extraction.
    pub(crate) fn pattern(&self) -> &[char] {
        &self.pattern
    }

    /// Match the entire name with caller-owned candidate storage.
    pub fn matches_with_scratch(&self, name: &str, scratch: &mut MatchScratch) -> bool {
        self.matches_prepared(name, name.is_ascii(), scratch)
    }

    pub(crate) fn matches_prepared(
        &self,
        name: &str,
        ascii_fold_only: bool,
        scratch: &mut MatchScratch,
    ) -> bool {
        // ASCII literals cannot occur inside a UTF-8 multibyte scalar. Without
        // '?' and with proven ASCII-only case folding, byte-wise stars have the
        // same truth on UTF-8. Other names (e.g. dotless i) keep scalar matching.
        if let Some(pattern) = self
            .ascii
            .as_ref()
            .filter(|_| (!self.has_question && ascii_fold_only) || name.is_ascii())
        {
            let name = name.as_bytes();
            let (mut p, mut n, mut retry) = (0, 0, 0);
            let mut star = None;
            while n < name.len() {
                if pattern.get(p) == Some(&b'*') {
                    star = Some(p);
                    p += 1;
                    retry = n;
                } else if pattern
                    .get(p)
                    .is_some_and(|c| *c == b'?' || c.eq_ignore_ascii_case(&name[n]))
                {
                    p += 1;
                    n += 1;
                } else if let Some(s) = star {
                    retry += 1;
                    n = retry;
                    p = s + 1;
                } else {
                    return false;
                }
            }
            while pattern.get(p) == Some(&b'*') {
                p += 1;
            }
            return p == pattern.len();
        }
        scratch.normalized.clear();
        for c in name.chars() {
            scratch.normalized.push(c);
        }
        let name = scratch.normalized.as_slice();
        let (mut p, mut n) = (0, 0);
        let mut star = None;
        let mut retry = 0;
        while n < name.len() {
            if self.pattern.get(p) == Some(&'*') {
                star = Some(p);
                p += 1;
                retry = n;
            } else if self
                .pattern
                .get(p)
                .is_some_and(|&c| c == '?' || scalar_eq_ignore_case(c, name[n]))
            {
                p += 1;
                n += 1;
            } else if let Some(last_star) = star {
                retry += 1;
                n = retry;
                p = last_star + 1;
            } else {
                return false;
            }
        }
        while self.pattern.get(p) == Some(&'*') {
            p += 1;
        }
        p == self.pattern.len()
    }
}
