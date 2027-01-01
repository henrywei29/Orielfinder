//! Inline edits use the settings window's ordinary single-line EDIT.
use super::*;
#[cfg(test)]
mod tests;

pub(in crate::window::settings_window) fn editable(id: &str) -> bool {
    id.starts_with("dl.name.") || id.starts_with("dl.path.")
}

fn value_id(index: usize, slot: Option<usize>) -> String {
    match slot {
        Some(slot) => format!("dl.path.{index}.{slot}"),
        None => format!("dl.name.{index}"),
    }
}

pub(super) fn folder_error(error: FolderError) -> Key {
    match error {
        FolderError::Network => Key::Downloads_Network,
        FolderError::Missing => Key::Downloads_Absent,
        _ => Key::Downloads_Folder,
    }
}

fn folder_path(text: &str) -> std::result::Result<PathBuf, FolderError> {
    let text = text.trim_matches(|c: char| c.is_whitespace() || c == '"');
    // No implicit working directory for a relative path.
    oriel_fs::resolve_path(text, std::path::Path::new("")).map_err(|_| FolderError::Inaccessible)
}

fn check_folder(text: &str) -> std::result::Result<PathBuf, FolderError> {
    oriel_downloads::resolve_folder(&folder_path(text)?)
}

pub(super) struct Draft {
    host: String,
    slot: Option<usize>,
    original: String,
    text: String,
    error: Option<Key>,
    select: bool,
    blur: bool,
    picking: bool,
}

impl Draft {
    fn new(rule: &Rule, slot: Option<usize>) -> Option<Self> {
        let original = match slot {
            Some(n) => rule.folders().get(n)?.to_str()?.to_owned(),
            None => rule.host().to_owned(),
        };
        Some(Self {
            host: rule.host().into(),
            slot,
            text: original.clone(),
            original,
            error: None,
            select: true,
            blur: false,
            picking: false,
        })
    }

    fn index(&self, rules: &Rules) -> Option<usize> {
        rules.entries().iter().position(|rule| {
            rule.host() == self.host
                && self.slot.is_none_or(|n| {
                    rule.folders()
                        .get(n)
                        .is_some_and(|p| p == std::path::Path::new(&self.original))
                })
        })
    }

    fn replace_in(&self, rules: &Rules, operation: Edit) -> Option<Rules> {
        edit(rules, self.index(rules)?, operation, self.slot.unwrap_or(0))
    }
}

impl Model {
    pub(super) fn start(&mut self, rule: &Rule, slot: Option<usize>) {
        // A click on the next value also submits the previous one. It may
        // finish independently until that exact field is edited again.
        if let Some(d) = self.inline.take().filter(|d| d.blur) {
            self.submitted.insert(self.revision, d);
        }
        self.submitted
            .retain(|_, d| d.host != rule.host() || d.slot != slot);
        self.revision += 1;
        self.inline = Draft::new(rule, slot);
        self.error = None;
    }

    fn cancel(&mut self) {
        self.inline = None;
        self.start_folder = None;
    }

    fn accepts(&self, revision: u64) -> bool {
        self.revision == revision && self.inline.is_some()
    }

    pub(super) fn pending_inline(&self) -> bool {
        self.inline.as_ref().is_some_and(|d| !d.blur)
    }

    pub(in crate::window::settings_window) fn inline_picker(&self) -> bool {
        self.inline.as_ref().is_some_and(|d| d.picking)
    }

    pub(super) fn value_control(&self, i: usize, rule: &Rule, slot: Option<usize>) -> Control {
        let id = value_id(i, slot);
        let value = match slot {
            Some(n) => rule.folders()[n].display().to_string(),
            None => rule.host().to_owned(),
        };
        let draft = self
            .inline
            .as_ref()
            .filter(|d| d.host == rule.host() && d.slot == slot);
        let kind = if let Some(d) = draft {
            let mut edit = TextBox::new(&value);
            edit.text.clone_from(&d.text);
            edit.fill_slot = true;
            edit.invalid = d.error.is_some();
            Kind::TextBox(edit)
        } else {
            Kind::Button(ButtonStyle::Normal)
        };
        let mut c = Control::new(&id, &value, kind);
        let s = language::strings();
        c.spoken_name = Some(format!("{} · {value}", s.t(Key::Settings_KeysEdit)));
        c.tooltip = draft
            .and_then(|d| d.error)
            .map_or(value, |key| s.t(key).into());
        c
    }

    pub(super) fn inline_error(&self, out: &mut Vec<Control>, rule: &Rule, slot: Option<usize>) {
        if let Some(key) = self
            .inline
            .as_ref()
            .filter(|d| d.host == rule.host() && d.slot == slot)
            .and_then(|d| d.error)
        {
            out.push(note("dl.inlineError", key));
        }
    }

    pub(in crate::window::settings_window) fn select_inline(&mut self) -> bool {
        self.inline
            .as_mut()
            .is_some_and(|d| std::mem::take(&mut d.select))
    }

