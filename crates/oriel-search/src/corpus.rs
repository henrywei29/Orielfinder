use crate::pinyin::Readings;
use crate::{
    scoring::{Hans, Marks, NameText, NameView, Scalars, POSITION},
    LocalDateTime, PreparedName,
};
use std::{
    collections::HashMap,
    hash::BuildHasher,
    sync::atomic::{AtomicU64, Ordering},
};

/// Stable distinct-name identifier.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NameId(pub u32);
/// Stable append-order entry identifier.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EntryId(pub u32);
/// Walker-provided directory/hidden flags; unknown bits are preserved.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EntryFlags(pub u8);
impl EntryFlags {
    /// Directory, eligible as a parent.
    pub const DIRECTORY: Self = Self(1);
    /// Hidden; visibility remains the walker's policy.
    pub const HIDDEN: Self = Self(2);
    /// The entry only completes the paths of those below it and is never a result.
    pub const PATH_ONLY: Self = Self(4);
    /// Whether the directory bit is present.
    pub fn is_dir(self) -> bool {
        self.0 & 1 != 0
    }
    /// Whether the path-only bit is present.
    pub fn is_path_only(self) -> bool {
        self.0 & 4 != 0
    }
}
/// Decoded entry facts, returned by value from the corpus's 24-byte internal row.
/// Local modified times retain nanosecond precision.
#[derive(Clone, Copy, Debug)]
pub struct Entry {
    /// Parent directory or implicit root.
    pub parent: Option<EntryId>,
    /// Interned name.
    pub name: NameId,
    /// Walker attributes.
    pub flags: EntryFlags,
    /// File length.
    pub size: u64,
    /// Caller-converted local modified time.
    pub modified: Option<LocalDateTime>,
}
/// Plain or worker-prepared batch name.
pub enum NameInput<'a> {
    /// Prepare only if not yet interned.
    Plain(&'a str),
    /// Move worker precomputation.
    Prepared(PreparedName),
    /// Share worker precomputation across batch rows.
    Shared(&'a PreparedName),
}
impl<'a> From<&'a str> for NameInput<'a> {
    fn from(s: &'a str) -> Self {
        Self::Plain(s)
    }
}
impl From<PreparedName> for NameInput<'_> {
    fn from(n: PreparedName) -> Self {
        Self::Prepared(n)
    }
}
impl<'a> From<&'a PreparedName> for NameInput<'a> {
    fn from(n: &'a PreparedName) -> Self {
        Self::Shared(n)
    }
}
/// Workers prepare names; one owner appends in parent-before-child order.
pub struct AppendEntry<'a> {
    /// Plain or prepared name.
    pub name: NameInput<'a>,
    /// Earlier directory, including one earlier in this batch.
    pub parent: Option<EntryId>,
    /// Attributes.
    pub flags: EntryFlags,
    /// File length.
    pub size: u64,
    /// Local modified time.
    pub modified: Option<LocalDateTime>,
}
impl<'a> AppendEntry<'a> {
    /// File with zero size and unknown time.
    pub fn new(name: impl Into<NameInput<'a>>, parent: Option<EntryId>) -> Self {
        Self {
            name: name.into(),
            parent,
            flags: EntryFlags::default(),
            size: 0,
            modified: None,
        }
    }
}
/// Earlier valid rows remain appended after an error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppendError {
    /// Parent must be an earlier directory.
    InvalidParent,
    /// Identifier or arena address capacity exhausted.
    Capacity,
}
impl std::fmt::Display for AppendError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::InvalidParent => "parent must be an earlier directory",
            Self::Capacity => "corpus address capacity exceeded",
        })
    }
}
impl std::error::Error for AppendError {}

const ASCII: u16 = 1;
const DIRECTORY_NAME: u16 = 2;
const RAW_FALLBACK: u16 = 4;
const LONG: u16 = 8;
const SIMPLE_ORDER: u16 = 16;
const NONE: u32 = u32::MAX;
const MAX_DEPTH: u32 = 0x00ff_ffff;

pub(crate) struct PackedEntry {
    pub size: u64,
    parent: u32,
    pub name: NameId,
    pub modified: u32,
    depth_flags: u32,
}
impl PackedEntry {
    pub fn parent(&self) -> Option<EntryId> {
        (self.parent != NONE).then_some(EntryId(self.parent))
    }
    pub fn flags(&self) -> EntryFlags {
        EntryFlags(self.depth_flags as u8)
    }
}
struct NameHeader {
    offset: u32,
    text_offset: u32,
    text: u16,
    compact: u16,
    marks: u16,
    han: u16,
    stem: u16,
    length: u16,
    flags: u16,
    word_lengths: u16,
    bitmap: [u64; 2],
}

