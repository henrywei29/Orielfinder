//! Download settings use the same controls and editing host as the other pages.
use super::*;
mod browsers;
mod inline;
pub(in crate::window) mod program;
use crate::controls::{ButtonStyle, Card, CardRow, Combo, TextBox};
pub(super) use browsers::BROWSER_TIMER;
pub(super) use inline::{editable, pick_from};
use oriel_core::catalogue::Key;
use oriel_core::settings::KEY_DOWNLOAD_TAKEOVER;
use oriel_downloads::{normalize_host, Download, FolderError, Phase, Rule, RuleError, Rules};
pub(super) use program::{PORT as PROGRAM_PORT, SECRET as PROGRAM_SECRET};
use std::path::PathBuf;

const RULES: &str = "DownloadRulesJson";
const ENABLED: &str = "DownloadRulesEnabled";
const EXCLUDED_TITLE: &str = "dl.excluded";

fn draft(host: &str, folder: Option<PathBuf>) -> std::result::Result<Rule, RuleError> {
    let folder = folder.ok_or(RuleError::NoFolder)?;
    Rule::new(host, vec![folder], true)
}

enum Edit {
    Delete,
    Add(PathBuf),
    Replace(PathBuf),
    Rename(String),
    Remove,
    Up,
    Down,
}

#[derive(Clone, Copy, PartialEq)]
pub(in crate::window) enum Pick {
    NewSite,
    ExistingSite,
}

fn edit(rules: &Rules, index: usize, op: Edit, slot: usize) -> Option<Rules> {
    rules.entries().get(index)?;
    let mut out = Rules::default();
    for (i, rule) in rules.entries().iter().enumerate() {
        if i != index {
            out.add(rule.clone()).ok()?;
            continue;
        }
        let mut folders = rule.folders().to_vec();
        let mut host = rule.host();
        let enabled = rule.enabled();
        match op {
            Edit::Delete => continue,
            Edit::Add(ref folder) => folders.push(folder.clone()),
            Edit::Replace(ref folder) => *folders.get_mut(slot)? = folder.clone(),
            Edit::Rename(ref name) => host = name,
            Edit::Remove if slot < folders.len() && folders.len() > 1 => {
                folders.remove(slot);
            }
            Edit::Up if slot > 0 && slot < folders.len() => folders.swap(slot, slot - 1),
            Edit::Down if slot + 1 < folders.len() => folders.swap(slot, slot + 1),
            _ => return None,
        }
        let count = folders.len();
        let updated = Rule::new(host, folders, enabled).ok()?;
        // Rule::new silently coalesces equivalent Windows paths.
        if updated.folders().len() != count {
            return None;
        }
        out.add(updated).ok()?;
    }
    Some(out)
}

#[derive(Default)]
pub(super) struct Model {
    program: program::Model,
    inline: Option<inline::Draft>,
    submitted: HashMap<u64, inline::Draft>,
    revision: u64,
    pub(super) start_folder: Option<PathBuf>,
    browsers: browsers::CardState,
    expanded: Option<String>,
    host: Option<String>,
    error: Option<Key>,
    picking: Option<(String, Pick)>,
    status: Option<Key>,
    wrong: Vec<PathBuf>,
    history: usize,
    preview: Option<Vec<Choice>>,
    pending: Vec<bool>,
    preview_error: Option<Key>,
    loading: bool,
}

struct Choice {
    item: Download,
    checked: bool,
    submitted: bool,
    failed: bool,
}

pub(in crate::window) enum Update {
    Program(program::Reply),
    ProgramSecret(oriel_fs::remote::Secret),
    Checked(u64, std::result::Result<PathBuf, FolderError>),
    Browser(browsers::Reply),
    Folder(String, Pick, std::result::Result<PathBuf, FolderError>),
    Preview(Rules, Option<Vec<Download>>),
    Rejected(Vec<PathBuf>),
}

fn button(id: &str, name: &str) -> Control {
    let mut c = Control::new(id, name, Kind::Button(ButtonStyle::Normal));
    c.row_label = Some(String::new());
    c
}

fn note(id: &str, key: Key) -> Control {
    Control::new(
        id,
        language::strings().t(key),
        Kind::Info {
            warning: true,
            closable: false,
            closed: false,
        },
    )
}

