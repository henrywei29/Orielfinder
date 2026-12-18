use super::*;
use oriel_core::{autostart, catalogue::Key as TextKey, settings::schema};

fn decorate_autostart(
    c: &mut Control,
    strings: &crate::strings::Strings,
    state: autostart::State,
    loaded: bool,
    busy: bool,
    failed: bool,
) {
    let (on, enabled, _) = pages::autostart_presentation(state);
    c.kind = Kind::Toggle(on);
    c.enabled = enabled && !busy;
    c.description = if loaded {
        pages::autostart_description(strings, state)
    } else {
        pages::autostart_base_description(strings)
    };
    c.tooltip = if busy {
        strings
            .t(if loaded {
                TextKey::Settings_AutostartWorking
            } else {
                TextKey::Settings_AutostartReading
            })
            .into()
    } else if failed && state.changeable() {
        strings.t(TextKey::Settings_AutostartFailed).into()
    } else {
        pages::autostart_base_description(strings)
    };
}

impl State {
    pub(in crate::window) fn decorate_pages(&mut self) {
        let strings = language::strings();
        if let Some(page) = self.pages[Page::General as usize].as_mut() {
            if let Some(c) = page
                .controls
                .iter_mut()
                .find(|c| c.id == "general.autostart")
            {
                decorate_autostart(
                    c,
                    strings,
                    self.autostart_state,
                    self.autostart_loaded,
                    self.autostart_busy,
                    self.autostart_failed,
                );
            }
            page.controls
                .retain(|c| c.id != "general.pathError" && c.id != "general.pickerError");
            if let Some(id) = &self.path_error {
                if let Some(i) = page.controls.iter().position(|c| c.id == *id) {
                    page.controls.insert(
                        i + 1,
                        Control::new(
                            "general.pathError",
                            strings.t(TextKey::Settings_InvalidStartupPath),
                            Kind::Info {
                                warning: true,
                                closable: false,
                                closed: false,
                            },
                        ),
                    );
                }
            }
            if self.picker_error {
                page.controls.push(Control::new(
                    "general.pickerError",
                    strings.t(TextKey::Settings_PickerFailed),
                    Kind::Info {
                        warning: true,
                        closable: false,
                        closed: false,
                    },
                ));
            }
            page.text.clear();
            config_backup::decorate(&mut page.controls);
        }
        if let Some(page) = self.pages[Page::Tools as usize].as_mut() {
            let status = index::status_line();
            let mut description = None;
            if let Some(c) = page
                .controls
                .iter_mut()
                .find(|c| c.id == "tools.indexStatus")
            {
                let key = match status.state {
                    "building" => TextKey::Settings_IndexBuilding,
                    "ready" => TextKey::Settings_IndexReady,
                    "disabled" => TextKey::Settings_IndexDisabled,
                    "error" => TextKey::Settings_IndexError,
                    _ => TextKey::Settings_IndexIdle,
                };
                c.name = oriel_core::catalogue::format_pattern(strings.t(key), &[&status.entries]);
                description = Some(c.name.clone());
            }
            if let Some(header) = page
                .controls
                .iter_mut()
                .find(|c| c.id == "tools.indexEnabled")
            {
                if let Some(description) = description {
                    header.description = description;
                }
            }
            page.text.clear();
        }
        self.edit_sync = true;
        if self.pages[self.navigation.page as usize].is_some() {
            self.layout_scroll();
        }
        self.dirty = true;
    }
    pub(super) fn start_autostart(&mut self, request: Option<bool>) {
        if self.autostart_busy {
            return;
        }
        self.autostart_busy = true;
        self.decorate_pages();
        let no = self.no;
        if let Err(e) = std::thread::Builder::new()
            .name("oriel-settings-autostart".into())
            .spawn(move || {
                let start = Instant::now();
                let failed = match request {
                    Some(true) => autostart::enable().is_err(),
                    Some(false) => autostart::disable().is_err(),
                    None => false,
                };
                let state = autostart::state().state;
                hub::settings_message(Message::AutostartDone {
                    no,
                    state,
                    failed,
                    ms: start.elapsed().as_secs_f64() * 1000.,
                });
            })
        {
            self.autostart_busy = false;
            self.autostart_state = autostart::State::Unavailable;
            self.autostart_failed = true;
            self.decorate_pages();
            error(&self.diag, &format!("autostart worker: {e}"));
        }
    }
    /// Returns true when this is an action or validation refusal, rather than a bound value.
    pub(super) fn page_action(&mut self, page: Page, i: usize) -> bool {
        let Some(c) = self.pages[page as usize]
            .as_ref()
            .and_then(|p| p.controls.get(i))
        else {
            return true;
        };
        if !c.enabled || self.binding.loading {
            return true;
        }
        let id = c.id.clone();
        let value = c.value();
        let key = c.binding;
        if let Some(op) = match id.as_str() {
            "general.backupExport" => Some(config_backup::Op::Export),
            "general.backupImport" => Some(config_backup::Op::Import),
            _ => None,
        } {
            config_backup::pick(self.no, self.store.clone(), op);
            self.decorate_pages();
            return true;
        }
        if page == Page::About && self.about_action(&id, value.clone()) {
            return true;
        }
        if page == Page::Advanced && self.advanced_action(&id, value.clone()) {
            return true;
        }
        if page == Page::Appearance {
            if tag_names::color(&id).is_some() {
                self.save_tag_name(i);
                return true;
            }
            if id == "appearance.tags.view" {
                if let Some((owner, _)) = hub::settings_owner() {
                    hub::deliver(owner, hub::Forward::Folder("labels://".into()));
                }
                return true;
            }
            if id == "appearance.accent.reset" {
                let _ = self.store.set("UseCustomAccent", false.into());
                return true;
            }
            if id == "appearance.customAccent" && value.as_bool() == Some(true) {
                self.seed_accent();
            }
        }
        if id == "general.autostart" {
            self.start_autostart(value.as_bool());
            return true;
        }
        if matches!(
            id.as_str(),
            "general.tab1Pick"
                | "general.tab2Pick"
                | "tools.indexRoots.add"
                | "tools.indexExcluded.add"
        ) {
            hub::settings_message(Message::PickFolder { no: self.no, id });
            return true;
        }
        if id == "tools.indexRebuild" {
            index::rebuild();
            return true;
        }
        for (prefix, key) in [
            ("tools.indexRoots.remove.", "IndexRootsJson"),
            ("tools.indexExcluded.remove.", "IndexExcludedPathsJson"),
        ] {
            if let Some(i) = id
                .strip_prefix(prefix)
                .and_then(|s| s.parse::<usize>().ok())
            {
                let mut paths = self.index_paths(key);
                if i < paths.len() {
                    paths.remove(i);
                    self.save_index_paths(key, paths, &id);
                }
                return true;
            }
        }
        if key.is_some_and(|k| k == "Tab1StartupPath" || k == "Tab2StartupPath") {
            if value
                .as_str()
                .is_none_or(|p| !schema::valid_startup_path(p))
            {
                self.path_error = Some(id);
                if let Some(old) = key.and_then(|k| self.settings.get(k)) {
                    self.pages[page as usize].as_mut().unwrap().controls[i].set_value(&old);
                }
                self.decorate_pages();
                self.layout_scroll();
                self.reveal_control(i + 1);
                return true;
            }
            self.path_error = None;
        }
        false
    }
    fn index_paths(&self, key: &str) -> Vec<String> {
        let value = self.store.snapshot().get(key).unwrap_or_default();
        let decoded = value
            .as_str()
            .and_then(|s| oriel_core::json::from_str::<Value>(s).ok())
            .unwrap_or(value);
        decoded
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    }
    fn save_index_paths(&mut self, key: &'static str, paths: Vec<String>, id: &str) {
        let started = Instant::now();
        let value =
            Value::String(oriel_core::json::to_string(&paths).unwrap_or_else(|_| "[]".into()));
        if let Err(e) = self.store.set(key, value) {
            error(&self.diag, &format!("index folders: {e}"));
        } else {
            record(
                &self.diag,
                "settings_control_changed",
                &[
                    ("id", id),
                    ("key", key),
                    (
                        "ms",
                        &format!("{:.3}", started.elapsed().as_secs_f64() * 1000.),
                    ),
                ],
            );
        }
    }
    pub(super) fn picked(&mut self, id: &str, path: String) {
        match id {
            "general.tab1Pick" | "general.tab2Pick" => {
                let target = if id == "general.tab1Pick" {
                    "general.tab1Path"
                } else {
                    "general.tab2Path"
                };
                if let Some(i) = self.pages[Page::General as usize]
                    .as_mut()
                    .and_then(|p| p.controls.iter().position(|c| c.id == target && c.enabled))
                {
                    let c = &mut self.pages[Page::General as usize]
                        .as_mut()
                        .unwrap()
                        .controls[i];
                    c.set_value(&Value::String(path));
                    self.changed_page(Page::General, i, Instant::now());
                }
            }
            "tools.indexRoots.add" | "tools.indexExcluded.add" => {
                if path.trim().is_empty() || !schema::valid_startup_path(&path) {
                    return;
                }
                let key = if id == "tools.indexRoots.add" {
                    "IndexRootsJson"
                } else {
                    "IndexExcludedPathsJson"
                };
                let mut paths = self.index_paths(key);
                if !paths.iter().any(|p| p.eq_ignore_ascii_case(&path)) {
                    paths.push(path);
                    self.save_index_paths(key, paths, id);
                }
            }
            _ => {}
        }
    }
}

