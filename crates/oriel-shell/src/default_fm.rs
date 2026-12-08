//! Default-folder associations. Dev entry points return before any registry API.
use oriel_core::identity::{Identity, CURRENT};
use std::{fmt, path::Path};
use windows::{
    core::{HSTRING, PCWSTR, PWSTR},
    Win32::{Foundation::*, System::Registry::*, UI::Shell::*},
};

pub const SHELL_OPEN_CLASSES: [&str; 3] = ["Folder", "Directory", "Drive"];
const TEST_PREFIX: &str = r"Software\OrielFolderDevTest\";
const REG_HEADER: &str = "Windows Registry Editor Version 5.00\r\n\r\n";

#[derive(Debug, PartialEq, Eq)]
pub enum DfmError {
    Disabled,
    RealRootForbiddenInDev,
    InvalidTestRoot,
    InvalidExePath,
    Registry(u32),
}
impl fmt::Display for DfmError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Disabled => f.write_str("default associations are disabled for this identity"),
            Self::RealRootForbiddenInDev => f.write_str("Dev cannot access system classes"),
            Self::InvalidTestRoot => {
                f.write_str("expected an isolated OrielFolderDevTest run subkey")
            }
            Self::InvalidExePath => f.write_str(
                "expected an absolute executable path without control characters or quotes",
            ),
            Self::Registry(code) => write!(f, "registry error {code}"),
        }
    }
}
impl std::error::Error for DfmError {}

#[derive(Debug)]
pub struct ClassesRoot {
    subkey: String,
    is_system_classes: bool,
}
impl ClassesRoot {
    /// Constructs a path only; does not open the registry.
    pub fn current_user_classes() -> Self {
        Self {
            subkey: r"Software\Classes".into(),
            is_system_classes: true,
        }
    }
    pub fn test_hkcu(subkey: &str) -> Result<Self, DfmError> {
        let prefix = subkey.get(..TEST_PREFIX.len());
        if !prefix.is_some_and(|p| p.eq_ignore_ascii_case(TEST_PREFIX))
            || subkey.len() == TEST_PREFIX.len()
            || subkey.contains("..")
            || subkey.contains(['\0', '\r', '\n', '/', ':', '"', '[', ']'])
            || subkey
                .split('\\')
                .any(|part| part.is_empty() || part == ".")
        {
            return Err(DfmError::InvalidTestRoot);
        }
        Ok(Self {
            subkey: subkey.into(),
            is_system_classes: false,
        })
    }
    pub fn is_system_classes(&self) -> bool {
        self.is_system_classes
    }
}

fn enabled(identity: &Identity) -> Result<(), DfmError> {
    if identity.allows_default_associations {
        Ok(())
    } else {
        Err(DfmError::Disabled)
    }
}
fn guard_root(root: &ClassesRoot) -> Result<(), DfmError> {
    if !CURRENT.allows_default_associations && root.is_system_classes() {
        Err(DfmError::RealRootForbiddenInDev)
    } else {
        Ok(())
    }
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
fn open_path(class: &str) -> String {
    format!(r"{class}\shell\open")
}
fn command_path(class: &str) -> String {
    format!(r"{}\command", open_path(class))
}

struct Key(HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: this handle was transferred by a successful open/create and is closed once.
        let _ = unsafe { RegCloseKey(self.0) };
    }
}
impl Key {
    fn open(root: &ClassesRoot, relative: &str) -> Result<Option<Self>, DfmError> {
        guard_root(root)?;
        let path = HSTRING::from(format!(r"{}\{relative}", root.subkey));
        let mut handle = HKEY::default();
        // SAFETY: HKCU is borrowed, the path is terminated, and the output lives through the call.
        let status = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, &path, 0, KEY_READ, &mut handle) };
        if missing(status) {
            return Ok(None);
        }
        win32(status)?;
        Ok(Some(Self(handle)))
    }
    fn create(root: &ClassesRoot, relative: &str) -> Result<Self, DfmError> {
        guard_root(root)?;
        let path = HSTRING::from(format!(r"{}\{relative}", root.subkey));
        let mut handle = HKEY::default();
        // SAFETY: only the guarded HKCU root is used; live path and output; returned handle is owned.
        win32(unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                &path,
                0,
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_READ | KEY_WRITE,
                None,
                &mut handle,
                None,
            )
        })?;
        Ok(Self(handle))
    }
    fn set(&self, name: &str, text: &str) -> Result<(), DfmError> {
        let name = HSTRING::from(name);
        let bytes: Vec<_> = text
            .encode_utf16()
            .chain(Some(0))
            .flat_map(u16::to_le_bytes)
            .collect();
        // SAFETY: owned live key, terminated value name, and a REG_SZ buffer including its NUL.
        win32(unsafe { RegSetValueExW(self.0, &name, 0, REG_SZ, Some(&bytes)) })
    }
    fn string(&self, name: &str) -> Result<Option<String>, DfmError> {
        let name = HSTRING::from(name);
        let mut kind = REG_VALUE_TYPE::default();
        let mut len = 0;
        // SAFETY: owned live key and name; writable type/size outputs, no data buffer yet.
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
        // SAFETY: initialized output storage has exactly len bytes; no pointer is retained.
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
}

