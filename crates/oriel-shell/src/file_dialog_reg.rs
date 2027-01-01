//! Per-user `HKCU\Software\Classes\CLSID` registration and self-healing cleanup
//! for `CLSID_FileSaveDialog` and `CLSID_FileOpenDialog`.
//! Automated tests (`#[cfg(test)]`) strictly reject `ClassesRoot::current_user_classes()`
//! and operate exclusively inside `HKCU\Software\OrielFolderDevTest\`.
pub use crate::default_fm::ClassesRoot;
use crate::default_fm::DfmError;
use oriel_core::identity::{Identity, CURRENT, DEV, RELEASE};
use std::path::{Path, PathBuf};
use windows::{
    core::{HSTRING, PCWSTR, PWSTR},
    Win32::{Foundation::*, System::Registry::*},
};

pub const SLOTS: [&str; 2] = [
    r"CLSID\{C0B4E2F3-BA21-4773-8DBA-335EC946EB8B}\InProcServer32",
    r"CLSID\{DC1C5A9C-E88A-4dde-A5A1-60F82A20AEF7}\InProcServer32",
];

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct RegState {
    pub is_enabled: bool,
    pub any_owned: bool,
    pub has_foreign_conflict: bool,
    /// Display name of the other OrielFolder identity, even in a mixed conflict.
    pub sibling_owner: Option<&'static str>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum RegError {
    Forbidden,
    InvalidDll,
    MissingHost,
    Conflict,
    Registry(DfmError),
}
impl std::fmt::Display for RegError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Forbidden => f.write_str("real Software\\Classes root is forbidden in tests"),
            Self::InvalidDll => f.write_str("proxy DLL path is invalid or missing"),
            Self::MissingHost => f.write_str("companion OrielFolder executable is missing"),
            Self::Conflict => f.write_str("another COM server occupies the file dialog CLSID"),
            Self::Registry(e) => e.fmt(f),
        }
    }
}
impl std::error::Error for RegError {}
impl From<DfmError> for RegError {
    fn from(err: DfmError) -> Self {
        Self::Registry(err)
    }
}

fn guard(root: &ClassesRoot) -> Result<(), RegError> {
    #[cfg(test)]
    if root.is_system_classes() {
        return Err(RegError::Forbidden);
    }
    let _ = root;
    Ok(())
}

fn win32(status: WIN32_ERROR) -> Result<(), DfmError> {
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(DfmError::Registry(status.0))
    }
}
fn missing(status: WIN32_ERROR) -> bool {
    status == ERROR_FILE_NOT_FOUND || status == ERROR_PATH_NOT_FOUND
}

#[derive(Clone, Copy)]
struct View<'a> {
    root: &'a ClassesRoot,
    flags: REG_SAM_FLAGS,
}
impl View<'_> {
    fn path(self, relative: &str) -> Result<HSTRING, RegError> {
        guard(self.root)?;
        // Private test keys outside Classes are not redirected by WOW64.
        let branch = if !self.root.is_system_classes() && self.flags == KEY_WOW64_32KEY {
            r"\x86"
        } else {
            ""
        };
        Ok(HSTRING::from(format!(
            r"{}{branch}\{relative}",
            self.root.subkey()
        )))
    }
}

