//! Synchronous two-store import. Lock order: disk -> settings -> workspaces -> changes.
//! Ordinary set() needs only settings/changes; the lazy flush takes disk before settings.
//! Holding these existing locks across snapshot/write/rollback excludes both, without
//! making an ordinary UI edit wait for the disk lock outside an active import.
use super::*;
use crate::{
    config_backup::write_bytes_atomic,
    named_workspaces::{NamedWorkspace, NamedWorkspaceStore},
};
use std::sync::atomic::Ordering;

pub struct ImportOutcome {
    /// One normal settings change record, already delivered to the ordinary listener.
    /// None for an import that changes only workspaces or effective defaults.
    pub change: Option<ChangeRecord>,
}

impl SettingsStore {
    /// Worker-only, synchronous import of a fully validated plan. Normalize through
    /// the same mutation path as set(); write settings once, merge named workspaces,
    /// then publish a single change record after both stores commit. On failure the
    /// exact original file bytes (or absence) and both memory states are preserved.
    /// A racing set() runs wholly before or after this transaction, never inside it.
    /// Caller must create the safety copy with write_document before invoking this.
    pub fn import_batch(
        &self,
        prefs: &[(String, Value)],
        incoming: &[NamedWorkspace],
    ) -> io::Result<ImportOutcome> {
        let (change, listener) = {
            let _disk = self.io_lock.lock().unwrap_or_else(|e| e.into_inner());
            let mut shared = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let named = &self.named_workspaces;
            let mut entries = named.entries.lock().unwrap_or_else(|e| e.into_inner());
            let mut changes = self.changes.lock().unwrap_or_else(|e| e.into_inner());
            if changes.closed || named.closed.load(Ordering::Acquire) {
                return Err(io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "configuration store closed",
                ));
            }
            if !shared.can_save() {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "settings save disabled",
                ));
            }
            named.check_writable()?;
            let original_settings = file_bytes(&self.path)?;
            let original_workspaces = file_bytes(&named.path)?;
            // Strict read even if the normal cache is loaded: never overwrite a corrupt file.
            let disk_entries =
                NamedWorkspaceStore::read_for_import(original_workspaces.as_deref())?;
            let next_entries = NamedWorkspaceStore::merged_import(
                entries.as_deref().unwrap_or(&disk_entries),
                incoming,
            )?;
            let mut next = shared.clone();
            let mut seen = std::collections::HashSet::new();
            // Scale invalidates the old derived width; an explicitly imported width
            // then wins so a backup can restore both values faithfully.
            for (key, value) in prefs
                .iter()
                .filter(|(key, _)| key != "CustomSidebarWidth")
                .chain(prefs.iter().filter(|(key, _)| key == "CustomSidebarWidth"))
            {
                let spec = schema::find(key).filter(|s| s.backup).ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidInput, "non-portable preference")
                })?;
                if !seen.insert(spec.key) {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "duplicate preference",
                    ));
                }
                next.write_preference(spec, value.clone())?;
            }
            let keys = changes::changed_keys(&shared, &next);
            next.values
                .entry("version")
                .or_insert(SETTINGS_VERSION.into());
            let settings_bytes = serde_json::to_vec(&next.values)?;
            let workspace_bytes =
                NamedWorkspaceStore::import_bytes(&next_entries, original_workspaces.as_deref())?;
            next.preserve_newer(&self.path)?;
            let result = (|| {
                write_bytes_atomic(&self.path, &settings_bytes)?;
                simulated_failure("settings")?;
                if !incoming.is_empty() {
                    write_bytes_atomic(&named.path, &workspace_bytes)?;
                    simulated_failure("workspaces")?;
                }
                Ok(())
            })();
            if let Err(error) = result {
                // Attempt both restores even if the first fails. Memory/generations
                // are still untouched. Never hide a rollback failure.
                let settings_restore = restore(&self.path, original_settings.as_deref());
                let workspace_restore = restore(&named.path, original_workspaces.as_deref());
                if settings_restore.is_err() || workspace_restore.is_err() {
                    return Err(io::Error::other("configuration rollback failed"));
                }
                return Err(error);
            }
            *shared = next;
            if !incoming.is_empty() {
                *entries = Some(next_entries);
            }
            let record = if keys.is_empty() {
                None
            } else {
                changes.generation += 1;
                Some(ChangeRecord::for_import(
                    changes.generation,
                    keys,
                    shared.clone(),
                ))
            };
            (record, changes.listener.clone())
        };
        // Callbacks may read either store or set(): release every lock first.
        if let (Some(record), Some(listener)) = (&change, listener) {
            listener(record.clone());
        }
        Ok(ImportOutcome { change })
    }
}

fn file_bytes(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn restore(path: &Path, bytes: Option<&[u8]>) -> io::Result<()> {
    if file_bytes(path)?.as_deref() == bytes {
        return Ok(());
    }
    match bytes {
        Some(bytes) => write_bytes_atomic(path, bytes),
        None => fs::remove_file(path),
    }
}

fn simulated_failure(stage: &str) -> io::Result<()> {
    #[cfg(not(feature = "release"))]
    if std::env::var("ORIEL_CONFIG_BACKUP_FAIL").is_ok_and(|value| value == stage) {
        return Err(io::Error::other("simulated configuration write failure"));
    }
    let _ = stage;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn racing_set_and_lazy_flush_cannot_interleave_or_resurrect_imported_values() {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../build")
            .join(format!(
                "m910-race-{}-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        fs::create_dir(&root).unwrap();
        let store = SettingsStore::new(&Settings::default(), root.join("settings.json"));
        let (tx, rx) = mpsc::channel();
        store.on_change(move |record| {
            tx.send(record).unwrap();
        });
        // Block the transaction exactly after it acquires the disk and settings
        // locks. No test-only pause or injected writer enters production code.
        let named = store.named_workspaces();
        let held_workspaces = named.entries.lock().unwrap();
        let importer = store.clone();
        let import = std::thread::spawn(move || {
            importer
                .import_batch(&[("Theme".into(), "dark".into())], &[])
                .unwrap()
        });
        let until = Instant::now() + Duration::from_secs(5);
        while store.inner.try_lock().is_ok() {
            assert!(Instant::now() < until);
            std::thread::yield_now();
        }
        let editor = store.clone();
        let (ready_tx, ready_rx) = mpsc::channel();
        let edit = std::thread::spawn(move || {
            ready_tx.send(()).unwrap();
            editor.set("Theme", "light".into()).unwrap();
        });
        ready_rx.recv().unwrap();
        let flusher = store.clone();
        let flush = std::thread::spawn(move || flusher.flush_current().unwrap());
        drop(held_workspaces);
        import.join().unwrap();
        edit.join().unwrap();
        flush.join().unwrap();
        let mut window = Settings::default();
        for record in rx.try_iter() {
            store.apply_change(&mut window, &record);
        }
        assert_eq!(window.get_string("Theme").as_deref(), Some("light"));
        assert_eq!(
            store.snapshot().get_string("Theme").as_deref(),
            Some("light")
        );
        store.close().unwrap();
        let (disk, _) = Settings::load(store.path()).unwrap();
        assert_eq!(disk.get_string("Theme").as_deref(), Some("light"));
    }
}
