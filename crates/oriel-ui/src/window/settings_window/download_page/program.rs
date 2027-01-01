use super::*;
use oriel_downloader::{Aria2, Custom, Failure, InstalledDownloader, KnownDownloader, Selection};
use oriel_fs::remote::Secret;
use std::{io, thread};

mod custom;
pub(in crate::window) use custom::{active, open, receive, ARGUMENTS};

pub(super) const PICKER: &str = "dl.program";
pub(in crate::window::settings_window) const PORT: &str = "dl.programPort";
pub(in crate::window::settings_window) const SECRET: &str = "dl.programSecret";
const MASK: &str = "••••••";
const CURRENT: u64 = 1;
const ADD: u64 = 2;
const INSTALLED: u64 = 3;

#[derive(Default)]
pub(super) struct Model {
    started: bool,
    loaded: bool,
    installed: Option<Vec<InstalledDownloader>>,
    selection: Selection,
    draft: Option<KnownDownloader>,
    port: String,
    missing_custom: bool,
    saving: bool,
    generation: u64,
    status: Option<Key>,
}

pub(in crate::window) enum Reply {
    Loaded(Selection, bool),
    Discovered(Vec<InstalledDownloader>),
    Saved(io::Result<Selection>),
    Probed(u64, std::result::Result<(), Failure>),
    Custom(Custom),
}

fn installed_kind(selection: &Selection) -> Option<KnownDownloader> {
    match selection {
        Selection::Idm(idm) if idm.is_mister_dm() => Some(KnownDownloader::MisterDm),
        Selection::Idm(_) => Some(KnownDownloader::Idm),
        Selection::Aria2(rpc) if rpc.is_mister_dm() => Some(KnownDownloader::MisterDm),
        Selection::Aria2(_) => Some(KnownDownloader::Aria2),
        _ => None,
    }
}

impl Model {
    fn rpc_kind(&self) -> Option<KnownDownloader> {
        self.draft
            .or_else(|| installed_kind(&self.selection))
            .filter(|kind| matches!(kind, KnownDownloader::Aria2 | KnownDownloader::MisterDm))
    }

    fn endpoint(&self) -> Option<&Aria2> {
        match &self.selection {
            Selection::Aria2(rpc) if self.draft.is_none() => Some(rpc),
            _ => None,
        }
    }

    pub(super) fn built_in(&self) -> bool {
        self.draft.is_none() && matches!(self.selection, Selection::BuiltIn)
    }

    fn missing(&self) -> bool {
        (self.draft.is_none() && self.missing_custom)
            || self.installed.as_ref().is_some_and(|installed| {
                let Some(kind) = self.draft.or_else(|| installed_kind(&self.selection)) else {
                    return false;
                };
                !installed.iter().any(|entry| {
                    entry.kind == kind
                        && match &self.selection {
                            Selection::Idm(idm) if self.draft.is_none() => idm
                                .program()
                                .as_os_str()
                                .eq_ignore_ascii_case(entry.path.as_os_str()),
                            _ => true,
                        }
                })
            })
    }

    fn change_port(&mut self, text: String) -> bool {
        if self.port == text {
            return false;
        }
        self.port = text;
        self.generation = self.generation.wrapping_add(1);
        self.status = None;
        true
    }

    fn accept_probe(&mut self, generation: u64, result: std::result::Result<(), Failure>) -> bool {
        if generation != self.generation {
            return false;
        }
        self.status = Some(match result {
            Ok(()) => Key::Browser_Connected,
            Err(Failure::ExternalAuthentication) => Key::Downloader_WrongSecret,
            Err(Failure::ExternalUnavailable) => Key::Downloader_NotRunning,
            Err(_) => Key::Downloader_Response,
        });
        true
    }