pub(crate) struct RegKey(HKEY);
impl Drop for RegKey {
    fn drop(&mut self) {
        // SAFETY: handle was returned by RegOpenKeyExW/RegCreateKeyExW and is closed once.
        let _ = unsafe { RegCloseKey(self.0) };
    }
}
impl RegKey {
    fn open(root: View<'_>, relative: &str) -> Result<Option<Self>, RegError> {
        let path = root.path(relative)?;
        let mut handle = HKEY::default();
        // SAFETY: HKEY_CURRENT_USER is a predefined handle; path and output outlive the call.
        let status = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                &path,
                0,
                KEY_READ | root.flags,
                &mut handle,
            )
        };
        if missing(status) {
            return Ok(None);
        }
        win32(status)?;
        Ok(Some(Self(handle)))
    }
    fn create(root: View<'_>, relative: &str) -> Result<Self, RegError> {
        let path = root.path(relative)?;
        let mut handle = HKEY::default();
        // SAFETY: writes only under the guarded HKCU subkey; output handle is uniquely owned.
        win32(unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                &path,
                0,
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_READ | KEY_WRITE | root.flags,
                None,
                &mut handle,
                None,
            )
        })?;
        Ok(Self(handle))
    }
    pub(crate) fn set(&self, name: &str, text: &str) -> Result<(), RegError> {
        let name = HSTRING::from(name);
        let bytes: Vec<_> = text
            .encode_utf16()
            .chain(Some(0))
            .flat_map(u16::to_le_bytes)
            .collect();
        // SAFETY: live owned key, NUL-terminated UTF-16 value bytes.
        Ok(win32(unsafe {
            RegSetValueExW(self.0, &name, 0, REG_SZ, Some(&bytes))
        })?)
    }
    pub(crate) fn string(&self, name: &str) -> Result<Option<String>, RegError> {
        let name = HSTRING::from(name);
        let mut kind = REG_VALUE_TYPE::default();
        let mut len = 0;
        // SAFETY: live owned key; first call probes value type and byte length.
        let status =
            unsafe { RegQueryValueExW(self.0, &name, None, Some(&mut kind), None, Some(&mut len)) };
        if missing(status) {
            return Ok(None);
        }
        win32(status)?;
        if kind != REG_SZ && kind != REG_EXPAND_SZ {
            return Ok(None);
        }
        let mut bytes = vec![0; len as usize];
        // SAFETY: output buffer has exact `len` capacity.
        win32(unsafe {
            RegQueryValueExW(
                self.0,
                &name,
                None,
                Some(&mut kind),
                Some(bytes.as_mut_ptr()),
                Some(&mut len),
            )
        })?;
        if kind != REG_SZ && kind != REG_EXPAND_SZ {
            return Ok(None);
        }
        bytes.truncate(len as usize);
        let units: Vec<_> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| u16::from_le_bytes(*b))
            .take_while(|&u| u != 0)
            .collect();
        Ok(Some(String::from_utf16_lossy(&units)))
    }
    pub(crate) fn counts(&self) -> Result<(u32, u32), RegError> {
        let (mut subkeys, mut values) = (0, 0);
        // SAFETY: live owned key; subkey and value count outputs are valid pointers.
        win32(unsafe {
            RegQueryInfoKeyW(
                self.0,
                PWSTR::null(),
                None,
                None,
                Some(&mut subkeys),
                None,
                None,
                Some(&mut values),
                None,
                None,
                None,
                None,
            )
        })?;
        Ok((subkeys, values))
    }
}

fn delete_leaf(root: View<'_>, relative: &str) -> Result<(), RegError> {
    let Some(key) = RegKey::open(root, relative)? else {
        return Ok(());
    };
    if key.counts()?.0 != 0 {
        return Err(RegError::Conflict);
    }
    drop(key);
    let path = root.path(relative)?;
    // SAFETY: leaf key verified to have zero subkeys; RegDeleteKeyExW never recurses.
    let status = unsafe { RegDeleteKeyExW(HKEY_CURRENT_USER, &path, root.flags.0, 0) };
    if missing(status) {
        Ok(())
    } else {
        Ok(win32(status)?)
    }
}

fn is_empty_key(root: View<'_>, relative: &str) -> Result<bool, RegError> {
    Ok(match RegKey::open(root, relative)? {
        Some(k) => k.counts()? == (0, 0),
        None => false,
    })
}

fn owned(name: &str, path: &Path) -> bool {
    path.is_absolute()
        && path
            .to_str()
            .is_some_and(|s| !s.contains(['\0', '\r', '\n', '"']) && !s.ends_with(['\\', '/']))
        && path
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.eq_ignore_ascii_case(name))
}

pub fn expected_proxy_dll(exe_path: &Path, identity: &Identity) -> Option<PathBuf> {
    exe_path
        .parent()
        .map(|d| d.join(identity.filedlg_proxy_dll_name))
}

fn proxy_views(id: &Identity, dll: &Path) -> Vec<(REG_SAM_FLAGS, PathBuf)> {
    vec![
        (KEY_WOW64_64KEY, dll.to_owned()),
        (
            KEY_WOW64_32KEY,
            dll.with_file_name(id.filedlg_proxy32_dll_name),
        ),
    ]
}

