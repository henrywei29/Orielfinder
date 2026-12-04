//! Worker-only Network Shortcuts parsing and bounded disconnect.
use super::*;
use oriel_core::connections::{ConnectionInfo, Protocol};
use std::{
    fs,
    io::{self, Read},
    os::windows::fs::MetadataExt,
    path::{Component, PathBuf},
};
use windows::{
    core::PCWSTR,
    Win32::Storage::FileSystem::{SetFileAttributesW, FILE_FLAGS_AND_ATTRIBUTES},
};
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Shortcut {
    pub folder: PathBuf,
    pub target: String,
    pub label: String,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Row {
    pub path: PathBuf,
    pub label: String,
    pub shortcut: Option<PathBuf>,
    pub connection: Option<ConnectionInfo>,
    pub needs_auth: bool,
}
pub fn default_folder() -> Option<PathBuf> {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .map(|p| p.join(r"Microsoft\Windows\Network Shortcuts"))
}
fn local(path: &Path) -> io::Result<()> {
    if VirtualLocation::from_path(path).is_some() {
        return Err(io::Error::other("virtual shortcut storage"));
    }
    Ok(())
}
fn read(path: &Path) -> io::Result<Vec<u8>> {
    local(path)?;
    let file = fs::File::open(path)?;
    let mut data = Vec::new();
    file.take(1024 * 1024).read_to_end(&mut data)?;
    Ok(data)
}
fn number(data: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(data.get(at..at.checked_add(4)?)?.try_into().ok()?) as usize)
}
fn ansi(data: &[u8], at: usize) -> Option<String> {
    let data = data.get(at..)?;
    let data = &data[..data.iter().position(|&c| c == 0)?];
    if data.is_empty() {
        return None;
    }
    use windows::Win32::Globalization::{
        MultiByteToWideChar, CP_ACP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS,
    };
    let mut output = vec![0u16; data.len()];
    // SAFETY: live byte input and writable UTF-16 output slices.
    let count = unsafe {
        MultiByteToWideChar(
            CP_ACP,
            MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0),
            data,
            Some(&mut output),
        )
    };
    (count > 0).then(|| String::from_utf16_lossy(&output[..count as usize]))
}
fn unicode(data: &[u8], at: usize) -> Option<String> {
    let mut units = Vec::new();
    for pair in data.get(at..)?.as_chunks::<2>().0 {
        let c = u16::from_le_bytes([pair[0], pair[1]]);
        if c == 0 {
            return (!units.is_empty()).then(|| String::from_utf16_lossy(&units));
        }
        units.push(c);
    }
    None
}
fn safe_target(text: String) -> Option<String> {
    let text = text.trim().trim_end_matches(['\\', '/']).to_owned();
    if text.is_empty() || text.chars().any(char::is_control) {
        return None;
    }
    if text.starts_with(r"\\") {
        if text.contains([':', '<', '>', '"', '|', '?', '*']) {
            return None;
        }
        unc_server(Path::new(&text))?;
        return Some(text);
    }
    let location = VirtualLocation::parse(&text)?;
    matches!(
        location.kind(),
        LocationKind::Ftp | LocationKind::Ftps | LocationKind::Sftp
    )
    .then_some(text)
}
pub fn parse_link(data: &[u8]) -> Option<String> {
    const CLSID: [u8; 16] = [1, 20, 2, 0, 0, 0, 0, 0, 192, 0, 0, 0, 0, 0, 0, 70];
    if number(data, 0)? != 76 || data.get(4..20)? != CLSID {
        return None;
    }
    let flags = number(data, 20)?;
    let mut at = 76usize;
    if flags & 1 != 0 {
        let size = u16::from_le_bytes(data.get(at..at + 2)?.try_into().ok()?) as usize;
        at = at.checked_add(2 + size)?;
    }
    if flags & 2 != 0 {
        let size = number(data, at)?;
        let info = data.get(at..at.checked_add(size)?)?;
        let header = number(info, 4)?;
        if header >= 28 && size >= header {
            let suffix = if header >= 36 {
                number(info, 32)
                    .filter(|&n| n > 0)
                    .and_then(|n| unicode(info, n))
            } else {
                None
            }
            .or_else(|| {
                number(info, 24)
                    .filter(|&n| n > 0)
                    .and_then(|n| ansi(info, n))
            })
            .unwrap_or_default();
            let network = number(info, 20)
                .filter(|&n| n > 0)
                .and_then(|n| info.get(n..))
                .and_then(|net| {
                    let net = net.get(..number(net, 0)?)?;
                    let offset = number(net, 8)?;
                    if offset > 20 {
                        number(net, 20)
                            .and_then(|n| unicode(net, n))
                            .or_else(|| ansi(net, offset))
                    } else {
                        ansi(net, offset)
                    }
                });
            let base = network.or_else(|| {
                (header >= 36)
                    .then(|| {
                        number(info, 28)
                            .filter(|&n| n > 0)
                            .and_then(|n| unicode(info, n))
                    })
                    .flatten()
                    .or_else(|| {
                        number(info, 16)
                            .filter(|&n| n > 0)
                            .and_then(|n| ansi(info, n))
                    })
            });
            if let Some(base) = base {
                let path = if suffix.is_empty() {
                    base
                } else {
                    format!(
                        "{}\\{}",
                        base.trim_end_matches('\\'),
                        suffix.trim_start_matches('\\')
                    )
                };
                if let Some(path) = safe_target(path) {
                    return Some(path);
                }
            }
        }
    }
    // URL shell links store terminated Unicode targets inside their shell IDList.
    // Reading bytes avoids activating any shell namespace or remote target.
    for prefix in ["ftp://", "ftps://", "sftp://", r"\\"] {
        let pattern: Vec<u8> = prefix.encode_utf16().flat_map(u16::to_le_bytes).collect();
        for (at, window) in data.windows(pattern.len()).enumerate() {
            if window == pattern {
                if let Some(path) = unicode(data, at).and_then(safe_target) {
                    return Some(path);
                }
            }
        }
    }
    None
}
fn ini_target(data: &[u8]) -> Option<String> {
    let text = if data.starts_with(&[255, 254]) {
        String::from_utf16_lossy(
            &data[2..]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| u16::from_le_bytes([b[0], b[1]]))
                .collect::<Vec<_>>(),
        )
    } else {
        String::from_utf8_lossy(data)
            .trim_start_matches('\u{feff}')
            .into()
    };
    text.lines().find_map(|line| {
        let (key, value) = line.trim().split_once('=')?;
        key.trim()
            .eq_ignore_ascii_case("URL")
            .then(|| safe_target(value.trim().into()))
            .flatten()
    })
}
pub fn list(root: &Path) -> io::Result<Vec<Shortcut>> {
    local(root)?;
    let entries = match fs::read_dir(root) {
        Ok(e) => e,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(e),
    };
    let mut result = Vec::new();
    for entry in entries.flatten() {
        let folder = entry.path();
        local(&folder)?;
        let metadata = fs::symlink_metadata(&folder)?;
        if !metadata.is_dir() || metadata.file_attributes() & 0x400 != 0 {
            continue;
        }
        let target = read(&folder.join("target.lnk"))
            .ok()
            .and_then(|d| parse_link(&d))
            .or_else(|| {
                read(&folder.join("desktop.ini"))
                    .ok()
                    .and_then(|d| ini_target(&d))
            });
        let name = entry.file_name().to_string_lossy().into_owned();
        let label = target
            .as_ref()
            .map_or_else(|| name.clone(), |target| format!("{name} ({target})"));
        result.push(Shortcut {
            target: target.unwrap_or_else(|| folder.to_string_lossy().into()),
            folder,
            label,
        });
    }
    result.sort_by_key(|s| s.label.to_lowercase());
    Ok(result)
}
pub fn connection_for_url(url: &str) -> Option<ConnectionInfo> {
    let location = VirtualLocation::parse(url)?;
    let (scheme, authority) = location.uri_prefix().split_once("://")?;
    let (user, server) = authority.rsplit_once('@').unwrap_or(("", authority));
    let (host, port) = server.rsplit_once(':')?;
    let mut decoded = Vec::new();
    let mut bytes = user.bytes();
    while let Some(byte) = bytes.next() {
        decoded.push(if byte == b'%' {
            (((bytes.next()? as char).to_digit(16)? * 16) + (bytes.next()? as char).to_digit(16)?)
                as u8
        } else {
            byte
        });
    }
    Some(ConnectionInfo {
        protocol: Protocol::parse(scheme)?,
        host: host.trim_matches(['[', ']']).into(),
        port: port.parse().ok()?,
        username: String::from_utf8(decoded).ok()?,
        remote_path: location.remote_path()?,
        ..Default::default()
    })
}
pub fn merge(mut mapped: Vec<Row>, shortcuts: &[Shortcut], saved: &[ConnectionInfo]) -> Vec<Row> {
    let mut hosts = std::collections::HashSet::new();
    for shortcut in shortcuts {
        let prefill = connection_for_url(&shortcut.target);
        if let Some(info) = &prefill {
            hosts.insert(info.host.to_lowercase());
        }
        let matching = prefill
            .as_ref()
            .and_then(|url| {
                saved.iter().find(|s| {
                    (s.protocol == url.protocol
                        || (matches!(s.protocol, Protocol::Ftp | Protocol::Ftps)
                            && matches!(url.protocol, Protocol::Ftp | Protocol::Ftps)))
                        && s.host.eq_ignore_ascii_case(&url.host)
                        && s.port == url.port
                })
            })
            .cloned();
        let needs_auth = prefill.is_some() && matching.is_none();
        mapped.push(Row {
            path: shortcut.target.clone().into(),
            label: shortcut.label.clone(),
            shortcut: Some(shortcut.folder.clone()),
            connection: matching,
            needs_auth,
        });
    }
    let mut saved = saved.to_vec();
    saved.sort_by(|a, b| {
        a.protocol
            .sidebar_order()
            .cmp(&b.protocol.sidebar_order())
            .then_with(|| a.name().to_lowercase().cmp(&b.name().to_lowercase()))
    });
    for info in saved {
        if info.protocol != Protocol::Smb && hosts.contains(&info.host.to_lowercase()) {
            continue;
        }
        let Ok(uri) = info.to_uri() else {
            continue;
        };
        if mapped
            .iter()
            .any(|r| normalized(&r.path.to_string_lossy()) == normalized(&uri))
        {
            continue;
        }
        mapped.push(Row {
            path: uri.into(),
            label: info.name(),
            shortcut: None,
            connection: Some(info),
            needs_auth: false,
        });
    }
    mapped
}
fn normalized(text: &str) -> String {
    text.trim_end_matches(['\\', '/']).to_lowercase()
}
fn validate_child(root: &Path, folder: &Path) -> io::Result<()> {
    local(root)?;
    local(folder)?;
    if !root.is_absolute()
        || !folder.is_absolute()
        || root
            .components()
            .chain(folder.components())
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
        || folder
            .parent()
            .is_none_or(|p| normalized(&p.to_string_lossy()) != normalized(&root.to_string_lossy()))
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "outside Network Shortcuts",
        ));
    }
    for ancestor in folder.ancestors() {
        local(ancestor)?;
        if fs::symlink_metadata(ancestor)?.file_attributes() & 0x400 != 0 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "reparse shortcut storage",
            ));
        }
    }
    Ok(())
}
fn collect_delete(path: &Path, paths: &mut Vec<PathBuf>) -> io::Result<()> {
    local(path)?;
    crate::route::write_gate(path).map_err(|_| io::Error::other("read-only shortcut"))?;
    let metadata = fs::symlink_metadata(path)?;
    if metadata.file_attributes() & 0x400 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "reparse shortcut",
        ));
    }
    if metadata.is_dir() {
        for child in fs::read_dir(path)? {
            collect_delete(&child?.path(), paths)?;
        }
    }
    paths.push(path.into());
    Ok(())
}
/// Explicit UI disconnect. Tests inject a private fixture folder and remove only
/// their own items. The entire tree is checked before clearing any attributes.
pub fn disconnect(root: &Path, folder: Option<&Path>, target: &Path) -> io::Result<bool> {
    let folder = match folder {
        Some(folder) => folder.to_owned(),
        None => match list(root)?
            .into_iter()
            .find(|s| normalized(&s.target) == normalized(&target.to_string_lossy()))
        {
            Some(s) => s.folder,
            None => return Ok(false),
        },
    };
    validate_child(root, &folder)?;
    let mut paths = Vec::new();
    collect_delete(&folder, &mut paths)?;
    for path in paths {
        validate_child(root, &folder)?;
        local(&path)?;
        crate::route::write_gate(&path).map_err(|_| io::Error::other("read-only shortcut"))?;
        let metadata = fs::symlink_metadata(&path)?;
        if metadata.file_attributes() & 0x400 != 0 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "reparse shortcut",
            ));
        }
        let text: Vec<u16> = path
            .as_os_str()
            .to_string_lossy()
            .encode_utf16()
            .chain(Some(0))
            .collect();
        let flags = metadata.file_attributes() & !(1 | 4);
        let flags = if flags == 0 { 0x80 } else { flags };
        // SAFETY: terminated validated path; clear only read-only/system bits.
        unsafe { SetFileAttributesW(PCWSTR(text.as_ptr()), FILE_FLAGS_AND_ATTRIBUTES(flags)) }
            .map_err(io::Error::other)?;
        if metadata.is_dir() {
            fs::remove_dir(&path)?;
        } else {
            fs::remove_file(&path)?;
        }
    }
    Ok(true)
}
pub fn disconnect_mapped(path: &Path) -> io::Result<()> {
    super::native::disconnect_drive(path)
}
#[cfg(test)]
mod tests;
