use crate::{name::scalar_eq_ignore_case, MatchScratch};

/// Prepared case-insensitive full-name glob: `*` consumes zero or more scalars,
/// `?` exactly one scalar; all other characters are literal. No NFKC or tolerance.
/// One iterative last-star engine handles every pattern in O(name * pattern) worst
/// case, O(name + pattern) storage, with no recursion, regex or exponential search.
#[derive(Clone, Debug)]
pub struct WildcardMatcher {
    pattern: Vec<char>,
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
        Self { pattern: prepared }
    }

    /// Match the entire name, using inline storage for ordinary file names.
    pub fn matches(&self, name: &str) -> bool {
        self.matches_with_scratch(name, &mut MatchScratch::default())
    }

    /// Match the entire name with caller-owned candidate storage.
    pub fn matches_with_scratch(&self, name: &str, scratch: &mut MatchScratch) -> bool {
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