fn proxy_name(id: &Identity, flags: REG_SAM_FLAGS) -> &'static str {
    if flags == KEY_WOW64_32KEY {
        id.filedlg_proxy32_dll_name
    } else {
        id.filedlg_proxy_dll_name
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Owner {
    Current,
    Sibling(&'static str),
    Foreign,
}

impl RegState {
    fn observe(&mut self, owner: Owner, configured: bool) {
        self.is_enabled &= owner == Owner::Current && configured;
        match owner {
            Owner::Current => self.any_owned = true,
            Owner::Sibling(name) => self.sibling_owner = Some(name),
            Owner::Foreign => self.has_foreign_conflict = true,
        }
    }

    fn can_enable(self, allow_sibling: bool) -> bool {
        !self.has_foreign_conflict && (allow_sibling || self.sibling_owner.is_none())
    }
}

// Only existing keys reach this check. An absent or invalid default is protected.
fn owner(id: &Identity, flags: REG_SAM_FLAGS, path: &Path) -> Owner {
    if owned(proxy_name(id, flags), path) {
        return Owner::Current;
    }
    let sibling = if id.exe_name == DEV.exe_name {
        &RELEASE
    } else {
        &DEV
    };
    if owned(proxy_name(sibling, flags), path) {
        Owner::Sibling(sibling.display_name)
    } else {
        Owner::Foreign
    }
}

// A Dev install built without the optional x86 target must retain its native toggle.
// Disable and host cleanup always inspect both views, including a stale x86 slot.
fn installed_views(root: &ClassesRoot, id: &Identity, dll: &Path) -> Vec<(REG_SAM_FLAGS, PathBuf)> {
    let mut views = proxy_views(id, dll);
    if root.is_system_classes() {
        views.retain(|(flags, path)| *flags == KEY_WOW64_64KEY || path.is_file());
    }
    views
}

fn local_proxy(exe: &Path, identity: &Identity, registered: &Path) -> Option<PathBuf> {
    if !exe.is_absolute() || owner(identity, KEY_WOW64_64KEY, registered) == Owner::Foreign {
        return None;
    }
    expected_proxy_dll(exe, identity)
}

fn companion(save: bool) -> Option<PathBuf> {
    let view = View {
        root: &ClassesRoot::current_user_classes(),
        flags: KEY_WOW64_64KEY,
    };
    let key = RegKey::open(view, SLOTS[usize::from(!save)]).ok()??;
    let registered = key.string("").ok()??;
    local_proxy(
        &std::env::current_exe().ok()?,
        CURRENT,
        Path::new(&registered),
    )
}

/// Use registration only to detect takeover. It may point at an older sibling
/// whose picker and owner-activation protocol differ from this process.
pub fn create_dialog<T: windows::core::Interface>() -> windows::core::Result<T> {
    use oriel_core::file_dialog::{ORIEL_OPEN, ORIEL_SAVE};
    use windows::{
        core::Interface,
        Win32::{
            System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER},
            UI::Shell::{FileOpenDialog, FileSaveDialog, IFileOpenDialog, IFileSaveDialog},
        },
    };
    let save = T::IID == IFileSaveDialog::IID;
    if !save && T::IID != IFileOpenDialog::IID {
        return Err(E_NOINTERFACE.into());
    }
    if let Some(path) = companion(save) {
        let class = if save { ORIEL_SAVE } else { ORIEL_OPEN };
        if let Ok(dialog) = from_companion(&path, &class) {
            return Ok(dialog);
        }
    }
    let class = if save { FileSaveDialog } else { FileOpenDialog };
    // SAFETY: the requesting STA owns the returned dialog.
    unsafe { CoCreateInstance(&class, None, CLSCTX_INPROC_SERVER) }
}

fn from_companion<T: windows::core::Interface>(
    path: &Path,
    class: &windows::core::GUID,
) -> windows::core::Result<T> {
    use windows::{
        core::{s, Interface, GUID},
        Win32::System::{
            Com::IClassFactory,
            LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32},
        },
    };
    type GetClass = unsafe extern "system" fn(
        *const GUID,
        *const GUID,
        *mut *mut std::ffi::c_void,
    ) -> windows::core::HRESULT;
    // Keep the module loaded as long as any STA can hold a proxy interface.
    static GET_CLASS: std::sync::OnceLock<Option<GetClass>> = std::sync::OnceLock::new();
    let get_class = GET_CLASS
        .get_or_init(|| {
            // SAFETY: absolute sibling path from current_exe, dependencies from System32.
            // DllGetClassObject has the standard COM export ABI.
            unsafe {
                let module = LoadLibraryExW(
                    &HSTRING::from(path.as_os_str()),
                    None,
                    LOAD_LIBRARY_SEARCH_SYSTEM32,
                )
                .ok()?;
                let address = GetProcAddress(module, s!("DllGetClassObject"))?;
                Some(std::mem::transmute::<
                    unsafe extern "system" fn() -> isize,
                    GetClass,
                >(address))
            }
        })
        .ok_or(CLASS_E_CLASSNOTAVAILABLE)?;
    let mut raw = std::ptr::null_mut();
    // SAFETY: the live export writes an owned factory reference on success.
    unsafe {
        get_class(class, &IClassFactory::IID, &mut raw).ok()?;
        if raw.is_null() {
            return Err(E_POINTER.into());
        }
        IClassFactory::from_raw(raw).CreateInstance(None)
    }
}

