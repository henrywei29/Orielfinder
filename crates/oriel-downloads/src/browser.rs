//! The host and monitor validate independently. No path from a message is a destination.
use crate::{
    files::{self, OpenFile},
    normalize_host, Download, FileId, Rule, Rules,
};
use oriel_core::paths::AppPaths;
use serde_json::{json, Value};
use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const WEEK: u64 = 7 * 86400000;
// Browser and system clocks round differently, and FAT writes have two-second precision.
const CLOCK_SLOP_MS: u64 = 2000;

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub fn host(value: &str) -> Option<&str> {
    (normalize_host(value).ok()? == value).then_some(value)
}

/// Match the referring page first, then an initial site that redirected elsewhere;
/// never guess the user's site from the final file server alone.
pub fn source<'a>(
    rules: &Rules,
    referrer: &'a str,
    initial: &'a str,
    last: &'a str,
) -> Option<&'a str> {
    if rules.matching(referrer).is_some() {
        return Some(referrer);
    }
    (!last.is_empty() && initial != last && rules.matching(initial).is_some()).then_some(initial)
}

fn valid_path(path: &Path) -> bool {
    let Some(s) = path.to_str() else { return false };
    if !s.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        || !s[1..].starts_with(":\\")
        || s[3..].contains([':', '/', '*', '?', '"', '<', '>', '|'])
        || s.chars().any(char::is_control)
    {
        return false;
    }
    s[3..].split('\\').all(|part| {
        let base = part
            .split('.')
            .next()
            .unwrap_or_default()
            .trim_end()
            .to_ascii_uppercase();
        !part.is_empty()
            && !part.ends_with([' ', '.'])
            && !matches!(
                base.as_str(),
                "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
            )
            && !["COM", "LPT"].iter().any(|prefix| {
                base.strip_prefix(prefix)
                    .is_some_and(|n| n.chars().count() == 1 && "0123456789¹²³".contains(n))
            })
    })
}

// Inspect each parent without following a junction, before even probing the leaf.
pub fn local_folder(folder: &Path) -> bool {
    check_folder(folder).is_ok()
}

fn check_folder(folder: &Path) -> io::Result<()> {
    let mut ancestors = folder.ancestors().collect::<Vec<_>>();
    ancestors.reverse();
    for dir in ancestors {
        files::directory_id(dir)?;
    }
    Ok(())
}

pub fn relative(root: &Path, folder: &Path) -> Option<String> {
    let sub = folder.strip_prefix(root).ok()?;
    if sub.as_os_str().is_empty() || !valid_path(folder) || !local_folder(folder) {
        return None;
    }
    let real = files::resolve_folder(folder).ok()?;
    let relative = real
        .strip_prefix(files::resolve_folder(root).ok()?)
        .ok()?
        .to_str()?;
    (!relative.is_empty()).then(|| relative.replace('\\', "/"))
}

pub struct Report<'a> {
    pub host: &'a str,
    pub browser: &'a str,
    pub path: &'a Path,
    size: u64,
    start: u64,
    end: u64,
}

impl<'a> Report<'a> {
    pub fn parse(msg: &'a Value) -> Option<Self> {
        let start = msg["start"].as_u64()?;
        let end = msg["end"].as_u64()?;
        let now = now_ms();
        let path = Path::new(msg["path"].as_str()?);
        let browser = msg["browser"].as_str()?;
        if !matches!(browser, "chrome" | "edge")
            || start > end
            || end > now
            || now - end > WEEK
            || !valid_path(path)
        {
            return None;
        }
        Some(Self {
            host: host(msg["host"].as_str()?)?,
            browser,
            path,
            size: msg["size"].as_u64()?,
            start,
            end,
        })
    }

    fn checked(&self, root: &Path, rule: &Rule) -> io::Result<(OpenFile, crate::Source)> {
        let mismatch = io::ErrorKind::InvalidInput;
        let parent = self.path.parent().ok_or(mismatch)?;
        if !(self.path.starts_with(root)
            || Some(parent) == rule.folders().first().map(PathBuf::as_path))
            || files::temporary(self.path)
        {
            return Err(mismatch.into());
        }
        check_folder(parent)?;
        let file = OpenFile::open(self.path)?;
        let ms = |ticks: u64| (ticks / 10000).saturating_sub(11644473600000);
        let stamp = file.stamp;
        let latest = self.end.saturating_add(CLOCK_SLOP_MS);
        if stamp.size != self.size
            || ms(stamp.modified) < self.start.saturating_sub(CLOCK_SLOP_MS)
            || ms(stamp.modified) > latest
            || ms(stamp.created) > latest
        {
            return Err(mismatch.into());
        }
        let source = crate::source::read_stream(self.path)?;
        if !matches!(source.zone_id, Some(0..=4)) {
            return Err(mismatch.into());
        }
        Ok((file, source))
    }

