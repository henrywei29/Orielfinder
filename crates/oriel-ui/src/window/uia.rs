//! M9.14: lazy content-area UIA server. WM_APP + 95 serves heap-owned synchronous
//! calls (WPARAM 1), deferred Invoke/Expand (2), coalesced events (0), Dev-only
//! state diagnostics (3) and deferred native focus (4). Timer 54 is
//! unused: no idle timer. UIAutomationCore is delay-loaded, first called only for
//! a main HWND's WM_GETOBJECT/UiaRootObjectId request.
//!
//! windows-implement 0.58 creates agile COM objects. STA + UseComThreading alone
//! does NOT confine callbacks to this UI thread. Providers therefore own only
//! Arc<WindowLink> and a plain node identity. All APP access explicitly hops via
//! SendMessageTimeout; only identity/type/host/root answers are hop-free.
//! Busy APP => RPC_E_CALL_REJECTED; timeout => UIA_E_TIMEOUT; dead/stale =>
//! UIA_E_ELEMENTNOTAVAILABLE. No lock or APP borrow spans an outgoing UIA call.
mod abi;
pub(in crate::window) mod annotation;
pub(in crate::window) mod auxiliary;
mod bridge;
pub(in crate::window) mod chrome;
mod context;
mod dialogs;
mod events;
mod model;
mod monitor;
mod node;
mod notification;
mod provider;
mod queue;
pub(in crate::window) mod regions;
mod tracking;

use super::{App, APP};
use node::Node;
use provider::AgileProvider;
use queue::{lock, Queue};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
};
use windows::{
    core::{Error, Result, HRESULT},
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        System::Threading::GetCurrentThreadId,
        UI::{
            Accessibility::*,
            WindowsAndMessaging::{WM_APP, WM_GETOBJECT},
        },
    },
};

pub(super) const WM_UIA: u32 = WM_APP + 95;
pub(super) const UNAVAILABLE: HRESULT = HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32);
pub(super) const BUSY: HRESULT = windows::Win32::Foundation::RPC_E_CALL_REJECTED;
const TIMEOUT: HRESULT = HRESULT(UIA_E_TIMEOUT as i32);

static ROOT_CREATED: context::RootFlag = context::RootFlag;
static DESTROYED: context::Local<Cell<bool>> = context::Local::new(|c| &c.destroyed);
static LINK: context::Local<RefCell<Option<Arc<WindowLink>>>> = context::Local::new(|c| &c.link);

