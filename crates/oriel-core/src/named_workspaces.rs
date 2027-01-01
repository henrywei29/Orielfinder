//! Lazy, process-shared storage for named tab collections.
use crate::{
    session::{Session, TabKind, TabRecord},
    settings::write_atomic,
};
use serde_json::{json, Value};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Mutex, MutexGuard,
    },
    time::{SystemTime, UNIX_EPOCH},
};

const FILE: &str = "named-workspaces.json";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NamedWorkspace {
    pub id: String,
    pub name: String,
    pub session: Session,
    pub created_at: String,
    pub last_used_at: String,
}

impl NamedWorkspace {
    fn parse(value: &Value) -> Option<Self> {
        let string = |key| value.get(key)?.as_str().filter(|s| !s.trim().is_empty());
        let id = string("id")?;
        let tabs = value
            .get("tabs")?
            .as_array()?
            .iter()
            .filter_map(parse_stored_tab)
            .collect::<Vec<_>>();
        let active = value
            .get("activeTabIndex")
            .and_then(Value::as_u64)
            .map_or(0, |i| i.min(tabs.len().saturating_sub(1) as u64) as usize);
        let session = Session { tabs, active };
        Some(Self {
            id: id.into(),
            name: string("name")?.into(),
            session,
            created_at: string("createdAt")?.into(),
            last_used_at: string("lastUsedAt")?.into(),
        })
    }

    pub(crate) fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "name": self.name,
            "tabs": self.session.tabs_json(),
            "activeTabIndex": self.session.active,
            "createdAt": self.created_at,
            "lastUsedAt": self.last_used_at,
        })
    }
}

