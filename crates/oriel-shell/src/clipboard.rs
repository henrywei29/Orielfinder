//! OLE clipboard (M4.3, prd decision 7): file lists as a Shell data object +
//! `Preferred DropEffect`, read back as `CF_HDROP`, plain text for "copy as path",
//! and virtual files (`FileGroupDescriptorW` + `FileContents`, RDP / Outlook).
//! Every call runs on the calling thread, which this module initialises for OLE
//! itself (callers use short-lived worker threads, never the UI thread for reads).
use std::{
    ffi::c_void,
    os::windows::ffi::OsStrExt,
    path::{Component, Path, PathBuf},
};
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{HANDLE, HGLOBAL, HWND},
        System::{
            Com::{
                CoTaskMemFree, IDataObject, IStream, DVASPECT_CONTENT, FORMATETC, STGMEDIUM, TYMED,
                TYMED_HGLOBAL, TYMED_ISTORAGE, TYMED_ISTREAM,
            },
            DataExchange::{
                CloseClipboard, EmptyClipboard, GetClipboardSequenceNumber,
                IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW,
                SetClipboardData,
            },
            Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE},
            Ole::{
                OleFlushClipboard, OleGetClipboard, OleInitialize, OleSetClipboard,
                OleUninitialize, ReleaseStgMedium, CF_HDROP, CF_UNICODETEXT,
            },
        },
        UI::Shell::{
            BHID_DataObject, Common::ITEMIDLIST, DragQueryFileW, IShellItemArray,
            SHCreateShellItemArrayFromIDLists, SHParseDisplayName, CFSTR_FILECONTENTS,
            CFSTR_FILEDESCRIPTORA, CFSTR_FILEDESCRIPTORW, CFSTR_PREFERREDDROPEFFECT,
            FILEDESCRIPTORA, FILEDESCRIPTORW, HDROP,
        },
    },
};

#[path = "clipboard_archive.rs"]
pub(crate) mod archive;

pub const DROPEFFECT_COPY: u32 = 1;
pub const DROPEFFECT_MOVE: u32 = 2;
pub const DROPEFFECT_LINK: u32 = 4;

/// OLE on this thread for the guard's lifetime (`OleInitialize` is reference counted).
pub(crate) struct Ole;
impl Ole {
    pub(crate) fn new() -> windows::core::Result<Self> {
        // SAFETY: balanced by Drop on the same thread; no interface outlives it.
        unsafe { OleInitialize(None)? };
        Ok(Self)
    }
}
impl Drop for Ole {
    fn drop(&mut self) {
        // SAFETY: paired with the successful OleInitialize above.
        unsafe { OleUninitialize() };
    }
}

pub(crate) fn format(name: PCWSTR) -> u16 {
    // SAFETY: static NUL-terminated format name.
    unsafe { RegisterClipboardFormatW(name) as u16 }
}
pub(crate) fn etc(cf: u16, tymed: TYMED, lindex: i32) -> FORMATETC {
    FORMATETC {
        cfFormat: cf,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex,
        tymed: tymed.0 as u32,
    }
}
pub(crate) fn hglobal_with(bytes: &[u8]) -> windows::core::Result<HGLOBAL> {
    // SAFETY: fresh movable allocation of the exact size, filled while locked.
    unsafe {
        let h = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1))?;
        let p = GlobalLock(h);
        if p.is_null() {
            return Err(windows::core::Error::from_win32());
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), p.cast::<u8>(), bytes.len());
        let _ = GlobalUnlock(h);
        Ok(h)
    }
}
pub(crate) fn set_dword(data: &IDataObject, name: PCWSTR, value: u32) -> windows::core::Result<()> {
    set_bytes(data, format(name), &value.to_le_bytes())
}
pub(crate) fn set_bytes(data: &IDataObject, cf: u16, bytes: &[u8]) -> windows::core::Result<()> {
    let h = hglobal_with(bytes)?;
    let medium = STGMEDIUM {
        tymed: TYMED_HGLOBAL.0 as u32,
        u: windows::Win32::System::Com::STGMEDIUM_0 { hGlobal: h },
        pUnkForRelease: std::mem::ManuallyDrop::new(None),
    };
    // SAFETY: fRelease = TRUE hands the HGLOBAL to the data object.
    let result = unsafe { data.SetData(&etc(cf, TYMED_HGLOBAL, -1), &medium, true) };
    if result.is_err() {
        // SAFETY: ownership transfers only on successful SetData.
        unsafe { ReleaseStgMedium(&mut { medium }) };
    }
    result
}
/// Bytes of an HGLOBAL medium (copied), then the medium is released.
pub(crate) fn medium_bytes(mut medium: STGMEDIUM) -> Vec<u8> {
    // SAFETY: HGLOBAL medium returned by GetData; locked only while copying, released once.
    unsafe {
        let h = medium.u.hGlobal;
        let size = GlobalSize(h);
        let p = GlobalLock(h);
        let out = if p.is_null() {
            vec![]
        } else {
            std::slice::from_raw_parts(p.cast::<u8>(), size).to_vec()
        };
        let _ = GlobalUnlock(h);
        ReleaseStgMedium(&mut medium);
        out
    }
}
fn dword(data: &IDataObject, name: PCWSTR) -> Option<u32> {
    // SAFETY: owned medium handled by `medium_bytes`.
    let medium = unsafe { data.GetData(&etc(format(name), TYMED_HGLOBAL, -1)) }.ok()?;
    parse_dword(&medium_bytes(medium))
}
/// `Preferred DropEffect`: a little-endian DWORD; anything shorter is absent.
pub fn parse_dword(bytes: &[u8]) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?))
}
/// Cut when the source prefers MOVE (2); copy (1, 5 = COPY | LINK) or missing → copy.
pub fn is_cut(preferred: Option<u32>) -> bool {
    preferred.is_some_and(|e| e & DROPEFFECT_MOVE != 0 && e & DROPEFFECT_COPY == 0)
}

