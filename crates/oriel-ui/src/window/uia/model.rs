//! UI-thread-only projection of existing in-memory models. No filesystem, Shell
//! or outgoing COM calls. Navigation realizes the viewport plus two rows.
use super::*;
use crate::{
    pane::{model::FolderModel, parts::PaneState, selection::Selection, special::Location},
    views::{View, ViewMode},
    workspace::PaneId,
};
use node::{Kind, ViewKind};
use oriel_core::catalogue::Key;
use windows::Win32::{
    Foundation::{E_INVALIDARG, POINT},
    Graphics::Gdi::ClientToScreen,
};

#[derive(Clone)]
pub(super) struct Data {
    pub parent: Option<Node>,
    pub name: String,
    pub status: String,
    pub help: String,
    pub rect: [f64; 4],
    pub offscreen: bool,
    pub selected: bool,
    pub focus: bool,
    pub expanded: Option<bool>,
    pub row: i32,
    pub column: i32,
}
impl Data {
    pub(super) fn new(parent: Option<Node>, name: String, rect: [f64; 4]) -> Self {
        Self {
            parent,
            name,
            status: String::new(),
            help: String::new(),
            rect,
            offscreen: rect[2] <= rect[0] || rect[3] <= rect[1],
            selected: false,
            focus: false,
            expanded: None,
            row: -1,
            column: -1,
        }
    }
}

pub(super) fn kind(pane: &PaneState) -> ViewKind {
    if pane.log_page.open {
        return ViewKind::Log;
    }
    match pane.location {
        Location::Home => ViewKind::Home,
        Location::RecycleBin => ViewKind::Recycle,
        Location::DiskUsage => ViewKind::Disk,
        Location::Folder => match pane.views.mode {
            ViewMode::Details => ViewKind::Details,
            ViewMode::MillerColumns => ViewKind::Miller,
            ViewMode::List => ViewKind::List,
            _ => ViewKind::Icons,
        },
    }
}
/// Header and cell ordinals depend on both the shared preferences and
/// pane-local cloud detection, which can finish after the first layout.
pub(super) fn details_layout(pane: &PaneState) -> u64 {
    use crate::views::details::columns::Column;
    let details = &pane.views.details;
    let generation = details.prefs().try_borrow().map_or(0, |p| p.generation);
    (generation << 1) | u64::from(details.columns.shows(Column::CloudStatus))
}
pub(super) fn container(pane: &PaneState, column: u32) -> Node {
    let view = kind(pane);
    let revision = match view {
        ViewKind::Home => pane.home_page.uia_generation,
        ViewKind::Recycle => pane.recycle.uia_generation,
        ViewKind::Disk => disk(pane).map_or(0, |d| d.revision),
        ViewKind::Log => pane.log_page.uia_generation,
        _ => pane.model.uia_generation,
    };
    let column_generation = if view == ViewKind::Miller {
        pane.views.miller.uia_generation(column as usize)
    } else if view == ViewKind::Details {
        details_layout(pane)
    } else {
        0
    };
    let stamp = if let Some(model) = folder_model(pane, column) {
        folder_stamp(view, column_generation, model)
    } else {
        node::Stamp {
            view,
            path: pane.model.root.clone(),
            listing: revision,
            text: revision,
            column: column_generation,
        }
    };
    let generation = GENERATIONS.with(|slot| {
        slot.borrow_mut()
            .get_or_insert_with(node::Generations::default)
            .get(pane.id, column, stamp)
    });
    Node {
        pane: pane.id,
        view,
        column,
        generation,
        kind: Kind::View(view),
    }
}
fn folder_stamp(view: ViewKind, column: u64, model: &FolderModel) -> node::Stamp {
    node::Stamp {
        view,
        path: model.root.clone(),
        listing: model.listing_generation,
        text: model.uia_generation,
        column,
    }
}
static GENERATIONS: context::Local<RefCell<Option<node::Generations>>> =
    context::Local::new(|c| &c.generations);
pub(super) fn retain_generations(scopes: &[(crate::workspace::PaneId, u32)]) {
    GENERATIONS.with(|slot| {
        if let Some(g) = slot.borrow_mut().as_mut() {
            g.retain(|p, c| scopes.contains(&(p, c)));
        }
    });
}
pub(super) fn forget_generations() {
    GENERATIONS.with(|slot| {
        slot.borrow_mut().take();
    });
}
pub(super) fn folder_model(pane: &PaneState, column: u32) -> Option<&FolderModel> {
    if kind(pane) == ViewKind::Miller {
        pane.views.miller.model_at(&pane.model, column as usize)
    } else if matches!(
        kind(pane),
        ViewKind::Details | ViewKind::List | ViewKind::Icons
    ) {
        Some(&pane.model)
    } else {
        None
    }
}
fn disk(p: &PaneState) -> Option<&crate::pane::disk_view::DiskView> {
    p.disk.as_deref()
}
fn scope(app: &App, id: Node) -> Result<&PaneState> {
    let pane = app
        .win
        .panes
        .get(id.pane)
        .filter(|p| p.visible)
        .ok_or_else(|| Error::from_hresult(UNAVAILABLE))?;
    if id.kind != Kind::Pane
        && container(pane, id.column)
            != (Node {
                kind: Kind::View(id.view),
                ..id
            })
    {
        return Err(UNAVAILABLE.into());
    }
    if id.view == ViewKind::Miller && id.column as usize >= pane.views.miller.column_count() {
        return Err(UNAVAILABLE.into());
    }
    Ok(pane)
}
fn pane_node(pane: PaneId) -> Node {
    Node {
        pane,
        kind: Kind::Pane,
        ..Node::ROOT
    }
}
pub(super) fn row_node(pane: &PaneState, column: u32, key: u32) -> Node {
    let container = container(pane, column);
    let tree = folder_model(pane, column).is_some_and(|m| row_expands(m, key));
    container.row(key, tree)
}
fn row_expands(model: &FolderModel, key: u32) -> bool {
    model.tree_enabled() && model.entry(key).is_some_and(|e| e.is_dir())
}
pub(super) fn origin(app: &App) -> [f64; 2] {
    hwnd_origin(app.hwnd)
}
pub(super) fn hwnd_origin(hwnd: HWND) -> [f64; 2] {
    let mut point = POINT::default();
    // SAFETY: app owns a live main HWND, point is writable; no COM or pumping.
    unsafe {
        let _ = ClientToScreen(hwnd, &mut point);
    }
    [point.x as f64, point.y as f64]
}
pub(super) fn hwnd_scale(hwnd: HWND) -> f32 {
    // SAFETY: read-only DPI query of this live owner HWND, no message pumping.
    unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd) }.max(96) as f32 / 96.
}
pub(super) fn screen(rect: [f32; 4], origin: [f64; 2], scale: f32) -> [f64; 4] {
    [
        origin[0] + (rect[0] * scale) as f64,
        origin[1] + (rect[1] * scale) as f64,
        origin[0] + (rect[2] * scale) as f64,
        origin[1] + (rect[3] * scale) as f64,
    ]
}
fn clipped(rect: [f32; 4], body: [f32; 4]) -> [f32; 4] {
    let l = rect[0].max(body[0]);
    let t = rect[1].max(body[1]);
    [
        l,
        t,
        rect[2].min(body[2]).max(l),
        rect[3].min(body[3]).max(t),
    ]
}
fn pane_name(p: &PaneState) -> String {
    let key = match kind(p) {
        ViewKind::Home => Some(Key::Home),
        ViewKind::Recycle => Some(Key::Settings_RecycleBin),
        ViewKind::Disk => Some(Key::Disk_Title),
        ViewKind::Log => Some(Key::Tooltip_Log),
        _ => None,
    };
    if let Some(key) = key {
        return p.model.strings.t(key).into();
    }
    if p.search.active() {
        return p.search.scope.label(p.model.strings).into_owned();
    }
    p.model
        .root
        .file_name()
        .unwrap_or(p.model.root.as_os_str())
        .to_string_lossy()
        .into_owned()
}
fn body(p: &PaneState, column: u32) -> ([f32; 4], f32) {
    match kind(p) {
        ViewKind::Home => (p.home_page.rect, 1.0),
        ViewKind::Recycle => (p.recycle.body(), 1.0),
        ViewKind::Disk => (disk(p).map(|d| d.page.layout.list).unwrap_or_default(), 1.0),
        ViewKind::Log => (p.log_page.list_rect(), 1.0),
        ViewKind::Miller => (
            p.views
                .miller
                .column_body(column as usize)
                .unwrap_or_default(),
            1.0,
        ),
        _ => (p.views.active().body(), 1.0),
    }
}
fn is_special(view: ViewKind) -> bool {
    matches!(
        view,
        ViewKind::Home | ViewKind::Recycle | ViewKind::Disk | ViewKind::Log
    )
}

