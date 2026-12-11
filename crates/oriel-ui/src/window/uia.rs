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
mod bridge;
mod events;
mod model;
mod monitor;
mod node;
mod provider;
mod queue;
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
const UNAVAILABLE: HRESULT = HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32);
const BUSY: HRESULT = windows::Win32::Foundation::RPC_E_CALL_REJECTED;
const TIMEOUT: HRESULT = HRESULT(UIA_E_TIMEOUT as i32);

thread_local! {
    static ROOT_CREATED: Cell<bool> = const { Cell::new(false) };
    // Disconnect/ReturnRawElementProvider can re-enter WM_GETOBJECT. Never let
    // a closing HWND create another root while its old link is being torn down.
    static DESTROYED: Cell<bool> = const { Cell::new(false) };
    static LINK: RefCell<Option<Arc<WindowLink>>> = const { RefCell::new(None) };
}

pub(super) struct WindowLink {
    hwnd: isize,
    window: u32,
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
    counts: Mutex<[(u64, u64); 4]>,
    raising: AtomicBool,
    raise_hops: AtomicU64,
}
impl WindowLink {
    fn new(hwnd: HWND, window: u32) -> Arc<Self> {
        // SAFETY: captures the identity of the calling owner thread only.
        let thread = unsafe { GetCurrentThreadId() };
        Arc::new(Self {
            hwnd: hwnd.0 as isize,
            window,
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
        let result = f(app);
        if active() {
            observe(app);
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

pub(crate) fn active() -> bool {
    ROOT_CREATED.get()
}
pub(super) fn observe(app: &mut App) {
    monitor::observe(app);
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

#[derive(Clone, Copy)]
enum Deferred {
    Invoke(Node),
    Expand(Node, bool),
}
fn defer_invoke(link: &Arc<WindowLink>, node: Node) -> Result<()> {
    defer(link, Deferred::Invoke(node))
}
fn defer_expand(link: &Arc<WindowLink>, node: Node, expand: bool) -> Result<()> {
    let d = on_ui(link, move |app| model::data(app, node))?;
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
    let pending = {
        let mut queue = lock(&link.deferred);
        link.deferred_pending.store(false, Ordering::Release);
        std::mem::take(&mut *queue)
    };
    let result = super::with_app(|app| {
        for action in &pending {
            let node = match action {
                Deferred::Invoke(node) | Deferred::Expand(node, _) => *node,
            };
            if model::data(app, node).is_err() {
                continue;
            }
            match action {
                Deferred::Invoke(_) => {
                    if model::act(app, node, model::Action::Focus).is_err() {
                        continue;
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
                        if let node::Kind::Row { key, .. } = node.kind {
                            app.with_pane_id(node.pane, |pane, ctx| pane.toggle_tree(ctx, key));
                        }
                    }
                }
            }
        }
    });
    if result.is_none() {
        let mut queue = lock(&link.deferred);
        queue.extend(pending);
        link.deferred_pending.store(true, Ordering::Release);
    }
}

pub(super) fn message(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    if msg == WM_GETOBJECT {
        if lp.0 as i32 != UiaRootObjectId || DESTROYED.get() {
            return None;
        }
        // No APP borrow: WM_GETOBJECT can arrive inside a nested OLE pump.
        let no = super::hub::uia_main_window(hwnd.0 as isize)?;
        let link = LINK.with(|slot| {
            let mut slot = slot.borrow_mut();
            slot.get_or_insert_with(|| WindowLink::new(hwnd, no))
                .clone()
        });
        let root = provider::get(&link, Node::ROOT).ok()?;
        if !ROOT_CREATED.replace(true) {
            monitor::begin();
        }
        // SAFETY: root is a live agile provider for this registered main HWND;
        // neither TLS nor APP is borrowed across this re-entrant UIA call.
        return Some(unsafe { UiaReturnRawElementProvider(hwnd, wp, lp, &root) });
    }
    if msg == WM_UIA {
        if wp.0 == 4 && ROOT_CREATED.get() {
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
                monitor::flush(&link);
            }
        }
        return Some(LRESULT(0));
    }
    None
}

pub(super) fn destroy() {
    DESTROYED.set(true);
    if !ROOT_CREATED.replace(false) {
        return;
    }
    let link = LINK.with(|slot| slot.borrow_mut().take());
    let Some(link) = link else {
        return;
    };
    link.dead.store(true, Ordering::Release);
    monitor::forget();
    lock(&link.jobs).close();
    lock(&link.deferred).clear();
    let providers = std::mem::take(&mut *lock(&link.providers));
    // SAFETY: owned main HWND is in WM_DESTROY. Mark dead before callouts; no
    // APP/TLS/cache borrow is held and no client is waited on.
    unsafe {
        UiaReturnRawElementProvider(link.hwnd(), WPARAM(0), LPARAM(0), None);
    }
    for provider in providers.into_values() {
        // SAFETY: all entries were created by this module; root and children
        // are agile and remain alive locally for the entire disconnect call.
        let _ = unsafe { UiaDisconnectProvider(&provider.0) };
    }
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
        }
    }
}
