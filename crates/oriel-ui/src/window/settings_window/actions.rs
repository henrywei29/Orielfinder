use super::*;
use oriel_core::{
    autostart, catalogue::Key as TextKey, custom_action::CustomAction,
    custom_command::CustomCommand, search_filter::SearchFilter, settings::schema,
    web_search::WebSearch,
};

fn decorate_autostart(
    c: &mut Control,
    strings: &crate::strings::Strings,
    (state, mode): (autostart::State, autostart::Mode),
    loaded: bool,
    busy: bool,
    failed: Option<&str>,
) {
    let (on, enabled, _) = pages::autostart_presentation(state);
    if matches!(c.kind, Kind::Toggle(_)) {
        c.kind = Kind::Toggle(on);
    } else {
        c.set_value(&mode.id().into());
    }
    c.enabled = enabled && !busy;
    c.description = if loaded {
        pages::autostart_description(strings, state)
    } else {
        pages::autostart_base_description(strings)
    };
    if c.id == "general.autostart" {
        c.description.push('\n');
        c.description
            .push_str(strings.t(TextKey::Settings_AutostartModeHelp));
        if let Some(reason) = failed.filter(|_| !busy) {
            c.description.push('\n');
            c.description
                .push_str(strings.t(TextKey::Settings_AutostartFailed));
            c.description.push('\n');
            c.description
                .push_str(&strings.fmt(TextKey::Settings_AutostartReason, &[&reason]));
        }
    }
    c.tooltip = if busy {
        strings
            .t(if loaded {
                TextKey::Settings_AutostartWorking
            } else {
                TextKey::Settings_AutostartReading
            })
            .into()
    } else if failed.is_some() && state.changeable() {
        strings.t(TextKey::Settings_AutostartFailed).into()
    } else {
        pages::autostart_base_description(strings)
    };
    if c.id == "recommended.autostart" {
        c.description = strings.t(TextKey::Settings_RecommendedAutostart).into();
        if busy || (failed.is_some() && state.changeable()) {
            c.description.push('\n');
            c.description.push_str(&c.tooltip);
        } else if !state.changeable() || state == autostart::State::TaskDisabled {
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
                if id.starts_with("search.") {
                    "search.indexPickerError"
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
                    (self.autostart_state, self.autostart_mode),
                    self.autostart_loaded,
                    self.autostart_busy,
                    self.autostart_failed.as_deref(),
                );
                if let Some(c) = page
                    .controls
                    .iter_mut()
                    .find(|c| c.id == "general.startupShow")
                {
                    c.enabled = self.autostart_state.on();
                }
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
        if let Some(page) = self.pages[Page::Search as usize].as_mut() {
            page.controls.retain(|c| c.id != "search.indexPickerError");
            if let Some(id) = self
                .picker_error
                .as_deref()
                .filter(|id| *id != search_window_card::ADD_PROGRAM)
            {
                picker_failure(id, &mut page.controls);
            }
            let status = index::status_line();
            let mut description = None;
            if let Some(c) = page
                .controls
                .iter_mut()
                .find(|c| c.id == "search.indexStatus")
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
                .find(|c| c.id == "search.indexEnabled")
            {
                if let Some(description) = description {
                    header.description = description;
                }
            }
            search_window_card::update(
                &mut page.controls,
                &self.settings,
                self.search_shortcut.as_ref(),
                search_window::trigger::is_taken(),
                self.picker_error.as_deref(),
            );
            web_search_rows::update(&mut page.controls, &self.settings, &self.web_searches);
            command_rows::update(
                &mut page.controls,
                &self.settings,
                &self.commands,
                &self.programs,
            );
            command_rows::update(
                &mut page.controls,
                &self.settings,
                &self.custom_actions,
                &self.programs,
            );
            pair_list::update(&mut page.controls, &self.settings, &self.search_filters);
            page.text.clear();
        }
        self.edit_sync = true;
        if self.pages[self.navigation.page as usize].is_some() {
            self.layout_scroll();
        }
        self.dirty = true;
    }
    pub(super) fn start_autostart(&mut self, request: Option<Value>) {
        if self.autostart_busy {
            return;
        }
        self.autostart_busy = true;
        self.decorate_pages();
        let no = self.no;
        let store = self.store.clone();
        let strings = language::strings();
        if let Err(e) = std::thread::Builder::new()
            .name("oriel-settings-autostart".into())
            .spawn(move || {
                let start = Instant::now();
                let mode = match &request {
                    // The recommended switch keeps a faster start that is already on.
                    Some(Value::Bool(true)) => {
                        (!autostart::state().state.on()).then_some(autostart::Mode::Registry)
                    }
                    Some(Value::Bool(false)) => Some(autostart::Mode::Off),
                    Some(value) => value.as_str().and_then(autostart::Mode::from_id),
                    None => None,
                };
                let result = match mode {
                    Some(mode) => autostart::set_mode(mode),
                    None => autostart::repair_task().map(|_| ()),
                };
                // A failed repair is not a failed request; the state below still shows.
                let failed = result.err().filter(|_| request.is_some()).map(|e| {
                    autostart::blocked_by(&e).map_or_else(
                        || e.to_string(),
                        |state| strings.t(pages::autostart_presentation(state).2).into(),
                    )
                });
                let status = autostart::state();
                autostart_hook::record_task_exe(&store, &status);
                let (state, mode) = (status.state, status.mode);
                hub::settings_message(Message::AutostartDone {
                    no,
                    state,
                    mode,
                    failed,
                    ms: start.elapsed().as_secs_f64() * 1000.,
                });
            })
        {
            self.autostart_busy = false;
            self.autostart_state = autostart::State::Unavailable;
            self.autostart_mode = autostart::Mode::Off;
            self.autostart_failed = Some(e.to_string());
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
        if id.starts_with(search_window_card::REMOVE_PROGRAM) {
            if let Some(name) = c.row_label.as_deref() {
                self.change_ignored_program(name, false);
            }
            return true;
        }
        for (prefix, key) in [
            ("search.indexRoots.remove.", "IndexRootsJson"),
            ("search.indexExcluded.remove.", "IndexExcludedPathsJson"),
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
        if page == Page::Downloads && self.download_action(&id, &value) {
            return true;
        }
        if page == Page::About && self.about_action(&id, value.clone()) {
            return true;
        }
        if matches!(page, Page::Advanced | Page::Recommended) && self.advanced_action(&id) {
            return true;
        }
        if page == Page::Sidebar && self.sidebar_action(&id) {
            return true;
        }
        if page == Page::Search
            && (self.search_window_action(&id, &value)
                || self.pair_list_action::<WebSearch>(&id)
                || self.command_line_action::<CustomCommand>(&id)
                || self.command_line_action::<CustomAction>(&id)
                || self.pair_list_action::<SearchFilter>(&id))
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
            self.start_autostart(Some(value));
            return true;
        }
        if matches!(
            id.as_str(),
            "general.tab1Pick"
                | "general.tab2Pick"
                | "search.indexRoots.add"
                | "search.indexExcluded.add"
                | search_window_card::ADD_PROGRAM
        ) {
            hub::settings_message(Message::PickPath { no: self.no, id });
            return true;
        }
        if id == "search.indexRebuild" {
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
    fn change_ignored_program(&self, name: &str, add: bool) {
        let path = std::path::Path::new(name);
        if self
            .store
            .change_search_window_ignored_program(path, add)
            .is_err()
        {
            error(&self.diag, "change ignored program");
        }
    }

    pub(super) fn picked(&mut self, id: &str, path: String) {
        match id {
            search_window_card::ADD_PROGRAM => self.change_ignored_program(&path, true),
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
            "search.indexRoots.add" | "search.indexExcluded.add" => {
                let key = if id == "search.indexRoots.add" {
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

fn invalid_index_selection(id: &str, path: &std::path::Path) -> bool {
    matches!(id, "search.indexRoots.add" | "search.indexExcluded.add")
        && !oriel_core::settings::valid_index_path(path)
}

/// This function is called from the tool's message drain with no TLS borrow.
/// Show runs a modal loop on the Settings STA; each main HWND has its own thread.
pub(super) fn pick_path(hwnd: HWND, no: registry::WindowNo, id: &str) {
    let Some(ready) = with(|s| (s.no == no).then_some(s.com_ready)).flatten() else {
        return;
    };
    if id == "dl.browse"
        && with(|s| s.navigation.page == Page::Downloads && s.downloads.inline_picker())
            != Some(true)
    {
        return;
    }
    let result = ready.then(|| {
        if id == search_window_card::ADD_PROGRAM {
            oriel_shell::fileops::pick_file(hwnd, "*.exe", "*.exe")
        } else if id == "dl.browse" {
            match with(|s| s.downloads.start_folder.take()).flatten() {
                Some(folder) => download_page::pick_from(hwnd, &folder),
                None => oriel_shell::fileops::pick_folder_from_desktop(hwnd),
            }
        } else {
            oriel_shell::fileops::pick_folder_from_desktop(hwnd)
        }
    });
    with(|s| {
        if s.no != no {
            return;
        }
        if id == "dl.browse" {
            s.inline_picked(result.map(|r| r.map_err(|_| ())).unwrap_or(Err(())));
            return;
        }
        if id == "dl.pick" {
            s.download_picked(result.map(|r| r.map_err(|_| ())).unwrap_or(Err(())));
            return;
        }
        let failed = match result {
            Some(Ok(Some(path))) => {
                let invalid = invalid_index_selection(id, &path);
                if !invalid {
                    s.picked(id, path.to_string_lossy().into_owned());
                }
                invalid
            }
            Some(Ok(None)) => false,
            Some(Err(e)) => {
                error(&s.diag, &format!("settings picker: {:?}", e.code()));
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
    fn index_picker_reports_unsupported_locations_only_for_index_controls() {
        use std::path::Path;
        for id in ["search.indexRoots.add", "search.indexExcluded.add"] {
            assert!(invalid_index_selection(
                id,
                Path::new("ftp://localhost/folder")
            ));
            assert!(invalid_index_selection(id, Path::new(r"\\localhost")));
            assert!(!invalid_index_selection(id, Path::new(r"\\localhost\D$")));
        }
        assert!(!invalid_index_selection(
            "general.tab1Pick",
            Path::new("archive://test")
        ));
    }

    #[test]
    fn s2_index_removal_follows_displayed_path_after_refresh() {
        for (group, key) in [
            ("indexRoots", "IndexRootsJson"),
            ("indexExcluded", "IndexExcludedPathsJson"),
        ] {
            let mut settings = Settings::default();
            settings.set_json(key, oriel_core::json::json!([r"D:\wanted"]));
            let controls = pages::build(Page::Search, &settings);
            let row = controls
                .iter()
                .find(|c| c.id == format!("search.{group}.remove.0"))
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
    fn s2_search_picker_failure_is_visible() {
        let mut controls = pages::build(Page::Search, &Settings::default());
        picker_failure("search.indexRoots.add", &mut controls);
        let cards = pages::cards(Page::Search, &controls);
        let layout = crate::controls::PageLayout::new(&controls, &cards, &[], 700., 3., 2.);
        assert!(controls
            .iter()
            .enumerate()
            .any(|(i, c)| layout.slots[i].visible
                && c.id == "search.indexPickerError"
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
            decorate_autostart(
                &mut c,
                s,
                (state, autostart::Mode::Off),
                loaded,
                busy,
                failed.then_some("why"),
            );
            assert_eq!(c.enabled, state.changeable() && !busy);
            assert_eq!(c.value(), Value::Bool(state.on()));
            assert!(c.description.contains(s.t(reason)));
        }
    }
    #[test]
    fn autostart_initial_loading_and_tooltip_text() {
        use autostart::{
            Mode::{Off, Registry, Task},
            State::{Disabled, Enabled, TaskDisabled, Unavailable},
        };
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
            decorate_autostart(&mut c, strings, (Unavailable, Off), false, true, None);
            let help = strings.t(TextKey::Settings_AutostartModeHelp);
            assert_eq!(c.description, format!("{base}\n{help}"));
            assert_eq!(c.tooltip, strings.t(TextKey::Settings_AutostartReading));
            decorate_autostart(&mut c, strings, (Unavailable, Off), true, false, None);
            assert_eq!(c.tooltip, base);
            decorate_autostart(&mut c, strings, (Disabled, Off), true, true, None);
            assert_eq!(c.tooltip, strings.t(TextKey::Settings_AutostartWorking));
            decorate_autostart(
                &mut c,
                strings,
                (Disabled, Off),
                true,
                false,
                Some("0x80070005"),
            );
            assert_eq!(c.tooltip, strings.t(TextKey::Settings_AutostartFailed));
            // A refused change says why, next to the actual state.
            assert!(c.description.contains("0x80070005"));
            for (state, mode) in [
                (Enabled, Registry),
                (Enabled, Task),
                (TaskDisabled, Task),
                (Disabled, Off),
            ] {
                decorate_autostart(&mut c, strings, (state, mode), true, false, None);
                assert!(c.enabled && !c.description.contains("0x80070005"));
                assert_eq!(c.value(), Value::from(mode.id()));
            }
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
