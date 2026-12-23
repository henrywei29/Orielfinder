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
    #[cfg(any(test, feature = "release"))]
    pub(crate) fn current_user_software() -> Self {
        Self {
            subkey: "Software".into(),
            is_system_classes: true,
        }
    }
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
    pub(crate) fn subkey(&self) -> &str {
        &self.subkey
    }
}

pub(crate) fn enabled(identity: &Identity) -> Result<(), DfmError> {
    if identity.allows_default_associations {
        Ok(())
    } else {
        Err(DfmError::Disabled)
    }
}
pub(crate) fn guard_root(root: &ClassesRoot) -> Result<(), DfmError> {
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
const WIN_E_CLASS: &str = r"CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Verb(&'static str, &'static str);

const VERBS: [Verb; 5] = [
    Verb(SHELL_OPEN_CLASSES[0], "open"),
    Verb(SHELL_OPEN_CLASSES[1], "open"),
    Verb(SHELL_OPEN_CLASSES[2], "open"),
    Verb("Folder", "explore"),
    Verb(WIN_E_CLASS, "opennewwindow"),
];

impl Verb {
    fn path(self) -> String {
        format!(r"{}\shell\{}", self.0, self.1)
    }
    fn command_path(self) -> String {
        format!(r"{}\command", self.path())
    }
    fn command(self, exe: &str) -> String {
        if self.0 == WIN_E_CLASS {
            format!(r#""{exe}""#)
        } else {
            format!(r#""{exe}" "%1""#)
        }
    }
    fn matches(self, identity: &Identity, command: &str, delegate: Option<&str>) -> bool {
        let Some((exe, _)) = command.strip_prefix('"').and_then(|s| s.split_once('"')) else {
            return false;
        };
        delegate == Some("")
            && Path::new(exe).is_absolute()
            && command == self.command(exe)
            && command_matches_exe_name(command, identity.exe_name)
    }
}

pub(crate) struct Key(HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: this handle was transferred by a successful open/create and is closed once.
        let _ = unsafe { RegCloseKey(self.0) };
    }
}
impl Key {
    pub(crate) fn open(root: &ClassesRoot, relative: &str) -> Result<Option<Self>, DfmError> {
        Self::open_with(root, relative, KEY_READ)
    }
    pub(crate) fn open_with(
        root: &ClassesRoot,
        relative: &str,
        access: REG_SAM_FLAGS,
    ) -> Result<Option<Self>, DfmError> {
        guard_root(root)?;
        let path = HSTRING::from(format!(r"{}\{relative}", root.subkey));
        let mut handle = HKEY::default();
        // SAFETY: HKCU is borrowed, the path is terminated, and the output lives through the call.
        let status = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, &path, 0, access, &mut handle) };
        if missing(status) {
            return Ok(None);
        }
        win32(status)?;
        Ok(Some(Self(handle)))
    }
    pub(crate) fn create(root: &ClassesRoot, relative: &str) -> Result<Self, DfmError> {
        Self::create_with_status(root, relative).map(|(key, _)| key)
    }
    pub(crate) fn create_with_status(
        root: &ClassesRoot,
        relative: &str,
    ) -> Result<(Self, bool), DfmError> {
        guard_root(root)?;
        let path = HSTRING::from(format!(r"{}\{relative}", root.subkey));
        let mut handle = HKEY::default();
        let mut disposition = REG_CREATE_KEY_DISPOSITION::default();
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
                Some(&mut disposition),
            )
        })?;
        Ok((Self(handle), disposition == REG_CREATED_NEW_KEY))
    }
    pub(crate) fn set(&self, name: &str, text: &str) -> Result<(), DfmError> {
        self.set_typed(name, text, REG_SZ)
    }
    pub(crate) fn set_typed(
        &self,
        name: &str,
        text: &str,
        kind: REG_VALUE_TYPE,
    ) -> Result<(), DfmError> {
        let bytes: Vec<_> = text
            .encode_utf16()
            .chain(Some(0))
            .flat_map(u16::to_le_bytes)
            .collect();
        self.set_raw(name, kind, &bytes)
    }
    pub(crate) fn set_raw(
        &self,
        name: &str,
        kind: REG_VALUE_TYPE,
        bytes: &[u8],
    ) -> Result<(), DfmError> {
        // SAFETY: owned live key, terminated name and a live buffer of the supplied type.
        win32(unsafe { RegSetValueExW(self.0, &HSTRING::from(name), 0, kind, Some(bytes)) })
    }
    #[cfg(any(test, feature = "release"))]
    pub(crate) fn delete_value(&self, name: &str) -> Result<(), DfmError> {
        // SAFETY: live owned key and a terminated value name.
        let status = unsafe { RegDeleteValueW(self.0, &HSTRING::from(name)) };
        if missing(status) {
            Ok(())
        } else {
            win32(status)
        }
    }
    pub(crate) fn raw(&self, name: &str) -> Result<Option<(REG_VALUE_TYPE, Vec<u8>)>, DfmError> {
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
        bytes.truncate(len as usize);
        Ok(Some((kind, bytes)))
    }
    pub(crate) fn string(&self, name: &str) -> Result<Option<String>, DfmError> {
        let Some((kind, bytes)) = self.raw(name)? else {
            return Ok(None);
        };
        if kind != REG_SZ && kind != REG_EXPAND_SZ {
            return Ok(None);
        }
        let units: Vec<_> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| u16::from_le_bytes(*b))
            .take_while(|&u| u != 0)
            .collect();
        Ok(Some(String::from_utf16_lossy(&units)))
    }

    pub(crate) fn counts(&self) -> Result<(u32, u32), DfmError> {
        let (mut subkeys, mut values) = (0, 0);
        // SAFETY: live owned key and initialized subkey and value count outputs.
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

pub(crate) fn empty(root: &ClassesRoot, relative: &str) -> Result<bool, DfmError> {
    let Some(key) = Key::open(root, relative)? else {
        return Ok(false);
    };
    Ok(key.counts()? == (0, 0))
}

pub(crate) fn delete_leaf(root: &ClassesRoot, relative: &str) -> Result<(), DfmError> {
    guard_root(root)?;
    let path = HSTRING::from(format!(r"{}\{relative}", root.subkey));
    // SAFETY: guarded HKCU path, NUL-terminated. RegDeleteKeyW never recurses.
    let status = unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, &path) };
    if missing(status) {
        Ok(())
    } else {
        win32(status)
    }
}