/// The sites that the user has excluded in the extension of the browser.
fn excluded_sites(controls: &mut Vec<Control>, settings: &Settings) {
    let s = language::strings();
    let sites = settings.download_excluded_sites();
    if sites.entries().is_empty() {
        return;
    }
    controls.push(Control::new(
        EXCLUDED_TITLE,
        s.t(Key::Downloads_LeftToBrowser),
        Kind::Text,
    ));
    for (i, site) in sites.entries().iter().enumerate() {
        let mut remove = button(&format!("dl.include.{i}"), s.t(Key::Settings_RemoveFolder));
        remove.row_label = Some(site.clone());
        remove.spoken_name = Some(format!("{} · {site}", remove.name));
        controls.push(remove);
    }
}

impl Model {
    pub(super) fn prepare(
        &mut self,
        page: &mut PageState,
        engine: &TextEngine,
        width: f32,
        level: f32,
    ) -> Result<()> {
        // File names are single-line. Measure each distinct wrapped destination
        // once so even unseen rows have their correct height and scroll position.
        let mut templates = HashMap::<&str, ControlText>::new();
        self.pending.clear();
        page.text = page
            .controls
            .iter()
            .map(|c| {
                let deferred = c.id.starts_with("dl.check.");
                self.pending.push(deferred);
                if !deferred {
                    return advanced_page::prepare_text(engine, c, width, level);
                }
                if let Some(text) = templates.get(c.description.as_str()) {
                    return Ok(text.clone());
                }
                let mut sample = Control::new("", "Ag", Kind::Toggle(false));
                sample.description.clone_from(&c.description);
                let text = advanced_page::prepare_text(engine, &sample, width, level)?;
                templates.insert(&c.description, text.clone());
                Ok(text)
            })
            .collect::<Result<_>>()?;
        Ok(())
    }

    pub(super) fn prepare_visible(
        &mut self,
        page: &mut PageState,
        engine: &TextEngine,
        level: f32,
    ) -> Result<()> {
        // The paint clip starts 4 DIP above the scrolling content origin.
        let top = page.scroll.offset - 4.;
        let bottom = page.scroll.offset + page.scroll.viewport;
        for (i, slot) in page.layout.slots.iter().enumerate() {
            if self.pending[i] && slot.visible && slot.rect[3] > top && slot.rect[1] < bottom {
                let width = slot.rect[2] - slot.rect[0];
                page.text[i] =
                    advanced_page::prepare_text(engine, &page.controls[i], width, level)?;
                self.pending[i] = false;
            }
        }
        Ok(())
    }

    pub(super) fn rebuild(
        &self,
        controls: &mut Vec<Control>,
        settings: &Settings,
        active: Option<(&mut Focus, &mut Option<Target>)>,
    ) {
        let new = self.build(settings);
        if let Some((focus, pressed)) = active {
            remap(controls, &new, focus, pressed);
        }
        *controls = new;
    }

    pub(super) fn preserve(&mut self, controls: &[Control]) {
        if let Some(Kind::TextBox(text)) =
            controls.iter().find(|c| c.id == "dl.host").map(|c| &c.kind)
        {
            self.host = Some(text.text.clone());
        }
    }

    pub(super) fn build(&self, settings: &Settings) -> Vec<Control> {
        let s = language::strings();
        let mut toggle = Control::new(
            "dl.enabled",
            s.t(Key::Downloads_Organize),
            Kind::Toggle(false),
        );
        toggle.binding = Some(ENABLED);
        if let Some(key) = self.status {
            toggle.description = s.t(key).into();
        }
        let mut controls = vec![toggle];
        for (i, rule) in settings.download_rules().entries().iter().enumerate() {
            self.site(
                &mut controls,
                i,
                rule,
                settings.get_bool(ENABLED).unwrap_or(false),
            );
        }
        if let Some(host) = &self.host {
            let mut text = TextBox::new(host);
            text.placeholder = "portal.test".into();
            text.invalid = self.error == Some(Key::Downloads_Invalid);
            controls.push(Control::new(
                "dl.host",
                s.t(Key::Downloads_Site),
                Kind::TextBox(text),
            ));
            if let Some(key) = self.error {
                controls.push(note("dl.error", key));
            }
            controls.push(button("dl.cancel", s.t(Key::Cancel)));
            controls.push(button("dl.pick", s.t(Key::Settings_AddFolder)));
        }
        controls.push(button("dl.new", s.t(Key::Downloads_Add)));
        self.older(&mut controls);
        let mut days = vec![7, 30, 90];
        let current = settings.get_i64("DownloadHistoryDays").unwrap_or(7);
        if !days.contains(&current) {
            days.push(current);
            days.sort_unstable();
        }
        let combo = Combo::with_values(
            days.iter()
                .map(|n| s.fmt(Key::Downloads_Days, &[n]))
                .collect(),
            days.into_iter().map(Value::from).collect(),
        );
        let mut c = Control::new("dl.days", s.t(Key::Downloads_Retention), Kind::Combo(combo));
        c.binding = Some("DownloadHistoryDays");
        controls.push(c);
        if self.history > 0 {
            controls.push(button(
                "dl.history",
                &format!("{} ({})", s.t(Key::Downloads_History), self.history),
            ));
        }
        self.program.append(&mut controls);
        for (id, label, choices) in [
            (
                "DownloaderMaxActive",
                Key::Downloader_Concurrent,
                (1..=10).collect::<Vec<_>>(),
            ),
            (
                "DownloaderSpeedLimit",
                Key::Downloader_Limit,
                vec![0, 1, 2, 5, 10, 20, 50],
            ),
        ]
        .into_iter()
        .filter(|_| self.program.built_in())
        {
            let speed = id == "DownloaderSpeedLimit";
            let labels = choices
                .iter()
                .map(|n| match (speed, n) {
                    (false, _) => n.to_string(),
                    (true, 0) => s.t(Key::Downloader_Unlimited).into(),
                    _ => s.fmt(
                        Key::Unit_PerSecond,
                        &[&format!("{n} {}", s.t(Key::Unit_MB))],
                    ),
                })
                .collect();
            let values = choices
                .into_iter()
                .map(|n| Value::from(if speed { n * 1_048_576 } else { n }))
                .collect();
            let mut control = Control::new(
                id,
                s.t(label),
                Kind::Combo(Combo::with_values(labels, values)),
            );
            control.binding = Some(id);
            controls.push(control);
        }
        self.browsers.append(&mut controls);
        excluded_sites(&mut controls, settings);
        controls
    }

