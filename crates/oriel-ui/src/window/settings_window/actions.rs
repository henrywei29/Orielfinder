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
    if c.id == "recommended.autostart" {
        c.description = strings.t(TextKey::Settings_RecommendedAutostart).into();
        if busy || (failed && state.changeable()) {
            c.description.push('\n');
            c.description.push_str(&c.tooltip);
        } else if !state.changeable() {
            c.description.push('\n');
            c.description
                .push_str(strings.t(pages::autostart_presentation(state).2));
        }
    }
}

fn picker_failure(id: &str, controls: &mut Vec<Control>) {
    if let Some(i) = controls.iter().position(|c| c.id == id) {
        controls.insert(
            i + 1,
            Control::new(
                if id.starts_with("tools.") {
                    "tools.indexPickerError"
                } else {
                    "general.pickerError"
                },
                language::strings().t(TextKey::Settings_PickerFailed),
                Kind::Info {
                    warning: true,
                    closable: false,
                    closed: false,
                },
            ),
        );
    }
}

impl State {
    pub(in crate::window) fn decorate_pages(&mut self) {
        let strings = language::strings();
        for page in [Page::General, Page::Recommended] {
            let Some(page) = self.pages[page as usize].as_mut() else {
                continue;
            };
            if let Some(c) = page
                .controls
                .iter_mut()
                .find(|c| matches!(c.id.as_str(), "general.autostart" | "recommended.autostart"))
            {
                decorate_autostart(
                    c,
                    strings,
                    self.autostart_state,
                    self.autostart_loaded,
                    self.autostart_busy,
                    self.autostart_failed,
                );
                page.text.clear();
            }
        }
        if let Some(page) = self.pages[Page::General as usize].as_mut() {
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
            if let Some(id) = &self.picker_error {
                picker_failure(id, &mut page.controls);
            }
            page.text.clear();
            config_backup::decorate(&mut page.controls);
        }
        if let Some(page) = self.pages[Page::Tools as usize].as_mut() {
            page.controls.retain(|c| c.id != "tools.indexPickerError");
            if let Some(id) = &self.picker_error {
                picker_failure(id, &mut page.controls);
            }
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
        for (prefix, key) in [
            ("tools.indexRoots.remove.", "IndexRootsJson"),
            ("tools.indexExcluded.remove.", "IndexExcludedPathsJson"),
        ] {
            if id.starts_with(prefix) {
                if let Some(shown) = c.row_label.as_deref() {
                    self.change_index_path(key, shown, false, &id);
                }
                return true;
            }
        }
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
        if id == "recommended.fileDialog" && matches!(c.kind, Kind::Button(_)) {
            self.visit(Page::Advanced);
            if let Some(index) = self.page().controls.iter().position(|c| {
                matches!(
                    c.id.as_str(),
                    "advanced.fileDialog.switch" | "advanced.fileDialog.confirm"
                )
            }) {
                self.focus = Focus::Control(index);
                self.reveal_control(index);
            }
            return true;
        }
        if page == Page::About && self.about_action(&id, value.clone()) {
            return true;
        }
        if matches!(page, Page::Advanced | Page::Recommended)
            && self.advanced_action(&id, value.clone())
        {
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
        if matches!(id.as_str(), "general.autostart" | "recommended.autostart") {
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
    fn change_index_path(&self, key: &'static str, path: &str, add: bool, id: &str) {
        let started = Instant::now();
        if let Err(e) = self.store.change_index_path(key, path, add) {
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
                self.change_index_path(key, &path, true, id);
            }
            _ => {}
        }
    }
}

/// This function is called from the tool's message drain with no TLS borrow.
/// Show runs a modal loop on the Settings STA; each main HWND has its own thread.
pub(super) fn pick_folder(hwnd: HWND, no: registry::WindowNo, id: &str) {
    let Some(ready) = with(|s| (s.no == no).then_some(s.com_ready)).flatten() else {
        return;
    };
    let result = ready.then(|| oriel_shell::fileops::pick_folder_from_desktop(hwnd));
    with(|s| {
        if s.no != no {
            return;
        }
        let failed = match result {
            Some(Ok(Some(path))) => {
                s.picked(id, path.to_string_lossy().into_owned());
                false
            }
            Some(Ok(None)) => false,
            Some(Err(e)) => {
                error(&s.diag, &format!("settings folder picker: {e}"));
                true
            }
            None => true,
        };
        if failed || s.picker_error.is_some() {
            s.picker_error = failed.then(|| id.to_owned());
            s.decorate_pages();
            if failed {
                if let Some(i) = s.page().controls.iter().position(|c| c.id == id) {
                    s.reveal_control(i + 1);
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn s2_index_removal_follows_displayed_path_after_refresh() {
        for (group, key) in [
            ("indexRoots", "IndexRootsJson"),
            ("indexExcluded", "IndexExcludedPathsJson"),
        ] {
            let mut settings = Settings::default();
            settings.set_json(key, oriel_core::json::json!([r"D:\wanted"]));
            let controls = pages::build(Page::Tools, &settings);
            let row = controls
                .iter()
                .find(|c| c.id == format!("tools.{group}.remove.0"))
                .unwrap();
            let path = row.row_label.as_deref().unwrap();
            settings.set_json(key, oriel_core::json::json!([r"D:\other", r"D:\wanted"]));
            let root = oriel_core::test_root::create(&oriel_core::test_root::runs("s2"), group);
            let store =
                oriel_core::settings::SettingsStore::new(&settings, root.join("settings.json"));
            assert!(store.change_index_path(key, path, false).unwrap().is_some());
            assert!(store.change_index_path(key, path, false).unwrap().is_none());
            let snapshot = store.snapshot();
            let remaining = if group == "indexRoots" {
                snapshot.index_roots().unwrap()
            } else {
                snapshot.index_excluded_paths()
            };
            assert_eq!(remaining, [std::path::PathBuf::from(r"D:\other")]);
        }
    }

    #[test]
    fn s2_tools_picker_failure_is_visible() {
        let mut controls = pages::build(Page::Tools, &Settings::default());
        picker_failure("tools.indexRoots.add", &mut controls);
        let cards = pages::cards(Page::Tools, &controls);
        let layout = crate::controls::PageLayout::new(&controls, &cards, &[], 700., 3., 2.);
        assert!(controls
            .iter()
            .enumerate()
            .any(|(i, c)| layout.slots[i].visible
                && c.id == "tools.indexPickerError"
                && matches!(
                    c.kind,
                    Kind::Info {
                        warning: true,
                        closed: false,
                        ..
                    }
                )));
    }

    #[test]
    fn recommended_autostart_shows_pending_failure_and_unavailable_reasons() {
        use autostart::State::*;
        let s = language::strings();
        let mut c = Control::new("recommended.autostart", "Startup", Kind::Toggle(false));
        for (state, loaded, busy, failed, reason) in [
            (
                Unavailable,
                false,
                true,
                false,
                TextKey::Settings_AutostartReading,
            ),
            (
                Enabled,
                true,
                true,
                false,
                TextKey::Settings_AutostartWorking,
            ),
            (
                Disabled,
                true,
                false,
                true,
                TextKey::Settings_AutostartFailed,
            ),
            (
                Unavailable,
                true,
                false,
                false,
                TextKey::Settings_AutostartUnavailable,
            ),
            (
                Enabled,
                true,
                false,
                false,
                TextKey::Settings_RecommendedAutostart,
            ),
        ] {
            decorate_autostart(&mut c, s, state, loaded, busy, failed);
            assert_eq!(c.enabled, state.changeable() && !busy);
            assert_eq!(c.value(), Value::Bool(state.on()));
            assert!(c.description.contains(s.t(reason)));
        }
    }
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
