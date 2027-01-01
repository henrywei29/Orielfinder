//! Ordinary publications avoid the disk-write lock; imports defer publication until commit.
//! The lazy writer is abandoned at exit.
use super::*;

#[derive(Clone)]
pub struct ChangeRecord {
    pub generation: u64,
    pub keys: Vec<String>,
    snapshot: Settings,
}
impl ChangeRecord {
    pub(super) fn for_import(generation: u64, keys: Vec<String>, snapshot: Settings) -> Self {
        Self {
            generation,
            keys,
            snapshot,
        }
    }
    pub fn get(&self, key: &str) -> Option<Value> {
        self.snapshot.get(key)
    }
}
pub(super) type Listener = Arc<dyn Fn(ChangeRecord) + Send + Sync>;
type ErrorListener = Arc<dyn Fn(String) + Send + Sync>;
#[derive(Default)]
pub(super) struct Changes {
    pub(super) generation: u64,
    pub(super) listener: Option<Listener>,
    error_listener: Option<ErrorListener>,
    writer: Option<mpsc::Sender<()>>,
    warned: bool,
    pub(super) closed: bool,
    #[cfg(test)]
    writes: Arc<std::sync::atomic::AtomicUsize>,
}

impl Settings {
    /// Shared mutation path for ordinary set() and transactional imports.
    pub(super) fn write_preference(
        &mut self,
        spec: &schema::SettingSpec,
        value: Value,
    ) -> io::Result<()> {
        if matches!(spec.normalizer, schema::Normalizer::Path)
            && value
                .as_str()
                .is_some_and(|s| !schema::valid_startup_path(s))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid startup path",
            ));
        }
        let next = spec.normalize(value);
        if self.get(spec.key).as_ref() != Some(&next)
            || self.json(spec.key).is_some_and(|v| *v != next)
        {
            self.set_json(spec.key, next);
            if spec.key == "iconFontScale" {
                self.remove("CustomSidebarWidth");
            }
        }
        Ok(())
    }
    /// Normalized, typed schema access, including defaults and legacy import aliases.
    pub fn get(&self, key: &str) -> Option<Value> {
        let spec = schema::find(key)?;
        let value = self
            .json(spec.key)
            .or_else(|| spec.legacy_keys.iter().find_map(|key| self.json(key)));
        Some(
            value
                .cloned()
                .map(|v| spec.normalize(v))
                .unwrap_or_else(|| spec.default_value()),
        )
    }
    pub fn get_bool(&self, key: &str) -> Option<bool> {
        self.get(key)?.as_bool()
    }
    pub fn get_i64(&self, key: &str) -> Option<i64> {
        self.get(key)?.as_i64()
    }
    pub fn get_f64(&self, key: &str) -> Option<f64> {
        self.get(key)?.as_f64()
    }
    pub fn get_string(&self, key: &str) -> Option<String> {
        self.get(key)?.as_str().map(str::to_owned)
    }
}

