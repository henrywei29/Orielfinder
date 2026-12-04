//! Lazy, process-shared storage for named tab collections.
use crate::{
    session::{EmptyReason, Session},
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
        if id == "_autosave" {
            return None;
        }
        let session = match Session::parse(value.get("tabs")?, value.get("activeTabIndex")) {
            Ok(session) => session,
            Err(EmptyReason::Empty) => Session {
                tabs: vec![],
                active: 0,
            },
            Err(_) => return None,
        };
        Some(Self {
            id: id.into(),
            name: string("name")?.into(),
            session,
            created_at: string("createdAt")?.into(),
            last_used_at: string("lastUsedAt")?.into(),
        })
    }

    fn to_json(&self) -> Value {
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
    path: PathBuf,
    entries: Mutex<Option<Vec<NamedWorkspace>>>,
    closed: AtomicBool,
}

impl NamedWorkspaceStore {
    /// File I/O begins with the first operation, not construction.
    pub fn new(data: &Path) -> Self {
        Self {
            path: data.join(FILE),
            entries: Mutex::new(None),
            closed: AtomicBool::new(false),
        }
    }

    pub fn list(&self) -> Vec<NamedWorkspace> {
        let mut entries = self.entries().as_ref().cloned().unwrap_or_default();
        entries.sort_by(|a, b| b.last_used_at.cmp(&a.last_used_at));
        entries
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
        let array = Value::Array(next.iter().map(NamedWorkspace::to_json).collect());
        write_atomic(&self.path, &serde_json::to_vec_pretty(&array)?)?;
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
