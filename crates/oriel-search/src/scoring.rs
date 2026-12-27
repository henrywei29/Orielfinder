use crate::pinyin::Readings;
use crate::{
    compact,
    name::{eq_ignore_case, one_edit, scalar_eq_ignore_case},
    tokenize, MatchScratch, NameMatcher, SearchQuery, WildcardMatcher,
};
use std::{ops::Range, sync::Arc};
use unicode_normalization::UnicodeNormalization;

/// Best to worst; a name uses the worst of its terms' best sources.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum MatchClass {
    /// Entire compact name or stem.
    Exact,
    /// Source starts at the beginning.
    Prefix,
    /// Source starts at a word boundary.
    WordStart,
    /// Interior match; also the wildcard class.
    Substring,
    /// One edit against an entire word, for terms of at least four scalars.
    Tolerant,
}

pub(crate) const START: u32 = 1 << 31;
pub(crate) const END: u32 = 1 << 30;
pub(crate) const INITIAL: u32 = 1 << 29;
pub(crate) const POSITION: u32 = INITIAL - 1;

#[derive(Clone, Debug)]
pub(crate) struct Han {
    pub position: u32,
    pub consecutive: bool,
    pub character: char,
    pub readings: Readings,
}

#[derive(Clone, Debug)]
enum Compact {
    Ascii(Box<[u8]>),
    Unicode(Box<[char]>),
}

/// Worker-owned precomputation, also usable by palettes. Corpus insertion packs
/// these temporary allocations into shared arenas; it does not retain this object.
/// Pinyin is limited to original U+3400..4DBF / U+4E00..9FFF characters.
#[derive(Clone, Debug)]
pub struct PreparedName {
    text: Arc<str>,
    compact: Compact,
    pub(crate) marks: Box<[u32]>,
    pub(crate) han: Box<[Han]>,
    stem_len: usize,
    pub(crate) length: usize,
    bitmap: u128,
    word_lengths: u16,
    raw_fallback: bool,
    simple_order: bool,
}

fn mark(out: &mut Vec<u32>, position: usize, flags: u32) {
    if out
        .last()
        .is_some_and(|m| (m & POSITION) as usize == position)
    {
        *out.last_mut().unwrap() |= flags;
    } else {
        out.push(position as u32 | flags);
    }
}
fn bucket(c: char) -> u128 {
    1_u128 << ((u32::from(c).wrapping_mul(0x9e3779b1) >> 25) & 127)
}
fn length_bit(len: usize) -> u16 {
    1 << len.min(15)
}

