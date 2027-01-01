//! Synchronous two-store import. Lock order: disk -> settings -> workspaces -> changes.
//! Ordinary set() needs only settings/changes; the lazy flush takes disk before settings.
//! Holding these existing locks across snapshot/write/rollback excludes both, without
//! making an ordinary UI edit wait for the disk lock outside an active import.
use super::*;
use crate::{
    config_backup::{write_bytes_atomic, ImportPlan},
    named_workspaces::{NamedWorkspace, NamedWorkspaceStore},
    sidebar_arrangement,
};
use std::sync::atomic::Ordering;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct ImportPreview {
    pub keys: Vec<String>,
    // Equal totals can hide a different set of workspaces being replaced.
    added: Vec<String>,
    updated: Vec<String>,
}

impl ImportPreview {
    pub fn added(&self) -> usize {
        self.added.len()
    }

    pub fn updated(&self) -> usize {
        self.updated.len()
    }
}

pub enum ImportAttempt {
    Reconfirm(ImportPreview),
    Applied(ImportOutcome),
}

pub struct ImportOutcome {
    pub diff: ImportPreview,
    /// One normal settings change record, already delivered to the ordinary listener.
    /// None for an import that changes only workspaces or effective defaults.
    pub change: Option<ChangeRecord>,
}

struct PreparedImport {
    next: Settings,
    next_entries: Vec<NamedWorkspace>,
    keys: Vec<String>,
    diff: ImportPreview,
}

fn same_effective_setting(before: &Settings, after: &Settings, key: &str) -> bool {
    let (left, right) = (before.get(key), after.get(key));
    if left == right {
        return true;
    }
    match key {
        KEY_BINDINGS_JSON => {
            let decode =
                |s: &Settings| key_bindings_json::decode(s.string_value(key).unwrap_or(""));
            matches!((decode(before), decode(after)), (Ok(a), Ok(b)) if a == b)
        }
        KEY_SEARCH_WINDOW_ACTIONS_JSON => before.custom_actions() == after.custom_actions(),
        KEY_SEARCH_FILTERS_JSON => before.search_filters() == after.search_filters(),
        KEY_SEARCH_WINDOW_COMMANDS_JSON => before.custom_commands() == after.custom_commands(),
        KEY_SEARCH_WINDOW_IGNORED_PROGRAMS_JSON => {
            before.search_window_ignored_programs() == after.search_window_ignored_programs()
        }
        KEY_SEARCH_WINDOW_POSITION => {
            before.search_window_position() == after.search_window_position()
        }
        _ if key.ends_with("Json") => match (
            left.as_ref().and_then(Value::as_str),
            right.as_ref().and_then(Value::as_str),
        ) {
            (Some(a), Some(b)) => matches!(
                (serde_json::from_str::<Value>(a), serde_json::from_str::<Value>(b)),
                (Ok(va), Ok(vb)) if va == vb
            ),
            _ => false,
        },
        _ => false,
    }
}

fn prepare_import(
    shared: &Settings,
    current: &[NamedWorkspace],
    prefs: &[(String, Value)],
    incoming: &[NamedWorkspace],
) -> io::Result<PreparedImport> {
    let next_entries = NamedWorkspaceStore::merged_import(current, incoming)?;
    let previous_width = shared.values.get("CustomSidebarWidth").cloned();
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
    // Even writing the same font scale clears the user's custom sidebar width.
    if !seen.contains("CustomSidebarWidth")
        && shared.get("iconFontScale") == next.get("iconFontScale")
    {
        if let Some(width) = previous_width {
            next.values.insert("CustomSidebarWidth".into(), width);
        }
    }
    if sidebar_arrangement::replaced_by_old_backup(&seen) {
        sidebar_arrangement::forget_layout(&mut next);
    }
    // A pre-2.1.0 backup selected exactly one shortcut, even over a newer setup.
    if seen.contains(KEY_SEARCH_WINDOW_SHORTCUT) && !seen.contains("SearchWindowShortcutMode") {
        next.remove("SearchWindowShortcutMode");
        next.remove("SearchWindowLastShortcut");
    }
    // Keep raw changes for the window snapshots, but do not report a different
    // spelling of the same effective value as a preference change.
    let keys = changes::changed_keys(shared, &next);
    let mut diff = ImportPreview::default();
    for key in &keys {
        if !same_effective_setting(shared, &next, key) {
            diff.keys.push(key.clone());
        }
    }
    // merged_import replaces in place and appends new ids. Compare only after
    // name collision resolution so repeating the same import is a no-op.
    for (index, entry) in next_entries.iter().enumerate() {
        match current.get(index) {
            None => diff.added.push(entry.id.clone()),
            Some(old) if old != entry => diff.updated.push(entry.id.clone()),
            _ => {}
        }
    }
    Ok(PreparedImport {
        next,
        next_entries,
        keys,
        diff,
    })
}

