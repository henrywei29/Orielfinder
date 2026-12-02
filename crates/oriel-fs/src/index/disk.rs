use super::*;
use std::{
    fs,
    io::{self, Write},
    os::windows::ffi::OsStrExt,
};
use windows::{
    core::PCWSTR,
    Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LoadStatus {
    Ok,
    Missing,
    Corrupt,
}
fn checksum(data: &[u8]) -> u64 {
    data.iter().fold(0xcbf29ce484222325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x100000001b3)
    })
}
fn string(out: &mut Vec<u8>, s: &str) {
    out.extend((s.len() as u32).to_le_bytes());
    out.extend(s.as_bytes());
}
fn encode(s: &IndexSnapshot) -> Vec<u8> {
    let mut out = Vec::from(*b"ORIX");
    out.extend(1u32.to_le_bytes());
    out.extend([0; 8]);
    out.extend((s.roots.len() as u32).to_le_bytes());
    for r in &s.roots {
        string(&mut out, &r.path.to_string_lossy());
        out.extend(r.entry.to_le_bytes());
        string(&mut out, &r.volume.to_string_lossy());
        out.extend(r.serial.to_le_bytes());
        out.extend(r.journal.to_le_bytes());
        out.extend(r.next.to_le_bytes());
    }
    out.extend((s.excluded.len() as u32).to_le_bytes());
    for p in &s.excluded {
        string(&mut out, &p.to_string_lossy());
    }
    out.extend((s.strings.len() as u32).to_le_bytes());
    for text in &s.strings {
        string(&mut out, text);
    }
    out.extend((s.flags.len() as u32).to_le_bytes());
    for v in &s.parent {
        out.extend(v.to_le_bytes());
    }
    for v in &s.name {
        out.extend(v.to_le_bytes());
    }
    out.extend(&s.flags);
    for v in &s.size {
        out.extend(v.to_le_bytes());
    }
    for v in &s.modified_ticks {
        out.extend(v.to_le_bytes());
    }
    out.extend((s.ids.len() as u32).to_le_bytes());
    for (id, entry) in &s.ids {
        out.extend(id.volume.to_le_bytes());
        out.extend(id.id);
        out.extend(entry.to_le_bytes());
    }
    out.extend((s.extra_attrs.len() as u32).to_le_bytes());
    for (id, attrs) in &s.extra_attrs {
        out.extend(id.to_le_bytes());
        out.extend(attrs.to_le_bytes());
    }
    let hash = checksum(&out[16..]);
    out[8..16].copy_from_slice(&hash.to_le_bytes());
    out
}
struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (v, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(v)
    }
    fn bytes<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.bytes()?))
    }
    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.bytes()?))
    }
    fn string(&mut self) -> Option<&'a str> {
        let len = self.u32()?;
        std::str::from_utf8(self.take(len as usize)?).ok()
    }
}
fn decode(bytes: &[u8]) -> Option<IndexSnapshot> {
    let mut r = Reader(bytes);
    if r.take(4)? != b"ORIX" || r.u32()? != 1 || r.u64()? != checksum(r.0) {
        return None;
    }
    let mut s = IndexSnapshot::default();
    for _ in 0..r.u32()? {
        s.roots.push(Root {
            path: r.string()?.into(),
            entry: r.u32()?,
            volume: r.string()?.into(),
            serial: r.u64()?,
            journal: r.u64()?,
            next: r.u64()? as i64,
        });
    }
    for _ in 0..r.u32()? {
        s.excluded.push(r.string()?.into());
    }
    for i in 0..r.u32()? {
        let text: Arc<str> = r.string()?.into();
        if s.intern.insert(text.clone(), NameId(i)).is_some() {
            return None;
        }
        s.strings.push(text);
    }
    let n = r.u32()? as usize;
    if n > r.0.len() / 25 {
        return None;
    }
    for i in 0..n {
        let p = r.u32()?;
        if p != ROOT && p as usize >= i {
            return None;
        }
        s.parent.push(p);
    }
    for _ in 0..n {
        let id = r.u32()?;
        if id as usize >= s.strings.len() {
            return None;
        }
        s.name.push(id);
    }
    s.flags = r.take(n)?.into();
    for _ in 0..n {
        s.size.push(r.u64()?);
    }
    for _ in 0..n {
        s.modified_ticks.push(r.u64()?);
    }
    let roots: std::collections::HashSet<_> = s.roots.iter().map(|r| r.entry).collect();
    if roots.len() != s.roots.len()
        || s.roots.iter().any(|root| {
            !root.path.is_absolute() || s.parent.get(root.entry as usize) != Some(&ROOT)
        })
    {
        return None;
    }
    for i in 0..n {
        let p = s.parent[i];
        let flags = s.flags[i];
        if flags & !(DIR | HIDDEN | DEAD | REPARSE | ARCHIVE | UNREADABLE) != 0 {
            return None;
        }
        if p == ROOT {
            if !roots.contains(&(i as u32)) || flags & !UNREADABLE != DIR {
                return None;
            }
        } else {
            let name = s.text(i);
            if s.flags[p as usize] & DIR == 0
                || matches!(name, "" | "." | "..")
                || name.contains(['\\', '/', ':', '\0'])
            {
                return None;
            }
        }
    }
    for _ in 0..r.u32()? {
        let id = FileId {
            volume: r.u64()?,
            id: r.bytes()?,
        };
        let entry = r.u32()?;
        if s.flags.get(entry as usize)? & DIR == 0 || s.ids.insert(id, entry).is_some() {
            return None;
        }
    }
    for _ in 0..r.u32()? {
        let id = r.u32()?;
        let attrs = r.u32()?;
        if id as usize >= n || s.extra_attrs.insert(id, attrs).is_some() {
            return None;
        }
    }
    if !r.0.is_empty() {
        return None;
    }
    s.reindex();
    Some(s)
}
pub(super) fn load(path: &Path) -> (LoadStatus, Option<IndexSnapshot>, usize) {
    match fs::read(path) {
        Ok(b) => match decode(&b) {
            Some(s) => (LoadStatus::Ok, Some(s), b.len()),
            None => (LoadStatus::Corrupt, None, b.len()),
        },
        Err(e) if e.kind() == io::ErrorKind::NotFound => (LoadStatus::Missing, None, 0),
        Err(_) => (LoadStatus::Corrupt, None, 0),
    }
}
pub(super) fn save(path: &Path, s: &IndexSnapshot) -> io::Result<usize> {
    let bytes = encode(s);
    let tmp = path.with_extension("tmp");
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut f = fs::File::create(&tmp)?;
    f.write_all(&bytes)?;
    f.sync_all()?;
    drop(f);
    let wide = |p: &Path| {
        p.as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect::<Vec<_>>()
    };
    let (from, to) = (wide(&tmp), wide(path));
    // SAFETY: both paths are live NUL-terminated sibling filenames for this synchronous call.
    unsafe {
        MoveFileExW(
            PCWSTR(from.as_ptr()),
            PCWSTR(to.as_ptr()),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    }?;
    Ok(bytes.len())
}