fn absolute_pidl(path: &Path) -> windows::core::Result<*mut ITEMIDLIST> {
    let full = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    let wide: Vec<u16> = full
        .as_os_str()
        .encode_wide()
        .map(|c| if c == 47 { 92 } else { c })
        .chain(Some(0))
        .collect();
    let mut pidl = std::ptr::null_mut();
    // SAFETY: NUL-terminated input; the caller frees the PIDL with CoTaskMemFree.
    unsafe { SHParseDisplayName(PCWSTR(wide.as_ptr()), None, &mut pidl, 0, None)? };
    Ok(pidl)
}
/// The Shell data object for `paths` (any parents): `CF_HDROP`, Shell ID lists, …
pub fn data_object(paths: &[PathBuf]) -> windows::core::Result<IDataObject> {
    let mut pidls = Vec::with_capacity(paths.len());
    let result = (|| {
        for p in paths {
            pidls.push(absolute_pidl(p)?);
        }
        let list: Vec<*const ITEMIDLIST> = pidls.iter().map(|p| p.cast_const()).collect();
        // SAFETY: absolute PIDLs alive for the call; the array copies them.
        unsafe {
            let array: IShellItemArray = SHCreateShellItemArrayFromIDLists(&list)?;
            array.BindToHandler(None, &BHID_DataObject)
        }
    })();
    for p in pidls {
        // SAFETY: each PIDL came from SHParseDisplayName and is freed once.
        unsafe { CoTaskMemFree(Some(p as *const c_void)) };
    }
    result
}

/// Puts `paths` on the clipboard (copy: effect 5, cut: 2), without a text format,
/// flushed right away (content survives exit / crash). Returns the clipboard
/// sequence number after the write, so the UI can recognise its own update.
pub fn set_files(paths: &[PathBuf], cut: bool) -> windows::core::Result<u32> {
    set_files_checked(paths, cut, || true)
}
pub fn set_files_checked(
    paths: &[PathBuf],
    cut: bool,
    current: impl Fn() -> bool,
) -> windows::core::Result<u32> {
    let _ole = Ole::new()?;
    let data = data_object(paths)?;
    set_dword(
        &data,
        CFSTR_PREFERREDDROPEFFECT,
        if cut {
            DROPEFFECT_MOVE
        } else {
            DROPEFFECT_COPY | DROPEFFECT_LINK
        },
    )?;
    // Serialize the publish step across worker STAs. A newer request that arrived
    // during PIDL construction or while waiting for the previous flush wins.
    static PUBLISH: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _publish = PUBLISH.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: OLE initialised on this thread; the data object is ours.
    unsafe {
        if !current() {
            return Err(windows::Win32::Foundation::E_ABORT.into());
        }
        OleSetClipboard(&data)?;
        OleFlushClipboard()?;
        Ok(GetClipboardSequenceNumber())
    }
}