    fn site(&self, controls: &mut Vec<Control>, i: usize, rule: &Rule, enabled: bool) {
        let s = language::strings();
        let open = self.expanded.as_deref() == Some(rule.host());
        let mut name = self.value_control(i, rule, None);
        let site = Control::new(
            &format!("dl.site.{i}"),
            rule.host(),
            Kind::Toggle(enabled && rule.enabled()),
        );
        if !open && !matches!(name.kind, Kind::TextBox(_)) {
            name.description = if rule.folders().len() > 1 {
                s.fmt(Key::Downloads_Folders, &[&rule.folders().len()])
            } else {
                rule.folders()[0].display().to_string()
            };
        }
        controls.push(name);
        controls.push(site);
        let key = if open {
            Key::Downloads_Collapse
        } else {
            Key::Downloads_Expand
        };
        let mut expand = button(&format!("dl.expand.{i}"), s.t(key));
        expand.button_icon = Some(if open { 0xe70e } else { 0xe70d });
        expand.tooltip = format!("{} · {}", expand.name, rule.host());
        expand.spoken_name = Some(expand.tooltip.clone());
        controls.push(expand);
        let mut delete = button(&format!("dl.delete.{i}"), s.t(Key::Delete));
        delete.tooltip = format!("{} · {}", delete.name, rule.host());
        delete.spoken_name = Some(delete.tooltip.clone());
        controls.push(delete);
        self.inline_error(controls, rule, None);
        if !open {
            return;
        }
        for (slot, folder) in rule.folders().iter().enumerate() {
            let path = folder.display().to_string();
            let label = self.value_control(i, rule, Some(slot));
            let editing = matches!(label.kind, Kind::TextBox(_));
            controls.push(label);
            if editing {
                let mut browse = button("dl.browse", s.t(Key::FileDialog_SelectFolder));
                browse.button_icon = Some(0xe8b7);
                browse.tooltip = browse.name.clone();
                controls.push(browse);
            }
            for (id, icon, key, enabled) in [
                (
                    format!("dl.up.{i}.{slot}"),
                    Some(0xe74a),
                    Key::Downloads_Up,
                    slot > 0,
                ),
                (
                    format!("dl.down.{i}.{slot}"),
                    Some(0xe74b),
                    Key::Downloads_Down,
                    slot + 1 < rule.folders().len(),
                ),
                (
                    format!("dl.remove.{i}.{slot}"),
                    None,
                    Key::Settings_RemoveFolder,
                    rule.folders().len() > 1,
                ),
            ] {
                let mut c = button(&id, s.t(key));
                c.button_icon = icon;
                c.enabled = enabled;
                c.tooltip = format!("{} · {path} · {}", c.name, rule.host());
                c.spoken_name = Some(c.tooltip.clone());
                controls.push(c);
            }
            self.inline_error(controls, rule, Some(slot));
            if self.wrong.contains(folder) {
                controls.push(button(
                    &format!("dl.use.{i}.{slot}"),
                    s.t(Key::Downloads_UseDrive),
                ));
            }
        }
        controls.push(button(&format!("dl.add.{i}"), s.t(Key::Settings_AddFolder)));
        if let Some(key) = self.error.filter(|_| self.host.is_none()) {
            controls.push(note("dl.folderError", key));
        }
    }