impl PreparedName {
    /// Precompute on a walk worker or for a standalone palette string.
    pub fn new(text: &str) -> Self {
        let mut marks = Vec::new();
        let mut word_lengths = 0;
        let mut word_start = 0;
        let mut bitmap = 0;
        let compact = if text.is_ascii() {
            let mut out = Vec::with_capacity(text.len());
            let mut previous = 0_u8;
            for &c in text.as_bytes() {
                if c.is_ascii_alphanumeric() {
                    let start = !previous.is_ascii_alphanumeric();
                    let initial = start
                        || (previous.is_ascii_lowercase() && c.is_ascii_uppercase())
                        || (previous.is_ascii_alphabetic() && c.is_ascii_digit())
                        || (previous.is_ascii_digit() && c.is_ascii_alphabetic());
                    if start {
                        word_start = out.len();
                    }
                    if initial {
                        mark(
                            &mut marks,
                            out.len(),
                            INITIAL | if start { START } else { 0 },
                        );
                    }
                    let c = c.to_ascii_uppercase();
                    bitmap |= bucket(char::from(c));
                    out.push(c);
                } else if previous.is_ascii_alphanumeric() {
                    word_lengths |= length_bit(out.len() - word_start);
                    mark(&mut marks, out.len(), END);
                }
                previous = c;
            }
            if previous.is_ascii_alphanumeric() {
                word_lengths |= length_bit(out.len() - word_start);
                mark(&mut marks, out.len(), END);
            }
            Compact::Ascii(out.into_boxed_slice())
        } else {
            let mut out = Vec::new();
            let mut previous: Option<char> = None;
            let mut in_word = false;
            for c in text.nfkc() {
                let alnum = c.to_uppercase().any(char::is_alphanumeric);
                let start = alnum && !in_word;
                let initial = alnum
                    && previous.is_none_or(|p| {
                        !p.to_uppercase().any(char::is_alphanumeric)
                            || (p.is_lowercase() && c.is_uppercase())
                            || (p.is_alphabetic() && c.is_numeric())
                            || (p.is_numeric() && c.is_alphabetic())
                    });
                if start {
                    word_start = out.len();
                }
                if initial {
                    mark(
                        &mut marks,
                        out.len(),
                        INITIAL | if start { START } else { 0 },
                    );
                }
                if !alnum && in_word {
                    word_lengths |= length_bit(out.len() - word_start);
                    mark(&mut marks, out.len(), END);
                }
                for c in c.to_uppercase().filter(|c| c.is_alphanumeric()) {
                    bitmap |= bucket(c);
                    out.push(c);
                }
                in_word = alnum;
                previous = Some(c);
            }
            if in_word {
                word_lengths |= length_bit(out.len() - word_start);
                mark(&mut marks, out.len(), END);
            }
            Compact::Unicode(out.into_boxed_slice())
        };
        let mut han = Vec::new();
        let (mut chunk_start, mut position, mut previous_end) = (0, 0, None);
        if !text.is_ascii() {
            // Han are normalization boundaries; normalize intervening chunks only.
            // This excludes compatibility ideographs outside the approved ranges.
            for (byte, c) in text.char_indices() {
                if !matches!(c,'\u{3400}'..='\u{4dbf}'|'\u{4e00}'..='\u{9fff}') {
                    continue;
                }
                position += crate::compact(&text[chunk_start..byte]).chars().count();
                if let Some(readings) = Readings::get(c) {
                    han.push(Han {
                        position: position as u32,
                        consecutive: previous_end == Some(byte),
                        character: c,
                        readings,
                    });
                    previous_end = Some(byte + c.len_utf8());
                } else {
                    previous_end = None;
                }
                position += 1;
                chunk_start = byte + c.len_utf8();
            }
        }
        let scalars = match &compact {
            Compact::Ascii(b) => Scalars::Ascii(b),
            Compact::Unicode(c) => Scalars::Unicode(c),
        };
        let stem_len = text.rsplit_once('.').map_or(scalars.len(), |(stem, _)| {
            if stem.is_ascii() {
                stem.bytes().filter(u8::is_ascii_alphanumeric).count()
            } else {
                crate::compact(stem).chars().count()
            }
        });
        let raw_fallback = !text.is_ascii()
            && !text
                .chars()
                .flat_map(char::to_uppercase)
                .filter(|c| c.is_alphanumeric())
                .eq(scalars.iter());
        Self {
            text: Arc::from(text),
            compact,
            marks: marks.into_boxed_slice(),
            han: han.into_boxed_slice(),
            stem_len,
            length: text.chars().count(),
            bitmap,
            word_lengths,
            raw_fallback,
            simple_order: text
                .chars()
                .all(|c| c.is_ascii() || c.to_uppercase().eq(std::iter::once(c))),
        }
    }
    /// Original name including extension.
    pub fn as_str(&self) -> &str {
        &self.text
    }
    pub(crate) fn view(&self) -> NameView<'_> {
        NameView {
            text: NameText {
                shared: &self.text,
                start: 0,
                len: self.text.len(),
            },
            scalars: match &self.compact {
                Compact::Ascii(b) => Scalars::Ascii(b),
                Compact::Unicode(c) => Scalars::Unicode(c),
            },
            marks: Marks::Plain(&self.marks),
            han: Hans::Plain(&self.han),
            stem: self.stem_len,
            length: self.length,
            bitmap: self.bitmap,
            word_lengths: self.word_lengths,
            raw_fallback: self.raw_fallback,
            simple_order: self.simple_order,
        }
    }
    pub(crate) fn heap_bytes(&self) -> usize {
        self.text.len()
            + 2 * std::mem::size_of::<usize>()
            + match &self.compact {
                Compact::Ascii(b) => b.len(),
                Compact::Unicode(c) => std::mem::size_of_val(&**c),
            }
            + std::mem::size_of_val(&*self.marks)
            + std::mem::size_of_val(&*self.han)
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Scalars<'a> {
    Ascii(&'a [u8]),
    Unicode(&'a [char]),
    Encoded(&'a [u8]),
}
impl<'a> Scalars<'a> {
    pub fn len(self) -> usize {
        match self {
            Self::Ascii(b) => b.len(),
            Self::Unicode(c) => c.len(),
            Self::Encoded(b) => b.len() / 4,
        }
    }
    fn get(self, i: usize) -> char {
        char::from_u32(self.code(i)).unwrap()
    }
    fn code(self, i: usize) -> u32 {
        match self {
            Self::Ascii(b) => u32::from(b[i]),
            Self::Unicode(c) => u32::from(c[i]),
            Self::Encoded(b) => u32::from_le_bytes(b[4 * i..4 * i + 4].try_into().unwrap()),
        }
    }
    pub fn iter(self) -> ScalarIter<'a> {
        ScalarIter {
            data: self,
            position: 0,
        }
    }
    fn slice(self, r: Range<usize>) -> Self {
        match self {
            Self::Ascii(b) => Self::Ascii(&b[r]),
            Self::Unicode(c) => Self::Unicode(&c[r]),
            Self::Encoded(b) => Self::Encoded(&b[4 * r.start..4 * r.end]),
        }
    }
}
#[derive(Clone)]
pub(crate) struct ScalarIter<'a> {
    data: Scalars<'a>,
    position: usize,
}
impl Iterator for ScalarIter<'_> {
    type Item = char;
    fn next(&mut self) -> Option<char> {
        if self.position == self.data.len() {
            None
        } else {
            let c = self.data.get(self.position);
            self.position += 1;
            Some(c)
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Marks<'a> {
    Plain(&'a [u32]),
    Packed(&'a [u8]),
}
impl<'a> Marks<'a> {
    fn iter(self) -> MarkIter<'a> {
        MarkIter {
            data: self,
            position: 0,
        }
    }
}
#[derive(Clone)]
struct MarkIter<'a> {
    data: Marks<'a>,
    position: usize,
}
impl Iterator for MarkIter<'_> {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        let m = match self.data {
            Marks::Plain(v) => *v.get(self.position)?,
            Marks::Packed(v) => {
                let b = v.get(2 * self.position..2 * self.position + 2)?;
                let v = u32::from(u16::from_le_bytes([b[0], b[1]]));
                (v & 8191) | ((v & 0xe000) << 16)
            }
        };
        self.position += 1;
        Some(m)
    }
}
struct Words<'a> {
    marks: MarkIter<'a>,
    start: Option<usize>,
}
impl Iterator for Words<'_> {
    type Item = Range<usize>;
    fn next(&mut self) -> Option<Self::Item> {
        for m in self.marks.by_ref() {
            let p = (m & POSITION) as usize;
            let end = if m & END != 0 {
                self.start.take().map(|s| s..p)
            } else {
                None
            };
            if m & START != 0 {
                self.start = Some(p);
            }
            if end.is_some() {
                return end;
            }
        }
        None
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Hans<'a> {
    Plain(&'a [Han]),
    Packed(&'a [u8], &'a [Readings]),
}
impl Hans<'_> {
    /// Number of indexed Han characters with pinyin readings.
    pub(crate) fn len(self) -> usize {
        match self {
            Self::Plain(v) => v.len(),
            Self::Packed(v, _) => v.len() / 4,
        }
    }

    fn get(self, i: usize) -> (usize, bool, Readings) {
        match self {
            Self::Plain(v) => (v[i].position as usize, v[i].consecutive, v[i].readings),
            Self::Packed(v, readings) => {
                let p = u16::from_le_bytes([v[4 * i], v[4 * i + 1]]);
                let r = u16::from_le_bytes([v[4 * i + 2], v[4 * i + 3]]);
                ((p & 8191) as usize, p & 0x8000 != 0, readings[r as usize])
            }
        }
    }
}