/// Plain UTF-16 text (Ctrl+Shift+C). `owner` may be null.
pub fn set_text(owner: isize, text: &str) -> windows::core::Result<u32> {
    let wide: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
    let bytes: Vec<u8> = wide.iter().flat_map(|u| u.to_le_bytes()).collect();
    // SAFETY: the clipboard is opened, emptied, filled and closed in one sequence;
    // on SetClipboardData success the system owns the HGLOBAL.
    unsafe {
        OpenClipboard(HWND(owner as *mut c_void))?;
        let result = (|| {
            EmptyClipboard()?;
            let h = hglobal_with(&bytes)?;
            SetClipboardData(CF_UNICODETEXT.0 as u32, HANDLE(h.0))?;
            Ok(())
        })();
        let _ = CloseClipboard();
        result.map(|()| GetClipboardSequenceNumber())
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Links(pub String);

impl std::fmt::Debug for Links {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Links(..)")
    }
}

pub(crate) fn unicode_text(data: &IDataObject) -> Option<String> {
    // SAFETY: GetData returns an owned HGLOBAL. medium_bytes releases it.
    let medium = unsafe {
        data.GetData(&etc(CF_UNICODETEXT.0, TYMED_HGLOBAL, -1))
            .ok()?
    };
    let bytes = medium_bytes(medium);
    let units: Vec<_> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .copied()
        .map(u16::from_le_bytes)
        .take_while(|&u| u != 0)
        .collect();
    String::from_utf16(&units).ok()
}

pub(crate) fn link_text(text: &str) -> bool {
    !text.trim().is_empty()
        && text.encode_utf16().count() < 32000
        && text
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .all(|line| {
                line.split_once("://").is_some_and(|(scheme, _)| {
                    scheme.len() > 1
                        && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
                        && scheme
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || b"+.-".contains(&c))
                })
            })
}

