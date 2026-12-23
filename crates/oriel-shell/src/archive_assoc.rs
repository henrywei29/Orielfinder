//! Optional archive handlers. Windows owns the user's selection.
use crate::default_fm::{
    command_matches_exe_name, delete_leaf, empty, enabled, exe_text, guard_root, notify,
    ClassesRoot, DfmError, Key,
};
use oriel_core::{identity::Identity, location::BROWSABLE_EXTENSIONS};
use std::path::Path;
use windows::Win32::System::Registry::{
    KEY_READ, KEY_SET_VALUE, REG_EXPAND_SZ, REG_SZ, REG_VALUE_TYPE,
};

const ICON: &str = r"%SystemRoot%\system32\zipfldr.dll";
const APPS: &str = "RegisteredApplications";

struct Entry {
    path: String,
    name: String,
    text: String,
    kind: REG_VALUE_TYPE,
}

impl Entry {
    fn new(path: &str, name: &str, text: &str) -> Self {
        Self {
            path: path.into(),
            name: name.into(),
            text: text.into(),
            kind: REG_SZ,
        }
    }
}

struct Registration<'a> {
    identity: &'a Identity,
    root: &'a ClassesRoot,
    exe: &'a str,
    prog: String,
    caps: String,
}

impl<'a> Registration<'a> {
    fn new(identity: &'a Identity, root: &'a ClassesRoot, exe: &'a Path) -> Result<Self, DfmError> {
        enabled(identity)?;
        guard_root(root)?;
        let name = identity.run_value_name;
        Ok(Self {
            identity,
            root,
            exe: exe_text(exe)?,
            prog: format!("{name}.Archive"),
            caps: format!(r"{name}\Capabilities"),
        })
    }

