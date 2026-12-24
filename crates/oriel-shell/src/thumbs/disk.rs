//! Internal cache/protocol building block shared with the round-2 thumbhost.
//! Not a stable application API. Best-effort I/O; malformed entries are misses.
use super::{logic, ThumbBitmap, ThumbOutcome, ThumbRequest, ThumbSize};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{FILETIME, HANDLE};
use windows::Win32::Storage::FileSystem::{
    MoveFileExW, SetFileTime, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_WRITE_ATTRIBUTES,
    MOVEFILE_REPLACE_EXISTING,
};
use windows::Win32::System::Threading::GetCurrentThreadId;

pub type CacheKey = [u8; 20];
pub(super) const HEADER: usize = 44;
const MAX_BYTES: usize = HEADER + 1024 * 1024 * 4;
pub fn key_string(request: &ThumbRequest, size: ThumbSize) -> String {
    format!(
        "v2|{}|{}|{}|{}|SingleItem|96|1|{}",
        request
            .path
            .to_string_lossy()
            .replace('/', "\\")
            .to_lowercase(),
        request.file_size,
        request.modified,
        size.pixels(),
        u8::from(logic::cloud(request.attributes))
    )
}
pub fn cache_key(request: &ThumbRequest, size: ThumbSize) -> CacheKey {
    sha1(key_string(request, size).as_bytes())
}
/// `root\{hex[0..2]}\{hex}.thm` (prefix directory not created). Used for worker `cachePath`.
pub fn entry_path(root: &Path, key: &CacheKey) -> PathBuf {
    let name = hex(key);
    root.join(&name[..2]).join(format!("{name}.thm"))
}
pub fn hex(key: &CacheKey) -> String {
    key.iter().map(|b| format!("{b:02x}")).collect()
}

// Small SHA-1 implementation for cache filenames only (not authentication).
fn sha1(input: &[u8]) -> CacheKey {
    let mut data = input.to_vec();
    let bits = (input.len() as u64).wrapping_mul(8);
    data.push(0x80);
    while data.len() % 64 != 56 {
        data.push(0);
    }
    data.extend_from_slice(&bits.to_be_bytes());
    let mut h = [
        0x67452301u32,
        0xefcdab89,
        0x98badcfe,
        0x10325476,
        0xc3d2e1f0,
    ];
    for block in data.as_chunks::<64>().0 {
        let mut w = [0u32; 80];
        for (n, word) in block.as_chunks::<4>().0.iter().enumerate() {
            w[n] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, word) in w.into_iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | (!b & d), 0x5a827999u32),
                20..=39 => (b ^ c ^ d, 0x6ed9eba1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8f1bbcdc),
                _ => (b ^ c ^ d, 0xca62c1d6),
            };
            let next = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(word);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = next;
        }
        for (old, value) in h.iter_mut().zip([a, b, c, d, e]) {
            *old = old.wrapping_add(value);
        }
    }
    let mut out = [0; 20];
    for (chunk, word) in out.as_chunks_mut::<4>().0.iter_mut().zip(h) {
        chunk.copy_from_slice(&word.to_be_bytes());
    }
    out
}
pub fn encode(request: &ThumbRequest, size: ThumbSize, outcome: &ThumbOutcome) -> Vec<u8> {
    encode_entry(request.file_size, request.modified, size.pixels(), outcome)
}
/// Entry bytes from header values; used by the worker, which knows the request only by value.
pub fn encode_entry(
    file_size: u64,
    modified: u64,
    size_px: u32,
    outcome: &ThumbOutcome,
) -> Vec<u8> {
    let (flags, width, height, stride, pixels) = match outcome {
        ThumbOutcome::None => (1, 0, 0, 0, &[][..]),
        ThumbOutcome::Bitmap(b) => (0, b.width, b.height, b.stride, b.pixels.as_ref()),
    };
    let mut out = Vec::with_capacity(HEADER + pixels.len());
    out.extend_from_slice(b"OTH2");
    for value in [2u32, flags, width, height, stride] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out.extend_from_slice(&file_size.to_le_bytes());
    out.extend_from_slice(&modified.to_le_bytes());
    out.extend_from_slice(&size_px.to_le_bytes());
    out.extend_from_slice(pixels);
    out
}
pub fn decode(data: &[u8], request: &ThumbRequest, size: ThumbSize) -> Option<ThumbOutcome> {
    if data.len() < HEADER || data.len() > MAX_BYTES || &data[..4] != b"OTH2" {
        return None;
    }
    let u32_at = |n| Some(u32::from_le_bytes(data.get(n..n + 4)?.try_into().ok()?));
    let u64_at = |n| Some(u64::from_le_bytes(data.get(n..n + 8)?.try_into().ok()?));
    if u32_at(4)? != 2
        || u64_at(24)? != request.file_size
        || u64_at(32)? != request.modified
        || u32_at(40)? != size.pixels()
    {
        return None;
    }
    let (flags, width, height, stride) = (u32_at(8)?, u32_at(12)?, u32_at(16)?, u32_at(20)?);
    if flags == 1 {
        return (width == 0 && height == 0 && stride == 0 && data.len() == HEADER)
            .then_some(ThumbOutcome::None);
    }
    if flags != 0
        || !(1..=1024).contains(&width)
        || !(1..=1024).contains(&height)
        || stride != width * 4
        || data.len() != HEADER + (stride * height) as usize
    {
        return None;
    }
    Some(ThumbOutcome::Bitmap(ThumbBitmap {
        width,
        height,
        stride,
        pixels: data[HEADER..].into(),
    }))
}