#[test]
fn downloader_link_text_excludes_paths_and_debug_redacts_queries() {
    let link = format!("{}://portal.test/sample?private", "https");
    assert!(link_text(&link));
    assert!(!link_text(r"D:\Sample"));
    assert!(!link_text(&format!("{link}\nnotes")));
    assert!(!format!("{:?}", Links(link)).contains("private"));
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Contents {
    Links(Links),
    Files {
        paths: Vec<PathBuf>,
        cut: bool,
    },
    /// Only `FileGroupDescriptorW` + `FileContents` (paste writes them as files).
    Virtual,
    Nothing,
}
/// The `CF_HDROP` paths of a data object (empty when it has none). Any thread with
/// OLE initialised; the medium is released before returning.
pub(crate) fn hdrop_paths(data: &IDataObject) -> Vec<PathBuf> {
    // SAFETY: the HGLOBAL medium returned by GetData is only read through
    // DragQueryFileW with exact buffer sizes and released once.
    unsafe {
        let Ok(mut medium) = data.GetData(&etc(CF_HDROP.0, TYMED_HGLOBAL, -1)) else {
            return vec![];
        };
        let drop = HDROP(medium.u.hGlobal.0);
        let count = DragQueryFileW(drop, u32::MAX, None);
        let mut paths = Vec::with_capacity(count as usize);
        for i in 0..count {
            let len = DragQueryFileW(drop, i, None) as usize;
            let mut buf = vec![0u16; len + 1];
            let got = DragQueryFileW(drop, i, Some(&mut buf)) as usize;
            buf.truncate(got);
            if !buf.is_empty() {
                paths.push(PathBuf::from(String::from_utf16_lossy(&buf)));
            }
        }
        ReleaseStgMedium(&mut medium);
        paths
    }
}
/// Reads the clipboard on this (worker) thread.
pub fn read() -> windows::core::Result<Contents> {
    let _ole = Ole::new()?;
    // SAFETY: OLE initialised; mediums are released by the helpers.
    unsafe {
        let data = OleGetClipboard()?;
        let paths = hdrop_paths(&data);
        if !paths.is_empty() {
            let cut = is_cut(dword(&data, CFSTR_PREFERREDDROPEFFECT));
            return Ok(Contents::Files { paths, cut });
        }
        if [CFSTR_FILEDESCRIPTORW, CFSTR_FILEDESCRIPTORA]
            .into_iter()
            .any(|name| {
                let cf = format(name);
                data.QueryGetData(&etc(cf, TYMED_HGLOBAL, -1)).is_ok()
                    || IsClipboardFormatAvailable(u32::from(cf)).is_ok()
            })
        {
            return Ok(Contents::Virtual);
        }
        if let Some(text) = unicode_text(&data).filter(|text| link_text(text)) {
            return Ok(Contents::Links(Links(text)));
        }
        Ok(Contents::Nothing)
    }
}
/// After pasting a cut that **we** move: empty the clipboard if it still holds that
/// cut (a cut pastes once; Explorer drops its cut ghosting). Nothing is written back
/// to the source: the Shell's data object (Explorer's cut, `SHCreateDataObject`)
/// **deletes its files itself** as soon as `CFSTR_PASTESUCCEEDED` = MOVE is set on a
/// cut, whatever `CFSTR_PERFORMEDDROPEFFECT` says (measured, `tests/dragdrop.rs`) —
/// sent at job start that deleted items the conflict dialog later skipped, and it
/// races our own move. Our job moves (or keeps) every item; the source only has to
/// forget the cut, which an emptied clipboard does.
pub fn finish_cut_paste(sequence: u32) -> windows::core::Result<()> {
    let _ole = Ole::new()?;
    // SAFETY: OLE initialised on this thread; only our own clipboard check + clear.
    unsafe {
        if GetClipboardSequenceNumber() == sequence {
            OleSetClipboard(None)?;
        }
    }
    Ok(())
}
pub fn has_text() -> bool {
    // SAFETY: format query only. Text is read on paste by the clipboard worker.
    unsafe { IsClipboardFormatAvailable(u32::from(CF_UNICODETEXT.0)).is_ok() }
}

fn data_has_links(data: &IDataObject) -> bool {
    unicode_text(data).is_some_and(|text| link_text(&text))
}

/// Whether the clipboard still is at `expected` and holds only links. Blocks until its
/// owner hands over the text, so call it on a worker. The text itself is not kept.
pub fn has_links_at(expected: u32) -> bool {
    let Ok(_ole) = Ole::new() else { return false };
    // SAFETY: OLE stays initialized on this thread until the data object is released.
    let found = unsafe { OleGetClipboard() }.is_ok_and(|data| data_has_links(&data));
    found && sequence() == expected
}

/// A cheap format query for CF_HDROP or virtual files. No data is read.
pub fn has_files() -> bool {
    // SAFETY: plain queries of the clipboard's format list; the name is a static
    // terminated string.
    unsafe {
        IsClipboardFormatAvailable(u32::from(CF_HDROP.0)).is_ok()
            || IsClipboardFormatAvailable(RegisterClipboardFormatW(CFSTR_FILEDESCRIPTORW)).is_ok()
            || IsClipboardFormatAvailable(RegisterClipboardFormatW(CFSTR_FILEDESCRIPTORA)).is_ok()
    }
}
pub fn sequence() -> u32 {
    // SAFETY: plain query.
    unsafe { GetClipboardSequenceNumber() }
}

/// One virtual file: its descriptor name (relative, may contain `\`) and flags.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Descriptor {
    pub name: String,
    pub directory: bool,
    pub size: Option<u64>,
}
/// Parses a `FILEGROUPDESCRIPTORW` HGLOBAL (count + packed descriptors).
pub fn parse_descriptors(bytes: &[u8]) -> Vec<Descriptor> {
    descriptor_group(bytes, true)
}
fn descriptor_group(bytes: &[u8], wide: bool) -> Vec<Descriptor> {
    use windows::Win32::Globalization::{MultiByteToWideChar, CP_ACP, MB_ERR_INVALID_CHARS};
    let Some(count) = parse_dword(bytes) else {
        return vec![];
    };
    let size = if wide {
        size_of::<FILEDESCRIPTORW>()
    } else {
        size_of::<FILEDESCRIPTORA>()
    };
    if count as usize > (bytes.len() - 4) / size {
        return vec![];
    }
    bytes[4..]
        .chunks_exact(size)
        .take(count as usize)
        .map(|raw| {
            // Both packed descriptors have the same fixed prefix, followed by MAX_PATH characters.
            // SAFETY: the slice contains at least a full FILEDESCRIPTORA, with no alignment requirement.
            let d: FILEDESCRIPTORA = unsafe { std::ptr::read_unaligned(raw.as_ptr().cast()) };
            let tail = &raw[std::mem::offset_of!(FILEDESCRIPTORA, cFileName)..];
            let name = if wide {
                let units: Vec<_> = tail
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|u| u16::from_le_bytes([u[0], u[1]]))
                    .take_while(|&u| u != 0)
                    .collect();
                String::from_utf16_lossy(&units)
            } else {
                let bytes = tail.split(|&b| b == 0).next()?;
                let mut units = [0u16; 260];
                // SAFETY: bounded input and output slices, converted with the system ANSI code page.
                let n = unsafe {
                    MultiByteToWideChar(CP_ACP, MB_ERR_INVALID_CHARS, bytes, Some(&mut units))
                };
                if n == 0 && !bytes.is_empty() {
                    return None;
                }
                String::from_utf16_lossy(&units[..n as usize])
            };
            const FD_FILESIZE: u32 = 0x40;
            Some(Descriptor {
                name,
                directory: d.dwFileAttributes & 0x10 != 0,
                size: (d.dwFlags & FD_FILESIZE != 0)
                    .then(|| (u64::from(d.nFileSizeHigh) << 32) | u64::from(d.nFileSizeLow)),
            })
        })
        .collect::<Option<Vec<_>>>()
        .unwrap_or_default()
}
/// Safe relative path of a descriptor below `dest` (anti traversal): `/` → `\`,
/// no drive / root / `..` / `.`; empty names become `unnamed_{i}`.
pub fn safe_relative(name: &str, index: usize) -> Option<PathBuf> {
    let name = name.replace('/', "\\");
    let name = if name.trim().is_empty() {
        format!("unnamed_{index}")
    } else {
        name
    };
    let mut out = PathBuf::new();
    for c in Path::new(&name).components() {
        match c {
            Component::Normal(part) => {
                if !oriel_core::location::safe_relative_path(part.to_str()?) {
                    return None;
                }
                out.push(part);
            }
            Component::CurDir => {}
            _ => return None,
        }
    }
    (!out.as_os_str().is_empty()).then_some(out)
}
/// `name (1).ext`, `name (2).ext`… until nothing exists there.
pub fn unique_file(path: &Path) -> PathBuf {
    if !path.exists() {
        return path.to_owned();
    }
    let parent = path.parent().unwrap_or(Path::new(""));
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    (1..u32::MAX)
        .map(|n| parent.join(format!("{stem} ({n}){ext}")))
        .find(|p| !p.exists())
        .unwrap_or_else(|| path.to_owned())
}