pub fn query_at(
    root: &ClassesRoot,
    identity: &Identity,
    expected_dll: &Path,
) -> Result<RegState, RegError> {
    guard(root)?;
    if !owned(identity.filedlg_proxy_dll_name, expected_dll) {
        return Err(RegError::InvalidDll);
    }
    let mut state = RegState {
        is_enabled: true,
        ..Default::default()
    };
    for (flags, expected_dll) in proxy_views(identity, expected_dll) {
        // An optional x86 proxy can leave owned slots after its DLL is gone.
        let installed =
            !root.is_system_classes() || flags == KEY_WOW64_64KEY || expected_dll.is_file();
        let root = View { root, flags };
        for slot in SLOTS {
            let Some(key) = RegKey::open(root, slot)? else {
                state.is_enabled &= !installed;
                continue;
            };
            let path = key.string("")?.map(PathBuf::from).unwrap_or_default();
            let configured = path
                .as_os_str()
                .eq_ignore_ascii_case(expected_dll.as_os_str())
                && key.string("ThreadingModel")?.as_deref() == Some("Apartment");
            let owner = owner(identity, flags, &path);
            if installed {
                state.observe(owner, configured);
            } else {
                state.any_owned |= owner == Owner::Current;
            }
        }
    }
    Ok(state)
}

pub fn enable_at(
    root: &ClassesRoot,
    identity: &Identity,
    proxy_dll: &Path,
) -> Result<(), RegError> {
    enable_with(root, identity, proxy_dll, false, |_, key| {
        key.set("ThreadingModel", "Apartment")
    })
}

pub fn switch_at(
    root: &ClassesRoot,
    identity: &Identity,
    proxy_dll: &Path,
) -> Result<(), RegError> {
    enable_with(root, identity, proxy_dll, true, |_, key| {
        key.set("ThreadingModel", "Apartment")
    })
}