pub(super) fn data(app: &mut App, id: Node) -> Result<Data> {
    if matches!(id.kind, Kind::Chrome { .. }) {
        return chrome::data(app, id);
    }
    let origin = origin(app);
    if id == Node::ROOT {
        return Ok(Data::new(
            None,
            if app.tool.is_some() {
                app.win.active().model.strings.t(Key::Tooltip_Log).into()
            } else {
                oriel_core::identity::CURRENT.display_name.into()
            },
            [
                origin[0],
                origin[1],
                origin[0] + app.geometry.width as f64,
                origin[1] + app.geometry.height as f64,
            ],
        ));
    }
    let p = scope(app, id)?;
    let scale = if is_special(kind(p)) {
        app.g.dpi().max(96.0) / 96.0
    } else {
        1.0
    };
    let (bounds, _) = body(p, id.column);
    if id.kind == Kind::Pane {
        let bounds = if kind(p) == ViewKind::Miller {
            p.views.miller.body()
        } else {
            bounds
        };
        return Ok(Data::new(
            Some(Node::ROOT),
            pane_name(p),
            screen(bounds, origin, scale),
        ));
    }
    let container = container(p, id.column);
    if matches!(id.kind, Kind::View(_)) {
        let name = if id.view == ViewKind::Miller && !p.search.active() {
            p.views
                .miller
                .path(id.column as usize)
                .map(|s| {
                    s.file_name()
                        .unwrap_or(s.as_os_str())
                        .to_string_lossy()
                        .into_owned()
                })
                .unwrap_or_default()
        } else {
            pane_name(p)
        };
        return Ok(Data::new(
            Some(pane_node(p.id)),
            name,
            screen(bounds, origin, scale),
        ));
    }
    if matches!(id.kind, Kind::Group { .. }) {
        return group_data(p, id, origin);
    }
    if id.kind == Kind::Header && id.view == ViewKind::Home {
        let rect = p
            .home_page
            .recent_heading()
            .ok_or_else(|| Error::from_hresult(UNAVAILABLE))?;
        return Ok(Data::new(
            Some(container),
            p.model.strings.t(Key::Home_Recent).into(),
            screen(clipped(rect, bounds), origin, scale),
        ));
    }
    if matches!(id.kind, Kind::Header | Kind::HeaderItem(_)) {
        let details = &p.views.details;
        let rect = [details.rect[0], details.rect[1], details.rect[2], bounds[1]];
        let (name, rect, parent) = if let Kind::HeaderItem(index) = id.kind {
            let column = *details
                .columns
                .visible
                .get(index as usize)
                .ok_or_else(|| Error::from_hresult(UNAVAILABLE))?;
            let left = details.rect[0] + details.columns.start(column) - details.x.position;
            (
                p.model.strings.headers[column.index()].into(),
                clipped(
                    [left, rect[1], left + details.columns.width(column), rect[3]],
                    rect,
                ),
                Node {
                    kind: Kind::Header,
                    ..id
                },
            )
        } else {
            (
                details
                    .columns
                    .visible
                    .iter()
                    .map(|c| p.model.strings.headers[c.index()])
                    .collect::<Vec<_>>()
                    .join(", "),
                rect,
                container,
            )
        };
        return Ok(Data::new(Some(parent), name, screen(rect, origin, 1.0)));
    }
    let key = match id.kind {
        Kind::Row { key, .. } | Kind::Cell { key, .. } => key,
        _ => return Err(UNAVAILABLE.into()),
    };
    let mut d = if let Some(model) = folder_model(p, id.column) {
        let position = model
            .position(key)
            .ok_or_else(|| Error::from_hresult(UNAVAILABLE))?;
        let entry = model
            .entry(key)
            .ok_or_else(|| Error::from_hresult(UNAVAILABLE))?;
        let rect = if id.view == ViewKind::Miller {
            p.views
                .miller
                .item_rect(&p.model, id.column as usize, key, position)
        } else {
            let view = p.views.active();
            let offset = view.scroll_offset();
            view.cell_rect(model, position).map(|r| {
                [
                    r[0] + bounds[0] - offset[0],
                    r[1] + bounds[1] - offset[1],
                    r[2] + bounds[0] - offset[0],
                    r[3] + bounds[1] - offset[1],
                ]
            })
        }
        .unwrap_or_default();
        let mut d = Data::new(
            Some(container),
            String::from_utf16_lossy(entry.display_name(model.show_file_extensions())),
            screen(clipped(rect, bounds), origin, 1.0),
        );
        d.offscreen = rect[2] <= bounds[0]
            || rect[0] >= bounds[2]
            || rect[3] <= bounds[1]
            || rect[1] >= bounds[3]
            || d.offscreen;
        d.selected = model.selection.selected.contains(&key);
        d.focus = model.selection.focus == Some(key)
            && p.id == app.win.panes.active_id()
            && (id.view != ViewKind::Miller || p.views.miller.active_index() == id.column as usize)
            && app.ui.input.focused == Some(app.ui.content);
        d.row = position as i32;
        if model.tree_enabled() && entry.is_dir() {
            d.expanded = model.path_of(key).map(|path| model.tree.is_expanded(&path));
        }
        d.status = status(model, key);
        if id.view == ViewKind::Details {
            d.help = [
                model.types.name(entry, model.strings),
                crate::pane::format::size(entry.size, entry.is_dir(), &app.win.services.separator),
                super::super::platform::date(entry.modified),
            ]
            .into_iter()
            .filter(|v| !v.is_empty())
            .collect::<Vec<_>>()
            .join("; ");
        }
        if let Kind::Cell { column, .. } = id.kind {
            let details = &p.views.details;
            let col = *details
                .columns
                .visible
                .get(column as usize)
                .ok_or_else(|| Error::from_hresult(UNAVAILABLE))?;
            d.column = column as i32;
            d.parent = Some(row_node(p, id.column, key));
            let left = details.rect[0] + details.columns.start(col) - details.x.position;
            d.rect = screen(
                clipped(
                    [left, rect[1], left + details.columns.width(col), rect[3]],
                    bounds,
                ),
                origin,
                1.0,
            );
            d.name = cell_text(model, key, col, app);
            if d.name.is_empty() {
                d.name = model.strings.t(Key::Uia_EmptyCell).into();
            }
        }
        d
    } else {
        special_data(app, p, id, key, origin, scale)?
    };
    if matches!(id.kind, Kind::Cell { .. }) {
        d.focus = false;
    }
    Ok(d)
}

