//! Grouping (03 §8): group keys with the legacy "NN|" ordering prefixes, labels,
//! and the stable split of a sorted order into groups. Pure except `Clock::now`.
use crate::strings::Strings;
use oriel_fs::Entry;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum GroupBy {
    #[default]
    None,
    Name,
    Type,
    Modified,
    Size,
}
impl GroupBy {
    pub const ALL: [GroupBy; 5] = [
        GroupBy::None,
        GroupBy::Name,
        GroupBy::Type,
        GroupBy::Modified,
        GroupBy::Size,
    ];
    /// Persisted id (`DetailsViewSort.ExplicitGroupBy`, legacy values).
    pub fn id(self) -> &'static str {
        match self {
            GroupBy::None => "None",
            GroupBy::Name => "Name",
            GroupBy::Type => "Type",
            GroupBy::Modified => "DateModified",
            GroupBy::Size => "Size",
        }
    }
    pub fn from_id(id: &str) -> Option<GroupBy> {
        GroupBy::ALL.into_iter().find(|g| g.id() == id)
    }
}

/// One group of the display order: `indices[start..start + len]` (nested tree
/// rows included); `count` = its top-level items.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub label: String,
    pub start: usize,
    pub len: usize,
    pub count: usize,
}
impl Group {
    /// Header text, "label (count)" (03 §8; the legacy double count is not repeated).
    pub fn header(&self) -> String {
        format!("{} ({})", self.label, self.count)
    }
}

const TICKS_PER_DAY: i64 = 864_000_000_000;

/// "Now" for date groups: today's local day number (days since 1601-01-01) and
/// the current UTC → local offset in FILETIME ticks (applied to every date).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Clock {
    pub today: i64,
    pub offset: i64,
}
impl Clock {
    pub fn now() -> Self {
        use windows::Win32::{
            Foundation::FILETIME, Storage::FileSystem::FileTimeToLocalFileTime,
            System::SystemInformation::GetSystemTimeAsFileTime,
        };
        let join = |t: FILETIME| (i64::from(t.dwHighDateTime) << 32) | i64::from(t.dwLowDateTime);
        // SAFETY: plain out-parameter conversions of the current time.
        let (utc, local) = unsafe {
            let utc = GetSystemTimeAsFileTime();
            let mut local = FILETIME::default();
            if FileTimeToLocalFileTime(&utc, &mut local).is_err() {
                local = utc;
            }
            (join(utc), join(local))
        };
        Self {
            today: local.div_euclid(TICKS_PER_DAY),
            offset: local - utc,
        }
    }
    fn day(&self, filetime: u64) -> i64 {
        (filetime as i64)
            .saturating_add(self.offset)
            .div_euclid(TICKS_PER_DAY)
    }
}

/// Civil date of a day number since 1601-01-01 (proleptic Gregorian).
fn civil(day: i64) -> (i64, u32, u32) {
    // Shift to days since 0000-03-01 (Howard Hinnant's algorithm).
    let z = day + 584_694;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}
fn day_number(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = i64::from(if m > 2 { m - 3 } else { m + 9 });
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 584_694
}

