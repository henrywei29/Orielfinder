//! Context-menu runtime (M4.5, prd decision 9): triggers (right button up, Apps key /
//! Shift+F10, Shift+right-click), the right-click selection rule, the app menu models
//! handed to the window layer (`window::popup`, native HMENU outside the App borrow),
//! the chosen command's dispatch through the M4.3 command paths, the native Shell menu
//! on its own STA (`oriel_shell::context_menu`), the ShellNew cache, the pre-warm and
//! open-in-terminal. `WM_APP+36` = Shell STA events, `+37` = ShellNew scan results,
//! `+38` = close the open app menu (Dev hook); timer 21 = idle ShellNew scan.
use super::*;
use crate::pane::context_menu::{self as cm, Cmd, Node};
use oriel_core::folder_icons::can_have_icon;
use oriel_shell::home::DriveInfo;
use oriel_shell::{
    context_menu::{Action, Event, Outcome, Request, ShellMenus, Target as ShellTarget, Terminal},
    shellnew::{Entry, ShellNewService, Template},
    DriveKind, IconBitmap,
};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::Instant,
};

mod loading;
pub(crate) use loading::input_ends_loading;
use loading::LoadingMenu;

pub(crate) const WM_SHELL_MENU: u32 = WM_APP + 36;
pub(crate) const WM_SHELLNEW: u32 = WM_APP + 37;
pub(crate) const WM_MENU_CLOSE: u32 = WM_APP + 38;
pub(crate) const TIMER_PREWARM: usize = 21;
pub(crate) const TIMER_SHELL_MENU_NOTICE: usize = 62;
/// The idle ShellNew scan: ~2 s after the first list frame.
const PREWARM_DELAY_MS: u32 = 2000;

/// What a menu was opened on; the command acts on this captured target (prd 12).
#[derive(Clone, Debug)]
pub(crate) enum Origin {
    Folder {
        /// Blank area: the folder's background menu.
        blank: bool,
        /// The items the menu acts on (the selection after the right-click rule).
        items: Vec<PathBuf>,
        only_folders: bool,
        /// The clicked / focused item: (model id, path, is folder).
        clicked: Option<(u32, PathBuf, bool)>,
        folder: PathBuf,
    },
    Drive {
        path: PathBuf,
        letter: char,
    },
    Favorite {
        path: PathBuf,
    },
    /// A recent folder or file, or the heading above them all.
    Recent {
        path: Option<PathBuf>,
        is_folder: bool,
    },
    Toolbar {
        pane: crate::workspace::PaneId,
        folder: Option<PathBuf>,
    },
    Bin,
    /// One item of the disk usage page: its folder and the captured row.
    Disk {
        folder: PathBuf,
        row: Box<oriel_fs::disk_usage::Row>,
    },
}
impl Origin {
    /// The folders, drives and network places a menu was opened on. Empty if
    /// it is about anything else as well.
    fn places(&self) -> &[PathBuf] {
        match self {
            Origin::Folder {
                only_folders: true,
                items,
                ..
            } => items,
            Origin::Drive { path, .. }
            | Origin::Favorite { path }
            | Origin::Recent {
                path: Some(path),
                is_folder: true,
            } => std::slice::from_ref(path),
            _ => &[],
        }
    }

    /// The same, but empty if any of them cannot have an icon of its own.
    pub(crate) fn places_with_icons(&self) -> &[PathBuf] {
        let places = self.places();
        if places.iter().all(|path| can_have_icon(path)) {
            places
        } else {
            &[]
        }
    }
}
/// What "copy path" puts on the clipboard for one item.
pub(crate) fn text_of_path(path: &Path) -> String {
    oriel_core::location::VirtualLocation::from_path(path)
        .map_or_else(|| path.to_string_lossy().into_owned(), |l| l.copy_text())
}
/// An app menu for the window layer to show (client px anchor).
pub(crate) struct Popup {
    pub nodes: Vec<Node>,
    pub point: [i32; 2],
    pub origin: Origin,
    pub kind: &'static str,
    pub keyboard: bool,
    pub lang: oriel_core::language::Lang,
    /// ShellNew icons by extension (premultiplied BGRA).
    pub icons: Vec<(String, IconBitmap)>,
}
pub(crate) enum RightUp {
    /// Not ours: default handling (no menu).
    Default,
    /// Handled without an app menu (header overlay, Shell menu, disabled menus).
    Handled,
    Menu(Popup),
}
/// A submitted Shell menu, kept to refresh / rename when it closes.
struct ShellPending {
    /// The pane the menu was opened in; its follow-ups go there (M5.1).
    pane: crate::workspace::PaneId,
    folder: PathBuf,
    items: Vec<PathBuf>,
    extended: bool,
    /// How long Windows took to build the menu; none until it appears.
    build: Option<Duration>,
}
enum ActionKind {
    Terminal(String),
    ArchiveOpenWith,
    Other,
}
pub(crate) struct Menus {
    /// Coalesced wakes (cleared before each drain).
    shell_wake: shell::Poster,
    shellnew_wake: shell::Poster,
    shell: Option<ShellMenus>,
    shellnew: Option<ShellNewService>,
    /// The cached ShellNew scan (None while the first scan runs / before it).
    pub entries: Option<Vec<Entry>>,
    pub icons: Vec<(String, IconBitmap)>,
    icon_px: u32,
    next_id: u64,
    pending: HashMap<u64, ShellPending>,
    /// The latest Shell menu, until it appears or is given up.
    loading: Option<LoadingMenu>,
    actions: HashMap<u64, ActionKind>,
    prewarm_armed: bool,
    /// The Shell-menu pre-warm ran (once, after the first user-opened Shell menu).
    shell_prewarmed: bool,
    /// Dev hook: the app-menu item to choose once the menu is visible.
    #[cfg(not(feature = "release"))]
    pub test_pick: Option<String>,
    /// Dev hook: the Shell-menu verb to choose once the next Shell menu is visible.
    #[cfg(not(feature = "release"))]
    pub test_shell_pick: Option<String>,
}
impl Menus {
    pub(crate) fn new(window: Arc<AtomicIsize>) -> Self {
        Self {
            shell_wake: shell::Poster::new(window.clone(), WM_SHELL_MENU),
            shellnew_wake: shell::Poster::new(window, WM_SHELLNEW),
            shell: None,
            shellnew: None,
            entries: None,
            icons: vec![],
            icon_px: 16,
            next_id: 0,
            pending: HashMap::new(),
            loading: None,
            actions: HashMap::new(),
            prewarm_armed: false,
            shell_prewarmed: false,
            #[cfg(not(feature = "release"))]
            test_pick: None,
            #[cfg(not(feature = "release"))]
            test_shell_pick: None,
        }
    }
    /// Created on first use (nothing new before the first frame).
    fn shell(&mut self) -> &ShellMenus {
        let poster = self.shell_wake.clone();
        self.shell
            .get_or_insert_with(|| ShellMenus::new(move || poster.post()))
    }
    fn shellnew(&mut self) -> &ShellNewService {
        let poster = self.shellnew_wake.clone();
        self.shellnew
            .get_or_insert_with(|| ShellNewService::new(move || poster.post()))
    }
    /// Starts the ShellNew scan (cached) or a rescan in the background.
    pub(crate) fn request_shellnew(&mut self, rescan: bool, icon_px: u32) {
        self.icon_px = icon_px;
        self.shellnew().request(rescan, icon_px);
    }
    fn id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }
    pub(crate) fn shutdown(&mut self) {
        if let Some(s) = &self.shell {
            s.cancel_all();
        }
        if let Some(s) = &self.shellnew {
            let _ = s.shutdown(Duration::ZERO);
        }
    }
    /// ShellNew entries for the 新建 submenu.
    pub(crate) fn new_entries(&self) -> Option<Vec<cm::NewEntry>> {
        self.entries.as_ref().map(|e| {
            e.iter()
                .map(|e| cm::NewEntry {
                    name: entry_name(e),
                    ext: e.ext.clone(),
                })
                .collect()
        })
    }
}