fn status(model: &FolderModel, key: u32) -> String {
    let mut parts = Vec::new();
    let Some(entry) = model.entry(key) else {
        return String::new();
    };
    if entry.is_hidden() {
        parts.push(model.strings.t(Key::Uia_Hidden).to_owned());
    }
    if crate::pane::edit_ops::cut_factor(|| model.path_of(key)) < 1.0 {
        parts.push(model.strings.t(Key::Uia_Cut).to_owned());
    }
    if model.tags_enabled {
        if let Some(tag) = model
            .path_of(key)
            .and_then(|p| super::super::tags::get_cached_tag(&p))
            .filter(|t| *t != oriel_core::tags::FolderTagColor::None)
        {
            parts.push(super::super::tags::display_name(model.strings, tag));
        }
    }
    if let Some(cloud) = model.cloud_state(key) {
        parts.push(model.strings.cloud_status(cloud).into());
    }
    if let Some(git) = model.git_state(key) {
        parts.push(model.strings.t(git_key(git)).into());
    }
    parts.join("; ")
}
fn git_key(git: oriel_fs::git::State) -> Key {
    use oriel_fs::git::State::*;
    match git {
        Clean => Key::Uia_GitClean,
        Ignored => Key::Uia_GitIgnored,
        Untracked => Key::GitStatus_Untracked,
        Renamed => Key::Uia_GitRenamed,
        Deleted => Key::Git_Deleted,
        Added => Key::Uia_GitAdded,
        Modified => Key::Git_Modified,
        Conflicted => Key::Uia_GitConflicted,
    }
}
fn cell_text(
    model: &FolderModel,
    key: u32,
    column: crate::views::details::columns::Column,
    app: &App,
) -> String {
    use crate::views::details::columns::Column::*;
    let Some(entry) = model.entry(key) else {
        return String::new();
    };
    match column {
        Name => String::from_utf16_lossy(entry.display_name(model.show_file_extensions())),
        Modified => super::super::platform::date(entry.modified),
        Type => model.types.name(entry, model.strings),
        Size if entry.is_dir() => model
            .folder_sizes
            .get(&key)
            .map(|s| s.1.clone())
            .unwrap_or_default(),
        Size => crate::pane::format::size(entry.size, false, &app.win.services.separator),
        Location => model
            .search_location(key as usize)
            .cloned()
            .unwrap_or_default(),
        CloudStatus => model
            .cloud_state(key)
            .map(|s| model.strings.cloud_status(s).to_owned())
            .unwrap_or_default(),
        ColorTag => model
            .path_of(key)
            .and_then(|path| super::super::tags::get_cached_tag(&path))
            .filter(|tag| model.tags_enabled && *tag != oriel_core::tags::FolderTagColor::None)
            .map(|tag| super::super::tags::display_name(model.strings, tag).to_owned())
            .unwrap_or_default(),
        Git => model
            .git_state(key)
            .map(|state| model.strings.t(git_key(state)).to_owned())
            .unwrap_or_default(),
    }
}