    fn older(&self, out: &mut Vec<Control>) {
        let s = language::strings();
        let mut pick = button("dl.preview", s.t(Key::Downloads_Select));
        pick.row_label = Some(s.t(Key::Downloads_Older).into());
        pick.enabled = !self.loading;
        if let Some(key) = self.preview_error {
            pick.description = s.t(key).into();
        }
        out.push(pick);
        let Some(items) = &self.preview else { return };
        for (i, row) in items.iter().enumerate() {
            let name = row
                .item
                .path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy();
            let mut c = Control::new(&format!("dl.check.{i}"), &name, Kind::Toggle(row.checked));
            c.enabled = !row.submitted;
            c.description = row
                .item
                .rule
                .folders()
                .iter()
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join(" · ");
            if row.failed {
                c.description = format!("{} · {}", s.t(Key::Downloads_Rejected), c.description);
            }
            out.push(c);
        }
        let mut all = button("dl.all", s.t(Key::SelectAll));
        all.enabled = items.iter().any(|r| !r.submitted);
        out.push(all);
        out.push(button("dl.dismiss", s.t(Key::Cancel)));
        let mut apply = button("dl.apply", s.t(Key::Downloads_Apply));
        apply.enabled = items.iter().any(|r| r.checked && !r.submitted);
        out.push(apply);
    }

    fn set_checked(&mut self, controls: &mut [Control], i: usize, checked: bool) {
        let Some(items) = &mut self.preview else {
            return;
        };
        // The input handler already toggled the control. Its text is unchanged.
        if let Some(row) = items.get_mut(i).filter(|r| !r.submitted) {
            row.checked = checked;
        }
        Self::update_apply(controls, items);
    }

    fn toggle_all(&mut self, controls: &mut [Control]) {
        let Some(items) = &mut self.preview else {
            return;
        };
        let checked = items.iter().any(|r| !r.submitted && !r.checked);
        let toggles = controls
            .iter_mut()
            .filter(|c| c.id.starts_with("dl.check."));
        for (row, toggle) in items.iter_mut().zip(toggles) {
            if !row.submitted {
                row.checked = checked;
                toggle.kind = Kind::Toggle(checked);
            }
        }
        Self::update_apply(controls, items);
    }

    fn update_apply(controls: &mut [Control], items: &[Choice]) {
        if let Some(apply) = controls.iter_mut().rev().find(|c| c.id == "dl.apply") {
            apply.enabled = items.iter().any(|r| r.checked && !r.submitted);
        }
    }
}

// Keep the first site's title and its two actions on the card header. Subsequent
// rows use the normal settings card geometry, focus order and hit testing.
pub(super) fn layout(
    c: &[Control],
    text: &[ControlText],
    widths: &[f32],
    width: f32,
    level: f32,
    density: f32,
) -> controls::PageLayout {
    let actions = c
        .iter()
        .rposition(|x| x.id == "dl.all")
        .and_then(|i| widths.get(i..i + 3).map(|w| (i, w)));
    // Keep at least 8 DIP at each edge and between the three buttons.
    let split = actions.is_some_and(|(_, w)| w.iter().sum::<f32>() + 32. > width);
    let cards = download_cards(c, split);
    let mut layout =
        controls::PageLayout::with_text(c, &cards, widths, text, width, level, density);
    inline::place_values(&mut layout, c, widths, width);
    if c.get(1).is_some_and(|x| x.id == "dl.new") {
        layout.slots[1].style.label = false;
    }
    // The status shares the remove button's label slot, aligned beside the button.
    for (i, control) in c.iter().enumerate() {
        if control.id.starts_with("dl.browser.remove.") {
            let slot = &mut layout.slots[i];
            slot.style.label = true;
            let status = text.get(i).map_or(100., |t| t.name.width().ceil());
            slot.rect[0] = (slot.hit[0] - status - 32.).max(0.);
        }
    }
    // Keep the selection toggle on the left, separate from Cancel and Apply on the right.
    if let Some((i, w)) = actions {
        let inset = if split {
            16.
        } else {
            ((width - w.iter().sum::<f32>() - 16.) / 2.).min(16.)
        };
        let right = width - inset;
        let lefts = [inset, right - w[2] - 8. - w[1], right - w[2]];
        for (j, left) in lefts.into_iter().enumerate() {
            let slot = &mut layout.slots[i + j];
            slot.hit[0] = left;
            slot.hit[2] = left + w[j];
            // The standard button painter reserves 16 DIP on both sides.
            slot.rect[0] = left - 16.;
            slot.rect[2] = left + w[j] + 16.;
        }
    }
    layout
}