// Outlook messages may expose only IStorage. Strict sources reject combined masks.
// -1 is unambiguous only for a single descriptor.
fn request_contents<T, E>(
    index: i32,
    single: bool,
    mut get: impl FnMut(TYMED, i32) -> Result<T, E>,
) -> Result<T, E> {
    let mut request = |i| {
        get(TYMED_ISTREAM, i)
            .or_else(|_| get(TYMED_HGLOBAL, i))
            .or_else(|_| get(TYMED_ISTORAGE, i))
            .or_else(|_| get(TYMED(TYMED_ISTREAM.0 | TYMED_HGLOBAL.0), i))
    };
    request(index).or_else(|e| if single { request(-1) } else { Err(e) })
}

fn save_message(
    source: &windows::Win32::System::Com::StructuredStorage::IStorage,
    target: &Path,
    created: &mut bool,
) -> windows::core::Result<()> {
    use windows::Win32::System::Com::{
        StructuredStorage::StgCreateDocfile, STATFLAG_NONAME, STATSTG, STGM_FAILIFTHERE,
        STGM_READWRITE, STGM_SHARE_EXCLUSIVE,
    };
    let name = windows::core::HSTRING::from(target.as_os_str());
    let mut stat = STATSTG::default();
    // SAFETY: live source and destination on this OLE worker. NONAME allocates no string.
    // Never replace an existing file even if another writer won the name race.
    unsafe {
        source.Stat(&mut stat, STATFLAG_NONAME.0 as u32)?;
        let out = StgCreateDocfile(
            &name,
            STGM_FAILIFTHERE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE,
            0,
        )?;
        *created = true;
        source.CopyTo(None, None, &out)?;
        out.SetClass(&stat.clsid)?;
        out.SetStateBits(stat.grfStateBits, u32::MAX)?;
        out.Commit(0)
    }
}

fn descriptors(data: &IDataObject) -> Result<Vec<Descriptor>, String> {
    for (name, wide) in [
        (CFSTR_FILEDESCRIPTORW, true),
        (CFSTR_FILEDESCRIPTORA, false),
    ] {
        // SAFETY: OLE is active and the returned medium is consumed exactly once.
        if let Ok(mut medium) = unsafe { data.GetData(&etc(format(name), TYMED_HGLOBAL, -1)) } {
            if medium.tymed != TYMED_HGLOBAL.0 as u32 {
                // SAFETY: discard a nonconforming medium without reading its union.
                unsafe { ReleaseStgMedium(&mut medium) };
                continue;
            }
            let items = descriptor_group(&medium_bytes(medium), wide);
            if !items.is_empty() {
                return Ok(items);
            }
        }
    }
    Err("missing or invalid virtual file descriptors".into())
}

/// Created paths (folders first) and per-file failures of a virtual-file paste.
pub type VirtualPaste = (Vec<PathBuf>, Vec<(PathBuf, String)>);
/// Writes the clipboard's virtual files below `dest` (on this worker thread).
/// Returns every created path (folders first). A failing file is removed and the
/// paste goes on; cancel removes the partial file and stops.
pub fn paste_virtual(
    dest: &Path,
    progress: &mut dyn FnMut(&Path, u64),
    cancel: &dyn Fn() -> bool,
) -> Result<VirtualPaste, String> {
    let _ole = Ole::new().map_err(|e| e.message())?;
    // SAFETY: OLE initialised; every medium is released by its helper / below.
    let data = unsafe { OleGetClipboard() }.map_err(|e| e.message())?;
    let descriptors = descriptors(&data)?;
    let contents = format(CFSTR_FILECONTENTS);
    paste_descriptors(
        dest,
        &descriptors,
        |tymed, index| {
            // SAFETY: OLE worker owns data, each returned medium is released by paste_descriptors.
            unsafe { data.GetData(&etc(contents, tymed, index)) }
        },
        progress,
        cancel,
    )
}

