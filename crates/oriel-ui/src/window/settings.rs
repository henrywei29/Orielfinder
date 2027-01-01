//! M9.1: WM_APP + 87. Payloads live in hub-owned inboxes, never in raw HWND pointers.
//! Post failure / unregister drops inboxes. LPARAM is the generation (no heap ownership).
use super::*;
use oriel_core::settings::{schema, ChangeRecord};
use std::{
    collections::{HashMap, HashSet},
    sync::{Mutex, OnceLock},
    time::Instant,
};

pub(super) const WM_SETTINGS_CHANGED: u32 = WM_APP + 87;
type Handler = fn(&mut App, &[String]);
#[derive(Default)]
pub(super) struct LiveApply {
    generation: u64,
    entries: Vec<(&'static str, Handler)>,
}
impl LiveApply {
    pub(super) fn register(&mut self, key_or_prefix: &'static str, handler: Handler) {
        self.entries.push((key_or_prefix, handler));
    }
    fn handlers(&mut self, keys: &[String]) -> Vec<Handler> {
        if self.entries.is_empty() {
            self.register("Language", language);
            self.register("KeyBindingsJson", bindings);
            self.register("FavoritesOrderJson", favorite_order);
            self.register("Theme", theme);
            self.register("UseCustomAccent", theme);
            self.register("CustomAccentColor", theme);
            for key in [
                "FontFamily",
                "density",
                "iconFontScale",
                "listColumnWidth",
                "CustomSidebarWidth",
                "IconPack",
                "ProductIcon",
            ] {
                self.register(key, assets);
            }
            self.register("Sidebar*", sidebar);
            for key in [
                "ShowFavoritesTree",
                "FolderCustomIconsEnabled",
                "ColorLabelsExpanded",
                "FolderTagsEnabled",
            ] {
                self.register(key, sidebar);
            }
            for key in [
                "ShelfEnabled",
                "ShelfSaveEnabled",
                "ShelfAutoCollapse",
                "AnimationsEnabled",
            ] {
                self.register(key, shelf);
            }
            self.register("ShowGitIntegration", git);
            for key in [
                "PersistentIndexEnabled",
                "IndexExternalDrivesEnabled",
                "IndexRootsJson",
                "IndexExcludedPathsJson",
            ] {
                self.register(key, index);
            }
            self.register("ZipLegacyCodePage", zip);
            self.register("MultiPaneLayoutMode", layout);
            self.register("MinimizeToTray", tray);
            self.register("ExplorerTakeover", tray);
            self.register("UndoHistorySize", undo);
            for key in [
                "millerClickBehavior",
                "autoFitColumnWidth",
                "millerFolderOpenAlignment",
            ] {
                self.register(key, miller);
            }
            self.register("showThumbnails", thumbnails);
            self.register("ShowCheckboxes", checkboxes);
            self.register("ExplicitViewGroupBy", grouping);
            self.register("PreviewZoomModifier", preview_zoom);
            self.register(
                oriel_core::settings::KEY_SEARCH_FILTERS_JSON,
                search_filters,
            );
            for key in ["showHiddenFiles", "showFileExtensions"] {
                self.register(key, browsing);
            }
        }
        let mut handlers = Vec::new();
        for (pattern, handler) in &self.entries {
            if keys.iter().any(|key| matches_key(pattern, key))
                && !handlers.iter().any(|h| std::ptr::fn_addr_eq(*h, *handler))
            {
                handlers.push(*handler);
            }
        }
        handlers
    }
}
fn bindings(app: &mut App, _: &[String]) {
    hub::reload_bindings();
    app.rebuild_shortcut_index();
    app.refresh_help();
}
fn favorite_order(_app: &mut App, _: &[String]) {
    favorites::apply_saved_preference();
}
fn theme(app: &mut App, keys: &[String]) {
    appearance::settings_changed(
        app.hwnd,
        &app.store.snapshot(),
        keys,
        app.settings_live.generation,
    );
}
fn language(app: &mut App, _: &[String]) {
    app.apply_language();
    app.refresh_appearance_assets();
}
fn assets(app: &mut App, keys: &[String]) {
    if keys.iter().any(|key| {
        matches!(
            key.as_str(),
            "density" | "iconFontScale" | "listColumnWidth" | "CustomSidebarWidth"
        )
    }) {
        app.apply_appearance_metrics(keys.iter().any(|key| key == "iconFontScale"));
    }
    if keys
        .iter()
        .any(|key| matches!(key.as_str(), "FontFamily" | "IconPack" | "ProductIcon"))
    {
        app.refresh_appearance_assets();
    }
}
fn matches_key(pattern: &str, key: &str) -> bool {
    pattern
        .strip_suffix('*')
        .map_or(pattern == key, |prefix| key.starts_with(prefix))
}
fn sidebar(app: &mut App, keys: &[String]) {
    app.apply_collapse(false);
    if keys
        .iter()
        .any(|key| !matches!(key.as_str(), "SidebarCollapsed" | "SidebarAutoReveal"))
    {
        app.apply_sidebar_preferences();
    }
}
fn shelf(app: &mut App, keys: &[String]) {
    app.apply_shelf_preferences(keys);
    if keys.iter().any(|key| key == "AnimationsEnabled") {
        let enabled = app.settings.animations_enabled();
        app.each_pane(|pane, ctx| {
            pane.s.views.miller.set_animations_enabled(enabled);
            ctx.changed(true);
        });
        app.anim_refresh_switch("setting");
    }
}
fn git(app: &mut App, _: &[String]) {
    app.git_changed(false);
}
fn index(app: &mut App, _: &[String]) {
    super::index::restart(app);
}
fn zip(app: &mut App, _: &[String]) {
    oriel_fs::archive::set_code_page(app.settings.zip_legacy_code_page());
    app.zip_codepage_changed();
}
fn search_filters(app: &mut App, _: &[String]) {
    let active = app.win.panes.active_id();
    app.each_pane(|pane, ctx| pane.search_filters_changed(ctx, pane.s.id == active));
}

fn browsing(app: &mut App, keys: &[String]) {
    let hidden = app.settings.get_bool("showHiddenFiles").unwrap_or(false);
    let extensions = app.settings.get_bool("showFileExtensions").unwrap_or(true);
    app.each_pane(|p, ctx| {
        if keys.iter().any(|k| k == "showHiddenFiles") {
            p.apply_hidden(ctx, hidden);
        }
        if keys.iter().any(|k| k == "showFileExtensions") {
            p.apply_extensions(ctx, extensions);
        }
    });
    app.poll_favorites();
}
fn layout(app: &mut App, _: &[String]) {
    let mode = crate::workspace::classic::LayoutMode::from_setting(
        app.settings.number_value("MultiPaneLayoutMode"),
    );
    app.apply_layout_setting(mode);
}
fn tray(_app: &mut App, _: &[String]) {
    hub::request_tray(None);
}
fn undo(app: &mut App, _: &[String]) {
    app.win
        .services
        .ops
        .history
        .set_depth(app.settings.undo_history_size());
}
fn miller(app: &mut App, _: &[String]) {
    app.each_pane(|p, ctx| p.apply_miller_preferences(ctx));
}
fn thumbnails(app: &mut App, _: &[String]) {
    let data = app.paths.data.clone();
    app.each_pane(|p, ctx| p.apply_thumbnails(ctx, &data));
}
fn checkboxes(app: &mut App, _: &[String]) {
    app.each_pane(|p, ctx| p.apply_checkboxes(ctx));
}
fn grouping(app: &mut App, _: &[String]) {
    let group = app
        .settings
        .string_value("ExplicitViewGroupBy")
        .and_then(crate::pane::group::GroupBy::from_id)
        .unwrap_or_default();
    app.each_pane(|p, ctx| {
        p.s.views.explicit_group_by = group;
        p.finish_marquee(ctx);
        p.apply_grouping();
        p.layout(ctx);
        ctx.changed(true);
    });
}
fn preview_zoom(app: &mut App, _: &[String]) {
    super::preview::apply_zoom_preference(app);
}

#[derive(Default)]
struct Pending {
    keys: Vec<String>,
    waiting: HashSet<registry::WindowNo>,
    windows: usize,
    apply_ms_max: f64,
    language: Option<String>,
    started: Option<Instant>,
}
#[derive(Default)]
struct Broadcasts {
    inboxes: HashMap<registry::WindowNo, Vec<Arc<ChangeRecord>>>,
    pending: HashMap<u64, Pending>,
    latest: Option<Arc<ChangeRecord>>,
    windows: usize,
}
fn broadcasts() -> &'static Mutex<Broadcasts> {
    static STATE: OnceLock<Mutex<Broadcasts>> = OnceLock::new();
    STATE.get_or_init(Mutex::default)
}
pub(super) fn publish(change: ChangeRecord) {
    if downloads::affects(&change.keys) {
        hub::post(downloads::RELOAD);
    }
    if change.keys.iter().any(|key| key == "ExplorerTakeover") {
        explorer::cancel_pending();
    }
    if change
        .keys
        .iter()
        .any(|key| key.starts_with("SearchWindow"))
    {
        search_window::trigger::settings_changed();
    }
    hub::with_settings_targets(|targets| fan_out(change, targets));
    hub::notify_pickers(WM_SETTINGS_CHANGED);
}
fn fan_out(change: ChangeRecord, targets: Vec<(registry::WindowNo, isize)>) {
    let change = Arc::new(change);
    let mut state = broadcasts().lock().unwrap_or_else(|e| e.into_inner());
    if state
        .latest
        .as_ref()
        .is_none_or(|last| last.generation < change.generation)
    {
        state.latest = Some(change.clone());
    }
    let mut pending = Pending {
        keys: change.keys.clone(),
        language: change.keys.iter().any(|k| k == "Language").then(|| {
            change
                .get("Language")
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_else(|| "system".into())
        }),
        started: Some(Instant::now()),
        ..Default::default()
    };
    for (no, hwnd) in targets {
        state.inboxes.entry(no).or_default().push(change.clone());
        // SAFETY: process-local numeric generation, no pointers; posting to a stale HWND fails.
        if unsafe {
            PostMessageW(
                HWND(hwnd as _),
                WM_SETTINGS_CHANGED,
                WPARAM(0),
                LPARAM(change.generation as isize),
            )
        }
        .is_ok()
        {
            pending.waiting.insert(no);
            pending.windows += 1;
        } else {
            state.inboxes.remove(&no);
        }
    }
    state.windows = pending.windows;
    if pending.windows == 0 {
        emit(change.generation, &pending);
    } else {
        state.pending.insert(change.generation, pending);
    }
}
fn emit(generation: u64, pending: &Pending) {
    if let Some(code) = &pending.language {
        let locale = super::language::system_locale();
        let lang = oriel_core::language::resolve(
            oriel_core::language::LangSetting::parse(code, locale),
            locale,
        );
        hub::hub_event(
            "language_applied",
            &[
                ("lang", lang.code()),
                ("windows", &pending.windows.to_string()),
                (
                    "ms",
                    &format!(
                        "{:.3}",
                        pending
                            .started
                            .map_or(0., |s| s.elapsed().as_secs_f64() * 1000.)
                    ),
                ),
            ],
        );
    }
    hub::hub_event(
        "settings_changed",
        &[
            ("generation", &generation.to_string()),
            ("keys", &pending.keys.join(",")),
            ("windows", &pending.windows.to_string()),
            ("apply_ms_max", &format!("{:.3}", pending.apply_ms_max)),
            (
                "ms",
                &format!(
                    "{:.3}",
                    pending
                        .started
                        .map_or(0., |start| start.elapsed().as_secs_f64() * 1000.)
                ),
            ),
        ],
    );
}
pub(super) fn acknowledge(no: registry::WindowNo, generation: u64, ms: f64) {
    let mut state = broadcasts().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(pending) = state.pending.get_mut(&generation) {
        pending.waiting.remove(&no);
        pending.apply_ms_max = pending.apply_ms_max.max(ms);
        if pending.waiting.is_empty() {
            if let Some(pending) = state.pending.remove(&generation) {
                emit(generation, &pending);
            }
        }
    }
}
pub(super) fn forget(no: registry::WindowNo) {
    let generations = {
        let mut state = broadcasts().lock().unwrap_or_else(|e| e.into_inner());
        state.inboxes.remove(&no);
        state.pending.keys().copied().collect::<Vec<_>>()
    };
    for generation in generations {
        acknowledge(no, generation, 0.);
    }
}
pub(super) fn registered(no: registry::WindowNo, hwnd: HWND) {
    let mut state = broadcasts().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(change) = state.latest.clone() {
        state.inboxes.entry(no).or_default().push(change.clone());
        // SAFETY: owned notification queue; numeric generation, no cross-thread pointer.
        if unsafe {
            PostMessageW(
                hwnd,
                WM_SETTINGS_CHANGED,
                WPARAM(0),
                LPARAM(change.generation as isize),
            )
        }
        .is_err()
        {
            state.inboxes.remove(&no);
        }
    }
}
pub(super) fn receive(hwnd: HWND) {
    receive_inbox(hwnd, None);
}
pub(super) fn receive_owned(hwnd: HWND, no: registry::WindowNo) {
    receive_inbox(hwnd, Some(no));
}
/// A dedicated tool consumes the same owned M9.1 notifications and acknowledges
/// each generation, without requiring a browsing App or its live-apply handlers.
pub(super) fn take(no: registry::WindowNo) -> Vec<Arc<ChangeRecord>> {
    let mut changes = broadcasts()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .inboxes
        .remove(&no)
        .unwrap_or_default();
    changes.sort_by_key(|c| c.generation);
    changes
}
fn receive_inbox(hwnd: HWND, owner: Option<registry::WindowNo>) {
    let applied = with_app(|app| {
        let no = owner.unwrap_or(app.no);
        let mut applied = Vec::new();
        let mut changes = broadcasts()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .inboxes
            .remove(&no)
            .unwrap_or_default();
        changes.sort_by_key(|c| c.generation);
        for change in changes {
            let start = Instant::now();
            if !app.closing && change.generation > app.settings_live.generation {
                let before = app.settings.clone();
                app.store.apply_change(&mut app.settings, &change);
                let mut keys = change.keys.clone();
                for spec in schema::SETTINGS {
                    if keys.iter().any(|k| k == spec.key) {
                        continue;
                    }
                    let raw_before = before
                        .json(spec.key)
                        .or_else(|| spec.legacy_keys.iter().find_map(|key| before.json(key)));
                    let raw_after = app.settings.json(spec.key).or_else(|| {
                        spec.legacy_keys
                            .iter()
                            .find_map(|key| app.settings.json(key))
                    });
                    // The broadcast already names changed preferences. Do not reparse
                    // large JSON strings for those keys or identical unchanged fields.
                    if raw_before != raw_after && before.get(spec.key) != app.settings.get(spec.key)
                    {
                        keys.push(spec.key.into());
                    }
                }
                let handlers = app.settings_live.handlers(&keys);
                app.settings_live.generation = change.generation;
                for handler in handlers {
                    handler(app, &keys);
                }
                changed(app, true);
                record(
                    &app.diag,
                    "settings_applied",
                    &[
                        ("generation", &change.generation.to_string()),
                        ("keys", &keys.join(",")),
                        ("sidebar_home", &app.sidebar_home_visible().to_string()),
                    ],
                );
            }
            applied.push((no, change.generation, start));
        }
        applied
    });
    if let Some(applied) = applied {
        super::language::sync_native();
        for (no, generation, start) in applied {
            acknowledge(no, generation, start.elapsed().as_secs_f64() * 1000.);
        }
    } else {
        let _ = platform::post(hwnd, WM_SETTINGS_CHANGED);
    }
}