fn download_cards(c: &[Control], split: bool) -> Vec<Card> {
    let mut cards = Vec::new();
    let mut i = 1;
    let mut sites = Card::new(i);
    while i < c.len() {
        let id = c[i].id.as_str();
        if id == "dl.preview" {
            break;
        }
        let row_len = if editable(id) {
            4 + usize::from(c.get(i + 1).is_some_and(|c| c.id == "dl.browse"))
        } else if id == "dl.cancel" {
            2
        } else {
            1
        };
        if i == sites.header {
            for j in i + 1..i + row_len {
                sites = sites.hide(j);
            }
        } else {
            let row = (i..i + row_len).collect();
            sites = sites.row(if !editable(id) && matches!(c[i].kind, Kind::Button(_)) {
                CardRow::buttons(row)
            } else {
                CardRow::new(row)
            });
        }
        i += row_len;
    }
    cards.push(sites);
    let mut preview = Card::new(i);
    i += 1;
    while i < c.len() && c[i].id.starts_with("dl.check.") {
        preview = preview.row(CardRow::new(vec![i]));
        i += 1;
    }
    if c.get(i).is_some_and(|x| x.id == "dl.all") {
        preview = if split {
            preview
                .row(CardRow::buttons(vec![i]))
                .row(CardRow::buttons(vec![i + 1, i + 2]))
        } else {
            preview.row(CardRow::buttons(vec![i, i + 1, i + 2]))
        };
        i += 3;
    }
    cards.push(preview);
    if c.get(i + 1).is_some_and(|x| x.id == "dl.history") {
        cards.push(Card::new(i).row(CardRow::buttons(vec![i + 1])));
    }
    if let Some(start) = c.iter().position(|x| x.id == program::PICKER) {
        let end = c
            .iter()
            .position(|x| x.id == "dl.browsers")
            .unwrap_or(c.len());
        let rows = (start + 1..end).map(|row| CardRow::new(vec![row]));
        cards.push(rows.fold(Card::new(start), Card::row));
    }
    if let Some(start) = c.iter().position(|x| x.id == "dl.browsers") {
        let end = c
            .iter()
            .position(|x| x.id == EXCLUDED_TITLE)
            .unwrap_or(c.len());
        let mut card = Card::new(start);
        let mut row = start + 1;
        while row < end {
            let len = if c[row].id.starts_with("dl.connected.") {
                2
            } else {
                1
            };
            card = card.row(CardRow::new((row..row + len).collect()));
            row += len;
        }
        cards.push(card);
        if end < c.len() {
            let rows = (end + 1..c.len()).map(|row| CardRow::new(vec![row]));
            cards.push(rows.fold(Card::new(end), Card::row));
        }
    }
    cards
}

fn remap(old: &[Control], new: &[Control], focus: &mut Focus, pressed: &mut Option<Target>) {
    let find = |i: usize| {
        let old = old.get(i)?;
        if editable(&old.id) && matches!(old.kind, Kind::TextBox(_)) {
            if let Some(editor) = new
                .iter()
                .position(|c| editable(&c.id) && matches!(c.kind, Kind::TextBox(_)))
            {
                return Some(editor);
            }
        }
        new.iter().position(|c| c.id == old.id)
    };
    if let Focus::Control(i) = *focus {
        *focus = find(i).map_or(Focus::Nav, Focus::Control);
    }
    if let Some(Target::Control(i)) = *pressed {
        *pressed = find(i).map(Target::Control);
    }
}

fn problem(feed: &downloads::Feed) -> Option<Key> {
    if let Some(error) = feed.problem {
        return Some(error);
    }
    let status = feed.status?;
    if !status.storage_ok {
        Some(Key::Downloads_Storage)
    } else if !status.folder_available {
        Some(Key::Downloads_Missing)
    } else if !status.watching {
        Some(Key::Downloads_Monitor)
    } else {
        None
    }
}

fn in_history(task: &oriel_downloads::Snapshot) -> bool {
    !(task.finished
        && task
            .restore
            .as_ref()
            .is_some_and(|p| p.phase == Phase::Done)
        && task.targets.iter().all(|p| {
            matches!(
                p.phase,
                Phase::Returned | Phase::Cancelled | Phase::Recycled
            ) || (p.phase == Phase::Done && p.path.as_ref() == Some(&task.original))
        }))
}

