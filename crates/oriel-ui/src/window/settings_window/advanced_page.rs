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
pub(super) fn dialog_isolated() -> bool {
    #[cfg(feature = "release")]
    {
        false
    }
    #[cfg(not(feature = "release"))]
    {
        std::env::var_os("ORIEL_INSTANCE_SCOPE").is_some()
    }
}

pub(super) struct Model {
    pub paths: AppPaths,
    pub git: Git,
    pub fm: Option<SettingsState>,
    pub fm_loaded: bool,
    pub fm_busy: bool,
    pub fm_error: bool,
    pub archive_registered: Option<bool>,
    pub archive_busy: bool,
    pub archive_error: Option<TextKey>,
    pub filedlg: Option<FileDialogRegState>,
    pub filedlg_loaded: bool,
    pub filedlg_error: bool,
    pub(super) filedlg_isolated: bool,
    pub filedlg_busy: bool,
    filedlg_confirming: bool,
    pub message: Option<TextKey>,
    pub helper_on: bool,
    helper_busy: bool,
    helper_query: bool,
    helper_revision: u64,
    pub helper_error: Option<TextKey>,
    pub stalls: Vec<stall_watch::Stall>,
    pub stalls_expanded: bool,
}
impl Model {
    pub fn new(paths: AppPaths) -> Self {
        let filedlg_isolated = dialog_isolated();
        Self {
            paths,
            git: Git::Unchecked,
            fm: None,
            fm_loaded: false,
            fm_busy: false,
            fm_error: false,
            archive_registered: None,
            archive_busy: false,
            archive_error: None,
            filedlg: None,
            filedlg_loaded: filedlg_isolated,
            filedlg_isolated,
            filedlg_error: false,
            filedlg_busy: false,
            filedlg_confirming: false,
            message: None,
            helper_on: false,
            helper_busy: false,
            helper_query: false,
            helper_revision: 0,
            helper_error: None,
            stalls: Vec::new(),
            stalls_expanded: false,
        }
    }
    pub fn begin_helper(&mut self, requested: bool) -> Option<u64> {
        if self.helper_busy || (self.helper_query && !requested) {
            return None;
        }
        // A click supersedes a pending activation query, even if its reply arrives last.
        self.helper_revision = self.helper_revision.wrapping_add(1);
        self.helper_busy = requested;
        self.helper_query = !requested;
        if requested {
            self.helper_error = None;
        }
        Some(self.helper_revision)
    }

    pub fn finish_helper(&mut self, revision: u64, active: bool) -> bool {
        if revision != self.helper_revision {
            return false;
        }
        self.helper_busy = false;
        self.helper_query = false;
        self.helper_on = active;
        true
    }

