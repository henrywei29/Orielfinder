//! Main-window chrome uses the same providers, UI-thread hop and deferred queue
//! as content. Snapshots are plain owned data; they never own COM interfaces.
pub(in crate::window) use super::node::Surface;
use super::*;
use crate::pane::toast::{ToastAction, ToastButton};
use node::Kind;
use oriel_core::catalogue::Key;
pub(in crate::window) fn accelerator(bindings: &crate::command::Bindings, id: &str) -> String {
    bindings.first_text(id).unwrap_or_default()
}
pub(super) struct ContextState {
    revision: Cell<u64>,
    focus: Cell<Option<Node>>,
    paths: RefCell<HashMap<std::path::PathBuf, u64>>,
    cache: RefCell<Cache>,
    ring: Cell<Option<[f32; 4]>>,
}
impl Default for ContextState {
    fn default() -> Self {
        Self {
            revision: Cell::new(0),
            focus: Cell::new(None),
            paths: RefCell::new(HashMap::new()),
            cache: RefCell::new(Cache {
                dirty: u32::MAX,
                elements: Vec::new(),
            }),
            ring: Cell::new(None),
        }
    }
}
static REVISION: context::Local<Cell<u64>> = context::Local::new(|c| &c.chrome.revision);
static FOCUS: context::Local<Cell<Option<Node>>> = context::Local::new(|c| &c.chrome.focus);
static PATHS: context::Local<RefCell<HashMap<std::path::PathBuf, u64>>> =
    context::Local::new(|c| &c.chrome.paths);
static CACHE: context::Local<RefCell<Cache>> = context::Local::new(|c| &c.chrome.cache);
static RING: context::Local<Cell<Option<[f32; 4]>>> = context::Local::new(|c| &c.chrome.ring);
struct Cache {
    dirty: u32,
    elements: Vec<Arc<ElementInfo>>,
}
pub(in crate::window) fn path_identity(path: &std::path::Path) -> u64 {
    PATHS.with(|s| {
        let mut paths = s.borrow_mut();
        if let Some(id) = paths.get(path) {
            return *id;
        }
        let id = paths.len() as u64 + 1;
        paths.insert(path.to_owned(), id);
        id
    })
}
pub(in crate::window) fn invalidate() {
    if active() {
        CACHE.with(|s| s.borrow_mut().dirty = u32::MAX);
        REVISION.set(REVISION.get().wrapping_add(1));
    }
}
pub(in crate::window) fn invalidate_surface(surface: Surface) {
    if active() {
        CACHE.with(|s| s.borrow_mut().dirty |= 1 << surface as u32);
        REVISION.set(REVISION.get().wrapping_add(1));
    }
}
pub(super) fn revision() -> u64 {
    REVISION.get()
}
pub(in crate::window) fn focused() -> Option<(Surface, u32, u32)> {
    FOCUS.get().and_then(|n| match n.kind {
        Kind::Chrome {
            surface,
            index,
            sub,
        } => Some((surface, index, sub)),
        _ => None,
    })
}
pub(in crate::window) fn clear_focus() {
    RING.set(None);
    if FOCUS.replace(None).is_some() {
        REVISION.set(REVISION.get().wrapping_add(1));
    }
}
pub(in crate::window) fn draw_focus(frame: &oriel_render::Frame<'_>) {
    if let Some(r) = RING.get() {
        let p = crate::theme::palette();
        frame.rounded_outline(r, 4., p.focus_stroke_width, p.focus_visual);
    }
}
pub(super) fn forget() {
    clear_focus();
    CACHE.with(|s| {
        let mut s = s.borrow_mut();
        s.elements.clear();
        s.dirty = u32::MAX;
    });
    PATHS.with(|s| s.borrow_mut().clear());
}

#[derive(Clone, Debug, PartialEq)]
pub(in crate::window) struct ElementInfo {
    pub(super) node: Node,
    pub(super) parent: Node,
    pub control_type: i32,
    pub name: String,
    pub help: String,
    pub accel: String,
    pub rect: [f32; 4],
    pub enabled: bool,
    pub focusable: bool,
    pub focused: bool,
    pub invoke: bool,
    pub selection: bool,
    pub selection_multiple: bool,
    pub selection_required: bool,
    pub selected: Option<bool>,
    pub toggle: Option<bool>,
    pub expanded: Option<bool>,
    pub sidebar_hit: Option<crate::sidebar::SideHit>,
    pub value: Option<String>,
    pub range: Option<f64>,
    pub range_min: f64,
    pub range_max: f64,
    pub range_small: f64,
    pub range_large: f64,
    pub range_read_only: bool,
    pub value_read_only: bool,
    pub modal: bool,
}
impl ElementInfo {
    /// F6, Tab or an arrow key has moved the focus here.
    #[cfg(not(feature = "release"))]
    pub fn has_key_focus(&self) -> bool {
        FOCUS.get() == Some(self.node)
    }
    pub fn new(
        surface: Surface,
        index: u32,
        sub: u32,
        control_type: UIA_CONTROLTYPE_ID,
        name: impl Into<String>,
        rect: [f32; 4],
    ) -> Self {
        Self {
            node: Node::chrome(surface, index, sub),
            parent: Node::ROOT,
            control_type: control_type.0,
            name: name.into(),
            help: String::new(),
            accel: String::new(),
            rect,
            enabled: true,
            focusable: false,
            focused: false,
            invoke: false,
            selection: false,
            selection_multiple: false,
            selection_required: false,
            selected: None,
            toggle: None,
            expanded: None,
            sidebar_hit: None,
            value: None,
            range: None,
            range_min: 0.,
            range_max: 100.,
            range_small: 0.,
            range_large: 0.,
            range_read_only: true,
            value_read_only: true,
            modal: false,
        }
    }
    pub fn parent(mut self, surface: Surface, index: u32, sub: u32) -> Self {
        self.parent = Node::chrome(surface, index, sub);
        self.parent.pane = self.node.pane;
        self.parent.generation = self.node.generation;
        self
    }
    pub fn scoped(mut self, pane: crate::workspace::PaneId, generation: u64) -> Self {
        self.node.pane = pane;
        self.node.generation = generation;
        if self.parent != Node::ROOT {
            self.parent.pane = pane;
            self.parent.generation = generation;
        }
        self
    }
    pub fn set_generation(&mut self, generation: u64) {
        self.node.generation = generation;
    }
    pub fn set_parent_generation(&mut self, generation: u64) {
        self.parent.generation = generation;
    }
}