impl State {
    pub(super) fn sync_downloads(&mut self) {
        if self.navigation.page != Page::Downloads {
            return;
        }
        let feed = downloads::current();
        let status = problem(&feed);
        if self.downloads.status == status
            && self.downloads.history == feed.tasks.len()
            && self.downloads.wrong == feed.wrong
        {
            return;
        }
        if let Some(page) = &self.pages[Page::Downloads as usize] {
            self.downloads.preserve(&page.controls);
        }
        self.downloads.status = status;
        self.downloads.history = feed.tasks.len();
        self.downloads.wrong.clone_from(&feed.wrong);
        self.rebuild_downloads(None);
    }

    pub(super) fn show_download_site(&mut self, host: String) {
        if self.navigation.page != Page::Downloads
            || self.downloads.picking.is_some()
            || self.downloads.pending_inline()
        {
            return;
        }
        if let Some(page) = self.pages[Page::Downloads as usize].as_ref() {
            self.downloads.preserve(&page.controls);
        }
        if let Some(id) = self
            .downloads
            .select_site(host, &self.settings.download_rules())
        {
            self.rebuild_downloads(Some(&id));
        }
    }

    fn rebuild_downloads(&mut self, focus: Option<&str>) {
        let Some(page) = self.pages[Page::Downloads as usize].as_mut() else {
            return;
        };
        self.downloads.rebuild(
            &mut page.controls,
            &self.settings,
            (self.navigation.page == Page::Downloads)
                .then_some((&mut self.focus, &mut self.pressed)),
        );
        self.binding.load(&mut page.controls, &self.settings);
        page.text.clear();
        if self.navigation.page == Page::Downloads {
            self.hover = None;
            self.request_tooltip(None);
            self.layout_scroll();
            if let Some(id) = focus {
                self.focus_control(id)
            }
            self.dirty = true;
            uia::auxiliary::invalidate();
        }
    }

    fn save_rules(&mut self, rules: Rules) {
        let result = self.store.set(RULES, rules.to_json().into()).map(|_| ());
        self.rules_saved(result);
    }

    fn rules_saved(&mut self, result: std::io::Result<()>) {
        if result.is_err() {
            self.downloads.error = Some(Key::Downloads_Storage);
            return;
        }
        self.settings = self.store.snapshot();
        self.downloads.preview = None;
        self.downloads.preview_error = None;
        self.downloads.error = None;
        self.downloads.host = None;
    }

    fn validate_host(&mut self, text: &str) -> Option<String> {
        let Ok(host) = normalize_host(text) else {
            self.downloads.host = Some(text.to_owned());
            self.downloads.error = Some(Key::Downloads_Invalid);
            self.rebuild_downloads(Some("dl.host"));
            return None;
        };
        self.downloads.error = None;
        if let Some(index) = inline::other_site(&self.settings.download_rules(), &host, None) {
            self.downloads.host = None;
            self.downloads.expanded = Some(host);
            self.rebuild_downloads(Some(&format!("dl.name.{index}")));
            return None;
        }
        self.downloads.host = Some(host.clone());
        Some(host)
    }

    fn pick_download(&mut self, host: String, pick: Pick) {
        self.downloads.picking = Some((host, pick));
        hub::settings_message(Message::PickPath {
            no: self.no,
            id: "dl.pick".into(),
        });
    }

    pub(super) fn download_picked(&mut self, result: std::result::Result<Option<PathBuf>, ()>) {
        let Some((host, pick)) = self.downloads.picking.take() else {
            return;
        };
        let no = self.no;
        match result {
            Ok(Some(path)) => {
                if std::thread::Builder::new()
                    .name("download-folder".into())
                    .spawn(move || {
                        let result = oriel_downloads::resolve_folder(&path);
                        hub::settings_message(Message::Download(
                            no,
                            Update::Folder(host, pick, result),
                        ));
                    })
                    .is_ok()
                {
                    return;
                }
            }
            Ok(None) => return,
            Err(()) => {}
        }
        self.downloads.error = Some(Key::Settings_PickerFailed);
        self.rebuild_downloads(None);
    }