/// The text of a name. It is only read on demand: most names are ruled out by what is known
/// about them, and the text is somewhere else in memory.
#[derive(Clone, Copy)]
pub(crate) struct NameText<'a> {
    pub shared: &'a str,
    pub start: usize,
    pub len: usize,
}

#[derive(Clone, Copy)]
pub(crate) struct NameView<'a> {
    pub text: NameText<'a>,
    pub scalars: Scalars<'a>,
    pub marks: Marks<'a>,
    pub han: Hans<'a>,
    pub stem: usize,
    pub length: usize,
    pub bitmap: u128,
    pub word_lengths: u16,
    pub raw_fallback: bool,
    pub simple_order: bool,
}
impl<'a> NameView<'a> {
    pub fn text(self) -> &'a str {
        let NameText { shared, start, len } = self.text;
        &shared[start..start + len]
    }

    fn class(self, p: usize) -> MatchClass {
        if p == 0 {
            MatchClass::Prefix
        } else if self
            .marks
            .iter()
            .any(|m| m & INITIAL != 0 && (m & POSITION) as usize == p)
        {
            MatchClass::WordStart
        } else {
            MatchClass::Substring
        }
    }
    fn words(self) -> Words<'a> {
        Words {
            marks: self.marks.iter(),
            start: None,
        }
    }

    /// Compact scalar positions and characters of word/CamelCase initials.
    pub(crate) fn initials(self) -> impl Iterator<Item = (usize, char)> + Clone + 'a {
        self.marks
            .iter()
            .filter(|m| m & INITIAL != 0)
            .map(move |m| {
                let p = (m & POSITION) as usize;
                (p, self.scalars.get(p))
            })
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Term {
    pub(crate) text: String,
    pub(crate) scalars: Vec<char>,
    bits: u128,
    ascii: bool,
    pub(crate) pinyin: bool,
}
impl Term {
    fn new(text: &str) -> Self {
        let scalars: Vec<_> = text.chars().collect();
        Self {
            text: text.into(),
            bits: scalars.iter().fold(0, |b, &c| b | bucket(c)),
            ascii: text.is_ascii(),
            pinyin: !text.is_empty() && text.bytes().all(|b| b.is_ascii_alphabetic()),
            scalars,
        }
    }
}

