use super::*;
use crate::command::{CommandEntry, SettingAction, ShortcutIndex};
use oriel_core::catalogue::Key;

/// Wake each window after the hub publishes new bindings.
pub(super) const WM_BINDINGS_CHANGED: u32 = WM_APP + 69;

#[cfg(not(feature = "release"))]
pub(super) fn record_git_toast(diag: &SharedDiagnostics, toast: &crate::pane::toast::Toast) {
    if let Some((text, kind)) = toast.text() {
        record(
            diag,
            "toast",
            &[
                ("command", "span.settings.toggle.git"),
                ("text", text),
                ("kind", &format!("{kind:?}")),
            ],
        );
    }
}

impl App {
    pub(super) fn rebuild_shortcut_index(&mut self) {
        let bindings = hub::bindings();
        if self
            .shortcuts
            .as_ref()
            .is_some_and(|(current, _)| Arc::ptr_eq(current, &bindings))
        {
            return;
        }
        let index = ShortcutIndex::new(&bindings, |key, first, duplicate| {
            record(
                &self.diag,
                "shortcut_duplicate",
                &[
                    ("chord", &key.to_string()),
                    ("first", first),
                    ("duplicate", duplicate),
                ],
            );
        });
        self.shortcuts = Some((bindings, index));
    }

    pub(super) fn resolve_shortcut(
        &mut self,
        chord: KeyChord,
        scan: u8,
    ) -> Option<&'static CommandEntry> {
        if self.shortcuts.is_none() {
            self.rebuild_shortcut_index();
        }
        self.shortcuts.as_ref()?.1.resolve(chord, scan)
    }

    pub(super) fn setting_shortcut(&mut self, entry: &CommandEntry, action: SettingAction) {
        use crate::pane::toast::ToastKind;
        let name = entry.display_name(self.win.active().model.strings);
        let value = if let SettingAction::Toggle(
            key @ ("ShowCheckboxes" | "RememberWindowPosition" | "ShowCopilotMenu"),
            default,
        ) = action
        {
            let next = !self.store.snapshot().get_bool(key).unwrap_or(default);
            if let Err(e) = self.store.set(key, next.into()) {
                error(&self.diag, &format!("settings command: {e}"));
                return;
            }
            Some(next)
        } else {
            self.store
                .edit_shortcut_preference(|settings| match action {
                    SettingAction::Toggle(key, default)
                        if matches!(key, "showHiddenFiles" | "showFileExtensions") =>
                    {
                        let next = !self.settings.bool_value(key).unwrap_or(default);
                        settings.set_bool(key, next);
                        Some(next)
                    }
                    _ => action.apply(settings),
                })
        };
        match action {
            SettingAction::Theme(_)
            | SettingAction::IconPack(_)
            | SettingAction::Language(_)
            | SettingAction::Toggle("ShelfEnabled" | "ShelfSaveEnabled", _) => {} // Applied by the broadcast on every window.
            SettingAction::Toggle(key, _) => self.settings.set_bool(key, value == Some(true)),
            SettingAction::Density(_) => {
                action.apply(&mut self.settings);
            }
        }
        match action {
            SettingAction::Toggle("ShowGitIntegration", _) => {
                record(
                    &self.diag,
                    "git_toggle",
                    &[("enabled", &value.unwrap_or(true).to_string())],
                );
            }
            SettingAction::Density(value) => {
                if let Some(density) = oriel_core::view_mode::Density::ALL
                    .into_iter()
                    .find(|density| density.key() == value)
                {
                    self.with_pane(|p, ctx| p.set_density(ctx, density));
                }
            }
            _ => {}
        }
        let strings = self.win.active().model.strings;
        let message = match value {
            Some(true) => format!("{name} {}", strings.t(Key::Ui_shortcuts_setting_shortcut_1)),
            Some(false) => format!("{name} {}", strings.t(Key::Ui_shortcuts_setting_shortcut_2)),
            None => name.to_owned(),
        };
        self.with_pane(|p, ctx| {
            p.toast(ctx, message, ToastKind::Success, None);
            #[cfg(not(feature = "release"))]
            if matches!(action, SettingAction::Toggle("ShowGitIntegration", _)) {
                record_git_toast(ctx.diag, &p.w.ops.toast);
            }
        });
    }
}

/// Execute a registered command from the current window thread (e.g. the command palette).
pub fn execute_command(id: &str) -> bool {
    let Some(entry) = crate::command::entry(id) else {
        return false;
    };
    if !with_app(|a| !a.strip_blocked() && !workspaces::modal_open()).unwrap_or(false) {
        return false;
    }
    execute_entry(entry);
    true
}