fn special_data(
    app: &App,
    p: &PaneState,
    id: Node,
    key: u32,
    origin: [f64; 2],
    scale: f32,
) -> Result<Data> {
    let (name, rect, selected, focused, row) = match id.view {
        ViewKind::Home => {
            let card = p
                .home_page
                .cards
                .get(key as usize)
                .ok_or_else(|| Error::from_hresult(UNAVAILABLE))?;
            (
                card.drive().map_or_else(
                    || card.name().into(),
                    |drive| crate::pane::home_page::drive_name(drive, p.model.strings),
                ),
                p.home_page.screen_rect(key as usize),
                p.home_page.selection.selected.contains(&key),
                p.home_page.focus == Some(key as usize),
                key as i32,
            )
        }
        ViewKind::Recycle => {
            let position = p
                .recycle
                .view
                .iter()
                .position(|i| *i == key)
                .ok_or_else(|| Error::from_hresult(UNAVAILABLE))?;
            let item = p
                .recycle
                .items
                .get(key as usize)
                .ok_or_else(|| Error::from_hresult(UNAVAILABLE))?;
            (
                item.name.clone(),
                p.recycle.row_rect(position),
                p.recycle.selection.selected.contains(&key),
                p.recycle.selection.focus == Some(key),
                position as i32,
            )
        }
        ViewKind::Disk => {
            let d = disk(p).ok_or_else(|| Error::from_hresult(UNAVAILABLE))?;
            let position = d
                .position(key)
                .ok_or_else(|| Error::from_hresult(UNAVAILABLE))?;
            (
                crate::pane::disk_page::description(
                    &d.rows()[position],
                    p.model.strings,
                    d.request.metric,
                ),
                d.page.layout.row_rect(position, d.offset),
                d.selected == Some(position),
                d.selected == Some(position),
                position as i32,
            )
        }
        ViewKind::Log => {
            let position = p
                .log_page
                .rows
                .iter()
                .position(|r| r.entry == key as usize)
                .ok_or_else(|| Error::from_hresult(UNAVAILABLE))?;
            let entry = p
                .log_page
                .entries()
                .get(key as usize)
                .ok_or_else(|| Error::from_hresult(UNAVAILABLE))?;
            let focus = p.log_page.focus == Some(crate::pane::log_page::Focus::Entry(position));
            (
                entry.description.clone(),
                p.log_page.row_rect(position).unwrap_or_default(),
                p.log_page.selection.selected.contains(&key),
                focus,
                position as i32,
            )
        }
        _ => return Err(UNAVAILABLE.into()),
    };
    let (bounds, _) = body(p, id.column);
    let mut d = Data::new(
        Some(container(p, id.column)),
        name,
        screen(clipped(rect, bounds), origin, scale),
    );
    d.selected = selected;
    if id.view == ViewKind::Home {
        if let Some(card) = p
            .home_page
            .cards
            .get(key as usize)
            .filter(|c| c.section() == crate::pane::home_page::SectionKind::Recent)
        {
            d.help = card.help();
        }
    }
    d.focus = focused
        && p.id == app.win.panes.active_id()
        && app.ui.input.focused == Some(app.ui.content);
    d.row = row;
    Ok(d)
}

pub(super) fn all_keys(p: &PaneState, column: u32) -> Vec<u32> {
    match kind(p) {
        ViewKind::Home => (0..p.home_page.cards.len() as u32).collect(),
        ViewKind::Recycle => p.recycle.view.clone(),
        ViewKind::Disk => disk(p)
            .map(|d| d.rows().iter().map(|r| r.id.raw()).collect())
            .unwrap_or_default(),
        ViewKind::Log => p.log_page.rows.iter().map(|r| r.entry as u32).collect(),
        _ => folder_model(p, column)
            .map(|m| m.indices.clone())
            .unwrap_or_default(),
    }
}
pub(super) fn realized(p: &PaneState, column: u32) -> Vec<u32> {
    let range = match kind(p) {
        ViewKind::Miller => p.views.miller.uia_visible_range(&p.model, column as usize),
        ViewKind::Details | ViewKind::List | ViewKind::Icons => {
            p.views.active().visible_range(&p.model)
        }
        ViewKind::Recycle => p.recycle.visible_rows(),
        ViewKind::Disk => disk(p).map(|d| d.visible()).unwrap_or_default(),
        ViewKind::Home => {
            return p
                .home_page
                .cards
                .iter()
                .enumerate()
                .filter(|(i, _)| {
                    let r = p.home_page.screen_rect(*i);
                    r[3] >= p.home_page.rect[1] && r[1] <= p.home_page.rect[3]
                })
                .map(|(i, _)| i as u32)
                .collect()
        }
        ViewKind::Log => {
            return p
                .log_page
                .rows
                .iter()
                .enumerate()
                .filter(|(i, _)| {
                    let r = p.log_page.row_rect(*i).unwrap_or_default();
                    let b = p.log_page.list_rect();
                    r[3] >= b[1] && r[1] <= b[3]
                })
                .map(|(_, r)| r.entry as u32)
                .collect()
        }
    };
    if range.is_empty() {
        return Vec::new();
    }
    let start = range.start.saturating_sub(2);
    let end = range.end.saturating_add(2);
    match kind(p) {
        ViewKind::Recycle => p
            .recycle
            .view
            .get(start..end.min(p.recycle.view.len()))
            .unwrap_or_default()
            .to_vec(),
        ViewKind::Disk => disk(p)
            .and_then(|d| d.rows().get(start..end.min(d.rows().len())))
            .unwrap_or_default()
            .iter()
            .map(|r| r.id.raw())
            .collect(),
        _ => folder_model(p, column)
            .and_then(|m| m.indices.get(start..end.min(m.indices.len())))
            .unwrap_or_default()
            .to_vec(),
    }
}
fn home_children(page: &crate::pane::home_page::HomePage, id: Node, keys: &[u32]) -> Vec<Node> {
    let mut rows: Vec<_> = keys.iter().map(|&key| id.row(key, false)).collect();
    if let Some(heading) = page
        .recent_heading()
        .filter(|r| r[3] >= page.rect[1] && r[1] <= page.rect[3])
    {
        // Preserve row keys for focus, selection and Invoke.
        let at = keys.partition_point(|&key| page.screen_rect(key as usize)[1] < heading[1]);
        rows.insert(
            at,
            Node {
                kind: Kind::Header,
                ..id
            },
        );
    }
    rows
}

// A viewport can contain only headers. Realize display rows, leaving grid
// coordinates, selection and file commands in the original item space.
fn grouped_rows(p: &PaneState, id: Node) -> Vec<Node> {
    use crate::views::details::RowKind;
    let details = &p.views.details;
    let m = &p.model;
    let visible = details.visible_rows();
    if visible.is_empty() {
        return Vec::new();
    }
    let end = (visible.end + 2).min(m.indices.len() + m.groups.len());
    (visible.start.saturating_sub(2)..end)
        .filter_map(|r| match details.row_kind(r) {
            RowKind::Header(i) => Some(Node {
                kind: Kind::Group {
                    index: i as u32,
                    revision: m.text_generation,
                },
                ..id
            }),
            RowKind::Item(i) => m
                .indices
                .get(i)
                .map(|&key| id.row(key, row_expands(m, key))),
        })
        .collect()
}

