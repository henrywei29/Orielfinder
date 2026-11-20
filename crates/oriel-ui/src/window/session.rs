//! Session capture, shared merge-save, and Dev inspection hooks.
use super::*;
use oriel_core::{
    session::{Session, ACTIVE, TABS},
    settings::{Placement, RECENT_FOLDERS},
};
use std::time::Instant;

pub(super) const WINDOW_PREFS_SKIP: &[&str] =
    &["placement", "lastFolder", TABS, ACTIVE, RECENT_FOLDERS];

fn save_skip(primary: bool, tool: bool, placement: bool) -> &'static [&'static str] {
    if tool {
        WINDOW_PREFS_SKIP
    } else if !primary {
        &[
            "placement",
            "lastFolder",
            "RightPanePath",
            TABS,
            ACTIVE,
            RECENT_FOLDERS,
        ]
    } else if !placement {
        &["placement", RECENT_FOLDERS]
    } else {
        &[RECENT_FOLDERS]
    }
}

impl App {
    pub(super) fn session_snapshot(&self) -> Session {
        let mut tabs = Vec::with_capacity(self.win.panes.tabs.len());
        let mut active = 0;
        for (index, tab) in self.win.panes.tabs.iter().enumerate() {
            if index == self.win.panes.active_tab {
                active = tabs.len();
            }
            if let Some(record) =
                tab.session_record(|id| self.win.panes.get(id).map(|pane| pane.tab_snapshot()))
            {
                tabs.push(record);
            }
        }
        let active = active.min(tabs.len().saturating_sub(1));
        Session { tabs, active }
    }

    pub(super) fn merge_window_settings(&mut self, current: Option<Placement>) {
        if let Some(kind) = self.tool {
            if let Some(placement) = current {
                let mut settings = self.store.snapshot();
                settings.set_placement_at(kind.placement_key(), placement);
                if let Err(e) = self
                    .store
                    .save_merged(&mut settings, save_skip(false, true, true))
                {
                    error(&self.diag, &format!("tool placement save: {e}"));
                }
            }
            return;
        }
        self.store_browse_settings();
        let placement = self
            .fullscreen
            .placement_for_save(current)
            .filter(|_| self.primary);
        if let Some(placement) = placement {
            self.settings.set_placement(placement);
        }
        let session = self.primary.then(|| {
            let started = Instant::now();
            let session = self.session_snapshot();
            session.write(&mut self.settings);
            (
                session.tabs.len(),
                session.active,
                started.elapsed().as_micros(),
            )
        });
        let skip = save_skip(self.primary, false, placement.is_some());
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
            }
            Err(e) => error(&self.diag, &format!("settings save: {e}")),
        }
    }

    #[cfg(not(feature = "release"))]
    pub(super) fn test_session_step(&mut self, step: &str) -> bool {
        let mut fields = Vec::new();
        let event = match step {
            "session:state" => {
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
                if self.primary && self.tool.is_none() {
                    self.merge_window_settings(None);
                    return true;
                }
                fields.push(("reason".into(), "secondary".into()));
                "session_save_refused"
            }
            "recent:state" => {
                let recent = self.store.recent_folders();
                fields.push(("count".into(), recent.len().to_string()));
                for (index, path) in recent.iter().enumerate() {
                    fields.push((
                        format!("recent_{index}"),
                        path.to_string_lossy().into_owned(),
                    ));
                }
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
