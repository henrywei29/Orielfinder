//! M9.9 Advanced page model/cards. No I/O, discovery or association work here.
//! No new native control ids or timers: this page uses existing drawn controls.
use super::*;
use crate::controls::{ButtonStyle, Card, CardRow, Combo};
use oriel_core::{catalogue::format_pattern, identity::Identity, paths::AppPaths};
use oriel_shell::{default_fm::SettingsState, file_dialog_reg::RegState as FileDialogRegState};

#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub(in crate::window) enum Git {
    #[default]
    Unchecked,
    Pending,
    Found(String),
    Missing,
}
impl Git {
    pub fn enabled(&self) -> bool {
        matches!(self, Self::Found(_))
    }
    pub fn state(&self) -> &'static str {
        match self {
            Self::Unchecked => "unchecked",
            Self::Pending => "pending",
            Self::Found(_) => "found",
            Self::Missing => "not_found",
        }
    }
    pub fn version(&self) -> Option<&str> {
        if let Self::Found(version) = self {
            Some(version)
        } else {
            None
        }
    }
    pub fn text(&self) -> String {
        let s = language::strings();
        match self {
            Self::Unchecked | Self::Pending => s.t(TextKey::Settings_GitChecking).into(),
            Self::Missing => s.t(TextKey::Settings_GitNotInstalled).into(),
            Self::Found(version) => oriel_core::catalogue::format_pattern(
                s.t(TextKey::Settings_GitDetected),
                &[&version],
            ),
        }
    }
}
pub(super) struct Model {
    pub paths: AppPaths,
    pub git: Git,
    pub fm: Option<SettingsState>,
    pub fm_loaded: bool,
    pub fm_busy: bool,
    pub archive_registered: Option<bool>,
    pub archive_busy: bool,
    pub archive_error: Option<TextKey>,
    pub filedlg: Option<FileDialogRegState>,
    pub filedlg_loaded: bool,
    pub filedlg_busy: bool,
    filedlg_confirming: bool,
    pub message: Option<TextKey>,
}
impl Model {
    pub fn new(paths: AppPaths) -> Self {
        Self {
            paths,
            git: Git::Unchecked,
            fm: None,
            fm_loaded: false,
            fm_busy: false,
            archive_registered: None,
            archive_busy: false,
            archive_error: None,
            filedlg: None,
            filedlg_loaded: false,
            filedlg_busy: false,
            filedlg_confirming: false,
            message: None,
        }
    }
    pub fn filedlg_enabled(&self) -> bool {
        !self.filedlg_busy
            && !self
                .filedlg
                .as_ref()
                .is_some_and(|st| st.has_foreign_conflict || st.sibling_owner.is_some())
    }
    pub(super) fn filedlg_owner(&self) -> Option<&'static str> {
        self.filedlg
            .filter(|st| !st.has_foreign_conflict)?
            .sibling_owner
    }
    /// Only confirmation of a visible, idle switch can dispatch a write.
    pub fn filedlg_switch(&mut self, id: &str) -> bool {
        if self.filedlg_busy || self.filedlg_owner().is_none() {
            return false;
        }
        let confirmed = self.filedlg_confirming && id == "advanced.fileDialog.confirm";
        self.filedlg_confirming = id == "advanced.fileDialog.switch";
        confirmed
    }
    pub fn filedlg_on(&self) -> bool {
        self.filedlg.as_ref().is_some_and(|st| st.is_enabled)
    }
    pub fn filedlg_text(&self) -> String {
        let s = language::strings();
        s.t(if self.filedlg_busy || !self.filedlg_loaded {
            TextKey::Settings_FileDialogTakeoverChecking
        } else if self
            .filedlg
            .as_ref()
            .is_some_and(|st| st.has_foreign_conflict)
        {
            TextKey::Settings_FileDialogTakeoverConflict
        } else if let Some(owner) = self.filedlg_owner() {
            return format_pattern(s.t(TextKey::Settings_FileDialogTakeoverOwner), &[&owner]);
        } else if self.filedlg_on() {
            TextKey::Settings_FileDialogTakeoverOn
        } else {
            TextKey::Settings_FileDialogTakeoverOff
        })
        .into()
    }
    pub fn fm_enabled(&self) -> bool {
        default_fm_enabled(CURRENT, self.fm_busy)
    }
    pub fn fm_text(&self) -> &'static str {
        self.fm_text_for(CURRENT)
    }
    pub(super) fn fm_text_for(&self, identity: &Identity) -> &'static str {
        let s = language::strings();
        s.t(if !identity.allows_default_associations {
            TextKey::Settings_DefaultFMDevDisabled
        } else if self.fm_busy || !self.fm_loaded {
            TextKey::Settings_DefaultFMChecking
        } else if self.fm.as_ref().is_some_and(|state| state.is_default) {
            TextKey::Settings_DefaultFMOn
        } else {
            TextKey::Settings_DefaultFMOff
        })
    }
}
pub(super) fn default_fm_enabled(identity: &Identity, busy: bool) -> bool {
    identity.allows_default_associations && !busy
}
/// Scope diagnostic paths to a system UI format. The rest of Settings retains
/// the user's selected face and M9.5 font/fallback policy.
pub(super) fn prepare_text(
    engine: &TextEngine,
    c: &Control,
    width: f32,
    level: f32,
) -> Result<ControlText> {
    let mut text = ControlText::new(engine, c, width, level)?;
    if c.id == "advanced.fileDialog.confirmPrompt" {
        text.name = engine.layout_wrapped(
            &c.name.encode_utf16().collect::<Vec<_>>(),
            (width - 32.).max(1.),
            (13. + level) * 1.2 * 3.,
            13. + level,
            3,
            false,
        )?;
    }
    Ok(text)
}
pub(super) fn isolated_thumbs_enabled() -> bool {
    false
}