impl SettingsStore {
    pub(super) fn ensure_open(&self) -> io::Result<()> {
        let changes = self.changes.lock().unwrap_or_else(|e| e.into_inner());
        if changes.closed {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "settings store closed",
            ));
        }
        Ok(())
    }

    /// The watcher must see the new site and the enabled switch in the same snapshot.
    pub fn add_download_site(&self, rule: crate::download_rules::Rule) -> io::Result<()> {
        self.ensure_open()?;
        self.edit_globals(|settings| {
            let mut rules = settings.download_rules();
            rules
                .add(rule)
                .map_err(|_| io::Error::from(io::ErrorKind::AlreadyExists))?;
            settings.set_string(KEY_DOWNLOAD_RULES_JSON, &rules.to_json());
            settings.set_bool(KEY_DOWNLOAD_RULES_ENABLED, true);
            Ok(())
        })
        .0
    }

    pub fn toggle_download_site(&self, host: &str) -> io::Result<()> {
        self.ensure_open()?;
        self.edit_globals(|settings| {
            let mut rules = settings.download_rules();
            let master = settings
                .get_bool(KEY_DOWNLOAD_RULES_ENABLED)
                .unwrap_or(false);
            rules
                .toggle_site(host, master)
                .ok_or(io::ErrorKind::NotFound)?;
            settings.set_string(KEY_DOWNLOAD_RULES_JSON, &rules.to_json());
            settings.set_bool(KEY_DOWNLOAD_RULES_ENABLED, true);
            Ok(())
        })
        .0
    }

    /// The browser extension and the settings page both change the list.
    pub fn set_download_site_excluded(&self, host: &str, excluded: bool) -> io::Result<()> {
        self.ensure_open()?;
        self.edit_globals(|settings| {
            let mut sites = settings.download_excluded_sites();
            sites.set(host, excluded);
            settings.set_string(KEY_DOWNLOAD_EXCLUDED_JSON, &sites.to_json());
            Ok(())
        })
        .0
    }

    /// One publication and one persistence request for the coupled About toggle.
    pub fn set_onboarding_disabled(&self, disabled: bool) -> io::Result<Option<ChangeRecord>> {
        self.ensure_open()?;
        Ok(self
            .edit_globals(|settings| {
                settings.set_bool("OnboardingDisabled", disabled);
                if disabled {
                    settings.set_bool("OnboardingCompleted", true);
                }
            })
            .1)
    }
    pub fn remove(&self, key: &str) -> io::Result<Option<ChangeRecord>> {
        let spec = schema::find(key)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "unknown global setting"))?;
        self.ensure_open()?;
        Ok(self
            .edit_globals(|shared| {
                shared.remove(spec.key);
            })
            .1)
    }
    pub fn on_change(&self, listener: impl Fn(ChangeRecord) + Send + Sync + 'static) {
        self.changes
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .listener = Some(Arc::new(listener));
    }
    pub fn on_save_error(&self, listener: impl Fn(String) + Send + Sync + 'static) {
        self.changes
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .error_listener = Some(Arc::new(listener));
    }
    /// Resolve the displayed path against the latest list under the same lock as publication.
    pub fn change_index_path(
        &self,
        key: &str,
        path: &str,
        add: bool,
    ) -> io::Result<Option<ChangeRecord>> {
        if !matches!(key, KEY_INDEX_ROOTS_JSON | KEY_INDEX_EXCLUDED_PATHS_JSON)
            || path.trim().is_empty()
            || (add && !super::valid_index_path(Path::new(path)))
            || !schema::valid_startup_path(path)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid index path",
            ));
        }
        self.ensure_open()?;
        let (result, change) = self.edit_globals(|settings| -> io::Result<()> {
            let mut paths = settings.index_paths(key).unwrap_or_default();
            if add {
                if paths
                    .iter()
                    .any(|p| p.as_os_str().eq_ignore_ascii_case(path))
                {
                    return Ok(());
                }
                paths.push(path.into());
            } else if let Some(i) = paths.iter().position(|p| p == Path::new(path)) {
                paths.remove(i);
            } else {
                return Ok(());
            }
            settings.set_json(key, Value::String(serde_json::to_string(&paths)?));
            Ok(())
        });
        result?;
        Ok(change)
    }

    /// One preference write path: normalize, publish in memory, notify, enqueue persistence.
    /// Unknown fields remain intact; only registered global keys can be edited here.
    pub fn set(&self, key: &str, value: Value) -> io::Result<Option<ChangeRecord>> {
        let spec = schema::find(key)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "unknown global setting"))?;
        if matches!(spec.normalizer, schema::Normalizer::Path)
            && value
                .as_str()
                .is_some_and(|s| !schema::valid_startup_path(s))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid startup path",
            ));
        }
        self.ensure_open()?;
        let (result, change) = self.edit_globals(|shared| shared.write_preference(spec, value));
        result?;
        Ok(change)
    }
    pub(super) fn edit_globals<R>(
        &self,
        edit: impl FnOnce(&mut Settings) -> R,
    ) -> (R, Option<ChangeRecord>) {
        let (result, change, listener) = {
            let mut shared = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let before = shared.clone();
            let result = edit(&mut shared);
            if before.get("iconFontScale") != shared.get("iconFontScale") {
                shared.remove("CustomSidebarWidth");
            }
            for spec in schema::SETTINGS {
                if before.values.get(spec.key) != shared.values.get(spec.key) {
                    if let Some(value) = shared.values.get(spec.key).cloned() {
                        shared.values.insert(spec.key.into(), spec.normalize(value));
                    }
                }
            }
            let keys = changed_keys(&before, &shared);
            if keys.is_empty() {
                return (result, None);
            }
            let mut state = self.changes.lock().unwrap_or_else(|e| e.into_inner());
            state.generation += 1;
            (
                result,
                ChangeRecord {
                    generation: state.generation,
                    keys,
                    snapshot: shared.clone(),
                },
                state.listener.clone(),
            )
        };
        if let Some(listener) = listener {
            listener(change.clone());
        }
        self.enqueue_save();
        (result, Some(change))
    }
    /// The complete global snapshot makes out-of-order cross-thread notifications safe.
    /// Session and per-pane values and their merge bases are not replaced.
    pub fn apply_change(&self, window: &mut Settings, change: &ChangeRecord) {
        if change.generation <= window.applied_generation {
            return;
        }
        for spec in schema::SETTINGS {
            // Existing menus can still hold edits until the next window merge.
            // An unrelated broadcast must not erase those values or their base.
            if !change.keys.iter().any(|key| key == spec.key)
                && window.values.get(spec.key) != window.base.get(spec.key)
            {
                continue;
            }
            match change.snapshot.values.get(spec.key) {
                Some(value) => {
                    window.values.insert(spec.key.into(), value.clone());
                    window.base.insert(spec.key.into(), value.clone());
                }
                None => {
                    window.values.remove(spec.key);
                    window.base.remove(spec.key);
                }
            }
        }
        window.applied_generation = change.generation;
    }
    pub(super) fn publish_changes(&self, before: &Settings, after: &Settings) {
        let keys = changed_keys(before, after);
        if keys.is_empty() {
            return;
        }
        let (record, listener) = {
            let shared = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let mut state = self.changes.lock().unwrap_or_else(|e| e.into_inner());
            state.generation += 1;
            (
                ChangeRecord {
                    generation: state.generation,
                    keys,
                    snapshot: shared.clone(),
                },
                state.listener.clone(),
            )
        };
        if let Some(listener) = listener {
            listener(record);
        }
        self.enqueue_save();
    }
    fn enqueue_save(&self) {
        let result = {
            let mut state = self.changes.lock().unwrap_or_else(|e| e.into_inner());
            if state.closed {
                return;
            }
            if let Some(writer) = &state.writer {
                writer.send(()).map_err(io::Error::other)
            } else {
                let (tx, rx) = mpsc::channel();
                let store = self.clone();
                #[cfg(test)]
                let writes = state.writes.clone();
                match std::thread::Builder::new()
                    .name("oriel-settings-save".into())
                    .spawn(move || {
                        while rx.recv().is_ok() {
                            while rx.try_recv().is_ok() {}
                            if let Err(e) = store.flush_current() {
                                store.write_failed(e);
                            }
                            #[cfg(test)]
                            writes.fetch_add(1, std::sync::atomic::Ordering::Release);
                        }
                    }) {
                    Ok(_) => {
                        let result = tx.send(()).map_err(io::Error::other);
                        state.writer = Some(tx);
                        result
                    }
                    Err(e) => Err(e),
                }
            }
        };
        if let Err(e) = result {
            self.write_failed(e);
        }
    }
    fn write_failed(&self, error: io::Error) {
        // The session keeps accepting in-memory edits after a persistence failure.
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .save_allowed = false;
        let listener = {
            let mut state = self.changes.lock().unwrap_or_else(|e| e.into_inner());
            if state.warned || state.closed {
                return;
            }
            state.warned = true;
            state.error_listener.clone()
        };
        if let Some(listener) = listener {
            listener(error.to_string());
        }
    }
    pub(super) fn close_writer(&self) {
        let mut state = self.changes.lock().unwrap_or_else(|e| e.into_inner());
        state.closed = true;
        state.writer.take();
    }
}

