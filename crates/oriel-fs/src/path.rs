use crate::FsError;
use std::fmt;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use windows::core::PCWSTR;
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PathError {
    Empty,
    InvalidSyntax,
    InvalidCurrent,
    UnsupportedPrefix,
}
impl fmt::Display for PathError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for PathError {}

pub fn resolve_path(input: &str, current: &Path) -> Result<PathBuf, PathError> {
    resolve_path_with(input, current, |name| std::env::var(name).ok())
}

/// Lexical address-bar resolution. Does no filesystem/network I/O; existence and
/// access failures are reported by the loader. Drive-relative `D:foo` is rejected
/// rather than consulting the process's hidden per-drive current directories.
/// Environment expansion preserves unknown variables, unmatched `%` and `%%`
/// literally, matching ExpandEnvironmentVariables. Replacements are not recursive.
pub fn resolve_path_with(
    input: &str,
    current: &Path,
    mut environment: impl FnMut(&str) -> Option<String>,
) -> Result<PathBuf, PathError> {
    let mut text = input.trim();
    if text.starts_with('"') && text.ends_with('"') && text.len() >= 2 {
        text = &text[1..text.len() - 1];
    }
    if text.is_empty() {
        return Err(PathError::Empty);
    }
    if text.contains(['"', '\0']) {
        return Err(PathError::InvalidSyntax);
    }
    let mut expanded = String::new();
    while let Some(start) = text.find('%') {
        expanded.push_str(&text[..start]);
        let rest = &text[start + 1..];
        let Some(end) = rest.find('%') else {
            expanded.push_str(&text[start..]);
            text = "";
            break;
        };
        let name = &rest[..end];
        let value = if name.is_empty() {
            None
        } else {
            environment(name)
        };
        expanded.push_str(value.as_deref().unwrap_or(&text[start..start + end + 2]));
        text = &rest[end + 1..];
    }
    expanded.push_str(text);
    let mut text = normal_prefix(expanded.replace('/', "\\"))?;
    // Address routing may open a UNC server endpoint to list its shares. Resolve
    // it lexically here; share enumeration belongs to that caller/provider.
    if let Some(server) = text
        .strip_prefix("\\\\")
        .map(|s| s.trim_end_matches('\\'))
        .filter(|s| !s.contains('\\'))
    {
        if server.is_empty()
            || server == "."
            || server == ".."
            || server.chars().any(|c| c < ' ' || "<>:\"|?*".contains(c))
        {
            return Err(PathError::InvalidSyntax);
        }
        return Ok(PathBuf::from(format!("\\\\{server}")));
    }
    if !drive_absolute(&text) && !text.starts_with("\\\\") {
        if text.contains(':') {
            return Err(PathError::UnsupportedPrefix);
        }
        let current = normal_prefix(
            current
                .to_str()
                .ok_or(PathError::InvalidCurrent)?
                .replace('/', "\\"),
        )?;
        if !drive_absolute(&current) && !current.starts_with("\\\\") {
            return Err(PathError::InvalidCurrent);
        }
        if text.starts_with('\\') {
            let (root, _) = split_root(&current)?;
            text = format!("{root}{}", text.trim_start_matches('\\'));
        } else {
            text = format!("{}\\{text}", current.trim_end_matches('\\'));
        }
    }
    let (root, tail) = split_root(&text)?;
    let mut components = Vec::new();
    for component in tail.split('\\') {
        match component {
            "" | "." => {}
            ".." => {
                components.pop();
            }
            c if c.chars().any(|c| c < ' ' || "<>:\"|?*".contains(c)) => {
                return Err(PathError::InvalidSyntax)
            }
            c => components.push(c),
        }
    }
    Ok(PathBuf::from(format!("{root}{}", components.join("\\"))))
}

fn normal_prefix(mut text: String) -> Result<String, PathError> {
    if text
        .get(..8)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("\\\\?\\UNC\\"))
    {
        text = format!("\\\\{}", &text[8..]);
    } else if let Some(rest) = text.strip_prefix("\\\\?\\") {
        text = rest.to_owned();
        if !drive_absolute(&text) {
            return Err(PathError::UnsupportedPrefix);
        }
    }
    if text.starts_with("\\\\.\\") {
        return Err(PathError::UnsupportedPrefix);
    }
    Ok(text)
}