pub(super) fn execute_entry(entry: &'static CommandEntry) {
    match &entry.command {
        Command::Unavailable => {
            with_app(|a| record(&a.diag, "shortcut_unavailable", &[("command", entry.id)]));
        }
        Command::NoAction => {}
        Command::Setting(action) => {
            with_app(|a| a.setting_shortcut(entry, *action));
        }
        command => execute(command.clone()),
    }
}

#[cfg(not(feature = "release"))]
pub(super) fn record_dispatch(a: &App, entry: &CommandEntry, chord: KeyChord) {
    record(
        &a.diag,
        "shortcut_dispatch",
        &[("command", entry.id), ("chord", &chord.to_string())],
    );
}

#[cfg(feature = "release")]
pub(super) fn record_dispatch(_: &App, _: &CommandEntry, _: KeyChord) {}

#[cfg(not(feature = "release"))]
pub(super) fn test_op(step: &str) -> bool {
    !step.starts_with("focus:region:")
        && matches!(
            step.split_once(':').map(|(verb, _)| verb),
            Some("key" | "focus" | "edit" | "help" | "bindings")
        )
}

#[cfg(not(feature = "release"))]
pub(super) fn run_pending_test(hwnd: HWND) {
    let Some(op) = with_app(|a| a.tabs.shortcut_test.take()).flatten() else {
        return;
    };
    match op.as_str() {
        "focus:address" => {
            edit::focus(hwnd, false);
            execute(Command::FocusPath);
        }
        "focus:filter" => {
            if !with_app(|a| a.win.active().filter_bar.open).unwrap_or(false) {
                execute(Command::ToggleFilterBar);
            }
            if with_app(|a| a.win.active().filter_bar.open).unwrap_or(false) {
                filter::sync();
                if let Some(edit_hwnd) =
                    with_app(|a| a.filter_edit.as_ref().map(|edit| edit.hwnd)).flatten()
                {
                    edit::focus(edit_hwnd, false);
                }
            }
        }
        "focus:content" => {
            execute(Command::FocusContent);
            edit::focus(hwnd, false);
        }
        "edit:state" => {
            let (target, kind) = focused_editor(hwnd);
            let text = if target == hwnd {
                String::new()
            } else {
                edit::text(target)
            };
            with_app(|a| {
                record(
                    &a.diag,
                    "shortcut_edit_state",
                    &[("focus", kind), ("text", &text)],
                )
            });
        }
        "help:state" => {
            with_app(|a| help::log_state(a));
        }
        "help:open" => {
            if with_app(|a| a.help.is_none()).unwrap_or(false) {
                help::toggle();
            }
            with_app(|a| help::log_state(a));
        }
        "bindings:state" => {
            let ids = [
                "span.edit.rename",
                "span.view.refresh",
                "span.shelf.clear",
                "span.window.help",
                "span.help.open",
                "span.view.equalizeColumns",
                "span.view.autoFitColumns",
                "span.commandPalette.open",
            ];
            let bindings = hub::bindings();
            let keys: Vec<_> = ids
                .iter()
                .map(|id| {
                    bindings
                        .keys(id)
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .collect();
            let fields: Vec<_> = ids
                .into_iter()
                .zip(keys.iter().map(String::as_str))
                .collect();
            with_app(|a| record(&a.diag, "shortcut_bindings_state", &fields));
        }
        _ => {
            if let Some(chord) = op.strip_prefix("key:").and_then(|key| key.parse().ok()) {
                let (target, _) = focused_editor(hwnd);
                dispatch_chord(target, chord, None);
            }
        }
    }
}

#[cfg(not(feature = "release"))]
fn focused_editor(hwnd: HWND) -> (HWND, &'static str) {
    // SAFETY: queries the focus of the UI thread that runs this test hook.
    let focus = unsafe { GetFocus() };
    with_app(|a| {
        [
            (a.edit.as_ref(), "address"),
            (a.filter_edit.as_ref(), "filter"),
            (a.rename_edit.as_ref(), "rename"),
        ]
        .into_iter()
        .find(|(edit, _)| edit.is_some_and(|edit| edit.hwnd == focus))
        .map_or_else(
            || {
                if a.search.edit_hwnd() == Some(focus) {
                    (focus, "search")
                } else {
                    (hwnd, "content")
                }
            },
            |(_, kind)| (focus, kind),
        )
    })
    .unwrap_or((hwnd, "content"))
}