/// Prepared string scoring independent of a corpus; wildcards use Substring class.
#[derive(Clone, Debug)]
pub struct NameScorer {
    wildcard: Option<WildcardMatcher>,
    raw: String,
    compact: Term,
    terms: Vec<Term>,
    keep_prefix: bool,
}
#[derive(Default)]
pub(crate) struct ScoreScratch {
    legacy: MatchScratch,
    current: Vec<usize>,
    next: Vec<usize>,
}
impl NameScorer {
    /// Plain name query; filter-looking tokens remain names.
    pub fn new(text: &str) -> Self {
        let tokens = tokenize(text);
        let joined = tokens.join(" ");
        let wildcard = joined
            .contains(['*', '?'])
            .then(|| WildcardMatcher::new(&joined));
        let legacy =
            (!joined.is_empty() && wildcard.is_none()).then(|| NameMatcher::new(&joined, &tokens));
        Self::prepare(joined, legacy, wildcard)
    }
    /// One folder of a path. Its words belong together, as in `"My Projects\"`.
    pub(crate) fn for_folder(name: &str) -> Self {
        // `D:` is that drive, not every folder with a D in its name.
        let is_exact = name.ends_with(':') || name.contains(['*', '?']);
        let wildcard = is_exact.then(|| WildcardMatcher::new(name));
        let words = (!is_exact).then(|| NameMatcher::new(name, &[name]));
        Self::prepare(name.to_owned(), words, wildcard)
    }
    /// Build a name scorer from the name/wildcard portion of a parsed query.
    pub(crate) fn from_query(q: &SearchQuery) -> Self {
        Self::prepare(
            q.name_filter().unwrap_or_default().into(),
            q.name_matcher().cloned(),
            q.wildcard_matcher().cloned(),
        )
    }

    /// Normalized space-joined name tokens before compact stripping.
    pub(crate) fn raw(&self) -> &str {
        &self.raw
    }

    /// Prepared compact terms used for per-term scoring and highlighting.
    pub(crate) fn terms(&self) -> &[Term] {
        &self.terms
    }