fn group_data(p: &PaneState, id: Node, origin: [f64; 2]) -> Result<Data> {
    let Kind::Group { index, revision } = id.kind else {
        return Err(UNAVAILABLE.into());
    };
    // Renames can regroup items without invalidating held file providers.
    let m = &p.model;
    let i = index as usize;
    let group = m
        .groups
        .get(i)
        .filter(|_| revision == m.text_generation)
        .ok_or_else(|| Error::from_hresult(UNAVAILABLE))?;
    let details = &p.views.details;
    let bounds = details.body();
    let height = details.columns.row_height;
    let top = (bounds[1] + (group.start + i) as f32 * height - details.y.position).round();
    let rect = clipped([bounds[0], top, bounds[2], top + height], bounds);
    let parent = Node {
        kind: Kind::View(id.view),
        ..id
    };
    let mut d = Data::new(Some(parent), group.header(), screen(rect, origin, 1.0));
    d.expanded = Some(!m.group_collapsed(i));
    Ok(d)
}

pub(super) fn children(app: &mut App, id: Node) -> Result<Vec<Node>> {
    if id == Node::ROOT {
        let mut positions = chrome::roots(app);
        for node in app.win.panes.visible().into_iter().map(pane_node) {
            positions.push((node, data(app, node)?.rect));
        }
        positions.sort_by(|a, b| a.1[1].total_cmp(&b.1[1]).then(a.1[0].total_cmp(&b.1[0])));
        return Ok(positions.into_iter().map(|(n, _)| n).collect());
    }
    if matches!(id.kind, Kind::Chrome { .. }) {
        return chrome::children(app, id);
    }
    let p = scope(app, id)?;
    Ok(match id.kind {
        Kind::Pane => (0..if kind(p) == ViewKind::Miller {
            p.views.miller.column_count()
        } else {
            1
        })
            .map(|c| container(p, c as u32))
            .collect(),
        Kind::View(ViewKind::Home) => home_children(&p.home_page, id, &realized(p, id.column)),
        Kind::View(view) => {
            let mut out = Vec::new();
            if view == ViewKind::Details {
                out.push(Node {
                    kind: Kind::Header,
                    ..id
                });
            }
            if view == ViewKind::Details && !p.model.groups.is_empty() {
                out.extend(grouped_rows(p, id));
            } else {
                out.extend(
                    realized(p, id.column)
                        .into_iter()
                        .map(|key| row_node(p, id.column, key)),
                );
            }
            out
        }
        Kind::Header if id.view == ViewKind::Home => Vec::new(),
        Kind::Header => (0..p.views.details.columns.visible.len())
            .map(|c| Node {
                kind: Kind::HeaderItem(c as u32),
                ..id
            })
            .collect(),
        Kind::Row { key, .. } if id.view == ViewKind::Details => {
            (0..p.views.details.columns.visible.len())
                .map(|c| Node {
                    kind: Kind::Cell {
                        key,
                        column: c as u32,
                    },
                    ..id
                })
                .collect()
        }
        _ => Vec::new(),
    })
}
pub(super) fn navigate(app: &mut App, id: Node, direction: i32) -> Result<Option<Node>> {
    let parent = data(app, id)?.parent;
    match direction {
        0 => Ok(parent),
        3 => Ok(children(app, id)?.first().copied()),
        4 => Ok(children(app, id)?.last().copied()),
        1 | 2 => {
            let Some(parent) = parent else {
                return Ok(None);
            };
            let siblings = children(app, parent)?;
            let Some(i) = siblings.iter().position(|n| *n == id) else {
                return Ok(None);
            };
            Ok(if direction == 1 {
                siblings.get(i + 1).copied()
            } else {
                i.checked_sub(1).and_then(|i| siblings.get(i).copied())
            })
        }
        _ => Err(E_INVALIDARG.into()),
    }
}
pub(super) fn focus(app: &mut App) -> Result<Option<Node>> {
    if let Some(node) = chrome::current_focus(app) {
        return Ok(Some(node));
    }
    if app.ui.input.focused != Some(app.ui.content) {
        return Ok(None);
    }
    let p = app.win.active();
    let column = if kind(p) == ViewKind::Miller {
        p.views.miller.active_index() as u32
    } else {
        0
    };
    let key = match kind(p) {
        ViewKind::Home => p.home_page.focus.map(|i| i as u32),
        ViewKind::Recycle => p.recycle.selection.focus,
        ViewKind::Disk => disk(p).and_then(|d| d.selection.focus),
        ViewKind::Log => match p.log_page.focus {
            Some(crate::pane::log_page::Focus::Entry(i)) => {
                p.log_page.rows.get(i).map(|r| r.entry as u32)
            }
            _ => None,
        },
        _ => folder_model(p, column).and_then(|m| m.selection.focus),
    };
    Ok(key.map(|key| row_node(p, column, key)))
}
pub(super) fn hit(app: &mut App, x: f64, y: f64) -> Result<Option<Node>> {
    let origin = origin(app);
    let scale = app.ui.dpi().max(96) as f32 / 96.0;
    let elements = chrome::snapshot(app);
    let over_panel = app.sidebar.overlay()
        && app
            .sidebar_columns()
            .sidebar
            .contains((x - origin[0]) as i32, (y - origin[1]) as i32);
    for e in elements.into_iter().rev() {
        if over_panel
            && !matches!(
                e.node.kind,
                Kind::Chrome {
                    surface: chrome::Surface::Sidebar,
                    ..
                }
            )
        {
            continue;
        }
        let r = screen(e.rect, origin, scale);
        if x >= r[0] && x < r[2] && y >= r[1] && y < r[3] {
            return Ok(Some(e.node));
        }
    }
    for pane in children(app, Node::ROOT)? {
        for view in children(app, pane)? {
            for row in children(app, view)? {
                let d = data(app, row)?;
                if !d.offscreen
                    && x >= d.rect[0]
                    && x < d.rect[2]
                    && y >= d.rect[1]
                    && y < d.rect[3]
                {
                    return Ok(Some(row));
                }
            }
            let d = data(app, view)?;
            if x >= d.rect[0] && x < d.rect[2] && y >= d.rect[1] && y < d.rect[3] {
                return Ok(Some(view));
            }
        }
    }
    Ok(None)
}