fn paste_descriptors(
    dest: &Path,
    descriptors: &[Descriptor],
    mut get: impl FnMut(TYMED, i32) -> windows::core::Result<STGMEDIUM>,
    progress: &mut dyn FnMut(&Path, u64),
    cancel: &dyn Fn() -> bool,
) -> Result<VirtualPaste, String> {
    let mut created = vec![];
    let mut failed = vec![];
    let mut done: u64 = 0;
    for (i, d) in descriptors.iter().enumerate() {
        if cancel() {
            break;
        }
        let Some(rel) = safe_relative(&d.name, i) else {
            failed.push((PathBuf::from(&d.name), "unsafe name".into()));
            continue;
        };
        let target = dest.join(&rel);
        // Nested descriptors may point through an existing junction below the paste folder.
        use std::os::windows::fs::MetadataExt;
        if rel
            .ancestors()
            .take_while(|p| !p.as_os_str().is_empty())
            .any(|p| {
                std::fs::symlink_metadata(dest.join(p))
                    .is_ok_and(|m| m.file_attributes() & 0x400 != 0)
            })
        {
            failed.push((target, "reparse point in virtual file path".into()));
            continue;
        }
        if d.directory {
            if !target.exists() {
                if let Err(e) = std::fs::create_dir_all(&target) {
                    failed.push((target, e.to_string()));
                    continue;
                }
                created.push(target);
            }
            continue;
        }
        if let Some(parent) = target.parent() {
            if !parent.exists() {
                if let Err(e) = std::fs::create_dir_all(parent) {
                    failed.push((target, e.to_string()));
                    continue;
                }
                created.push(parent.to_owned());
            }
        }
        let target = unique_file(&target);
        let limit = d.size.map(|s| s.saturating_mul(3).max(10 << 30));
        let mut created_here = false;
        let written = request_contents(i as i32, descriptors.len() == 1, &mut get)
            .map_err(|e| e.message())
            .and_then(|mut medium| {
                let result = (|| -> Result<(), String> {
                    if cancel() {
                        return Err("cancelled".into());
                    }
                    if medium.tymed == TYMED_ISTORAGE.0 as u32 {
                        // SAFETY: selected IStorage field, borrowed until ReleaseStgMedium below.
                        let storage = unsafe { &*medium.u.pstg };
                        save_message(
                            storage.as_ref().ok_or("no storage")?,
                            &target,
                            &mut created_here,
                        )
                        .map_err(|e| e.message())?;
                        if cancel() {
                            return Err("cancelled".into());
                        }
                        return Ok(());
                    }
                    if medium.tymed != TYMED_ISTREAM.0 as u32
                        && medium.tymed != TYMED_HGLOBAL.0 as u32
                    {
                        return Err("unsupported FileContents medium".into());
                    }
                    let mut file = std::fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(&target)
                        .map_err(|e| e.to_string())?;
                    created_here = true;
                    if medium.tymed == TYMED_ISTREAM.0 as u32 {
                        // SAFETY: ISTREAM medium; the stream reference lives in the medium.
                        let stream: Option<IStream> = unsafe { (*medium.u.pstm).clone() };
                        copy_stream(
                            stream.as_ref(),
                            &mut file,
                            limit,
                            &target,
                            &mut done,
                            progress,
                            cancel,
                        )
                        .map(|_| ())
                    } else {
                        // SAFETY: HGLOBAL medium; bytes copied before release below.
                        let h = unsafe { medium.u.hGlobal };
                        // SAFETY: this HGLOBAL is held by the medium throughout the bounded copy.
                        let bytes = unsafe {
                            let p = GlobalLock(h);
                            let size = d
                                .size
                                .map_or(GlobalSize(h), |s| (s as usize).min(GlobalSize(h)));
                            if p.is_null() {
                                return if size == 0 && d.size.unwrap_or(0) == 0 {
                                    Ok(())
                                } else {
                                    Err("cannot lock FileContents".into())
                                };
                            }
                            let v = std::slice::from_raw_parts(p.cast::<u8>(), size).to_vec();
                            let _ = GlobalUnlock(h);
                            v
                        };
                        use std::io::Write;
                        file.write_all(&bytes).map_err(|e| e.to_string())?;
                        done += bytes.len() as u64;
                        progress(&target, done);
                        Ok(())
                    }
                })();
                // SAFETY: release exactly once.
                unsafe { ReleaseStgMedium(&mut medium) };
                result
            });
        match written {
            Ok(_) => created.push(target),
            Err(e) => {
                if created_here {
                    let _ = std::fs::remove_file(&target);
                }
                if cancel() {
                    break;
                }
                failed.push((target, e));
            }
        }
    }
    Ok((created, failed))
}
fn copy_stream(
    stream: Option<&IStream>,
    file: &mut std::fs::File,
    limit: Option<u64>,
    target: &Path,
    done: &mut u64,
    progress: &mut dyn FnMut(&Path, u64),
    cancel: &dyn Fn() -> bool,
) -> Result<u64, String> {
    use std::io::Write;
    let stream = stream.ok_or("no stream")?;
    let mut buf = vec![0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        if cancel() {
            return Err("cancelled".into());
        }
        let mut read = 0u32;
        // SAFETY: writable buffer of the given length; `read` receives the count.
        let hr = unsafe { stream.Read(buf.as_mut_ptr().cast(), buf.len() as u32, Some(&mut read)) };
        if hr.is_err() {
            return Err(format!("{:#x}", hr.0));
        }
        if read == 0 {
            return Ok(total);
        }
        file.write_all(&buf[..read as usize])
            .map_err(|e| e.to_string())?;
        total += u64::from(read);
        *done += u64::from(read);
        progress(target, *done);
        if limit.is_some_and(|l| total > l) {
            return Err("larger than announced".into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn s2_outlook_strict_contents_media_and_indices() {
        use windows::Win32::System::Com::TYMED_ISTORAGE;
        for medium in [TYMED_ISTREAM, TYMED_HGLOBAL, TYMED_ISTORAGE] {
            for (index, single, expected) in [(2, false, 2), (0, true, 0), (0, true, -1)] {
                let result = request_contents(index, single, |tymed, i| {
                    if tymed == medium && i == expected {
                        Ok(i)
                    } else {
                        Err(())
                    }
                });
                assert_eq!(result, Ok(expected), "{medium:?}");
            }
        }
        assert!(request_contents(1, false, |_, i| if i == -1 { Ok(()) } else { Err(()) }).is_err());
    }

    #[test]
    fn s2_virtual_paths_reject_streams_and_devices() {
        for name in ["a.txt:stream", ".. /outside", "NUL.msg", r"folder\COM1.txt"] {
            assert!(safe_relative(name, 0).is_none(), "{name}");
        }
    }

    #[test]
    fn s2_virtual_paste_round_trip_stream_global_storage_and_collision() {
        use std::mem::ManuallyDrop;
        use windows::Win32::System::Com::{
            StructuredStorage::*, STGMEDIUM_0, STGM_CREATE, STGM_READWRITE, STGM_SHARE_EXCLUSIVE,
        };
        let _ole = Ole::new().unwrap();
        let root = oriel_core::test_root::create(&oriel_core::test_root::runs("s2"), "virtual");
        std::fs::write(root.join("sample.msg"), b"existing").unwrap();
        let descriptors = ["a.txt", "b.txt", "sample.msg"].map(|name| Descriptor {
            name: name.into(),
            size: Some(3),
            directory: false,
        });
        let mode = STGM_READWRITE | STGM_SHARE_EXCLUSIVE;
        let get = |tymed: TYMED, i| {
            // SAFETY: test-only fresh OLE media, each transferred exactly once to the paste worker.
            let u = unsafe {
                match (i, tymed) {
                    (0, TYMED_ISTREAM) => STGMEDIUM_0 {
                        pstm: ManuallyDrop::new(Some(CreateStreamOnHGlobal(
                            hglobal_with(b"abc")?,
                            true,
                        )?)),
                    },
                    (1, TYMED_HGLOBAL) => STGMEDIUM_0 {
                        hGlobal: hglobal_with(b"xyz")?,
                    },
                    (2, TYMED_ISTORAGE) => {
                        let bytes = CreateILockBytesOnHGlobal(HGLOBAL::default(), true)?;
                        let storage = StgCreateDocfileOnILockBytes(&bytes, mode | STGM_CREATE, 0)?;
                        let stream = storage.CreateStream(windows::core::w!("body"), mode, 0, 0)?;
                        stream.Write(b"msg".as_ptr().cast(), 3, None).ok()?;
                        drop(stream);
                        storage.Commit(0)?;
                        STGMEDIUM_0 {
                            pstg: ManuallyDrop::new(Some(storage)),
                        }
                    }
                    _ => return Err(windows::Win32::Foundation::DV_E_TYMED.into()),
                }
            };
            Ok(STGMEDIUM {
                tymed: tymed.0 as u32,
                u,
                pUnkForRelease: ManuallyDrop::new(None),
            })
        };
        let (created, failed) =
            paste_descriptors(&root, &descriptors, get, &mut |_, _| {}, &|| false).unwrap();
        assert!(failed.is_empty(), "{failed:?}");
        assert_eq!(created.len(), 3);
        assert_eq!(&std::fs::read(&created[0]).unwrap()[..3], b"abc");
        assert_eq!(std::fs::read(&created[1]).unwrap(), b"xyz");
        assert_eq!(std::fs::read(root.join("sample.msg")).unwrap(), b"existing");
        assert_eq!(created[2], root.join("sample (1).msg"));
        // SAFETY: open the new compound file on the same STA, reading three bytes into a live buffer.
        unsafe {
            let storage = StgOpenStorage(
                &windows::core::HSTRING::from(created[2].as_os_str()),
                None,
                mode,
                None,
                0,
            )
            .unwrap();
            let stream = storage
                .OpenStream(windows::core::w!("body"), None, mode, 0)
                .unwrap();
            let mut bytes = [0u8; 3];
            stream
                .Read(bytes.as_mut_ptr().cast(), 3, None)
                .ok()
                .unwrap();
            assert_eq!(&bytes, b"msg");
        }
    }

    #[test]
    fn s2_ansi_descriptor_group() {
        let mut b = vec![0; 4 + size_of::<FILEDESCRIPTORA>()];
        b[0] = 1;
        let start = 4 + std::mem::offset_of!(FILEDESCRIPTORA, cFileName);
        b[start..start + 5].copy_from_slice(b"a.msg");
        assert_eq!(descriptor_group(&b, false)[0].name, "a.msg");
        assert!(parse_descriptors(&b).is_empty());
    }

    #[test]
    fn preferred_effect_parsing() {
        assert_eq!(parse_dword(&[2, 0, 0, 0]), Some(2));
        assert_eq!(parse_dword(&[5, 0, 0, 0, 9]), Some(5));
        assert_eq!(parse_dword(&[1, 0]), None);
        assert!(is_cut(Some(2)));
        assert!(!is_cut(Some(5)));
        assert!(!is_cut(Some(1)));
        assert!(
            !is_cut(Some(3)),
            "copy | move = the source allows both, default copy"
        );
        assert!(!is_cut(None));
    }
    #[test]
    fn descriptors_and_traversal_guard() {
        let mut bytes = 2u32.to_le_bytes().to_vec();
        for (name, attrs, flags, size) in [("dir/a.txt", 0u32, 0x40u32, 7u32), ("sub", 0x10, 0, 0)]
        {
            // SAFETY: zeroed plain-old-data struct for the test.
            let mut d: FILEDESCRIPTORW = unsafe { std::mem::zeroed() };
            let mut file_name = [0u16; 260];
            for (i, c) in name.encode_utf16().enumerate() {
                file_name[i] = c;
            }
            d.cFileName = file_name;
            d.dwFileAttributes = attrs;
            d.dwFlags = flags;
            d.nFileSizeLow = size;
            // SAFETY: byte view of a plain-old-data struct.
            let raw = unsafe {
                std::slice::from_raw_parts(
                    (&d as *const FILEDESCRIPTORW).cast::<u8>(),
                    std::mem::size_of::<FILEDESCRIPTORW>(),
                )
            };
            bytes.extend_from_slice(raw);
        }
        let ds = parse_descriptors(&bytes);
        assert_eq!(ds.len(), 2);
        assert_eq!(
            ds[0],
            Descriptor {
                name: "dir/a.txt".into(),
                directory: false,
                size: Some(7)
            }
        );
        assert!(ds[1].directory && ds[1].size.is_none());
        assert_eq!(
            parse_descriptors(&bytes[..10]),
            vec![],
            "truncated → nothing"
        );
        assert_eq!(
            safe_relative("dir/a.txt", 0),
            Some(PathBuf::from("dir\\a.txt"))
        );
        assert_eq!(safe_relative("", 3), Some(PathBuf::from("unnamed_3")));
        assert_eq!(safe_relative("..\\evil.txt", 0), None);
        assert_eq!(safe_relative("a\\..\\..\\evil", 0), None);
        assert_eq!(safe_relative("C:\\Windows\\x", 0), None);
        assert_eq!(safe_relative("\\root.txt", 0), None);
        assert_eq!(safe_relative("./ok.txt", 0), Some(PathBuf::from("ok.txt")));
    }

    #[test]
    fn downloader_data_object_link_probe_accepts_only_links_without_exposing_url() {
        let _ole = Ole::new().unwrap();
        let file = oriel_core::test_root::TestDir::new("clipboard", "probe");
        let sample = file.path().join("sample.txt");
        std::fs::write(&sample, b"x").unwrap();
        let make = |value: &str| {
            let data = data_object(std::slice::from_ref(&sample)).unwrap();
            let wide: Vec<u16> = value.encode_utf16().chain(Some(0)).collect();
            let bytes: Vec<u8> = wide.iter().flat_map(|u| u.to_le_bytes()).collect();
            set_bytes(&data, CF_UNICODETEXT.0, &bytes).unwrap();
            data
        };
        assert!(!data_has_links(&make("plain notes")));
        assert!(!data_has_links(&make(r"D:\Sample\file.txt")));
        let valid = format!("{}://portal.test/a", "https");
        assert!(!data_has_links(&make(&format!("{valid}\nplain"))));
        assert!(data_has_links(&make(&valid)));
    }
}
