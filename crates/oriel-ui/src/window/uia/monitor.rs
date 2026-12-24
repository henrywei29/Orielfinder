//! Observe compares plain keys first. Stable keys do no allocation, snapshots,
//! selection walks or shared-mutex locking. COM is called only by a posted flush.
use super::*;
use crate::{
    pane::{selection::Selection, PaneState},
    workspace::PaneId,
};
use events::{Events, SelectionEvent};
use node::{Kind, ViewKind};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::Instant,
};
use tracking::{BoundedSelection, Key, Listening, Realized, SelectionChanges, Tracker};

struct Scope {
    pane: PaneId,
    column: u32,
    path: PathBuf,
    container: Node,
    tree: bool,
    tracker: Tracker,
    names: HashMap<u32, String>,
}
pub(super) struct Monitor {
    chrome_revision: Option<u64>,
    chrome: Vec<Arc<chrome::ElementInfo>>,
    progress: events::ProgressChanges,
    panes: Vec<PaneId>,
    scopes: Vec<Scope>,
    focus: Option<Node>,
    focus_at: Option<Instant>,
    focus_key: (u32, u32, Option<u32>, bool),
    events: Events,
    gate: Listening,
    posted: bool,
    probe: bool,
}
impl Monitor {
    fn new(listening: bool) -> Self {
        Self {
            chrome_revision: None,
            chrome: Vec::new(),
            progress: events::ProgressChanges::default(),
            panes: Vec::new(),
            scopes: Vec::new(),
            focus: None,
            focus_at: None,
            focus_key: (0, 0, None, false),
            events: Events::default(),
            gate: Listening::new(listening, Instant::now()),
            posted: false,
            probe: false,
        }
    }
    fn post(&mut self, hwnd: HWND) {
        if !self.posted
            && (self.probe || !self.events.is_empty() || self.progress.due(Instant::now()))
            && self.gate.due(Instant::now(), true)
        {
            self.posted = super::super::platform::post_with(hwnd, WM_UIA, 0).is_ok();
        }
    }
    fn take_events(&mut self, listening: bool, now: Instant) -> Events {
        if !listening {
            self.progress.clear();
        }
        let discovered = listening && !self.gate.listening && self.probe;
        self.gate.queried(listening, now);
        if discovered {
            // No events were queued while listening was false. Publish only
            // the current bounded state after a positive, event-driven probe.
            self.events.structure(true, Node::ROOT);
            if let Some(focus) = self.focus {
                self.events.focus(true, focus, self.focus_at.unwrap_or(now));
            }
            for scope in &self.scopes {
                match scope.tracker.current_selection() {
                    SelectionChanges::None => {}
                    SelectionChanges::Invalidated => self.events.selection(
                        true,
                        scope.container,
                        &[(scope.container, SelectionEvent::Invalidated)],
                    ),
                    SelectionChanges::Items(items) => {
                        let changes: Vec<_> = items
                            .into_iter()
                            .map(|(id, event)| (scope.container.row(id, scope.tree), event))
                            .collect();
                        self.events.selection(true, scope.container, &changes);
                    }
                }
            }
        }
        self.probe = false;
        std::mem::take(&mut self.events)
    }
    fn unchanged(&self, app: &App) -> bool {
        if self.chrome_revision != Some(chrome::revision())
            || self.focus_key != focus_key(app)
            || !app
                .win
                .panes
                .active_tab()
                .workspace
                .pane_ids()
                .eq(self.panes.iter().copied())
        {
            return false;
        }
        let mut index = 0;
        for pane in app.win.panes.active_tab().workspace.pane_ids() {
            let Some(p) = app.win.panes.get(pane) else {
                return false;
            };
            for column in 0..columns(p) {
                let Some(old) = self.scopes.get(index) else {
                    return false;
                };
                let (key, path) = cheap_key(p, column as u32);
                if old.pane != pane
                    || old.column != column as u32
                    || old.tracker.key != Some(key)
                    || old.path != path
                {
                    return false;
                }
                index += 1;
            }
        }
        index == self.scopes.len()
    }
}
static MONITOR: context::Local<RefCell<Option<Monitor>>> = context::Local::new(|c| &c.monitor);