pub(super) fn selection(app: &mut App, id: Node) -> Result<Vec<Node>> {
    if matches!(id.kind, Kind::Chrome { .. }) {
        chrome::element(app, id)?;
        return Ok(chrome::snapshot(app)
            .into_iter()
            .filter(|e| {
                e.selected == Some(true)
                    && chrome::selection_container(app, e.node).ok() == Some(id)
            })
            .map(|e| e.node)
            .collect());
    }
    let p = scope(app, id)?;
    let keys: Vec<u32> = match kind(p) {
        ViewKind::Home => p.home_page.selection.selected.iter().copied().collect(),
        ViewKind::Recycle => p.recycle.selection.selected.iter().copied().collect(),
        ViewKind::Disk => disk(p)
            .map(|d| d.selection.selected.iter().copied().collect())
            .unwrap_or_default(),
        ViewKind::Log => p.log_page.selection.selected.iter().copied().collect(),
        _ => folder_model(p, id.column)
            .map(|m| m.selection.selected.iter().copied().collect())
            .unwrap_or_default(),
    };
    let visible = realized(p, id.column);
    Ok(events::capped_selection(&keys, |key| visible.contains(key))
        .into_iter()
        .map(|key| row_node(p, id.column, key))
        .collect())
}

#[derive(Clone, Copy)]
pub(super) enum Action {
    Select,
    Add,
    Remove,
    Focus,
    Realize,
}
pub(super) fn act(app: &mut App, id: Node, action: Action) -> Result<()> {
    if matches!(id.kind, Kind::Chrome { .. }) {
        if let Kind::Chrome {
            surface: node::Surface::Shelf,
            index,
            sub: 0,
        } = id.kind
        {
            if matches!(action, Action::Select | Action::Add | Action::Remove) {
                chrome::element(app, id)?;
                return if app.select_shelf_element(
                    index,
                    matches!(action, Action::Add),
                    matches!(action, Action::Remove),
                ) {
                    Ok(())
                } else {
                    Err(E_INVALIDARG.into())
                };
            }
        }
        if matches!(action, Action::Remove) {
            return Err(HRESULT(UIA_E_INVALIDOPERATION as i32).into());
        }
        if let Kind::Chrome {
            surface: node::Surface::Palette,
            index,
            ..
        } = id.kind
        {
            if matches!(action, Action::Select | Action::Add | Action::Focus) {
                chrome::element(app, id)?;
                app.select_palette_element(index as usize);
                return Ok(());
            }
        }
        if let Kind::Chrome {
            surface: node::Surface::NavPopup,
            index,
            ..
        } = id.kind
        {
            if matches!(action, Action::Select | Action::Add | Action::Focus) {
                chrome::element(app, id)?;
                app.select_nav_popup_element(index as usize);
                return Ok(());
            }
        }
        if let Kind::Chrome {
            surface: node::Surface::IconPicker,
            index,
            sub,
        } = id.kind
        {
            chrome::element(app, id)?;
            app.focus_icon_picker_element(index, sub);
        } else {
            chrome::focus(app, id)?;
        }
        if matches!(action, Action::Select | Action::Add) {
            let link = LINK
                .with(|s| s.borrow().clone())
                .ok_or_else(|| Error::from_hresult(UNAVAILABLE))?;
            return defer_invoke(&link, id);
        }
        return Ok(());
    }
    data(app, id)?;
    chrome::clear_focus();
    let key = match id.kind {
        Kind::Row { key, .. } | Kind::Cell { key, .. } => key,
        _ => return Err(E_INVALIDARG.into()),
    };
    let realize = matches!(action, Action::Realize);
    if !realize {
        app.win.panes.activate(id.pane);
        app.ui.select(app.slot_of(id.pane));
    }
    let pane = app
        .win
        .panes
        .get_mut(id.pane)
        .ok_or_else(|| Error::from_hresult(UNAVAILABLE))?;
    match id.view {
        ViewKind::Home => {
            let previous = pane.home_page.focus;
            let keys: Vec<_> = (0..pane.home_page.cards.len() as u32).collect();
            apply_selection(&mut pane.home_page.selection, &keys, key, action);
            pane.home_page.focus = Some(key as usize);
            pane.home_page.ensure_focus();
            if realize {
                pane.home_page.focus = previous;
            }
        }
        ViewKind::Recycle => {
            let previous = pane.recycle.selection.focus;
            apply_selection(&mut pane.recycle.selection, &pane.recycle.view, key, action);
            if realize {
                pane.recycle.selection.focus = Some(key);
            }
            pane.recycle.ensure_focus_visible();
            if realize {
                pane.recycle.selection.focus = previous;
            }
        }
        ViewKind::Disk => {
            let d = pane
                .disk
                .as_mut()
                .ok_or_else(|| Error::from_hresult(UNAVAILABLE))?;
            let position = d
                .position(key)
                .ok_or_else(|| Error::from_hresult(UNAVAILABLE))?;
            if realize {
                d.show_row(position);
            } else if !matches!(action, Action::Remove) {
                d.select(position);
            }
        }
        ViewKind::Log => {
            let position = pane
                .log_page
                .rows
                .iter()
                .position(|r| r.entry == key as usize)
                .ok_or_else(|| Error::from_hresult(UNAVAILABLE))?;
            let keys: Vec<_> = pane.log_page.rows.iter().map(|r| r.entry as u32).collect();
            apply_selection(&mut pane.log_page.selection, &keys, key, action);
            if !realize {
                pane.log_page.focus = Some(crate::pane::log_page::Focus::Entry(position));
            }
            if let Some(rect) = pane.log_page.row_rect(position) {
                pane.log_page.scroll += rect[1] - pane.log_page.list_rect()[1];
                pane.log_page.clamp_scroll();
            }
        }
        _ => {
            if id.view == ViewKind::Miller {
                let previous_column = pane.views.miller.active_index();
                pane.views
                    .miller
                    .activate_column(id.column as usize, &mut pane.model);
                let m = pane.views.miller.active_model_mut(&mut pane.model);
                let old_focus = m.selection.focus;
                apply_selection(&mut m.selection, &m.indices, key, action);
                if matches!(action, Action::Realize) {
                    m.selection.focus = Some(key);
                }
                pane.views.miller.ensure_focus_visible(&pane.model);
                pane.views.miller.reveal(&pane.model, id.column as usize);
                if matches!(action, Action::Realize) {
                    pane.views
                        .miller
                        .active_model_mut(&mut pane.model)
                        .selection
                        .focus = old_focus;
                }
                if realize {
                    pane.views
                        .miller
                        .activate_column(previous_column, &mut pane.model);
                }
            } else {
                let old_focus = pane.model.selection.focus;
                apply_selection(&mut pane.model.selection, &pane.model.indices, key, action);
                if matches!(action, Action::Realize) {
                    pane.model.selection.focus = Some(key);
                }
                pane.views.active_mut().selection_changed();
                pane.views.active_mut().ensure_focus_visible(&pane.model);
                if matches!(action, Action::Realize) {
                    pane.model.selection.focus = old_focus;
                }
            }
        }
    }
    if !realize {
        app.ui.input.focused = Some(app.ui.content);
        app.ui.input.keyboard_cues = true;
        let _ = super::super::platform::post(app.hwnd, super::super::split::WM_PANE_SYNC);
        let _ = super::super::platform::post_with(app.hwnd, WM_UIA, 4);
    }
    super::super::changed(app, true);
    Ok(())
}
fn apply_selection(selection: &mut Selection, view: &[u32], key: u32, action: Action) {
    match action {
        Action::Select => selection.click(view, key, false, false),
        Action::Add => {
            selection.selected.insert(key);
            selection.focus = Some(key);
            selection.anchor = Some(key);
        }
        Action::Remove => {
            selection.selected.remove(&key);
            selection.focus = Some(key);
            selection.anchor = Some(key);
        }
        Action::Focus => {
            selection.focus = Some(key);
        }
        Action::Realize => {}
    }
}