pub(super) struct WindowLink {
    hwnd: isize,
    window: u32,
    owner: Owner,
    thread: u32,
    dead: AtomicBool,
    jobs: Mutex<Queue<()>>,
    providers: Mutex<HashMap<Node, AgileProvider>>,
    hops: AtomicU64,
    hop_timeouts: AtomicU64,
    busy: AtomicU64,
    deferred: Mutex<VecDeque<Deferred>>,
    deferred_pending: AtomicBool,
    scopes: Mutex<HashMap<(crate::workspace::PaneId, u32), (node::ViewKind, u64)>>,
    // Fixed chrome type metadata, like content view/generation metadata below:
    // safe to answer without an APP hop, including during an outgoing raise.
    chrome_nodes: Mutex<HashMap<Node, i32>>,
    counts: Mutex<[(u64, u64); 4]>,
    raising: AtomicBool,
    raise_hops: AtomicU64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Owner {
    Main,
    Settings,
    Onboarding,
    QuickLook,
}
impl WindowLink {
    #[cfg(test)]
    fn new(hwnd: HWND, window: u32) -> Arc<Self> {
        Self::with_owner(hwnd, window, Owner::Main)
    }
    fn with_owner(hwnd: HWND, window: u32, owner: Owner) -> Arc<Self> {
        // SAFETY: captures the identity of the calling owner thread only.
        let thread = unsafe { GetCurrentThreadId() };
        Arc::new(Self {
            hwnd: hwnd.0 as isize,
            window,
            owner,
            thread,
            dead: AtomicBool::new(false),
            jobs: Mutex::new(Queue::default()),
            providers: Mutex::new(HashMap::new()),
            hops: AtomicU64::new(0),
            hop_timeouts: AtomicU64::new(0),
            busy: AtomicU64::new(0),
            deferred: Mutex::default(),
            deferred_pending: AtomicBool::new(false),
            scopes: Mutex::default(),
            chrome_nodes: Mutex::default(),
            counts: Mutex::default(),
            raising: AtomicBool::new(false),
            raise_hops: AtomicU64::new(0),
        })
    }
    fn live(&self) -> Result<()> {
        if self.dead.load(Ordering::Acquire) {
            Err(UNAVAILABLE.into())
        } else {
            Ok(())
        }
    }
    fn hwnd(&self) -> HWND {
        HWND(self.hwnd as *mut _)
    }
    fn live_node(&self, node: Node) -> Result<()> {
        self.live()?;
        if node == Node::ROOT {
            return Ok(());
        }
        if matches!(node.kind, node::Kind::Chrome { .. }) {
            return if lock(&self.chrome_nodes).contains_key(&node) {
                Ok(())
            } else {
                Err(UNAVAILABLE.into())
            };
        }
        let scopes = lock(&self.scopes);
        let live = if node.kind == node::Kind::Pane {
            scopes.keys().any(|(pane, _)| *pane == node.pane)
        } else {
            scopes.get(&(node.pane, node.column)) == Some(&(node.view, node.generation))
        };
        if live {
            Ok(())
        } else {
            Err(UNAVAILABLE.into())
        }
    }
}

#[cfg(not(feature = "release"))]
#[derive(Clone, Copy)]
struct SlowCall {
    query: &'static str,
    query_ms: f64,
    observe_ms: f64,
}
#[cfg(not(feature = "release"))]
thread_local! { static SLOW_CALL: Cell<Option<SlowCall>> = const { Cell::new(None) }; }

fn access<R>(link: &WindowLink, f: impl FnOnce(&mut App) -> Result<R>) -> Result<R> {
    link.live()?;
    // SAFETY: GetCurrentThreadId has no pointer or lifetime preconditions.
    if unsafe { GetCurrentThreadId() } != link.thread {
        return Err(UNAVAILABLE.into());
    }
    APP.with(|cell| {
        let mut state = cell.try_borrow_mut().map_err(|_| {
            link.busy.fetch_add(1, Ordering::Relaxed);
            Error::from_hresult(BUSY)
        })?;
        let app = state
            .as_deref_mut()
            .filter(|a| a.no == link.window && !a.closing)
            .ok_or_else(|| Error::from_hresult(UNAVAILABLE))?;
        #[cfg(not(feature = "release"))]
        let (started, query) = (std::time::Instant::now(), std::any::type_name_of_val(&f));
        let result = f(app);
        #[cfg(not(feature = "release"))]
        let query_ms = started.elapsed().as_secs_f64() * 1000.;
        if active() {
            observe(app);
        }
        #[cfg(not(feature = "release"))]
        {
            let total = started.elapsed().as_secs_f64() * 1000.;
            if total >= 4. {
                let next = SlowCall {
                    query,
                    query_ms,
                    observe_ms: total - query_ms,
                };
                let previous = SLOW_CALL.get();
                if previous.is_none_or(|old| old.query_ms + old.observe_ms < total) {
                    SLOW_CALL.set(Some(next));
                }
                if previous.is_none() {
                    // Provider calls only store plain timings and post a wake;
                    // diagnostics I/O runs later, outside the provider request.
                    let _ = super::platform::post_with(app.hwnd, WM_UIA, 5);
                }
            }
        }
        result
    })
}

fn on_ui<R: Send + 'static>(
    link: &Arc<WindowLink>,
    f: impl FnOnce(&mut App) -> Result<R> + Send + 'static,
) -> Result<R> {
    let owner = link.clone();
    bridge::call(link, move || access(&owner, f), 1000)
}