#[derive(Debug, Default)]
struct OpenShape {
    values: u32,
    subkeys: Vec<String>,
}
fn shape(root: &ClassesRoot, relative: &str) -> Result<Option<OpenShape>, DfmError> {
    guard_root(root)?;
    let Some(key) = Key::open(root, relative)? else {
        return Ok(None);
    };
    let mut out = OpenShape::default();
    // SAFETY: live owned key; only value count is requested in initialized storage.
    win32(unsafe {
        RegQueryInfoKeyW(
            key.0,
            PWSTR::null(),
            None,
            None,
            None,
            None,
            None,
            Some(&mut out.values),
            None,
            None,
            None,
            None,
        )
    })?;
    for index in 0..u32::MAX {
        let mut name = [0u16; 256];
        let mut len = name.len() as u32;
        // SAFETY: live key and bounded writable name/length outputs; no mutation.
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
        win32(status)?;
        out.subkeys
            .push(String::from_utf16_lossy(&name[..len as usize]));
    }
    Ok(Some(out))
}
fn delete(root: &ClassesRoot, relative: &str, tree: bool) -> Result<(), DfmError> {
    guard_root(root)?;
    let path = HSTRING::from(format!(r"{}\{relative}", root.subkey));
    // SAFETY: deletes only the caller's specific open/command path beneath the guarded HKCU root.
    let status = unsafe {
        if tree {
            RegDeleteTreeW(HKEY_CURRENT_USER, &path)
        } else {
            RegDeleteKeyW(HKEY_CURRENT_USER, &path)
        }
    };
    if missing(status) {
        Ok(())
    } else {
        win32(status)
    }
}
fn notify(notify_shell: bool) {
    if notify_shell {
        // SAFETY: association-change broadcast carries no pointers and retains no data.
        unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST | SHCNF_FLUSH, None, None) };
    }
}