    /// A positive observation requires a checked file. An outside observation can
    /// disable advice without opening any arbitrary user-supplied path.
    pub fn submit(&self, paths: &AppPaths, root: &Path, rule: &Rule) -> io::Result<bool> {
        let (file, _) = self.checked(root, rule).map_err(|e| {
            if permanent(&e) {
                io::ErrorKind::InvalidInput.into()
            } else {
                e
            }
        })?;
        let row = json!({"host":self.host,"browser":self.browser,"path":self.path,"size":self.size,"start":self.start,"end":self.end});
        // Only validation can permanently reject a report. Publication errors are retryable.
        publish(paths, &identity(file.id), &row).map_err(io::Error::other)?;
        Ok(self.path.starts_with(root))
    }

    pub(crate) fn download(
        &self,
        root: &Path,
        rules: &Rules,
        name: &Path,
    ) -> io::Result<(Download, u64)> {
        let mismatch = io::ErrorKind::InvalidInput;
        let (file, source) = self.checked(root, rules.matching(self.host).ok_or(mismatch)?)?;
        if !name
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.starts_with(&identity(file.id)))
        {
            return Err(mismatch.into());
        }
        let site = source
            .site()
            .filter(|s| rules.matching(s).is_some())
            .unwrap_or(self.host);
        let item = file
            .matched(self.path, site.to_owned(), rules)
            .ok_or(mismatch)?;
        if !self.path.starts_with(root)
            && self.path.parent() != item.rule.folders().first().map(PathBuf::as_path)
        {
            return Err(mismatch.into());
        }
        Ok((item, file.stamp.created))
    }
}

pub(crate) fn permanent(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::InvalidInput
            | io::ErrorKind::InvalidData
            | io::ErrorKind::NotFound
            | io::ErrorKind::NotADirectory
    )
}

// Bind the inbox name to the open file, so even a same-size replacement is rejected.
fn identity(id: FileId) -> String {
    format!(
        "{:016x}-{:032x}-",
        id.volume,
        u128::from_le_bytes(id.number)
    )
}

pub(crate) fn reports(paths: &AppPaths) -> io::Result<Vec<PathBuf>> {
    list(paths, true)
}

fn list(paths: &AppPaths, clean: bool) -> io::Result<Vec<PathBuf>> {
    let dir = paths.download_inbox();
    files::directory_id(&dir)?;
    let mut rows = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            continue;
        }
        let path = entry.path();
        let ext = path.extension().and_then(|s| s.to_str());
        if ext == Some("json") {
            rows.push(path);
        } else if clean
            && ext == Some("tmp")
            && entry
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age > std::time::Duration::from_secs(86400))
        {
            let _ = fs::remove_file(path);
        }
    }
    Ok(rows)
}

pub(crate) fn read(path: &Path) -> io::Result<Value> {
    let file = OpenFile::open(path)?;
    if file.stamp.size > 65536 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut bytes = Vec::new();
    file.handle.take(65537).read_to_end(&mut bytes)?;
    serde_json::from_slice(&bytes).map_err(|_| io::ErrorKind::InvalidData.into())
}

// The host holds the shared writer lock through counting and publication.
fn publish(paths: &AppPaths, id: &str, row: &Value) -> io::Result<()> {
    let dir = paths.download_inbox();
    fs::create_dir_all(&dir)?;
    if list(paths, false)?.len() >= 500 {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    let name = format!("{id}{}-{}", now_ms(), std::process::id());
    let tmp = dir.join(format!("{name}.tmp"));
    let mut file = fs::File::create_new(&tmp)?;
    file.write_all(&serde_json::to_vec(row)?)?;
    file.sync_all()?;
    drop(file);
    fs::rename(tmp, dir.join(format!("{name}.json")))
}

#[cfg(test)]
mod tests;
