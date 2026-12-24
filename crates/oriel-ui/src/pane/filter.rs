//! Filter bar matching (03 §3.4): empty = everything; `*` / `?` = case-insensitive
//! wildcard over the whole name; otherwise a case-insensitive substring.
//! Linear-time matching (no regex, so no pathological patterns).

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Matcher {
    text: String,
    pattern: Vec<char>,
    wildcard: bool,
}

fn fold(c: char) -> char {
    let mut upper = c.to_uppercase();
    match (upper.next(), upper.next()) {
        (Some(u), None) => u,
        _ => c,
    }
}
fn chars(name: &[u16]) -> Vec<char> {
    char::decode_utf16(name.iter().copied())
        .map(|c| fold(c.unwrap_or(char::REPLACEMENT_CHARACTER)))
        .collect()
}

impl Matcher {
    /// None for an empty filter (everything matches).
    pub fn new(text: &str) -> Option<Self> {
        if text.is_empty() {
            return None;
        }
        Some(Self {
            text: text.to_string(),
            pattern: text.chars().map(fold).collect(),
            wildcard: text.contains(['*', '?']),
        })
    }
    pub fn text(&self) -> &str {
        &self.text
    }
    pub fn matches(&self, name: &[u16]) -> bool {
        if name.is_empty() {
            return false;
        }
        let name = chars(name);
        if self.wildcard {
            glob(&self.pattern, &name)
        } else {
            name.windows(self.pattern.len()).any(|w| w == self.pattern)
        }
    }
}

/// Whole-name wildcard match: `*` = any run, `?` = exactly one character.
/// Greedy with a single backtrack point per star: O(name × pattern) worst case.
fn glob(pattern: &[char], name: &[char]) -> bool {
    let (mut p, mut n) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while n < name.len() {
        match pattern.get(p) {
            Some('*') => {
                star = Some((p, n));
                p += 1;
            }
            Some(&c) if c == '?' || c == name[n] => {
                p += 1;
                n += 1;
            }
            _ => match star {
                Some((sp, sn)) => {
                    p = sp + 1;
                    n = sn + 1;
                    star = Some((sp, sn + 1));
                }
                None => return false,
            },
        }
    }
    pattern[p..].iter().all(|&c| c == '*')
}

#[cfg(test)]
mod tests {
    use super::*;
    fn m(filter: &str, name: &str) -> bool {
        let name: Vec<u16> = name.encode_utf16().collect();
        Matcher::new(filter).is_none_or(|f| f.matches(&name))
    }
    #[test]
    fn substring_is_case_insensitive_and_unicode_aware() {
        assert!(m("", "anything"));
        assert!(m("REP", "my report.txt"));
        assert!(!m("repx", "my report.txt"));
        assert!(m("报告", "年度报告.docx"));
        assert!(m("ÄR", "kärlek.txt"));
        assert!(!m("a", ""));
    }
    #[test]
    fn wildcards_match_the_whole_name() {
        assert!(m("*.TXT", "notes.txt"));
        assert!(!m("*.txt", "notes.txt.bak"));
        assert!(m("rep*", "Report 2026.pdf"));
        assert!(!m("rep*", "my report"));
        assert!(m("test?.doc", "test1.doc"));
        assert!(!m("test?.doc", "test12.doc"));
        assert!(m("*a*b*c*", "xxaxxbxxcxx"));
        assert!(!m("*a*b*c*", "xxaxxcxxbxx"));
        assert!(m("年*报告?", "年度报告A"));
        assert!(m("*", "x"));
        assert!(m("?", "中"), "one character, not one UTF-16 unit");
        assert!(m("?", "😀"));
        // Pathological pattern stays fast.
        let long = "a".repeat(5000);
        assert!(!m("*a*a*a*a*a*a*b", &long));
    }
}