fn drive_absolute(text: &str) -> bool {
    let b = text.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\'
}
fn split_root(text: &str) -> Result<(String, &str), PathError> {
    if drive_absolute(text) {
        return Ok((format!("{}\\", text[..2].to_ascii_uppercase()), &text[3..]));
    }
    if let Some(rest) = text.strip_prefix("\\\\") {
        let mut parts = rest.splitn(3, '\\');
        let server = parts.next().unwrap_or("");
        let share = parts.next().unwrap_or("");
        if server.is_empty()
            || share.is_empty()
            || [server, share].iter().any(|c| {
                c.chars().any(|c| c < ' ' || "<>:\"|?*".contains(c)) || *c == "." || *c == ".."
            })
        {
            return Err(PathError::InvalidSyntax);
        }
        return Ok((
            format!("\\\\{server}\\{share}\\"),
            parts.next().unwrap_or(""),
        ));
    }
    Err(PathError::InvalidSyntax)
}

/// Parent of an already-resolved absolute filesystem path. Percent characters
/// are literal here, and OsStr preserves every UTF-16 code unit (including lone
/// surrogates). Drive and UNC share roots have no parent.
pub fn parent(path: &Path) -> Option<PathBuf> {
    if !path.is_absolute() {
        return None;
    }
    path.parent().map(Path::to_path_buf)
}
pub fn is_drive_root(path: &Path) -> bool {
    path.to_str().is_some_and(|s| {
        let s = s.strip_prefix("\\\\?\\").unwrap_or(s);
        drive_absolute(s) && s.len() == 3
    })
}
/// Lexical local-drive candidate. The watcher additionally rejects mapped remote drives using GetDriveTypeW.
pub fn is_local_drive_path(path: &Path) -> bool {
    path.to_str()
        .is_some_and(|s| drive_absolute(s.strip_prefix("\\\\?\\").unwrap_or(s)))
}
pub(crate) fn is_network(path: &Path) -> bool {
    !is_local_drive_path(path) && path.as_os_str().encode_wide().take(2).eq([92, 92])
}

pub(crate) fn wide_path(path: &Path) -> Result<Vec<u16>, FsError> {
    let source: Vec<u16> = path.as_os_str().encode_wide().collect();
    if source.contains(&0) {
        return Err(FsError::from_win32(123, is_network(path)));
    }
    let mut wide: Vec<u16> = if source.starts_with(&[92, 92, 63, 92]) {
        Vec::new()
    } else if source.starts_with(&[92, 92]) {
        "\\\\?\\UNC\\".encode_utf16().collect()
    } else if source.len() >= 3 && source[1] == 58 && source[2] == 92 {
        "\\\\?\\".encode_utf16().collect()
    } else {
        return Err(FsError::from_win32(123, false));
    };
    wide.extend_from_slice(
        if source.starts_with(&[92, 92]) && !source.starts_with(&[92, 92, 63, 92]) {
            &source[2..]
        } else {
            &source
        },
    );
    wide.push(0);
    if wide.len() > 32767 {
        return Err(FsError::from_win32(206, is_network(path)));
    }
    Ok(wide)
}

// Case-insensitive path keys preserve unpaired UTF-16 surrogates. Uppercase only
// single-scalar mappings (no linguistic expansions such as ß -> SS).
pub(crate) fn path_key(path: &Path) -> Vec<u16> {
    let mut key = fold_name(
        &path
            .as_os_str()
            .encode_wide()
            .map(|c| if c == 47 { 92 } else { c })
            .collect::<Vec<_>>(),
    );
    if key.starts_with(&[92, 92, 63, 92, 85, 78, 67, 92]) {
        key.drain(..6); // \\?\UNC\server -> \\server
        key[0] = 92;
    } else if key.starts_with(&[92, 92, 63, 92]) {
        key.drain(..4);
    }
    while key.len() > 3 && key.last() == Some(&92) {
        key.pop();
    }
    key
}
pub(crate) fn fold_name(name: &[u16]) -> Vec<u16> {
    let mut result = Vec::with_capacity(name.len());
    for decoded in char::decode_utf16(name.iter().copied()) {
        match decoded {
            Ok(c) => {
                let mut upper = c.to_uppercase();
                let first = upper.next().unwrap_or(c);
                let mapped = if upper.next().is_none() { first } else { c };
                result.extend_from_slice(mapped.encode_utf16(&mut [0; 2]));
            }
            Err(e) => result.push(e.unpaired_surrogate()),
        }
    }
    result
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DiskSpace {
    pub available: u64,
    pub total: u64,
    pub free: u64,
}
/// Blocking query: call on a worker, including for local paths.
pub fn disk_space(path: &Path) -> Result<DiskSpace, FsError> {
    let wide = wide_path(path)?;
    let mut space = DiskSpace {
        available: 0,
        total: 0,
        free: 0,
    };
    // SAFETY: NUL-terminated path and disjoint live u64 outputs; API retains none.
    unsafe {
        GetDiskFreeSpaceExW(
            PCWSTR(wide.as_ptr()),
            Some(&mut space.available),
            Some(&mut space.total),
            Some(&mut space.free),
        )
    }
    .map_err(|e| FsError::windows(e, is_network(path)))?;
    Ok(space)
}