#[cfg(not(feature = "release"))]
impl App {
    pub(super) fn test_settings(&mut self, step: &str) {
        if super::settings_window::test_hook(self.hwnd, step, &self.diag) {
            return;
        }
        if let Some(op) = step.strip_prefix("run:") {
            // Targeted IPC driver for existing Dev hooks. Autostart mutations
            // remain exclusively behind their validated private-registry path.
            if let Some(name) = op.strip_prefix("click-item:") {
                if let Some(point) = self.with_pane(|p, _| p.test_item_point(name)) {
                    let packed = ((point[1].round() as i32 as u16 as isize) << 16)
                        | (point[0].round() as i32 as u16 as isize);
                    let _ = platform::post_params(self.hwnd, WM_LBUTTONDOWN, 1, packed);
                    let _ = platform::post_params(self.hwnd, WM_LBUTTONUP, 0, packed);
                }
            } else if run_window_test_step(op) {
                self.tab_request(super::tabs::TabRequest::Test(op.into()));
            } else if let Some((verb @ ("menu" | "menupick"), rest)) = op.split_once(':') {
                self.with_pane(|p, ctx| p.test_menu_step(ctx, verb, rest));
            }
            return;
        }
        if step == "feature-state" {
            self.each_pane(|p, ctx| p.settings_feature_state(ctx));
            return;
        }
        if step == "state" {
            let state = broadcasts().lock().unwrap_or_else(|e| e.into_inner());
            record(
                &self.diag,
                "settings_state",
                &[
                    (
                        "generation",
                        &state
                            .latest
                            .as_ref()
                            .map_or(0, |c| c.generation)
                            .to_string(),
                    ),
                    (
                        "keys",
                        &state
                            .latest
                            .as_ref()
                            .map_or(String::new(), |c| c.keys.join(",")),
                    ),
                    ("windows", &state.windows.to_string()),
                    (
                        "applied_generation",
                        &self.settings_live.generation.to_string(),
                    ),
                    ("sidebar_home", &self.sidebar_home_visible().to_string()),
                ],
            );
        } else if let Some(key) = step.strip_prefix("get:") {
            if let Some(spec) = schema::find(key) {
                let value = self.settings.get(spec.key).unwrap_or_default();
                record(
                    &self.diag,
                    "settings_value",
                    &[("key", spec.key), ("value", &value.to_string())],
                );
            }
        } else if let Some((key, raw)) = step.strip_prefix("set:").and_then(|s| s.split_once('=')) {
            let result = oriel_core::json::from_str(raw)
                .map_err(io::Error::other)
                .and_then(|v| self.store.set(key, v));
            if let Err(e) = result {
                record(
                    &self.diag,
                    "settings_hook_error",
                    &[("error", &e.to_string())],
                );
            }
        }
    }
}

