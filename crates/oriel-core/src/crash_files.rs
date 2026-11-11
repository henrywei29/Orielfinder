//! Rewrite-owned minidump names and scoped, newest-ten retention.
use std::{fs, io, path::Path};

pub fn dump_filename(seconds: u64, pid: u32) -> String {
    crate::log::log_filename(seconds, pid).replace(".log", ".dmp")
}

pub fn is_dump_filename(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".dmp") else {
        return false;
    };
    let parts: Vec<_> = stem.split('-').collect();
    parts.len() == 3
        && parts[0].len() == 8
        && parts[1].len() == 6
        && !parts[2].is_empty()
        && parts.iter().all(|p| p.bytes().all(|c| c.is_ascii_digit()))
}

pub fn retain_dumps(dir: &Path) -> io::Result<()> {
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    let mut files = Vec::new();
    for entry in entries {
        let entry = entry?;
        if entry.file_type()?.is_file() && is_dump_filename(&entry.file_name().to_string_lossy()) {
            files.push((entry.metadata()?.modified()?, entry.path()));
        }
    }
    files.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    for (_, path) in files.into_iter().skip(10) {
        fs::remove_file(path)?;
    }
    Ok(())
}