    pub(super) fn append(&self, controls: &mut Vec<Control>) {
        let s = language::strings();
        let mut names = vec!["OrielFolder".into()];
        let mut values = vec![Value::from(0)];
        let kind = self.draft.or_else(|| installed_kind(&self.selection));
        if !self.built_in() {
            let name = match self.draft {
                Some(kind) => kind.display_name(),
                None => self.selection.label(),
            };
            names.push(name.into());
            values.push(Value::from(CURRENT));
        }
        for (index, entry) in self.installed.iter().flatten().enumerate() {
            if kind == Some(entry.kind) && !self.missing() {
                continue;
            }
            names.push(entry.kind.display_name().into());
            values.push(Value::from(INSTALLED + index as u64));
        }
        names.push(s.t(Key::Downloader_AddProgram).into());
        values.push(Value::from(ADD));
        let mut combo = Combo::with_values(names, values);
        combo.selected = usize::from(!self.built_in());
        let mut picker = Control::new(PICKER, s.t(Key::Downloader_Program), Kind::Combo(combo));
        picker.enabled = self.loaded && !self.saving;
        if self.missing() || self.status == Some(Key::Downloader_ProgramMissing) {
            picker.description = s.t(Key::Downloader_ProgramMissing).into();
        } else if let Some(key @ Key::Downloads_Storage) = self.status {
            picker.description = s.t(key).into();
        }
        controls.push(picker);
        let Some(rpc_kind) = self.rpc_kind() else {
            return;
        };
        let port_invalid = self.port.parse::<u16>().ok().filter(|&n| n > 0).is_none();
        let mut port = TextBox::new(&self.port);
        port.invalid = port_invalid;
        let mut edit = Control::new(PORT, s.t(Key::Port), Kind::TextBox(port));
        if port_invalid {
            edit.description = s.t(Key::Connection_PortRange).into();
        }
        edit.enabled = !self.saving;
        controls.push(edit);
        let endpoint = self.endpoint().is_some();
        let secret = TextBox::new(if endpoint { MASK } else { "" });
        let mut edit = Control::new(SECRET, s.t(Key::Downloader_Secret), Kind::TextBox(secret));
        edit.enabled = !self.saving && !port_invalid;
        edit.description = self.secret_note(rpc_kind).unwrap_or_default();
        controls.push(edit);
    }

    /// The connection result, or what an empty key means. The picker reports the other problems.
    fn secret_note(&self, kind: KnownDownloader) -> Option<String> {
        let s = language::strings();
        let needs_key = self.endpoint().is_none();
        match self.status {
            Some(Key::Downloads_Storage | Key::Downloader_ProgramMissing) => None,
            Some(Key::Downloader_NotRunning) => {
                Some(s.fmt(Key::Downloader_NotRunning, &[&kind.display_name()]))
            }
            Some(key) => Some(s.t(key).into()),
            None if needs_key && kind == KnownDownloader::MisterDm => {
                Some(s.t(Key::Downloader_NoProgress).into())
            }
            None if needs_key => Some(s.t(Key::Downloader_SecretRequired).into()),
            None => None,
        }
    }

    fn loaded(&mut self, selection: Selection) {
        self.port = match &selection {
            Selection::Aria2(rpc) => rpc.port(),
            _ => Aria2::DEFAULT_PORT,
        }
        .to_string();
        self.selection = selection;
        self.draft = None;
        self.generation = self.generation.wrapping_add(1);
        self.status = None;
        self.loaded = true;
    }

    #[cfg(test)]
    pub(super) fn sample(kind: Option<KnownDownloader>, missing: bool) -> Self {
        let mut model = Self::default();
        model.loaded(Selection::BuiltIn);
        model.draft = kind;
        if missing {
            model.installed = Some(Vec::new());
        }
        model
    }