    pub fn filedlg_enabled(&self) -> bool {
        !self.filedlg_isolated
            && !self.filedlg_busy
            && !self
                .filedlg
                .as_ref()
                .is_some_and(|st| st.has_foreign_conflict || st.sibling_owner.is_some())
    }
    pub(super) fn filedlg_owner(&self) -> Option<&'static str> {
        self.filedlg
            .filter(|st| !self.filedlg_isolated && !st.has_foreign_conflict)?
            .sibling_owner
    }
    /// Only confirmation of a visible, idle switch can dispatch a write.
    pub fn filedlg_switch(&mut self, id: &str) -> bool {
        if self.checking(CURRENT) || self.filedlg_owner().is_none() {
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
    pub(super) fn association_queries(&self, identity: &Identity) -> (bool, bool, bool) {
        let release = identity.allows_default_associations;
        let fm = release && !self.fm_busy && (!self.fm_loaded || self.fm_error);
        // A failed launch of Default apps leaves a valid registration result.
        let archive = release
            && !self.archive_busy
            && (self.archive_registered.is_none()
                || self.archive_error == Some(TextKey::Settings_AdvancedActionFailed));
        let dialog = !self.filedlg_isolated
            && !self.filedlg_busy
            && (!self.filedlg_loaded || self.filedlg_error);
        (fm, archive, dialog)
    }
    fn checking_archive(&self) -> bool {
        self.archive_busy || (self.archive_registered.is_none() && self.archive_error.is_none())
    }
    fn checking(&self, identity: &Identity) -> bool {
        (!self.filedlg_isolated && (self.filedlg_busy || !self.filedlg_loaded))
            || (identity.allows_default_associations
                && (self.fm_busy || !self.fm_loaded || self.checking_archive()))
    }
    pub fn fm_enabled(&self) -> bool {
        CURRENT.allows_default_associations && !self.checking(CURRENT)
    }
    #[cfg(not(feature = "release"))]
    pub fn fm_text(&self) -> &'static str {
        self.fm_text_for(CURRENT)
    }
    fn fm_text_for(&self, identity: &Identity) -> &'static str {
        language::strings().t(if !identity.allows_default_associations {
            TextKey::Settings_DefaultFMDevDisabled
        } else if self.fm_busy || !self.fm_loaded {
            TextKey::Settings_DefaultFMChecking
        } else if self.fm.as_ref().is_some_and(|state| state.is_default) {
            TextKey::Settings_DefaultFMOn
        } else {
            TextKey::Settings_DefaultFMOff
        })
    }
    fn takeover_on(&self, identity: &Identity, setting: bool) -> bool {
        setting
            || (!self.filedlg_isolated && self.filedlg.is_some_and(|st| st.any_owned))
            || (identity.allows_default_associations
                && (self.fm.as_ref().is_some_and(|fm| fm.any_owned)
                    || self.archive_registered == Some(true)))
    }
    pub(super) fn decorate_takeover(
        &self,
        rows: &mut [Control],
        identity: &Identity,
        setting: bool,
    ) {
        let s = language::strings();
        let release = identity.allows_default_associations;
        let on = self.takeover_on(identity, setting);
        let registered = self.archive_registered == Some(true);
        let blocked = !self.filedlg_isolated
            && self
                .filedlg
                .is_some_and(|st| st.has_foreign_conflict || st.sibling_owner.is_some());
        let full = setting
            && (self.filedlg_isolated || self.filedlg_on() || blocked)
            && (!release || (self.fm.as_ref().is_some_and(|fm| fm.is_default) && registered));
        let checking = self.checking(identity);
        for c in rows {
            if c.id.starts_with("advanced.explorerTakeover.") {
                c.enabled = !checking
                    && match c.id.as_str() {
                        "advanced.explorerTakeover.openDefaults" => release && registered,
                        "advanced.explorerTakeover.repair" => {
                            release || (on && !self.filedlg_isolated)
                        }
                        _ => release,
                    };
            }
            if c.binding != Some("ExplorerTakeover") {
                continue;
            }
            let advanced = c.id == "advanced.explorerTakeover";
            c.kind = Kind::Toggle(on);
            c.enabled = !checking;
            let mut lines = vec![s.t(if advanced {
                TextKey::Settings_ExplorerTakeoverNote
            } else {
                TextKey::Settings_RecommendedTakeover
            })];
            if !release || advanced || self.fm_busy || !self.fm_loaded || self.fm_error {
                lines.push(self.fm_text_for(identity));
            }
            if release && (advanced || self.checking_archive() || self.archive_error.is_some()) {
                lines.push(s.t(if self.checking_archive() {
                    TextKey::Settings_ArchiveAssocChecking
                } else if registered {
                    TextKey::Settings_ArchiveAssocOn
                } else {
                    TextKey::Settings_ArchiveAssocOff
                }));
            }
            let dialog;
            if !self.filedlg_isolated
                && (advanced || blocked || self.filedlg_busy || !self.filedlg_loaded)
            {
                dialog = self.filedlg_text();
                lines.push(&dialog);
            }
            if on && !full && !checking {
                lines.push(s.t(TextKey::Settings_ExplorerTakeoverPartial));
            }
            if release {
                let failed = TextKey::Settings_AdvancedActionFailed;
                if self.fm_error && self.archive_error != Some(failed) {
                    lines.push(s.t(failed));
                }
                if let Some(key) = self.archive_error {
                    lines.push(s.t(key));
                }
            }
            if !self.filedlg_isolated && self.filedlg_error {
                lines.push(s.t(TextKey::Settings_FileDialogTakeoverFailed));
            }
            c.description = lines.join("\n");
        }
    }

    /// None is Repair. Only explicit user actions reach this plan.
    pub(super) fn actions(
        &self,
        identity: &Identity,
        setting: bool,
        request: Option<bool>,
    ) -> Vec<TakeoverAction> {
        use oriel_shell::default_fm::SettingsAction::*;
        use TakeoverAction::*;
        if self.checking(identity) {
            return Vec::new();
        }
        let release = identity.allows_default_associations;
        if request.is_none() {
            if !self.takeover_on(identity, setting) {
                return if release {
                    vec![Folder(Repair)]
                } else {
                    vec![]
                };
            }
            if self.filedlg_isolated {
                return vec![];
            }
        }
        let on = request.unwrap_or(true);
        let mut actions = vec![Setting(on)];
        if release {
            actions.push(Folder(if on { Enable } else { Disable }));
            if !on {
                actions.push(Unregister);
            } else if self.archive_registered != Some(true) {
                actions.push(Register);
            }
        }
        if on && self.filedlg_enabled() && !self.filedlg_on() {
            actions.push(Dialog(true));
        } else if !on && !self.filedlg_isolated && self.filedlg.is_some_and(|st| st.any_owned) {
            actions.push(Dialog(false));
        }
        actions
    }
}
#[derive(Debug, PartialEq, Eq)]
pub(super) enum TakeoverAction {
    Setting(bool),
    Dialog(bool),
    Folder(oriel_shell::default_fm::SettingsAction),
    Register,
    Unregister,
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
    if c.id.starts_with("dl.browser.remove.") {
        let units: Vec<_> = c
            .row_label
            .as_deref()
            .unwrap_or_default()
            .encode_utf16()
            .collect();
        text.name = engine.layout_sized(
            &units,
            280.,
            36. + level,
            TextStyle::Name,
            false,
            Some(14. + level),
        )?;
    }
    let instruction = c.id.starts_with("dl.browser.open.")
        || c.id.starts_with("dl.browser.copy.")
        || c.id.starts_with("dl.browser.cleanup.");
    if c.id == "dl.preview"
        || instruction
        || c.id == "dl.browserAccess"
        || c.id.starts_with("dl.browserError.")
        || (c.id.starts_with("dl.path.") && matches!(c.kind, Kind::Button(_)))
        || c.id == "dl.inlineError"
        || c.id == "dl.error"
        || c.id == "dl.folderError"
    {
        let reserve = if c.id == "dl.preview" || instruction {
            text.value.width() + 72.
        } else {
            32.
        };
        let units: Vec<_> = c
            .row_label
            .as_deref()
            .unwrap_or(&c.name)
            .encode_utf16()
            .collect();
        let available = (width - reserve).max(1.);
        if c.id == "dl.preview" {
            let label = engine.layout_sized(
                &units,
                32767.,
                36. + level,
                TextStyle::Strong,
                false,
                Some(14. + level),
            )?;
            if label.width() <= available {
                label.set_width(available)?;
                text.name = label;
                return Ok(text);
            }
        }
        let lines = if instruction { units.len().max(1) } else { 3 };
        text.name = engine.layout_wrapped(
            &units,
            available,
            28. * lines as f32,
            14. + level,
            lines,
            false,
        )?;
        if c.id == "dl.preview" {
            text.name
                .style_span(0..units.len(), true, false, false, false, false)?;
            text.name.reflow(available, 1.)?;
        }
    }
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
    KeyHelper {
        revision: u64,
        active: bool,
        failure: Option<key_helper::control::Failure>,
        requested: bool,
    },
    Git {
        state: Git,
        ms: f64,
    },
    #[cfg(feature = "release")]
    DefaultFM {
        state: std::result::Result<SettingsState, String>,
        exported: bool,
        after_failure: Option<SettingsState>,
    },
    #[cfg(feature = "release")]
    Archive {
        state: std::result::Result<bool, String>,
        launch_error: Option<String>,
        after_failure: Option<bool>,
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
    let takeover = Control::toggle(
        "advanced.explorerTakeover",
        s.t(TextKey::Settings_ExplorerTakeover),
        "",
        "ExplorerTakeover",
        false,
    );
    let mut helper = Control::new(
        "advanced.keyHelper",
        s.t(TextKey::Settings_KeyHelper),
        Kind::Toggle(model.helper_on),
    );
    helper.enabled = !model.helper_busy && key_helper::control::available();
    let open = button(
        "advanced.explorerTakeover.openDefaults",
        TextKey::Settings_ArchiveAssocOpen,
    );
    let mut repair = button(
        "advanced.explorerTakeover.repair",
        TextKey::Settings_DefaultFMRepair,
    );
    repair.description = s.t(TextKey::Settings_DefaultFMRepairNote).into();
    let reg = control(
        "advanced.explorerTakeover.reg",
        TextKey::Settings_DefaultFMRegPanel,
        s.t(TextKey::Settings_DefaultFMRegNote),
        Kind::Text,
    );
    let takeover_controls = [
        open,
        repair,
        reg,
        button(
            "advanced.explorerTakeover.exportSet",
            TextKey::Settings_DefaultFMExportSet,
        ),
        button(
            "advanced.explorerTakeover.exportRestore",
            TextKey::Settings_DefaultFMExportRestoreReg,
        ),
    ];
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
        takeover,
        helper,
    ];
    if let Some(reason) = model.helper_error {
        c.push(Control::new(
            "advanced.keyHelper.error",
            s.t(reason),
            Kind::Info {
                warning: true,
                closable: false,
                closed: false,
            },
        ));
    }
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
            confirm.enabled = !model.checking(CURRENT);
            cancel.enabled = !model.checking(CURRENT);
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
            switch.enabled = !model.checking(CURRENT);
            c.push(switch);
        }
    }
    c.extend(takeover_controls);
    if let Some((latest, older)) = model.stalls.split_first() {
        c.push(control(
            "advanced.stalls",
            TextKey::Settings_RecentStalls,
            &stall_text(latest),
            Kind::Text,
        ));
        if !older.is_empty() {
            let label = if model.stalls_expanded {
                TextKey::Backup_HideDetails
            } else {
                TextKey::Backup_ShowDetails
            };
            c.push(button("advanced.stalls.toggle", label));
            if model.stalls_expanded {
                for (i, event) in older.iter().enumerate() {
                    c.push(Control::new(
                        &format!("advanced.stalls.row.{}.{i}", event.window),
                        &stall_text(event),
                        Kind::Text,
                    ));
                }
            }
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
                warning: matches!(message, TextKey::Settings_AdvancedActionFailed),
                closable: false,
                closed: false,
            },
        ));
    }
    c
}
fn stall_text(event: &stall_watch::Stall) -> String {
    let time = crate::pane::dialog::local_time(event.at);
    let time = time
        .rsplit_once(' ')
        .map_or(time.as_str(), |(_, clock)| clock);
    let duration = language::strings().fmt(
        TextKey::Settings_StallDuration,
        &[&event.duration.as_millis()],
    );
    format!("{time}  {duration}")
}