/// This function is called from the tool's message drain with no TLS borrow.
/// Show runs a modal loop on the Settings STA; each main HWND has its own thread.
pub(super) fn pick_folder(hwnd: HWND, no: registry::WindowNo, id: &str) {
    let allowed = with(|s| s.no == no && s.com_ready).unwrap_or(false);
    if !allowed {
        return;
    }
    let result = oriel_shell::fileops::pick_folder_from_desktop(hwnd);
    match result {
        Ok(Some(path)) => {
            with(|s| {
                if s.no == no {
                    s.picked(id, path.to_string_lossy().into_owned());
                }
            });
        }
        Ok(None) => {}
        Err(e) => {
            with(|s| {
                s.picker_error = true;
                s.decorate_pages();
                error(&s.diag, &format!("settings folder picker: {e}"));
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn autostart_initial_loading_and_tooltip_text() {
        use autostart::State::{Disabled, Unavailable};
        let mut c = pages::build(Page::General, &Settings::default())
            .into_iter()
            .find(|c| c.id == "general.autostart")
            .unwrap();
        assert!(c
            .description
            .contains(oriel_core::identity::CURRENT.display_name));
        assert!(!c.description.contains("{0}"));
        for lang in oriel_core::language::Lang::ALL {
            let strings = crate::strings::for_language(lang);
            let base = pages::autostart_base_description(strings);
            decorate_autostart(&mut c, strings, Unavailable, false, true, false);
            assert_eq!(c.description, base);
            assert_eq!(c.tooltip, strings.t(TextKey::Settings_AutostartReading));
            decorate_autostart(&mut c, strings, Unavailable, true, false, false);
            assert_eq!(c.tooltip, base);
            decorate_autostart(&mut c, strings, Disabled, true, true, false);
            assert_eq!(c.tooltip, strings.t(TextKey::Settings_AutostartWorking));
            decorate_autostart(&mut c, strings, Disabled, true, false, true);
            assert_eq!(c.tooltip, strings.t(TextKey::Settings_AutostartFailed));
        }
    }
    #[test]
    fn all_six_autostart_states_have_the_expected_control_mapping() {
        use autostart::State::*;
        for (state, on, enabled, text) in [
            (Enabled, true, true, TextKey::Settings_AutostartOn),
            (Disabled, false, true, TextKey::Settings_AutostartOff),
            (
                DisabledByUser,
                false,
                false,
                TextKey::Settings_AutostartUser,
            ),
            (
                DisabledByPolicy,
                false,
                false,
                TextKey::Settings_AutostartPolicyOff,
            ),
            (
                EnabledByPolicy,
                true,
                false,
                TextKey::Settings_AutostartPolicyOn,
            ),
            (
                Unavailable,
                false,
                false,
                TextKey::Settings_AutostartUnavailable,
            ),
        ] {
            assert_eq!(pages::autostart_presentation(state), (on, enabled, text));
        }
    }
}