    #[cfg(test)]
    pub(super) fn review_sample(state: &str) -> Self {
        let mut model = Self::default();
        let entry = InstalledDownloader {
            kind: KnownDownloader::MisterDm,
            name: "Mister DM".into(),
            version: None,
            path: r"D:\Apps\Manager.exe".into(),
            integration: oriel_downloader::Integration::MisterDm,
        };
        let command = entry.default_command_selection().unwrap();
        model.loaded(match state {
            "built-in" => Selection::BuiltIn,
            "connected" | "wrong-secret" => Selection::Aria2(
                Aria2::for_mister_dm(false, Aria2::DEFAULT_PORT, "sample").unwrap(),
            ),
            _ => command,
        });
        model.installed = Some(if state == "missing" {
            Vec::new()
        } else {
            vec![entry]
        });
        model.status = match state {
            "connected" => Some(Key::Browser_Connected),
            "wrong-secret" => Some(Key::Downloader_WrongSecret),
            _ => None,
        };
        model
    }
}

fn post(no: registry::WindowNo, reply: Reply) {
    hub::settings_message(Message::Download(no, Update::Program(reply)));
}

impl State {
    pub(in crate::window::settings_window) fn visit_download_programs(&mut self) {
        if self.downloads.program.started {
            return;
        }
        let Some(shared) = hub::shared() else { return };
        self.downloads.program.started = true;
        let no = self.no;
        if thread::Builder::new()
            .name("download-program-read".into())
            .spawn(move || {
                let selection = Selection::load(&shared.paths);
                let missing =
                    matches!(&selection, Selection::Custom(custom) if !custom.program().is_file());
                post(no, Reply::Loaded(selection, missing));
            })
            .is_err()
        {
            self.downloads.program.loaded(Selection::BuiltIn);
            self.downloads.program.status = Some(Key::Downloads_Storage);
            self.rebuild_downloads(None);
        }
        let _ = oriel_downloader::discover_in_background(move |found| {
            post(no, Reply::Discovered(found))
        });
    }

    fn probe_program(&mut self) {
        let model = &mut self.downloads.program;
        let Some(endpoint) = model.endpoint().cloned() else {
            return;
        };
        let no = self.no;
        let generation = model.generation;
        if thread::Builder::new()
            .name("download-program-connect".into())
            .spawn(move || {
                post(no, Reply::Probed(generation, endpoint.version().map(drop)));
            })
            .is_err()
        {
            model.status = Some(Key::Downloader_NotRunning);
        }
    }

    pub(super) fn program_reply(&mut self, reply: Reply) {
        let model = &mut self.downloads.program;
        match reply {
            Reply::Discovered(found) => model.installed = Some(found),
            Reply::Loaded(selection, missing) => {
                model.loaded(selection);
                model.missing_custom = missing;
                self.probe_program();
            }
            Reply::Saved(result) => {
                model.saving = false;
                match result {
                    Ok(selection) => {
                        model.loaded(selection);
                        model.missing_custom = false;
                        self.probe_program();
                    }
                    Err(error) => {
                        model.status = Some(match error.kind() {
                            io::ErrorKind::InvalidInput => Key::Downloader_SecretRequired,
                            io::ErrorKind::NotFound => Key::Downloader_ProgramMissing,
                            _ => Key::Downloads_Storage,
                        })
                    }
                }
            }
            Reply::Probed(generation, result) => {
                if !model.accept_probe(generation, result) {
                    return;
                }
            }
            Reply::Custom(custom) => {
                self.save_program(move || {
                    if !custom.program().is_file() {
                        return Err(io::ErrorKind::NotFound.into());
                    }
                    Ok(Selection::Custom(custom))
                });
                return;
            }
        }
        self.refresh_program(None);
    }

    fn refresh_program(&mut self, focus: Option<&str>) {
        if let Some(page) = &self.pages[Page::Downloads as usize] {
            self.downloads.preserve(&page.controls);
        }
        self.rebuild_downloads(focus);
        self.edit_sync = true;
    }

    fn save_program(&mut self, build: impl FnOnce() -> io::Result<Selection> + Send + 'static) {
        let model = &mut self.downloads.program;
        if model.saving {
            return;
        }
        model.generation = model.generation.wrapping_add(1);
        model.status = None;
        let no = self.no;
        model.saving =
            downloads::select_program(build, move |result| post(no, Reply::Saved(result)));
        if !model.saving {
            model.status = Some(Key::Downloads_Storage);
        }
        self.refresh_program(None);
    }