pub(super) fn cards(controls: &[Control]) -> Vec<Card> {
    let index = |id: &str| controls.iter().position(|c| c.id == id).unwrap();
    let mut takeover = Card::new(index("advanced.explorerTakeover"));
    if let Some(i) = controls
        .iter()
        .position(|c| c.id == "advanced.fileDialog.switch")
    {
        takeover = takeover.row(CardRow::buttons(vec![i]));
    } else if let Some(i) = controls
        .iter()
        .position(|c| c.id == "advanced.fileDialog.confirmPrompt")
    {
        takeover = takeover
            .row(CardRow::new(vec![i]))
            .row(CardRow::buttons(vec![
                index("advanced.fileDialog.confirm"),
                index("advanced.fileDialog.cancel"),
            ]));
    }
    let takeover = takeover
        .row(CardRow::buttons(vec![index(
            "advanced.explorerTakeover.openDefaults",
        )]))
        .row(CardRow::buttons(vec![index("advanced.explorerTakeover.repair")]).description())
        .row(CardRow::new(vec![index("advanced.explorerTakeover.reg")]).description())
        .row(CardRow::buttons(vec![
            index("advanced.explorerTakeover.exportSet"),
            index("advanced.explorerTakeover.exportRestore"),
        ]));
    let mut cards = vec![takeover];
    if let Some(header) = controls.iter().position(|c| c.id == "advanced.stalls") {
        let mut card = Card::new(header);
        for (i, control) in controls.iter().enumerate().skip(header + 1) {
            if control.id == "advanced.stalls.toggle" {
                card = card.row(CardRow::buttons(vec![i]));
            } else if control.id.starts_with("advanced.stalls.row.") {
                card = card.row(CardRow::new(vec![i]));
            } else {
                break;
            }
        }
        cards.push(card);
    }
    for target in ["logs", "dumps"] {
        cards.push(
            Card::new(index(&format!("advanced.{target}"))).row(CardRow::buttons(vec![
                index(&format!("advanced.{target}.open")),
                index(&format!("advanced.{target}.copy")),
            ])),
        );
    }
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
    fn key_helper_first_click_supersedes_pending_query() {
        let mut model = loaded(false, false);
        let query = model.begin_helper(false).unwrap();
        assert!(!model.helper_busy);
        assert!(model.begin_helper(false).is_none());
        let click = model.begin_helper(true).unwrap();
        assert!(model.helper_busy);
        assert!(model.begin_helper(true).is_none());
        assert!(!model.finish_helper(query, false));
        assert!(model.helper_busy);
        assert!(model.finish_helper(click, true));
        assert!(!model.finish_helper(query, false));
        assert!(model.helper_on && !model.helper_busy);
        let next = model.begin_helper(false).unwrap();
        assert!(model.finish_helper(next, false));
        assert!(!model.helper_on);
    }

    #[test]
    fn key_helper_is_off_and_never_bound_to_imported_settings() {
        let controls = build(&loaded(false, false));
        let index = controls
            .iter()
            .position(|c| c.id == "advanced.keyHelper")
            .unwrap();
        let c = &controls[index];
        assert_eq!(c.binding, None);
        assert_eq!(
            c.enabled,
            hub::is_owner() && oriel_core::identity::instance_scope().is_none()
        );
        assert!(matches!(c.kind, Kind::Toggle(false)));
        assert!(c.description.is_empty());
        assert_eq!(controls[index - 1].id, "advanced.explorerTakeover");
    }

    #[test]
    fn recent_stalls_use_existing_rows_and_hide_empty_history() {
        let mut model = loaded(false, false);
        assert!(!build(&model)
            .iter()
            .any(|c| c.id.starts_with("advanced.stalls")));
        let event = stall_watch::Stall {
            at: std::time::SystemTime::UNIX_EPOCH,
            window: 1,
            duration: Duration::from_millis(175),
        };
        model.stalls = vec![event];
        let controls = build(&model);
        let header = controls.iter().find(|c| c.id == "advanced.stalls").unwrap();
        assert!(header.description.contains("175"));
        assert!(header.description.contains(':'));
        assert!(!controls.iter().any(|c| c.id == "advanced.stalls.toggle"));
        model.stalls.push(event);
        for expanded in [false, true] {
            model.stalls_expanded = expanded;
            let controls = build(&model);
            let groups = cards(&controls);
            let card = groups
                .iter()
                .find(|g| controls[g.header].id == "advanced.stalls")
                .unwrap();
            assert_eq!(card.rows.len(), 1 + usize::from(expanded));
            assert_eq!(
                controls[card.rows[0].controls[0]].id,
                "advanced.stalls.toggle"
            );
        }
    }

    #[test]
    fn imp014_takeover_is_opt_in() {
        let model = loaded(false, false);
        let mut controls = build(&model);
        model.decorate_takeover(&mut controls, CURRENT, false);
        let toggle = controls
            .iter()
            .find(|c| c.binding == Some("ExplorerTakeover"))
            .expect("missing background handler for opens that bypass default associations");
        assert!(toggle.enabled);
        assert!(!toggle.description.is_empty());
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
    fn loaded(fm: bool, archive: bool) -> Model {
        let mut m = Model::new(AppPaths::from_local_app_data(r"D:\fixture"));
        m.fm_loaded = true;
        m.filedlg_loaded = true;
        m.filedlg_isolated = false;
        m.filedlg = Some(FileDialogRegState::default());
        m.fm = Some(SettingsState {
            any_owned: fm,
            is_default: fm,
            leftovers: false,
            reg: None,
        });
        m.archive_registered = Some(archive);
        m
    }

    #[test]
    fn imp014_takeover_both_pages_and_partial_registration() {
        use oriel_core::identity::{DEV, RELEASE};
        let s = language::strings();
        for bits in 0..16 {
            let setting = bits & 1 != 0;
            let mut m = loaded(bits & 2 != 0, bits & 4 != 0);
            m.filedlg = Some(FileDialogRegState {
                is_enabled: bits & 8 != 0,
                any_owned: bits & 8 != 0,
                ..Default::default()
            });
            for identity in [&RELEASE, &DEV] {
                let active = if identity.allows_default_associations {
                    bits
                } else {
                    bits & 9
                };
                let release = identity.allows_default_associations;
                let mut settings = Settings::default();
                settings.set_json("ExplorerTakeover", setting.into());
                for mut rows in [build(&m), recommended::build()] {
                    Binding::default().load(&mut rows, &settings);
                    m.decorate_takeover(&mut rows, identity, setting);
                    assert!(!rows.iter().any(|c| matches!(
                        c.id.as_str(),
                        "recommended.defaultFM"
                            | "advanced.defaultFM"
                            | "advanced.archiveAssoc"
                            | "advanced.fileDialog"
                            | "recommended.fileDialog"
                    )));
                    let mut toggles = rows
                        .iter()
                        .filter(|c| c.binding == Some("ExplorerTakeover"));
                    let c = toggles.next().unwrap();
                    assert!(toggles.next().is_none());
                    assert!(c.enabled);
                    assert_eq!(c.value(), Value::Bool(active != 0));
                    let has = |key| c.description.contains(s.t(key));
                    assert_eq!(
                        has(TextKey::Settings_ExplorerTakeoverPartial),
                        active != 0 && active != if release { 15 } else { 9 }
                    );
                    assert_eq!(has(TextKey::Settings_DefaultFMDevDisabled), !release);
                    let advanced = c.id.starts_with("advanced.");
                    assert_eq!(
                        has(if bits & 8 != 0 {
                            TextKey::Settings_FileDialogTakeoverOn
                        } else {
                            TextKey::Settings_FileDialogTakeoverOff
                        }),
                        advanced
                    );
                    assert_eq!(
                        has(if bits & 2 != 0 {
                            TextKey::Settings_DefaultFMOn
                        } else {
                            TextKey::Settings_DefaultFMOff
                        }),
                        advanced && release
                    );
                    assert_eq!(
                        has(if bits & 4 != 0 {
                            TextKey::Settings_ArchiveAssocOn
                        } else {
                            TextKey::Settings_ArchiveAssocOff
                        }),
                        advanced && release
                    );
                    for b in rows
                        .iter()
                        .filter(|b| b.id.starts_with("advanced.explorerTakeover."))
                    {
                        assert_eq!(
                            b.enabled,
                            if release {
                                !b.id.ends_with("openDefaults") || bits & 4 != 0
                            } else {
                                b.id.ends_with(".repair") && active != 0
                            }
                        );
                    }
                }
            }
            m.fm.as_mut().unwrap().any_owned = true;
            m.fm.as_mut().unwrap().is_default = false;
            let mut rows = build(&m);
            m.decorate_takeover(&mut rows, &RELEASE, setting);
            let c = rows
                .iter()
                .find(|c| c.binding == Some("ExplorerTakeover"))
                .unwrap();
            assert_eq!(c.value(), Value::Bool(true));
            assert!(c
                .description
                .contains(s.t(TextKey::Settings_ExplorerTakeoverPartial)));
        }
    }

    #[test]
    fn imp014_blocked_dialog_only_excuses_the_dialog() {
        use oriel_core::identity::{DEV, RELEASE};
        let partial = language::strings().t(TextKey::Settings_ExplorerTakeoverPartial);
        for (fm, archive) in [(false, true), (true, false), (true, true)] {
            let mut m = loaded(fm, archive);
            m.filedlg.as_mut().unwrap().sibling_owner = Some(DEV.display_name);
            for mut rows in [recommended::build(), build(&m)] {
                m.decorate_takeover(&mut rows, &RELEASE, true);
                let toggle = rows
                    .iter()
                    .find(|c| c.binding == Some("ExplorerTakeover"))
                    .unwrap();
                assert!(toggle.description.contains(DEV.display_name));
                assert_eq!(toggle.description.contains(partial), !fm || !archive);
            }
        }
    }

    #[test]
    fn imp014_errors_are_localized_and_not_duplicated() {
        use oriel_core::identity::RELEASE;
        let s = language::strings();
        let mut m = loaded(true, true);
        m.fm_error = true;
        m.archive_error = Some(TextKey::Settings_AdvancedActionFailed);
        m.filedlg_error = true;
        for mut rows in [recommended::build(), build(&m)] {
            m.decorate_takeover(&mut rows, &RELEASE, true);
            let note = &rows
                .iter()
                .find(|c| c.binding == Some("ExplorerTakeover"))
                .unwrap()
                .description;
            assert_eq!(
                note.lines()
                    .filter(|line| *line == s.t(TextKey::Settings_AdvancedActionFailed))
                    .count(),
                1
            );
            assert!(note.contains(s.t(TextKey::Settings_FileDialogTakeoverFailed)));
            assert!(!note.contains("registry error") && !note.contains("proxy DLL"));
        }
    }

    #[test]
    fn imp014_revisit_only_queries_unchecked_or_failed_associations() {
        use oriel_core::identity::{DEV, RELEASE};
        let mut m = loaded(false, false);
        let none = (false, false, false);
        assert_eq!(m.association_queries(&RELEASE), none);
        assert_eq!(m.association_queries(&DEV), none);
        m.fm_loaded = false;
        m.archive_registered = None;
        m.filedlg_loaded = false;
        assert_eq!(m.association_queries(&RELEASE), (true, true, true));
        assert_eq!(m.association_queries(&DEV), (false, false, true));
        m.filedlg_isolated = true;
        assert_eq!(m.association_queries(&DEV), none);

        let mut m = loaded(true, true);
        m.fm_error = true;
        assert_eq!(m.association_queries(&RELEASE), (true, false, false));
        m.fm_busy = true;
        m.archive_error = Some(TextKey::Settings_AdvancedActionFailed);
        assert_eq!(m.association_queries(&RELEASE), (false, true, false));
        m.archive_busy = true;
        m.filedlg_error = true;
        assert_eq!(m.association_queries(&RELEASE), (false, false, true));
        assert_eq!(m.association_queries(&DEV), (false, false, true));
        m.filedlg_busy = true;
        assert_eq!(m.association_queries(&RELEASE), none);

        let mut m = loaded(true, true);
        m.archive_error = Some(TextKey::Settings_ArchiveAssocOpenFailed);
        assert_eq!(m.association_queries(&RELEASE), none);
    }

    #[test]
    fn imp014_card_order_busy_errors_and_retry() {
        use oriel_core::identity::RELEASE;
        let s = language::strings();
        let check = |m: &Model, enabled, open, reason| {
            let mut rows = build(m);
            m.decorate_takeover(&mut rows, &RELEASE, false);
            let card = cards(&rows)
                .into_iter()
                .find(|c| rows[c.header].id == "advanced.explorerTakeover")
                .unwrap();
            assert_eq!(card.rows.len(), 4);
            let ids: Vec<_> = card
                .rows
                .iter()
                .flat_map(|r| &r.controls)
                .map(|&i| rows[i].id.as_str())
                .collect();
            assert_eq!(
                ids,
                [
                    "advanced.explorerTakeover.openDefaults",
                    "advanced.explorerTakeover.repair",
                    "advanced.explorerTakeover.reg",
                    "advanced.explorerTakeover.exportSet",
                    "advanced.explorerTakeover.exportRestore"
                ]
            );
            assert_eq!(rows[card.rows[0].controls[0]].enabled, open);
            assert!(card.rows[1..]
                .iter()
                .flat_map(|r| &r.controls)
                .all(|&i| rows[i].enabled == enabled));
            let mut rec = recommended::build();
            m.decorate_takeover(&mut rec, &RELEASE, false);
            for toggle in [&rows[card.header], &rec[4]] {
                assert_eq!(toggle.enabled, enabled);
                assert!(
                    toggle.description.contains(s.t(reason)),
                    "{}",
                    toggle.description
                );
            }
        };
        let mut m = loaded(true, true);
        m.fm_loaded = false;
        check(&m, false, false, TextKey::Settings_DefaultFMChecking);
        m.fm_loaded = true;
        m.archive_registered = None;
        check(&m, false, false, TextKey::Settings_ArchiveAssocChecking);
        m.archive_error = Some(TextKey::Settings_AdvancedActionFailed);
        check(&m, true, false, TextKey::Settings_AdvancedActionFailed);
        m.archive_registered = Some(true);
        m.archive_error = Some(TextKey::Settings_ArchiveAssocOpenFailed);
        check(&m, true, true, TextKey::Settings_ArchiveAssocOpenFailed);
        m.archive_error = None;
        m.fm_error = true;
        check(&m, true, true, TextKey::Settings_AdvancedActionFailed);
        m.fm_busy = true;
        check(&m, false, false, TextKey::Settings_DefaultFMChecking);
        m.fm_busy = false;
        m.archive_busy = true;
        check(&m, false, false, TextKey::Settings_ArchiveAssocChecking);
    }

    #[test]
    fn imp014_enable_disable_and_repair_actions() {
        use oriel_core::identity::{DEV, RELEASE};
        use oriel_shell::default_fm::SettingsAction::*;
        use TakeoverAction::*;
        let mut m = loaded(false, false);
        m.fm_busy = true;
        m.archive_busy = true;
        assert_eq!(
            m.actions(&DEV, false, Some(true)),
            [Setting(true), Dialog(true)]
        );
        assert_eq!(m.actions(&DEV, true, Some(false)), [Setting(false)]);
        assert_eq!(m.actions(&DEV, true, None), [Setting(true), Dialog(true)]);
        assert!(m.actions(&DEV, false, None).is_empty());
        m.fm_busy = false;
        m.archive_busy = false;
        assert_eq!(m.actions(&RELEASE, false, None), [Folder(Repair)]);
        assert_eq!(
            m.actions(&RELEASE, false, Some(true)),
            [Setting(true), Folder(Enable), Register, Dialog(true)]
        );
        assert_eq!(
            m.actions(&RELEASE, true, None),
            [Setting(true), Folder(Enable), Register, Dialog(true)]
        );
        m.fm.as_mut().unwrap().any_owned = true;
        assert_eq!(
            m.actions(&RELEASE, false, None),
            [Setting(true), Folder(Enable), Register, Dialog(true)]
        );
        m.archive_registered = Some(true);
        for request in [Some(true), None] {
            assert_eq!(
                m.actions(&RELEASE, false, request),
                [Setting(true), Folder(Enable), Dialog(true)]
            );
        }
        assert_eq!(
            m.actions(&RELEASE, false, Some(false)),
            [Setting(false), Folder(Disable), Unregister]
        );
        m.filedlg = Some(FileDialogRegState {
            any_owned: true,
            is_enabled: true,
            ..Default::default()
        });
        assert_eq!(
            m.actions(&DEV, false, Some(false)),
            [Setting(false), Dialog(false)]
        );
        assert_eq!(
            m.actions(&RELEASE, false, Some(false)),
            [Setting(false), Folder(Disable), Unregister, Dialog(false)]
        );
        assert_eq!(
            m.actions(&RELEASE, false, None),
            [Setting(true), Folder(Enable)]
        );
        m.archive_busy = true;
        assert!(m.actions(&RELEASE, true, None).is_empty());
        assert!(m.actions(&RELEASE, true, Some(false)).is_empty());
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
        assert_eq!(layout.len(), 4);
        assert!(layout
            .iter()
            .any(|card| controls[card.header].id == "advanced.explorerTakeover"));
        assert!(controls
            .iter()
            .filter(|c| matches!(c.kind, Kind::Button(_)))
            .all(|c| c.id.starts_with("advanced.")));
    }

    #[test]
    fn imp014_sibling_switch_requires_inline_confirmation_and_respects_busy_and_conflict() {
        use oriel_core::identity::{DEV, RELEASE};
        let sibling = if CURRENT.exe_name == DEV.exe_name {
            RELEASE
        } else {
            DEV
        };
        let mut model = loaded(false, false);
        model.filedlg = Some(FileDialogRegState {
            sibling_owner: Some(sibling.display_name),
            ..Default::default()
        });
        let mut initial = build(&model);
        model.decorate_takeover(&mut initial, CURRENT, false);
        let card = cards(&initial)
            .into_iter()
            .find(|c| initial[c.header].id == "advanced.explorerTakeover")
            .unwrap();
        let toggle = &initial[card.header];
        assert!(toggle.enabled && toggle.description.contains(sibling.display_name));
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
        let mut conflict = build(&model);
        model.decorate_takeover(&mut conflict, CURRENT, false);
        assert!(!conflict
            .iter()
            .any(|c| c.id.starts_with("advanced.fileDialog.")));
        assert!(!model.filedlg_switch(buttons[0]));
        assert!(conflict
            .iter()
            .find(|c| c.id == toggle.id)
            .unwrap()
            .description
            .contains(language::strings().t(TextKey::Settings_FileDialogTakeoverConflict)));
    }

    #[test]
    fn imp014_dialog_busy_failed_partial_and_conflicting_owners() {
        use oriel_core::identity::{DEV, RELEASE};
        use TakeoverAction::*;
        let s = language::strings();
        for id in [&DEV, &RELEASE] {
            let mut m = loaded(false, false);
            let check = |m: &Model, enabled, on, key, partial| {
                let mut rows = recommended::build();
                m.decorate_takeover(&mut rows, id, false);
                let c = &rows[4];
                assert_eq!(c.enabled, enabled);
                assert_eq!(c.value(), Value::Bool(on));
                assert!(c.description.contains(s.t(key)));
                assert_eq!(
                    c.description
                        .contains(s.t(TextKey::Settings_ExplorerTakeoverPartial)),
                    partial
                );
            };
            m.filedlg_loaded = false;
            check(
                &m,
                false,
                false,
                TextKey::Settings_FileDialogTakeoverChecking,
                false,
            );
            m.filedlg_loaded = true;
            m.filedlg_busy = true;
            check(
                &m,
                false,
                false,
                TextKey::Settings_FileDialogTakeoverChecking,
                false,
            );
            assert!(m.actions(id, false, Some(true)).is_empty());
            m.filedlg_busy = false;
            m.filedlg_error = true;
            m.filedlg = None;
            check(
                &m,
                true,
                false,
                TextKey::Settings_FileDialogTakeoverFailed,
                false,
            );
            m.filedlg_error = false;
            m.filedlg = Some(FileDialogRegState {
                any_owned: true,
                ..Default::default()
            });
            check(
                &m,
                true,
                true,
                TextKey::Settings_ExplorerTakeoverPartial,
                true,
            );
            assert!(m.actions(id, false, None).contains(&Dialog(true)));
            for foreign in [true, false] {
                let sibling = if id.exe_name == DEV.exe_name {
                    RELEASE.display_name
                } else {
                    DEV.display_name
                };
                m.filedlg = Some(FileDialogRegState {
                    any_owned: true,
                    has_foreign_conflict: foreign,
                    sibling_owner: (!foreign).then_some(sibling),
                    ..Default::default()
                });
                let mut rows = recommended::build();
                m.decorate_takeover(&mut rows, id, true);
                assert!(rows[4].description.contains(if foreign {
                    s.t(TextKey::Settings_FileDialogTakeoverConflict)
                } else {
                    sibling
                }));
                assert_eq!(
                    rows[4]
                        .description
                        .contains(s.t(TextKey::Settings_ExplorerTakeoverPartial)),
                    id.allows_default_associations
                );
                for request in [Some(true), None] {
                    assert!(!m.actions(id, false, request).contains(&Dialog(true)));
                }
                assert!(m.actions(id, false, Some(false)).contains(&Dialog(false)));
                m.filedlg.as_mut().unwrap().any_owned = false;
                assert!(!m.actions(id, false, Some(false)).contains(&Dialog(false)));
            }
        }
    }

    #[test]
    fn imp014_scoped_dev_never_schedules_dialog_work() {
        use oriel_core::identity::DEV;
        let mut m = loaded(false, false);
        m.filedlg_isolated = true;
        m.filedlg_loaded = false;
        m.filedlg = Some(FileDialogRegState {
            any_owned: true,
            sibling_owner: Some("other"),
            ..Default::default()
        });
        for on in [false, true] {
            assert_eq!(
                m.actions(&DEV, !on, Some(on)),
                [TakeoverAction::Setting(on)]
            );
            assert!(m.actions(&DEV, on, None).is_empty());
            let mut rows = build(&m);
            m.decorate_takeover(&mut rows, &DEV, on);
            let c = rows
                .iter()
                .find(|c| c.binding == Some("ExplorerTakeover"))
                .unwrap();
            assert!(c.enabled && c.value() == Value::Bool(on));
            assert_eq!(c.description.lines().count(), 2);
            assert!(!rows
                .iter()
                .any(|c| c.id.starts_with("advanced.fileDialog.")));
            assert!(
                !rows
                    .iter()
                    .find(|c| c.id.ends_with(".repair"))
                    .unwrap()
                    .enabled
            );
        }
    }
}