impl SettingsStore {
    /// Worker-only. A preview never loads the mutable cache or writes either file.
    pub fn preview_import(&self, plan: &ImportPlan) -> io::Result<ImportPreview> {
        let entries = self.named_workspaces.snapshot_for_import()?;
        Ok(prepare_import(&self.snapshot(), &entries, &plan.prefs, &plan.workspaces)?.diff)
    }

    /// As for import_batch, the caller prepares the safety copy first.
    pub fn import_confirmed(
        &self,
        plan: &ImportPlan,
        confirmed: &ImportPreview,
    ) -> io::Result<ImportAttempt> {
        self.import_inner(&plan.prefs, &plan.workspaces, Some(confirmed))
    }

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
        match self.import_inner(prefs, incoming, None)? {
            ImportAttempt::Applied(outcome) => Ok(outcome),
            ImportAttempt::Reconfirm(_) => unreachable!("no preview to compare"),
        }
    }

    fn import_inner(
        &self,
        prefs: &[(String, Value)],
        incoming: &[NamedWorkspace],
        confirmed: Option<&ImportPreview>,
    ) -> io::Result<ImportAttempt> {
        let (change, listener, diff) = {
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
            let PreparedImport {
                mut next,
                next_entries,
                keys,
                diff,
            } = prepare_import(
                &shared,
                entries.as_deref().unwrap_or(&disk_entries),
                prefs,
                incoming,
            )?;
            if confirmed.is_some_and(|shown| shown != &diff) {
                return Ok(ImportAttempt::Reconfirm(diff));
            }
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
            (record, changes.listener.clone(), diff)
        };
        // Callbacks may read either store or set(): release every lock first.
        if let (Some(record), Some(listener)) = (&change, listener) {
            listener(record.clone());
        }
        Ok(ImportAttempt::Applied(ImportOutcome { change, diff }))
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
    fn search_window_shortcut_backup_and_old_import_replace_the_previous_mode() {
        let folder = oriel_core::test_root::TestDir::new("bug092", "shortcuts");
        let store = SettingsStore::new(&Settings::default(), folder.path().join("settings.json"));
        let mut settings = Settings::default();
        settings.set_string(KEY_SEARCH_WINDOW_SHORTCUT, "Ctrl+Alt+K");
        settings.set_string("SearchWindowShortcutMode", "Both");
        settings.set_string("SearchWindowLastShortcut", "Ctrl+Alt+K");
        let doc = crate::config_backup::export_document(&settings, &[]);
        let plan = crate::config_backup::parse(&serde_json::to_vec(&doc).unwrap()).unwrap();
        store.import_batch(&plan.prefs, &[]).unwrap();
        assert_eq!(store.snapshot().search_window_shortcut(), "Ctrl+Alt+K");
        let mode = || store.snapshot().get("SearchWindowShortcutMode");
        let last = || store.snapshot().get("SearchWindowLastShortcut");
        assert_eq!(mode(), Some("Both".into()));
        assert_eq!(last(), Some("Ctrl+Alt+K".into()));
        store
            .import_batch(&[("Theme".into(), "dark".into())], &[])
            .unwrap();
        assert_eq!(mode(), Some("Both".into()));
        let mut old = plan;
        old.prefs = vec![(KEY_SEARCH_WINDOW_SHORTCUT.into(), "F9".into())];
        let preview = store.preview_import(&old).unwrap();
        assert_eq!(
            preview.keys,
            [
                KEY_SEARCH_WINDOW_SHORTCUT,
                "SearchWindowShortcutMode",
                "SearchWindowLastShortcut"
            ]
        );
        let ImportAttempt::Applied(done) = store.import_confirmed(&old, &preview).unwrap() else {
            panic!("unchanged shortcut");
        };
        assert_eq!(done.diff, preview);
        assert_eq!(store.snapshot().search_window_shortcut(), "F9");
        assert_eq!(mode(), Some("Single".into()));
        assert_eq!(last(), Some("".into()));
        store.close().unwrap();
    }

    #[test]
    fn racing_set_and_lazy_flush_cannot_interleave_or_resurrect_imported_values() {
        let root_guard = oriel_core::test_root::TestDir::new("m910-race", "import");
        let root = root_guard.path().to_owned();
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