fn read_element(link: &Arc<WindowLink>, node: Node) -> Result<chrome::ElementInfo> {
    if link.owner == Owner::Main {
        on_ui(link, move |app| chrome::element(app, node))
    } else {
        auxiliary::read(link, move |snapshot| snapshot.element(node).cloned())
    }
}
fn read_data(link: &Arc<WindowLink>, node: Node) -> Result<model::Data> {
    if link.owner == Owner::Main {
        on_ui(link, move |app| model::data(app, node))
    } else {
        let owner = link.clone();
        auxiliary::read(link, move |s| s.data(owner.hwnd(), node))
    }
}
fn dispatch_action(link: &Arc<WindowLink>, node: Node, action: model::Action) -> Result<()> {
    if link.owner == Owner::Main {
        on_ui(link, move |app| model::act(app, node, action))
    } else {
        auxiliary::act(
            link,
            node,
            match action {
                model::Action::Focus | model::Action::Realize => auxiliary::Action::Focus,
                model::Action::Select | model::Action::Add => auxiliary::Action::Select,
                model::Action::Remove => return Err(HRESULT(UIA_E_INVALIDOPERATION as i32).into()),
            },
        )
    }
}
fn navigate(link: &Arc<WindowLink>, node: Node, direction: i32) -> Result<Option<Node>> {
    if link.owner == Owner::Main {
        on_ui(link, move |app| model::navigate(app, node, direction))
    } else {
        auxiliary::read(link, move |s| s.navigate(node, direction))
    }
}
fn selected(link: &Arc<WindowLink>, node: Node) -> Result<Vec<Node>> {
    if link.owner == Owner::Main {
        on_ui(link, move |app| model::selection(app, node))
    } else {
        auxiliary::read(link, move |s| s.selection(node))
    }
}
fn selection_owner(link: &Arc<WindowLink>, node: Node) -> Result<Node> {
    if link.owner == Owner::Main {
        on_ui(link, move |app| chrome::selection_container(app, node))
    } else {
        auxiliary::read(link, move |s| s.selection_owner(node))
    }
}