/// Sort-prefixed key and display label of one item (legacy `GroupByHelper`).
pub fn key(entry: &Entry, by: GroupBy, clock: &Clock, strings: &Strings) -> (String, String) {
    let labels = strings.groups();
    let fixed = |n: usize, label: &str| (format!("{n:02}|{label}"), label.to_string());
    match by {
        GroupBy::None => (String::new(), String::new()),
        GroupBy::Name => {
            let first = char::decode_utf16(entry.name().iter().copied())
                .next()
                .and_then(Result::ok)
                .and_then(|c| c.to_uppercase().next())
                .filter(|c| c.is_alphabetic())
                .map_or_else(|| "#".to_string(), String::from);
            (first.clone(), first)
        }
        GroupBy::Type => {
            let label = if entry.is_dir() {
                labels[GROUP_FOLDER].to_string()
            } else if entry.extension().is_empty() {
                labels[GROUP_UNKNOWN].to_string()
            } else {
                format!(".{}", String::from_utf16_lossy(entry.extension())).to_uppercase()
            };
            (label.clone(), label)
        }
        GroupBy::Modified => {
            let today = clock.today;
            let day = clock.day(entry.modified);
            let week = today - (today + 1).rem_euclid(7);
            let (y, m, _) = civil(today);
            let month = day_number(y, m, 1);
            let last_month = if m == 1 {
                day_number(y - 1, 12, 1)
            } else {
                day_number(y, m - 1, 1)
            };
            let n = if day == today {
                1
            } else if day == today - 1 {
                2
            } else if day >= week {
                3
            } else if day >= week - 7 {
                4
            } else if day >= month {
                5
            } else if day >= last_month {
                6
            } else {
                7
            };
            fixed(n, labels[n - 1])
        }
        GroupBy::Size => {
            const KB: u64 = 1024;
            let n = match entry.size {
                _ if entry.is_dir() => 1,
                0 => 2,
                s if s < 16 * KB => 3,
                s if s < KB * KB => 4,
                s if s < 128 * KB * KB => 5,
                s if s < KB * KB * KB => 6,
                _ => 7,
            };
            fixed(n, labels[GROUP_SIZES + n - 1])
        }
    }
}
/// Indices into `Strings::groups()`.
const GROUP_SIZES: usize = 7;
const GROUP_FOLDER: usize = 14;
const GROUP_UNKNOWN: usize = 15;