    fn prepare(
        raw: String,
        legacy: Option<NameMatcher>,
        wildcard: Option<WildcardMatcher>,
    ) -> Self {
        let tokens = tokenize(&raw);
        let terms: Vec<_> = legacy.as_ref().map_or_else(Vec::new, |m| {
            m.terms()
                .iter()
                .map(|s| {
                    let mut t = Term::new(s);
                    t.pinyin &= tokens.iter().any(|v| {
                        v.eq_ignore_ascii_case(s) && v.bytes().all(|b| b.is_ascii_alphabetic())
                    });
                    t
                })
                .collect()
        });
        let compact = Term::new(legacy.as_ref().map_or("", NameMatcher::compact_query));
        let keep_prefix = raw.is_ascii()
            && tokens.last().is_some_and(|t| {
                !t.is_empty()
                    && t.bytes().all(|b| b.is_ascii_alphanumeric())
                    && terms
                        .last()
                        .is_some_and(|last| t.eq_ignore_ascii_case(&last.text))
            });
        Self {
            raw,
            wildcard,
            compact,
            terms,
            keep_prefix,
        }
    }
    /// Best class, retaining the M7.2 predicate plus pinyin and acronym sources.
    pub fn score(&self, name: &PreparedName) -> Option<MatchClass> {
        self.evaluate(name.view(), &mut ScoreScratch::default(), false)
            .1
    }
    /// Monotonic candidate envelope for ASCII appends to the last unchanged term.
    /// A future substring/raw hit contains the current prefix. Pinyin and contiguous
    /// initials are prefix-closed because a final reading may be partial. If T+x
    /// is one edit from W, restricting that edit alignment to T leaves at most one
    /// edit against a prefix of W (a split transposition leaves one substitution).
    /// Thus all fixed terms must match and the last term must match normally OR be
    /// one edit from a word prefix, even while shorter than the tolerant threshold.
    /// Unicode normalization edits / changed grouping fall back via can_refine.
    pub(crate) fn evaluate(
        &self,
        name: NameView<'_>,
        scratch: &mut ScoreScratch,
        retain: bool,
    ) -> (bool, Option<MatchClass>) {
        let keep = retain && self.keep_prefix;
        if let Some(w) = &self.wildcard {
            return (
                true,
                w.matches_prepared(name.text(), name.simple_order, &mut scratch.legacy)
                    .then_some(MatchClass::Substring),
            );
        }
        if self.raw.is_empty() {
            return (true, Some(MatchClass::Exact));
        }
        if !self.compact.scalars.is_empty()
            && (equals(name.scalars, &self.compact)
                || equals(name.scalars.slice(0..name.stem), &self.compact))
        {
            return (true, Some(MatchClass::Exact));
        }
        let mut worst = MatchClass::Prefix;
        let mut matched = !self.terms.is_empty();
        let mut candidate = true;
        let raw_possible =
            name.raw_fallback || !self.raw.is_ascii() || self.compact.scalars.is_empty();
        for (i, term) in self.terms.iter().enumerate() {
            let last = i + 1 == self.terms.len();
            let prefix = keep && last;
            let class = term_score(term, name, scratch);
            if let Some(class) = class {
                worst = worst.max(class);
            } else {
                matched = false;
                if !prefix || !prefix_edit(term, name) {
                    candidate = false;
                }
                if !candidate && !raw_possible {
                    return (false, None);
                }
            }
        }
        if matched {
            return (true, Some(worst));
        }
        if raw_possible {
            let text = name.text();
            let byte = if self.raw.is_ascii() && text.is_ascii() {
                text.as_bytes()
                    .windows(self.raw.len())
                    .position(|w| w.eq_ignore_ascii_case(self.raw.as_bytes()))
            } else {
                text.char_indices().find_map(|(start, _)| {
                    let mut c = text[start..].chars();
                    self.raw
                        .chars()
                        .all(|q| c.next().is_some_and(|c| scalar_eq_ignore_case(c, q)))
                        .then_some(start)
                })
            };
            if let Some(byte) = byte {
                return (
                    true,
                    Some(name.class(compact(&text[..byte]).chars().count())),
                );
            }
        }
        (if keep { candidate } else { true }, None)
    }
}

fn equals(data: Scalars<'_>, term: &Term) -> bool {
    if data.len() != term.scalars.len() {
        return false;
    }
    match data {
        Scalars::Ascii(b) if term.ascii => b == term.text.as_bytes(),
        _ => data.iter().eq(term.scalars.iter().copied()),
    }
}

/// First compact-scalar offset where `term` appears verbatim in `data`.
pub(crate) fn find(data: Scalars<'_>, term: &Term) -> Option<usize> {
    if term.scalars.is_empty() {
        return Some(0);
    }
    match data {
        Scalars::Ascii(b) if term.ascii => find_bytes(b, term.text.as_bytes()),
        _ => {
            let n = term.scalars.len();
            if n > data.len() {
                return None;
            }
            (0..=data.len() - n)
                .find(|&p| (0..n).all(|i| data.code(p + i) == u32::from(term.scalars[i])))
        }
    }
}