pub(super) enum Search {
    Any,
    Name(String),
    Selected(bool),
}
pub(super) fn find(
    app: &mut App,
    id: Node,
    start: Option<Node>,
    search: Search,
) -> Result<Option<Node>> {
    let p = scope(app, id)?;
    let keys = all_keys(p, id.column);
    let start = if let Some(start) = start {
        if start.pane != id.pane || start.column != id.column || start.generation != id.generation {
            return Err(UNAVAILABLE.into());
        }
        match start.kind {
            Kind::Row { key, .. } => Some(key),
            _ => return Err(E_INVALIDARG.into()),
        }
    } else {
        None
    };
    let node = events::find_after(&keys, start, |key| match &search {
        Search::Any => true,
        Search::Name(name) => {
            if let Some(m) = folder_model(p, id.column) {
                m.entry(key).is_some_and(|e| {
                    String::from_utf16_lossy(e.display_name(m.show_file_extensions())) == *name
                })
            } else {
                match id.view {
                    ViewKind::Home => p
                        .home_page
                        .cards
                        .get(key as usize)
                        .is_some_and(|c| c.name() == name),
                    ViewKind::Recycle => p
                        .recycle
                        .items
                        .get(key as usize)
                        .is_some_and(|i| i.name == *name),
                    ViewKind::Log => p
                        .log_page
                        .entries()
                        .get(key as usize)
                        .is_some_and(|e| e.description == *name),
                    _ => false,
                }
            }
        }
        Search::Selected(selected) => {
            let is_selected = match id.view {
                ViewKind::Home => p.home_page.selection.selected.contains(&key),
                ViewKind::Recycle => p.recycle.selection.selected.contains(&key),
                ViewKind::Log => p.log_page.selection.selected.contains(&key),
                _ => {
                    folder_model(p, id.column).is_some_and(|m| m.selection.selected.contains(&key))
                }
            };
            is_selected == *selected
        }
    });
    Ok(node.map(|key| row_node(p, id.column, key)))
}