#[cfg(not(feature = "release"))]
fn run_window_test_step(op: &str) -> bool {
    [
        "multi:",
        "tray:",
        "shelf:",
        "side:state",
        "side:collapse",
        "side:menu",
        "side:cursor:",
        "side:cell:",
        "side:edge-drag:",
        "side:leave",
        "split:toggle",
        "progress:",
        "index:",
        "search:",
        "key:",
        "edit:",
        "keys:",
        "bindings:",
        "help:",
        "focus:",
        "checkbox:",
        "tags:",
        "icon:",
        "picker:",
        "theme:",
        "appearance:",
        "iconpack:",
        "palette:",
        "sys:",
        "anim:",
        "uia:",
        "focus:region:",
        "toast:test:",
        "tab:",
        "crash:",
        "stall:",
        "backup:",
        "onboarding:",
        "nav:",
        "addr:",
        "crumb:",
        "group:",
        "preview:",
        "ql:",
    ]
    .iter()
    .any(|prefix| op.starts_with(prefix))
}

#[cfg(test)]
mod tests {
    #[cfg(not(feature = "release"))]
    #[test]
    fn uia_hook_routes_through_settings_run() {
        assert!(super::run_window_test_step("anim:state"));
        assert!(super::run_window_test_step("side:menu:ColorLabel(0)"));
        assert!(super::run_window_test_step("uia:state"));
        assert!(super::run_window_test_step("sys:hcset:aquatic"));
        assert!(super::run_window_test_step("progress:demo"));
        assert!(super::run_window_test_step("help:open"));
        assert!(super::run_window_test_step("shelf:open"));
        assert!(super::run_window_test_step("focus:region:next"));
        assert!(super::run_window_test_step("palette:open"));
        assert!(super::run_window_test_step("search:state"));
        assert!(super::run_window_test_step("preview:toggle"));
        assert!(super::run_window_test_step("ql:open"));
        assert!(!super::super::shortcuts::test_op("focus:region:next"));
        assert!(!super::run_window_test_step("set:Theme=dark"));
    }
    use super::*;
    #[test]
    fn registry_matches_only_requested_keys_and_groups_handlers() {
        let mut registry = LiveApply::default();
        let handlers = registry.handlers(&["IndexExternalDrivesEnabled".into()]);
        assert_eq!(handlers.len(), 1);
        assert!(std::ptr::fn_addr_eq(handlers[0], index as Handler));
        assert_eq!(registry.handlers(&["FavoritesOrderJson".into()]).len(), 1);
        assert_eq!(
            registry
                .handlers(&[
                    "SidebarShowHome".into(),
                    "SidebarShowNetwork".into(),
                    "ShowFavoritesTree".into()
                ])
                .len(),
            1
        );
        assert!(registry.handlers(&["Unrelated".into()]).is_empty());
        assert_eq!(
            registry
                .handlers(&[
                    "ShelfEnabled".into(),
                    "AnimationsEnabled".into(),
                    "ShowGitIntegration".into()
                ])
                .len(),
            2
        );
        assert!(!matches_key("Sidebar*", "OtherSidebar"));
        assert!(!matches_key("ShelfEnabled", "ShelfEnabledExtra"));
    }
}
