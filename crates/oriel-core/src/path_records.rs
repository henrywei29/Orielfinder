//! What the stores that remember something about folders have in common:
//! records found by path, kept together in one JSON file.
use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::{self, Write},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

/// The key is the path in the form used to compare; the value keeps the path as written.
pub(crate) type PathRecords<T> = BTreeMap<String, (PathBuf, T)>;

/// True for `root` and everything inside it, but not for a neighbour whose
/// name only starts the same way.
pub(crate) fn is_at_or_below(key: &str, root: &str) -> bool {
    key.strip_prefix(root)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(['\\', '/']))
}

/// A folder that has a new path.
pub(crate) struct MovedFolder {
    pub old_key: String,
    /// How many components the old path had.
    pub old_depth: usize,
    pub new_path: PathBuf,
}

/// Removes the records of a moved folder and of everything inside it, and
/// returns them with their new paths. When several folders move together, put
/// the records back only after all of them were removed: two may swap names.
pub(crate) fn take_moved<T>(
    records: &mut PathRecords<T>,
    folder: &MovedFolder,
) -> Vec<(PathBuf, T)> {
    let old_key = &folder.old_key;
    let keys: Vec<_> = records
        .range(old_key.clone()..)
        .map(|(key, _)| key)
        .take_while(|key| key.starts_with(old_key))
        .filter(|key| is_at_or_below(key, old_key))
        .cloned()
        .collect();
    keys.iter()
        .filter_map(|key| records.remove(key))
        .map(|(old_path, value)| {
            let mut path = folder.new_path.clone();
            path.extend(old_path.components().skip(folder.old_depth));
            (path, value)
        })
        .collect()
}

/// How many `"key": value` pairs all the objects in a valid JSON text have.
/// The parser silently keeps only one of two equal keys, so a file with
/// duplicates counts more members than were parsed.
pub(crate) fn json_member_count(json: &[u8]) -> usize {
    let (mut quoted, mut escaped, mut members) = (false, false, 0);
    for &byte in json {
        if escaped {
            escaped = false;
        } else if quoted && byte == b'\\' {
            escaped = true;
        } else if byte == b'"' {
            quoted = !quoted;
        } else if !quoted && byte == b':' {
            members += 1;
        }
    }
    members
}

/// Replaces the whole file in one step, so that a crash leaves either the old
/// contents or the new ones. Creates the folder if it is missing.
pub(crate) fn replace_contents(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let (temp, mut file) = create_temp_file(path)?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    let result = written.and_then(|()| crate::settings::replace_file(&temp, path));
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

/// A new file beside `path`, under a name no other writer uses.
fn create_temp_file(path: &Path) -> io::Result<(PathBuf, fs::File)> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    loop {
        let mut name = path.as_os_str().to_owned();
        name.push(format!(
            ".{}.{}.tmp",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let temp = PathBuf::from(name);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .open(&temp)
        {
            Ok(file) => return Ok((temp, file)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
}