pub(super) fn changed_keys(before: &Settings, after: &Settings) -> Vec<String> {
    schema::SETTINGS
        .iter()
        // Home receives recent history updates through its own notification.
        .filter(|s| s.key != RECENT_ITEMS)
        .filter(|s| before.values.get(s.key) != after.values.get(s.key))
        .map(|s| s.key.to_owned())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;
    #[test]
    fn accent_write_burst_publishes_without_disk_lock_and_writer_coalesces_to_latest() {
        let root_guard = oriel_core::test_root::TestDir::new("m98-writer", "accent");
        let root = root_guard.path().to_owned();
        let store = SettingsStore::new(&Settings::default(), root.join("settings.json"));
        let writes = store.changes.lock().unwrap().writes.clone();
        let disk = store.io_lock.lock().unwrap();
        for i in 0..100 {
            store
                .set("CustomAccentColor", format!("#{i:06X}").into())
                .unwrap();
        }
        // The real background writer is blocked on I/O, while every UI-side
        // publication has completed. A synchronous write would deadlock here.
        assert_eq!(
            store.snapshot().get_string("CustomAccentColor").as_deref(),
            Some("#000063")
        );
        assert!(!store.path().exists());
        drop(disk);
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while writes.load(Ordering::Acquire) == 0 {
            assert!(std::time::Instant::now() < until);
            std::thread::yield_now();
        }
        store.close().unwrap();
        let (loaded, _) = Settings::load(store.path()).unwrap();
        assert_eq!(
            loaded.get_string("CustomAccentColor").as_deref(),
            Some("#000063")
        );
        assert!(
            writes.load(Ordering::Acquire) <= 2,
            "a blocked first write and one drained burst at most"
        );
        // The fixture is retained under build; no real profile is involved.
    }
}