pub(super) fn snapshot(app: &App) -> Vec<Arc<ElementInfo>> {
    if app.tool.is_some() {
        return Vec::new();
    }
    debug_assert_eq!(Surface::ALL.len(), 21);
    let surfaces = [
        Surface::Tabs,
        Surface::AddressBar,
        Surface::CommandBar,
        Surface::Search,
        Surface::Sidebar,
        Surface::Preview,
        Surface::Shelf,
        Surface::GitBar,
        Surface::StatusBar,
        Surface::Progress,
        Surface::Toast,
        Surface::NavPopup,
        Surface::Palette,
        Surface::IconPicker,
        Surface::Help,
        Surface::Dialog,
        Surface::ArchivePassword,
        Surface::DiskUsage,
    ];
    let dirty = if active() {
        CACHE.with(|s| s.borrow().dirty)
    } else {
        u32::MAX
    };
    for surface in surfaces {
        if dirty & (1 << surface as u32) == 0 {
            continue;
        }
        let next = match surface {
            Surface::Tabs => app.tab_elements(),
            Surface::CommandBar => app.command_bar_elements(),
            Surface::AddressBar => address_elements(app),
            Surface::Sidebar => app.sidebar_elements(),
            Surface::StatusBar => status_elements(app),
            Surface::GitBar => app.git_elements(),
            Surface::Preview => app.preview_elements(),
            Surface::Palette => app.palette_elements(),
            Surface::IconPicker => app.icon_picker_elements(),
            Surface::Help => app.help_elements(),
            Surface::NavPopup => app.nav_popup_elements(),
            Surface::Shelf => app.shelf_elements(),
            Surface::ArchivePassword => password_elements(app),
            Surface::DiskUsage => disk_elements(app),
            Surface::Toast => toast_elements(app),
            Surface::Progress => progress_elements(app),
            Surface::Dialog => super::dialogs::elements(app),
            Surface::Search => app.search_elements(),
            Surface::Settings | Surface::Onboarding | Surface::QuickLook => Vec::new(),
        };
        CACHE.with(|s| {
            let mut s = s.borrow_mut();
            s.elements.retain(
                |e| !matches!(e.node.kind,Kind::Chrome { surface: old,.. } if old == surface),
            );
            s.elements.extend(next.into_iter().map(Arc::new));
            s.dirty &= !(1 << surface as u32);
        });
    }
    if surfaces
        .iter()
        .any(|surface| dirty & (1 << *surface as u32) != 0)
    {
        CACHE.with(|s| s.borrow_mut().elements.sort_by_key(|e| {
            surfaces.iter().position(|surface| matches!(e.node.kind, Kind::Chrome { surface: current, .. } if current == *surface)).unwrap_or(usize::MAX)
        }));
    }
    let out = CACHE.with(|s| s.borrow().elements.clone());
    if let Some(old) = FOCUS.get() {
        let current=out.iter().find(|e| e.node==old)
            .or_else(|| out.iter().find(|e| matches!((e.node.kind,old.kind),(Kind::Chrome {surface:Surface::Tabs,index,sub:0},Kind::Chrome {surface:Surface::Tabs,..}) if index==app.win.panes.active_tab().id.0)))
            .or_else(|| out.iter().find(|e| e.focusable && e.enabled && matches!((e.node.kind,old.kind),(Kind::Chrome {surface:a,..},Kind::Chrome {surface:b,..}) if a==b)));
        FOCUS.set(current.map(|e| e.node));
        RING.set(
            current
                .filter(|_| !app.nav_popup.popup.is_open() && !has_own_focus(app))
                .map(|e| e.rect),
        );
    }
    out
}
fn address_elements(app: &App) -> Vec<ElementInfo> {
    let mut out = Vec::new();
    let strings = app.win.active().model.strings;
    let bindings = super::super::hub::bindings();
    let scale = app.ui.dpi().max(96) as f32 / 96.;
    for pane in app.win.panes.visible() {
        let Some(p) = app.win.panes.get(pane) else {
            continue;
        };
        let bank = app.ui.bank(app.slot_of(pane));
        let rect = |id| {
            app.ui
                .rects
                .get(id)
                .map(|r| [r.left, r.top, r.right, r.bottom].map(|v| v as f32 / scale))
                .unwrap_or_default()
        };
        let mut root = ElementInfo::new(
            Surface::AddressBar,
            0,
            0,
            UIA_GroupControlTypeId,
            strings.t(oriel_core::catalogue::Key::Uia_Address),
            rect(bank.path),
        )
        .scoped(pane, p.model.uia_generation);
        root.help = if p.search.is_whole_computer() {
            p.search.scope.label(p.model.strings).into_owned()
        } else {
            p.navigation.current.to_string_lossy().into_owned()
        };
        root.focusable = true;
        root.invoke = true;
        root.value = Some(root.help.clone());
        out.push(root);
        for (i, (id, command)) in bank
            .nav()
            .into_iter()
            .zip([
                "span.navigate.back",
                "span.navigate.forward",
                "span.navigate.up",
                "span.view.refresh",
            ])
            .enumerate()
        {
            let mut e = ElementInfo::new(
                Surface::AddressBar,
                0,
                i as u32 + 1,
                UIA_ButtonControlTypeId,
                strings.navigation[i],
                rect(id),
            )
            .parent(Surface::AddressBar, 0, 0)
            .scoped(pane, p.model.uia_generation);
            e.focusable = true;
            e.invoke = true;
            e.enabled = app.ui.tree.get(id).is_some_and(|e| e.enabled);
            e.accel = accelerator(&bindings, command);
            out.push(e);
        }
        if let Some(id) = bank.copy {
            let mut e = ElementInfo::new(
                Surface::AddressBar,
                0,
                5,
                UIA_ButtonControlTypeId,
                strings.t(oriel_core::catalogue::Key::CopyPath),
                rect(id),
            )
            .parent(Surface::AddressBar, 0, 0)
            .scoped(pane, p.model.uia_generation);
            e.invoke = true;
            e.focusable = true;
            e.enabled = app.ui.tree.get(id).is_some_and(|e| e.enabled);
            out.push(e);
        }
        // Native address EDIT remains an HWND child. Do not create an Edit proxy.
        if app.edit_owner != Some(pane) {
            for (piece, name, rect, enabled) in p.address.accessibility_pieces() {
                let mut e = ElementInfo::new(
                    Surface::AddressBar,
                    piece as u32 + 1,
                    0,
                    UIA_ButtonControlTypeId,
                    name.clone(),
                    rect,
                )
                .parent(Surface::AddressBar, 0, 0)
                .scoped(pane, p.model.uia_generation);
                if !enabled {
                    e.control_type = UIA_TextControlTypeId.0;
                    e.help = p
                        .address
                        .accessibility_hidden_ancestors()
                        .map(|(_, s)| s.label.as_str())
                        .collect::<Vec<_>>()
                        .join(" › ");
                }
                e.invoke = enabled;
                e.focusable = enabled;
                out.push(e);
                if let Some((_, _, rect)) = p.address.chevron(piece) {
                    let mut e = ElementInfo::new(
                        Surface::AddressBar,
                        piece as u32 + 1,
                        1,
                        UIA_SplitButtonControlTypeId,
                        name,
                        rect,
                    )
                    .parent(Surface::AddressBar, 0, 0)
                    .scoped(pane, p.model.uia_generation);
                    e.focusable = true;
                    e.expanded = Some(
                        app.nav_popup.popup.is_open()
                            && app.nav_popup.popup.pane == Some(pane)
                            && app.nav_popup.popup.anchor == rect,
                    );
                    out.push(e);
                }
            }
            for (index, segment) in p.address.accessibility_hidden_ancestors() {
                let mut e = ElementInfo::new(
                    Surface::AddressBar,
                    index as u32 + 1,
                    2,
                    UIA_ButtonControlTypeId,
                    segment.label.clone(),
                    [0.; 4],
                )
                .parent(Surface::AddressBar, 0, 0)
                .scoped(pane, p.model.uia_generation);
                e.invoke = true;
                out.push(e);
            }
        }
    }
    out
}
fn status_elements(app: &App) -> Vec<ElementInfo> {
    let p = app.win.active();
    let scale = app.ui.dpi().max(96) as f32 / 96.;
    let rect = app.win.services.status.rect.map(|v| v / scale);
    let mut out = vec![ElementInfo::new(
        Surface::StatusBar,
        0,
        0,
        UIA_StatusBarControlTypeId,
        p.model.strings.t(oriel_core::catalogue::Key::Uia_StatusBar),
        rect,
    )];
    for (i, (name, rect)) in app
        .win
        .services
        .status
        .accessibility_segments()
        .into_iter()
        .enumerate()
    {
        out.push(
            ElementInfo::new(
                Surface::StatusBar,
                i as u32 + 1,
                0,
                UIA_TextControlTypeId,
                name,
                rect,
            )
            .parent(Surface::StatusBar, 0, 0),
        );
    }
    out
}
/// The disk usage page's buttons and treemap, and the drive cards' buttons on Home.
fn disk_elements(app: &App) -> Vec<ElementInfo> {
    use crate::pane::{disk_page, special::Location};
    use oriel_core::catalogue::Key;
    let mut out = Vec::new();
    for id in app.win.panes.visible() {
        let Some(p) = app.win.panes.get(id) else {
            continue;
        };
        let strings = p.model.strings;
        let button = |sub: usize, name: String, rect| {
            let mut e = ElementInfo::new(
                Surface::DiskUsage,
                id.0,
                sub as u32,
                UIA_ButtonControlTypeId,
                name,
                rect,
            )
            .scoped(id, 0);
            e.focusable = true;
            e.invoke = true;
            e
        };
        if p.log_page.open {
            continue;
        }
        if p.location == Location::Home {
            for (i, card) in p.home_page.cards.iter().enumerate() {
                let Some(rect) = p.home_page.disk_rect(i) else {
                    continue;
                };
                let shown = p.home_page.rect;
                if rect[1] >= shown[1] && rect[3] <= shown[3] {
                    let name = format!("{} – {}", strings.t(Key::Disk_Show), card.path.display());
                    out.push(button(i, name, rect));
                }
            }
        } else if let Some(d) = &p.disk {
            for (i, b) in d.page.buttons.iter().enumerate() {
                let mut e = button(i, b.name.clone(), b.rect);
                if let disk_page::Hit::Measure(metric) = b.hit {
                    e.toggle = Some(metric == d.request.metric);
                }
                out.push(e);
            }
            if let Some(name) = d.map_name(strings) {
                out.push(
                    ElementInfo::new(
                        Surface::DiskUsage,
                        id.0,
                        1000,
                        UIA_ImageControlTypeId,
                        name,
                        d.page.layout.map,
                    )
                    .scoped(id, 0),
                );
            }
        }
    }
    out
}
fn password_elements(app: &App) -> Vec<ElementInfo> {
    let p = app.win.active();
    let scale = app.g.dpi().max(96.) / 96.;
    let Some(boxes) = p.password_boxes(scale) else {
        return vec![];
    };
    let Some(field) = boxes.visible() else {
        return vec![];
    };
    let state = &p.model.panel.password;
    let strings = p.model.strings;
    let mut prompt = ElementInfo::new(
        Surface::ArchivePassword,
        p.id.0,
        0,
        UIA_TextControlTypeId,
        strings.t(state.hint()),
        field.map(|v| v / scale),
    );
    prompt.node.pane = p.id;
    let mut out = vec![prompt];
    if let Some(r) = crate::pane::password::intersection(boxes.button, boxes.clip) {
        let mut button = ElementInfo::new(
            Surface::ArchivePassword,
            p.id.0,
            1,
            UIA_ButtonControlTypeId,
            strings.t(state.action()),
            r.map(|v| v / scale),
        );
        button.node.pane = p.id;
        button.enabled = !state.busy;
        button.focusable = true;
        button.focused = state.button;
        button.invoke = true;
        out.push(button);
    }
    out
}
fn toast_elements(app: &App) -> Vec<ElementInfo> {
    app.win
        .services
        .ops
        .toast
        .accessibility()
        .map(|(text, rect)| {
            let mut out = vec![ElementInfo::new(
                Surface::Toast,
                0,
                0,
                UIA_TextControlTypeId,
                text,
                rect,
            )];
            if let Some(action) = &app.win.services.ops.toast.action {
                let buttons = app.win.services.ops.toast.button_rects(rect);
                let mut button = ElementInfo::new(
                    Surface::Toast,
                    1,
                    0,
                    UIA_ButtonControlTypeId,
                    app.win.active().model.strings.t(match action {
                        ToastAction::Update(notice) => notice.label(),
                        ToastAction::OpenFolder(_) => Key::Settings_OpenFolder,
                        ToastAction::ChangeSearchShortcut => Key::Text_OpenSettings,
                    }),
                    buttons.map_or(rect, |pair| pair[0]),
                )
                .parent(Surface::Toast, 0, 0);
                button.focusable = true;
                button.invoke = true;
                out.push(button);
                if let Some([_, close]) = buttons {
                    let mut button = ElementInfo::new(
                        Surface::Toast,
                        2,
                        0,
                        UIA_ButtonControlTypeId,
                        app.win.active().model.strings.t(Key::Icon_Close),
                        close,
                    )
                    .parent(Surface::Toast, 0, 0);
                    button.focusable = true;
                    button.invoke = true;
                    out.push(button);
                }
            }
            out
        })
        .unwrap_or_default()
}
fn progress_elements(app: &App) -> Vec<ElementInfo> {
    let panel = &app.win.services.ops.panel;
    let Some(card) = panel.rect() else {
        return Vec::new();
    };
    let s = app.win.active().model.strings;
    let mut out = vec![ElementInfo::new(
        Surface::Progress,
        0,
        0,
        UIA_PaneControlTypeId,
        s.panel_title(),
        card,
    )];
    if panel.show_cancel_all() {
        let mut cancel_all = ElementInfo::new(
            Surface::Progress,
            0,
            3,
            UIA_ButtonControlTypeId,
            s.cancel_all(),
            panel.cancel_all_rect(card),
        )
        .parent(Surface::Progress, 0, 0);
        cancel_all.focusable = true;
        cancel_all.invoke = true;
        cancel_all.enabled = panel.any_cancellable();
        out.push(cancel_all);
    }
    for part in panel.download_parts() {
        let button = part.action().is_some();
        let kind = if button {
            UIA_ButtonControlTypeId
        } else {
            UIA_TextControlTypeId
        };
        let mut e = ElementInfo::new(
            Surface::Progress,
            part.index,
            4,
            kind,
            part.accessible.as_deref().unwrap_or(&part.name),
            part.rect,
        )
        .parent(Surface::Progress, 0, 0);
        e.invoke = button;
        e.focusable = button;
        out.push(e);
    }
    for crate::pane::progress::AccessibleRow {
        row,
        rect,
        pause,
        cancel,
    } in panel.accessibility_rows()
    {
        let mut e = ElementInfo::new(
            Surface::Progress,
            0,
            0,
            UIA_ProgressBarControlTypeId,
            row.description.clone(),
            rect,
        )
        .parent(Surface::Progress, 0, 0);
        e.set_generation(row.id);
        if row.is_emptying_bin() {
            out.push(e);
            continue;
        }
        e.range = Some(row.percent.clamp(0., 100.));
        e.help = [
            row.current.as_str(),
            row.speed.as_str(),
            row.remaining.as_str(),
        ]
        .join("\n");
        out.push(e);
        for (sub, label, rect, enabled) in [
            (
                1,
                if row.status == oriel_ops::manager::Status::Paused {
                    s.panel_resume()
                } else {
                    s.panel_pause()
                },
                pause,
                row.can_pause(),
            ),
            (2, s.panel_cancel(), cancel, row.can_cancel()),
        ] {
            if sub == 1 && !row.show_pause {
                continue;
            }
            let mut e = ElementInfo::new(
                Surface::Progress,
                0,
                sub,
                UIA_ButtonControlTypeId,
                label,
                rect,
            )
            .parent(Surface::Progress, 0, 0);
            e.set_generation(row.id);
            e.parent.generation = row.id;
            e.enabled = enabled;
            e.focusable = true;
            e.invoke = true;
            out.push(e);
        }
    }
    out
}
pub(super) fn element(app: &App, node: Node) -> Result<ElementInfo> {
    snapshot(app)
        .into_iter()
        .find(|e| e.node == node)
        .map(|e| {
            let mut e = (*e).clone();
            e.focused |= !app.nav_popup.popup.is_open()
                && !has_own_focus(app)
                && FOCUS.get() == Some(e.node);
            e
        })
        .ok_or_else(|| Error::from_hresult(UNAVAILABLE))
}
pub(super) fn roots(app: &App) -> Vec<(Node, [f64; 4])> {
    let origin = model::origin(app);
    let scale = app.ui.dpi().max(96) as f32 / 96.0;
    snapshot(app)
        .into_iter()
        .filter(|e| e.parent == Node::ROOT)
        .map(|e| (e.node, model::screen(e.rect, origin, scale)))
        .collect()
}
pub(super) fn children(app: &App, node: Node) -> Result<Vec<Node>> {
    let elements = snapshot(app);
    if !elements.iter().any(|e| e.node == node) {
        return Err(UNAVAILABLE.into());
    }
    let mut children = elements
        .into_iter()
        .filter(|e| e.parent == node)
        .collect::<Vec<_>>();
    children.sort_by(|a, b| visual_order(a, b));
    Ok(children.into_iter().map(|e| e.node).collect())
}
fn visual_order(a: &ElementInfo, b: &ElementInfo) -> std::cmp::Ordering {
    let offscreen = |e: &ElementInfo| e.rect[2] <= e.rect[0] || e.rect[3] <= e.rect[1];
    offscreen(a)
        .cmp(&offscreen(b))
        .then(a.rect[1].total_cmp(&b.rect[1]))
        .then(a.rect[0].total_cmp(&b.rect[0]))
}
pub(super) fn data(app: &App, node: Node) -> Result<model::Data> {
    let e = element(app, node)?;
    let mut data = model::Data::new(
        Some(e.parent),
        e.name,
        model::screen(
            e.rect,
            model::origin(app),
            app.ui.dpi().max(96) as f32 / 96.0,
        ),
    );
    data.help = e.help;
    data.focus = e.focused;
    data.selected = e.selected.unwrap_or(false);
    data.expanded = e.expanded;
    Ok(data)
}
pub(super) fn focus(app: &mut App, node: Node) -> Result<()> {
    if matches!(
        node.kind,
        Kind::Chrome {
            surface: Surface::Progress,
            sub: 1 | 2,
            ..
        }
    ) {
        app.win.services.ops.panel.reveal_job(node.generation);
    }
    if let Kind::Chrome {
        surface: Surface::Tabs,
        index,
        ..
    } = node.kind
    {
        if index > 0 {
            app.reveal_tab_focus(index);
        }
    }
    if matches!(
        node.kind,
        Kind::Chrome {
            surface: Surface::Sidebar,
            ..
        }
    ) {
        if let Ok(item) = element(app, node) {
            if let Some(hit) = item.sidebar_hit {
                app.reveal_sidebar_hit(hit);
            }
        }
    }
    let e = element(app, node)?;
    if !e.enabled {
        return Err(HRESULT(UIA_E_ELEMENTNOTENABLED as i32).into());
    }
    if !e.focusable {
        return Err(windows::Win32::Foundation::E_INVALIDARG.into());
    }
    if matches!(
        node.kind,
        Kind::Chrome {
            surface: Surface::Dialog,
            ..
        }
    ) {
        super::dialogs::focus(app, node);
    }
    if let Kind::Chrome {
        surface: Surface::Preview,
        sub: 300..310,
        ..
    } = node.kind
    {
        if let Kind::Chrome { sub, .. } = node.kind {
            app.activate_preview_element(node.pane, sub);
        }
    }
    if matches!(
        node.kind,
        Kind::Chrome {
            surface: Surface::Preview,
            ..
        }
    ) {
        app.focus_preview_region(node.pane);
    } else {
        app.blur_preview();
        if matches!(
            node.kind,
            Kind::Chrome {
                surface: Surface::AddressBar | Surface::GitBar,
                ..
            }
        ) {
            app.activate_pane(node.pane, false);
        }
    }
    if matches!(
        node.kind,
        Kind::Chrome {
            surface: Surface::Shelf,
            ..
        }
    ) {
        app.focus_shelf_keyboard();
    } else {
        app.blur_shelf_keyboard();
    }
    FOCUS.set(Some(node));
    RING.set(Some(e.rect));
    app.ui.input.focused = None;
    app.ui.input.keyboard_cues = true;
    REVISION.set(REVISION.get().wrapping_add(1));
    super::super::changed(app, true);
    let _ = super::super::platform::post_with(app.hwnd, WM_UIA, 4);
    Ok(())
}
pub(super) fn current_focus(app: &App) -> Option<Node> {
    if has_own_focus(app)
        || app.nav_popup.popup.is_open()
        || app.help.is_some()
        || app.ui.input.focused == Some(app.ui.sidebar)
        || app.win.services.ops.dialog.is_some()
        || app.win.services.ops.batch.is_some()
    {
        return snapshot(app)
            .into_iter()
            .rev()
            .find(|e| e.focused)
            .map(|e| e.node);
    }
    FOCUS.get().filter(|n| element(app, *n).is_ok())
}
pub(super) fn is_focused(app: &App, e: &ElementInfo) -> bool {
    e.focused
        || !app.nav_popup.popup.is_open() && !has_own_focus(app) && FOCUS.get() == Some(e.node)
}
/// A card is open that keeps track itself of what is focused on it.
fn has_own_focus(app: &App) -> bool {
    app.palette.is_open() || app.icon_picker.is_some()
}
pub(super) fn selection_container(app: &App, node: Node) -> Result<Node> {
    let elements = snapshot(app);
    let mut current = node;
    for _ in 0..elements.len() {
        let e = elements
            .iter()
            .find(|e| e.node == current)
            .ok_or_else(|| Error::from_hresult(UNAVAILABLE))?;
        if current != node && e.selection {
            return Ok(current);
        }
        current = e.parent;
    }
    Err(windows::Win32::Foundation::E_INVALIDARG.into())
}
/// Focuses the element with this index, if it exists and can take focus.
pub(in crate::window) fn focus_index(app: &mut App, surface: Surface, index: u32) -> bool {
    let node = snapshot(app).iter().map(|e| e.node).find(|n| {
        matches!(n.kind, Kind::Chrome { surface: s, index: i, sub: 0 } if s == surface && i == index)
    });
    node.is_some_and(|node| focus(app, node).is_ok())
}
pub(in crate::window) fn focus_first(app: &mut App, surface: Surface) -> bool {
    let elements = snapshot(app);
    let eligible = |e: &Arc<ElementInfo>| {
        e.focusable
            && e.enabled
            && matches!(e.node.kind,Kind::Chrome { surface:s,.. } if s == surface)
    };
    let first = if matches!(
        surface,
        Surface::AddressBar | Surface::Preview | Surface::GitBar
    ) {
        elements
            .iter()
            .find(|e| eligible(e) && e.node.pane == app.win.panes.active_id())
            .or_else(|| elements.iter().find(|e| eligible(e)))
    } else {
        elements.iter().find(|e| eligible(e))
    };
    first.is_some_and(|e| focus(app, e.node).is_ok())
}
fn key(app: &mut App, chord: crate::command::KeyChord) -> Option<(Node, bool)> {
    if chord.ctrl || chord.alt {
        return None;
    }
    let (surface, _, _) = focused()?;
    if surface == Surface::Progress && matches!(chord.vk, 33 | 34) {
        let panel = &mut app.win.services.ops.panel;
        if let Some(card) = panel.rect() {
            let step = (card[3] - card[1] - 50.).max(48.);
            panel.wheel(if chord.vk == 33 { step } else { -step });
            super::progress_changed();
            super::super::changed(app, true);
            return Some((Node::ROOT, false));
        }
    }
    if surface == Surface::GitBar && app.git_keyboard(chord) {
        return Some((Node::ROOT, false));
    }
    if chord.vk == 27 {
        clear_focus();
        app.with_pane(|p, ctx| p.focus_pane_content(ctx));
        super::super::changed(app, true);
        return Some((Node::ROOT, false));
    }
    let items: Vec<_> = snapshot(app)
        .into_iter()
        .filter(|e| {
            e.focusable
                && e.enabled
                && matches!(e.node.kind,Kind::Chrome { surface:s,.. } if s == surface ||
                    matches!(surface, Surface::Progress | Surface::Toast) && matches!(s, Surface::Progress | Surface::Toast))
        })
        .collect();
    let selected = items.iter().position(|e| FOCUS.get() == Some(e.node));
    if surface == Surface::Progress && selected.is_none() && matches!(chord.vk, 13 | 32) {
        // Page scrolling and completion can both retire the focused action.
        // Never redirect Enter to a different task.
        focus_first(app, surface);
        return Some((Node::ROOT, false));
    }
    let index = selected.unwrap_or(0);
    if surface == Surface::Sidebar && matches!(chord.vk, 37 | 39) {
        if let Some(e) = items.get(index) {
            if let Some(expanded) = e.expanded {
                return Some((e.node, expanded != (chord.vk == 39)));
            }
        }
    }
    if matches!(chord.vk, 13 | 32) {
        return items.get(index).map(|e| (e.node, true));
    }
    let next = match chord.vk {
        36 => 0,
        35 => items.len().saturating_sub(1),
        37 | 38 => index.saturating_sub(1),
        39 | 40 => (index + 1).min(items.len().saturating_sub(1)),
        9 if chord.shift => index
            .checked_sub(1)
            .unwrap_or(items.len().saturating_sub(1)),
        9 => {
            if index + 1 < items.len() {
                index + 1
            } else {
                0
            }
        }
        _ => return None,
    };
    let node = items.get(next)?.node;
    focus(app, node).ok()?;
    Some((node, false))
}
pub(in crate::window) fn keyboard(chord: crate::command::KeyChord) -> bool {
    if chord.shift && !chord.ctrl && !chord.alt && chord.vk == 121 {
        return context();
    }
    if focused().is_none() {
        if chord.vk == 9 && !chord.ctrl && !chord.alt {
            return super::super::with_app(|app| {
                if app.ui.input.focused != Some(app.ui.content) || app.strip_blocked() {
                    return false;
                }
                // Explicit key dispatch only; never runs on paint/nav/scroll/load.
                focus_first(app, Surface::Progress) || focus_first(app, Surface::Toast)
            })
            .unwrap_or(false);
        }
        return false;
    }
    if super::super::with_app(|a| a.strip_blocked() || a.with_pane(|p, _| p.overlay_modal()))
        .unwrap_or(true)
    {
        clear_focus();
        return false;
    }
    let outcome = super::super::with_app(|a| key(a, chord)).flatten();
    if let Some((node, activate)) = outcome {
        if activate {
            run_deferred(node, Deferred::Invoke(node));
        }
        super::super::host::sync_focus(false);
        true
    } else {
        false
    }
}
pub(in crate::window) fn context() -> bool {
    let target = super::super::with_app(|a| {
        let node = FOCUS.get()?;
        let e = element(a, node).ok()?;
        let origin = model::origin(a);
        let scale = a.ui.dpi().max(96) as f64 / 96.;
        Some((
            node,
            e.sidebar_hit,
            windows::Win32::Foundation::POINT {
                x: (origin[0] + e.rect[0] as f64 * scale) as i32,
                y: (origin[1] + e.rect[3] as f64 * scale) as i32,
            },
        ))
    })
    .flatten();
    let Some((node, hit, point)) = target else {
        return false;
    };
    match node.kind {
        Kind::Chrome {
            surface: Surface::Tabs,
            index,
            ..
        } if index > 0 => super::super::tab_strip::keyboard_menu(index, point),
        Kind::Chrome {
            surface: Surface::Sidebar,
            ..
        } => {
            if let Some(hit) = hit {
                super::super::sidebar::keyboard_menu(hit, point);
            }
        }
        Kind::Chrome {
            surface: Surface::Shelf,
            index,
            ..
        } if index > 0 => super::super::shelf::keyboard_menu(index as usize - 1, point),
        Kind::Chrome {
            surface: Surface::Preview,
            ..
        } => {
            super::super::with_app(|a| {
                a.preview_key(
                    crate::command::KeyChord {
                        vk: 121,
                        ctrl: false,
                        alt: false,
                        shift: true,
                    },
                    None,
                )
            });
        }
        _ => return false,
    }
    true
}
pub(super) fn run_deferred(node: Node, action: Deferred) -> bool {
    let Some(valid) = super::super::with_app(|a| element(a, node).is_ok_and(|e| e.enabled)) else {
        return false;
    };
    if !valid {
        return true;
    }
    let Kind::Chrome {
        surface,
        index,
        sub,
    } = node.kind
    else {
        return true;
    };
    match surface {
        Surface::Tabs => {
            super::super::with_app(|a| {
                if index == 0 && sub == 1 {
                    a.tab_request(super::super::tabs::TabRequest::NewHome);
                } else if let Some(position) = a.win.panes.tabs.iter().position(|t| t.id.0 == index)
                {
                    a.tab_request(if sub == 1 {
                        super::super::tabs::TabRequest::Close(Some(a.win.panes.tabs[position].id))
                    } else {
                        super::super::tabs::TabRequest::Activate(position)
                    });
                }
            });
        }
        Surface::CommandBar => {
            if index == u32::MAX {
                super::super::host::execute(crate::command::Command::ToggleCommandPalette);
                return true;
            }
            if let Some(hit) = index
                .checked_sub(1)
                .and_then(|i| crate::command_bar::BarHit::ALL.get(i as usize))
                .copied()
            {
                if let (crate::command_bar::BarHit::Overflow, Deferred::Expand(_, open)) =
                    (hit, &action)
                {
                    if let Some(hwnd) = super::super::with_app(|a| a.hwnd) {
                        super::super::command_bar::expand_overflow(hwnd, *open);
                    }
                    return true;
                }
                // Native popup tracking must happen after the provider returned.
                if matches!(action, Deferred::Expand(_, false)) {
                    if super::super::popup::is_open() {
                        // SAFETY: deferred callback on the HWND's UI thread;
                        // only its own native menu loop is active, no APP borrow.
                        let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::EndMenu() };
                    }
                    return true;
                }
                if let Some(hwnd) = super::super::with_app(|a| a.hwnd) {
                    super::super::command_bar::activate(hwnd, hit, true);
                }
            }
        }
        Surface::AddressBar => {
            super::super::with_app(|a| {
                a.activate_pane(node.pane, false);
                if index == 0 {
                    let command = match sub {
                        1 => crate::command::Command::Back,
                        2 => crate::command::Command::Forward,
                        3 => crate::command::Command::Up,
                        4 => crate::command::Command::Refresh,
                        5 => crate::command::Command::PaneCopyPath,
                        0 => crate::command::Command::FocusPath,
                        _ => return,
                    };
                    a.with_pane_id(node.pane, |p, ctx| {
                        if sub == 0 {
                            p.leave_home_for_address(ctx);
                        }
                        p.execute(ctx, &command, sub == 0);
                    });
                } else if sub == 2 {
                    if let Some(path) = a
                        .win
                        .panes
                        .get(node.pane)
                        .and_then(|p| p.address.ancestor_target(index as usize - 1))
                    {
                        a.with_pane_id(node.pane, |p, ctx| {
                            p.navigate_input(ctx, &path.to_string_lossy())
                        });
                    }
                } else if sub == 1 {
                    if matches!(action, Deferred::Expand(_, false)) {
                        let changed = a.nav_popup.close();
                        super::super::changed(a, changed);
                    } else if let Some((_, path, rect)) = a
                        .win
                        .panes
                        .get(node.pane)
                        .and_then(|p| p.address.chevron(index as usize - 1))
                    {
                        a.open_crumb(node.pane, path, rect);
                    }
                } else if let Some(path) = a
                    .win
                    .panes
                    .get(node.pane)
                    .and_then(|p| p.address.target(index as usize - 1))
                {
                    a.with_pane_id(node.pane, |p, ctx| {
                        p.navigate_input(ctx, &path.to_string_lossy())
                    });
                } else {
                    a.with_pane_id(node.pane, |p, ctx| {
                        p.execute(ctx, &crate::command::Command::FocusPath, true)
                    });
                }
            });
            super::super::host::sync_focus(false);
        }
        Surface::Sidebar => {
            super::super::with_app(|a| {
                if let Ok(e) = element(a, node) {
                    if let Some(hit) = e.sidebar_hit {
                        let expand = match action {
                            Deferred::Expand(_, v) => Some(v),
                            _ => None,
                        };
                        a.activate_sidebar_element(hit, expand);
                    }
                }
            });
        }
        Surface::GitBar => {
            super::super::with_app(|a| a.activate_git_element(node.pane));
        }
        Surface::Palette => {
            super::super::palette::execute_accessible_row(index as usize);
        }
        Surface::IconPicker => super::super::icon_picker::invoke(index, sub),
        Surface::NavPopup => {
            super::super::with_app(|a| a.activate_nav_popup_element(index as usize));
        }
        Surface::Shelf => {
            super::super::with_app(|a| a.activate_shelf_element(index, sub));
        }
        Surface::Progress => {
            super::super::with_app(|a| {
                let hit = if sub == 4 {
                    let Some(hit) = a
                        .win
                        .services
                        .ops
                        .panel
                        .download_parts()
                        .iter()
                        .find(|part| part.index == index)
                        .and_then(|part| part.action())
                    else {
                        return;
                    };
                    hit
                } else if sub == 3 {
                    crate::pane::progress::Hit::CancelAll
                } else if sub == 1 {
                    crate::pane::progress::Hit::Pause(node.generation)
                } else {
                    crate::pane::progress::Hit::Cancel(node.generation)
                };
                a.with_pane(|p, ctx| p.progress_action(ctx, hit));
            });
        }
        Surface::DiskUsage => {
            super::super::with_app(|a| {
                a.with_pane_id(node.pane, |p, ctx| {
                    let hit =
                        p.s.disk
                            .as_ref()
                            .map(|d| d.page.buttons.get(sub as usize).map(|b| b.hit));
                    match hit {
                        Some(Some(hit)) => p.disk_activate(ctx, hit),
                        Some(None) => {}
                        None => p.open_home_disk(Some(sub as usize)),
                    }
                });
            });
        }
        Surface::ArchivePassword => {
            if sub == 1 {
                super::super::password::submit();
            }
        }
        Surface::Toast => {
            let button = if index == 2 {
                ToastButton::Close
            } else {
                ToastButton::Action
            };
            super::super::crash_notice::activate_toast(button);
        }
        Surface::Preview => {
            if sub == 101 {
                if let Some(hwnd) = super::super::with_app(|a| a.hwnd) {
                    super::super::preview::accessible_page_edit(hwnd, node.pane);
                }
            } else {
                super::super::with_app(|a| a.activate_preview_element(node.pane, sub));
            }
        }
        Surface::Dialog => {
            super::super::with_app(|a| super::dialogs::activate(a, index, sub));
        }
        Surface::Search => {
            if index == 0 {
                super::super::search::focus();
            }
        }
        Surface::StatusBar
        | Surface::Help
        | Surface::Settings
        | Surface::Onboarding
        | Surface::QuickLook => {}
    }
    true
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn uia_scoped_chrome_parent_is_independent_of_builder_order() {
        let make = || {
            ElementInfo::new(
                Surface::Settings,
                4,
                0,
                UIA_CheckBoxControlTypeId,
                "Toggle",
                [0.; 4],
            )
        };
        let first = make()
            .parent(Surface::Settings, 3, 0)
            .scoped(crate::workspace::PaneId(9), 42);
        let second = make()
            .scoped(crate::workspace::PaneId(9), 42)
            .parent(Surface::Settings, 3, 0);
        assert_eq!(first.parent, second.parent);
        let mut control = second;
        control.set_parent_generation(0);
        assert_eq!(control.parent.pane, crate::workspace::PaneId(9));
        assert_eq!(control.parent.generation, 0);
    }
    #[test]
    fn uia_toolbar_shortcut_does_not_precede_the_visible_toggle() {
        let toggle = ElementInfo::new(
            Surface::CommandBar,
            crate::command_bar::BarHit::DirectDetails as u32 + 1,
            0,
            UIA_ButtonControlTypeId,
            "Details",
            [10., 64., 40., 90.],
        );
        let launcher = ElementInfo::new(
            Surface::CommandBar,
            u32::MAX,
            0,
            UIA_ButtonControlTypeId,
            "Palette",
            [0.; 4],
        );
        let mut children = [launcher, toggle];
        children.sort_by(visual_order);
        assert_eq!(children[0].name, "Details");
    }
    #[test]
    fn uia_accelerator_uses_the_current_binding_formatter_and_unbound_state() {
        let mut bindings = crate::command::Bindings::default();
        assert_eq!(accelerator(&bindings, "span.navigate.back"), "Alt+Left");
        assert!(bindings.set("span.edit.copy", vec!["Ctrl+Alt+B".parse().unwrap()]));
        assert_eq!(accelerator(&bindings, "span.edit.copy"), "Ctrl+Alt+B");
        bindings.set("span.edit.copy", Vec::new());
        assert!(accelerator(&bindings, "span.edit.copy").is_empty());
    }
}