    fn picked_folder(
        &mut self,
        host: String,
        pick: Pick,
        result: std::result::Result<PathBuf, FolderError>,
    ) {
        if pick == Pick::NewSite && self.downloads.host.as_deref() != Some(&host) {
            return;
        }
        let folder = match result {
            Ok(path) => path,
            Err(error) => {
                self.downloads.error = Some(inline::folder_error(error));
                return;
            }
        };
        let rules = self.settings.download_rules();
        if let Some(index) = rules.entries().iter().position(|rule| rule.host() == host) {
            if pick == Pick::ExistingSite {
                if let Some(updated) = edit(&rules, index, Edit::Add(folder), 0) {
                    self.save_rules(updated);
                }
            }
        } else if pick == Pick::NewSite {
            let Ok(rule) = draft(&host, Some(folder)) else {
                return;
            };
            self.rules_saved(self.store.add_download_site(rule));
        }
        self.downloads.expanded = Some(host);
    }

    pub(super) fn download_update(&mut self, update: Update) {
        match update {
            Update::Program(reply) => return self.program_reply(reply),
            Update::ProgramSecret(secret) => return self.edit_program_secret(secret),
            Update::Checked(revision, result) => return self.checked_folder(revision, result),
            Update::Browser(reply) => return self.browser_reply(reply),
            Update::Folder(host, pick, result) => self.picked_folder(host, pick, result),
            Update::Preview(rules, result) => {
                self.downloads.loading = false;
                if rules != self.settings.download_rules() {
                    self.rebuild_downloads(None);
                    return;
                }
                let taken: std::collections::HashSet<_> = downloads::current()
                    .tasks
                    .iter()
                    .filter(|task| in_history(task))
                    .map(|task| task.id)
                    .collect();
                let rows: Vec<_> = result
                    .as_deref()
                    .unwrap_or_default()
                    .iter()
                    .filter(|item| !taken.contains(&item.id))
                    .map(|item| Choice {
                        item: item.clone(),
                        checked: false,
                        submitted: false,
                        failed: false,
                    })
                    .collect();
                self.downloads.preview_error = if result.is_none() {
                    Some(Key::Downloads_Missing)
                } else if rows.is_empty() {
                    Some(Key::Downloads_NoMatch)
                } else {
                    None
                };
                self.downloads.preview = (!rows.is_empty()).then_some(rows);
            }
            Update::Rejected(paths) => {
                for row in self.downloads.preview.iter_mut().flatten() {
                    if paths.contains(&row.item.path) {
                        row.submitted = false;
                        row.failed = true;
                    }
                }
            }
        }
        self.rebuild_downloads(None);
    }

    fn preview_downloads(&mut self) {
        let rules = self.settings.download_rules();
        let no = self.no;
        self.downloads.preview = None;
        self.downloads.preview_error = None;
        self.downloads.loading = std::thread::Builder::new()
            .name("download-preview".into())
            .spawn(move || {
                let result = hub::shared()
                    .and_then(|shared| downloads::folder(&shared.paths))
                    .and_then(|root| oriel_downloads::preview(&root, &rules).ok());
                hub::settings_message(Message::Download(no, Update::Preview(rules, result)));
            })
            .is_ok();
        if !self.downloads.loading {
            self.downloads.preview_error = Some(Key::Downloads_Folder);
        }
    }

    fn organize_checked(&mut self) {
        let mut selected = Vec::new();
        let rules = self.store.snapshot().download_rules();
        for row in self
            .downloads
            .preview
            .iter_mut()
            .flatten()
            .filter(|row| row.checked && !row.submitted)
        {
            row.checked = false;
            if rules.matching(&row.item.site) != Some(&row.item.rule) {
                row.failed = true;
                continue;
            }
            row.submitted = true;
            row.failed = false;
            selected.push(row.item.clone());
        }
        if !selected.is_empty() {
            downloads::organize(selected);
        }
    }

