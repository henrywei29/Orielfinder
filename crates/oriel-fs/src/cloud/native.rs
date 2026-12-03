use super::*;
use std::{io, os::windows::fs::MetadataExt};
use windows::{
    core::{HSTRING, PWSTR},
    Win32::{
        Foundation::{
            CloseHandle, LocalFree, ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_ITEMS,
            ERROR_PATH_NOT_FOUND, HANDLE, HLOCAL, WIN32_ERROR,
        },
        Security::{
            Authorization::ConvertSidToStringSidW, GetTokenInformation, TokenUser, TOKEN_QUERY,
            TOKEN_USER,
        },
        System::{
            Registry::*,
            Threading::{GetCurrentProcess, OpenProcessToken},
        },
    },
};

/// All production registry access is read-only. Tests redirect all three paths
/// into one private HKCU subtree; no production key is ever created.
pub struct RegistryRoots {
    pub sync: (HKEY, String),
    pub namespace: (HKEY, String),
    pub clsids: (HKEY, String),
}
impl Default for RegistryRoots {
    fn default() -> Self {
        Self {
            sync: (
                HKEY_LOCAL_MACHINE,
                r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\SyncRootManager".into(),
            ),
            namespace: (
                HKEY_CURRENT_USER,
                r"Software\Microsoft\Windows\CurrentVersion\Explorer\Desktop\NameSpace".into(),
            ),
            clsids: (HKEY_CURRENT_USER, r"Software\Classes\CLSID".into()),
        }
    }
}
pub struct Sources<'a> {
    pub registry: &'a RegistryRoots,
    pub sid: Option<&'a str>,
    pub env: &'a dyn Fn(&str) -> Option<String>,
    pub exists: &'a dyn Fn(&Path) -> bool,
    pub read: &'a dyn Fn(&Path) -> io::Result<String>,
}

pub fn detect(physical: &[PathBuf], log: &mut dyn FnMut(Layer, &str)) -> RootSet {
    let registry = RegistryRoots::default();
    let sid = match current_user_sid() {
        Ok(sid) => Some(sid),
        Err(e) => {
            log(Layer::SyncRootManager, &e.to_string());
            None
        }
    };
    detect_with(
        &Sources {
            registry: &registry,
            sid: sid.as_deref(),
            env: &|name| std::env::var(name).ok(),
            exists: &|path| path.is_dir(),
            read: &|path| {
                use std::{io::Read, os::windows::fs::OpenOptionsExt};
                use windows::Win32::Storage::FileSystem::{
                    FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT,
                };
                if VirtualLocation::from_path(path).is_some() || !crate::is_local_drive_path(path) {
                    return Err(io::Error::other("non-local provider configuration"));
                }
                let file = std::fs::OpenOptions::new()
                    .read(true)
                    .custom_flags((FILE_FLAG_OPEN_NO_RECALL | FILE_FLAG_OPEN_REPARSE_POINT).0)
                    .open(path)?;
                if file.metadata()?.file_attributes() & (RECALL_ATTRIBUTES | 0x400) != 0 {
                    return Err(io::Error::other("provider configuration requires recall"));
                }
                let mut text = String::new();
                file.take(1024 * 1024).read_to_string(&mut text)?;
                Ok(text)
            },
        },
        physical,
        log,
    )
}

fn local(path: &Path) -> bool {
    super::local_path(path)
}
fn add(items: &mut Vec<CloudRoot>, s: &Sources<'_>, path: String, label: String, layer: Layer) {
    let path = PathBuf::from(path);
    if local(&path) && (s.exists)(&path) {
        items.push(CloudRoot::new(path, label, layer));
    }
}