pub(in crate::window) enum Update {
    Git {
        state: Git,
        ms: f64,
    },
    #[cfg(feature = "release")]
    DefaultFM {
        state: std::result::Result<SettingsState, String>,
        exported: bool,
    },
    #[cfg(feature = "release")]
    Archive {
        state: std::result::Result<bool, String>,
        launch_error: Option<String>,
    },
    FileDialog {
        state: std::result::Result<FileDialogRegState, String>,
        after_failure: Option<FileDialogRegState>,
    },
}
fn control(id: &str, title: TextKey, description: &str, kind: Kind) -> Control {
    let mut c = Control::new(id, language::strings().t(title), kind);
    c.description = description.into();
    c
}
fn button(id: &str, title: TextKey) -> Control {
    control(id, title, "", Kind::Button(ButtonStyle::Normal))
}
fn archive_controls(model: &Model, identity: &Identity) -> [Control; 2] {
    let s = language::strings();
    let registered = model.archive_registered == Some(true);
    let checking =
        model.archive_busy || (model.archive_registered.is_none() && model.archive_error.is_none());
    let status = if !identity.allows_default_associations {
        TextKey::Settings_DefaultFMDevDisabled
    } else if checking {
        TextKey::Settings_ArchiveAssocChecking
    } else if let Some(error) = model.archive_error {
        error
    } else if registered {
        TextKey::Settings_ArchiveAssocOn
    } else {
        TextKey::Settings_ArchiveAssocOff
    };
    let description = format!(
        "{}\n{}",
        s.t(status),
        s.t(TextKey::Settings_ArchiveAssocNote)
    );
    let mut toggle = control(
        "advanced.archiveAssoc",
        TextKey::Settings_ArchiveAssoc,
        &description,
        Kind::Toggle(registered),
    );
    toggle.enabled = default_fm_enabled(identity, checking);
    let mut open = button(
        "advanced.archiveAssoc.open",
        TextKey::Settings_ArchiveAssocOpen,
    );
    open.enabled = toggle.enabled && registered;
    [toggle, open]
}
pub(super) fn build(model: &Model) -> Vec<Control> {
    let s = language::strings();
    let mut terminal = control(
        "advanced.terminal",
        TextKey::Settings_DefaultTerminal,
        s.t(TextKey::Settings_NextTerminal),
        Kind::Combo(Combo::with_values(
            [
                TextKey::Settings_TerminalWT,
                TextKey::Settings_TerminalPowerShell,
                TextKey::Settings_TerminalCmd,
            ]
            .into_iter()
            .map(|key| s.t(key).into())
            .collect(),
            ["wt", "powershell", "cmd"]
                .into_iter()
                .map(Value::from)
                .collect(),
        )),
    );
    terminal.binding = Some("DefaultTerminal");
    let mut git = Control::toggle(
        "advanced.git",
        s.t(TextKey::Settings_GitIntegration),
        &model.git.text(),
        "ShowGitIntegration",
        false,
    );
    git.enabled = model.git.enabled();
    let mut thumbs = Control::toggle(
        "advanced.thumbsIsolated",
        s.t(TextKey::Settings_IsolatedThumbs),
        s.t(TextKey::Settings_IsolatedThumbsHybrid),
        "UseIsolatedThumbnails",
        true,
    );
    thumbs.enabled = isolated_thumbs_enabled();
    let mut filedlg = control(
        "advanced.fileDialog",
        TextKey::Settings_FileDialogTakeover,
        &model.filedlg_text(),
        Kind::Toggle(model.filedlg_on()),
    );
    filedlg.enabled = model.filedlg_enabled();
    let mut fm = control(
        "advanced.defaultFM",
        TextKey::Settings_DefaultFM,
        model.fm_text(),
        Kind::Toggle(model.fm.as_ref().is_some_and(|state| state.is_default)),
    );
    fm.enabled = model.fm_enabled();
    let mut repair = button(
        "advanced.defaultFM.repair",
        TextKey::Settings_DefaultFMRepair,
    );
    repair.description = s.t(TextKey::Settings_DefaultFMRepairNote).into();
    let reg = control(
        "advanced.defaultFM.reg",
        TextKey::Settings_DefaultFMRegPanel,
        s.t(TextKey::Settings_DefaultFMRegNote),
        Kind::Text,
    );
    let mut fm_controls = vec![
        fm,
        repair,
        reg,
        button(
            "advanced.defaultFM.exportSet",
            TextKey::Settings_DefaultFMExportSet,
        ),
        button(
            "advanced.defaultFM.exportRestore",
            TextKey::Settings_DefaultFMExportRestoreReg,
        ),
    ];
    for c in &mut fm_controls {
        c.enabled = model.fm_enabled();
    }
    let mut c = vec![
        terminal,
        git,
        Control::toggle(
            "advanced.hex",
            s.t(TextKey::Settings_HexPreview),
            s.t(TextKey::Settings_NextPreview),
            "ShowHexPreview",
            false,
        ),
        Control::toggle(
            "advanced.hash",
            s.t(TextKey::Settings_FileHash),
            s.t(TextKey::Settings_NextPreview),
            "ShowFileHash",
            false,
        ),
        thumbs,
        filedlg,
    ];
    if let Some(owner) = model.filedlg_owner() {
        if model.filedlg_confirming {
            let prompt = format_pattern(
                s.t(TextKey::Settings_FileDialogTakeoverConfirmPrompt),
                &[&CURRENT.display_name, &owner],
            );
            let mut info = Control::new(
                "advanced.fileDialog.confirmPrompt",
                &prompt,
                Kind::Info {
                    warning: true,
                    closable: false,
                    closed: false,
                },
            );
            info.tooltip = prompt;
            c.push(info);
            let mut confirm = control(
                "advanced.fileDialog.confirm",
                TextKey::Settings_FileDialogTakeoverConfirm,
                "",
                Kind::Button(ButtonStyle::Accent),
            );
            let mut cancel = button("advanced.fileDialog.cancel", TextKey::Cancel);
            confirm.enabled = !model.filedlg_busy;
            cancel.enabled = !model.filedlg_busy;
            c.extend([confirm, cancel]);
        } else {
            let mut switch = Control::new(
                "advanced.fileDialog.switch",
                &format_pattern(
                    s.t(TextKey::Settings_FileDialogTakeoverSwitch),
                    &[&CURRENT.display_name],
                ),
                Kind::Button(ButtonStyle::Normal),
            );
            switch.enabled = !model.filedlg_busy;
            c.push(switch);
        }
    }
    c.extend([
        control(
            "advanced.logs",
            TextKey::Settings_AdvancedLogs,
            &model.paths.logs().to_string_lossy(),
            Kind::Text,
        ),
        button("advanced.logs.open", TextKey::Settings_OpenLogs),
        button("advanced.logs.copy", TextKey::Settings_AdvancedCopyPath),
        control(
            "advanced.dumps",
            TextKey::Settings_AdvancedDumps,
            &model.paths.dumps().to_string_lossy(),
            Kind::Text,
        ),
        button("advanced.dumps.open", TextKey::Settings_OpenDumps),
        button("advanced.dumps.copy", TextKey::Settings_AdvancedCopyPath),
    ]);
    c.append(&mut fm_controls);
    c.extend(archive_controls(model, CURRENT));
    c.push(Control::toggle(
        "advanced.explorerTakeover",
        s.t(TextKey::Settings_ExplorerTakeover),
        s.t(TextKey::Settings_ExplorerTakeoverNote),
        "ExplorerTakeover",
        false,
    ));
    c.push(control(
        "advanced.data",
        TextKey::Settings_AdvancedData,
        &model.paths.data.to_string_lossy(),
        Kind::Text,
    ));
    let mut data = button("advanced.data.open", TextKey::Settings_OpenData);
    data.description = s.t(TextKey::Settings_AdvancedDataNote).into();
    c.push(data);
    if let Some(message) = model.message {
        c.push(Control::new(
            "advanced.status",
            s.t(message),
            Kind::Info {
                warning: matches!(
                    message,
                    TextKey::Settings_AdvancedActionFailed
                        | TextKey::Settings_FileDialogTakeoverFailed
                ),
                closable: false,
                closed: false,
            },
        ));
    }
    c
}
pub(super) fn cards(controls: &[Control]) -> Vec<Card> {
    let index = |id: &str| controls.iter().position(|c| c.id == id).unwrap();
    let mut filedlg = Card::new(index("advanced.fileDialog"));
    if let Some(i) = controls
        .iter()
        .position(|c| c.id == "advanced.fileDialog.switch")
    {
        filedlg = filedlg.row(CardRow::buttons(vec![i]));
    } else if let Some(i) = controls
        .iter()
        .position(|c| c.id == "advanced.fileDialog.confirmPrompt")
    {
        filedlg = filedlg
            .row(CardRow::new(vec![i]))
            .row(CardRow::buttons(vec![
                index("advanced.fileDialog.confirm"),
                index("advanced.fileDialog.cancel"),
            ]));
    }
    let mut cards = vec![filedlg];
    for target in ["logs", "dumps"] {
        cards.push(
            Card::new(index(&format!("advanced.{target}"))).row(CardRow::buttons(vec![
                index(&format!("advanced.{target}.open")),
                index(&format!("advanced.{target}.copy")),
            ])),
        );
    }
    cards.push(
        Card::new(index("advanced.defaultFM"))
            .row(CardRow::buttons(vec![index("advanced.defaultFM.repair")]).description())
            .row(CardRow::new(vec![index("advanced.defaultFM.reg")]).description())
            .row(CardRow::buttons(vec![
                index("advanced.defaultFM.exportSet"),
                index("advanced.defaultFM.exportRestore"),
            ])),
    );
    cards.push(
        Card::new(index("advanced.archiveAssoc"))
            .row(CardRow::buttons(vec![index("advanced.archiveAssoc.open")])),
    );
    cards.push(
        Card::new(index("advanced.data"))
            .row(CardRow::buttons(vec![index("advanced.data.open")]).description()),
    );
    cards
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bug046_takeover_is_opt_in_and_independent_of_associations() {
        let model = Model::new(AppPaths::from_local_app_data(r"D:\fixture"));
        let controls = build(&model);
        let toggle = controls
            .iter()
            .find(|c| c.binding == Some("ExplorerTakeover"))
            .expect("missing background handler for opens that bypass default associations");
        assert!(toggle.enabled && !toggle.description.is_empty());
        assert!(matches!(toggle.kind, Kind::Toggle(false)));
        assert_eq!(
            oriel_core::settings::Settings::default().get_bool("ExplorerTakeover"),
            Some(false)
        );
    }
    #[test]
    fn git_states_drive_enabled_state_and_localized_text() {
        for (git, enabled) in [
            (Git::Unchecked, false),
            (Git::Pending, false),
            (Git::Missing, false),
            (Git::Found("2.51.0.windows.1".into()), true),
        ] {
            let mut model = Model::new(AppPaths::from_local_app_data(r"D:\fixture"));
            model.git = git;
            let controls = build(&model);
            let c = controls.iter().find(|c| c.id == "advanced.git").unwrap();
            assert_eq!(c.enabled, enabled);
            assert!(!c.description.is_empty());
            if enabled {
                assert!(c.description.contains("2.51.0.windows.1"));
            }
            if model.git == Git::Missing {
                assert_eq!(
                    c.description,
                    language::strings().t(TextKey::Settings_GitNotInstalled)
                );
            }
        }
    }
    #[test]
    fn bug068_archive_assoc_card_follows_default_fm_and_explains_dev() {
        let model = Model::new(AppPaths::from_local_app_data(r"D:\fixture"));
        let controls = build(&model);
        let layout = cards(&controls);
        let fm = layout
            .iter()
            .position(|card| controls[card.header].id == "advanced.defaultFM")
            .unwrap();
        let card = &layout[fm + 1];
        let toggle = &controls[card.header];
        assert_eq!(toggle.id, "advanced.archiveAssoc");
        let open = &controls[card.rows[0].controls[0]];
        assert_eq!(open.id, "advanced.archiveAssoc.open");
        if !CURRENT.allows_default_associations {
            assert!(!toggle.enabled && !open.enabled);
            assert!(toggle
                .description
                .contains(language::strings().t(TextKey::Settings_DefaultFMDevDisabled)));
        }
    }
    #[test]
    fn archive_assoc_release_checking_registered_launch_failure_and_retry() {
        use oriel_core::identity::RELEASE;
        let mut model = Model::new(AppPaths::from_local_app_data(r"D:\fixture"));
        let s = language::strings();
        let [toggle, open] = archive_controls(&model, &RELEASE);
        assert!(!toggle.enabled && !open.enabled);
        assert!(toggle
            .description
            .contains(s.t(TextKey::Settings_ArchiveAssocChecking)));
        model.archive_registered = Some(false);
        let [toggle, open] = archive_controls(&model, &RELEASE);
        assert!(toggle.enabled && !open.enabled);
        assert!(toggle
            .description
            .contains(s.t(TextKey::Settings_ArchiveAssocOff)));
        model.archive_registered = Some(true);
        let [toggle, open] = archive_controls(&model, &RELEASE);
        assert!(toggle.enabled && open.enabled && matches!(toggle.kind, Kind::Toggle(true)));
        assert_eq!(toggle.name, s.t(TextKey::Settings_ArchiveAssoc));
        assert!(toggle
            .tooltip_text()
            .contains(s.t(TextKey::Settings_ArchiveAssocNote)));
        assert!(toggle
            .tooltip_text()
            .contains(s.t(TextKey::Settings_ArchiveAssocOn)));
        model.archive_busy = true;
        let [toggle, open] = archive_controls(&model, &RELEASE);
        assert!(!toggle.enabled && !open.enabled);
        model.archive_busy = false;
        model.archive_error = Some(TextKey::Settings_ArchiveAssocOpenFailed);
        let [toggle, open] = archive_controls(&model, &RELEASE);
        assert!(matches!(toggle.kind, Kind::Toggle(true)) && open.enabled);
        assert!(toggle
            .description
            .contains(s.t(TextKey::Settings_ArchiveAssocOpenFailed)));
        model.archive_registered = None;
        model.archive_error = Some(TextKey::Settings_AdvancedActionFailed);
        let [toggle, open] = archive_controls(&model, &RELEASE);
        assert!(toggle.enabled && !open.enabled);
        assert!(toggle
            .description
            .contains(s.t(TextKey::Settings_AdvancedActionFailed)));
    }
    #[test]
    fn dev_default_fm_has_a_reason_and_no_enabled_action() {
        assert!(!default_fm_enabled(&oriel_core::identity::DEV, false));
        assert!(default_fm_enabled(&oriel_core::identity::RELEASE, false));
        assert!(!default_fm_enabled(&oriel_core::identity::RELEASE, true));
        let model = Model::new(AppPaths::from_local_app_data(r"D:\fixture"));
        let controls = build(&model);
        if !CURRENT.allows_default_associations {
            assert!(controls
                .iter()
                .filter(|c| c.id.starts_with("advanced.defaultFM"))
                .all(|c| !c.enabled));
            assert_eq!(
                model.fm_text(),
                language::strings().t(TextKey::Settings_DefaultFMDevDisabled)
            );
        }
    }
    #[test]
    fn hybrid_thumbnails_are_disabled_and_every_binding_uses_the_existing_schema() {
        let model = Model::new(AppPaths::from_local_app_data(r"D:\fixture"));
        let controls = build(&model);
        let thumbs = controls
            .iter()
            .find(|c| c.id == "advanced.thumbsIsolated")
            .unwrap();
        assert!(!thumbs.enabled);
        assert_eq!(
            thumbs.description,
            language::strings().t(TextKey::Settings_IsolatedThumbsHybrid)
        );
        for c in &controls {
            if let Some(key) = c.binding {
                assert!(oriel_core::settings::schema::find(key).is_some(), "{key}");
            }
        }
        let layout = cards(&controls);
        assert_eq!(layout.len(), 6);
        assert!(layout
            .iter()
            .any(|card| controls[card.header].id == "advanced.fileDialog"));
        assert!(controls
            .iter()
            .filter(|c| matches!(c.kind, Kind::Button(_)))
            .all(|c| c.id.starts_with("advanced.")));
    }

    #[test]
    fn sibling_switch_requires_inline_confirmation_and_respects_busy_and_conflict() {
        use oriel_core::identity::{DEV, RELEASE};
        let sibling = if CURRENT.exe_name == DEV.exe_name {
            RELEASE
        } else {
            DEV
        };
        let mut model = Model::new(AppPaths::from_local_app_data(r"D:\fixture"));
        model.filedlg_loaded = true;
        model.filedlg = Some(FileDialogRegState {
            sibling_owner: Some(sibling.display_name),
            ..Default::default()
        });
        let initial = build(&model);
        let card = cards(&initial)
            .into_iter()
            .find(|c| initial[c.header].id == "advanced.fileDialog")
            .unwrap();
        let toggle = &initial[card.header];
        assert!(!toggle.enabled && toggle.description.contains(sibling.display_name));
        let switch = &initial[card.rows[0].controls[0]];
        assert_eq!(switch.id, "advanced.fileDialog.switch");
        assert!(switch.enabled && switch.name.contains(CURRENT.display_name));
        assert!(!model.filedlg_switch("advanced.fileDialog.confirm"));
        assert!(!model.filedlg_switch(&switch.id));
        let confirming = build(&model);
        let card = cards(&confirming)
            .into_iter()
            .find(|c| confirming[c.header].id == toggle.id)
            .unwrap();
        let prompt = &confirming[card.rows[0].controls[0]];
        assert!(matches!(prompt.kind, Kind::Info { warning: true, .. }));
        assert!(
            prompt.name.contains(CURRENT.display_name)
                && prompt.name.contains(sibling.display_name)
        );
        let buttons: Vec<_> = card.rows[1]
            .controls
            .iter()
            .map(|&i| confirming[i].id.as_str())
            .collect();
        assert_eq!(
            buttons,
            ["advanced.fileDialog.confirm", "advanced.fileDialog.cancel"]
        );
        assert!(!model.filedlg_switch(buttons[1]));
        assert!(build(&model).iter().any(|c| c.id == switch.id));
        assert!(!model.filedlg_switch(&switch.id));
        model.filedlg_busy = true;
        let busy = build(&model);
        for id in &buttons {
            assert!(!busy.iter().find(|c| c.id == *id).unwrap().enabled);
        }
        assert!(!model.filedlg_switch(buttons[0]));
        model.filedlg_busy = false;
        assert!(model.filedlg_switch(buttons[0]));
        assert!(!model.filedlg_switch(buttons[0]));
        assert!(!model.filedlg_switch(&switch.id));
        model.filedlg.as_mut().unwrap().has_foreign_conflict = true;
        let conflict = build(&model);
        assert!(!conflict
            .iter()
            .any(|c| c.id.starts_with("advanced.fileDialog.")));
        assert!(!model.filedlg_switch(buttons[0]));
        assert_eq!(
            conflict
                .iter()
                .find(|c| c.id == toggle.id)
                .unwrap()
                .description,
            language::strings().t(TextKey::Settings_FileDialogTakeoverConflict)
        );
    }

    #[test]
    fn file_dialog_toggle_is_available_in_both_identities_and_disables_on_conflict() {
        let mut model = Model::new(AppPaths::from_local_app_data(r"D:\fixture"));
        let initial = build(&model);
        let c0 = initial
            .iter()
            .find(|c| c.id == "advanced.fileDialog")
            .unwrap();
        assert!(c0.enabled);
        assert_eq!(
            c0.description,
            language::strings().t(TextKey::Settings_FileDialogTakeoverChecking)
        );

        model.filedlg_loaded = true;
        model.filedlg = Some(FileDialogRegState {
            is_enabled: true,
            has_foreign_conflict: false,
            sibling_owner: None,
        });
        let on = build(&model);
        let c1 = on.iter().find(|c| c.id == "advanced.fileDialog").unwrap();
        assert!(c1.enabled);
        assert!(matches!(c1.kind, Kind::Toggle(true)));
        assert_eq!(
            c1.description,
            language::strings().t(TextKey::Settings_FileDialogTakeoverOn)
        );

        model.filedlg = Some(FileDialogRegState {
            is_enabled: false,
            has_foreign_conflict: true,
            sibling_owner: None,
        });
        let conflict = build(&model);
        let c2 = conflict
            .iter()
            .find(|c| c.id == "advanced.fileDialog")
            .unwrap();
        assert!(!c2.enabled);
        assert_eq!(
            c2.description,
            language::strings().t(TextKey::Settings_FileDialogTakeoverConflict)
        );
    }
}
