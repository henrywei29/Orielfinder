//! Read-only HKCR inventory; parsing is independent of the registry and COM.
use crate::background::LazyWorker;
use std::{
    ffi::OsStr,
    fs,
    io::{self, Write},
    os::windows::{ffi::OsStrExt, process::CommandExt},
    path::{Path, PathBuf},
    time::Duration,
};
use windows::{
    core::{PCWSTR, PWSTR},
    Win32::{
        Foundation::{ERROR_NO_MORE_ITEMS, ERROR_SUCCESS},
        System::{Com::CoTaskMemFree, Registry::*},
        UI::Shell::{FOLDERID_Templates, SHGetKnownFolderPath, KF_FLAG_DEFAULT},
    },
};
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Template {
    Empty,
    Copy(PathBuf),
    Data(Vec<u8>),
    Command(String),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub ext: String,
    pub display_name: String,
    pub template: Template,
}
#[derive(Clone, Debug)]
pub enum Value {
    String(String),
    Bytes(Vec<u8>),
}
pub trait RegistryView {
    fn value(&self, key: &str, name: &str) -> Option<Value>;
    fn subkeys(&self, key: &str) -> Vec<String>;
    /// Resolves an indirect string (`@shell32.dll,-12345`) in the UI language.
    fn indirect(&self, _text: &str) -> Option<String> {
        None
    }
}
pub fn scan_view(view: &dyn RegistryView, resolve: impl Fn(&str) -> Option<PathBuf>) -> Vec<Entry> {
    fn text(v: Option<Value>) -> Option<String> {
        match v {
            Some(Value::String(s)) if !s.is_empty() => Some(s),
            _ => None,
        }
    }
    let mut entries = vec![];
    for ext in view
        .subkeys("")
        .into_iter()
        .filter(|s| s.starts_with('.') && !s.contains(['\\', '/', ':']))
    {
        let mut keys = vec![format!("{ext}\\ShellNew")];
        keys.extend(
            view.subkeys(&ext)
                .into_iter()
                .filter(|s| !s.starts_with('.') && !s.contains(['\\', '/']))
                .map(|s| format!("{ext}\\{s}\\ShellNew")),
        );
        let template = keys.iter().find_map(|k| {
            if view.value(k, "NullFile").is_some() {
                Some(Template::Empty)
            } else if let Some(name) = text(view.value(k, "FileName")) {
                Some(resolve(&name).map_or(Template::Empty, Template::Copy))
            } else if let Some(Value::Bytes(data)) = view.value(k, "Data") {
                Some(Template::Data(data))
            } else {
                text(view.value(k, "Command")).map(Template::Command)
            }
        });
        if let Some(template) = template {
            // The localized `FriendlyTypeName` first (Explorer shows "文本文档", the
            // ProgID default is often English), then the ProgID default (legacy).
            let progid = text(view.value(&ext, ""));
            let friendly = progid.as_ref().and_then(|p| {
                let raw = text(view.value(p, "FriendlyTypeName"))?;
                if raw.starts_with('@') {
                    view.indirect(&raw)
                } else {
                    Some(raw)
                }
            });
            let name = friendly
                .filter(|n| !n.trim().is_empty())
                .or_else(|| progid.and_then(|p| text(view.value(&p, ""))))
                .unwrap_or_else(|| format!("{ext} file"));
            entries.push(Entry {
                ext,
                display_name: name,
                template,
            });
        }
    }
    if !entries.iter().any(|e| e.ext.eq_ignore_ascii_case(".txt")) {
        entries.push(Entry {
            ext: ".txt".into(),
            display_name: "Text Document".into(),
            template: Template::Empty,
        });
    }
    entries.sort_by_key(|e| (e.display_name.to_lowercase(), e.ext.to_lowercase()));
    entries
}
fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(Some(0)).collect()
}
struct Key(HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: RegOpenKeyEx transferred this owned handle, closed exactly once.
        let _ = unsafe { RegCloseKey(self.0) };
    }
}
struct NativeRegistry;
impl NativeRegistry {
    fn open(key: &str) -> Option<Key> {
        if key.contains('\0') {
            return None;
        }
        let k = wide(OsStr::new(key));
        let mut out = HKEY::default();
        // SAFETY: HKCR is a borrowed predefined handle; read-only access, live buffers.
        (unsafe { RegOpenKeyExW(HKEY_CLASSES_ROOT, PCWSTR(k.as_ptr()), 0, KEY_READ, &mut out) }
            == ERROR_SUCCESS)
            .then_some(Key(out))
    }
}
impl RegistryView for NativeRegistry {
    fn value(&self, key: &str, name: &str) -> Option<Value> {
        let k = Self::open(key)?;
        let n = wide(OsStr::new(name));
        let mut ty = REG_VALUE_TYPE::default();
        let mut len = 0;
        // SAFETY: read-only size query, followed by a correctly sized owned buffer.
        if unsafe {
            RegQueryValueExW(
                k.0,
                PCWSTR(n.as_ptr()),
                None,
                Some(&mut ty),
                None,
                Some(&mut len),
            )
        } != ERROR_SUCCESS
        {
            return None;
        }
        let mut bytes = vec![0; len as usize];
        // SAFETY: live key/value name and writable buffer with len initialized to capacity.
        if unsafe {
            RegQueryValueExW(
                k.0,
                PCWSTR(n.as_ptr()),
                None,
                Some(&mut ty),
                Some(bytes.as_mut_ptr()),
                Some(&mut len),
            )
        } != ERROR_SUCCESS
        {
            return None;
        }
        bytes.truncate(len as usize);
        if ty == REG_SZ || ty == REG_EXPAND_SZ {
            let u = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| u16::from_le_bytes([b[0], b[1]]))
                .take_while(|c| *c != 0)
                .collect::<Vec<_>>();
            Some(Value::String(String::from_utf16_lossy(&u)))
        } else {
            Some(Value::Bytes(bytes))
        }
    }
    fn indirect(&self, text: &str) -> Option<String> {
        use windows::Win32::UI::Shell::SHLoadIndirectString;
        let source = wide(OsStr::new(text));
        let mut out = vec![0u16; 512];
        // SAFETY: terminated source and a live output buffer of the given length.
        unsafe { SHLoadIndirectString(PCWSTR(source.as_ptr()), &mut out, None) }.ok()?;
        let len = out.iter().position(|&c| c == 0).unwrap_or(out.len());
        Some(String::from_utf16_lossy(&out[..len]))
    }
    fn subkeys(&self, key: &str) -> Vec<String> {
        let Some(k) = Self::open(key) else {
            return vec![];
        };
        let mut result = vec![];
        for i in 0..u32::MAX {
            let mut buf = vec![0; 16384];
            let mut len = buf.len() as u32;
            // SAFETY: owned read-only key and live sized output. No registry mutation.
            let code = unsafe {
                RegEnumKeyExW(
                    k.0,
                    i,
                    PWSTR(buf.as_mut_ptr()),
                    &mut len,
                    None,
                    PWSTR::null(),
                    None,
                    None,
                )
            };
            if code == ERROR_NO_MORE_ITEMS {
                break;
            }
            if code != ERROR_SUCCESS {
                break;
            }
            result.push(String::from_utf16_lossy(&buf[..len as usize]));
        }
        result
    }
}
pub fn scan() -> Vec<Entry> {
    let apartment = crate::native::Apartment::initialize();
    let templates = apartment.as_ref().ok().and_then(|_| {
        // SAFETY: initialized STA, returned string is copied then COM-freed once.
        unsafe {
            SHGetKnownFolderPath(&FOLDERID_Templates, KF_FLAG_DEFAULT, None)
                .ok()
                .map(|p| {
                    let path = PathBuf::from(std::ffi::OsString::from_wide(p.as_wide()));
                    CoTaskMemFree(Some(p.0.cast()));
                    path
                })
        }
    });
    let windows = std::env::var_os("WINDIR").map(PathBuf::from);
    scan_view(&NativeRegistry, |name| {
        resolve_template(
            name,
            windows.as_deref(),
            templates.as_deref(),
            Path::is_file,
        )
    })
}
use std::os::windows::ffi::OsStringExt;
pub fn resolve_template(
    name: &str,
    windows: Option<&Path>,
    templates: Option<&Path>,
    exists: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    let p = PathBuf::from(name);
    if p.is_absolute() && exists(&p) {
        return Some(p);
    }
    windows
        .map(|w| w.join("ShellNew").join(name))
        .filter(|p| exists(p))
        .or_else(|| templates.map(|t| t.join(name)).filter(|p| exists(p)))
}
pub fn unique_name(name: &str, mut exists: impl FnMut(&str) -> bool) -> String {
    if !exists(name) {
        return name.into();
    }
    let path = Path::new(name);
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let ext = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    for n in 2..u32::MAX {
        let name = format!("{stem} ({n}){ext}");
        if !exists(&name) {
            return name;
        }
    }
    name.into()
}
pub fn command_line(command: &str, path: &Path) -> String {
    let quoted = format!("\"{}\"", path.display());
    command.replace("\"%1\"", &quoted).replace("%1", &quoted)
}
pub fn create(entry: &Entry, parent: &Path, name: &str) -> io::Result<PathBuf> {
    if name.is_empty()
        || name.contains(['\\', '/', ':', '\0', '"', '<', '>', '|', '?', '*'])
        || name == "."
        || name == ".."
        || name.ends_with(['.', ' '])
    {
        return Err(io::Error::from_raw_os_error(123));
    }
    let path = parent.join(unique_name(name, |n| parent.join(n).exists()));
    match &entry.template {
        Template::Command(command) => {
            let result = std::process::Command::new("cmd.exe")
                .args(["/d", "/s", "/c", &command_line(command, &path)])
                .creation_flags(0x08000000)
                .status()?;
            if !result.success() || !path.is_file() {
                return Err(io::Error::other("ShellNew command did not create file"));
            }
        }
        Template::Copy(source) if source.is_file() => {
            let src = crate::fileops::wide_path(source).map_err(io::Error::other)?;
            let dst = crate::fileops::wide_path(&path).map_err(io::Error::other)?;
            // SAFETY: live terminated paths, fail-if-exists prevents racing overwrite.
            unsafe {
                windows::Win32::Storage::FileSystem::CopyFileW(
                    PCWSTR(src.as_ptr()),
                    PCWSTR(dst.as_ptr()),
                    true,
                )
            }
            .map_err(io::Error::other)?;
        }
        _ => {
            let mut f = fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&path)?;
            if let Template::Data(data) = &entry.template {
                f.write_all(data)?;
            }
        }
    }
    Ok(path)
}
/// One scan result: the entries and the small icon of each extension (32-bpp
/// premultiplied, `icon_px` square; missing when the Shell has none).
#[derive(Clone, Debug)]
pub struct Scanned {
    pub entries: Vec<Entry>,
    pub icons: Vec<(String, crate::IconBitmap)>,
}
/// Lazy background scan (first request), cached; `request(true, …)` rescans so newly
/// installed software appears next time (fixes 91 §10 #19).
pub struct ShellNewService {
    worker: LazyWorker<(bool, u32), Scanned>,
}
impl ShellNewService {
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            worker: LazyWorker::new(
                "oriel-shellnew",
                wake,
                Box::new(|rx, shared| {
                    let apartment = crate::native::Apartment::initialize();
                    let mut native = apartment
                        .as_ref()
                        .ok()
                        .and_then(|_| crate::native::Native::new().ok());
                    let mut cache: Option<Vec<Entry>> = None;
                    let mut icons: std::collections::HashMap<(String, u32), crate::IconBitmap> =
                        Default::default();
                    while let Some((rescan, px)) = shared.next(&rx) {
                        if rescan || cache.is_none() {
                            cache = Some(scan());
                        }
                        let entries = cache.clone().unwrap_or_default();
                        let mut out = vec![];
                        for e in &entries {
                            let ext = e.ext.trim_start_matches('.').to_lowercase();
                            let key = (ext.clone(), px);
                            if !icons.contains_key(&key) {
                                let bitmap = native.as_mut().and_then(|n| {
                                    let index =
                                        crate::native::type_info(Some(&ext), false).ok()?.iIcon;
                                    n.render(index, px).ok()
                                });
                                if let Some(b) = bitmap {
                                    icons.insert(key.clone(), b);
                                }
                            }
                            if let Some(b) = icons.get(&key) {
                                out.push((e.ext.clone(), b.clone()));
                            }
                        }
                        shared.push(vec![Scanned {
                            entries,
                            icons: out,
                        }]);
                    }
                    drop(native);
                    drop(apartment);
                }),
            ),
        }
    }
    /// Asks for the entries (cached unless `rescan`) with icons of `icon_px`.
    pub fn request(&self, rescan: bool, icon_px: u32) {
        let _ = self
            .worker
            .submit(false, |_| (rescan, icon_px.clamp(8, 64)));
    }
    pub fn take_events(&self) -> Vec<Scanned> {
        self.worker.take(|_, _| true)
    }
    pub fn shutdown(&self, budget: Duration) -> bool {
        self.worker.shutdown(budget)
    }
}