fn prune_empty(root: &ClassesRoot, verb: Verb) -> Result<(), DfmError> {
    let path = verb.path();
    let mut relative = path.as_str();
    while empty(root, relative)? {
        delete_leaf(root, relative)?;
        if verb.0 != WIN_E_CLASS || relative == WIN_E_CLASS {
            break;
        }
        let Some((parent, _)) = relative.rsplit_once('\\') else {
            break;
        };
        relative = parent;
    }
    Ok(())
}

pub(crate) fn notify(notify_shell: bool) {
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
fn owned_command(identity: &Identity, root: &ClassesRoot, verb: Verb) -> Result<bool, DfmError> {
    let Some(key) = Key::open(root, &verb.command_path())? else {
        return Ok(false);
    };
    // Only the default value and DelegateExecute. Preserve any additional metadata.
    if key.counts()? != (0, 2) {
        return Ok(false);
    }
    let Some(command) = key.string("")? else {
        return Ok(false);
    };
    Ok(verb.matches(
        identity,
        &command,
        key.string("DelegateExecute")?.as_deref(),
    ))
}

fn is_default_at(identity: &Identity, root: &ClassesRoot) -> Result<bool, DfmError> {
    enabled(identity)?;
    guard_root(root)?;
    for verb in VERBS {
        if !owned_command(identity, root, verb)? {
            return Ok(false);
        }
    }
    Ok(true)
}

fn leftovers_at(identity: &Identity, root: &ClassesRoot) -> Result<Vec<Verb>, DfmError> {
    enabled(identity)?;
    guard_root(root)?;
    let mut leftovers = Vec::new();
    for verb in VERBS {
        if empty(root, &verb.path())? {
            leftovers.push(verb);
        }
    }
    Ok(leftovers)
}
pub(crate) fn exe_text(exe: &Path) -> Result<&str, DfmError> {
    exe.to_str()
        .filter(|s| {
            exe.is_absolute() && !s.contains(['\0', '\r', '\n', '"']) && exe.file_name().is_some()
        })
        .ok_or(DfmError::InvalidExePath)
}
fn generate_set_default_reg(root: &ClassesRoot, exe: &Path) -> Result<String, DfmError> {
    guard_root(root)?;
    let exe = exe_text(exe)?;
    let mut out = REG_HEADER.to_owned();
    for verb in VERBS {
        let command = verb.command(exe).replace('\\', "\\\\").replace('"', "\\\"");
        out.push_str(&format!(
            "[HKEY_CURRENT_USER\\{}\\{}]\r\n@=\"{command}\"\r\n\"DelegateExecute\"=\"\"\r\n\r\n",
            root.subkey,
            verb.command_path()
        ));
    }
    Ok(out)
}

fn has_single_child_and_no_values(root: &ClassesRoot, path: &str) -> Result<bool, DfmError> {
    let Some(key) = Key::open(root, path)? else {
        return Ok(false);
    };
    Ok(key.counts()? == (1, 0))
}

// An empty HKCU verb shadows the system verb. Select the highest safe key at
// export time, since a .reg import cannot check ownership or prune conditionally.
fn restore_targets(identity: &Identity, root: &ClassesRoot) -> Result<Vec<String>, DfmError> {
    enabled(identity)?;
    guard_root(root)?;
    let mut targets = Vec::new();
    for verb in VERBS {
        let mut path = verb.path();
        if owned_command(identity, root, verb)? {
            if !has_single_child_and_no_values(root, &path)? {
                targets.push(verb.command_path());
                continue;
            }
        } else if !empty(root, &path)? {
            continue;
        }
        if verb.0 == WIN_E_CLASS {
            let shell = format!(r"{WIN_E_CLASS}\shell");
            if has_single_child_and_no_values(root, &shell)? {
                path = if has_single_child_and_no_values(root, WIN_E_CLASS)? {
                    WIN_E_CLASS.to_owned()
                } else {
                    shell
                };
            }
        }
        targets.push(path);
    }
    Ok(targets)
}

fn generate_restore_reg(root: &ClassesRoot, targets: &[String]) -> String {
    let mut out = REG_HEADER.to_owned();
    for path in targets {
        out.push_str(&format!(
            "[-HKEY_CURRENT_USER\\{}\\{path}]\r\n",
            root.subkey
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
    let exe = exe_text(exe)?;
    for verb in VERBS {
        let key = Key::create(root, &verb.command_path())?;
        key.set("", &verb.command(exe))?;
        key.set("DelegateExecute", "")?;
    }
    notify(notify_shell);
    is_default_at(identity, root)
}
fn unset_at(identity: &Identity, root: &ClassesRoot, notify_shell: bool) -> Result<bool, DfmError> {
    enabled(identity)?;
    guard_root(root)?;
    for verb in VERBS {
        if owned_command(identity, root, verb)? {
            delete_leaf(root, &verb.command_path())?;
            prune_empty(root, verb)?;
        }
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
    for verb in leftovers_at(identity, root)? {
        prune_empty(root, verb)?;
    }
    notify(notify_shell);
    Ok(leftovers_at(identity, root)?.is_empty())
}

pub fn can_change_default_associations() -> bool {
    CURRENT.allows_default_associations
}
fn owns_folder_open_at(identity: &Identity, root: &ClassesRoot) -> bool {
    enabled(identity)
        .and_then(|_| guard_root(root))
        .and_then(|_| owned_command(identity, root, Verb("Folder", "open")))
        .unwrap_or(false)
}

pub fn owns_folder_open() -> bool {
    owns_folder_open_at(CURRENT, &ClassesRoot::current_user_classes())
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
    leftovers_at(CURRENT, &ClassesRoot::current_user_classes())
        .unwrap_or_default()
        .into_iter()
        .map(|verb| verb.0)
        .collect()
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
    Ok(generate_restore_reg(
        &root,
        &restore_targets(CURRENT, &root)?,
    ))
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
    pub any_owned: bool,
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
        SettingsAction::ExportRestore => Some(generate_restore_reg(
            root,
            &restore_targets(identity, root)?,
        )),
    };
    let mut owned = 0;
    for verb in VERBS {
        owned += usize::from(owned_command(identity, root, verb)?);
    }
    Ok(SettingsState {
        is_default: owned == VERBS.len(),
        any_owned: owned != 0,
        leftovers: !leftovers_at(identity, root)?.is_empty(),
        reg,
    })
}

#[cfg(test)]
#[path = "default_fm_tests.rs"]
pub(crate) mod tests;