    pub(super) fn download_action(&mut self, id: &str, value: &Value) -> bool {
        let Some(rest) = id.strip_prefix("dl.") else {
            return false;
        };
        if id == program::PICKER {
            self.pick_program(value);
            return true;
        }
        let mut parts = rest.split('.');
        let action = parts.next().unwrap_or_default();
        let index = parts.next().and_then(|n| n.parse::<usize>().ok());
        let slot = parts
            .next()
            .and_then(|n| n.parse::<usize>().ok())
            .unwrap_or(0);
        match action {
            "name" | "path" => {
                self.begin_inline(index, (action == "path").then_some(slot));
                return true;
            }
            "browse" => {
                self.browse_inline();
                return true;
            }
            "browser" => {
                self.browser_action(rest);
                return true;
            }
            "takeover" => {
                if let Some(page) = &self.pages[Page::Downloads as usize] {
                    self.downloads.preserve(&page.controls);
                }
                match self.store.set(KEY_DOWNLOAD_TAKEOVER, value.clone()) {
                    Ok(_) => {
                        self.settings = self.store.snapshot();
                        if value.as_bool() == Some(true) {
                            self.show_browser_setup();
                        }
                    }
                    Err(e) => error(&self.diag, &format!("settings control: {e}")),
                }
                self.rebuild_downloads(Some(id));
                return true;
            }
            "include" => {
                self.take_over_again(index);
                return true;
            }
            "enabled" | "days" => return false,
            "history" => {
                downloads::open_in_front();
                return true;
            }
            "new" => {
                self.downloads.host.get_or_insert_with(String::new);
                self.downloads.error = None;
                self.rebuild_downloads(Some("dl.host"));
                return true;
            }
            "cancel" => {
                self.downloads.host = None;
                self.downloads.error = None;
            }
            "host" => {
                if self
                    .validate_host(value.as_str().unwrap_or_default())
                    .is_none()
                {
                    return true;
                }
            }
            "pick" => {
                let Some(text) = self.downloads.host.clone() else {
                    return true;
                };
                if let Some(host) = self.validate_host(&text) {
                    self.pick_download(host, Pick::NewSite);
                }
                return true;
            }
            "preview" => self.preview_downloads(),
            "dismiss" => self.downloads.preview = None,
            "apply" => self.organize_checked(),
            "all" => {
                if let Some(page) = &mut self.pages[Page::Downloads as usize] {
                    self.downloads.toggle_all(&mut page.controls);
                    self.dirty = true;
                    uia::auxiliary::invalidate();
                }
                return true;
            }
            "check" => {
                let Some((i, checked)) = index.zip(value.as_bool()) else {
                    return true;
                };
                if let Some(page) = &mut self.pages[Page::Downloads as usize] {
                    self.downloads.set_checked(&mut page.controls, i, checked);
                    self.dirty = true;
                    uia::auxiliary::invalidate();
                }
                return true;
            }
            _ => self.site_action(action, index, slot),
        }
        self.rebuild_downloads((action != "host").then_some(id));
        true
    }

    fn take_over_again(&mut self, index: Option<usize>) {
        let sites = self.settings.download_excluded_sites();
        let Some(site) = index.and_then(|i| sites.entries().get(i)) else {
            return;
        };
        match self.store.set_download_site_excluded(site, false) {
            Ok(()) => self.settings = self.store.snapshot(),
            Err(e) => error(&self.diag, &format!("settings control: {e}")),
        }
        if let Some(page) = &self.pages[Page::Downloads as usize] {
            self.downloads.preserve(&page.controls);
        }
        self.rebuild_downloads(None);
    }

    fn site_action(&mut self, action: &str, index: Option<usize>, slot: usize) {
        let rules = self.settings.download_rules();
        let Some(i) = index else { return };
        let Some(rule) = rules.entries().get(i) else {
            return;
        };
        let host = rule.host().to_owned();
        let op = match action {
            "expand" => {
                self.downloads.expanded =
                    (self.downloads.expanded.as_ref() != Some(&host)).then_some(host);
                self.downloads.error = None;
                return;
            }
            "use" => {
                if let Some(folder) = rule.folders().get(slot) {
                    downloads::reselect(folder.clone())
                }
                return;
            }
            "add" => {
                self.pick_download(host, Pick::ExistingSite);
                return;
            }
            "site" => {
                self.rules_saved(self.store.toggle_download_site(&host));
                return;
            }
            "delete" => Edit::Delete,
            "up" => Edit::Up,
            "down" => Edit::Down,
            "remove" => Edit::Remove,
            _ => return,
        };
        if let Some(updated) = edit(&rules, i, op, slot) {
            self.save_rules(updated);
        }
    }
}

impl Model {
    fn select_site(&mut self, host: String, rules: &Rules) -> Option<String> {
        if self
            .host
            .as_ref()
            .is_some_and(|text| !text.is_empty() && *text != host)
        {
            return None;
        }
        self.error = None;
        if let Some(i) = rules.entries().iter().position(|r| r.host() == host) {
            self.expanded = Some(host);
            self.host = None;
            Some(format!("dl.add.{i}"))
        } else {
            self.host = Some(host);
            Some("dl.pick".into())
        }
    }
}

pub(in crate::window) fn rejected(paths: Vec<PathBuf>) {
    if let Some(entry) = hub::tool_entry(registry::ToolKind::Settings) {
        hub::settings_message(Message::Download(entry.no, Update::Rejected(paths)));
    }
}

#[cfg(all(test, not(feature = "release")))]
mod shots;
#[cfg(test)]
mod tests;