// 12.5% geometric growth bounds arena slack without a reallocation per name/batch.
fn grow<T>(v: &mut Vec<T>, additional: usize) {
    let required = v.len() + additional;
    if required > v.capacity() {
        let target = required.max(v.capacity() + v.capacity() / 8 + 32);
        v.reserve_exact(target - v.len());
    }
}
fn map_bytes<K, V>(map: &HashMap<K, V>) -> usize {
    if map.capacity() == 0 {
        0
    } else {
        (map.capacity() * 8 / 7).next_power_of_two() * (std::mem::size_of::<(K, V)>() + 1)
    }
}

/// Append-only arena-backed corpus. Normal names have a fixed 40-byte header;
/// original UTF-8, ASCII compact bytes / non-ASCII u32 scalars, u16 boundary marks
/// and u16 Han reading indices share a binary arena beside the UTF-8 text arena.
/// Interning stores only hashes
/// and NameIds; collisions are checked against the original text, never accepted
/// as identity. Oversize names retain the full worker form without truncation.
/// `entry` decodes by value and `name_text` borrows the original spelling without
/// allocating. Iteration decodes rows on the fly; reads never mutate the corpus.
/// Workers prepare names; one owner appends, then shares immutable borrows.
pub struct Corpus {
    /// The folders that hold all entries, from the drive down.
    pub(crate) ancestors: Vec<PreparedName>,
    pub(crate) identity: u64,
    pub(crate) entries: Vec<PackedEntry>,
    names: Vec<NameHeader>,
    arena: Vec<u8>,
    text: String,
    by_hash: HashMap<u64, NameId>,
    collisions: Vec<(u64, NameId)>,
    long: HashMap<NameId, PreparedName>,
    readings: Vec<Readings>,
    reading_ids: HashMap<char, u16>,
    dates: Vec<LocalDateTime>,
    date_ids: HashMap<LocalDateTime, u32>,
    deep: HashMap<EntryId, u32>,
    pub(crate) folder_names: Vec<NameId>,
}
impl Default for Corpus {
    fn default() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self {
            identity: NEXT.fetch_add(1, Ordering::Relaxed),
            ancestors: Vec::new(),
            entries: Vec::new(),
            names: Vec::new(),
            arena: Vec::new(),
            text: String::new(),
            by_hash: HashMap::new(),
            collisions: Vec::new(),
            long: HashMap::new(),
            readings: Vec::new(),
            reading_ids: HashMap::new(),
            dates: Vec::new(),
            date_ids: HashMap::new(),
            deep: HashMap::new(),
            folder_names: Vec::new(),
        }
    }
}
impl Corpus {
    /// `names` are the folders from the drive down to the one that holds all entries. Only a
    /// path that begins with a drive looks at them, and they are never results.
    pub fn with_ancestors<'a>(names: impl IntoIterator<Item = &'a str>) -> Self {
        Self {
            ancestors: names.into_iter().map(PreparedName::new).collect(),
            ..Self::default()
        }
    }

    /// Append valid rows; each parent must already exist and be a directory.
    pub fn append_batch<'a>(
        &mut self,
        batch: impl IntoIterator<Item = AppendEntry<'a>>,
    ) -> Result<Vec<EntryId>, AppendError> {
        let iter = batch.into_iter();
        let hint = iter.size_hint().0;
        grow(&mut self.entries, hint);
        let mut ids = Vec::with_capacity(hint);
        for row in iter {
            let id = EntryId(
                u32::try_from(self.entries.len())
                    .ok()
                    .filter(|&v| v != NONE)
                    .ok_or(AppendError::Capacity)?,
            );
            let depth = if let Some(parent) = row.parent {
                if !self
                    .entries
                    .get(parent.0 as usize)
                    .is_some_and(|p| p.flags().is_dir())
                {
                    return Err(AppendError::InvalidParent);
                }
                self.depth(parent) + 1
            } else {
                0
            };
            let text = match &row.name {
                NameInput::Plain(s) => s,
                NameInput::Prepared(n) => n.as_str(),
                NameInput::Shared(n) => n.as_str(),
            };
            let hash = self.by_hash.hasher().hash_one(text);
            let existing = self
                .by_hash
                .get(&hash)
                .copied()
                .filter(|&id| self.name_text(id) == Some(text))
                .or_else(|| {
                    self.collisions
                        .iter()
                        .find(|(h, id)| *h == hash && self.name_text(*id) == Some(text))
                        .map(|(_, id)| *id)
                });
            let name = if let Some(id) = existing {
                id
            } else {
                let prepared;
                let n = match &row.name {
                    NameInput::Plain(s) => {
                        prepared = PreparedName::new(s);
                        &prepared
                    }
                    NameInput::Prepared(n) => n,
                    NameInput::Shared(n) => n,
                };
                let name = self.pack(n)?;
                if let std::collections::hash_map::Entry::Vacant(entry) = self.by_hash.entry(hash) {
                    entry.insert(name);
                } else {
                    self.collisions.push((hash, name));
                }
                name
            };
            if row.flags.is_dir() && self.names[name.0 as usize].flags & DIRECTORY_NAME == 0 {
                self.names[name.0 as usize].flags |= DIRECTORY_NAME;
                self.folder_names.push(name);
            }
            let modified = if let Some(time) = row.modified {
                if let Some(&index) = self.date_ids.get(&time) {
                    index
                } else {
                    let index =
                        u32::try_from(self.dates.len()).map_err(|_| AppendError::Capacity)?;
                    self.dates.push(time);
                    self.date_ids.insert(time, index);
                    index
                }
            } else {
                NONE
            };
            if depth >= MAX_DEPTH {
                self.deep.insert(id, depth);
            }
            grow(&mut self.entries, 1);
            self.entries.push(PackedEntry {
                parent: row.parent.map_or(NONE, |id| id.0),
                name,
                size: row.size,
                modified,
                depth_flags: (depth.min(MAX_DEPTH) << 8) | u32::from(row.flags.0),
            });
            ids.push(id);
        }
        Ok(ids)
    }
    fn pack(&mut self, n: &PreparedName) -> Result<NameId, AppendError> {
        let id = NameId(u32::try_from(self.names.len()).map_err(|_| AppendError::Capacity)?);
        let v = n.view();
        let text = v.text();
        let long = v.scalars.len() > 8191
            || text.len() > u16::MAX as usize
            || v.length > u16::MAX as usize;
        let ascii = matches!(v.scalars, Scalars::Ascii(_));
        let bytes = if long {
            0
        } else {
            v.scalars.len() * if ascii { 1 } else { 4 } + n.marks.len() * 2 + n.han.len() * 4
        };
        let offset = u32::try_from(self.arena.len()).map_err(|_| AppendError::Capacity)?;
        if self
            .arena
            .len()
            .checked_add(bytes)
            .is_none_or(|n| n > u32::MAX as usize)
        {
            return Err(AppendError::Capacity);
        }
        let text_offset = u32::try_from(self.text.len()).map_err(|_| AppendError::Capacity)?;
        if self
            .text
            .len()
            .checked_add(text.len())
            .is_none_or(|n| n > u32::MAX as usize)
        {
            return Err(AppendError::Capacity);
        }
        if long {
            self.long.insert(id, n.clone());
        } else {
            grow(&mut self.arena, bytes);
            let needed = self.text.len() + text.len();
            if needed > self.text.capacity() {
                self.text.reserve_exact(
                    needed.max(self.text.capacity() + self.text.capacity() / 8 + 32)
                        - self.text.len(),
                );
            }
            self.text.push_str(text);
            match v.scalars {
                Scalars::Ascii(b) => self.arena.extend_from_slice(b),
                _ => {
                    for c in v.scalars.iter() {
                        self.arena.extend_from_slice(&u32::from(c).to_le_bytes());
                    }
                }
            }
            for &m in &n.marks {
                let m = ((m & POSITION) | ((m & !POSITION) >> 16)) as u16;
                self.arena.extend_from_slice(&m.to_le_bytes());
            }
            for h in &n.han {
                let reading = if let Some(&id) = self.reading_ids.get(&h.character) {
                    id
                } else {
                    let index =
                        u16::try_from(self.readings.len()).map_err(|_| AppendError::Capacity)?;
                    self.readings.push(h.readings);
                    self.reading_ids.insert(h.character, index);
                    index
                };
                self.arena.extend_from_slice(
                    &(h.position as u16 | if h.consecutive { 0x8000 } else { 0 }).to_le_bytes(),
                );
                self.arena.extend_from_slice(&reading.to_le_bytes());
            }
        }
        grow(&mut self.names, 1);
        self.names.push(NameHeader {
            offset,
            text_offset,
            text: if long { 0 } else { text.len() as u16 },
            compact: if long { 0 } else { v.scalars.len() as u16 },
            marks: if long { 0 } else { n.marks.len() as u16 },
            han: if long { 0 } else { n.han.len() as u16 },
            stem: v.stem as u16,
            length: v.length as u16,
            flags: if long { LONG } else { 0 }
                | if ascii { ASCII } else { 0 }
                | if v.raw_fallback { RAW_FALLBACK } else { 0 }
                | if v.simple_order { SIMPLE_ORDER } else { 0 },
            word_lengths: v.word_lengths,
            bitmap: [v.bitmap as u64, (v.bitmap >> 64) as u64],
        });
        Ok(id)
    }
    pub(crate) fn view(&self, id: NameId) -> NameView<'_> {
        let h = &self.names[id.0 as usize];
        if h.flags & LONG != 0 {
            return self.long[&id].view();
        }
        let start = h.offset as usize;
        let compact_end = start + usize::from(h.compact) * if h.flags & ASCII != 0 { 1 } else { 4 };
        let marks_end = compact_end + 2 * usize::from(h.marks);
        let han_end = marks_end + 4 * usize::from(h.han);
        NameView {
            text: NameText {
                shared: &self.text,
                start: h.text_offset as usize,
                len: usize::from(h.text),
            },
            scalars: if h.flags & ASCII != 0 {
                Scalars::Ascii(&self.arena[start..compact_end])
            } else {
                Scalars::Encoded(&self.arena[start..compact_end])
            },
            marks: Marks::Packed(&self.arena[compact_end..marks_end]),
            han: Hans::Packed(&self.arena[marks_end..han_end], &self.readings),
            stem: usize::from(h.stem),
            length: usize::from(h.length),
            bitmap: u128::from(h.bitmap[0]) | (u128::from(h.bitmap[1]) << 64),
            word_lengths: h.word_lengths,
            raw_fallback: h.flags & RAW_FALLBACK != 0,
            simple_order: h.flags & SIMPLE_ORDER != 0,
        }
    }
    pub(crate) fn depth(&self, id: EntryId) -> u32 {
        let d = self.entries[id.0 as usize].depth_flags >> 8;
        if d == MAX_DEPTH {
            self.deep[&id]
        } else {
            d
        }
    }
    pub(crate) fn modified(&self, row: &PackedEntry) -> Option<LocalDateTime> {
        self.dates.get(row.modified as usize).copied()
    }
    pub(crate) fn name_length(&self, id: NameId) -> usize {
        let h = &self.names[id.0 as usize];
        if h.flags & LONG != 0 {
            self.long[&id].length
        } else {
            usize::from(h.length)
        }
    }
    pub(crate) fn compare_names(&self, a: NameId, b: NameId) -> std::cmp::Ordering {
        if a == b {
            return std::cmp::Ordering::Equal;
        }
        let at = self.name_text(a).unwrap();
        let bt = self.name_text(b).unwrap();
        // UTF-8 preserves scalar order. For names whose non-ASCII scalars are
        // unchanged by uppercase (Han, etc.), folding ASCII bytes is identical
        // to the full Unicode comparison, without a second text allocation.
        if self.names[a.0 as usize].flags & self.names[b.0 as usize].flags & SIMPLE_ORDER != 0 {
            compare_folded_bytes(at.as_bytes(), bt.as_bytes())
        } else {
            at.chars()
                .flat_map(char::to_uppercase)
                .cmp(bt.chars().flat_map(char::to_uppercase))
        }
    }
    /// Number of entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }
    /// Whether no entries exist.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
    /// Number of distinct exact spellings.
    pub fn name_count(&self) -> usize {
        self.names.len()
    }
    /// Size of an internal compact row; decoded Entry values are never stored in bulk.
    pub fn row_bytes() -> usize {
        std::mem::size_of::<PackedEntry>()
    }
    /// Size of a fixed per-name arena header.
    pub fn name_header_bytes() -> usize {
        std::mem::size_of::<NameHeader>()
    }
    /// Decode a row by value without allocating; invalid identifiers return None.
    pub fn entry(&self, id: EntryId) -> Option<Entry> {
        let row = self.entries.get(id.0 as usize)?;
        Some(Entry {
            parent: row.parent(),
            name: row.name,
            flags: row.flags(),
            size: row.size,
            modified: self.modified(row),
        })
    }
    /// Allocation-free original spelling from the shared arena.
    pub fn name_text(&self, id: NameId) -> Option<&str> {
        let h = self.names.get(id.0 as usize)?;
        if h.flags & LONG != 0 {
            Some(self.long[&id].as_str())
        } else {
            Some(&self.text[h.text_offset as usize..h.text_offset as usize + usize::from(h.text)])
        }
    }
    /// Decode entries on the fly in append order, without allocating or caching.
    pub fn iter(&self) -> impl Iterator<Item = (EntryId, Entry)> + '_ {
        (0..self.len()).map(|i| {
            let id = EntryId(i as u32);
            (id, self.entry(id).unwrap())
        })
    }
    /// Relative path; invalid identifiers return an empty string.
    pub fn entry_path(&self, id: EntryId, sep: char) -> String {
        let mut parts = Vec::new();
        let mut cursor = Some(id);
        while let Some(id) = cursor {
            let Some(row) = self.entries.get(id.0 as usize) else {
                return String::new();
            };
            parts.push(self.name_text(row.name).unwrap());
            cursor = row.parent();
        }
        parts.reverse();
        parts.join(&sep.to_string())
    }
    /// The index represents a UNC share by one ancestor, just like a drive.
    pub fn path_segments(path: &str) -> Vec<&str> {
        if let Some(unc) = path.strip_prefix(r"\\") {
            if let Some((end, _)) = unc.match_indices(['\\', '/']).nth(1) {
                let end = end + 2;
                let rest = path[end + 1..].split(['\\', '/']);
                return std::iter::once(&path[..end]).chain(rest).collect();
            }
            return vec![path];
        }
        path.split(['/', '\\']).collect()
    }

    /// Resolve either separator ignoring case; first duplicate path wins.
    pub fn find_relative(&self, path: &str) -> Option<EntryId> {
        let parts = Self::path_segments(path);
        if parts.iter().any(|p| p.is_empty()) {
            return None;
        }
        let mut matched = vec![0_usize; self.len()];
        for (i, row) in self.entries.iter().enumerate() {
            let before = row.parent().map_or(0, |p| matched[p.0 as usize]);
            if row.parent().is_some() && before == 0 {
                continue;
            }
            if parts.get(before).is_some_and(|part| {
                crate::name::eq_ignore_case(part, self.name_text(row.name).unwrap())
            }) {
                let count = before + 1;
                if count == parts.len() {
                    return Some(EntryId(i as u32));
                }
                if row.flags().is_dir() {
                    matched[i] = count;
                }
            }
        }
        None
    }
    /// Capacity-based heap estimate, including collision handling, timestamp/readings
    /// tables. Static pinyin data and allocator bookkeeping are excluded.
    pub fn heap_bytes(&self) -> usize {
        self.entries.capacity() * Self::row_bytes()
            + self.names.capacity() * Self::name_header_bytes()
            + self.arena.capacity()
            + self.text.capacity()
            + map_bytes(&self.by_hash)
            + self.collisions.capacity() * std::mem::size_of::<(u64, NameId)>()
            + map_bytes(&self.long)
            + self
                .long
                .values()
                .map(PreparedName::heap_bytes)
                .sum::<usize>()
            + self.readings.capacity() * std::mem::size_of::<Readings>()
            + map_bytes(&self.reading_ids)
            + self.dates.capacity() * std::mem::size_of::<LocalDateTime>()
            + map_bytes(&self.date_ids)
            + map_bytes(&self.deep)
            + self.folder_names.capacity() * std::mem::size_of::<NameId>()
            + self.ancestors.capacity() * std::mem::size_of::<PreparedName>()
            + self
                .ancestors
                .iter()
                .map(PreparedName::heap_bytes)
                .sum::<usize>()
    }
}

fn compare_folded_bytes(a: &[u8], b: &[u8]) -> std::cmp::Ordering {
    // Skip identical eight-byte prefixes before folding differing bytes.
    let blocks = a.len().min(b.len()) / 8;
    for block in 0..blocks {
        let at = 8 * block;
        let av = &a[at..at + 8];
        let bv = &b[at..at + 8];
        if u64::from_ne_bytes(av.try_into().unwrap()) != u64::from_ne_bytes(bv.try_into().unwrap())
        {
            let order = av
                .iter()
                .map(|c| c.to_ascii_uppercase())
                .cmp(bv.iter().map(|c| c.to_ascii_uppercase()));
            if order != std::cmp::Ordering::Equal {
                return order;
            }
        }
    }
    a[8 * blocks..]
        .iter()
        .map(|c| c.to_ascii_uppercase())
        .cmp(b[8 * blocks..].iter().map(|c| c.to_ascii_uppercase()))
}