/// Splits a sorted order into groups ordered by key (ordinal), keeping the sort
/// order inside each group. Returns the regrouped order and the group spans.
pub fn split(
    order: &[u32],
    entries: &[Entry],
    by: GroupBy,
    clock: &Clock,
    strings: &Strings,
) -> (Vec<u32>, Vec<Group>) {
    if by == GroupBy::None {
        return (order.to_vec(), Vec::new());
    }
    let mut groups: BTreeMap<String, (String, Vec<u32>)> = BTreeMap::new();
    for &id in order {
        let (sort, label) = key(&entries[id as usize], by, clock, strings);
        groups
            .entry(sort)
            .or_insert_with(|| (label, Vec::new()))
            .1
            .push(id);
    }
    let mut out = Vec::with_capacity(order.len());
    let mut spans = Vec::with_capacity(groups.len());
    for (_, (label, ids)) in groups {
        spans.push(Group {
            label,
            start: out.len(),
            len: ids.len(),
            count: ids.len(),
        });
        out.extend(ids);
    }
    (out, spans)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::strings::{EN, ZH};

    fn entry(name: &str, attributes: u32, size: u64, modified: u64) -> Entry {
        Entry::new(name.encode_utf16().collect(), attributes, size, modified).unwrap()
    }
    #[test]
    fn civil_round_trips_and_1601_was_a_monday() {
        assert_eq!(civil(0), (1601, 1, 1));
        for (y, m, d) in [(2026, 11, 14), (2024, 2, 29), (2000, 3, 1), (1999, 12, 31)] {
            assert_eq!(civil(day_number(y, m, d)), (y, m, d));
        }
        // 2026-11-14 is a Saturday: (day + 1) % 7 == 6.
        assert_eq!((day_number(2026, 11, 14) + 1).rem_euclid(7), 6);
    }
    #[test]
    fn date_groups_follow_the_legacy_buckets() {
        // Today = Saturday 2026-11-14; the week started on Sunday 11-08.
        let today = day_number(2026, 11, 14);
        let clock = Clock { today, offset: 0 };
        let at = |y, m, d| (day_number(y, m, d) * TICKS_PER_DAY + 3_600 * 10_000_000) as u64;
        let label = |t| key(&entry("a", 0, 0, t), GroupBy::Modified, &clock, &EN).0;
        assert_eq!(label(at(2026, 11, 14)), "01|Today");
        assert_eq!(label(at(2026, 11, 13)), "02|Yesterday");
        assert_eq!(label(at(2026, 11, 8)), "03|Earlier this week");
        assert_eq!(
            label(at(2026, 11, 20)),
            "03|Earlier this week",
            "future dates"
        );
        assert_eq!(label(at(2026, 11, 1)), "04|Last week");
        assert_eq!(label(at(2026, 10, 31)), "06|Last month");
        assert_eq!(label(at(2026, 10, 1)), "06|Last month");
        assert_eq!(label(at(2026, 9, 30)), "07|A long time ago");
        // Earlier this month needs a later "today".
        let clock = Clock {
            today: day_number(2026, 11, 28),
            offset: 0,
        };
        assert_eq!(
            key(
                &entry("a", 0, 0, at(2026, 11, 3)),
                GroupBy::Modified,
                &clock,
                &EN
            )
            .0,
            "05|Earlier this month"
        );
        // January: last month is December of the previous year.
        let clock = Clock {
            today: day_number(2027, 1, 30),
            offset: 0,
        };
        assert_eq!(
            key(
                &entry("a", 0, 0, at(2026, 12, 2)),
                GroupBy::Modified,
                &clock,
                &ZH
            )
            .1,
            "上个月"
        );
        // The local offset moves an item across midnight.
        let clock = Clock {
            today,
            offset: -2 * 3_600 * 10_000_000,
        };
        assert_eq!(
            key(
                &entry("a", 0, 0, at(2026, 11, 14)),
                GroupBy::Modified,
                &clock,
                &EN
            )
            .0,
            "02|Yesterday"
        );
    }
    #[test]
    fn name_type_and_size_keys() {
        let clock = Clock {
            today: 0,
            offset: 0,
        };
        let k = |e: Entry, by| key(&e, by, &clock, &EN).0;
        assert_eq!(k(entry("apple", 0, 0, 0), GroupBy::Name), "A");
        assert_eq!(k(entry("中文.txt", 0, 0, 0), GroupBy::Name), "中");
        assert_eq!(k(entry("1st", 0, 0, 0), GroupBy::Name), "#");
        assert_eq!(k(entry("_x", 0, 0, 0), GroupBy::Name), "#");
        assert_eq!(k(entry("a.TxT", 0, 0, 0), GroupBy::Type), ".TXT");
        assert_eq!(k(entry("README", 0, 0, 0), GroupBy::Type), "Unknown");
        assert_eq!(k(entry("dir.d", 16, 0, 0), GroupBy::Type), "Folder");
        let size = |s| k(entry("f", 0, s, 0), GroupBy::Size);
        assert_eq!(k(entry("d", 16, 0, 0), GroupBy::Size), "01|Folders");
        assert_eq!(size(0), "02|Empty (0 B)");
        assert_eq!(size(16 * 1024 - 1), "03|Tiny (< 16 KB)");
        assert_eq!(size(16 * 1024), "04|Small (< 1 MB)");
        assert_eq!(size(128 * 1024 * 1024 - 1), "05|Medium (< 128 MB)");
        assert_eq!(size(1 << 30), "07|Huge (> 1 GB)");
        assert_eq!(GroupBy::from_id("DateModified"), Some(GroupBy::Modified));
        assert_eq!(GroupBy::from_id("Bogus"), None);
    }
    #[test]
    fn split_orders_groups_by_key_and_keeps_the_sort_inside() {
        let entries: Vec<Entry> = ["beta", "Alpha", "#hash", "bravo", "apple"]
            .iter()
            .map(|n| entry(n, 0, 1, 0))
            .collect();
        let clock = Clock {
            today: 0,
            offset: 0,
        };
        let (order, groups) = split(&[4, 3, 2, 1, 0], &entries, GroupBy::Name, &clock, &EN);
        assert_eq!(order, [2, 4, 1, 3, 0]);
        assert_eq!(
            groups.iter().map(Group::header).collect::<Vec<_>>(),
            ["# (1)", "A (2)", "B (2)"]
        );
        assert_eq!((groups[1].start, groups[1].len), (1, 2));
        let (order, groups) = split(&[1, 0], &entries, GroupBy::None, &clock, &EN);
        assert_eq!((order, groups), (vec![1, 0], vec![]));
    }
}