/// Blocking worker API with injectable registry paths, SID, environment and
/// file probes. Failure of any provider/registration never suppresses the rest.
pub fn detect_with(
    s: &Sources<'_>,
    physical: &[PathBuf],
    log: &mut dyn FnMut(Layer, &str),
) -> RootSet {
    let mut items = Vec::new();
    let sync = Layer::SyncRootManager;
    if let Some(sid) = s.sid {
        match subkeys(&s.registry.sync.0, &s.registry.sync.1) {
            Err(e) => log(sync, &e.to_string()),
            Ok(keys) => {
                for name in keys {
                    let base = format!("{}\\{name}", s.registry.sync.1);
                    let result = (|| -> io::Result<()> {
                        let Some(path) =
                            string(s.registry.sync.0, &format!(r"{base}\UserSyncRoots"), sid)?
                        else {
                            return Ok(());
                        };
                        let label = string(s.registry.sync.0, &base, "DisplayNameResource")?
                            .unwrap_or_default();
                        let label = if label.is_empty() || label.starts_with('@') {
                            name.split('!').next().unwrap_or(&name).to_owned()
                        } else {
                            label
                        };
                        add(&mut items, s, path, label, sync);
                        Ok(())
                    })();
                    if let Err(e) = result {
                        log(sync, &e.to_string());
                    }
                }
            }
        }
    }
    let nav = Layer::NavigationPane;
    match subkeys(&s.registry.namespace.0, &s.registry.namespace.1) {
        Err(e) => log(nav, &e.to_string()),
        Ok(keys) => {
            for id in keys
                .into_iter()
                .filter(|id| id.starts_with('{') && id.ends_with('}'))
            {
                let result = (|| -> io::Result<()> {
                    let base = format!("{}\\{id}", s.registry.clsids.1);
                    if value(
                        s.registry.clsids.0,
                        &base,
                        "System.IsPinnedToNameSpaceTree",
                        RRF_RT_REG_DWORD,
                    )?
                    .is_some_and(|v| v.as_slice() == 0u32.to_le_bytes())
                    {
                        return Ok(());
                    }
                    let Some(path) = string(
                        s.registry.clsids.0,
                        &format!(r"{base}\Instance\InitPropertyBag"),
                        "TargetFolderPath",
                    )?
                    else {
                        return Ok(());
                    };
                    let path = expand(&path, s.env);
                    let label = match string(
                        s.registry.namespace.0,
                        &format!("{}\\{id}", s.registry.namespace.1),
                        "",
                    )?
                    .filter(|s| !s.is_empty())
                    {
                        Some(label) => label,
                        None => string(s.registry.clsids.0, &base, "")?
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| {
                                path.trim_end_matches(['\\', '/'])
                                    .rsplit(['\\', '/'])
                                    .next()
                                    .unwrap_or(&path)
                                    .to_owned()
                            }),
                    };
                    add(&mut items, s, path, label, nav);
                    Ok(())
                })();
                if let Err(e) = result {
                    log(nav, &e.to_string());
                }
            }
        }
    }
    let env = s.env;
    let provider = Layer::Provider;
    let mut one_drive = None;
    for name in ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"] {
        if let Some(path) = env(name).filter(|p| !p.is_empty()) {
            let before = items.len();
            add(
                &mut items,
                s,
                path.clone(),
                if name == "OneDriveCommercial" {
                    "OneDrive - Business"
                } else {
                    "OneDrive"
                }
                .into(),
                provider,
            );
            if one_drive.is_none() && items.len() != before {
                one_drive = Some(path.into());
            }
        }
    }
    if let Some(appdata) = env("APPDATA") {
        let path = PathBuf::from(appdata).join("Dropbox").join("info.json");
        if local(&path) {
            match (s.read)(&path) {
                Ok(text) => match oriel_core::json::from_str::<oriel_core::json::Value>(&text) {
                    Ok(json) => {
                        for account in ["personal", "business"] {
                            if let Some(path) = json
                                .get(account)
                                .and_then(|v| v.get("path"))
                                .and_then(|v| v.as_str())
                            {
                                add(
                                    &mut items,
                                    s,
                                    path.into(),
                                    if account == "business" {
                                        "Dropbox Business"
                                    } else {
                                        "Dropbox"
                                    }
                                    .into(),
                                    provider,
                                );
                            }
                        }
                    }
                    Err(e) => log(provider, &e.to_string()),
                },
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => log(provider, &e.to_string()),
            }
        }
    }
    if let Some(profile) = env("USERPROFILE").map(PathBuf::from).filter(|p| local(p)) {
        add(
            &mut items,
            s,
            profile.join("Dropbox").to_string_lossy().into(),
            "Dropbox".into(),
            provider,
        );
        for name in ["iCloudDrive", "iCloud Drive"] {
            let before = items.len();
            add(
                &mut items,
                s,
                profile.join(name).to_string_lossy().into(),
                "iCloud Drive".into(),
                provider,
            );
            if items.len() != before {
                break;
            }
        }
        if one_drive.is_none() {
            let path = profile.join("OneDrive");
            if (s.exists)(&path) {
                one_drive = Some(path);
            }
        }
    }
    RootSet::new(items, physical, one_drive)
}