    pub(super) fn pick_program(&mut self, value: &Value) {
        let model = &mut self.downloads.program;
        if model.saving {
            return;
        }
        match value.as_u64() {
            Some(0) => self.save_program(|| Ok(Selection::BuiltIn)),
            Some(CURRENT) => {}
            Some(ADD) => {
                hub::settings_message(Message::DownloadProgramOpen(None));
                self.refresh_program(Some(PICKER));
            }
            Some(value) if value >= INSTALLED => {
                let Some(entry) = model
                    .installed
                    .iter()
                    .flatten()
                    .nth((value - INSTALLED) as usize)
                else {
                    return;
                };
                if let Some(selection) = entry.default_command_selection() {
                    self.save_program(move || Ok(selection));
                } else if entry.kind == KnownDownloader::Aria2 {
                    model.generation = model.generation.wrapping_add(1);
                    model.draft = Some(entry.kind);
                    model.port = Aria2::DEFAULT_PORT.to_string();
                    model.status = None;
                    self.refresh_program(Some(PORT));
                } else {
                    hub::settings_message(Message::DownloadProgramOpen(Some(entry.path.clone())));
                    self.refresh_program(Some(PICKER));
                }
            }
            _ => {}
        }
    }

    pub(in crate::window::settings_window) fn edit_program(&mut self, id: &str, text: String) {
        let model = &mut self.downloads.program;
        if model.saving {
            return;
        }
        if model.rpc_kind().is_none() {
            return;
        }
        if id == PORT {
            if !model.change_port(text) {
                return;
            }
            if let (Ok(port @ 1..), Some(endpoint)) =
                (model.port.parse::<u16>(), model.endpoint().cloned())
            {
                return self.save_program(move || Ok(Selection::Aria2(endpoint.with_port(port))));
            }
            self.refresh_program(None);
            return;
        }
        self.edit_program_secret(Secret::new(text));
    }

    pub(super) fn edit_program_secret(&mut self, secret: Secret) {
        let model = &mut self.downloads.program;
        if model.saving {
            return;
        }
        let Some(kind) = model.rpc_kind() else { return };
        let (Ok(port @ 1..), Ok(text)) = (model.port.parse::<u16>(), secret.text()) else {
            return;
        };
        if text == MASK && model.endpoint().is_some() {
            return;
        }
        if text.is_empty() {
            if model.endpoint().is_none() {
                return;
            }
            if kind == KnownDownloader::MisterDm {
                if let Some(selection) = model
                    .installed
                    .iter()
                    .flatten()
                    .find(|item| item.kind == kind)
                    .and_then(InstalledDownloader::default_command_selection)
                {
                    return self.save_program(move || Ok(selection));
                }
                model.status = Some(Key::Downloader_ProgramMissing);
            } else {
                model.status = Some(Key::Downloader_SecretRequired);
            }
            self.refresh_program(None);
            return;
        }
        self.save_program(move || {
            let text = secret.text().map_err(|_| io::ErrorKind::InvalidInput)?;
            let endpoint = if kind == KnownDownloader::MisterDm {
                Aria2::for_mister_dm(false, port, text)
            } else {
                Aria2::new(false, port, text)
            }?;
            Ok(Selection::Aria2(endpoint))
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn external_probe_does_not_update_an_edited_port() {
        let mut model = Model::sample(Some(KnownDownloader::Aria2), false);
        let old_generation = model.generation;
        assert!(model.accept_probe(old_generation, Ok(())));
        assert_eq!(model.status, Some(Key::Browser_Connected));
        assert!(model.change_port("0".into()));
        assert!(!model.accept_probe(old_generation, Ok(())));
        assert_eq!(model.status, None);
        let mut controls = Vec::new();
        model.append(&mut controls);
        assert!(matches!(&controls[1].kind, Kind::TextBox(edit) if edit.invalid));
        assert!(!controls[2].enabled);
        assert_eq!(
            controls[2].description,
            language::strings().t(Key::Downloader_SecretRequired)
        );
    }
}