    pub(in crate::window::settings_window) fn inline_text(&mut self, text: &str) {
        if let Some(d) = &mut self.inline {
            if d.text != text {
                self.revision += 1;
                d.text = text.to_owned();
                d.picking = false;
                d.blur = false;
            }
        }
    }

    pub(super) fn failed(&mut self, key: Key) {
        if let Some(d) = &mut self.inline {
            if d.blur {
                self.inline = None;
            } else {
                d.error = Some(key);
            }
        }
    }
}

// Reserve the measured actions from the right edge. The editor and its hit
// target share a rectangle, including when the first row is the card header.
pub(super) fn place_values(
    layout: &mut controls::PageLayout,
    controls: &[Control],
    widths: &[f32],
    width: f32,
) {
    for (i, c) in controls.iter().enumerate().filter(|(_, c)| editable(&c.id)) {
        let [_, top, _, bottom] = layout.slots[i].rect;
        let mid = (top + bottom) / 2.;
        let browse = controls[i + 1].id == "dl.browse";
        let last = i + 3 + usize::from(browse);
        let mut right = width - 16.;
        for j in (i + 1..=last).rev() {
            let slot = &mut layout.slots[j];
            slot.visible = true;
            slot.style.label = false;
            slot.style.description = false;
            let toggle = matches!(controls[j].kind, Kind::Toggle(_));
            let w = if toggle {
                58.
            } else {
                widths.get(j).copied().unwrap_or(52.)
            };
            slot.hit = [right - w, mid - 18., right, mid + 18.];
            slot.rect = [right - w - 16., top, right + 16., bottom];
            right -= w + 8.;
        }
        let slot = &mut layout.slots[i];
        slot.hit = [16., top, right, bottom];
        if matches!(c.kind, Kind::TextBox(_)) {
            slot.style.label = false;
            slot.rect = slot.hit;
        } else {
            slot.rect = [0., top, right + 16., bottom];
        }
    }
}

impl State {
    pub(in crate::window::settings_window) fn inline_f2(&mut self) -> bool {
        let Focus::Control(i) = self.focus else {
            return false;
        };
        let Some(c) = self.page().controls.get(i) else {
            return false;
        };
        if !editable(&c.id) || !matches!(c.kind, Kind::Button(_)) {
            return false;
        }
        self.key(controls::Key::Enter);
        true
    }

    pub(in crate::window::settings_window) fn leave_inline(&mut self, hit: Option<Target>) {
        if self.downloads.inline.is_none() {
            return;
        }
        if let Some(Target::Control(i)) = hit {
            let c = &self.page().controls[i];
            if c.id == "dl.browse" || (editable(&c.id) && matches!(c.kind, Kind::TextBox(_))) {
                return;
            }
        }
        self.finish_inline(true);
    }

    pub(super) fn browse_inline(&mut self) {
        if let Some(d) = self.downloads.inline.as_mut().filter(|d| !d.picking) {
            d.picking = true;
            self.check_inline(None);
        }
    }

    pub(super) fn begin_inline(&mut self, index: Option<usize>, slot: Option<usize>) {
        let rules = self.settings.download_rules();
        let Some(i) = index else { return };
        let Some(rule) = rules.entries().get(i) else {
            return;
        };
        self.downloads.start(rule, slot);
        self.rebuild_downloads(Some(&value_id(i, slot)));
    }

    pub(in crate::window::settings_window) fn cancel_inline(&mut self) {
        self.downloads.cancel();
        self.rebuild_downloads(None);
    }

    pub(in crate::window::settings_window) fn finish_inline(&mut self, blur: bool) {
        let Some(d) = &mut self.downloads.inline else {
            return;
        };
        if d.picking || d.blur {
            return;
        }
        if d.text == d.original {
            self.cancel_inline();
            return;
        }
        d.blur = blur;
        if d.slot.is_some() {
            self.check_inline(None);
            return;
        }
        let host = normalize_host(&d.text);
        self.apply_inline(host.map(Edit::Rename).map_err(|_| Key::Downloads_Invalid));
    }

    fn check_inline(&mut self, selected: Option<PathBuf>) {
        let Some(d) = &self.downloads.inline else {
            return;
        };
        let text = d.text.clone();
        let no = self.no;
        self.downloads.revision += 1;
        let revision = self.downloads.revision;
        if std::thread::Builder::new()
            .name("download-folder".into())
            .spawn(move || {
                // A literal '%' in a shell-selected name is not a variable.
                let result = match selected {
                    Some(p) => oriel_downloads::resolve_folder(&p),
                    None => check_folder(&text),
                };
                hub::settings_message(Message::Download(no, Update::Checked(revision, result)));
            })
            .is_err()
        {
            self.checked_folder(revision, Err(FolderError::Inaccessible));
        }
    }