pub(super) fn dimensions(app: &mut App, id: Node) -> Result<(i32, i32)> {
    let p = scope(app, id)?;
    let count = folder_model(p, id.column).map_or(0, |m| m.indices.len());
    Ok((count as i32, p.views.details.columns.visible.len() as i32))
}
pub(super) fn grid_item(app: &mut App, id: Node, row: i32, column: i32) -> Result<Node> {
    let (rows, columns) = dimensions(app, id)?;
    if row < 0 || column < 0 || row >= rows || column >= columns {
        return Err(E_INVALIDARG.into());
    }
    let p = scope(app, id)?;
    let key = *p
        .model
        .indices
        .get(row as usize)
        .ok_or_else(|| Error::from_hresult(UNAVAILABLE))?;
    Ok(Node {
        kind: Kind::Cell {
            key,
            column: column as u32,
        },
        ..id
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use oriel_fs::{Entry, FolderListing, Timings};
    #[test]
    fn recycle_bounds_exclude_header_and_both_scrollbars() {
        use crate::pane::{browse::StartupLoad, recycle_view::fake};
        let load = StartupLoad {
            loader: oriel_fs::FolderLoader::new(|_| {}).unwrap(),
            results: std::sync::mpsc::channel().1,
            wake: Default::default(),
            generation: 0,
            path: "D:/test".into(),
            initial_error: None,
            fallback: None,
        };
        let mut pane = PaneState::new(PaneId(1), None, &Default::default(), load, Arc::default());
        pane.location = Location::RecycleBin;
        pane.recycle.set_items(fake::items(100), vec![]);
        pane.recycle
            .layout([10., 20., 310., 220.], Default::default());
        let (bounds, _) = body(&pane, 0);
        assert_eq!(bounds, [10., 44., 296., 206.]);
        pane.recycle.bench_scroll(5.);
        let row = clipped(pane.recycle.row_rect(0), bounds);
        assert_eq!(row[1], bounds[1]);
        assert_eq!(row[2], bounds[2]);
    }

    #[test]
    fn uia_recent_heading_precedes_cards_without_reusing_favorite_id() {
        use oriel_core::{settings::SettingsStore, view_mode::Metrics};
        let store = SettingsStore::new(&Default::default(), Default::default());
        let path = std::path::Path::new(r"D:\Folder");
        let mut page = crate::pane::home_page::HomePage::default();
        page.data.drives.clear();
        page.data.favorites.push(oriel_shell::home::QuickFolder {
            name: "Pinned".into(),
            path: path.into(),
        });
        let view = Node {
            view: ViewKind::Home,
            kind: Kind::View(ViewKind::Home),
            ..Node::ROOT
        };
        let layout = |page: &mut crate::pane::home_page::HomePage| {
            page.sync_recent(&store);
            page.layout([0., 0., 500., 700.], 96, Metrics::new(0., 0.));
        };
        store.note_recent_folder(path);
        layout(&mut page);
        let rows = home_children(&page, view, &[0, 1]);
        assert_eq!(
            rows,
            [
                view.row(0, false),
                Node {
                    kind: Kind::Header,
                    ..view
                },
                view.row(1, false)
            ]
        );
        assert_ne!(rows[0].runtime_id(1), rows[2].runtime_id(1));
        assert_eq!(page.cards[1].name(), "Folder");
        store.clear_recent_folders();
        layout(&mut page);
        assert_eq!(home_children(&page, view, &[0]), [view.row(0, false)]);
    }
    #[test]
    fn details_groups_uia_reports_expansion_even_with_no_items_left() {
        use crate::pane::browse::StartupLoad;
        let load = StartupLoad {
            loader: oriel_fs::FolderLoader::new(|_| {}).unwrap(),
            results: std::sync::mpsc::channel().1,
            wake: Default::default(),
            generation: 0,
            path: "D:/test".into(),
            initial_error: None,
            fallback: None,
        };
        let mut settings = oriel_core::settings::Settings::default();
        settings.set_object_string("DetailsViewSort", "ExplicitGroupBy", "Name");
        let mut p = PaneState::new(
            PaneId(1),
            Some(ViewMode::Details),
            &settings,
            load,
            Arc::default(),
        );
        p.model.set_listing(Arc::new(FolderListing {
            entries: ["a.txt", "b.txt"]
                .into_iter()
                .map(|n| Entry::new(n.encode_utf16().collect(), 0, 1, 0).unwrap())
                .collect(),
            directory_mtime: 0,
            timings: Timings::default(),
        }));
        p.views
            .details
            .layout(&p.model, [20., 10., 240., 200.], 96, Default::default());
        let id = Node {
            view: ViewKind::Details,
            kind: Kind::View(ViewKind::Details),
            ..Node::ROOT
        };
        let before = grouped_rows(&p, id);
        assert_eq!(before.len(), 4);
        let first = group_data(&p, before[0], [0., 0.]).unwrap();
        assert_eq!(first.name, "A (1)");
        assert_eq!(first.expanded, Some(true));
        assert!(matches!(before[1].kind, Kind::Row { key: 0, .. }));
        for i in 0..2 {
            assert!(p.model.toggle_group(i));
        }
        p.views.details.refresh(&p.model);
        assert!(group_data(&p, before[0], [0., 0.]).is_err());
        let after = grouped_rows(&p, id);
        assert_eq!(after.len(), 2);
        let a = group_data(&p, after[0], [0., 0.]).unwrap();
        let b = group_data(&p, after[1], [0., 0.]).unwrap();
        assert_eq!((a.expanded, b.expanded), (Some(false), Some(false)));
        assert_eq!(a.rect[3], b.rect[1]);
        assert_eq!(b.name, "B (1)");
        assert!(!b.offscreen);
    }
    #[test]
    fn uia_details_inline_expansion_is_only_for_folder_rows() {
        let mut model = FolderModel::new(&crate::strings::EN);
        model.root = "D:/uia-memory-only".into();
        model.set_listing(Arc::new(FolderListing {
            entries: vec![
                Entry::new("folder".encode_utf16().collect(), 16, 0, 0).unwrap(),
                Entry::new("file.txt".encode_utf16().collect(), 0, 0, 0).unwrap(),
            ],
            directory_mtime: 0,
            timings: Timings::default(),
        }));
        assert!(!row_expands(&model, 0));
        model.set_tree_enabled(true);
        assert!(row_expands(&model, 0));
        assert!(!row_expands(&model, 1));
    }
    #[test]
    fn uia_rename_keeps_live_identity_while_order_changes() {
        struct Restore(bool);
        impl Drop for Restore {
            fn drop(&mut self) {
                ROOT_CREATED.set(self.0);
            }
        }
        let _restore = Restore(ROOT_CREATED.replace(true));
        let mut model = FolderModel::new(&crate::strings::EN);
        model.root = "D:/uia-memory-only".into();
        model.set_listing(Arc::new(FolderListing {
            entries: ["z.txt", "a.txt"]
                .into_iter()
                .map(|name| Entry::new(name.encode_utf16().collect(), 0, 0, 0).unwrap())
                .collect(),
            directory_mtime: 0,
            timings: Timings::default(),
        }));
        let mut generations = node::Generations::default();
        let before = generations.get(PaneId(1), 0, folder_stamp(ViewKind::Details, 0, &model));
        let position = model.position(0).unwrap();
        model.rename_item(0, "0.txt", None).unwrap();
        assert_ne!(model.position(0).unwrap(), position);
        let after = generations.get(PaneId(1), 0, folder_stamp(ViewKind::Details, 0, &model));
        assert_eq!(
            before, after,
            "held row must remain live for UIA_NamePropertyId subscribers"
        );
    }
    #[test]
    fn uia_actual_view_virtualization_keeps_entry_identity_and_selection_model() {
        let mut model = FolderModel::new(&crate::strings::EN);
        model.set_listing(Arc::new(FolderListing {
            entries: (0..1000)
                .map(|i| {
                    Entry::new(format!("file{i:04}").encode_utf16().collect(), 0, 0, 0).unwrap()
                })
                .collect(),
            directory_mtime: 0,
            timings: Timings::default(),
        }));
        let mut views: Vec<Box<dyn View>> = vec![
            Box::new(crate::views::details::Details::new()),
            Box::new(crate::views::list::List::new()),
            Box::new(crate::views::icon::Icon::new(ViewMode::IconLarge)),
        ];
        let container = Node {
            pane: PaneId(1),
            generation: model.text_generation,
            kind: Kind::View(ViewKind::Details),
            ..Node::ROOT
        };
        let row = container.row(800, false);
        for view in &mut views {
            view.layout(&model, [200., 100., 1000., 700.], 144, Default::default());
            let before = view.visible_range(&model);
            assert!(!before.contains(&model.position(800).unwrap()));
            apply_selection(&mut model.selection, &model.indices, 800, Action::Select);
            view.selection_changed();
            view.ensure_focus_visible(&model);
            assert!(view
                .visible_range(&model)
                .contains(&model.position(800).unwrap()));
            assert_eq!(
                container.row(model.indices[model.position(800).unwrap()], false),
                row
            );
            assert_eq!(model.selection.focus, Some(800));
            assert_eq!(model.selection.anchor, Some(800));
            apply_selection(&mut model.selection, &model.indices, 3, Action::Add);
            assert!(
                model.selection.selected.contains(&800) && model.selection.selected.contains(&3)
            );
            apply_selection(&mut model.selection, &model.indices, 800, Action::Remove);
            assert!(!model.selection.selected.contains(&800));
            assert!(model.selection.selected.contains(&3));
        }
    }
}
