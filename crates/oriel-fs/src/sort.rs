use crate::{CancellationToken, Entry, FsError};
use std::cmp::Ordering;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{GetLastError, LPARAM};
use windows::Win32::Globalization::{
    LCMapStringEx, LCMAP_SORTKEY, NORM_IGNORECASE, SORT_DIGITSASNUMBERS,
};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum SortColumn {
    #[default]
    Name,
    Modified,
    Type,
    Size,
    /// Status keys are supplied by the UI snapshot; filesystem sorting uses Name.
    Git,
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum SortDirection {
    #[default]
    Ascending,
    Descending,
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SortOrder {
    pub column: SortColumn,
    pub direction: SortDirection,
}

/// User-default locale, matching the verified prototype. The result includes the NUL key terminator.
pub fn natural_sort_key(name: &[u16]) -> Result<Box<[u8]>, FsError> {
    if name.is_empty() {
        return Ok(Box::from([0]));
    }
    let flags = LCMAP_SORTKEY | NORM_IGNORECASE.0 | SORT_DIGITSASNUMBERS.0;
    // LCMAP_SORTKEY writes bytes although windows-rs exposes a u16 destination. The
    // wrapper passes its slice length as cchDest (bytes for this flag), so allocate
    // at least that many u16s, and never read more than the reported byte count.
    let mut buffer = vec![0u16; name.len().saturating_mul(4).saturating_add(32)];
    // SAFETY: source/destination are separate live slices; null locale means user default.
    let mut length = unsafe {
        LCMapStringEx(
            PCWSTR::null(),
            flags,
            name,
            Some(&mut buffer),
            None,
            None,
            LPARAM(0),
        )
    };
    if length == 0 {
        // SAFETY: querying the required size retains neither the source nor any output.
        let required =
            unsafe { LCMapStringEx(PCWSTR::null(), flags, name, None, None, None, LPARAM(0)) };
        if required <= 0 {
            // SAFETY: read the thread-local error immediately after the failed API.
            return Err(FsError::from_win32(unsafe { GetLastError() }.0, false));
        }
        buffer.resize(required as usize, 0);
        // SAFETY: the destination now has the queried capacity; no pointers escape this call.
        length = unsafe {
            LCMapStringEx(
                PCWSTR::null(),
                flags,
                name,
                Some(&mut buffer),
                None,
                None,
                LPARAM(0),
            )
        };
    }
    if length <= 0 || length as usize > buffer.len() {
        // SAFETY: read the error immediately following the failed conversion.
        return Err(FsError::from_win32(unsafe { GetLastError() }.0, false));
    }
    // SAFETY: the API initialized exactly `length` bytes, bounded above by buffer.len().
    Ok(unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), length as usize) }.into())
}

pub(crate) fn prepare_keys(
    entries: &mut [Entry],
    cancel: &CancellationToken,
) -> Result<(), FsError> {
    let fill = |entries: &mut [Entry]| {
        for (i, entry) in entries.iter_mut().enumerate() {
            if i % 64 == 0 && cancel.is_cancelled() {
                break;
            }
            entry.sort_key = natural_sort_key(entry.name())?;
        }
        Ok(())
    };
    if entries.len() < 4000 {
        return fill(entries);
    }
    let threads = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .min(8);
    let chunk = entries.len().div_ceil(threads);
    std::thread::scope(|scope| {
        let mut workers = Vec::new();
        for (i, entries) in entries.chunks_mut(chunk).enumerate() {
            workers.push(
                std::thread::Builder::new()
                    .name(format!("fs-sort-{i}"))
                    .spawn_scoped(scope, move || fill(entries))
                    .map_err(|_| FsError::from_win32(8, false))?,
            );
        }
        for worker in workers {
            worker
                .join()
                .map_err(|_| FsError::from_win32(574, false))??;
        }
        Ok(())
    })
}

fn name_order(a: &Entry, b: &Entry) -> Ordering {
    a.sort_key
        .cmp(&b.sort_key)
        .then_with(|| a.name().cmp(b.name()))
}
fn directed(order: Ordering, direction: SortDirection) -> Ordering {
    if direction == SortDirection::Descending {
        order.reverse()
    } else {
        order
    }
}

pub fn sort_entries(entries: &mut [Entry], order: SortOrder) -> Result<(), FsError> {
    if order.column == SortColumn::Type {
        return sort_entries_by_type(entries, order.direction, |entry| {
            String::from_utf16_lossy(entry.extension())
        });
    }
    entries.sort_by(|a, b| compare_entries(a, b, order));
    Ok(())
}

/// Allocation-free comparison of keyed entries for Name/Modified/Size. For Type,
/// use `compare_entries_by_type_keys` with precomputed locale description keys.
pub fn compare_entries(a: &Entry, b: &Entry, order: SortOrder) -> Ordering {
    b.is_dir()
        .cmp(&a.is_dir())
        .then_with(|| compare_entries_mixed(a, b, order))
}
/// `compare_entries` without folders first (the Downloads rule, 03 §7.1: folders
/// and files mixed). Type compares only the folder flag here.
pub fn compare_entries_mixed(a: &Entry, b: &Entry, order: SortOrder) -> Ordering {
    let primary = match order.column {
        SortColumn::Name => name_order(a, b),
        SortColumn::Modified => a.modified.cmp(&b.modified),
        SortColumn::Size => a.size.cmp(&b.size),
        SortColumn::Type | SortColumn::Git => Ordering::Equal,
    };
    directed(primary, order.direction).then_with(|| name_order(a, b))
}

pub fn compare_entries_by_type_keys(
    a: &Entry,
    b: &Entry,
    direction: SortDirection,
    a_key: &[u8],
    b_key: &[u8],
) -> Ordering {
    b.is_dir()
        .cmp(&a.is_dir())
        .then_with(|| directed(a_key.cmp(b_key), direction))
        .then_with(|| name_order(a, b))
}

/// Called on a worker. Resolve Shell type descriptions outside this crate; each
/// supplied type string is converted to a sort key once, never per comparison.
pub fn sort_entries_by_type(
    entries: &mut [Entry],
    direction: SortDirection,
    type_key: impl Fn(&Entry) -> String,
) -> Result<(), FsError> {
    let keys = entries
        .iter()
        .map(|e| natural_sort_key(&type_key(e).encode_utf16().collect::<Vec<_>>()))
        .collect::<Result<Vec<_>, _>>()?;
    let mut indices: Vec<usize> = (0..entries.len()).collect();
    indices.sort_by(|&a, &b| {
        compare_entries_by_type_keys(&entries[a], &entries[b], direction, &keys[a], &keys[b])
    });
    // Apply the permutation in place without cloning entries or their buffers.
    let mut source_at: Vec<usize> = (0..entries.len()).collect();
    let mut position_of = source_at.clone();
    for (target, source) in indices.into_iter().enumerate() {
        let position = position_of[source];
        entries.swap(target, position);
        source_at.swap(target, position);
        position_of[source_at[target]] = target;
        position_of[source_at[position]] = position;
    }
    Ok(())
}