    pub(super) fn checked_folder(
        &mut self,
        revision: u64,
        result: std::result::Result<PathBuf, FolderError>,
    ) {
        if let Some(d) = self.downloads.submitted.remove(&revision) {
            let rules = self.store.snapshot().download_rules();
            if let Some(updated) = result
                .ok()
                .and_then(|p| d.replace_in(&rules, Edit::Replace(p)))
            {
                if self.save_inline(updated).is_ok() {
                    self.rebuild_downloads(None);
                }
            }
            return;
        }
        if !self.downloads.accepts(revision) {
            return;
        }
        if self.downloads.inline_picker() {
            self.downloads.start_folder = result.ok();
            hub::settings_message(Message::PickPath {
                no: self.no,
                id: "dl.browse".into(),
            });
            return;
        }
        self.apply_inline(result.map(Edit::Replace).map_err(folder_error));
    }

    pub(in crate::window::settings_window) fn inline_picked(
        &mut self,
        result: std::result::Result<Option<PathBuf>, ()>,
    ) {
        let Some(d) = self.downloads.inline.as_mut().filter(|d| d.picking) else {
            return;
        };
        d.picking = false;
        match result {
            Ok(Some(path)) => {
                d.text = path.display().to_string();
                d.error = None;
                self.check_inline(Some(path));
            }
            Ok(None) => {}
            Err(()) => d.error = Some(Key::Settings_PickerFailed),
        }
        let id = self
            .page()
            .controls
            .iter()
            .find(|c| editable(&c.id) && matches!(c.kind, Kind::TextBox(_)))
            .map(|c| c.id.clone());
        self.rebuild_downloads(id.as_deref());
    }

    fn save_inline(&mut self, updated: Rules) -> std::result::Result<(), Key> {
        self.store
            .set(RULES, updated.to_json().into())
            .map_err(|_| Key::Downloads_Storage)?;
        self.settings = self.store.snapshot();
        self.downloads.preview = None;
        self.downloads.preview_error = None;
        Ok(())
    }

    fn apply_inline(&mut self, operation: std::result::Result<Edit, Key>) {
        let Some(d) = &self.downloads.inline else {
            return;
        };
        let rules = self.store.snapshot().download_rules();
        let Some(index) = d.index(&rules) else {
            self.settings = self.store.snapshot();
            self.cancel_inline();
            return;
        };
        let mut expanded = None;
        if let Ok(Edit::Rename(host)) = &operation {
            if let Some(i) = other_site(&rules, host, Some(index)) {
                let focus = (!d.blur).then(|| value_id(i, None));
                self.downloads.expanded = Some(host.clone());
                self.downloads.cancel();
                self.rebuild_downloads(focus.as_deref());
                return;
            }
            if self.downloads.expanded.as_ref() == Some(&d.host) {
                expanded = Some(host.clone());
            }
        }
        let result = operation
            .and_then(|op| d.replace_in(&rules, op).ok_or(Key::Ui_ops_conflict_title_1))
            .and_then(|updated| self.save_inline(updated));
        match result {
            Ok(()) => {
                self.downloads.cancel();
                if expanded.is_some() {
                    self.downloads.expanded = expanded;
                }
            }
            Err(key) => self.downloads.failed(key),
        }
        self.rebuild_downloads(None);
        if self.navigation.page == Page::Downloads {
            if let Some(i) = self
                .page()
                .controls
                .iter()
                .position(|c| c.id == "dl.inlineError")
            {
                self.reveal_control(i);
            }
        }
    }
}

pub(super) fn other_site(rules: &Rules, host: &str, current: Option<usize>) -> Option<usize> {
    rules
        .entries()
        .iter()
        .enumerate()
        .position(|(i, r)| Some(i) != current && r.host() == host)
}

// Same IFileOpenDialog and flags as the settings picker. Only this invocation
// has a validated starting folder instead of the desktop.
pub(in crate::window::settings_window) fn pick_from(
    owner: HWND,
    folder: &std::path::Path,
) -> Result<Option<PathBuf>> {
    use windows::Win32::{System::Com::*, UI::Shell::*};
    // SAFETY: the settings STA owns the dialog and items. No State borrow is
    // held through Show. Free the shell string even on conversion failure.
    unsafe {
        let picker: IFileOpenDialog = oriel_shell::file_dialog_reg::create_dialog()?;
        picker.SetOptions(
            picker.GetOptions()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_NOCHANGEDIR,
        )?;
        let item: IShellItem =
            SHCreateItemFromParsingName(&HSTRING::from(folder.as_os_str()), None)?;
        picker.SetFolder(&item)?;
        if let Err(e) = picker.Show(owner) {
            if e.code() == HRESULT::from_win32(ERROR_CANCELLED.0) {
                return Ok(None);
            }
            return Err(e);
        }
        let native = picker.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let path = native.to_string();
        CoTaskMemFree(Some(native.0 as _));
        Ok(Some(PathBuf::from(path?)))
    }
}
