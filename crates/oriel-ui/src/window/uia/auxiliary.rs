//! Plain snapshots for non-App owner threads; same link, heap hop, provider and monitor.
use super::*;
use chrome::ElementInfo;

pub(in crate::window) enum Action {
    Focus,
    Select,
    Invoke,
    Expand(bool),
    Range(f64),
    Value(String),
}
pub(in crate::window) struct WindowSnapshot {
    pub name: String,
    pub rect: [f32; 4],
    pub elements: Vec<ElementInfo>,
}
pub(in crate::window) trait SurfaceState {
    fn accessibility_page(&self) -> u32;
    fn accessibility_snapshot(&self, epoch: u32) -> WindowSnapshot;
    fn accessibility_action(&mut self, index: u32, sub: u32, action: Action) -> Result<()>;
}
impl SurfaceState for super::super::settings_window::State {
    fn accessibility_page(&self) -> u32 {
        self.accessibility_page()
    }
    fn accessibility_snapshot(&self, epoch: u32) -> WindowSnapshot {
        self.accessibility_snapshot(epoch)
    }
    fn accessibility_action(&mut self, index: u32, sub: u32, action: Action) -> Result<()> {
        self.accessibility_action(index, sub, action)
    }
}
fn access_owner<R>(
    link: &WindowLink,
    f: impl FnOnce(&mut dyn SurfaceState) -> Result<R>,
) -> Result<R> {
    match link.owner {
        Owner::Settings => {
            super::super::settings_window::accessibility_access(link.hwnd(), link.window, |s| f(s))
        }
        Owner::Onboarding => super::super::onboarding::accessibility_access(link.hwnd(), f),
        Owner::QuickLook => super::super::preview::quicklook::accessibility_access(link.hwnd(), f),
        Owner::Main => Err(UNAVAILABLE.into()),
    }
}
struct Cache {
    revision: u64,
    page: u32,
    epoch: u32,
    parked: bool,
    elements: Vec<Arc<ElementInfo>>,
}
pub(super) struct ContextState {
    ready: Cell<bool>,
    revision: Cell<u64>,
    cache: RefCell<Cache>,
    identities: RefCell<HashMap<String, u64>>,
    focus: Cell<Option<Node>>,
    ring: Cell<Option<[f32; 4]>>,
}
impl Default for ContextState {
    fn default() -> Self {
        Self {
            ready: Cell::new(false),
            revision: Cell::new(0),
            cache: RefCell::new(Cache {
                revision: u64::MAX,
                page: u32::MAX,
                epoch: 0,
                parked: false,
                elements: Vec::new(),
            }),
            identities: RefCell::new(HashMap::new()),
            focus: Cell::new(None),
            ring: Cell::new(None),
        }
    }
}
static READY: context::Local<Cell<bool>> = context::Local::new(|c| &c.auxiliary.ready);
static REVISION: context::Local<Cell<u64>> = context::Local::new(|c| &c.auxiliary.revision);
static CACHE: context::Local<RefCell<Cache>> = context::Local::new(|c| &c.auxiliary.cache);
static IDENTITIES: context::Local<RefCell<HashMap<String, u64>>> =
    context::Local::new(|c| &c.auxiliary.identities);