/// Matches only argv[0]'s filename; directory names and later arguments do not count.
pub fn command_matches_exe_name(command: &str, expected_exe_name: &str) -> bool {
    if command.contains(['\0', '\r', '\n']) {
        return false;
    }
    let units: Vec<_> = command.encode_utf16().collect();
    oriel_core::launch::tokenize(&units)
        .first()
        .is_some_and(|token| {
            Path::new(&token.text)
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|name| name.eq_ignore_ascii_case(expected_exe_name))
        })
}
fn is_default_at(identity: &Identity, root: &ClassesRoot) -> Result<bool, DfmError> {
    enabled(identity)?;
    guard_root(root)?;
    let command = Key::open(root, &command_path(SHELL_OPEN_CLASSES[0]))?
        .map(|key| key.string(""))
        .transpose()?
        .flatten();
    Ok(command.is_some_and(|command| command_matches_exe_name(&command, identity.exe_name)))
}
fn leftovers_at(identity: &Identity, root: &ClassesRoot) -> Result<Vec<&'static str>, DfmError> {
    enabled(identity)?;
    guard_root(root)?;
    let mut classes = Vec::new();
    for class in SHELL_OPEN_CLASSES {
        if shape(root, &open_path(class))?.is_some_and(|s| s.values == 0 && s.subkeys.is_empty()) {
            classes.push(class);
        }
    }
    Ok(classes)
}
fn exe_text(exe: &Path) -> Result<&str, DfmError> {
    exe.to_str()
        .filter(|s| {
            exe.is_absolute() && !s.contains(['\0', '\r', '\n', '"']) && exe.file_name().is_some()
        })
        .ok_or(DfmError::InvalidExePath)
}
fn generate_set_default_reg(root: &ClassesRoot, exe: &Path) -> Result<String, DfmError> {
    let command = format!("\"{}\" \"%1\"", exe_text(exe)?)
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    let mut out = REG_HEADER.to_owned();
    for class in SHELL_OPEN_CLASSES {
        out.push_str(&format!(
            "[HKEY_CURRENT_USER\\{}\\{}]\r\n@=\"{command}\"\r\n\"DelegateExecute\"=\"\"\r\n\r\n",
            root.subkey,
            command_path(class)
        ));
    }
    Ok(out)
}
fn delete_open(s: Option<&OpenShape>) -> bool {
    s.is_none_or(|s| {
        s.values == 0
            && (s.subkeys.is_empty()
                || s.subkeys.len() == 1 && s.subkeys[0].eq_ignore_ascii_case("command"))
    })
}
fn restore_targets(root: &ClassesRoot) -> Result<Vec<(&'static str, bool)>, DfmError> {
    guard_root(root)?;
    Ok(SHELL_OPEN_CLASSES
        .into_iter()
        .map(|class| {
            // A failed inspection can only remove command, never someone else's open metadata.
            let whole = shape(root, &open_path(class))
                .map(|s| delete_open(s.as_ref()))
                .unwrap_or(false);
            (class, whole)
        })
        .collect())
}
fn generate_restore_reg(root: &ClassesRoot, targets: &[(&str, bool)]) -> String {
    if targets.iter().all(|(_, whole)| *whole) {
        return generate_repair_leftover_reg(
            root,
            &targets.iter().map(|(class, _)| *class).collect::<Vec<_>>(),
        );
    }
    let mut out = REG_HEADER.to_owned();
    for &(class, whole) in targets {
        out.push_str(&format!(
            "[-HKEY_CURRENT_USER\\{}\\{}]\r\n",
            root.subkey,
            if whole {
                open_path(class)
            } else {
                command_path(class)
            }
        ));
    }
    out
}
fn generate_repair_leftover_reg(root: &ClassesRoot, classes: &[&str]) -> String {
    let mut out = REG_HEADER.to_owned();
    for class in classes {
        out.push_str(&format!(
            "[-HKEY_CURRENT_USER\\{}\\{}]\r\n",
            root.subkey,
            open_path(class)
        ));
    }
    out
}
fn set_at(
    identity: &Identity,
    root: &ClassesRoot,
    exe: &Path,
    notify_shell: bool,
) -> Result<bool, DfmError> {
    enabled(identity)?;
    guard_root(root)?;
    let command = format!("\"{}\" \"%1\"", exe_text(exe)?);
    for class in SHELL_OPEN_CLASSES {
        let key = Key::create(root, &command_path(class))?;
        key.set("", &command)?;
        key.set("DelegateExecute", "")?;
    }
    notify(notify_shell);
    is_default_at(identity, root)
}
fn unset_at(identity: &Identity, root: &ClassesRoot, notify_shell: bool) -> Result<bool, DfmError> {
    enabled(identity)?;
    guard_root(root)?;
    for (class, whole) in restore_targets(root)? {
        delete(
            root,
            &if whole {
                open_path(class)
            } else {
                command_path(class)
            },
            true,
        )?;
    }
    notify(notify_shell);
    Ok(!is_default_at(identity, root)?)
}
fn remove_at(
    identity: &Identity,
    root: &ClassesRoot,
    notify_shell: bool,
) -> Result<bool, DfmError> {
    enabled(identity)?;
    guard_root(root)?;
    for class in leftovers_at(identity, root)? {
        delete(root, &open_path(class), false)?;
    }
    notify(notify_shell);
    Ok(leftovers_at(identity, root)?.is_empty())
}