    fn entries(&self, label: &str, description: &str) -> Vec<Entry> {
        let class = format!(r"Classes\{}", self.prog);
        let mut entries = vec![
            Entry::new(&class, "", label),
            Entry {
                kind: REG_EXPAND_SZ,
                ..Entry::new(&format!(r"{class}\DefaultIcon"), "", ICON)
            },
            Entry::new(
                &format!(r"{class}\shell\open\command"),
                "",
                &format!(r#""{}" "%1""#, self.exe),
            ),
            Entry::new(&self.caps, "ApplicationName", self.identity.display_name),
            Entry::new(&self.caps, "ApplicationDescription", description),
            Entry::new(&self.caps, "ApplicationIcon", &format!("{},0", self.exe)),
        ];
        for ext in BROWSABLE_EXTENSIONS {
            entries.push(Entry::new(
                &format!(r"Classes\{ext}\OpenWithProgids"),
                &self.prog,
                "",
            ));
            entries.push(Entry::new(
                &format!(r"{}\FileAssociations", self.caps),
                ext,
                &self.prog,
            ));
        }
        entries.push(Entry::new(
            APPS,
            self.identity.run_value_name,
            &format!(r"{}\{}", self.root.subkey(), self.caps),
        ));
        entries
    }

    fn read(&self, path: &str, name: &str) -> Result<Option<String>, DfmError> {
        match Key::open(self.root, path)? {
            Some(key) => key.string(name),
            None => Ok(None),
        }
    }

    fn registered(&self) -> Result<bool, DfmError> {
        for entry in self.entries("", "") {
            let Some(value) = self.read(&entry.path, &entry.name)? else {
                return Ok(false);
            };
            // A language change need not invalidate the registered display strings.
            if entry.text.is_empty() && entry.name != self.prog {
                if value.trim().is_empty() {
                    return Ok(false);
                }
            } else if !entry.text.eq_ignore_ascii_case(&value) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn register(&self, label: &str, description: &str) -> Result<(), DfmError> {
        self.write(&self.entries(label, description))?;
        notify(self.root.is_system_classes());
        Ok(())
    }

    fn write(&self, entries: &[Entry]) -> Result<(), DfmError> {
        let mut created = Vec::new();
        let mut undo = Vec::new();
        let result = entries.iter().try_for_each(|entry| {
            // Create one component at a time so rollback preserves existing empty parents.
            for (i, _) in entry.path.match_indices('\\') {
                let parent = &entry.path[..i];
                if Key::open(self.root, parent)?.is_none()
                    && Key::create_with_status(self.root, parent)?.1
                {
                    created.push(parent);
                }
            }
            let (key, new) = Key::create_with_status(self.root, &entry.path)?;
            if new {
                created.push(&entry.path);
            }
            let old = key.raw(&entry.name)?;
            key.set_typed(&entry.name, &entry.text, entry.kind)?;
            undo.push((key, &entry.name, old));
            Ok(())
        });
        if result.is_err() {
            for (key, name, old) in undo.into_iter().rev() {
                let _ = match old {
                    Some((kind, bytes)) => key.set_raw(name, kind, &bytes),
                    None => key.delete_value(name),
                };
            }
            for path in created.into_iter().rev() {
                if empty(self.root, path) == Ok(true) {
                    let _ = delete_leaf(self.root, path);
                }
            }
        }
        result
    }

    fn unregister(&self) -> Result<(), DfmError> {
        let class = format!(r"Classes\{}", self.prog);
        let command = format!(r"{class}\shell\open\command");
        let own_class = self
            .read(&command, "")?
            .is_some_and(|v| command_matches_exe_name(&v, self.identity.exe_name));
        let own_caps = self.read(&self.caps, "ApplicationName")?.as_deref()
            == Some(self.identity.display_name)
            && self.read(&self.caps, "ApplicationIcon")?.is_some_and(|v| {
                v.strip_suffix(",0").is_some_and(|path| {
                    Path::new(path)
                        .file_name()
                        .is_some_and(|name| name.eq_ignore_ascii_case(self.identity.exe_name))
                })
            });
        let mut changed = false;
        for entry in self.entries("", "").into_iter().rev() {
            let Some(value) = self.read(&entry.path, &entry.name)? else {
                continue;
            };
            let owned = if entry.path.starts_with(&class) {
                own_class
                    && (entry.path != command
                        || command_matches_exe_name(&value, self.identity.exe_name))
                    && (entry.kind != REG_EXPAND_SZ || value.eq_ignore_ascii_case(ICON))
            } else if entry.path == self.caps {
                own_caps
            } else if entry.name == self.prog {
                true
            } else {
                value.eq_ignore_ascii_case(&entry.text)
            };
            if !owned {
                continue;
            }
            if let Some(key) = Key::open_with(self.root, &entry.path, KEY_READ | KEY_SET_VALUE)? {
                key.delete_value(&entry.name)?;
                changed = true;
            }
            let mut path = entry.path.as_str();
            while !(self.root.is_system_classes() && path == "Classes") && empty(self.root, path)? {
                delete_leaf(self.root, path)?;
                let Some((parent, _)) = path.rsplit_once('\\') else {
                    break;
                };
                path = parent;
            }
        }
        notify(changed && self.root.is_system_classes());
        Ok(())
    }
}

#[cfg(feature = "release")]
pub enum Action {
    Query,
    Register,
    Unregister,
    Open,
}

#[cfg(feature = "release")]
pub fn settings_action(
    action: Action,
    exe: &Path,
    label: &str,
    description: &str,
) -> Result<(bool, windows::core::Result<()>), DfmError> {
    use oriel_core::identity::CURRENT;
    let root = ClassesRoot::current_user_software();
    let reg = Registration::new(CURRENT, &root, exe)?;
    match action {
        Action::Register => reg.register(label, description)?,
        Action::Unregister => reg.unregister()?,
        Action::Query | Action::Open => {}
    }
    let registered = reg.registered()?;
    let launch = if registered && matches!(action, Action::Register | Action::Open) {
        let uri = format!(
            "ms-settings:defaultapps?registeredAppUser={}",
            CURRENT.run_value_name
        );
        crate::native::Apartment::initialize().and_then(|_sta| crate::native::open(Path::new(&uri)))
    } else {
        Ok(())
    };
    Ok((registered, launch))
}

#[cfg(test)]
#[path = "archive_assoc_tests.rs"]
mod tests;