/// Display name of a ShellNew entry; the scan's own `.txt` fallback ("Text Document",
/// added when the registry has none, 10 §11.1) in the UI language.
fn entry_name(e: &Entry) -> String {
    if e.ext.eq_ignore_ascii_case(".txt") && e.display_name == "Text Document" {
        crate::window::platform::strings()
            .text_document()
            .to_string()
    } else {
        e.display_name.clone()
    }
}
/// Converts a ShellNew template to the job's template.
fn job_template(t: &Template) -> oriel_ops::jobs::NewFileTemplate {
    use oriel_ops::jobs::NewFileTemplate as T;
    match t {
        Template::Empty => T::Empty,
        Template::Copy(p) => T::Copy(p.clone()),
        Template::Data(d) => T::Data(d.clone()),
        Template::Command(c) => T::Command(c.clone()),
    }
}
fn ext_of(path: &Path) -> String {
    path.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}
/// Items of the Shell menu: those sharing the clicked item's parent (one parent only).
fn shell_items(items: &[PathBuf], clicked: Option<&Path>) -> Vec<PathBuf> {
    let parent = clicked
        .or_else(|| items.first().map(PathBuf::as_path))
        .and_then(Path::parent);
    let mut out: Vec<PathBuf> = items
        .iter()
        .filter(|p| p.parent() == parent)
        .cloned()
        .collect();
    if out.is_empty() {
        out.extend(clicked.map(Path::to_path_buf));
    }
    out
}
/// What the menu of Windows is about. None if there is nothing it could belong to.
fn shell_target(
    blank: bool,
    background: Option<&Path>,
    items: Vec<PathBuf>,
) -> Option<ShellTarget> {
    if blank {
        background.map(|folder| ShellTarget::Background(folder.to_owned()))
    } else {
        (!items.is_empty()).then_some(ShellTarget::Items(items))
    }
}