fn parse_stored_tab(value: &Value) -> Option<TabRecord> {
    // Named collections must retain every enum accepted by the backup validator.
    // Session::parse is a startup policy: it drops Settings/ActionLog and remaps
    // special views. Keep that policy unchanged for startup, not stored collections.
    let Some(view) = value
        .get("viewMode")
        .and_then(Value::as_i64)
        .and_then(crate::view_mode::ViewMode::from_i64)
    else {
        // Older v2 collections can omit mode/size on Home records. Preserve
        // their original TabRecord defaults instead of dropping those tabs.
        return TabRecord::parse(value);
    };
    // Preserve the existing lexical fallback for virtual paths, without resurrecting
    // a folder view on a tab that was deliberately restored to Home.
    let virtual_path = value
        .get("path")
        .and_then(Value::as_str)
        .and_then(crate::location::VirtualLocation::parse)
        .is_some();
    if virtual_path {
        let mut neutral = value.clone();
        neutral["viewMode"] = 0.into();
        return TabRecord::parse(&neutral);
    }
    let path = value.get("path").and_then(Value::as_str);
    let kind = match value.get("kind") {
        Some(Value::String(s)) if s == "folder" => TabKind::Folder,
        Some(Value::String(s)) if s == "home" => TabKind::Home,
        Some(Value::String(s)) if s == "bin" => TabKind::Bin,
        Some(Value::String(s)) if s == "disk" => TabKind::Disk,
        None | Some(Value::Null) if path.is_some_and(|s| !s.trim().is_empty()) => TabKind::Folder,
        None | Some(Value::Null) => TabKind::Home,
        _ => return None,
    };
    // Empty path/header strings are legal legacy backup data. This is storage
    // decoding, so do not drop a valid record because startup cannot navigate it.
    Some(TabRecord {
        id: value
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .into(),
        header: value
            .get("header")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .into(),
        path: if matches!(kind, TabKind::Folder | TabKind::Disk) {
            Some(path?.into())
        } else {
            None
        },
        view,
        icon_size: value
            .get("iconSize")
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .filter(|n| *n > 0)
            .unwrap_or_else(|| view.icon_pixel_size()),
        kind,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenameResult {
    Renamed,
    Conflict,
    Ignored,
}

#[derive(Debug, PartialEq, Eq)]
pub enum SaveResult {
    Empty,
    Missing,
    Confirm(NamedWorkspace),
    Saved {
        entry: NamedWorkspace,
        overwrite: bool,
    },
}

pub struct NamedWorkspaceStore {
    // A settings import holds both stores' locks until the two-file transaction commits.
    pub(crate) path: PathBuf,
    pub(crate) entries: Mutex<Option<Vec<NamedWorkspace>>>,
    pub(crate) closed: AtomicBool,
    save_allowed: AtomicBool,
}

impl NamedWorkspaceStore {
    /// File I/O begins with the first operation, not construction.
    pub fn new(data: &Path) -> Self {
        Self {
            path: data.join(FILE),
            entries: Mutex::new(None),
            closed: AtomicBool::new(false),
            save_allowed: AtomicBool::new(true),
        }
    }

    pub fn list(&self) -> Vec<NamedWorkspace> {
        let mut entries = self.entries().as_ref().cloned().unwrap_or_default();
        entries.retain(|entry| entry.id != "_autosave");
        entries.sort_by(|a, b| b.last_used_at.cmp(&a.last_used_at));
        entries
    }

    /// Worker-only, strict snapshot for export/safety copies. Unlike list(), this
    /// propagates read/parse failures without recovery, renames or cache changes.
    pub fn snapshot_for_backup(&self) -> io::Result<Vec<NamedWorkspace>> {
        let mut entries = self.snapshot_for_import()?;
        entries.retain(|entry| entry.id != "_autosave");
        entries.sort_by(|a, b| b.last_used_at.cmp(&a.last_used_at));
        Ok(entries)
    }

    // Reserved entries are not exported, but their names still participate in merging.
    pub(crate) fn snapshot_for_import(&self) -> io::Result<Vec<NamedWorkspace>> {
        let current = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        if self.closed.load(Ordering::Acquire) {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "workspace store closed",
            ));
        }
        let disk = self.read_backup_file()?;
        Ok(current.as_ref().cloned().unwrap_or(disk))
    }

    /// Worker-only, strict atomic merge. Never recover/rename a corrupt file during import.
    /// Replace by id or append; on a case-insensitive name collision with another id,
    /// append the first free ` (2)`, ` (3)`, ... suffix to the incoming name.
    /// Existing entries, including a reserved autosave entry, are preserved.
    pub fn merge_imported(&self, incoming: &[NamedWorkspace]) -> io::Result<()> {
        let mut current = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        if self.closed.load(Ordering::Acquire) {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "workspace store closed",
            ));
        }
        self.check_writable()?;
        let original = self.original_bytes()?;
        let disk = Self::read_for_import(original.as_deref())?;
        let next = Self::merged_import(current.as_deref().unwrap_or(&disk), incoming)?;
        if incoming.is_empty() {
            return Ok(());
        }
        crate::config_backup::write_bytes_atomic(
            &self.path,
            &Self::import_bytes(&next, original.as_deref())?,
        )?;
        *current = Some(next);
        Ok(())
    }

    pub(crate) fn read_for_import(bytes: Option<&[u8]>) -> io::Result<Vec<NamedWorkspace>> {
        let Some(bytes) = bytes else {
            return Ok(Vec::new());
        };
        let values: Vec<Value> = serde_json::from_slice(bytes)?;
        let mut ids = std::collections::HashSet::new();
        values
            .iter()
            .map(|value| {
                NamedWorkspace::parse(value)
                    .filter(|w| {
                        value
                            .get("tabs")
                            .and_then(Value::as_array)
                            .is_some_and(|tabs| tabs.len() == w.session.tabs.len())
                            && ids.insert(w.id.clone())
                    })
                    .ok_or_else(|| {
                        io::Error::new(io::ErrorKind::InvalidData, "invalid workspace store")
                    })
            })
            .collect()
    }

    fn read_backup_file(&self) -> io::Result<Vec<NamedWorkspace>> {
        Self::read_for_import(self.original_bytes()?.as_deref())
    }

    fn original_bytes(&self) -> io::Result<Option<Vec<u8>>> {
        match fs::read(&self.path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub(crate) fn merged_import(
        current: &[NamedWorkspace],
        incoming: &[NamedWorkspace],
    ) -> io::Result<Vec<NamedWorkspace>> {
        crate::config_backup::validate_imported_workspaces(incoming)?;
        let mut next = current.to_vec();
        for entry in incoming {
            let mut entry = entry.clone();
            let base = entry.name.clone();
            let mut suffix = 2;
            while next
                .iter()
                .any(|w| w.id != entry.id && w.name.to_lowercase() == entry.name.to_lowercase())
            {
                entry.name = format!("{base} ({suffix})");
                suffix += 1;
            }
            if let Some(index) = next.iter().position(|w| w.id == entry.id) {
                next[index] = entry;
            } else {
                next.push(entry);
            }
        }
        Ok(next)
    }

    pub(crate) fn check_writable(&self) -> io::Result<()> {
        if !self.save_allowed.load(Ordering::Acquire) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "workspace backup failed",
            ));
        }
        Ok(())
    }

    // Keep extensions on disk only. Do not expose arbitrary fields in portable exports.
    pub(crate) fn import_bytes(
        entries: &[NamedWorkspace],
        original: Option<&[u8]>,
    ) -> io::Result<Vec<u8>> {
        fn preserve(new: &mut Value, old: &Value) {
            if let (Some(new), Some(old)) = (new.as_object_mut(), old.as_object()) {
                for (key, value) in old {
                    if !new.contains_key(key) {
                        new.insert(key.clone(), value.clone());
                    }
                }
            }
        }
        let old: Vec<Value> = serde_json::from_slice(original.unwrap_or(b"[]"))?;
        let by_id: std::collections::HashMap<_, _> = old
            .iter()
            .filter_map(|v| Some((v["id"].as_str()?, v)))
            .collect();
        let mut rows = Vec::with_capacity(entries.len());
        for entry in entries {
            let mut row = entry.to_json();
            if let Some(previous) = by_id.get(entry.id.as_str()) {
                preserve(&mut row, previous);
                if let (Some(tabs), Some(before)) =
                    (row["tabs"].as_array_mut(), previous["tabs"].as_array())
                {
                    for (index, tab) in tabs.iter_mut().enumerate() {
                        let id = tab["id"].as_str().unwrap_or_default();
                        let source = if id.is_empty() {
                            before
                                .get(index)
                                .filter(|t| t["id"].as_str().unwrap_or_default().is_empty())
                        } else {
                            before.iter().find(|t| t["id"] == id)
                        };
                        if let Some(source) = source {
                            preserve(tab, source);
                        }
                    }
                }
            }
            rows.push(row);
        }
        Ok(serde_json::to_vec_pretty(&rows)?)
    }

    pub fn find(&self, name: &str) -> Option<NamedWorkspace> {
        let name = name.trim().to_lowercase();
        self.entries()
            .as_ref()?
            .iter()
            .find(|entry| entry.name.to_lowercase() == name)
            .cloned()
    }

    pub fn find_id(&self, id: &str) -> Option<NamedWorkspace> {
        self.entries()
            .as_ref()?
            .iter()
            .find(|entry| entry.id == id)
            .cloned()
    }

    pub fn save(&self, name: &str, session: Session) -> io::Result<Option<NamedWorkspace>> {
        Ok(match self.save_with(name, &session, |_| true)? {
            SaveResult::Saved { entry, .. } => Some(entry),
            _ => None,
        })
    }

    /// Check the confirmed identity under the same lock as the write.
    pub fn save_confirmed(
        &self,
        name: &str,
        session: &Session,
        confirmed_id: Option<&str>,
    ) -> io::Result<SaveResult> {
        self.save_with(name, session, |entry| {
            confirmed_id == entry.map(|entry| entry.id.as_str())
        })
    }

    fn save_with(
        &self,
        name: &str,
        session: &Session,
        can_save: impl FnOnce(Option<&NamedWorkspace>) -> bool,
    ) -> io::Result<SaveResult> {
        let name = name.trim();
        if name.is_empty() || session.tabs.is_empty() {
            return Ok(SaveResult::Empty);
        }
        let mut current = self.entries();
        let key = name.to_lowercase();
        let existing = current
            .as_ref()
            .and_then(|entries| entries.iter().position(|e| e.name.to_lowercase() == key));
        let original = existing.and_then(|index| current.as_ref()?.get(index));
        if !can_save(original) {
            return Ok(original
                .cloned()
                .map_or(SaveResult::Missing, SaveResult::Confirm));
        }
        let mut session = session.clone();
        session.active = session.active.min(session.tabs.len() - 1);
        let mut next = current.as_ref().cloned().unwrap_or_default();
        let now = utc_now();
        let mut entry = match existing {
            Some(index) => {
                let mut entry = next.remove(index);
                entry.name = name.into();
                entry.session = session;
                entry
            }
            None => NamedWorkspace {
                id: new_id(),
                name: name.into(),
                session,
                created_at: now.clone(),
                last_used_at: String::new(),
            },
        };
        entry.last_used_at = now;
        next.insert(0, entry.clone());
        self.commit(&mut current, next)?;
        Ok(SaveResult::Saved {
            entry,
            overwrite: existing.is_some(),
        })
    }

    pub fn rename(&self, id: &str, name: &str) -> io::Result<RenameResult> {
        let name = name.trim();
        if name.is_empty() {
            return Ok(RenameResult::Ignored);
        }
        let mut current = self.entries();
        let mut next = current.as_ref().cloned().unwrap_or_default();
        let Some(index) = next.iter().position(|entry| entry.id == id) else {
            return Ok(RenameResult::Ignored);
        };
        if next[index].name == name {
            return Ok(RenameResult::Ignored);
        }
        let key = name.to_lowercase();
        if next
            .iter()
            .any(|e| e.id != id && e.name.to_lowercase() == key)
        {
            return Ok(RenameResult::Conflict);
        }
        next[index].name = name.into();
        self.commit(&mut current, next)?;
        Ok(RenameResult::Renamed)
    }

    pub fn delete(&self, id: &str) -> io::Result<bool> {
        self.update_entry(id, false)
    }

    pub fn touch(&self, id: &str) -> io::Result<bool> {
        self.update_entry(id, true)
    }

    fn update_entry(&self, id: &str, touch: bool) -> io::Result<bool> {
        let mut current = self.entries();
        let mut next = current.as_ref().cloned().unwrap_or_default();
        let Some(index) = next.iter().position(|entry| entry.id == id) else {
            return Ok(false);
        };
        let mut entry = next.remove(index);
        if touch {
            entry.last_used_at = utc_now();
            next.insert(0, entry);
        }
        self.commit(&mut current, next)?;
        Ok(true)
    }

    fn entries(&self) -> MutexGuard<'_, Option<Vec<NamedWorkspace>>> {
        let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        if !self.closed.load(Ordering::Acquire) {
            entries.get_or_insert_with(|| self.read());
        }
        entries
    }

    pub(crate) fn close(&self) {
        let _entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        self.closed.store(true, Ordering::Release);
    }

    fn read(&self) -> Vec<NamedWorkspace> {
        let result = fs::read(&self.path).and_then(|bytes| {
            let array = serde_json::from_slice::<Vec<Value>>(&bytes)?;
            array
                .iter()
                .map(NamedWorkspace::parse)
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidData, "invalid workspace record")
                })
        });
        match result {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(error) => {
                let backup = self.path.with_file_name(format!("{FILE}.bad-{}", stamp()));
                match fs::rename(&self.path, &backup) {
                    Ok(()) => crate::log::warn(&format!(
                        "{FILE}: {error}; preserved at {}",
                        backup.display()
                    )),
                    Err(rename) => {
                        self.save_allowed.store(false, Ordering::Release);
                        crate::log::warn(&format!("{FILE}: {error}; backup failed: {rename}"))
                    }
                }
                Vec::new()
            }
        }
    }

    fn commit(
        &self,
        current: &mut Option<Vec<NamedWorkspace>>,
        next: Vec<NamedWorkspace>,
    ) -> io::Result<()> {
        if self.closed.load(Ordering::Acquire) {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "workspace store closed",
            ));
        }
        self.check_writable()?;
        write_atomic(
            &self.path,
            &Self::import_bytes(&next, self.original_bytes()?.as_deref())?,
        )?;
        *current = Some(next);
        Ok(())
    }
}

fn stamp() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
}

fn new_id() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    format!(
        "{}-{}-{}",
        stamp(),
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

fn utc_now() -> String {
    // SAFETY: GetSystemTime returns a UTC SYSTEMTIME by value.
    let t = unsafe { windows::Win32::System::SystemInformation::GetSystemTime() };
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds
    )
}