fn enable_with(
    root: &ClassesRoot,
    id: &Identity,
    dll: &Path,
    allow_sibling: bool,
    finish: impl Fn(&str, &RegKey) -> Result<(), RegError>,
) -> Result<(), RegError> {
    if !query_at(root, id, dll)?.can_enable(allow_sibling) {
        return Err(RegError::Conflict);
    }
    let views = installed_views(root, id, dll);
    let mut created = Vec::new();
    for (flags, dll) in &views {
        let root = View {
            root,
            flags: *flags,
        };
        let path = dll.to_str().ok_or(RegError::InvalidDll)?;
        for slot in SLOTS {
            let mut write = || {
                let previous = if let Some(key) = RegKey::open(root, slot)? {
                    let old = key.string("")?.ok_or(RegError::Conflict)?;
                    match owner(id, *flags, Path::new(&old)) {
                        Owner::Current => {}
                        Owner::Sibling(_) if allow_sibling => {}
                        _ => return Err(RegError::Conflict),
                    }
                    let threading = key.string("ThreadingModel")?;
                    if old.eq_ignore_ascii_case(path) && threading.as_deref() == Some("Apartment") {
                        return Ok(());
                    }
                    Some((old, threading))
                } else {
                    None
                };
                let key = RegKey::create(root, slot)?;
                if key.counts()?.0 != 0 {
                    return Err(RegError::Conflict);
                }
                created.push((root, slot, path, previous));
                key.set("", path)?;
                finish(slot, &key)
            };
            if let Err(error) = write() {
                for (root, slot, path, previous) in created.into_iter().rev() {
                    if is_empty_key(root, slot)?
                        || RegKey::open(root, slot)?
                            .is_some_and(|k| k.string("").ok().flatten().as_deref() == Some(path))
                    {
                        if let Some((old, threading)) = previous {
                            let key = RegKey::create(root, slot)?;
                            key.set("", &old)?;
                            if let Some(value) = threading {
                                key.set("ThreadingModel", &value)?;
                            } else {
                                // SAFETY: undo only the value written by this attempt in the owned view.
                                let status = unsafe {
                                    RegDeleteValueW(key.0, windows::core::w!("ThreadingModel"))
                                };
                                if !missing(status) {
                                    win32(status)?;
                                }
                            }
                        } else {
                            remove(root, slot)?;
                        }
                    }
                }
                return Err(error);
            }
        }
    }
    Ok(())
}

fn remove(root: View<'_>, slot: &str) -> Result<(), RegError> {
    delete_leaf(root, slot)?;
    // `slot` is `CLSID\{GUID}\InProcServer32`; clean up only empty `CLSID\{GUID}`, never `CLSID`.
    if let Some((clsid_key, _)) = slot.rsplit_once('\\') {
        if is_empty_key(root, clsid_key)? {
            delete_leaf(root, clsid_key)?;
        }
    }
    Ok(())
}

pub fn disable_at(root: &ClassesRoot, identity: &Identity) -> Result<bool, RegError> {
    guard(root)?;
    let mut changed = false;
    for (flags, _) in proxy_views(identity, Path::new(identity.filedlg_proxy_dll_name)) {
        let root = View { root, flags };
        for slot in SLOTS {
            if let Some(key) = RegKey::open(root, slot)? {
                if key
                    .string("")?
                    .is_some_and(|p| owned(proxy_name(identity, flags), Path::new(&p)))
                    && key.counts()?.0 == 0
                {
                    drop(key);
                    remove(root, slot)?;
                    changed = true;
                }
            }
        }
    }
    Ok(changed)
}

pub fn self_heal_if_host_missing_at(
    root: &ClassesRoot,
    identity: &Identity,
    host_exe: &Path,
) -> Result<bool, RegError> {
    guard(root)?;
    if host_exe.is_file() {
        Ok(false)
    } else {
        disable_at(root, identity)
    }
}

pub fn query_current(exe_path: &Path) -> Result<RegState, RegError> {
    let dll = expected_proxy_dll(exe_path, CURRENT).ok_or(RegError::InvalidDll)?;
    query_at(&ClassesRoot::current_user_classes(), CURRENT, &dll)
}

pub fn set_current(exe_path: &Path, enable: bool) -> Result<RegState, RegError> {
    if enable {
        return enable_current(exe_path, enable_at);
    }
    let dll = expected_proxy_dll(exe_path, CURRENT).ok_or(RegError::InvalidDll)?;
    let root = ClassesRoot::current_user_classes();
    disable_at(&root, CURRENT)?;
    query_at(&root, CURRENT, &dll)
}

pub fn switch_current(exe_path: &Path) -> Result<RegState, RegError> {
    enable_current(exe_path, switch_at)
}

fn enable_current(
    exe_path: &Path,
    register: fn(&ClassesRoot, &Identity, &Path) -> Result<(), RegError>,
) -> Result<RegState, RegError> {
    let dll = expected_proxy_dll(exe_path, CURRENT).ok_or(RegError::InvalidDll)?;
    let root = ClassesRoot::current_user_classes();
    if !exe_path.is_file() {
        return Err(RegError::MissingHost);
    }
    if !dll.is_file() {
        return Err(RegError::InvalidDll);
    }
    register(&root, CURRENT, &dll)?;
    query_at(&root, CURRENT, &dll)
}

#[cfg(test)]
mod tests;