pub fn can_change_default_associations() -> bool {
    CURRENT.allows_default_associations
}
pub fn is_default() -> bool {
    if !can_change_default_associations() {
        return false;
    }
    is_default_at(CURRENT, &ClassesRoot::current_user_classes()).unwrap_or(false)
}
pub fn find_leftover_open_keys() -> Vec<&'static str> {
    if !can_change_default_associations() {
        return vec![];
    }
    leftovers_at(CURRENT, &ClassesRoot::current_user_classes()).unwrap_or_default()
}
pub fn has_leftover_open_keys() -> bool {
    if !can_change_default_associations() {
        return false;
    }
    !is_default() && !find_leftover_open_keys().is_empty()
}
pub fn set_as_default(exe_path: &Path) -> Result<bool, DfmError> {
    enabled(CURRENT)?;
    set_at(
        CURRENT,
        &ClassesRoot::current_user_classes(),
        exe_path,
        true,
    )
}
pub fn unset_default() -> Result<bool, DfmError> {
    enabled(CURRENT)?;
    unset_at(CURRENT, &ClassesRoot::current_user_classes(), true)
}
pub fn remove_leftover_open_keys() -> Result<bool, DfmError> {
    enabled(CURRENT)?;
    remove_at(CURRENT, &ClassesRoot::current_user_classes(), true)
}
pub fn export_set_default_reg(exe_path: &Path) -> Result<String, DfmError> {
    enabled(CURRENT)?;
    let root = ClassesRoot::current_user_classes();
    guard_root(&root)?;
    generate_set_default_reg(&root, exe_path)
}
pub fn export_restore_reg() -> Result<String, DfmError> {
    enabled(CURRENT)?;
    let root = ClassesRoot::current_user_classes();
    Ok(generate_restore_reg(&root, &restore_targets(&root)?))
}

/// Settings uses this worker-only action model. Dev returns before opening a root.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsAction {
    Refresh,
    Enable,
    Disable,
    Repair,
    ExportSet,
    ExportRestore,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsState {
    pub is_default: bool,
    pub leftovers: bool,
    pub reg: Option<String>,
}

pub fn settings_action(action: SettingsAction, exe: &Path) -> Result<SettingsState, DfmError> {
    settings_action_at(
        CURRENT,
        &ClassesRoot::current_user_classes(),
        exe,
        action,
        true,
    )
}
fn settings_action_at(
    identity: &Identity,
    root: &ClassesRoot,
    exe: &Path,
    action: SettingsAction,
    notify_shell: bool,
) -> Result<SettingsState, DfmError> {
    enabled(identity)?;
    guard_root(root)?;
    let reg = match action {
        SettingsAction::Refresh => None,
        SettingsAction::Enable => {
            set_at(identity, root, exe, notify_shell)?;
            None
        }
        SettingsAction::Disable => {
            unset_at(identity, root, notify_shell)?;
            None
        }
        SettingsAction::Repair => {
            remove_at(identity, root, notify_shell)?;
            None
        }
        SettingsAction::ExportSet => Some(generate_set_default_reg(root, exe)?),
        SettingsAction::ExportRestore => Some(generate_restore_reg(root, &restore_targets(root)?)),
    };
    Ok(SettingsState {
        is_default: is_default_at(identity, root)?,
        leftovers: !leftovers_at(identity, root)?.is_empty(),
        reg,
    })
}

#[cfg(test)]
#[path = "default_fm_tests.rs"]
mod tests;
