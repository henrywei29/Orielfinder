//! Session capture, shared merge-save, and Dev inspection hooks.
use super::*;
use oriel_core::settings::{SettingsStore, KEY_RECENT_COMMAND_IDS, KEY_SHELF_ITEMS_JSON};
use oriel_core::{
    session::{Session, ACTIVE, TABS},
    settings::{Placement, RECENT_FOLDERS, RECENT_ITEMS},
};
use std::{sync::Mutex, thread::JoinHandle, time::Instant};

// Only durable settings writes are drained at process exit. File validation
// and Shell icon requests may be stuck on a disconnected share and are abandoned.
static WRITERS: Mutex<Vec<JoinHandle<()>>> = Mutex::new(Vec::new());

pub(super) fn drain_saves() {
    let writers = std::mem::take(&mut *WRITERS.lock().unwrap_or_else(|e| e.into_inner()));
    for writer in writers {
        let _ = writer.join();
    }
}

fn persist_owner(
    store: SettingsStore,
    no: registry::WindowNo,
    primary: bool,
    placement: bool,
    session: (usize, usize, u128),
) -> io::Result<()> {
    let write = move || {
        let win = no.to_string();
        if let Err(e) = store.flush_current() {
            let err = e.to_string();
            if primary {
                hub::hub_event("settings_save_error", &[("error", &err)]);
            } else {
                hub::hub_event("settings_save_error", &[("window", &win), ("error", &err)]);
            }
            return;
        }
        let (tabs, active, us) = session;
        let placement_s = placement.to_string();
        let tabs_s = tabs.to_string();
        let active_s = active.to_string();
        let us_s = us.to_string();
        if primary {
            hub::hub_event("settings_saved", &[("placement", &placement_s)]);
            hub::hub_event(
                "session_saved",
                &[("tabs", &tabs_s), ("active", &active_s), ("us", &us_s)],
            );
        } else {
            hub::hub_event(
                "settings_saved",
                &[("window", &win), ("placement", &placement_s)],
            );
            hub::hub_event(
                "session_saved",
                &[
                    ("window", &win),
                    ("tabs", &tabs_s),
                    ("active", &active_s),
                    ("us", &us_s),
                ],
            );
        }
    };
    let writer = std::thread::Builder::new()
        .name("oriel-session-save".into())
        .spawn(write)?;
    let mut writers = WRITERS.lock().unwrap_or_else(|e| e.into_inner());
    writers.retain(|w| !w.is_finished());
    writers.push(writer);
    Ok(())
}
const SESSION_KEYS: &[&str] = &[
    "placement",
    "lastFolder",
    "RightPanePath",
    TABS,
    ACTIVE,
    KEY_SHELF_ITEMS_JSON,
];
pub(super) const WINDOW_PREFS_SKIP: &[&str] = &[
    "placement",
    "lastFolder",
    "RightPanePath",
    TABS,
    ACTIVE,
    RECENT_FOLDERS,
    RECENT_ITEMS,
    KEY_SHELF_ITEMS_JSON,
    KEY_RECENT_COMMAND_IDS,
];

fn save_skip(owner: bool, placement: bool) -> &'static [&'static str] {
    if !owner {
        WINDOW_PREFS_SKIP
    } else if !placement {
        &[
            "placement",
            RECENT_FOLDERS,
            RECENT_ITEMS,
            KEY_RECENT_COMMAND_IDS,
        ]
    } else {
        &[RECENT_FOLDERS, RECENT_ITEMS, KEY_RECENT_COMMAND_IDS]
    }
}

impl App {
    pub(super) fn keep_tabs_on_close(&self) -> bool {
        self.store.snapshot().number_value("Tab1StartupBehavior") == Some(1.0)
    }

    pub(super) fn session_snapshot(&self) -> Session {
        let mut tabs = Vec::with_capacity(self.win.panes.tabs.len());
        let mut active = 0;
        for (index, tab) in self.win.panes.tabs.iter().enumerate() {
            if index == self.win.panes.active_tab {
                active = tabs.len();
            }
            if let Some(record) = tab.session_record(|id| {
                self.win
                    .panes
                    .get(id)
                    .map(|pane| pane.tab_snapshot_for_session())
            }) {
                tabs.push(record);
            }
        }
        let active = active.min(tabs.len().saturating_sub(1));
        Session { tabs, active }
    }