fn wide(path: &Path) -> Option<Vec<u16>> {
    let mut s: Vec<_> = path.as_os_str().encode_wide().collect();
    if s.is_empty() || s.contains(&0) {
        return None;
    }
    s.push(0);
    Some(s)
}
// No FILE_SHARE_DELETE: holding root/prefix directory guards prevents their being
// renamed/replaced with a junction during path-based cache operations. Opening a
// reparse point itself (rather than its target) lets us reject junctions/symlinks.
fn directory_guard(path: &Path) -> Option<File> {
    let f = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES.0)
        .share_mode(3)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0 | FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(path)
        .ok()?;
    let meta = f.metadata().ok()?;
    (meta.is_dir() && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0).then_some(f)
}
pub(super) struct Cache {
    root: PathBuf,
    _guard: File,
}
impl Cache {
    pub fn open(root: PathBuf) -> Option<Self> {
        fs::create_dir_all(&root).ok()?;
        let guard = directory_guard(&root)?;
        Some(Self {
            root,
            _guard: guard,
        })
    }
    fn prefix(&self, key: &CacheKey, create: bool) -> Option<(PathBuf, File)> {
        let name = hex(key);
        let dir = self.root.join(&name[..2]);
        if create {
            fs::create_dir_all(&dir).ok()?;
        }
        let guard = directory_guard(&dir)?;
        Some((dir.join(format!("{name}.thm")), guard))
    }
    pub fn read(
        &self,
        key: &CacheKey,
        request: &ThumbRequest,
        size: ThumbSize,
    ) -> Option<ThumbOutcome> {
        let (path, _guard) = self.prefix(key, false)?;
        let mut file = OpenOptions::new()
            .read(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(&path)
            .ok()?;
        let meta = file.metadata().ok()?;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
            || !meta.is_file()
            || meta.len() > MAX_BYTES as u64
        {
            return None;
        }
        let mut bytes = Vec::with_capacity(meta.len() as usize);
        Read::by_ref(&mut file)
            .take(MAX_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        let result = decode(&bytes, request, size)?;
        // Explicit access time update: NTFS automatic access tracking is usually off.
        if let Ok(file) = OpenOptions::new()
            .access_mode(FILE_WRITE_ATTRIBUTES.0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(&path)
        {
            let ticks = now_ticks();
            let now = FILETIME {
                dwLowDateTime: ticks as u32,
                dwHighDateTime: (ticks >> 32) as u32,
            };
            // SAFETY: borrowed file handle and live FILETIME, no retained pointers.
            let _ = unsafe { SetFileTime(HANDLE(file.as_raw_handle()), None, Some(&now), None) };
            // Best-effort cache maintenance.
        }
        Some(result)
    }
    pub fn write(
        &self,
        key: &CacheKey,
        request: &ThumbRequest,
        size: ThumbSize,
        outcome: &ThumbOutcome,
    ) {
        let Some((path, _guard)) = self.prefix(key, true) else {
            return;
        };
        // SAFETY: returns this thread's numeric ID, no handle ownership.
        let tid = unsafe { GetCurrentThreadId() };
        let tmp = path.with_file_name(format!(
            "{}.tmp.{}.{tid}",
            path.file_name().unwrap_or_default().to_string_lossy(),
            std::process::id()
        ));
        write_atomic(&path, &tmp, &encode(request, size, outcome));
    }
    pub fn cleanup(&self) {
        let Ok(dirs) = fs::read_dir(&self.root) else {
            return;
        };
        let mut records = Vec::new();
        let mut prefixes = Vec::new();
        for dir in dirs.flatten() {
            let name = dir.file_name();
            let name = name.to_string_lossy();
            if !prefix_name(&name) {
                continue;
            }
            let Some(guard) = directory_guard(&dir.path()) else {
                continue;
            };
            if let Ok(files) = fs::read_dir(dir.path()) {
                for file in files.flatten() {
                    let Ok(meta) = fs::symlink_metadata(file.path()) else {
                        continue;
                    };
                    if !meta.is_file() {
                        continue;
                    }
                    records.push((
                        file.path(),
                        Record {
                            name: file.file_name().to_string_lossy().into_owned(),
                            size: meta.len(),
                            last_access: meta.last_access_time(),
                            modified: meta.last_write_time(),
                            is_reparse: meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0
                                != 0,
                        },
                    ));
                }
            }
            prefixes.push((dir.path(), guard));
        }
        let selected = select_cleanup(
            &records.iter().map(|(_, r)| r.clone()).collect::<Vec<_>>(),
            now_ticks(),
        );
        for i in selected {
            let _ = fs::remove_file(&records[i].0);
        } // Only recognized cache files, never recursive.
        for (path, guard) in prefixes {
            drop(guard);
            let _ = fs::remove_dir(path);
        } // Only empty prefix directories succeed.
    }
}
/// Writes `bytes` to `tmp` (must not exist) and atomically renames it over `path`.
/// On any failure the temporary file is removed. Returns whether `path` now holds the bytes.
pub fn write_atomic(path: &Path, tmp: &Path, bytes: &[u8]) -> bool {
    let Ok(mut file) = OpenOptions::new().write(true).create_new(true).open(tmp) else {
        return false;
    };
    let wrote = file.write_all(bytes).is_ok();
    drop(file);
    let renamed = wrote
        && match (wide(tmp), wide(path)) {
            (Some(from), Some(to)) => {
                // SAFETY: two live nul-terminated paths; MoveFileEx atomically replaces the
                // completed file on the same volume.
                unsafe {
                    MoveFileExW(
                        PCWSTR(from.as_ptr()),
                        PCWSTR(to.as_ptr()),
                        MOVEFILE_REPLACE_EXISTING,
                    )
                }
                .is_ok()
            }
            _ => false,
        };
    if !renamed {
        let _ = fs::remove_file(tmp); // Best-effort removal of our own failed write.
    }
    renamed
}
fn now_ticks() -> u64 {
    let d = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    116_444_736_000_000_000u64
        .saturating_add(d.as_secs().saturating_mul(10_000_000))
        .saturating_add(d.subsec_nanos() as u64 / 100)
}
fn lower_hex(s: &str) -> bool {
    s.bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
pub fn prefix_name(name: &str) -> bool {
    name.len() == 2 && lower_hex(name)
}
fn kind(name: &str) -> Option<bool> {
    let hash = name.get(..40)?;
    if !lower_hex(hash) {
        return None;
    }
    let suffix = name.get(40..)?;
    if suffix == ".thm" {
        Some(false)
    } else {
        suffix
            .strip_prefix(".thm.tmp.")
            .filter(|s| !s.is_empty())
            .map(|_| true)
    }
}
#[derive(Clone, Debug)]
pub struct Record {
    pub name: String,
    pub size: u64,
    pub last_access: u64,
    pub modified: u64,
    pub is_reparse: bool,
}
/// Input records are files in a validated, non-reparse two-hex prefix. Times are FILETIME ticks.
pub fn select_cleanup(records: &[Record], now: u64) -> Vec<usize> {
    const SECOND: u64 = 10_000_000;
    const CAP: u64 = 1024 * 1024 * 1024;
    let mut remove = Vec::new();
    let mut live = Vec::new();
    let mut total = 0u64;
    for (i, r) in records.iter().enumerate() {
        if r.is_reparse {
            continue;
        }
        match kind(&r.name) {
            Some(true) => {
                if now.saturating_sub(r.modified) > 3600 * SECOND {
                    remove.push(i)
                }
            }
            Some(false) => {
                if now.saturating_sub(r.last_access) > 7 * 86400 * SECOND {
                    remove.push(i)
                } else {
                    total = total.saturating_add(r.size);
                    live.push(i)
                }
            }
            None => {}
        }
    }
    live.sort_by_key(|&i| (records[i].last_access, i));
    for i in live {
        if total <= CAP {
            break;
        }
        remove.push(i);
        total = total.saturating_sub(records[i].size);
    }
    remove
}

#[cfg(test)]
mod tests {
    use super::*;
    fn request() -> ThumbRequest {
        ThumbRequest {
            key: 0,
            path: PathBuf::from("D:/Photo/Ä.JPG"),
            file_size: 123,
            modified: 456,
            attributes: 0,
            priority: super::super::ThumbPriority::Visible,
        }
    }
    #[test]
    fn key_shape_and_sha1_known_answers() {
        assert_eq!(
            key_string(&request(), ThumbSize::for_pixels(96)),
            "v2|d:\\photo\\ä.jpg|123|456|96|SingleItem|96|1|0"
        );
        for (s, want) in [
            ("", "da39a3ee5e6b4b0d3255bfef95601890afd80709"),
            ("abc", "a9993e364706816aba3e25717850c26c9cd0d89d"),
            (
                "abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq",
                "84983e441c3bd26ebaae4aa1f95129e5e54670f1",
            ),
        ] {
            assert_eq!(hex(&sha1(s.as_bytes())), want);
        }
        assert_eq!(
            hex(&sha1(&vec![b'a'; 1_000_000])),
            "34aa973cd4c4daa4f61eeb2bdbad27316534016f"
        );
        let mut cloud = request();
        cloud.attributes = 0x1000;
        assert_ne!(
            cache_key(&cloud, ThumbSize(96)),
            cache_key(&request(), ThumbSize(96))
        );
    }
    #[test]
    fn header_roundtrip_and_all_rejections() {
        let r = request();
        let size = ThumbSize(96);
        let outcome = ThumbOutcome::Bitmap(ThumbBitmap {
            width: 2,
            height: 1,
            stride: 8,
            pixels: vec![1, 2, 3, 255, 4, 5, 6, 255].into(),
        });
        let bytes = encode(&r, size, &outcome);
        assert_eq!(decode(&bytes, &r, size), Some(outcome));
        for offset in [0, 4, 8, 12, 16, 20, 24, 32, 40] {
            let mut bad = bytes.clone();
            bad[offset] ^= 0x80;
            assert!(decode(&bad, &r, size).is_none(), "offset {offset}");
        }
        for length in 0..bytes.len() {
            assert!(decode(&bytes[..length], &r, size).is_none());
        }
        let mut extra = bytes.clone();
        extra.push(0);
        assert!(decode(&extra, &r, size).is_none());
        for (offset, value) in [
            (12, 0u32),
            (12, 1025),
            (16, 0),
            (16, 1025),
            (20, u32::MAX),
            (8, 2),
        ] {
            let mut bad = bytes.clone();
            bad[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
            assert!(decode(&bad, &r, size).is_none());
        }
        let none = encode(&r, size, &ThumbOutcome::None);
        assert_eq!(decode(&none, &r, size), Some(ThumbOutcome::None));
        for offset in [8, 12, 16, 20] {
            let mut bad = none.clone();
            bad[offset] ^= 2;
            assert!(decode(&bad, &r, size).is_none());
        }
        let mut bad = none;
        bad.push(0);
        assert!(decode(&bad, &r, size).is_none());
    }
    #[test]
    fn cleanup_owns_only_exact_patterns_and_ignores_reparse_points() {
        let now = 10 * 86400 * 10_000_000;
        let name = format!("{}.thm", "a".repeat(40));
        let record = |name: String, access, modified, size, reparse| Record {
            name,
            last_access: access,
            modified,
            size,
            is_reparse: reparse,
        };
        let files = vec![
            record(name.clone(), 0, 0, 1, false),
            record(format!("{name}.tmp.1.2"), now, 0, 1, false),
            record("keep.txt".into(), 0, 0, u64::MAX, false),
            record(name.clone(), 0, 0, 1, true),
            record(name.clone(), now, now, 700 * 1024 * 1024, false),
            record(
                format!("{}.thm", "b".repeat(40)),
                now - 1,
                now,
                700 * 1024 * 1024,
                false,
            ),
            record(format!("{name}.tmp.2.3"), 0, now, 1, false),
            record(format!("{name}.bak"), 0, 0, 1, false),
            record(format!("{}.thm", "A".repeat(40)), 0, 0, 1, false),
        ];
        assert_eq!(select_cleanup(&files, now), vec![0, 1, 5]);
        for name in ["ThumbCache", "..", "AA", "a", "aaa", "g0"] {
            assert!(!prefix_name(name));
        }
        assert!(prefix_name("0f"));
    }
}