static FOCUS: context::Local<Cell<Option<Node>>> = context::Local::new(|c| &c.auxiliary.focus);
static RING: context::Local<Cell<Option<[f32; 4]>>> = context::Local::new(|c| &c.auxiliary.ring);
pub(in crate::window) fn first_frame(hwnd: HWND) {
    context::bind_default(hwnd);
    READY.set(true);
}
pub(super) fn ready() -> bool {
    READY.get()
}
pub(in crate::window) fn has_focus_override() -> bool {
    active() && FOCUS.get().is_some()
}
pub(in crate::window) fn take_focus() -> Option<(u32, u32)> {
    if !active() {
        return None;
    }
    RING.set(None);
    FOCUS.replace(None).and_then(|n| match n.kind {
        node::Kind::Chrome { index, sub, .. } => Some((index, sub)),
        _ => None,
    })
}
pub(in crate::window) fn draw_focus(frame: &oriel_render::Frame<'_>) {
    if !active() {
        return;
    }
    if let Some(rect) = RING.get() {
        let p = crate::theme::palette();
        frame.rounded_outline(rect, 4., p.focus_stroke_width, p.focus_visual);
    }
}
pub(in crate::window) fn invalidate() {
    if active() {
        REVISION.set(REVISION.get().wrapping_add(1));
    }
}
pub(in crate::window) fn identity(id: &str) -> u64 {
    IDENTITIES.with(|slot| {
        let mut ids = slot.borrow_mut();
        let next = ids.len() as u64 + 1;
        *ids.entry(id.into()).or_insert(next)
    })
}
pub(super) fn forget() {
    FOCUS.set(None);
    RING.set(None);
    CACHE.with(|slot| {
        let mut c = slot.borrow_mut();
        c.elements.clear();
        c.revision = u64::MAX;
    });
    IDENTITIES.with(|slot| slot.borrow_mut().clear());
}
fn refresh(state: &dyn SurfaceState, link: &Arc<WindowLink>) {
    let page = state.accessibility_page();
    let epoch = CACHE.with(|slot| {
        let mut c = slot.borrow_mut();
        if c.revision == REVISION.get() {
            return None;
        }
        if c.page != page {
            c.page = page;
            c.epoch = c.epoch.wrapping_add(1);
        }
        Some(c.epoch)
    });
    let Some(epoch) = epoch else {
        return;
    };
    let mut snapshot = state.accessibility_snapshot(epoch);
    if let Some(focus) = FOCUS.get() {
        if let Some(rect) = apply_focus_override(&mut snapshot.elements, focus) {
            RING.set(Some(rect));
        } else {
            FOCUS.set(None);
            RING.set(None);
        }
    }
    let mut root = ElementInfo::new(
        chrome::Surface::Settings,
        0,
        0,
        UIA_WindowControlTypeId,
        snapshot.name,
        snapshot.rect,
    );
    root.node = Node::ROOT;
    let elements: Vec<_> = std::iter::once(root)
        .chain(snapshot.elements)
        .map(Arc::new)
        .collect();
    super::monitor::observe_external(link, &elements);
    CACHE.with(|slot| {
        let mut c = slot.borrow_mut();
        c.elements = elements;
        c.revision = REVISION.get();
        c.parked = false;
    });
}
fn apply_focus_override(elements: &mut [ElementInfo], focus: Node) -> Option<[f32; 4]> {
    let target = elements.iter().find(|e| e.node == focus)?;
    let (parent, rect) = (target.parent, target.rect);
    // The owning control must still have logical focus. In particular, an
    // EN_SETFOCUS from a native EDIT supersedes an unchecked radio's UIA focus.
    if !elements.iter().any(|e| e.focused && e.parent == parent) {
        return None;
    }
    for e in elements {
        e.focused = e.node == focus;
    }
    Some(rect)
}
pub(in crate::window) fn observe_settings(state: &super::super::settings_window::State) {
    if !active() {
        return;
    }
    if let Some(link) = LINK
        .with(|s| s.borrow().clone())
        .filter(|l| l.owner == Owner::Settings)
    {
        refresh(state, &link);
        super::monitor::post_pending(link.hwnd());
    }
}
pub(in crate::window) fn changed(hwnd: HWND) {
    if !context::any_root() {
        return;
    }
    context::in_window(hwnd, false, || {
        if active() {
            invalidate();
            let _ = super::super::platform::post_with(hwnd, WM_UIA, 0);
        }
    });
}
pub(super) fn observe_owner(link: &Arc<WindowLink>) {
    let _ = access_owner(link, |state| {
        refresh(state, link);
        Ok(())
    });
    monitor::post_pending(link.hwnd());
}
pub(in crate::window) fn parked(hwnd: HWND) {
    if !context::any_root() {
        return;
    }
    context::in_window(hwnd, false, || {
        if !active() {
            return;
        }
        let root = CACHE.with(|c| {
            let mut c = c.borrow_mut();
            c.elements.retain(|e| e.node == Node::ROOT);
            if let Some(root) = c.elements.first_mut() {
                Arc::make_mut(root).rect = [0.; 4];
            }
            c.page = u32::MAX;
            c.epoch = c.epoch.wrapping_add(1);
            c.parked = true;
            c.elements.clone()
        });
        if let Some(link) = LINK.with(|c| c.borrow().clone()) {
            monitor::observe_external(&link, &root);
        }
        invalidate();
    });
}
pub(super) struct Snapshot<'a> {
    elements: &'a [Arc<ElementInfo>],
}
impl Snapshot<'_> {
    pub fn element(&self, node: Node) -> Result<&ElementInfo> {
        self.elements
            .iter()
            .find(|e| e.node == node)
            .map(AsRef::as_ref)
            .ok_or_else(|| Error::from_hresult(UNAVAILABLE))
    }
    pub fn data(&self, hwnd: HWND, node: Node) -> Result<model::Data> {
        let e = self.element(node)?;
        let rect = model::screen(e.rect, model::hwnd_origin(hwnd), model::hwnd_scale(hwnd));
        let mut data = model::Data::new(
            (node != Node::ROOT).then_some(e.parent),
            e.name.clone(),
            rect,
        );
        data.help = e.help.clone();
        data.selected = e.selected.unwrap_or(false);
        data.focus = e.focused;
        data.expanded = e.expanded;
        Ok(data)
    }
    fn children(&self, node: Node) -> Result<Vec<Node>> {
        self.element(node)?;
        let mut children: Vec<_> = self
            .elements
            .iter()
            .filter(|e| e.node != Node::ROOT && e.parent == node)
            .collect();
        children.sort_by(|a, b| {
            a.rect[1]
                .total_cmp(&b.rect[1])
                .then(a.rect[0].total_cmp(&b.rect[0]))
        });
        Ok(children.into_iter().map(|e| e.node).collect())
    }
    pub fn navigate(&self, node: Node, direction: i32) -> Result<Option<Node>> {
        let parent = self.element(node)?.parent;
        match direction {
            0 => Ok((node != Node::ROOT).then_some(parent)),
            3 => Ok(self.children(node)?.first().copied()),
            4 => Ok(self.children(node)?.last().copied()),
            1 | 2 if node != Node::ROOT => {
                let siblings = self.children(parent)?;
                let at = siblings
                    .iter()
                    .position(|n| *n == node)
                    .ok_or_else(|| Error::from_hresult(UNAVAILABLE))?;
                let index = if direction == 1 {
                    at.checked_add(1)
                } else {
                    at.checked_sub(1)
                };
                Ok(index.and_then(|i| siblings.get(i).copied()))
            }
            _ => Ok(None),
        }
    }
    pub fn focus(&self) -> Option<Node> {
        self.elements
            .iter()
            .rev()
            .find(|e| e.focused)
            .map(|e| e.node)
    }
    pub fn hit(&self, hwnd: HWND, x: f64, y: f64) -> Option<Node> {
        let origin = model::hwnd_origin(hwnd);
        let scale = model::hwnd_scale(hwnd) as f64;
        self.elements
            .iter()
            .rev()
            .find(|e| {
                let r = model::screen(e.rect, origin, scale as f32);
                x >= r[0] && y >= r[1] && x < r[2] && y < r[3]
            })
            .map(|e| e.node)
    }
    pub fn selection_owner(&self, node: Node) -> Result<Node> {
        let mut parent = self.element(node)?.parent;
        for _ in 0..self.elements.len() {
            let e = self.element(parent)?;
            if e.selection {
                return Ok(parent);
            }
            if parent == Node::ROOT {
                break;
            }
            parent = e.parent;
        }
        Err(windows::Win32::Foundation::E_INVALIDARG.into())
    }
    pub fn selection(&self, node: Node) -> Result<Vec<Node>> {
        self.element(node)?;
        Ok(self
            .elements
            .iter()
            .filter(|e| e.selected == Some(true) && self.selection_owner(e.node).ok() == Some(node))
            .map(|e| e.node)
            .collect())
    }
}
pub(super) fn read<R: Send + 'static>(
    link: &Arc<WindowLink>,
    f: impl FnOnce(&Snapshot<'_>) -> Result<R> + Send + 'static,
) -> Result<R> {
    let owner = link.clone();
    bridge::call(
        link,
        move || {
            let mut callback = Some(f);
            let result = access_owner(&owner, |state| {
                refresh(state, &owner);
                CACHE.with(|slot| {
                    let c = slot.borrow();
                    callback.take().unwrap()(&Snapshot {
                        elements: &c.elements,
                    })
                })
            });
            // A parked HWND remains live while its active Window has been
            // taken out of APP. Answer from its root-only, offscreen snapshot;
            // never revive old children or hide a failure from a live callback.
            let result = if result.as_ref().is_err_and(|e| e.code() == UNAVAILABLE)
                && owner.owner == Owner::QuickLook
                && callback.is_some()
            {
                CACHE.with(|slot| {
                    let c = slot.borrow();
                    if c.parked {
                        callback.take().unwrap()(&Snapshot {
                            elements: &c.elements,
                        })
                    } else {
                        result
                    }
                })
            } else {
                result
            };
            result.inspect_err(|e| {
                if e.code() == BUSY {
                    owner.busy.fetch_add(1, Ordering::Relaxed);
                }
            })
        },
        1000,
    )
}
pub(super) fn act(link: &Arc<WindowLink>, node: Node, action: Action) -> Result<()> {
    if link.owner == Owner::QuickLook {
        let element = read(link, move |s| s.element(node).cloned())?;
        if !element.enabled {
            return Err(HRESULT(UIA_E_ELEMENTNOTENABLED as i32).into());
        }
        let node::Kind::Chrome { index, sub, .. } = node.kind else {
            return Err(windows::Win32::Foundation::E_INVALIDARG.into());
        };
        let owner = link.clone();
        return bridge::call(
            link,
            move || {
                context::in_default(|| {
                    super::super::preview::quicklook::accessibility_action(
                        owner.hwnd(),
                        index,
                        sub,
                        action,
                    )
                })
            },
            1000,
        );
    }
    let owner = link.clone();
    let result = bridge::call(
        link,
        move || {
            access_owner(&owner, |state| {
                refresh(state, &owner);
                let element = CACHE.with(|slot| {
                    Snapshot {
                        elements: &slot.borrow().elements,
                    }
                    .element(node)
                    .cloned()
                })?;
                if !element.enabled {
                    return Err(HRESULT(UIA_E_ELEMENTNOTENABLED as i32).into());
                }
                if matches!(action, Action::Focus) && !element.focusable {
                    return Err(windows::Win32::Foundation::E_INVALIDARG.into());
                }
                let node::Kind::Chrome { index, sub, .. } = node.kind else {
                    return Err(windows::Win32::Foundation::E_INVALIDARG.into());
                };
                let focus = matches!(action, Action::Focus)
                    && element.control_type == UIA_RadioButtonControlTypeId.0
                    && element.selected == Some(false);
                FOCUS.set(None);
                RING.set(None);
                state.accessibility_action(index, sub, action)?;
                if focus {
                    FOCUS.set(Some(node));
                }
                invalidate();
                refresh(state, &owner);
                Ok(())
            })
            .inspect_err(|e| {
                if e.code() == BUSY {
                    owner.busy.fetch_add(1, Ordering::Relaxed);
                }
            })
        },
        1000,
    );
    if result.is_ok() {
        let _ = super::super::platform::post_with(link.hwnd(), WM_UIA, 4);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn uia_parked_quicklook_keeps_its_root_available_and_removes_children() {
        let hwnd = HWND(303usize as _);
        let link = WindowLink::with_owner(hwnd, 3, Owner::QuickLook);
        context::in_window(hwnd, true, || {
            ROOT_CREATED.set(true);
            LINK.with(|s| *s.borrow_mut() = Some(link.clone()));
            let mut root = ElementInfo::new(
                chrome::Surface::QuickLook,
                0,
                0,
                UIA_WindowControlTypeId,
                "fixture.bmp",
                [0., 0., 800., 600.],
            );
            root.node = Node::ROOT;
            let child = ElementInfo::new(
                chrome::Surface::QuickLook,
                1,
                0,
                UIA_ImageControlTypeId,
                "fixture.bmp",
                [0., 32., 800., 500.],
            );
            CACHE.with(|s| s.borrow_mut().elements = vec![Arc::new(root), Arc::new(child)]);
        })
        .unwrap();
        parked(hwnd);
        let root = read(&link, |s| s.element(Node::ROOT).cloned()).unwrap();
        assert_eq!(root.name, "fixture.bmp");
        assert_eq!(root.rect, [0.; 4]);
        assert!(read(&link, |s| s.children(Node::ROOT)).unwrap().is_empty());
        context::in_window(hwnd, false, || ROOT_CREATED.set(false));
    }
    #[test]
    fn uia_settings_radio_override_yields_to_native_edit_focus() {
        let mut checked = ElementInfo::new(
            chrome::Surface::Settings,
            4,
            1,
            UIA_RadioButtonControlTypeId,
            "Checked",
            [0., 0., 100., 30.],
        )
        .parent(chrome::Surface::Settings, 4, 0);
        checked.focused = true;
        let unchecked = ElementInfo::new(
            chrome::Surface::Settings,
            4,
            2,
            UIA_RadioButtonControlTypeId,
            "Unchecked",
            [100., 0., 200., 30.],
        )
        .parent(chrome::Surface::Settings, 4, 0);
        let focus = unchecked.node;
        let mut elements = vec![checked, unchecked];
        let mut focused = elements.clone();
        assert_eq!(
            apply_focus_override(&mut focused, focus),
            Some([100., 0., 200., 30.])
        );
        assert!(!focused[0].focused);
        assert!(focused[1].focused);
        // A native EDIT has taken focus: the old radio group has no focused sibling.
        elements[0].focused = false;
        assert_eq!(apply_focus_override(&mut elements, focus), None);
        assert!(elements.iter().all(|e| !e.focused));
    }
    #[test]
    fn uia_auxiliary_tree_navigation_and_selection_share_plain_chrome_nodes() {
        let mut root = ElementInfo::new(
            chrome::Surface::Settings,
            0,
            0,
            UIA_WindowControlTypeId,
            "Settings",
            [0., 0., 800., 600.],
        );
        root.node = Node::ROOT;
        let mut group = ElementInfo::new(
            chrome::Surface::Settings,
            1,
            0,
            UIA_TabControlTypeId,
            "Navigation",
            [0., 0., 200., 600.],
        );
        group.selection = true;
        let mut item = ElementInfo::new(
            chrome::Surface::Settings,
            1,
            1,
            UIA_TabItemControlTypeId,
            "General",
            [0., 20., 200., 50.],
        )
        .parent(chrome::Surface::Settings, 1, 0);
        item.selected = Some(true);
        item.focused = true;
        let ids = (group.node, item.node);
        let elements: Vec<_> = vec![root, group, item].into_iter().map(Arc::new).collect();
        let s = Snapshot {
            elements: &elements,
        };
        assert_eq!(s.navigate(Node::ROOT, 3).unwrap(), Some(ids.0));
        assert_eq!(s.navigate(ids.1, 0).unwrap(), Some(ids.0));
        assert_eq!(s.selection_owner(ids.1).unwrap(), ids.0);
        assert_eq!(s.selection(ids.0).unwrap(), vec![ids.1]);
        assert_eq!(s.focus(), Some(ids.1));
        assert!(s
            .element(Node::chrome(chrome::Surface::Settings, 4, 0))
            .is_err());
    }
}