pub(crate) fn active() -> bool {
    context::active()
}
pub(crate) fn address_changed() {
    chrome::invalidate_surface(chrome::Surface::AddressBar);
}
pub(crate) fn status_changed() {
    chrome::invalidate_surface(chrome::Surface::StatusBar);
}
pub(crate) fn notify(text: &str) {
    if active() {
        monitor::notify(text);
        toast_changed();
    }
}
pub(crate) fn toast_changed() {
    chrome::invalidate_surface(chrome::Surface::Toast);
}
pub(crate) fn progress_changed() {
    chrome::invalidate_surface(chrome::Surface::Progress);
}
pub(crate) fn dialogs_changed() {
    chrome::invalidate_surface(chrome::Surface::Dialog);
}
pub(crate) fn disk_changed() {
    chrome::invalidate_surface(chrome::Surface::DiskUsage);
}
pub(crate) fn search_changed() {
    chrome::invalidate_surface(chrome::Surface::Search);
}
pub(super) fn observe(app: &mut App) {
    if context::any_root() {
        context::in_window(app.hwnd, false, || {
            if active() {
                monitor::observe(app);
            }
        });
    }
}
pub(crate) fn renamed(
    pane: &crate::pane::PaneState,
    column: u32,
    key: u32,
    old: String,
    new: String,
) {
    monitor::renamed(model::row_node(pane, column, key), old, new);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Deferred {
    Invoke(Node),
    Expand(Node, bool),
}

fn defer_invoke(link: &Arc<WindowLink>, node: Node) -> Result<()> {
    defer(link, Deferred::Invoke(node))
}
fn defer_expand(link: &Arc<WindowLink>, node: Node, expand: bool) -> Result<()> {
    if link.owner != Owner::Main {
        let e = read_element(link, node)?;
        if !e.enabled {
            return Err(HRESULT(UIA_E_ELEMENTNOTENABLED as i32).into());
        }
        if e.expanded.is_some_and(|now| now != expand) {
            return defer(link, Deferred::Expand(node, expand));
        }
        return Ok(());
    }
    let d = on_ui(link, move |app| {
        if matches!(node.kind, node::Kind::Chrome { .. }) && !chrome::element(app, node)?.enabled {
            return Err(HRESULT(UIA_E_ELEMENTNOTENABLED as i32).into());
        }
        model::data(app, node)
    })?;
    if d.expanded.is_some_and(|now| now != expand) {
        defer(link, Deferred::Expand(node, expand))
    } else {
        Ok(())
    }
}
fn defer(link: &Arc<WindowLink>, action: Deferred) -> Result<()> {
    link.live()?;
    {
        let mut pending = lock(&link.deferred);
        link.live()?;
        if pending.len() >= 128 {
            return Err(TIMEOUT.into());
        }
        pending.push_back(action);
        link.deferred_pending.store(true, Ordering::Release);
    }
    super::platform::post_with(link.hwnd(), WM_UIA, 2).map_err(|_| Error::from_hresult(UNAVAILABLE))
}
fn run_deferred(link: &Arc<WindowLink>) {
    let mut pending = {
        let mut queue = lock(&link.deferred);
        link.deferred_pending.store(false, Ordering::Release);
        std::mem::take(&mut *queue)
    };
    // Chrome activation can open a native menu or close the HWND. Execute its
    // existing window entry point outside APP, exactly like pointer activation.
    while let Some(action) = pending.front().copied() {
        if link.dead.load(Ordering::Acquire) {
            return;
        }
        let node = match action {
            Deferred::Invoke(n) | Deferred::Expand(n, _) => n,
        };
        if link.owner != Owner::Main {
            let result = auxiliary::act(
                link,
                node,
                match action {
                    Deferred::Invoke(_) => auxiliary::Action::Invoke,
                    Deferred::Expand(_, expand) => auxiliary::Action::Expand(expand),
                },
            );
            if result.as_ref().is_err_and(|e| e.code() == BUSY) {
                break;
            }
        } else if matches!(node.kind, node::Kind::Chrome { .. }) {
            if !chrome::run_deferred(node, action) {
                break;
            }
        } else {
            let completed = super::with_app(|app| {
                if model::data(app, node).is_err() {
                    return;
                }
                match &action {
                    Deferred::Invoke(_) => {
                        if model::act(app, node, model::Action::Focus).is_err() {
                            return;
                        }
                        app.with_pane_id(node.pane, |pane, ctx| {
                            let chord = crate::command::KeyChord {
                                vk: 13,
                                ctrl: false,
                                alt: false,
                                shift: false,
                            };
                            if pane.s.log_page.open {
                                pane.log_page_key(ctx, chord);
                            } else {
                                pane.browse_key(ctx, chord);
                            }
                        });
                    }
                    Deferred::Expand(_, expand) => {
                        let current = model::data(app, node).ok().and_then(|d| d.expanded);
                        if current.is_some_and(|now| now != *expand) {
                            app.with_pane_id(node.pane, |pane, ctx| match node.kind {
                                node::Kind::Row { key, .. } => pane.toggle_tree(ctx, key),
                                node::Kind::Group { index, .. } => {
                                    pane.toggle_group(ctx, index as usize)
                                }
                                _ => {}
                            });
                        }
                    }
                }
            });
            if completed.is_none() {
                break;
            }
        }
        pending.pop_front();
    }
    if !pending.is_empty() && !link.dead.load(Ordering::Acquire) {
        let mut queue = lock(&link.deferred);
        // A concurrent client may have appended newer work during dispatch.
        // Retrying an older busy action must keep it in front of that work.
        pending.append(&mut *queue);
        *queue = pending;
        link.deferred_pending.store(true, Ordering::Release);
    }
}

pub(super) fn message(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    message_for(hwnd, msg, wp, lp, Owner::Main)
}
pub(super) fn window_active(hwnd: HWND) -> bool {
    context::any_root() && context::in_window(hwnd, false, || ROOT_CREATED.get()).unwrap_or(false)
}
fn object_ready(hwnd: HWND, owner: Owner) -> bool {
    if window_active(hwnd) {
        return true;
    }
    match owner {
        Owner::Main | Owner::Settings => context::in_default(auxiliary::ready),
        Owner::Onboarding => super::onboarding::accessibility_ready(hwnd),
        Owner::QuickLook => super::preview::quicklook::accessibility_ready(hwnd),
    }
}
fn object_link(hwnd: HWND, owner: Owner) -> Option<Arc<WindowLink>> {
    if DESTROYED.get() {
        return None;
    }
    let link = if let Some(link) = LINK.with(|slot| slot.borrow().clone()) {
        link
    } else {
        let no = super::hub::uia_window(hwnd.0 as isize)?;
        let link = WindowLink::with_owner(hwnd, no, owner);
        LINK.with(|slot| *slot.borrow_mut() = Some(link.clone()));
        link
    };
    provider::get(&link, Node::ROOT).ok()?;
    if !ROOT_CREATED.replace(true) {
        monitor::begin();
        let _ = super::platform::post_with(hwnd, WM_UIA, 0);
    }
    Some(link)
}
pub(super) fn message_for(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    owner: Owner,
) -> Option<LRESULT> {
    if msg != WM_GETOBJECT && msg != WM_UIA {
        return None;
    }
    if msg == WM_GETOBJECT {
        if lp.0 as i32 != UiaRootObjectId {
            return None;
        }
        // Existing roots must remain answerable in a nested pump with a busy
        // holder, and while a Quick Look HWND is parked/unregistered. Only
        // first creation needs the successful-first-frame state check.
        if !object_ready(hwnd, owner) {
            return None;
        }
    }
    context::in_window(hwnd, msg == WM_GETOBJECT, || {
        message_in_context(hwnd, msg, wp, lp, owner)
    })
    .flatten()
}
fn message_in_context(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    owner: Owner,
) -> Option<LRESULT> {
    if msg == WM_GETOBJECT {
        if lp.0 as i32 != UiaRootObjectId || DESTROYED.get() {
            return None;
        }
        // No APP borrow: WM_GETOBJECT can arrive inside a nested OLE pump.
        let link = object_link(hwnd, owner)?;
        let root = provider::get(&link, Node::ROOT).ok()?;
        // SAFETY: root is a live agile provider for this owned HWND;
        // neither TLS nor APP is borrowed across this re-entrant UIA call.
        return Some(unsafe { UiaReturnRawElementProvider(hwnd, wp, lp, &root) });
    }
    if msg == WM_UIA {
        #[cfg(not(feature = "release"))]
        if wp.0 == 5 {
            if let Some(call) = SLOW_CALL.take() {
                super::with_app(|app| {
                    super::record(
                        &app.diag,
                        "uia_call",
                        &[
                            ("query", call.query),
                            ("query_ms", &format!("{:.3}", call.query_ms)),
                            ("observe_ms", &format!("{:.3}", call.observe_ms)),
                        ],
                    )
                });
            }
            return Some(LRESULT(0));
        }
        if wp.0 == 4 {
            // SAFETY: owned main HWND, deferred native focus outside APP/TLS
            // borrows; SetFocus can re-enter the normal wndproc safely here.
            unsafe {
                let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(hwnd);
            }
            return Some(LRESULT(0));
        }
        #[cfg(not(feature = "release"))]
        if wp.0 == 3 {
            diagnostic_state();
            return Some(LRESULT(0));
        }
        let link = LINK.with(|slot| slot.borrow().clone());
        if let Some(link) = link {
            if wp.0 == 1 {
                bridge::drain(&link);
            }
            if wp.0 == 2 {
                run_deferred(&link);
            }
            if wp.0 == 0 {
                if link.owner != Owner::Main {
                    auxiliary::observe_owner(&link);
                }
                monitor::flush(&link);
            }
        }
        return Some(LRESULT(0));
    }
    None
}

pub(super) fn destroy(hwnd: HWND) {
    context::in_window(hwnd, false, destroy_current);
}
pub(super) fn forget_hwnd(hwnd: HWND) {
    context::remove(hwnd);
}
fn destroy_current() {
    let Some((link, providers)) = retire_current() else {
        return;
    };
    // SAFETY: only this HWND is being destroyed. Its link was made dead before
    // these reentrant callouts; no holder, map or cache borrow spans them.
    unsafe {
        UiaReturnRawElementProvider(link.hwnd(), WPARAM(0), LPARAM(0), None);
    }
    for provider in providers {
        // SAFETY: these agile providers belong only to the retired HWND and
        // remain owned locally throughout the non-blocking disconnect call.
        let _ = unsafe { UiaDisconnectProvider(&provider.0) };
    }
}
fn retire_current() -> Option<(Arc<WindowLink>, Vec<AgileProvider>)> {
    DESTROYED.set(true);
    if !ROOT_CREATED.replace(false) {
        return None;
    }
    let link = LINK.with(|slot| slot.borrow_mut().take());
    let link = link?;
    link.dead.store(true, Ordering::Release);
    monitor::forget();
    auxiliary::forget();
    lock(&link.jobs).close();
    lock(&link.deferred).clear();
    let providers = std::mem::take(&mut *lock(&link.providers));
    Some((link, providers.into_values().collect()))
}

#[cfg(not(feature = "release"))]
fn diagnostic_state() {
    use windows::{core::w, Win32::System::LibraryLoader::GetModuleHandleW};
    let link = LINK.with(|s| s.borrow().clone());
    let root = ROOT_CREATED.get();
    // SAFETY: queries only an already loaded module; kernel32 never loads the
    // requested DLL. Allowed even before the first WM_GETOBJECT.
    let dll_loaded = unsafe { GetModuleHandleW(w!("UIAutomationCore.dll")) }.is_ok();
    let mut fields: Vec<(&str, String)> = vec![
        ("root", u8::from(root).to_string()),
        ("dll_loaded", u8::from(dll_loaded).to_string()),
    ];
    let mut counts = [(0, 0); 4];
    let (mut listening, mut providers, mut hops, mut timeouts, mut busy, mut raise_hops) =
        (false, 0, 0, 0, 0, 0);
    if let Some(link) = link.filter(|_| root) {
        // SAFETY: root exists and no APP/TLS/cache borrow spans this query.
        listening = unsafe { UiaClientsAreListening() }.as_bool();
        providers = lock(&link.providers).len();
        counts = *lock(&link.counts);
        hops = link.hops.load(Ordering::Relaxed);
        timeouts = link.hop_timeouts.load(Ordering::Relaxed);
        busy = link.busy.load(Ordering::Relaxed);
        raise_hops = link.raise_hops.load(Ordering::Relaxed);
    }
    fields.extend([
        ("listening", u8::from(listening).to_string()),
        ("providers", providers.to_string()),
        ("hops", hops.to_string()),
        ("hop_timeouts", timeouts.to_string()),
        ("busy", busy.to_string()),
        ("raise_hops", raise_hops.to_string()),
    ]);
    for (i, (raised, dropped)) in counts.into_iter().enumerate() {
        fields.push((
            [
                "events_focus",
                "events_selection",
                "events_structure",
                "events_property",
            ][i],
            raised.to_string(),
        ));
        fields.push((
            [
                "events_focus_dropped",
                "events_selection_dropped",
                "events_structure_dropped",
                "events_property_dropped",
            ][i],
            dropped.to_string(),
        ));
    }
    let values: Vec<_> = fields.iter().map(|(k, v)| (*k, v.as_str())).collect();
    super::with_app(|app| super::record(&app.diag, "uia_state", &values));
}

#[cfg(not(feature = "release"))]
impl App {
    pub(super) fn test_uia(&mut self, step: &str) {
        if step == "state" {
            let _ = super::platform::post_with(self.hwnd, WM_UIA, 3);
        } else if step == "dump" {
            let elements = chrome::snapshot(self);
            let children = model::children(self, Node::ROOT)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|n| {
                    let control = elements
                        .iter()
                        .find(|e| e.node == n)
                        .map_or(UIA_PaneControlTypeId.0, |e| e.control_type);
                    model::data(self, n)
                        .ok()
                        .map(|d| format!("{control}:{}", d.name))
                })
                .collect::<Vec<_>>()
                .join("|");
            super::record(
                &self.diag,
                "uia_dump",
                &[
                    ("children", &children),
                    ("count", &elements.len().to_string()),
                ],
            );
        } else if let Some(direction) = step.strip_prefix("focus:") {
            regions::cycle(self, direction == "prev");
        } else if let Some(text) = step.strip_prefix("toast:") {
            self.with_pane(|p, ctx| p.toast(ctx, text, crate::pane::toast::ToastKind::Info, None));
        }
    }
}
#[cfg(test)]
mod deferred_tests {
    use super::*;
    #[test]
    fn uia_deferred_chrome_survives_busy_app_without_losing_arrival_order() {
        let link = WindowLink::new(HWND::default(), 1);
        let chrome = Deferred::Invoke(Node::chrome(chrome::Surface::Tabs, 1, 0));
        let content = Deferred::Invoke(Node::ROOT);
        lock(&link.deferred).extend([chrome, content]);
        APP.with(|cell| {
            let _busy = cell.borrow_mut();
            run_deferred(&link);
        });
        assert_eq!(
            lock(&link.deferred).iter().copied().collect::<Vec<_>>(),
            vec![chrome, content]
        );
    }
}