impl Pane<'_> {
    pub(crate) fn menus_enabled(ctx: &PaneContext<'_>) -> bool {
        ctx.settings.bool_value("ShowContextMenu").unwrap_or(true)
    }
    fn scale(ctx: &PaneContext<'_>) -> f32 {
        ctx.g.dpi().max(96.0) / 96.0
    }
    fn menu_icon_px(ctx: &PaneContext<'_>) -> u32 {
        (16.0 * Self::scale(ctx)).round() as u32
    }
    pub(crate) fn popup(
        &self,
        nodes: Vec<Node>,
        point: [i32; 2],
        origin: Origin,
        kind: &'static str,
        keyboard: bool,
    ) -> Popup {
        Popup {
            nodes,
            point,
            origin,
            kind,
            keyboard,
            lang: self.s.model.strings.lang(),
            icons: self.w.menus.icons.clone(),
        }
    }
    /// The clipboard holds files or download links (enables 粘贴).
    fn clipboard_can_paste(&self) -> bool {
        let sequence = oriel_shell::clipboard::sequence();
        let ours = self.w.clip.sequence == Some(sequence);
        super::edit_ops::remote_clipboard().is_some()
            || (ours && !self.w.clip.paths.is_empty())
            || self.w.clip.system_can_paste(sequence)
    }

    pub(crate) fn toolbar_popup(
        &mut self,
        ctx: &mut PaneContext<'_>,
        hit: crate::command_bar::BarHit,
        state: crate::command_bar::ToolbarState,
        point: [i32; 2],
        keyboard: bool,
    ) -> Option<Popup> {
        use crate::command_bar::{self, BarHit};
        let strings = self.s.model.strings;
        let (kind, nodes, folder) = match hit {
            BarHit::ViewDropdown => (
                "view",
                command_bar::view_dropdown_nodes(strings, state.checked_view),
                None,
            ),
            BarHit::SortDropdown => (
                "sort",
                if self.s.views.mode == crate::views::ViewMode::MillerColumns {
                    command_bar::sort_dropdown_nodes_without_group(strings, state.sort)
                } else {
                    command_bar::sort_dropdown_nodes(strings, state.sort, state.group_by)
                },
                None,
            ),
            BarHit::Arrangement => (
                "multi_arrangement",
                command_bar::arrangement_nodes(strings, state.multi?.arrangement?),
                None,
            ),
            BarHit::NewDropdown if !self.s.has_no_folder() => {
                if self.refuse_write(ctx, None) {
                    return None;
                }
                let folder = self.toolbar_target()?.folder;
                if self.w.menus.entries.is_none() {
                    self.w
                        .menus
                        .request_shellnew(false, Self::menu_icon_px(ctx));
                }
                self.shellnew_opened(ctx);
                let entries = self.w.menus.new_entries();
                let shellnew = entries
                    .as_deref()
                    .map_or(cm::ShellNewState::Loading, cm::ShellNewState::Loaded);
                ("new", cm::new_submenu(strings, shellnew), Some(folder))
            }
            _ => return None,
        };
        Some(self.popup(
            nodes,
            point,
            Origin::Toolbar {
                pane: self.s.id,
                folder,
            },
            kind,
            keyboard,
        ))
    }

    /// Classic split pane header sort ▼ / view ▼ (05 §经典分割窗格头部; 02 §7.2:
    /// the pane sort menu has no group submenu), anchored under the button.
    pub(crate) fn header_popup(
        &mut self,
        ctx: &mut PaneContext<'_>,
        sort: bool,
        keyboard: bool,
    ) -> Option<Popup> {
        use crate::command_bar;
        let bank = ctx.ui.current();
        let button = if let Some(header) = bank.multi {
            if sort {
                return None;
            }
            header.view
        } else {
            let header = bank.header?;
            if sort {
                header.sort
            } else {
                header.view
            }
        };
        if !ctx.ui.tree.get(button).is_some_and(|e| e.enabled) {
            return None;
        }
        let rect = ctx.ui.rects.get(button)?;
        let strings = self.s.model.strings;
        let state = command_bar::toolbar_state(self.toolbar_input(None, false, ctx.first_frame));
        let (kind, nodes) = if sort {
            (
                "pane_sort",
                command_bar::sort_dropdown_nodes_without_group(strings, state.sort),
            )
        } else if bank.multi.is_some() {
            (
                "pane_view",
                command_bar::pane_view_nodes(strings, state.checked_view),
            )
        } else {
            (
                "pane_view",
                command_bar::view_dropdown_nodes(strings, state.checked_view),
            )
        };
        Some(self.popup(
            nodes,
            [rect.left, rect.bottom],
            Origin::Toolbar {
                pane: self.s.id,
                folder: None,
            },
            kind,
            keyboard,
        ))
    }

    /// Right button released in the client (`WM_RBUTTONUP`, physical client px).
    pub(crate) fn right_up(
        &mut self,
        ctx: &mut PaneContext<'_>,
        point: POINT,
        shift: bool,
    ) -> RightUp {
        if self.overlay_modal() {
            return RightUp::Handled;
        }
        let (x, y) = (point.x as f32, point.y as f32);
        let hit = ctx.ui.hit_test(point.x, point.y);
        if self.s.location == special::Location::Folder
            && self.s.views.mode == crate::views::ViewMode::Details
            && self.s.views.details.header_contains(x, y)
        {
            self.open_header_menu(ctx, x, y);
            return RightUp::Handled;
        }
        if hit != Some(ctx.ui.content) {
            return if self.s.location == special::Location::Folder {
                RightUp::Default
            } else {
                RightUp::Handled
            };
        }
        self.finish_marquee(ctx);
        self.hide_tooltip(ctx);
        if self.s.menu.is_open() {
            self.s.menu.close();
            ctx.changed(true);
        }
        if !Self::menus_enabled(ctx) {
            return RightUp::Handled;
        }
        let at = [point.x, point.y];
        match self.s.location {
            special::Location::Home => self
                .home_menu(ctx, x / Self::scale(ctx), y / Self::scale(ctx), at, false)
                .map_or(RightUp::Handled, RightUp::Menu),
            special::Location::RecycleBin => self
                .bin_menu_at(ctx, Some((x, y)), at, false)
                .map_or(RightUp::Handled, RightUp::Menu),
            special::Location::DiskUsage => {
                let scale = Self::scale(ctx);
                self.disk_menu(ctx, Some([x / scale, y / scale]), at)
                    .map_or(RightUp::Handled, RightUp::Menu)
            }
            special::Location::Folder => {
                let Some(origin) = self.folder_origin(ctx, Some((x, y))) else {
                    return RightUp::Handled;
                };
                if shift
                    && !matches!(&origin,Origin::Folder{folder,..} if oriel_core::location::VirtualLocation::from_path(folder).is_some())
                {
                    // Shift+right-click: the native Shell menu directly, extended verbs.
                    self.open_shell_menu(ctx, &origin, at, true);
                    return RightUp::Handled;
                }
                self.folder_menu(ctx, origin, at, false)
                    .map_or(RightUp::Handled, RightUp::Menu)
            }
        }
    }
    /// The Details header's column menu (03 §5.5; stays an in-window overlay).
    fn open_header_menu(&mut self, ctx: &mut PaneContext<'_>, x: f32, y: f32) {
        self.finish_marquee(ctx);
        self.hide_tooltip(ctx);
        let scale = Self::scale(ctx);
        let client = ctx
            .ui
            .rects
            .get(ctx.ui.content)
            .zip(ctx.ui.rects.get(ctx.ui.status))
            .map_or([x / scale, y / scale], |(content, status)| {
                [content.right as f32 / scale, status.bottom as f32 / scale]
            });
        let (columns, group) = {
            let shared = self.s.views.details.prefs().borrow();
            (shared.prefs.menu_columns(), shared.prefs.group_by)
        };
        self.s
            .menu
            .open_header([x / scale, y / scale], client, &columns, group);
        ctx.changed(true);
    }

    /// `WM_CONTEXTMENU` from the Apps key / Shift+F10 (`lParam == -1`), content
    /// focused: the app menu at the focused item's bottom-left (no selection → the
    /// blank menu at the content centre / Miller column).
    pub(crate) fn keyboard_menu(&mut self, ctx: &mut PaneContext<'_>) -> Option<Popup> {
        if self.overlay_modal() || !Self::menus_enabled(ctx) {
            return None;
        }
        self.finish_marquee(ctx);
        self.hide_tooltip(ctx);
        if self.s.menu.is_open() {
            self.s.menu.close();
            ctx.changed(true);
        }
        let content = ctx.ui.rects.get(ctx.ui.content)?;
        let centre = [
            (content.left + content.right) / 2,
            (content.top + content.bottom) / 2,
        ];
        match self.s.location {
            special::Location::Home => {
                let scale = Self::scale(ctx);
                let card = self.s.home_page.focus?;
                self.s.home_page.ensure_focus();
                let r = self.s.home_page.screen_rect(card);
                let at = [(r[0] * scale) as i32, (r[3] * scale) as i32];
                ctx.changed(true);
                self.home_card_popup(card, at, true)
            }
            special::Location::RecycleBin => self.bin_menu_at(ctx, None, centre, true),
            special::Location::DiskUsage => self.disk_menu(ctx, None, centre),
            special::Location::Folder => {
                let origin = self.folder_origin(ctx, None)?;
                let at = self.keyboard_point(&origin).unwrap_or(centre);
                self.folder_menu(ctx, origin, at, true)
            }
        }
    }
    /// Client px of the keyboard anchor in folder views.
    fn keyboard_point(&mut self, origin: &Origin) -> Option<[i32; 2]> {
        let Origin::Folder { clicked, .. } = origin else {
            return None;
        };
        self.ensure_focus_visible();
        let (body, scroll, cell) = {
            let view = self.s.views.active();
            let m = self.interaction_model();
            let cell = clicked.as_ref().and_then(|(id, _, _)| {
                let position = m.indices.iter().position(|i| i == id)?;
                view.cell_rect(m, position)
            });
            (view.body(), view.scroll_offset(), cell)
        };
        let p = cm::keyboard_anchor(body, scroll, cell);
        Some([p[0].round() as i32, p[1].round() as i32])
    }

    /// Applies the right-click rule at `at` (None = keyboard: the focused item when it
    /// is selected) and captures the target. None = no clear target (loading page…).
    fn folder_origin(
        &mut self,
        ctx: &mut PaneContext<'_>,
        at: Option<(f32, f32)>,
    ) -> Option<Origin> {
        ctx.ui.input.focus(
            &ctx.ui.tree,
            Some(ctx.ui.content),
            ctx.ui.input.keyboard_cues,
        );
        let clicked = match at {
            Some((x, y)) => {
                if self.in_miller() {
                    self.miller_press_column(ctx, [x, y]);
                }
                let view = self.s.views.active();
                let m = self.interaction_model();
                if view.in_body(x, y) {
                    view.item_at(m, x, y).and_then(|i| i.entry())
                } else {
                    None
                }
            }
            None => {
                let m = self.interaction_model();
                m.selection
                    .focus
                    .filter(|f| m.selection.selected.contains(f))
                    .or_else(|| {
                        m.indices
                            .iter()
                            .copied()
                            .find(|i| m.selection.selected.contains(i))
                    })
            }
        };
        {
            let m = self.interaction_model_mut();
            let indices = m.indices.clone();
            match cm::right_select(clicked, &m.selection.selected) {
                cm::RightSelect::Keep => {}
                cm::RightSelect::Only(id) => m.selection.click(&indices, id, false, false),
                cm::RightSelect::Clear => {
                    if at.is_some() {
                        m.selection.selected.clear();
                    }
                }
            }
        }
        if !self.in_miller() {
            self.s.views.active_mut().selection_changed();
        }
        ctx.changed(true);
        let target = self.file_target(ctx)?;
        let m = self.interaction_model();
        let clicked = clicked.and_then(|id| {
            let entry = m.entry(id)?;
            Some((id, m.path_of(id)?, entry.is_dir()))
        });
        let blank = clicked.is_none() || target.items.is_empty();
        Some(Origin::Folder {
            blank,
            only_folders: target.items.iter().all(|item| item.is_dir),
            items: if blank { vec![] } else { target.paths() },
            clicked: if blank { None } else { clicked },
            folder: target.folder,
        })
    }
    fn folder_menu(
        &mut self,
        ctx: &mut PaneContext<'_>,
        origin: Origin,
        at: [i32; 2],
        keyboard: bool,
    ) -> Option<Popup> {
        let Origin::Folder {
            blank,
            items,
            clicked,
            folder,
            ..
        } = &origin
        else {
            return None;
        };
        let strings = self.s.model.strings;
        let can_rename = items.len() < 2 || self.can_rename_selection();
        if oriel_core::location::VirtualLocation::from_path(folder).is_some() {
            let nodes = if oriel_fs::route::write_gate(folder).is_ok() {
                with_rename_state(cm::remote_menu(strings, *blank), can_rename)
            } else {
                cm::provider_menu(strings, *blank)
            };
            #[cfg(not(feature = "release"))]
            if self.w.test_hook.is_some() {
                let items = nodes
                    .iter()
                    .filter_map(|n| match n {
                        Node::Item { cmd, .. } => Some(format!("{cmd:?}")),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join(",");
                record(
                    ctx.diag,
                    "vfs_menu",
                    &[("items", &items), ("blank", &blank.to_string())],
                );
            }
            return Some(self.popup(nodes, at, origin, "provider", keyboard));
        }
        let has_folder = !self.s.has_no_folder();
        let paste = has_folder && self.clipboard_can_paste();
        let mut probe = None;
        let (mut nodes, kind) = if *blank {
            if has_folder && self.w.menus.entries.is_none() {
                self.w
                    .menus
                    .request_shellnew(false, Self::menu_icon_px(ctx));
            }
            let entries = self.w.menus.new_entries();
            let group = self.s.model.group_by();
            let info = cm::BlankInfo {
                view: self.s.views.mode,
                sort: self.s.model.effective_order(),
                group,
                paste,
                has_folder,
                shellnew: match &entries {
                    _ if !has_folder => cm::ShellNewState::Disabled,
                    Some(e) => cm::ShellNewState::Loaded(e),
                    None => cm::ShellNewState::Loading,
                },
            };
            let nodes = cm::blank_menu(strings, &info);
            let here = matches!(&origin, Origin::Folder { folder, .. }
                if !self.s.search.active() && super::disk_view::local(folder));
            let nodes = if here {
                cm::with_disk_usage(nodes, strings)
            } else {
                nodes
            };
            (nodes, "blank")
        } else {
            let (_, path, dir) = clicked.clone()?;
            let info = cm::ItemInfo {
                local: items.iter().all(|p| oriel_fs::archive::local_item(p)),
                extract: if items.len() == 1 {
                    oriel_fs::archive::local_archive(&path, dir)
                } else {
                    self.toolbar_target().is_some_and(|t| t.all_archives())
                },
                dir,
                ext: ext_of(&path),
                count: items.len(),
                paste,
                tag: None,
            };
            let disk = dir && items.len() == 1 && super::disk_view::local(&path);
            let pinned =
                (dir && path.is_absolute()).then(|| crate::window::favorites::contains(&path));
            let nodes = if ctx.first_frame
                && ctx.settings.folder_tags_enabled()
                && oriel_core::tags::path_key(&path).is_some()
                && crate::window::tags::running()
            {
                probe = Some((info, path, pinned, disk));
                Vec::new()
            } else if disk {
                cm::with_disk_usage(info.menu(strings, pinned), strings)
            } else {
                with_rename_state(info.menu(strings, pinned), can_rename)
            };
            (nodes, if dir { "folder" } else { "file" })
        };
        if self.s.search.active() && !blank {
            nodes.insert(
                0,
                cm::Node::Item {
                    cmd: cm::Cmd::OpenContainingFolder,
                    label: strings.open_containing_folder().into(),
                    key: None,
                    shortcut: None,
                    glyph: Some(0xED53),
                    icon: None,
                    enabled: true,
                    check: cm::Check::None,
                },
            );
        }
        let copilot = ctx.settings.get_bool("ShowCopilotMenu").unwrap_or(false);
        let nodes = cm::with_copilot(nodes, copilot, strings);
        let mut popup = self.popup(nodes, at, origin, kind, keyboard);
        if let Some((mut info, path, pinned, disk)) = probe {
            crate::window::tags::request_menu(
                ctx.hwnd,
                self.s.id,
                self.s.model.listing_generation,
                move |s| {
                    info.tag = oriel_core::tags::is_taggable(&path).then(|| s.get_tag(&path));
                    let nodes = with_rename_state(info.menu(strings, pinned), can_rename);
                    popup.nodes.extend(if disk {
                        cm::with_disk_usage(nodes, strings)
                    } else {
                        nodes
                    });
                    popup
                },
            );
            None
        } else {
            Some(popup)
        }
    }
    /// Home card or Recent heading, in DIP.
    fn home_menu(
        &mut self,
        ctx: &mut PaneContext<'_>,
        x: f32,
        y: f32,
        at: [i32; 2],
        keyboard: bool,
    ) -> Option<Popup> {
        if self.s.home_page.hit_recent_heading(x, y) {
            return Some(self.popup(
                cm::recent_heading_menu(self.s.model.strings),
                at,
                Origin::Recent {
                    path: None,
                    is_folder: false,
                },
                "recent_heading",
                keyboard,
            ));
        }
        let index = self.s.home_page.hit(x, y)?;
        self.s.home.cancel_recent();
        self.s.home_page.focus = Some(index);
        ctx.ui.input.focus(
            &ctx.ui.tree,
            Some(ctx.ui.content),
            ctx.ui.input.keyboard_cues,
        );
        ctx.changed(true);
        self.home_card_popup(index, at, keyboard)
    }

    pub(crate) fn home_card_popup(
        &self,
        index: usize,
        at: [i32; 2],
        keyboard: bool,
    ) -> Option<Popup> {
        let card = self.s.home_page.cards.get(index)?;
        let path = card.path.clone();
        Some(match card.drive() {
            Some(d) => self.drive_popup_for(
                d,
                path,
                at,
                card.section() == home_page::SectionKind::Cloud,
                keyboard,
            ),
            None if card.section() == home_page::SectionKind::Recent => self.popup(
                if card.is_dir() {
                    let nodes = cm::recent_menu(
                        self.s.model.strings,
                        crate::window::favorites::contains(&path),
                        keyboard,
                    );
                    self.disk_nodes(nodes, &path)
                } else {
                    cm::recent_file_menu(self.s.model.strings, keyboard)
                },
                at,
                Origin::Recent {
                    path: Some(path),
                    is_folder: card.is_dir(),
                },
                "recent",
                keyboard,
            ),
            None => self.favorite_popup(path, at, keyboard, false),
        })
    }
    pub(crate) fn favorite_popup(
        &self,
        path: PathBuf,
        at: [i32; 2],
        keyboard: bool,
        child: bool,
    ) -> Popup {
        let nodes = cm::favorite_menu(
            self.s.model.strings,
            !child || crate::window::favorites::contains(&path),
            child,
        );
        self.popup(
            self.disk_nodes(nodes, &path),
            at,
            Origin::Favorite { path },
            "favorite",
            keyboard,
        )
    }
    pub(crate) fn drive_popup(
        &self,
        _ctx: &PaneContext<'_>,
        drive: &DriveInfo,
        at: [i32; 2],
        cloud: bool,
    ) -> Popup {
        self.drive_popup_for(drive, drive.root.clone(), at, cloud, false)
    }
    fn disk_nodes(&self, nodes: Vec<Node>, path: &Path) -> Vec<Node> {
        if super::disk_view::local(path) {
            cm::with_disk_usage(nodes, self.s.model.strings)
        } else {
            nodes
        }
    }
    fn drive_popup_for(
        &self,
        drive: &DriveInfo,
        path: PathBuf,
        at: [i32; 2],
        cloud: bool,
        keyboard: bool,
    ) -> Popup {
        let strings = self.s.model.strings;
        let capacity = (drive.kind != DriveKind::Other && drive.total.unwrap_or(0) > 0)
            .then(|| home_page::size_text(drive, strings))
            .flatten();
        let nodes = cm::drive_menu(strings, drive.kind, cloud, capacity);
        self.popup(
            if drive.kind == DriveKind::Network {
                nodes
            } else {
                self.disk_nodes(nodes, &path)
            },
            at,
            Origin::Drive {
                path,
                letter: drive.letter,
            },
            "drive",
            keyboard,
        )
    }
    /// Recycle Bin menu (04 §回收站 右键菜单) at a physical client point (None =
    /// keyboard: the current selection).
    fn bin_menu_at(
        &mut self,
        ctx: &mut PaneContext<'_>,
        point: Option<(f32, f32)>,
        at: [i32; 2],
        keyboard: bool,
    ) -> Option<Popup> {
        self.s.bin.message = None;
        if let Some((x, y)) = point {
            let scale = Self::scale(ctx);
            if !self.bin_select_for_menu(x / scale, y / scale) {
                return None;
            }
        }
        ctx.ui.input.focus(
            &ctx.ui.tree,
            Some(ctx.ui.content),
            ctx.ui.input.keyboard_cues,
        );
        ctx.changed(true);
        let nodes = cm::bin_menu(
            self.s.model.strings,
            self.s.recycle.selection.selected.len(),
            self.s.recycle.items.is_empty(),
        );
        Some(self.popup(nodes, at, Origin::Bin, "bin", keyboard))
    }

    /// Runs the command chosen in an app menu (None = closed without a choice).
    pub(crate) fn menu_command(
        &mut self,
        ctx: &mut PaneContext<'_>,
        origin: Origin,
        point: [i32; 2],
        cmd: Option<Cmd>,
    ) {
        let Some(cmd) = cmd else {
            return;
        };
        record(
            ctx.diag,
            "context_menu_command",
            &[("cmd", &format!("{cmd:?}"))],
        );
        if cmd == Cmd::DiskUsage {
            let path = match origin {
                Origin::Folder {
                    blank: true,
                    folder,
                    ..
                } => Some(folder),
                Origin::Folder { clicked, .. } => clicked.map(|(_, path, _)| path),
                Origin::Drive { path, .. } | Origin::Favorite { path } => Some(path),
                Origin::Recent { path, .. } => path,
                Origin::Toolbar { .. } | Origin::Bin | Origin::Disk { .. } => None,
            };
            if let Some(path) = path {
                self.open_disk_tab(path);
            }
            return;
        }
        match origin {
            Origin::Disk { folder, row } => self.disk_run(ctx, folder, *row, cmd, false),
            Origin::Bin => {
                if let Cmd::Bin(action) = cmd {
                    self.bin_action(ctx, action);
                }
            }
            Origin::Drive { path, letter } => self.drive_command(ctx, &path, letter, cmd),
            Origin::Favorite { path } if cmd == Cmd::Open => self.open_favorite(path, false),
            Origin::Favorite { path } => self.place_command(ctx, &path, cmd),
            Origin::Recent { path, .. } => match (cmd, path) {
                (Cmd::ClearRecent, _) => self.forget_recent(ctx, None),
                (Cmd::RemoveRecent, Some(path)) => self.forget_recent(ctx, Some(&path)),
                (Cmd::Open, Some(path)) => self.check_home_folder(path, false, true),
                (Cmd::OpenContainingFolder, Some(path)) => {
                    use std::os::windows::ffi::OsStrExt;
                    if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
                        let child = name.encode_wide().collect::<Vec<_>>();
                        self.request_folder(ctx, parent.to_owned(), Some(child.clone()));
                        // Returning to the folder underneath Home needs no new listing.
                        if self.s.navigation.loading.is_none() && self.s.model.root == parent {
                            self.focus_child(&child);
                        }
                    }
                }
                (cmd, Some(path)) => self.place_command(ctx, &path, cmd),
                (_, None) => {}
            },
            origin @ Origin::Folder { .. } => self.folder_command(ctx, origin, point, cmd),
            Origin::Toolbar { pane, folder } if pane == self.s.id => match cmd {
                Cmd::View(mode) => self.switch_view(ctx, mode, "toolbar"),
                Cmd::DownloadHistory => crate::window::downloads::open(ctx.hwnd),
                Cmd::OpenActionLog => self.open_action_log(ctx),
                Cmd::NewFolder if !self.s.has_no_folder() => {
                    if let Some(folder) = folder {
                        self.new_folder_at(ctx, folder);
                    }
                }
                Cmd::NewFile(index) if !self.s.has_no_folder() => {
                    if let Some(folder) = folder {
                        self.new_shell_file(ctx, &folder, index);
                    }
                }
                _ => self.sort_or_group(ctx, cmd),
            },
            Origin::Toolbar { .. } => {}
        }
    }
    /// Explorer with these items selected (Quick Look export toast, PR-29).
    pub(crate) fn reveal_paths(&mut self, paths: Vec<PathBuf>) {
        self.run_shell(Action::Reveal(paths), ActionKind::Other);
    }
    fn run_shell(&mut self, action: Action, kind: ActionKind) {
        let kind = match &action {
            Action::OpenWith(path)
                if oriel_core::location::local_zip_root(path, false).is_some() =>
            {
                ActionKind::ArchiveOpenWith
            }
            _ => kind,
        };
        if matches!(&action, Action::Reveal(_))
            || matches!(kind, ActionKind::ArchiveOpenWith)
            || matches!(&action, Action::Launch { file, .. } if file.eq_ignore_ascii_case("explorer.exe"))
        {
            crate::window::explorer::allow_explicit_explorer();
        }
        let id = self.w.menus.id();
        self.w.menus.actions.insert(id, kind);
        self.w.menus.shell().run(id, action);
    }
    /// Quick Look actions that leave the window (08 §9.5) on its current item.
    pub(crate) fn quick_look_command(
        &mut self,
        ctx: &mut PaneContext<'_>,
        command: QuickLookCommand,
        path: &Path,
        folder: bool,
    ) {
        match command {
            QuickLookCommand::ExtractHere | QuickLookCommand::ExtractToFolder
                if oriel_fs::archive::local_archive(path, folder) =>
            {
                self.extract_paths(
                    ctx,
                    vec![path.to_owned()],
                    matches!(command, QuickLookCommand::ExtractToFolder),
                    None,
                )
            }
            QuickLookCommand::ExtractHere | QuickLookCommand::ExtractToFolder => (),
            QuickLookCommand::Open if folder => {
                self.request_folder(ctx, path.to_path_buf(), None);
            }
            QuickLookCommand::Open => {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                // Quick Look promises the system default, even for browsable archives.
                if oriel_core::location::local_zip_root(path, false).is_some() {
                    super::shell::note_recent_file(ctx.store, path);
                    self.shell_open(ctx, name, path.to_path_buf());
                } else {
                    self.open_file(ctx, name, path.to_path_buf());
                }
            }
            QuickLookCommand::OpenWith => {
                self.run_shell(Action::OpenWith(path.to_path_buf()), ActionKind::Other)
            }
            QuickLookCommand::Properties => {
                if let Some(loc) = oriel_core::location::archive_location(path) {
                    self.archive_properties(ctx, loc);
                    return;
                }
                if let Err(e) =
                    oriel_shell::fileops::properties(ctx.hwnd.0 as isize, &[path.to_path_buf()])
                {
                    error(ctx.diag, &format!("properties: {e}"));
                }
            }
            QuickLookCommand::NewTab => self.open_path_tab(path.to_path_buf()),
            QuickLookCommand::Terminal => self.open_terminal(ctx, path),
        }
        ctx.changed(true);
    }
    fn copy_plain_paths(&mut self, ctx: &mut PaneContext<'_>, paths: &[PathBuf]) {
        if paths.is_empty() {
            return;
        }
        let text = paths
            .iter()
            .map(|path| text_of_path(path))
            .collect::<Vec<_>>()
            .join("\r\n");
        let strings = self.s.model.strings;
        match oriel_shell::clipboard::set_text(ctx.hwnd.0 as isize, &text) {
            Ok(_) => {
                self.clip_forget();
                self.toast(
                    ctx,
                    strings.plain_path_copied(),
                    toast::ToastKind::Success,
                    Some(Duration::from_millis(2000)),
                );
            }
            Err(e) => {
                error(ctx.diag, &format!("copy path: {e}"));
                self.toast(
                    ctx,
                    strings.clipboard_failed(),
                    toast::ToastKind::Error,
                    None,
                );
            }
        }
    }
    fn open_terminal(&mut self, ctx: &mut PaneContext<'_>, folder: &Path) {
        if oriel_core::location::VirtualLocation::from_path(folder).is_some() {
            return;
        }
        let terminal = Terminal::from_setting(ctx.settings.string_value("DefaultTerminal"));
        let program = terminal.program();
        record(ctx.diag, "open_terminal", &[("program", program)]);
        self.run_shell(
            terminal.open_in(folder),
            ActionKind::Terminal(program.into()),
        );
    }
    /// Ctrl+` / Ctrl+': terminal in the focused folder / Miller column (09 table).
    pub(crate) fn terminal_command(&mut self, ctx: &mut PaneContext<'_>) {
        if let Some(folder) = self.terminal_folder(ctx) {
            self.open_terminal(ctx, &folder);
        }
    }
    /// None on a page that is not a folder: the terminal would open in some other place.
    pub(super) fn terminal_folder(&self, ctx: &PaneContext<'_>) -> Option<PathBuf> {
        let target = self.file_target(ctx)?;
        (!self.s.has_no_folder()).then_some(target.folder)
    }
    /// Commands on a single place (favorite cards; shared with drives).
    pub(crate) fn place_command(&mut self, ctx: &mut PaneContext<'_>, path: &Path, cmd: Cmd) {
        match cmd {
            Cmd::Favorite(pin) => crate::window::favorites::edit(path.to_path_buf(), pin),
            Cmd::OpenInNewTab => self.open_path_tab(path.to_path_buf()),
            Cmd::Open => self.request_folder(ctx, path.to_path_buf(), None),
            Cmd::CopyPath => self.copy_plain_paths(ctx, &[path.to_path_buf()]),
            Cmd::OpenInExplorer => self.run_shell(
                Action::Launch {
                    file: "explorer.exe".into(),
                    params: format!("\"{}\"", path.display()),
                    dir: None,
                    require_dir: false,
                    as_admin: false,
                },
                ActionKind::Other,
            ),
            Cmd::Properties => {
                if let Err(e) =
                    oriel_shell::fileops::properties(ctx.hwnd.0 as isize, &[path.to_path_buf()])
                {
                    error(ctx.diag, &format!("properties: {e}"));
                }
            }
            _ => {}
        }
    }
    pub(crate) fn eject_drive(&mut self, path: PathBuf) {
        self.run_shell(
            Action::Verb {
                path,
                verb: "eject".into(),
            },
            ActionKind::Other,
        );
    }
    fn drive_command(&mut self, ctx: &mut PaneContext<'_>, path: &Path, letter: char, cmd: Cmd) {
        match cmd {
            Cmd::Eject => {
                if !crate::window::downloads::eject(letter, ctx.hwnd) {
                    self.eject_drive(path.to_owned());
                }
            }
            Cmd::Format => self.run_shell(Action::Format(letter), ActionKind::Other),
            Cmd::DiskCleanup => self.run_shell(
                Action::Launch {
                    file: "cleanmgr.exe".into(),
                    params: format!("/d {letter}:"),
                    dir: None,
                    require_dir: false,
                    as_admin: false,
                },
                ActionKind::Other,
            ),
            Cmd::Disconnect => {
                self.run_shell(Action::Disconnect(format!("{letter}:")), ActionKind::Other)
            }
            other => self.place_command(ctx, path, other),
        }
    }
    fn folder_command(
        &mut self,
        ctx: &mut PaneContext<'_>,
        origin: Origin,
        point: [i32; 2],
        cmd: Cmd,
    ) {
        let Origin::Folder {
            items,
            clicked,
            folder,
            ..
        } = &origin
        else {
            return;
        };
        if matches!(
            cmd,
            Cmd::Cut | Cmd::Paste | Cmd::NewFolder | Cmd::NewFile(_) | Cmd::Delete | Cmd::Rename
        ) && self.refuse_write(ctx, Some(folder))
        {
            return;
        }
        // Edit commands re-capture the target: it is still the focused column /
        // folder and the selection set when the menu opened.
        ctx.ui.input.focus(
            &ctx.ui.tree,
            Some(ctx.ui.content),
            ctx.ui.input.keyboard_cues,
        );
        let run = |p: &mut Self, ctx: &mut PaneContext<'_>, c: Command| p.execute(ctx, &c, false);
        match cmd {
            Cmd::ColorTag(c) => crate::window::tags::set_tags(ctx.hwnd, items.clone(), c),
            Cmd::Favorite(pin) => {
                if let Some((_, path, true)) = clicked {
                    crate::window::favorites::edit(path.clone(), pin);
                }
            }
            Cmd::OpenInNewTab => self.open_selected_tabs(ctx),
            Cmd::OpenContainingFolder => {
                if let Some((_, path, _)) = clicked {
                    if let Some(parent) = path.parent() {
                        self.open_path_tab(parent.to_path_buf());
                    }
                }
            }
            Cmd::Open => self.open_items(ctx, items, clicked.as_ref()),
            Cmd::OpenWith => {
                if let Some((_, path, _)) = clicked {
                    self.run_shell(Action::OpenWith(path.clone()), ActionKind::Other);
                }
            }
            Cmd::Copilot => self.run_shell(
                Action::Launch {
                    file: "ms-copilot:".into(),
                    params: String::new(),
                    dir: None,
                    require_dir: false,
                    as_admin: false,
                },
                ActionKind::Other,
            ),
            Cmd::RunAsAdmin => {
                if let Some((_, path, _)) = clicked {
                    self.run_shell(Action::RunAsAdmin(path.clone()), ActionKind::Other);
                }
            }
            Cmd::Cut => run(self, ctx, Command::Cut),
            Cmd::Copy => run(self, ctx, Command::Copy),
            Cmd::Paste => run(self, ctx, Command::Paste),
            Cmd::Delete => run(self, ctx, Command::Delete),
            Cmd::Rename => run(self, ctx, Command::Rename),
            Cmd::CopyPath => self.copy_plain_paths(ctx, items),
            Cmd::OpenInExplorer => self.run_shell(Action::Reveal(items.clone()), ActionKind::Other),
            Cmd::Properties => run(self, ctx, Command::Properties),
            Cmd::ShellMenu => self.open_shell_menu(ctx, &origin, point, false),
            Cmd::OpenTerminal => match clicked {
                Some((_, path, true)) => self.open_terminal(ctx, path),
                _ if self.s.has_no_folder() => {}
                _ => self.open_terminal(ctx, folder),
            },
            Cmd::CompressToZip => self.compress_paths(ctx, items.clone()),
            Cmd::ExtractHere | Cmd::ExtractToFolder => {
                self.extract_paths(ctx, items.clone(), cmd == Cmd::ExtractToFolder, None)
            }
            Cmd::NewFolder => run(self, ctx, Command::NewFolder),
            Cmd::NewFile(i) if !self.s.has_no_folder() => self.new_shell_file(ctx, folder, i),
            Cmd::View(mode) => self.switch_view(ctx, mode, "context_menu"),
            Cmd::Sort(_) | Cmd::Direction(_) | Cmd::Group(_) => self.sort_or_group(ctx, cmd),
            Cmd::SelectAll => {
                let _ = self.browse_key(
                    ctx,
                    KeyChord {
                        ctrl: true,
                        alt: false,
                        shift: false,
                        vk: 0x41,
                    },
                );
            }
            Cmd::SelectNone => run(self, ctx, Command::SelectNone),
            Cmd::InvertSelection => run(self, ctx, Command::InvertSelection),
            Cmd::Refresh => run(self, ctx, Command::Refresh),
            Cmd::Undo => run(self, ctx, Command::Undo),
            _ => {}
        }
        ctx.changed(true);
    }
    /// 打开: one item like Enter; several: every file with its default app, else
    /// the first folder.
    fn open_items(
        &mut self,
        ctx: &mut PaneContext<'_>,
        items: &[PathBuf],
        clicked: Option<&(u32, PathBuf, bool)>,
    ) {
        if items.len() <= 1 {
            if let Some((id, path, dir)) = clicked {
                let id = *id;
                if self.category().is_some() {
                    if *dir {
                        self.request_folder(ctx, path.clone(), None);
                    } else {
                        let name = path
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned();
                        self.open_file(ctx, name, path.clone());
                    }
                } else if self.in_miller() && !self.s.search.active() {
                    if let Some(zip) = oriel_core::location::local_zip_root(path, *dir) {
                        if let Some(parent) = path.parent() {
                            super::shell::note_recent_file(ctx.store, path);
                            self.miller_open_archive(ctx, parent.to_owned(), zip);
                        }
                    } else {
                        self.miller_activate_row(ctx, id, miller::Activation::Open);
                    }
                } else {
                    self.open_row(ctx, id);
                }
            }
            return;
        }
        // The popup captured real listing rows. Their metadata is already resident,
        // including virtual category rows whose basename can occur in several folders.
        let model = self.interaction_model();
        let selected_files: std::collections::HashSet<_> = model
            .selection
            .selected
            .iter()
            .filter(|&&id| model.entry(id).is_some_and(|e| !e.is_dir()))
            .filter_map(|&id| model.path_of(id))
            .collect();
        let files: Vec<_> = items
            .iter()
            .filter(|p| selected_files.contains(*p))
            .collect();
        if files.is_empty() {
            if let Some(first) = items.first() {
                self.request_folder(ctx, first.clone(), None);
            }
            return;
        }
        for f in files {
            let name = f
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            self.open_file(ctx, name, f.clone());
        }
    }
    fn sort_or_group(&mut self, ctx: &mut PaneContext<'_>, cmd: Cmd) {
        let mut order = self.s.model.effective_order();
        match cmd {
            Cmd::Sort(column) => order.column = column,
            Cmd::Direction(direction) => order.direction = direction,
            Cmd::Group(group) => {
                self.menu_action(ctx, menu::MenuAction::GroupBy(group));
                return;
            }
            _ => return,
        }
        self.apply_user_sort(ctx, super::view_ops::UserSort::Order(order));
    }
    /// 新建 ▸ ShellNew entry: `{显示名} (2){ext}` naming, undoable job, then select +
    /// rename like a new folder. Command-type entries run and select nothing.
    pub(super) fn new_shell_file(
        &mut self,
        ctx: &mut PaneContext<'_>,
        folder: &Path,
        index: usize,
    ) {
        if self.refuse_write(ctx, Some(folder)) {
            return;
        }
        let Some(entry) = self
            .w
            .menus
            .entries
            .as_ref()
            .and_then(|e| e.get(index))
            .cloned()
        else {
            return;
        };
        let command = matches!(entry.template, Template::Command(_));
        let generation = self.interaction_model().listing_generation;
        if let Some(job) = self.start_job(
            ctx,
            oriel_ops::jobs::JobSpec::NewFile {
                parent: folder.to_path_buf(),
                template: job_template(&entry.template),
                display_name: entry_name(&entry),
                ext: entry.ext.clone(),
            },
        ) {
            if !command {
                self.w.edit.after_job.insert(
                    job,
                    edit_ops::PendingSelect {
                        pane: self.s.id,
                        folder: folder.to_path_buf(),
                        want: edit_ops::Want::Path {
                            path: PathBuf::new(),
                            rename: true,
                        },
                        generation,
                        deadline: Instant::now() + Duration::from_secs(10),
                    },
                );
            }
        }
    }

    /// The native Shell menu for an origin at a client point (keyboard → the item).
    pub(crate) fn open_shell_menu(
        &mut self,
        ctx: &mut PaneContext<'_>,
        origin: &Origin,
        at: [i32; 2],
        extended: bool,
    ) {
        let Origin::Folder {
            blank,
            items,
            clicked,
            folder,
            ..
        } = origin
        else {
            return;
        };
        if oriel_core::location::VirtualLocation::from_path(folder).is_some() {
            return;
        }
        let items = shell_items(items, clicked.as_ref().map(|c| c.1.as_path()));
        let background = (!self.s.has_no_folder()).then_some(folder.as_path());
        let Some(target) = shell_target(*blank, background, items) else {
            return;
        };
        if self.is_loading_shell_menu(&target, extended) {
            self.show_loading_notice(ctx);
            return;
        }
        self.give_up_loading_shell_menu(ctx);
        let point = platform::client_to_screen(ctx.hwnd, at);
        let id = self.w.menus.id();
        let pending_items = match &target {
            ShellTarget::Items(i) => i.clone(),
            ShellTarget::Background(_) => vec![],
        };
        let archive = pending_items.first().is_some_and(|first| {
            let model = self.interaction_model();
            model.selected_items().any(|id| {
                model.entry(id).is_some_and(|e| !e.is_dir())
                    && model.path_of(id).is_some_and(|path| {
                        path.parent() == first.parent()
                            && oriel_core::location::local_zip_root(&path, false).is_some()
                    })
            })
        });
        self.w.menus.pending.insert(
            id,
            ShellPending {
                pane: self.s.id,
                folder: folder.clone(),
                items: pending_items,
                extended,
                build: None,
            },
        );
        self.w.menus.loading = Some(LoadingMenu {
            id,
            target: target.clone(),
            extended,
        });
        platform::set_timer(
            ctx.hwnd,
            TIMER_SHELL_MENU_NOTICE,
            loading::NOTICE_AFTER.as_millis() as u32,
        );
        record(
            ctx.diag,
            "context_menu_shell_request",
            &[("id", &id.to_string()), ("extended", &extended.to_string())],
        );
        #[cfg(not(feature = "release"))]
        let pick = self.w.menus.test_shell_pick.take();
        #[cfg(feature = "release")]
        let pick = None;
        self.w.menus.shell().show(Request {
            id,
            target,
            point: (point[0], point[1]),
            extended,
            can_rename: true,
            return_focus: None,
            requested: Instant::now(),
            pick,
            before_invoke: archive.then_some(crate::window::explorer::allow_explicit_explorer),
        });
    }

    pub(crate) fn waits_for_shell_menu(&self) -> bool {
        self.w.menus.loading.is_some()
    }

    fn is_loading_shell_menu(&self, target: &ShellTarget, extended: bool) -> bool {
        let loading = self.w.menus.loading.as_ref();
        loading.is_some_and(|menu| menu.is_for(target, extended))
    }

    fn show_loading_notice(&mut self, ctx: &mut PaneContext<'_>) {
        let text = self.s.model.strings.shell_menu_loading();
        // It leaves with the menu; the time limit is only a safeguard.
        let limit = Duration::from_secs(120);
        self.toast(ctx, text, toast::ToastKind::Info, Some(limit));
    }

    /// The menu is taking long: say so, or the right click looks ignored.
    pub(crate) fn shell_menu_notice_tick(&mut self, ctx: &mut PaneContext<'_>) {
        platform::kill_timer(ctx.hwnd, TIMER_SHELL_MENU_NOTICE);
        if self.waits_for_shell_menu() {
            self.show_loading_notice(ctx);
        }
    }

    fn stop_waiting_for_shell_menu(&mut self, ctx: &mut PaneContext<'_>) {
        self.w.menus.loading = None;
        platform::kill_timer(ctx.hwnd, TIMER_SHELL_MENU_NOTICE);
        let notice = self.s.model.strings.shell_menu_loading();
        if self.w.ops.toast.dismiss(notice, Instant::now()) {
            self.schedule_feedback(ctx);
            ctx.changed(true);
        }
    }

    /// Windows cannot be stopped from building the menu, but it will not appear.
    pub(crate) fn give_up_loading_shell_menu(&mut self, ctx: &mut PaneContext<'_>) {
        if self.waits_for_shell_menu() {
            self.cancel_shell_menus();
            self.stop_waiting_for_shell_menu(ctx);
        }
    }

    /// False for a menu that a later request has already replaced.
    fn shell_menu_arrived(&mut self, ctx: &mut PaneContext<'_>, id: u64) -> bool {
        let loading = self.w.menus.loading.as_ref();
        let expected = loading.is_some_and(|menu| menu.id == id);
        if expected {
            self.stop_waiting_for_shell_menu(ctx);
        }
        expected
    }

    /// `WM_APP+36`: Shell menu / action results.
    pub(crate) fn poll_shell_menus(&mut self, ctx: &mut PaneContext<'_>) {
        self.w.menus.shell_wake.clear();
        let events = match &self.w.menus.shell {
            Some(s) => s.take_events(),
            None => return,
        };
        let strings = self.s.model.strings;
        for event in events {
            match event {
                Event::Shown {
                    id,
                    elapsed,
                    build,
                    warm,
                } => {
                    self.shell_menu_arrived(ctx, id);
                    if let Some(pending) = self.w.menus.pending.get_mut(&id) {
                        pending.build = Some(build);
                    }
                    let extended = self.w.menus.pending.get(&id).is_some_and(|p| p.extended);
                    let target = match self.w.menus.pending.get(&id) {
                        Some(p) if p.items.is_empty() => "background".to_string(),
                        Some(p) => format!("items:{}", p.items.len()),
                        None => String::new(),
                    };
                    record(
                        ctx.diag,
                        "context_menu_shell",
                        &[
                            ("ms", &format!("{:.3}", elapsed.as_secs_f64() * 1000.0)),
                            ("build_ms", &format!("{:.3}", build.as_secs_f64() * 1000.0)),
                            ("warm", &warm.to_string()),
                            ("extended", &extended.to_string()),
                            ("target", &target),
                        ],
                    );
                }
                Event::Closed { id, outcome } => {
                    let expected = self.shell_menu_arrived(ctx, id);
                    let pending = self.w.menus.pending.remove(&id);
                    record(
                        ctx.diag,
                        "context_menu_shell_closed",
                        &[("outcome", &format!("{outcome:?}"))],
                    );
                    // The first Shell menu the user opened has closed: now warm the
                    // handlers of the other item kinds in the background. Never
                    // automatically at startup — an automatic pre-warm intermittently
                    // hung inside a third-party extension (m4.5-notes, open issue).
                    let prewarm = !self.w.menus.shell_prewarmed
                        && !matches!(outcome, Outcome::Busy | Outcome::Failed(_))
                        && loading::may_prewarm(pending.as_ref().and_then(|p| p.build));
                    match outcome {
                        Outcome::Busy if expected => {
                            self.toast(ctx, strings.shell_menu_busy(), toast::ToastKind::Info, None)
                        }
                        Outcome::Failed(e) => {
                            error(ctx.diag, &format!("Shell menu: {e}"));
                            self.toast(
                                ctx,
                                strings.shell_menu_failed(),
                                toast::ToastKind::Error,
                                None,
                            );
                        }
                        Outcome::Rename => {
                            // The Shell's rename verb → our F2 editor on that item.
                            if let Some(p) = pending.as_ref().filter(|p| p.items.len() == 1) {
                                self.w
                                    .outbox
                                    .push(crate::workspace::route::PaneTask::Rename(p.pane));
                            }
                        }
                        Outcome::Invoked(_) => {
                            if let Some(p) = pending {
                                self.w
                                    .outbox
                                    .push(crate::workspace::route::PaneTask::Refresh(vec![
                                        p.folder,
                                    ]));
                            }
                        }
                        Outcome::Busy | Outcome::Cancelled => {}
                    }
                    if prewarm {
                        self.w.menus.shell_prewarmed = true;
                        self.prewarm_shell(ctx);
                    }
                }
                Event::Prewarmed {
                    elapsed,
                    menus,
                    error: e,
                } => {
                    record(
                        ctx.diag,
                        "shell_menu_prewarm",
                        &[
                            ("ms", &format!("{:.3}", elapsed.as_secs_f64() * 1000.0)),
                            ("menus", &menus.to_string()),
                            ("error", e.as_deref().unwrap_or("")),
                        ],
                    );
                }
                Event::Action { id, result } => {
                    let kind = self.w.menus.actions.remove(&id);
                    // The user may spend longer than the exemption in the chooser.
                    if matches!(kind, Some(ActionKind::ArchiveOpenWith)) && result.is_ok() {
                        crate::window::explorer::allow_explicit_explorer();
                    }
                    if let Err(e) = result {
                        error(ctx.diag, &format!("Shell action: {e}"));
                        let text = match kind {
                            Some(ActionKind::Terminal(program)) => {
                                strings.terminal_failed(&program)
                            }
                            _ => strings.shell_action_failed(&e),
                        };
                        self.toast(ctx, text, toast::ToastKind::Error, None);
                    }
                }
            }
        }
        ctx.changed(true);
    }
    /// `WM_APP+37`: ShellNew scan results. Returns true when entries arrived.
    pub(crate) fn poll_shellnew(&mut self, _ctx: &mut PaneContext<'_>) -> bool {
        self.w.menus.shellnew_wake.clear();
        let Some(service) = &self.w.menus.shellnew else {
            return false;
        };
        let mut got = false;
        for scanned in service.take_events() {
            self.w.menus.entries = Some(scanned.entries);
            self.w.menus.icons = scanned.icons;
            got = true;
        }
        got
    }
    /// The 新建 submenu opened: rescan in the background (new software next time).
    pub(crate) fn shellnew_opened(&mut self, ctx: &mut PaneContext<'_>) {
        if self.w.menus.entries.is_some() {
            self.w.menus.request_shellnew(true, Self::menu_icon_px(ctx));
        }
    }
    /// After the first list frame: arm the idle ShellNew scan (never before).
    pub(crate) fn arm_prewarm(&mut self, ctx: &mut PaneContext<'_>) {
        if !self.w.menus.prewarm_armed {
            self.w.menus.prewarm_armed = true;
            platform::set_timer(ctx.hwnd, TIMER_PREWARM, PREWARM_DELAY_MS);
        }
    }
    /// Timer 21: the ShellNew scan at idle (the Shell-menu pre-warm waits for the
    /// first user-opened Shell menu, see `prewarm_shell`).
    pub(crate) fn prewarm_tick(&mut self, ctx: &mut PaneContext<'_>) {
        platform::kill_timer(ctx.hwnd, TIMER_PREWARM);
        if ctx.closing {
            return;
        }
        if self.w.menus.entries.is_none() {
            self.w
                .menus
                .request_shellnew(false, Self::menu_icon_px(ctx));
        }
    }
    /// After the first Shell menu closed: build and discard the Shell menu of one
    /// folder and one file of the current folder at low priority (loads the common
    /// handlers). Skipped on Home / bin / log page / when there are none.
    fn prewarm_shell(&mut self, ctx: &mut PaneContext<'_>) {
        if ctx.closing {
            return;
        }
        if self.s.location != special::Location::Folder {
            return;
        }
        let m = &self.s.model;
        if oriel_core::location::VirtualLocation::from_path(&m.root).is_some() {
            return;
        }
        let mut folder = None;
        let mut file = None;
        for &id in &m.indices {
            let Some(entry) = m.entry(id) else { continue };
            if entry.is_dir() {
                folder = folder.or_else(|| m.path_of(id));
            } else {
                file = file.or_else(|| m.path_of(id));
            }
            if folder.is_some() && file.is_some() {
                break;
            }
        }
        let items: Vec<PathBuf> = folder.into_iter().chain(file).collect();
        if !items.is_empty() {
            record(
                ctx.diag,
                "shell_menu_prewarm_start",
                &[("items", &items.len().to_string())],
            );
            self.w.menus.shell().prewarm(items);
        }
    }
    /// Closes any open Shell menu (Dev hook / shutdown).
    pub(crate) fn cancel_shell_menus(&mut self) {
        if let Some(s) = &self.w.menus.shell {
            s.cancel_all();
        }
    }

    /// Dev hook (`--test-hook "ops=…"`, non-release): `menu:item=NAME`,
    /// `menu:shift=NAME` (Shift+right-click → Shell menu), `menu:blank`,
    /// `menu:shiftblank`, `menu:key` (Apps key path), `menu:home=N`, `menu:bin` post a
    /// right-button-up / `WM_CONTEXTMENU` to the window (never real input);
    /// `menupick:NAME` chooses that app-menu item once the next menu is visible (Cmd
    /// debug name or label); `menuclose` ends open menus (`EndMenu`); `close` closes
    /// the window.
    #[cfg(not(feature = "release"))]
    pub(crate) fn test_menu_step(&mut self, ctx: &mut PaneContext<'_>, verb: &str, rest: &str) {
        match verb {
            "menupick" => self.w.menus.test_pick = Some(rest.trim().to_string()),
            "shellpick" => self.w.menus.test_shell_pick = Some(rest.trim().to_string()),
            "menuclose" => {
                let _ = platform::post(ctx.hwnd, WM_MENU_CLOSE);
            }
            "close" => {
                let _ = platform::post(ctx.hwnd, WM_CLOSE);
            }
            _ => {
                let (what, arg) = rest.split_once('=').unwrap_or((rest, ""));
                ctx.ui
                    .input
                    .focus(&ctx.ui.tree, Some(ctx.ui.content), false);
                if what == "key" {
                    let _ =
                        platform::post_params(ctx.hwnd, WM_CONTEXTMENU, ctx.hwnd.0 as usize, -1);
                    return;
                }
                let point = match what {
                    "item" | "shift" => self.test_item_point(arg),
                    "blank" | "shiftblank" => {
                        let b = self.s.views.active().body();
                        Some([b[0] + 12.0, b[3] - 12.0])
                    }
                    "home" => arg.parse::<usize>().ok().and_then(|i| {
                        (i < self.s.home_page.cards.len()).then(|| {
                            let r = self.s.home_page.screen_rect(i);
                            let s = Self::scale(ctx);
                            [(r[0] + r[2]) * 0.5 * s, (r[1] + r[3]) * 0.5 * s]
                        })
                    }),
                    "bin" => ctx
                        .ui
                        .rects
                        .get(ctx.ui.content)
                        .map(|r| [r.left as f32 + 24.0, r.bottom as f32 - 24.0]),
                    _ => None,
                };
                let Some(p) = point else {
                    record(ctx.diag, "test_menu_missing", &[("step", rest)]);
                    return;
                };
                let mk = if what.starts_with("shift") { 0x0004 } else { 0 };
                let lp = ((p[1].round() as i32 as u16 as isize) << 16)
                    | (p[0].round() as i32 as u16 as isize);
                let _ = platform::post_params(ctx.hwnd, WM_RBUTTONUP, mk, lp);
            }
        }
    }
    /// Client px of the centre of a named item of the focused folder / column.
    #[cfg(not(feature = "release"))]
    pub(crate) fn test_item_point(&mut self, name: &str) -> Option<[f32; 2]> {
        if self.in_miller() {
            // Any Miller column (M5.7 smoke: an item of an upper column).
            return self.test_miller_point(name);
        }
        let name = name.trim().to_lowercase();
        let (id, position) = {
            let m = self.interaction_model();
            m.indices.iter().enumerate().find_map(|(pos, &id)| {
                m.entry(id)
                    .filter(|e| String::from_utf16_lossy(e.name()).to_lowercase() == name)
                    .map(|_| (id, pos))
            })?
        };
        let _ = id;
        let view = self.s.views.active();
        let m = self.interaction_model();
        let cell = view.cell_rect(m, position)?;
        let (body, scroll) = (view.body(), view.scroll_offset());
        Some([
            body[0] + (cell[0] + cell[2]) * 0.5 - scroll[0],
            body[1] + (cell[1] + cell[3]) * 0.5 - scroll[1],
        ])
    }
}

/// Quick Look actions handed to the pane (they close Quick Look).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum QuickLookCommand {
    ExtractHere,
    ExtractToFolder,
    Open,
    OpenWith,
    Properties,
    NewTab,
    Terminal,
}

fn with_rename_state(mut nodes: Vec<Node>, can_rename: bool) -> Vec<Node> {
    for node in &mut nodes {
        if let Node::Item {
            cmd: Cmd::Rename,
            enabled,
            ..
        } = node
        {
            *enabled &= can_rename;
        }
    }
    nodes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menu_of_windows_needs_items_or_a_folder() {
        let folder = Path::new(r"D:\work");
        let item = folder.join("report.txt");

        let target = shell_target(false, None, vec![item.clone()]);
        assert!(matches!(target, Some(ShellTarget::Items(items)) if items == [item]));
        assert!(shell_target(false, Some(folder), vec![]).is_none());

        let target = shell_target(true, Some(folder), vec![]);
        assert!(matches!(target, Some(ShellTarget::Background(shown)) if shown == folder));
        assert!(shell_target(true, None, vec![]).is_none());
    }
}