fn find_bytes(data: &[u8], term: &[u8]) -> Option<usize> {
    let (&first, tail) = term.split_first()?;
    if term.len() > data.len() {
        return None;
    }
    let mut offset = 0;
    let mut rest = &data[..data.len() - tail.len()];
    while let Some(p) = rest.iter().position(|&c| c == first) {
        let at = offset + p;
        if data[at + 1..].starts_with(tail) {
            return Some(at);
        }
        offset = at + 1;
        rest = &data[offset..data.len() - tail.len()];
    }
    None
}
fn edit_bytes(a: &[u8], b: &[u8]) -> bool {
    if a.len().abs_diff(b.len()) > 1 {
        return false;
    }
    let p = a
        .iter()
        .zip(b)
        .position(|(a, b)| a != b)
        .unwrap_or(a.len().min(b.len()));
    if p == a.len().min(b.len()) {
        return true;
    }
    if a.len() == b.len() {
        a[p + 1..] == b[p + 1..]
            || (p + 1 < a.len() && a[p] == b[p + 1] && a[p + 1] == b[p] && a[p + 2..] == b[p + 2..])
    } else if a.len() > b.len() {
        a[p + 1..] == b[p..]
    } else {
        a[p..] == b[p + 1..]
    }
}
fn edit(term: &Term, word: Scalars<'_>) -> bool {
    match word {
        Scalars::Ascii(b) if term.ascii => edit_bytes(term.text.as_bytes(), b),
        _ => one_edit(
            term.scalars.iter().copied().map(u32::from),
            (0..word.len()).map(|i| word.code(i)),
        ),
    }
}
fn prefix_edit(term: &Term, name: NameView<'_>) -> bool {
    let missing = term.bits & !name.bitmap;
    if missing & missing.wrapping_sub(1) != 0 {
        return false;
    }
    let len = term.scalars.len();
    let minimum = len.saturating_sub(1);
    if name.word_lengths & (!0_u16 << minimum.min(15)) == 0 {
        return false;
    }
    name.words().any(|word| {
        (minimum..=len + 1)
            .any(|n| n <= word.len() && edit(term, name.scalars.slice(word.start..word.start + n)))
    })
}

#[inline]
fn can_try_tolerant(term: &Term, name: NameView<'_>, missing: u128) -> bool {
    let at_most_one_missing = missing & missing.wrapping_sub(1) == 0;
    let len = term.scalars.len();
    at_most_one_missing
        && len >= 4
        && (len.saturating_sub(1)..=len + 1).any(|n| name.word_lengths & length_bit(n) != 0)
}

/// First compact-scalar offset where consecutive word/CamelCase initials match `term`.
pub(crate) fn initials_start(term: &Term, name: NameView<'_>) -> Option<usize> {
    let len = term.scalars.len();
    if len == 0 || (term.bits & !name.bitmap) != 0 {
        return None;
    }
    let mut initials = name.initials();
    while let Some((position, c)) = initials.next() {
        if c == term.scalars[0]
            && initials
                .clone()
                .map(|(_, ch)| ch)
                .take(len - 1)
                .eq(term.scalars[1..].iter().copied())
        {
            return Some(position);
        }
    }
    None
}

/// Compact-scalar span of the first word within one edit of `term`, if eligible.
pub(crate) fn tolerant_word_match(term: &Term, name: NameView<'_>) -> Option<Range<usize>> {
    let missing = term.bits & !name.bitmap;
    if !can_try_tolerant(term, name, missing) {
        return None;
    }
    let len = term.scalars.len();
    name.words()
        .find(|r| len.abs_diff(r.len()) <= 1 && edit(term, name.scalars.slice(r.clone())))
}