fn expand(text: &str, env: &dyn Fn(&str) -> Option<String>) -> String {
    let mut result = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        result.push_str(&rest[..start]);
        let Some(end) = rest[start + 1..].find('%').map(|i| start + 1 + i) else {
            result.push_str(&rest[start..]);
            return result;
        };
        if let Some(value) = env(&rest[start + 1..end]) {
            result.push_str(&value);
        } else {
            result.push_str(&rest[start..=end]);
        }
        rest = &rest[end + 1..];
    }
    result.push_str(rest);
    result
}

fn absent(code: WIN32_ERROR) -> bool {
    matches!(code, ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND)
}
struct Key(HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: uniquely owned registry handle opened for reading.
        let _ = unsafe { RegCloseKey(self.0) };
    }
}
fn subkeys(root: &HKEY, path: &str) -> io::Result<Vec<String>> {
    let mut key = HKEY::default();
    // SAFETY: terminated path and valid output; never requests write permission.
    let status = unsafe { RegOpenKeyExW(*root, &HSTRING::from(path), 0, KEY_READ, &mut key) };
    if absent(status) {
        return Ok(Vec::new());
    }
    status.ok().map_err(io::Error::other)?;
    let key = Key(key);
    let mut result = Vec::new();
    for index in 0.. {
        let mut name = [0u16; 256];
        let mut len = name.len() as u32;
        // SAFETY: registry names are at most 255 characters, buffer is writable.
        let status = unsafe {
            RegEnumKeyExW(
                key.0,
                index,
                PWSTR(name.as_mut_ptr()),
                &mut len,
                None,
                PWSTR::null(),
                None,
                None,
            )
        };
        if status == ERROR_NO_MORE_ITEMS {
            break;
        }
        status.ok().map_err(io::Error::other)?;
        result.push(String::from_utf16_lossy(&name[..len as usize]));
    }
    Ok(result)
}
fn value(
    root: HKEY,
    path: &str,
    name: &str,
    kind: REG_ROUTINE_FLAGS,
) -> io::Result<Option<Vec<u8>>> {
    let (path, name) = (HSTRING::from(path), HSTRING::from(name));
    let mut size = 0;
    // SAFETY: read-only size query; the second call owns a buffer of the reported size.
    let status = unsafe {
        RegGetValueW(
            root,
            &path,
            &name,
            kind | RRF_NOEXPAND,
            None,
            None,
            Some(&mut size),
        )
    };
    if absent(status) {
        return Ok(None);
    }
    status.ok().map_err(io::Error::other)?;
    let mut bytes = vec![0; size as usize];
    // SAFETY: writable buffer valid for `size` bytes, path/name live through call.
    unsafe {
        RegGetValueW(
            root,
            &path,
            &name,
            kind | RRF_NOEXPAND,
            None,
            Some(bytes.as_mut_ptr().cast()),
            Some(&mut size),
        )
    }
    .ok()
    .map_err(io::Error::other)?;
    bytes.truncate(size as usize);
    Ok(Some(bytes))
}
fn string(root: HKEY, path: &str, name: &str) -> io::Result<Option<String>> {
    Ok(
        value(root, path, name, RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ)?.map(|bytes| {
            let units: Vec<_> = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|v| u16::from_le_bytes(*v))
                .take_while(|c| *c != 0)
                .collect();
            String::from_utf16_lossy(&units)
        }),
    )
}
fn current_user_sid() -> windows::core::Result<String> {
    struct Token(HANDLE);
    impl Drop for Token {
        fn drop(&mut self) {
            // SAFETY: unique process-token handle.
            let _ = unsafe { CloseHandle(self.0) };
        }
    }
    let mut token = HANDLE::default();
    // SAFETY: current process pseudo handle and owned output token.
    unsafe {
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)?;
    }
    let token = Token(token);
    let mut size = 0;
    // SAFETY: sizing query only, expected insufficient-buffer result.
    let _ = unsafe { GetTokenInformation(token.0, TokenUser, None, 0, &mut size) };
    if size == 0 {
        return Err(windows::core::Error::from_win32());
    }
    let mut data = vec![0u64; (size as usize).div_ceil(8)];
    // SAFETY: aligned TOKEN_USER storage large enough for the reported bytes.
    unsafe {
        GetTokenInformation(
            token.0,
            TokenUser,
            Some(data.as_mut_ptr().cast()),
            size,
            &mut size,
        )?;
        let user = &*data.as_ptr().cast::<TOKEN_USER>();
        let mut text = PWSTR::null();
        ConvertSidToStringSidW(user.User.Sid, &mut text)?;
        let sid = text.to_string();
        let _ = LocalFree(HLOCAL(text.0.cast()));
        Ok(sid?)
    }
}