pub(super) fn begin() {
    chrome::invalidate();
    // SAFETY: root exists; no APP, TLS or cache borrow spans this call.
    let listening = unsafe { UiaClientsAreListening() }.as_bool();
    MONITOR.with(|slot| *slot.borrow_mut() = Some(Monitor::new(listening)));
}
fn columns(p: &PaneState) -> usize {
    if model::kind(p) == ViewKind::Miller {
        p.views.miller.column_count()
    } else {
        1
    }
}
fn selection(p: &PaneState, column: u32) -> &Selection {
    if let Some(m) = model::folder_model(p, column) {
        return &m.selection;
    }
    if let Some(d) = &p.disk {
        return &d.selection;
    }
    match model::kind(p) {
        ViewKind::Home => &p.home_page.selection,
        ViewKind::Recycle => &p.recycle.selection,
        ViewKind::Log => &p.log_page.selection,
        _ => &p.model.selection,
    }
}
fn row_focus(p: &PaneState, column: u32) -> Option<u32> {
    match model::kind(p) {
        ViewKind::Home => p.home_page.focus.map(|i| i as u32),
        ViewKind::Log => match p.log_page.focus {
            Some(crate::pane::log_page::Focus::Entry(i)) => {
                p.log_page.rows.get(i).map(|r| r.entry as u32)
            }
            _ => None,
        },
        _ => selection(p, column).focus,
    }
}
fn focus_key(app: &App) -> (u32, u32, Option<u32>, bool) {
    let p = app.win.active();
    let column = if model::kind(p) == ViewKind::Miller {
        p.views.miller.active_index() as u32
    } else {
        0
    };
    (
        p.id.0,
        column,
        row_focus(p, column),
        app.ui.input.focused == Some(app.ui.content),
    )
}
fn page(rect: [f32; 4], scroll: f32) -> Realized {
    Realized::Page([
        rect[0].to_bits(),
        rect[1].to_bits(),
        rect[2].to_bits(),
        rect[3].to_bits(),
        scroll.to_bits(),
    ])
}
fn cheap_key(p: &PaneState, column: u32) -> (Key, &Path) {
    let view = model::kind(p);
    let m = model::folder_model(p, column);
    let s = selection(p, column);
    let special = match view {
        ViewKind::Home => p.home_page.uia_generation,
        ViewKind::Recycle => p.recycle.uia_generation,
        ViewKind::Disk => p.disk.as_ref().map_or(0, |d| d.revision),
        ViewKind::Log => p.log_page.uia_generation,
        _ => p.model.uia_generation,
    };
    let layout = match view {
        ViewKind::Miller => p.views.miller.uia_generation(column as usize),
        ViewKind::Details => model::details_layout(p),
        _ => 0,
    };
    let realized = match view {
        ViewKind::Home => page(p.home_page.rect, p.home_page.scroll),
        ViewKind::Recycle => {
            let range = p.recycle.visible_rows();
            Realized::Rows(range.start, range.end)
        }
        ViewKind::Disk => {
            let range = p.disk.as_ref().map(|d| d.visible()).unwrap_or_default();
            Realized::Rows(range.start, range.end)
        }
        ViewKind::Log => page(p.log_page.rect, p.log_page.scroll),
        _ => {
            let range = if view == ViewKind::Miller {
                p.views.miller.uia_visible_range(&p.model, column as usize)
            } else {
                p.views.active().visible_range(&p.model)
            };
            Realized::Rows(range.start, range.end)
        }
    };
    (
        Key {
            view,
            listing: m.map_or(special, |m| m.listing_generation),
            structure: m.map_or(special, |m| m.uia_generation),
            layout,
            selection: s.selected.revision(),
            focus: row_focus(p, column),
            anchor: s.anchor,
            names: m.map_or(special, |m| m.uia_name_generation),
            realized,
        },
        m.map_or(p.model.root.as_path(), |m| m.root.as_path()),
    )
}
fn synchronize_special(p: &mut PaneState, previous: Option<Key>, next: Key) {
    if !matches!(next.view, ViewKind::Home | ViewKind::Log) {
        return;
    }
    let structure = previous.is_none_or(|old| !old.same_identity(next));
    let focus = next.focus;
    let (s, keys) = if next.view == ViewKind::Home {
        if !structure && p.home_page.selection.focus == focus {
            return;
        }
        (
            &mut p.home_page.selection,
            (0..p.home_page.cards.len() as u32).collect::<Vec<_>>(),
        )
    } else {
        if !structure && p.log_page.selection.focus == focus {
            return;
        }
        (
            &mut p.log_page.selection,
            p.log_page.rows.iter().map(|r| r.entry as u32).collect(),
        )
    };
    if structure {
        s.retain(&keys);
    }
    if s.focus != focus {
        if let Some(id) = focus {
            s.click(&keys, id, false, false);
        } else {
            s.focus = None;
        }
    }
}
fn refresh_identities(state: &Monitor, link: &WindowLink) {
    *lock(&link.scopes) = state
        .scopes
        .iter()
        .map(|s| {
            (
                (s.pane, s.column),
                (s.container.view, s.container.generation),
            )
        })
        .collect();
    model::retain_generations(
        &state
            .scopes
            .iter()
            .map(|s| (s.pane, s.column))
            .collect::<Vec<_>>(),
    );
    let retired = {
        let mut cache = lock(&link.providers);
        let stale: Vec<_> = cache
            .keys()
            .filter(|n| match n.kind {
                Kind::Root => false,
                Kind::Chrome { .. } => false,
                Kind::Pane => !state.panes.contains(&n.pane),
                _ => !state.scopes.iter().any(|s| {
                    s.container
                        == (Node {
                            kind: Kind::View(n.view),
                            ..**n
                        })
                }),
            })
            .copied()
            .collect();
        stale
            .into_iter()
            .filter_map(|n| cache.remove(&n))
            .collect::<Vec<_>>()
    };
    drop(retired);
}
fn update_chrome(
    state: &mut Monitor,
    link: &Arc<WindowLink>,
    next: Vec<Arc<chrome::ElementInfo>>,
    focus: Option<Node>,
) {
    let listening = state.gate.listening;
    if !listening {
        state.probe = true;
    }
    if !state
        .chrome
        .iter()
        .map(|e| (e.node, e.parent))
        .eq(next.iter().map(|e| (e.node, e.parent)))
    {
        state.events.structure(listening, Node::ROOT);
    }
    let mut previous = HashMap::with_capacity(state.chrome.len());
    for e in &state.chrome {
        previous.entry(e.node).or_insert(e);
    }
    for e in &next {
        if let Some(old) = previous.get(&e.node) {
            if let (Some(previous), Some(current)) = (old.range, e.range) {
                if matches!(
                    e.node.kind,
                    Kind::Chrome {
                        surface: chrome::Surface::Progress,
                        ..
                    }
                ) {
                    state.progress.update(listening, e.node, previous, current);
                } else if previous != current {
                    state.events.range(listening, e.node, previous, current);
                }
            }
            if e.value != old.value {
                state.events.value(
                    listening,
                    e.node,
                    old.value.clone().unwrap_or_default(),
                    e.value.clone().unwrap_or_default(),
                );
            }
            if e.selected != old.selected {
                state.events.selection(
                    listening,
                    e.parent,
                    &[(
                        e.node,
                        if e.selected == Some(true) {
                            SelectionEvent::Selected
                        } else {
                            SelectionEvent::Removed
                        },
                    )],
                );
            }
            for (property, previous, current) in [
                (
                    UIA_ToggleToggleStatePropertyId.0,
                    old.toggle.map(i32::from),
                    e.toggle.map(i32::from),
                ),
                (
                    UIA_ExpandCollapseExpandCollapseStatePropertyId.0,
                    old.expanded.map(i32::from),
                    e.expanded.map(i32::from),
                ),
                (
                    UIA_IsEnabledPropertyId.0,
                    Some(i32::from(old.enabled)),
                    Some(i32::from(e.enabled)),
                ),
            ] {
                if let (Some(previous), Some(current)) = (previous, current) {
                    state
                        .events
                        .state(listening, e.node, property, previous, current);
                }
            }
            if e.name != old.name {
                state
                    .events
                    .property(listening, e.node, old.name.clone(), e.name.clone());
            }
        }
    }
    if focus != state.focus {
        if let Some(node) = focus {
            let now = Instant::now();
            state.events.focus(listening, node, now);
            state.focus_at = Some(now);
        }
        state.focus = focus;
    }
    state
        .progress
        .retain(|node| next.iter().any(|e| e.node == *node));
    *lock(&link.chrome_nodes) = next
        .iter()
        .filter(|e| e.node != Node::ROOT)
        .map(|e| (e.node, e.control_type))
        .collect();
    state.chrome = next;
}
pub(super) fn observe_external(link: &Arc<WindowLink>, elements: &[Arc<chrome::ElementInfo>]) {
    MONITOR.with(|slot| {
        if let Some(state) = slot.borrow_mut().as_mut() {
            let focus = elements.iter().rev().find(|e| e.focused).map(|e| e.node);
            update_chrome(state, link, elements.to_vec(), focus);
            refresh_identities(state, link);
            state.post(link.hwnd());
        }
    });
}
pub(super) fn post_pending(hwnd: HWND) {
    // Same unchanged-state retry as App observation: a flush rejected while its
    // holder was busy must be rearmed after the borrow ends, even without a new snapshot.
    MONITOR.with(|slot| {
        if let Some(state) = slot.borrow_mut().as_mut() {
            state.post(hwnd);
        }
    });
}
pub(super) fn observe(app: &mut App) {
    MONITOR.with(|slot| {
        let mut slot = slot.borrow_mut();
        let Some(state) = slot.as_mut() else {
            return;
        };
        let active = app.win.active();
        if state
            .scopes
            .iter()
            .find(|s| s.pane == active.id && s.column == 0)
            .is_none_or(|s| s.path != active.model.root || s.container.view != model::kind(active))
            || state.focus_key.0 != active.id.0
        {
            chrome::invalidate_surface(chrome::Surface::Sidebar);
            chrome::invalidate_surface(chrome::Surface::AddressBar);
            chrome::invalidate_surface(chrome::Surface::Preview);
        }
        if state.unchanged(app) {
            state.post(app.hwnd);
            return;
        }
        let link = LINK.with(|slot| slot.borrow().clone());
        let Some(link) = link else {
            return;
        };
        let listening = state.gate.listening;
        if state.chrome_revision != Some(chrome::revision()) {
            if !listening {
                state.probe = true;
            }
            let next = chrome::snapshot(app);
            let focus = model::focus(app).ok().flatten().or_else(|| {
                next.iter()
                    .rev()
                    .find(|e| chrome::is_focused(app, e))
                    .map(|e| e.node)
            });
            update_chrome(state, &link, next, focus);
            state.chrome_revision = Some(chrome::revision());
        }
        let panes: Vec<_> = app.win.panes.active_tab().workspace.pane_ids().collect();
        let mut candidate = false;
        let mut dropped = [0u64; 4];
        let mut identity_changed = panes != state.panes;
        if identity_changed {
            state.events.structure(listening, Node::ROOT);
            candidate = true;
            if !listening {
                dropped[2] += 1;
            }
        }
        let mut old = std::mem::take(&mut state.scopes);
        let mut next_scopes = Vec::with_capacity(old.len());
        for pane in &panes {
            let count = app.win.panes.get(*pane).map_or(0, columns);
            for column in 0..count as u32 {
                let old_index = old
                    .iter()
                    .position(|s| s.pane == *pane && s.column == column);
                let mut scope = old_index.map(|i| old.remove(i));
                let Some(p) = app.win.panes.get_mut(*pane) else {
                    continue;
                };
                let before = cheap_key(p, column).0;
                synchronize_special(p, scope.as_ref().and_then(|s| s.tracker.key), before);
                let (key, path) = cheap_key(p, column);
                let s = scope.get_or_insert_with(|| Scope {
                    pane: *pane,
                    column,
                    path: PathBuf::new(),
                    container: Node::ROOT,
                    tree: false,
                    tracker: Tracker::default(),
                    names: HashMap::new(),
                });
                let path_changed = s.path != path;
                let selected = &selection(p, column).selected;
                let delta = s.tracker.update(key, path_changed, || {
                    BoundedSelection::capture(selected.len(), selected.iter().copied())
                });
                if delta.changed {
                    if delta.identity {
                        s.container = model::container(p, column);
                        s.path = path.to_owned();
                        s.tree = model::folder_model(p, column).is_some_and(|m| m.tree_enabled());
                        identity_changed = true;
                        state.events.structure(listening, s.container);
                        candidate = true;
                        if !listening {
                            dropped[2] += 1;
                        }
                    }
                    match delta.selection {
                        SelectionChanges::None => {}
                        SelectionChanges::Invalidated => {
                            state.events.selection(
                                listening,
                                s.container,
                                &[(s.container, SelectionEvent::Invalidated)],
                            );
                            candidate = true;
                            if !listening {
                                dropped[1] += 1;
                            }
                        }
                        SelectionChanges::Items(items) => {
                            candidate = true;
                            if !listening {
                                dropped[1] += items.len() as u64;
                            } else {
                                let changes: Vec<_> = items
                                    .into_iter()
                                    .map(|(id, event)| (s.container.row(id, s.tree), event))
                                    .collect();
                                state.events.selection(true, s.container, &changes);
                            }
                        }
                    }
                    if delta.names {
                        let names: HashMap<u32, String> = model::folder_model(p, column)
                            .map(|m| {
                                model::realized(p, column)
                                    .into_iter()
                                    .filter_map(|id| {
                                        m.entry(id).map(|e| {
                                            (
                                                id,
                                                String::from_utf16_lossy(
                                                    e.display_name(m.show_file_extensions()),
                                                ),
                                            )
                                        })
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        if !delta.identity {
                            for (id, name) in &names {
                                if let Some(previous) = s.names.get(id).filter(|old| *old != name) {
                                    candidate = true;
                                    if !listening {
                                        dropped[3] += 1;
                                    }
                                    state.events.property(
                                        listening,
                                        s.container.row(*id, s.tree),
                                        previous.clone(),
                                        name.clone(),
                                    );
                                }
                            }
                        }
                        s.names = names;
                    }
                }
                if let Some(scope) = scope {
                    next_scopes.push(scope);
                }
            }
        }
        if !old.is_empty() {
            identity_changed = true;
            candidate = true;
            state.events.structure(listening, Node::ROOT);
            if !listening {
                dropped[2] += 1;
            }
        }
        state.panes = panes;
        state.scopes = next_scopes;
        let next_focus_key = focus_key(app);
        if next_focus_key != state.focus_key || identity_changed {
            let (pane, column, key, keyboard) = next_focus_key;
            let next = chrome::current_focus(app).or_else(|| {
                key.filter(|_| keyboard).and_then(|key| {
                    state
                        .scopes
                        .iter()
                        .find(|s| s.pane.0 == pane && s.column == column)
                        .map(|s| s.container.row(key, s.tree))
                })
            });
            if next != state.focus {
                if let Some(node) = next {
                    candidate = true;
                    let observed = Instant::now();
                    state.focus_at = Some(observed);
                    state.events.focus(listening, node, observed);
                    if !listening {
                        dropped[0] += 1;
                    }
                }
            }
            state.focus = next;
            state.focus_key = next_focus_key;
        }
        if identity_changed {
            refresh_identities(state, &link);
        }
        if !listening && candidate {
            state.probe = true;
            let mut counts = lock(&link.counts);
            for (count, drop) in counts.iter_mut().zip(dropped) {
                count.1 += drop;
            }
        }
        state.post(app.hwnd);
    });
    LINK.with(|slot| {
        if let Some(link) = slot.borrow().as_ref() {
            if link.deferred_pending.load(Ordering::Acquire) {
                let _ = super::super::platform::post_with(link.hwnd(), WM_UIA, 2);
            }
        }
    });
}
pub(super) fn renamed(node: Node, old: String, new: String) {
    MONITOR.with(|slot| {
        if let Some(state) = slot.borrow_mut().as_mut() {
            if state.gate.listening {
                state.events.property(true, node, old, new);
            } else {
                state.probe = true;
            }
        }
    });
}
pub(super) fn notify(text: &str) {
    MONITOR.with(|slot| {
        if let Some(s) = slot.borrow_mut().as_mut() {
            s.events.notify(s.gate.listening, text);
        }
    });
}
pub(super) fn flush(link: &Arc<WindowLink>) {
    MONITOR.with(|slot| {
        if let Some(s) = slot.borrow_mut().as_mut() {
            s.posted = false;
        }
    });
    let busy = match link.owner {
        Owner::Main | Owner::QuickLook => APP.with(|cell| cell.try_borrow_mut().is_err()),
        Owner::Settings => super::super::settings_window::accessibility_busy(),
        Owner::Onboarding => super::super::onboarding::accessibility_busy(),
    };
    if link.dead.load(Ordering::Acquire) || busy {
        return;
    }
    let due = MONITOR.with(|slot| {
        slot.borrow().as_ref().is_some_and(|s| {
            s.gate.due(
                Instant::now(),
                s.probe || !s.events.is_empty() || s.progress.due(Instant::now()),
            )
        })
    });
    if !due {
        return;
    }
    // SAFETY: root exists, work is pending and throttle permits a query. No
    // APP, cache or TLS borrow spans this UIA call.
    let listening = unsafe { UiaClientsAreListening() }.as_bool();
    let pending = MONITOR.with(|slot| {
        let mut slot = slot.borrow_mut();
        let Some(s) = slot.as_mut() else {
            return Events::default();
        };
        s.take_events(listening, Instant::now())
    });
    if !listening {
        let mut counts = lock(&link.counts);
        counts[0].1 += u64::from(pending.focus.is_some());
        counts[1].1 += pending.selection.len() as u64;
        counts[2].1 += pending.structure.len() as u64;
        counts[3].1 += (pending.property.len()
            + pending.state.len()
            + pending.values.len()
            + pending.ranges.len()) as u64;
        return;
    }
    let ranges = MONITOR.with(|slot| {
        slot.borrow_mut()
            .as_mut()
            .map(|s| s.progress.drain(Instant::now()))
            .unwrap_or_default()
    });
    let ranges: Vec<_> = ranges
        .into_iter()
        .chain(
            pending
                .ranges
                .iter()
                .map(|(node, (old, new))| (*node, *old, *new)),
        )
        .collect();
    link.raising.store(true, Ordering::Release);
    if let Some((node, started)) = pending.focus {
        let raised = raise(link, 0, node, |provider| {
            // SAFETY: live agile provider on UI thread, all state unborrowed.
            unsafe { UiaRaiseAutomationEvent(provider, UIA_AutomationFocusChangedEventId) }
        });
        #[cfg(not(feature = "release"))]
        if raised {
            let diag = APP.with(|slot| {
                slot.try_borrow()
                    .ok()
                    .and_then(|app| app.as_ref().map(|app| app.diag.clone()))
            });
            if let Some(diag) = diag {
                super::super::diagnostics::record_buffered(
                    &diag,
                    "uia_focus",
                    &[("latency_us", &started.elapsed().as_micros().to_string())],
                );
            }
        }
        #[cfg(feature = "release")]
        let _ = (raised, started);
    }
    for (node, event) in pending.selection {
        let id = match event {
            SelectionEvent::Selected => UIA_SelectionItem_ElementSelectedEventId,
            SelectionEvent::Added => UIA_SelectionItem_ElementAddedToSelectionEventId,
            SelectionEvent::Removed => UIA_SelectionItem_ElementRemovedFromSelectionEventId,
            SelectionEvent::Invalidated => UIA_Selection_InvalidatedEventId,
        };
        raise(link, 1, node, |provider| {
            // SAFETY: live provider and no APP/cache/TLS borrow across raise.
            unsafe { UiaRaiseAutomationEvent(provider, id) }
        });
    }
    for node in pending.structure {
        raise(link, 2, node, |provider| {
            // SAFETY: ChildrenInvalidated requires no child id (null, length zero).
            // No APP/cache/TLS borrow spans the call.
            unsafe {
                UiaRaiseStructureChangedEvent(
                    provider,
                    StructureChangeType_ChildrenInvalidated,
                    std::ptr::null_mut(),
                    0,
                )
            }
        });
    }
    for (node, (old, new)) in pending.property {
        let old = windows::core::VARIANT::from(old.as_str());
        let new = windows::core::VARIANT::from(new.as_str());
        raise(link, 3, node, |provider| {
            // SAFETY: owned variants and provider remain live; state unborrowed.
            unsafe {
                UiaRaiseAutomationPropertyChangedEvent(provider, UIA_NamePropertyId, &old, &new)
            }
        });
    }
    for (node, (old, new)) in pending.values {
        let old = windows::core::VARIANT::from(old.as_str());
        let new = windows::core::VARIANT::from(new.as_str());
        raise(link, 3, node, |provider| {
            // SAFETY: owned variants and live provider, no holder/TLS borrow spans the raise.
            unsafe {
                UiaRaiseAutomationPropertyChangedEvent(
                    provider,
                    UIA_ValueValuePropertyId,
                    &old,
                    &new,
                )
            }
        });
    }
    for ((node, property), (old, new)) in pending.state {
        let old = windows::core::VARIANT::from(old);
        let new = windows::core::VARIANT::from(new);
        raise(link, 3, node, |provider| {
            // SAFETY: owned variants and live provider; no APP/TLS/cache borrow.
            unsafe {
                UiaRaiseAutomationPropertyChangedEvent(
                    provider,
                    UIA_PROPERTY_ID(property),
                    &old,
                    &new,
                )
            }
        });
    }
    for (node, old, new) in ranges {
        let old = windows::core::VARIANT::from(old);
        let new = windows::core::VARIANT::from(new);
        raise(link, 3, node, |provider| {
            // SAFETY: live provider, owned variants, and no APP/TLS borrow.
            unsafe {
                UiaRaiseAutomationPropertyChangedEvent(
                    provider,
                    UIA_RangeValueValuePropertyId,
                    &old,
                    &new,
                )
            }
        });
    }
    if let Some(text) = pending.notification {
        notification::raise(link, &text);
    }
    link.raising.store(false, Ordering::Release);
}
fn raise(
    link: &Arc<WindowLink>,
    kind: usize,
    node: Node,
    call: impl FnOnce(&IRawElementProviderSimple) -> Result<()>,
) -> bool {
    let result = provider::get(link, node).and_then(|provider| call(&provider));
    let mut counts = lock(&link.counts);
    if result.is_ok() {
        counts[kind].0 += 1;
    } else {
        counts[kind].1 += 1;
    }
    result.is_ok()
}
pub(super) fn forget() {
    chrome::forget();
    MONITOR.with(|slot| {
        slot.borrow_mut().take();
    });
    model::forget_generations();
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn translated_chrome_preserves_identity_and_queues_each_changed_name_once() {
        let link = WindowLink::new(HWND::default(), 1);
        let mut state = Monitor::new(true);
        let old: Vec<_> = (0..1000)
            .map(|i| {
                Arc::new(chrome::ElementInfo::new(
                    chrome::Surface::Sidebar,
                    i,
                    0,
                    UIA_ButtonControlTypeId,
                    format!("old {i}"),
                    [0., 0., 100., 20.],
                ))
            })
            .collect();
        update_chrome(&mut state, &link, old.clone(), None);
        state.events = Events::default();
        update_chrome(&mut state, &link, old.clone(), None);
        assert!(state.events.is_empty());
        let translated: Vec<_> = old
            .iter()
            .enumerate()
            .map(|(i, e)| {
                let mut next = (**e).clone();
                next.name = format!("translated {i}");
                Arc::new(next)
            })
            .collect();
        update_chrome(&mut state, &link, translated.clone(), None);
        assert!(state.events.structure.is_empty());
        assert_eq!(state.events.property.len(), 1000);
        for (i, e) in translated.iter().enumerate() {
            assert_eq!(
                state.events.property.get(&e.node),
                Some(&(format!("old {i}"), format!("translated {i}")))
            );
        }
        state.events = Events::default();
        state.gate.listening = false;
        update_chrome(&mut state, &link, old, None);
        assert!(state.events.is_empty());
    }

    #[test]
    fn uia_cloud_status_change_retires_old_column_ordinals() {
        use crate::{pane::browse, views::View};
        let load = browse::StartupLoad {
            loader: oriel_fs::FolderLoader::new(|_| {}).unwrap(),
            results: std::sync::mpsc::channel().1,
            wake: browse::Wake::default(),
            generation: 0,
            path: "D:/test".into(),
            initial_error: None,
            fallback: None,
        };
        let mut pane = PaneState::new(
            PaneId(1),
            Some(crate::views::ViewMode::Details),
            &Default::default(),
            load,
            Arc::default(),
        );
        pane.views.details.refresh(&pane.model);
        let before = cheap_key(&pane, 0).0;
        let grid = model::container(&pane, 0);
        pane.model.cloud_folder = true;
        pane.views.details.refresh(&pane.model);
        assert!(!before.same_identity(cheap_key(&pane, 0).0));
        assert_ne!(grid.generation, model::container(&pane, 0).generation);
    }

    #[test]
    fn uia_listening_positive_probe_publishes_current_state_without_queuing_while_false() {
        let mut state = Monitor::new(false);
        let container = Node {
            pane: PaneId(1),
            kind: Kind::View(ViewKind::Details),
            ..Node::ROOT
        };
        let key = Key {
            view: ViewKind::Details,
            listing: 1,
            structure: 1,
            layout: 0,
            selection: 1,
            focus: Some(7),
            anchor: Some(7),
            names: 0,
            realized: Realized::Rows(0, 20),
        };
        let mut tracker = Tracker::default();
        tracker.update(key, false, || {
            BoundedSelection::capture(1, std::iter::once(7))
        });
        state.scopes.push(Scope {
            pane: PaneId(1),
            column: 0,
            path: PathBuf::new(),
            container,
            tree: false,
            tracker,
            names: HashMap::new(),
        });
        state.focus = Some(container.row(7, false));
        state.focus_at = Some(Instant::now());
        state.probe = true;
        assert!(state.events.is_empty());
        assert!(state.take_events(false, Instant::now()).is_empty());
        state.probe = true;
        let events = state.take_events(true, Instant::now());
        assert_eq!(
            events.selection,
            vec![(container.row(7, false), SelectionEvent::Selected)]
        );
        assert_eq!(events.focus.map(|f| f.0), state.focus);
        assert!(state.events.is_empty());
    }
}