fn term_score(term: &Term, name: NameView<'_>, scratch: &mut ScoreScratch) -> Option<MatchClass> {
    let missing = term.bits & !name.bitmap;
    let phonetic = term.pinyin && name.han.len() != 0;
    if missing != 0 && !phonetic && !can_try_tolerant(term, name, missing) {
        return None;
    }
    let mut best = if missing == 0 {
        find(name.scalars, term).map(|p| name.class(p))
    } else {
        None
    };
    if best == Some(MatchClass::Prefix) {
        return best;
    }
    if let Some(position) = initials_start(term, name) {
        let class = name.class(position);
        best = Some(best.map_or(class, |b| b.min(class)));
    }
    if phonetic {
        if let Some((class, _)) = pinyin_match(term, name, scratch) {
            best = Some(best.map_or(class, |b| b.min(class)));
        }
    }
    if best.is_some() {
        return best;
    }
    tolerant_word_match(term, name).map(|_| MatchClass::Tolerant)
}

/// Best match class and compact-scalar span matched across consecutive Han readings.
pub(crate) fn pinyin_match(
    term: &Term,
    name: NameView<'_>,
    scratch: &mut ScoreScratch,
) -> Option<(MatchClass, Range<usize>)> {
    let bytes = term.text.as_bytes();
    let n = bytes.len();
    scratch.current.clear();
    scratch.current.resize(n + 1, usize::MAX);
    scratch.next.clear();
    scratch.next.resize(n + 1, usize::MAX);
    let mut best: Option<(MatchClass, Range<usize>)> = None;
    for i in 0..name.han.len() {
        let (position, consecutive, readings) = name.han.get(i);
        if !consecutive {
            scratch.current.fill(usize::MAX);
        }
        scratch.current[0] = position;
        scratch.next.fill(usize::MAX);
        for reading in readings.iter() {
            let mut syllable = [0_u8; 8];
            let mut len = 0;
            for c in reading.chars() {
                syllable[len] = if c == 'ü' {
                    b'V'
                } else {
                    c.to_ascii_uppercase() as u8
                };
                len += 1;
            }
            for offset in 0..n {
                let start = scratch.current[offset];
                if start == usize::MAX {
                    continue;
                }
                let remaining = &bytes[offset..];
                let common = remaining
                    .iter()
                    .zip(&syllable[..len])
                    .take_while(|(q, s)| q == s || (**s == b'V' && **q == b'U'))
                    .count();
                if common == remaining.len() {
                    let class = name.class(start);
                    let span = start..position + 1;
                    if best
                        .as_ref()
                        .is_none_or(|(best_class, _)| class < *best_class)
                    {
                        best = Some((class, span));
                    }
                    if class == MatchClass::Prefix {
                        return best;
                    }
                }
                if common >= len {
                    scratch.next[offset + len] = scratch.next[offset + len].min(start);
                }
                if common >= 1 {
                    scratch.next[offset + 1] = scratch.next[offset + 1].min(start);
                }
                if len >= 2
                    && syllable[1] == b'H'
                    && matches!(syllable[0], b'Z' | b'C' | b'S')
                    && common >= 2
                {
                    scratch.next[offset + 2] = scratch.next[offset + 2].min(start);
                }
            }
        }
        std::mem::swap(&mut scratch.current, &mut scratch.next);
    }
    best
}

pub(crate) fn can_refine(a: &SearchQuery, b: &SearchQuery) -> bool {
    if a.filters != b.filters || a.wildcard_matcher().is_some() || b.wildcard_matcher().is_some() {
        return false;
    }
    let (Some(old), Some(new), Some(am), Some(bm)) = (
        a.name_filter(),
        b.name_filter(),
        a.name_matcher(),
        b.name_matcher(),
    ) else {
        return false;
    };
    let count = am.terms().len();
    if count == 0
        || count != bm.terms().len()
        || am.terms()[..count - 1] != bm.terms()[..count - 1]
        || !bm.terms()[count - 1].starts_with(&am.terms()[count - 1])
    {
        return false;
    }
    if !old.is_ascii() || !new.is_ascii() || new.len() <= old.len() {
        return false;
    }
    let ot = tokenize(old);
    let nt = tokenize(new);
    if ot.len() != nt.len() || ot.is_empty() {
        return false;
    }
    let last = ot.len() - 1;
    ot[..last] == nt[..last]
        && nt[last].starts_with(ot[last])
        && ot[last].bytes().all(|b| b.is_ascii_alphanumeric())
        && nt[last].bytes().all(|b| b.is_ascii_alphanumeric())
        && new.starts_with(old)
        && !eq_ignore_case(old, new)
}