    pub(super) fn merge_window_settings(&mut self, current: Option<Placement>) -> bool {
        if let Some(kind) = self.tool {
            let Some(placement) = current else {
                return false;
            };
            let mut settings = self.store.snapshot();
            settings.set_placement_at(kind.placement_key(), placement);
            return self
                .store
                .save_merged(&mut settings, WINDOW_PREFS_SKIP)
                .inspect_err(|e| error(&self.diag, &format!("tool placement save: {e}")))
                .is_ok();
        }
        let owner = hub::is_session_owner(self.no);
        if owner {
            self.store
                .refresh_merge_keys(&mut self.settings, SESSION_KEYS);
        }
        self.store_browse_settings(owner);
        let placement = self
            .fullscreen
            .placement_for_save(current)
            .filter(|_| owner && self.settings.get_bool("RememberWindowPosition") != Some(false));
        if let Some(placement) = placement {
            self.settings.set_placement(placement);
        }
        let session = owner.then(|| {
            let started = Instant::now();
            self.capture_shelf();
            let mut session = if self.keep_tabs_on_close() {
                self.session_snapshot()
            } else {
                self.settings.remove("lastFolder");
                self.settings.remove("RightPanePath");
                Session {
                    tabs: Vec::new(),
                    active: 0,
                }
            };
            session.open_home();
            session.write(&mut self.settings);
            (
                session.tabs.len(),
                session.active,
                started.elapsed().as_micros(),
            )
        });
        let skip = save_skip(owner, placement.is_some());
        if let Some(summary) = session.filter(|_| self.first_frame) {
            let result = self
                .store
                .publish_merged(&mut self.settings, skip)
                .and_then(|()| {
                    persist_owner(
                        self.store.clone(),
                        self.no,
                        self.primary,
                        placement.is_some(),
                        summary,
                    )
                    .or_else(|_| self.store.flush_current())
                });
            return result
                .inspect_err(|e| error(&self.diag, &format!("session save: {e}")))
                .is_ok();
        }
        match self.store.save_merged(&mut self.settings, skip) {
            Ok(()) => {
                record(
                    &self.diag,
                    "settings_saved",
                    &[(
                        "placement",
                        if placement.is_some() { "true" } else { "false" },
                    )],
                );
                if let Some((tabs, active, us)) = session {
                    record(
                        &self.diag,
                        "session_saved",
                        &[
                            ("tabs", &tabs.to_string()),
                            ("active", &active.to_string()),
                            ("us", &us.to_string()),
                        ],
                    );
                }
                true
            }
            Err(e) => {
                error(&self.diag, &format!("settings save: {e}"));
                false
            }
        }
    }

    #[cfg(not(feature = "release"))]
    pub(super) fn test_session_step(&mut self, step: &str) -> bool {
        let mut fields = Vec::new();
        let event = match step {
            "session:state" => {
                if let Some(owner) = hub::session_owner() {
                    fields.push(("owner".into(), owner.to_string()));
                }
                fields.push(("tabs".into(), self.win.panes.tabs.len().to_string()));
                fields.push(("active".into(), self.win.panes.active_tab.to_string()));
                for (index, tab) in self.win.panes.tabs.iter().enumerate() {
                    let Some(snapshot) = self.tab_snapshot_at(index) else {
                        continue;
                    };
                    let view = if snapshot.kind == oriel_core::session::TabKind::Folder {
                        snapshot.view
                    } else {
                        snapshot.kind.default_view()
                    };
                    let loaded = self
                        .win
                        .panes
                        .get(tab.workspace.active())
                        .is_some_and(|pane| pane.session_start.is_none());
                    for (key, value) in [
                        ("kind", snapshot.kind.key().into()),
                        ("path", snapshot.path.unwrap_or_default()),
                        ("view", view.value().to_string()),
                        ("icon", snapshot.icon_size.to_string()),
                        ("loaded", loaded.to_string()),
                    ] {
                        fields.push((format!("tab_{index}_{key}"), value));
                    }
                }
                "session_state"
            }
            "session:save" => {
                if hub::is_session_owner(self.no) {
                    self.merge_window_settings(None);
                    return true;
                }
                fields.push(("reason".into(), "secondary".into()));
                "session_save_refused"
            }
            "recent:add-zip" | "recent:return"
                if oriel_core::identity::instance_scope()
                    .is_some_and(|s| s.starts_with("imp008-")) =>
            {
                if step == "recent:add-zip" {
                    if let Some(root) = self.store.path().parent().and_then(|p| p.parent()) {
                        self.store.note_recent_file(&root.join("sample.zip"));
                        hub::recent_changed();
                    }
                } else {
                    self.with_pane(|p, ctx| {
                        if oriel_core::location::archive_location(&p.s.model.root).is_some() {
                            record(ctx.diag, "recent_archive_opened", &[]);
                        }
                        p.enter_special(ctx, crate::pane::special::Location::Home);
                    });
                }
                return true;
            }
            "recent:open-first" | "recent:remove-first" | "recent:clear"
                if oriel_core::identity::instance_scope()
                    .is_some_and(|scope| scope.starts_with("imp008-")) =>
            {
                use crate::pane::{context_menu::Cmd, home_page::SectionKind, menus::Origin};
                self.with_pane(|p, ctx| {
                    if p.s.location != crate::pane::special::Location::Home {
                        return;
                    }
                    let (path, cmd) = if step == "recent:clear" {
                        (None, Cmd::ClearRecent)
                    } else {
                        let Some(card) =
                            p.s.home_page
                                .cards
                                .iter()
                                .find(|c| c.section() == SectionKind::Recent)
                        else {
                            return;
                        };
                        let cmd = if step == "recent:open-first" {
                            Cmd::Open
                        } else {
                            Cmd::RemoveRecent
                        };
                        (Some(card.path.clone()), cmd)
                    };
                    let origin = Origin::Recent {
                        path,
                        is_folder: false,
                    };
                    p.menu_command(ctx, origin, [0, 0], Some(cmd));
                });
                return true;
            }
            "recent:state" => {
                fields.push((
                    "count".into(),
                    self.store.recent_items().local().len().to_string(),
                ));
                "recent_state"
            }
            _ => return false,
        };
        let fields: Vec<_> = fields
            .iter()
            .map(|(k, v): &(String, String)| (k.as_str(), v.as_str()))
            .collect();
        record(&self.diag, event, &fields);
        true
    }
}

#[cfg(test)]
mod tests;
