//! Process hub (M5.3, prd decisions 1 / 2 / 7): a message-only window on its own
//! thread (`oriel-hub`, no COM) created before the first window. It owns the
//! window registry, the single-instance receiver (second processes send
//! `WM_COPYDATA` here, so forwarding survives whichever window closes), the
//! activation queue (requests before the primary window is ready, 15 s safety
//! valve) and process exit (the main thread waits until the registry is empty).
//! Requests are resolved on one `oriel-forward` worker (reachability may block
//! on the network, in arrival order) and dispatched to the most recently
//! activated main window by `PostMessage` with an owned payload in that
//! window's inbox — never `SendMessage` across threads.
use super::file_dialog_picker::FoundItem;
use super::registry::{CloseToTray, Kind, OpenTool, Registry, ToolKind, WindowNo};
use super::search_window::trigger;
use super::*;
use crate::pane::special::Location;
use oriel_core::{
    identity::{instance_scope, scoped},
    ipc::{Request, RequestKind},
    launch::{self, Probe},
    settings::SettingsStore,
};
use std::{
    collections::{HashMap, VecDeque},
    path::PathBuf,
    sync::{Condvar, Mutex, OnceLock},
    time::Instant,
};

/// Process-wide pieces every window thread shares (decision 1).
#[derive(Clone)]
pub struct Shared {
    pub log: Logger,
    pub perf: Option<PerfWriter>,
    pub clock: ProcessClock,
    pub paths: AppPaths,
    pub store: SettingsStore,
}

/// A resolved forwarded request for a window thread.
#[derive(Debug)]
pub(crate) enum Forward {
    /// Bring one window to the front (This PC or a missing path).
    Activate,
    /// A plain launch also restores every window when all are in the tray.
    ActivateAllIfHidden,
    DownloadSite(String),
    /// The panel with all downloads.
    OpenDownloads,
    /// For what asks the user something in the main window.
    DownloadAction {
        id: u64,
        action: downloads::direct::Action,
        folder: PathBuf,
    },
    OpenDownloadedFile(PathBuf),
    /// `--new-window`: a new window; the receiving window is not activated.
    NewWindow,
    Folder(PathBuf),
    Reveal {
        folder: PathBuf,
        names: Vec<String>,
    },
    Explorer(explorer::Request),
    ExplorerClosed(explorer::AfterQuit),
    /// Parent in a new tab, then select `name` (waits ≤ 2 s for it).
    Select {
        parent: PathBuf,
        name: String,
    },
    Special(Location),
    /// Search the whole computer for this text in a new tab.
    SearchComputer(String),
    /// The shortcut of the search window does nothing. The text says why.
    ShortcutTaken(String),
    /// The search window has no Quick Look of its own.
    SearchPreview(super::preview::quicklook::SearchPreview),
    SearchDelete(crate::pane::edit_ops::SearchDelete),
    /// M5.4: a tab released over this window's strip at screen `point`.
    Dock {
        tab: crate::workspace::tabs::TabSnapshot,
        point: [i32; 2],
    },
}

#[derive(Debug)]
pub(crate) struct Delivery {
    pub forward: Forward,
    /// Comparison only. Internal deliveries have no external foreground to preserve.
    pub foreground: Option<isize>,
    /// When the hub received the request (`forward_tab` = receipt → painted).
    pub received: Instant,
}

struct Hub {
    owner: bool,
    shared: Shared,
    reg: Mutex<Registry<Delivery>>,
    empty: Condvar,
    inboxes: Mutex<HashMap<WindowNo, VecDeque<Delivery>>>,
    archives: Mutex<HashMap<WindowNo, VecDeque<super::password::Message>>>,
    settings_window: Mutex<super::settings_window::Inbox>,
    onboarding_inboxes: Mutex<HashMap<WindowNo, VecDeque<super::onboarding::Message>>>,
    crash_inboxes: Mutex<HashMap<WindowNo, VecDeque<super::crash_notice::Message>>>,
    backup_inboxes: Mutex<HashMap<WindowNo, VecDeque<super::config_backup::Update>>>,
    bindings: Mutex<Option<Arc<crate::command::Bindings>>>,
    bindings_save: Mutex<()>,
    recording_shortcut: std::sync::atomic::AtomicBool,
    probe: Mutex<Option<mpsc::Sender<(Instant, Request, isize)>>>,
    hwnd: AtomicIsize,
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
    action_logs: Mutex<Vec<Arc<oriel_ops::action_log::ActionLog>>>,
    tray_init: Mutex<Option<isize>>,
    updater_init: std::sync::atomic::AtomicBool,
    #[cfg(not(feature = "release"))]
    autostart_actions: Mutex<VecDeque<oriel_core::autostart::Action>>,
    diag: Mutex<Diagnostics>,
}

static HUB: OnceLock<Hub> = OnceLock::new();

const WM_HUB_VALVE: usize = 1;
pub(super) const WM_DRIVES_CHANGED: u32 = WM_APP + 110;
const DRIVE_SETTLE: usize = 110;
const DRIVE_RECHECK: usize = 111;
// Coalesce broadcasts first, then allow another DEBOUNCE_MS for late drive letters.
const DRIVE_SETTLE_MS: u32 = 200;
const HUB_UNAVAILABLE: isize = -1;
/// Safety valve: queued requests are replayed even if the primary never reports ready.
const VALVE_MS: u32 = 15_000;

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    // A window thread never panics (panic = abort), so poisoning cannot occur;
    // recover the data instead of propagating it anyway.
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub(super) fn hub_event(event: &str, fields: &[(&str, &str)]) {
    if let Some(h) = HUB.get() {
        lock(&h.diag).event(event, fields);
    }
}

/// The class / owner-property names (Dev instance scope applied).
pub fn hub_names() -> (String, String) {
    let scope = instance_scope();
    (
        scoped(CURRENT.hub_class, scope.as_deref()),
        scoped(CURRENT.mutex_name, scope.as_deref()),
    )
}

/// Starts the hub thread; returns without waiting for its window (a second
/// process retries for 2 s). `owner`: this process holds the instance mutex,
/// so the hub is marked as the forwarding receiver.
pub fn start(shared: Shared, owner: bool) -> io::Result<()> {
    let diag = Diagnostics::new(shared.log.clone(), shared.perf.clone(), shared.clock);
    if HUB
        .set(Hub {
            shared,
            reg: Mutex::new(Registry::default()),
            empty: Condvar::new(),
            inboxes: Mutex::new(HashMap::new()),
            archives: Default::default(),
            settings_window: Mutex::new(super::settings_window::Inbox::default()),
            onboarding_inboxes: Mutex::new(HashMap::new()),
            crash_inboxes: Mutex::new(HashMap::new()),
            backup_inboxes: Mutex::new(HashMap::new()),
            bindings: Mutex::new(None),
            bindings_save: Mutex::new(()),
            recording_shortcut: false.into(),
            probe: Mutex::new(None),
            hwnd: AtomicIsize::new(0),
            thread: Mutex::new(None),
            action_logs: Mutex::new(Vec::new()),
            owner,
            tray_init: Mutex::new(None),
            updater_init: false.into(),
            #[cfg(not(feature = "release"))]
            autostart_actions: Mutex::new(VecDeque::new()),
            diag: Mutex::new(diag),
        })
        .is_err()
    {
        return Err(io::Error::other("hub already started"));
    }
    let thread = std::thread::Builder::new()
        .name("oriel-hub".into())
        .spawn(move || hub_thread(owner))
        .inspect_err(|_| tray_hub_unavailable())?;
    if let Some(h) = HUB.get() {
        *lock(&h.thread) = Some(thread);
        if owner {
            super::file_dialog_picker::ipc::start_listener();
        }
        h.shared.store.on_change(super::settings::publish);
        h.shared
            .store
            .on_save_error(|error| hub_event("settings_save_error", &[("error", &error)]));
    }
    Ok(())
}

/// The process-wide bindings, loaded lazily from the in-memory M5 store.
pub fn bindings() -> Arc<crate::command::Bindings> {
    let Some(h) = HUB.get() else {
        return Arc::default();
    };
    let mut current = lock(&h.bindings);
    if let Some(bindings) = &*current {
        return bindings.clone();
    }
    let json = h.shared.store.key_bindings_json().unwrap_or_default();
    let parsed = crate::command::Bindings::from_json(&json);
    let cleared = parsed.is_err();
    let bindings = parsed.unwrap_or_default();
    let bindings = Arc::new(bindings);
    *current = Some(bindings.clone());
    if cleared {
        let expected = bindings.clone();
        if let Err(err) = std::thread::Builder::new()
            .name("oriel-shortcut-settings".into())
            .spawn(move || {
                let _save = lock(&h.bindings_save);
                let still_current = lock(&h.bindings)
                    .as_ref()
                    .is_some_and(|live| Arc::ptr_eq(live, &expected));
                if still_current {
                    if let Err(err) = h.shared.store.save_key_bindings_json("") {
                        hub_event("shortcut_settings_error", &[("error", &err.to_string())]);
                    }
                }
            })
        {
            hub_event("shortcut_settings_error", &[("error", &err.to_string())]);
        }
    }
    bindings
}

pub(super) fn preload_bindings() {
    if HUB.get().is_some_and(|h| {
        h.shared
            .store
            .key_bindings_json()
            .is_some_and(|json| !json.is_empty())
    }) {
        bindings();
    }
}

/// Refresh the process cache after an external in-memory schema publication; no I/O.
pub(super) fn reload_bindings() {
    let Some(h) = HUB.get() else {
        return;
    };
    let json = h.shared.store.key_bindings_json().unwrap_or_default();
    let next = crate::command::Bindings::from_json(&json).unwrap_or_default();
    let mut current = lock(&h.bindings);
    if current.as_ref().is_none_or(|old| **old != next) {
        *current = Some(Arc::new(next));
    }
}

/// Save a binding edit through the M5 store, then notify each UI thread.
/// Call from a worker because the settings save can perform disk I/O.
pub fn apply_and_save(bindings: &crate::command::Bindings) -> io::Result<()> {
    let h = HUB
        .get()
        .ok_or_else(|| io::Error::other("hub is not running"))?;
    let json = bindings.to_json();
    let bindings = Arc::new(crate::command::Bindings::from_json(&json)?);
    {
        let _save = lock(&h.bindings_save);
        h.shared.store.save_key_bindings_json(&json)?;
        *lock(&h.bindings) = Some(bindings);
    }
    let windows = lock(&h.reg).shortcut_windows();
    for hwnd in windows {
        let _ = platform::post(HWND(hwnd as _), super::shortcuts::WM_BINDINGS_CHANGED);
    }
    Ok(())
}

#[cfg(not(feature = "release"))]
pub(super) fn save_zip_codepage(requested: i64) -> io::Result<()> {
    let h = HUB
        .get()
        .ok_or_else(|| io::Error::other("hub is not running"))?;
    static SAVE: Mutex<()> = Mutex::new(());
    let _guard = lock(&SAVE);
    let cp = h
        .shared
        .store
        .set_zip_legacy_code_page(u32::try_from(requested).unwrap_or(0))?;
    oriel_fs::archive::set_code_page(cp);
    hub_event(
        "zip_codepage",
        &[
            ("requested", &requested.to_string()),
            ("effective", &cp.to_string()),
        ],
    );
    for hwnd in lock(&h.reg).shortcut_windows() {
        let _ = platform::post(HWND(hwnd as _), super::shell::WM_ZIP);
    }
    Ok(())
}
pub fn set_recording_shortcut(recording: bool) {
    if let Some(h) = HUB.get() {
        h.recording_shortcut.store(recording, Ordering::Release);
    }
}

pub fn recording_shortcut() -> bool {
    HUB.get()
        .is_some_and(|h| h.recording_shortcut.load(Ordering::Acquire))
}

pub fn shared() -> Option<Shared> {
    HUB.get().map(|h| h.shared.clone())
}

/// False for a second process with its own settings (`--new-instance`).
pub(super) fn is_owner() -> bool {
    HUB.get().is_some_and(|h| h.owner)
}

/// Wakes the thread of the hub. Without a window there is nobody to wake: a starting hub
/// looks at everything itself, and an ending one no longer needs to.
pub(super) fn post(message: u32) {
    let Some(h) = HUB.get() else { return };
    let raw = h.hwnd.load(Ordering::Acquire);
    if raw != 0 && raw != HUB_UNAVAILABLE {
        let _ = platform::post(HWND(raw as *mut _), message);
    }
}

fn hub_thread(owner: bool) {
    let (class, owner_name) = hub_names();
    let class_w: Vec<u16> = class.encode_utf16().chain(Some(0)).collect();
    // SAFETY: class buffer lives through registration and creation; the window is
    // message-only (HWND_MESSAGE), owned by this thread until process exit.
    let hwnd = unsafe {
        let Ok(module) = GetModuleHandleW(None) else {
            tray_hub_unavailable();
            return;
        };
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(hub_proc),
            hInstance: module.into(),
            lpszClassName: PCWSTR(class_w.as_ptr()),
            ..Default::default()
        };
        if RegisterClassExW(&wc) == 0 {
            hub_event("hub_error", &[("step", "register_class")]);
            tray_hub_unavailable();
            return;
        }
        match CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            PCWSTR(class_w.as_ptr()),
            PCWSTR::null(),
            WINDOW_STYLE::default(),
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            HMENU::default(),
            module,
            None,
        ) {
            Ok(hwnd) => hwnd,
            Err(_) => {
                hub_event("hub_error", &[("step", "create_window")]);
                tray_hub_unavailable();
                return;
            }
        }
    };
    if owner {
        // SAFETY: non-owning marker on our message window; the second process
        // forwards only to the hub of the mutex owner (not --new-instance hubs).
        unsafe {
            let _ = SetPropW(hwnd, &HSTRING::from(owner_name), HANDLE(hwnd.0));
        }
    }
    if let Some(h) = HUB.get() {
        h.hwnd.store(hwnd.0 as isize, Ordering::Release);
        if lock(&h.reg).exiting {
            // SAFETY: this thread owns the newly created hub window; shutdown
            // can race startup before the main thread sees its HWND.
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            h.hwnd.store(0, Ordering::Release);
            return;
        }
    }
    // SAFETY: own window, unique timer id, no callback.
    unsafe {
        SetTimer(hwnd, WM_HUB_VALVE, VALVE_MS, None);
    }
    // SAFETY: registration copies the name. Handle only queued posts below:
    // SendMessage goes straight to hub_proc and never reaches this branch.
    let update = unsafe { RegisterWindowMessageW(&HSTRING::from(CURRENT.exit_for_update)) };
    hub_event("hub_ready", &[]);
    key_helper::control::initialize();
    initialize_pending_tray(hwnd);
    trigger::follow_settings(hwnd);
    if HUB
        .get()
        .is_some_and(|h| h.updater_init.swap(false, Ordering::AcqRel))
    {
        updater::on_hub_message(hwnd, 1);
    }
    let mut msg = MSG::default();
    // SAFETY: stack MSG, blocking loop of the hub thread; it lives until exit.
    unsafe {
        while GetMessageW(&mut msg, HWND::default(), 0, 0).0 > 0 {
            if msg.hwnd != hwnd && msg.message >= WM_APP {
                match key_helper::receive(hwnd, &msg) {
                    Some(key_helper::Action::Ctrl) => trigger::helper_shortcut(),
                    Some(key_helper::Action::WinE) => activate_from_win_e(),
                    None => {}
                }
            }
            if update != 0 && msg.hwnd == hwnd && msg.message == update {
                if msg.wParam.0 == 0 && msg.lParam.0 == 0 && !process_exiting() {
                    exit_from_tray();
                }
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    key_helper::listen(key_helper::Action::Ctrl, false);
    key_helper::listen(key_helper::Action::WinE, false);
    win_e::listen(hwnd, false);
    explorer::listen(false);
    if let Some(h) = HUB.get() {
        h.hwnd.store(0, Ordering::Release);
    }
}

unsafe extern "system" fn hub_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_CLOSE => {
            win_e::begin_exit();
            trigger::stop(hwnd);
            // SAFETY: only the hub owner thread destroys its own message window.
            unsafe {
                let _ = DestroyWindow(hwnd);
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        win_e::WM_ACTIVATE_MAIN => {
            if wp.0 == 0 && lp.0 == 0 && key_helper::local(key_helper::Action::WinE) {
                activate_from_win_e();
            }
            LRESULT(0)
        }
        tray::WM_TRAY_INIT => {
            initialize_pending_tray(hwnd);
            LRESULT(0)
        }
        updater::WM_UPDATE_HUB => {
            updater::on_hub_message(hwnd, wp.0);
            LRESULT(0)
        }
        #[cfg(not(feature = "release"))]
        tray::WM_AUTOSTART_TEST => {
            drain_autostart_actions();
            LRESULT(0)
        }
        WM_COPYDATA => {
            let received = Instant::now();
            if lp.0 == 0 {
                return LRESULT(0);
            }
            // SAFETY: WM_COPYDATA supplies OS-marshalled storage for this call;
            // it is copied before returning, sender pointers are never retained.
            let data = unsafe {
                (lp.0 as *const windows::Win32::System::DataExchange::COPYDATASTRUCT)
                    .read_unaligned()
            };
            if data.dwData != ipc::COPYDATA_MAGIC
                || data.cbData as usize > ipc::MAX_PAYLOAD
                || data.cbData < 4
                || data.lpData.is_null()
            {
                return LRESULT(0);
            }
            // SAFETY: validated bounded non-null buffer, valid during the callback.
            let bytes = unsafe {
                std::slice::from_raw_parts(data.lpData as *const u8, data.cbData as usize)
            };
            let Ok(request) = ipc::decode_request(bytes) else {
                return LRESULT(0);
            };
            LRESULT(isize::from(enqueue(received, request)))
        }
        downloads::RELOAD => {
            downloads::reload();
            LRESULT(0)
        }
        downloads::NOTICE => {
            downloads::notify();
            LRESULT(0)
        }
        WM_DRIVES_CHANGED => {
            platform::kill_timer(hwnd, DRIVE_RECHECK);
            platform::set_timer(hwnd, DRIVE_SETTLE, DRIVE_SETTLE_MS);
            LRESULT(0)
        }
        WM_TIMER if matches!(wp.0, DRIVE_SETTLE | DRIVE_RECHECK) => {
            platform::kill_timer(hwnd, wp.0);
            index::drives_changed();
            downloads::volumes_changed();
            if wp.0 == DRIVE_SETTLE {
                // The first broadcast can precede assignment of the drive letter.
                platform::set_timer(hwnd, DRIVE_RECHECK, crate::sidebar::DEBOUNCE_MS as u32);
            }
            LRESULT(0)
        }
        WM_TIMER if wp.0 == WM_HUB_VALVE => {
            // SAFETY: own one-shot valve timer.
            unsafe {
                let _ = KillTimer(hwnd, WM_HUB_VALVE);
            }
            if HUB.get().is_some_and(|h| !lock(&h.reg).is_ready()) {
                hub_event("activation_valve", &[]);
            }
            mark_ready();
            LRESULT(0)
        }
        WM_TIMER if wp.0 == updater::TIMER_HUB_UPDATE => {
            updater::on_hub_timer(hwnd);
            LRESULT(0)
        }
        key_helper::WM_REFRESH => {
            key_helper::listen(key_helper::Action::WinE, takeover_live());
            trigger::follow_settings(hwnd);
            LRESULT(0)
        }
        trigger::WM_SHORTCUT_CHANGED => {
            trigger::follow_settings(hwnd);
            LRESULT(0)
        }
        WM_INPUT => {
            trigger::on_raw_input(hwnd, lp);
            // SAFETY: unchanged arguments. Windows releases the data of the message there.
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
        WM_TIMER if wp.0 == trigger::GESTURE_TIMER => {
            trigger::on_gesture_timer(hwnd);
            LRESULT(0)
        }
        WM_TIMER if wp.0 == trigger::GAMES_TIMER => {
            trigger::on_games_timer();
            LRESULT(0)
        }
        WM_HOTKEY => {
            trigger::on_hot_key(wp.0);
            LRESULT(0)
        }
        // SAFETY: unchanged arguments of our own window procedure.
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

const SELECT_LIMIT: Duration = Duration::from_secs(5);
const SELECT_WAIT: Duration = Duration::from_millis(100);
const CONTACT_WAIT: Duration = Duration::from_millis(400);

enum Selection {
    Contacted,
    Selected(Vec<PathBuf>),
}

#[cfg(not(feature = "release"))]
fn dev_select(scoped: bool, flag: Option<&str>) -> bool {
    scoped && flag == Some("1")
}

fn select_enabled() -> bool {
    #[cfg(feature = "release")]
    return oriel_shell::default_fm::owns_folder_open();
    #[cfg(not(feature = "release"))]
    dev_select(
        instance_scope().is_some(),
        std::env::var("ORIEL_SHELL_SELECT").ok().as_deref(),
    )
}

fn shell_folder(kind: RequestKind, folder: &std::path::Path) -> bool {
    kind == RequestKind::Open && folder.is_absolute()
}

fn selection_event(event: oriel_shell::folder_window::Event) {
    use oriel_shell::folder_window::Event;
    if !HUB.get().is_some_and(|h| h.shared.perf.is_some()) {
        return;
    }
    match event {
        Event::Registered => hub_event("shell_select", &[("step", "registered")]),
        Event::Contacted(elapsed) => hub_event(
            "shell_select",
            &[
                ("step", "contacted"),
                ("ms", &elapsed.as_millis().to_string()),
            ],
        ),
        Event::Selected { count, elapsed } => hub_event(
            "shell_select",
            &[
                ("step", "selected"),
                ("count", &count.to_string()),
                ("ms", &elapsed.as_millis().to_string()),
            ],
        ),
        Event::Timeout => hub_event("shell_select", &[("step", "timeout")]),
        Event::Failed(stage, code) => hub_event(
            "shell_select",
            &[
                ("step", "failed"),
                ("stage", stage),
                ("code", &format!("{code:#010x}")),
            ],
        ),
    }
}

fn reveal(folder: PathBuf, paths: Vec<PathBuf>) -> Forward {
    let names = paths
        .iter()
        .filter_map(|path| path.file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .collect();
    Forward::Reveal { folder, names }
}

/// The primary may not have an HWND yet. submit queues until mark_ready.
pub fn listen_for_selection(request: &Request) {
    if !select_enabled() {
        return;
    }
    let folder = PathBuf::from(request.path_string());
    if !shell_folder(request.kind.clone(), &folder) {
        return;
    }
    let received = Instant::now();
    let foreground = Some(foreground_id());
    oriel_shell::folder_window::listen(
        folder.clone(),
        SELECT_LIMIT,
        selection_event,
        || {},
        move |paths| {
            submit(Delivery {
                forward: reveal(folder, paths),
                received,
                foreground,
            });
        },
    );
}

fn forward_folder(
    folder: PathBuf,
    received: Instant,
    foreground: isize,
    mut receive: impl FnMut(Duration) -> std::result::Result<Selection, mpsc::RecvTimeoutError>
        + Send
        + 'static,
    send: impl Fn(Delivery) + Send + 'static,
) {
    let deliver = move |forward| {
        send(Delivery {
            forward,
            received,
            foreground: Some(foreground),
        })
    };
    let first = match receive(SELECT_WAIT) {
        Ok(Selection::Contacted) => receive(CONTACT_WAIT),
        other => other,
    };
    match first {
        Ok(Selection::Selected(paths)) => deliver(reveal(folder, paths)),
        Err(mpsc::RecvTimeoutError::Disconnected) => deliver(Forward::Folder(folder)),
        Err(mpsc::RecvTimeoutError::Timeout) | Ok(Selection::Contacted) => {
            deliver(Forward::Folder(folder.clone()));
            // Never hold up the next request on oriel-forward.
            let result = std::thread::Builder::new()
                .name("oriel-late-select".into())
                .spawn(move || {
                    // Contact can itself arrive late. Only the selection opens a view.
                    while let Ok(signal) = receive(SELECT_LIMIT) {
                        if let Selection::Selected(paths) = signal {
                            hub_event("shell_select", &[("step", "late")]);
                            deliver(reveal(folder, paths));
                            break;
                        }
                    }
                });
            if let Err(e) = result {
                selection_event(oriel_shell::folder_window::Event::Failed(
                    "late_worker",
                    e.raw_os_error().unwrap_or_default(),
                ));
            }
        }
    }
}

/// Hands the request to the resolver worker (created on first use).
fn enqueue(received: Instant, request: Request) -> bool {
    explorer::next_open();
    let foreground = foreground_id();
    let Some(h) = HUB.get() else {
        return false;
    };
    // Serialize acceptance with the last main window beginning its close.
    let reg = lock(&h.reg);
    if reg.exiting {
        return false;
    }
    hub_event(
        "forward_received",
        &[("kind", &format!("{:?}", request.kind))],
    );
    let mut probe = lock(&h.probe);
    if probe.is_none() {
        let (tx, rx) = mpsc::channel::<(Instant, Request, isize)>();
        let spawned = std::thread::Builder::new()
            .name("oriel-forward".into())
            .spawn(move || {
                for (received, request, foreground) in rx {
                    if let Some(forward) = resolve(&request, &mut oriel_core::cli::probe_fs) {
                        if let Forward::Folder(folder) = &forward {
                            if shell_folder(request.kind, folder) && select_enabled() {
                                let (tx, rx) = mpsc::channel();
                                let contact = tx.clone();
                                let deadline = Instant::now() + SELECT_LIMIT;
                                oriel_shell::folder_window::listen(
                                    folder.clone(),
                                    SELECT_LIMIT,
                                    selection_event,
                                    move || {
                                        let _ = contact.send(Selection::Contacted);
                                    },
                                    move |paths| {
                                        let _ = tx.send(Selection::Selected(paths));
                                    },
                                );
                                forward_folder(
                                    folder.clone(),
                                    received,
                                    foreground,
                                    move |timeout| {
                                        let left =
                                            deadline.saturating_duration_since(Instant::now());
                                        rx.recv_timeout(timeout.min(left))
                                    },
                                    submit,
                                );
                                continue;
                            }
                        }
                        submit(Delivery {
                            forward,
                            foreground: Some(foreground),
                            received,
                        });
                    } else {
                        hub_event("forward_dropped", &[("path", &request.path_string())]);
                    }
                }
            });
        if spawned.is_err() {
            return false;
        }
        *probe = Some(tx);
    }
    probe
        .as_ref()
        .is_some_and(|tx| tx.send((received, request, foreground)).is_ok())
}

/// Classify a forwarded request off the UI threads (01 §主实例接收重定向):
/// unreachable `--select` targets are dropped (`None`), missing paths only
/// bring the window to the front.
pub(crate) fn resolve(request: &Request, probe: &mut dyn FnMut(&str) -> Probe) -> Option<Forward> {
    let text = request.path_string();
    let split = |p: &str| {
        launch::select_parent(std::path::Path::new(p))
            .map(|(parent, name)| Forward::Select { parent, name })
    };
    Some(match request.kind {
        RequestKind::Activate => Forward::ActivateAllIfHidden,
        RequestKind::NewWindow => Forward::NewWindow,
        RequestKind::Open => {
            if let Some(host) = text
                .strip_prefix(oriel_core::cli::OPEN_DOWNLOADS)
                .and_then(|rest| rest.strip_prefix(':'))
            {
                return oriel_core::cli::download_site(host).map(Forward::DownloadSite);
            }
            if text.eq_ignore_ascii_case(oriel_core::location::HOME_ADDRESS) {
                Forward::Special(Location::Home)
            } else if launch::is_recycle_bin(&text) {
                Forward::Special(Location::RecycleBin)
            } else if launch::is_this_pc(&text) || launch::is_shell_prefix(&text) {
                Forward::Activate
            } else {
                match launch::open_path(&text, probe(&text)) {
                    launch::Launch::Folder(root) | launch::Launch::Archive { root, .. } => {
                        Forward::Folder(root)
                    }
                    launch::Launch::File(_) => split(&text).unwrap_or(Forward::Activate),
                    _ => {
                        hub_event("forward_missing", &[("path", &text)]);
                        Forward::Activate
                    }
                }
            }
        }
        RequestKind::Select => match probe(&text) {
            Probe::Missing => {
                let (parent, _) = launch::select_parent(std::path::Path::new(&text))?;
                if probe(&parent.to_string_lossy()) != Probe::Dir {
                    return None;
                }
                split(&text)?
            }
            Probe::Dir => split(&text).unwrap_or(Forward::Folder(text.into())),
            Probe::File => split(&text)?,
        },
    })
}

pub(super) fn submit(delivery: Delivery) {
    let Some(h) = HUB.get() else {
        return;
    };
    let mut reg = lock(&h.reg);
    match reg.submit(delivery) {
        Some(d) => {
            dispatch(h, &reg, d);
        }
        None => {
            let queued = reg.queued().to_string();
            drop(reg);
            hub_event("forward_queued", &[("queued", &queued)]);
        }
    }
}

/// For what must not wait until a window is ready: nobody expects a file to disappear
/// later, and the startup queue drops what does not fit. False if no window takes it.
pub(super) fn submit_now(delivery: Delivery) -> bool {
    let Some(h) = HUB.get() else {
        return false;
    };
    let reg = lock(&h.reg);
    dispatch(h, &reg, delivery)
}

/// False if no window takes the request.
fn dispatch(h: &Hub, reg: &Registry<Delivery>, delivery: Delivery) -> bool {
    let posted = post_delivery(&h.inboxes, reg, delivery, |hwnd| {
        // SAFETY: payload-free wake; the owned payload waits in the inbox.
        unsafe { PostMessageW(HWND(hwnd as *mut _), WM_FORWARD, WPARAM(0), LPARAM(0)) }.is_ok()
    });
    if !posted {
        if let Ok(mut d) = h.diag.try_lock() {
            d.event("forward_no_window", &[]);
        }
    }
    posted
}

/// Most recently activated window first; a window whose queue cannot be
/// posted (being destroyed) passes the request to the next one.
fn post_delivery(
    inboxes: &Mutex<HashMap<WindowNo, VecDeque<Delivery>>>,
    reg: &Registry<Delivery>,
    mut delivery: Delivery,
    mut post: impl FnMut(isize) -> bool,
) -> bool {
    let targets = reg.targets();
    // The previous main may have closed while its successor is still starting.
    // Only navigation can wait here. In particular, never defer a delete.
    if targets.is_empty()
        && !reg.exiting
        && matches!(
            delivery.forward,
            Forward::SearchComputer(_) | Forward::Activate | Forward::DownloadSite(_)
        )
    {
        if let Some(no) = reg.starting_main() {
            lock(inboxes).entry(no).or_default().push_back(delivery);
            return true;
        }
    }
    for target in targets {
        // Keep the enqueue and rollback together so a failed post cannot remove
        // another sender's request or retry a delete already taken by a window.
        let mut inboxes = lock(inboxes);
        let inbox = inboxes.entry(target.no).or_default();
        inbox.push_back(delivery);
        if post(target.hwnd) {
            return true;
        }
        delivery = inbox
            .pop_back()
            .expect("just enqueued under the inbox lock");
    }
    false
}

/// The primary window consumed its startup arguments (or the valve fired):
/// queued requests are dispatched in arrival order, once.
pub(crate) fn mark_ready() {
    let Some(h) = HUB.get() else {
        return;
    };
    let mut reg = lock(&h.reg);
    let queued = reg.mark_ready();
    let n = queued.len();
    for d in queued {
        dispatch(h, &reg, d);
    }
    drop(reg);
    if n > 0 {
        hub_event("forward_replayed", &[("count", &n.to_string())]);
    }
}

pub(crate) fn reserve() -> WindowNo {
    HUB.get().map_or(1, |h| lock(&h.reg).reserve())
}

/// UIA's first WM_GETOBJECT can arrive during an APP borrow. The registry is
/// independent of APP and excludes tool windows here.
pub(super) fn uia_window(hwnd: isize) -> Option<WindowNo> {
    let h = HUB.get()?;
    lock(&h.reg).window_for_hwnd(hwnd)
}

pub(crate) fn register(no: WindowNo, hwnd: HWND, primary: bool, kind: Kind) -> bool {
    if let Some(h) = HUB.get() {
        // SAFETY: thread id of the calling (owning) UI thread.
        let thread = unsafe { windows::Win32::System::Threading::GetCurrentThreadId() };
        let mut reg = lock(&h.reg);
        if matches!(kind, Kind::Tool(_)) && reg.main_count() == 0 {
            return false;
        }
        reg.register(no, hwnd.0 as isize, thread, primary, kind);
        if reg.exiting && kind == Kind::Main {
            post_close(hwnd);
        } else if kind == Kind::Main && lock(&h.inboxes).contains_key(&no) {
            // The normal message loop starts after the software first frame.
            let _ = platform::post(hwnd, WM_FORWARD);
        }
        drop(reg);
        super::settings::registered(no, hwnd);
        super::appearance::registered(hwnd);
        if kind == Kind::Tool(ToolKind::Settings) {
            let _ = platform::post(hwnd, super::settings_window::WM_SETTINGS_WINDOW);
        }
        if kind == Kind::Tool(ToolKind::Onboarding) {
            let _ = platform::post(hwnd, super::onboarding::WM_ONBOARDING);
        }
    }
    true
}

// A standalone picker has no Hub, but asynchronous font/icon workers still
// need a target. These observers own no inbox, acknowledgement or exit vote.
static PICKERS: Mutex<Vec<RegisteredPicker>> = Mutex::new(Vec::new());
struct RegisteredPicker {
    hwnd: isize,
    /// Only an open or save dialog has it, not every window that uses this list.
    take_found: Option<TakeFound>,
}
type TakeFound = Box<dyn Fn(FoundItem) + Send>;
pub(super) struct PickerRegistration(isize);

pub(super) fn register_picker(hwnd: HWND) -> PickerRegistration {
    let id = hwnd.0 as isize;
    lock(&PICKERS).push(RegisteredPicker {
        hwnd: id,
        take_found: None,
    });
    PickerRegistration(id)
}
impl PickerRegistration {
    /// From now on the search window can give this dialog a file or folder. `take` runs on
    /// the thread of the search window, so it only passes the item on.
    pub(super) fn takes_found_items(&self, take: impl Fn(FoundItem) + Send + 'static) {
        let mut pickers = lock(&PICKERS);
        if let Some(picker) = pickers.iter_mut().find(|picker| picker.hwnd == self.0) {
            picker.take_found = Some(Box::new(take));
        }
    }
}
impl Drop for PickerRegistration {
    fn drop(&mut self) {
        lock(&PICKERS).retain(|picker| picker.hwnd != self.0);
    }
}
pub(super) fn notify_pickers(message: u32) {
    for picker in lock(&PICKERS).iter() {
        let _ = platform::post(HWND(picker.hwnd as _), message);
    }
}

pub(super) fn is_file_dialog(hwnd: HWND) -> bool {
    let pickers = lock(&PICKERS);
    let mut dialogs = pickers.iter().filter(|picker| picker.take_found.is_some());
    dialogs.any(|picker| picker.hwnd == hwnd.0 as isize)
}

/// False if this is no open or save dialog, or if it is gone.
pub(super) fn give_to_file_dialog(hwnd: HWND, item: FoundItem) -> bool {
    let pickers = lock(&PICKERS);
    let picker = pickers.iter().find(|picker| picker.hwnd == hwnd.0 as isize);
    match picker.and_then(|picker| picker.take_found.as_ref()) {
        Some(take_found) => {
            take_found(item);
            true
        }
        None => false,
    }
}

pub(super) fn with_settings_targets<R>(publish: impl FnOnce(Vec<(WindowNo, isize)>) -> R) -> R {
    if let Some(h) = HUB.get() {
        // Keep registration/removal serialized until every owned inbox and post exists.
        let registry = lock(&h.reg);
        let targets = registry
            .settings_targets()
            .into_iter()
            .map(|e| (e.no, e.hwnd))
            .collect();
        publish(targets)
    } else {
        publish(Vec::new())
    }
}

pub(crate) fn activated(no: WindowNo) {
    if let Some(h) = HUB.get() {
        lock(&h.reg).activated(no);
    }
}

pub(crate) fn set_strip(no: WindowNo, strip: [i32; 4]) {
    if let Some(h) = HUB.get() {
        lock(&h.reg).set_strip(no, strip);
    }
}

pub(super) fn set_folder(no: WindowNo, folder: PathBuf) {
    if let Some(h) = HUB.get() {
        lock(&h.reg).set_folder(no, folder);
    }
}

/// The folder that is open in the main window that was used last, if there is one.
pub(super) fn last_folder() -> Option<PathBuf> {
    lock(&HUB.get()?.reg).last_folder()
}

pub(super) fn session_owner() -> Option<WindowNo> {
    HUB.get().and_then(|h| lock(&h.reg).session_owner())
}

pub(super) fn is_session_owner(no: WindowNo) -> bool {
    session_owner() == Some(no)
}

fn report_session_owner_transfer(from: WindowNo, successor: Option<WindowNo>) {
    if let Some(window) = successor {
        hub_event(
            "session_owner",
            &[("window", &window.to_string()), ("from", &from.to_string())],
        );
    }
}

pub(super) fn archive_message(no: WindowNo, message: super::password::Message) {
    let Some(h) = HUB.get() else { return };
    let reg = lock(&h.reg);
    let Some(hwnd) = reg.hwnd_of(no) else { return };
    lock(&h.archives).entry(no).or_default().push_back(message);
    let _ = platform::post(HWND(hwnd as _), super::password::WM_INBOX);
}
pub(super) fn take_archives(no: WindowNo) -> VecDeque<super::password::Message> {
    HUB.get()
        .and_then(|h| lock(&h.archives).remove(&no))
        .unwrap_or_default()
}
pub(super) fn archive_windows() -> Vec<registry::Entry> {
    HUB.get()
        .map(|h| lock(&h.reg).targets())
        .unwrap_or_default()
}

pub(super) fn bin_changed(owner: HWND, change: usize) {
    if let Some(h) = HUB.get() {
        for entry in lock(&h.reg).targets() {
            let hwnd = HWND(entry.hwnd as _);
            if hwnd != owner {
                let _ = platform::post_with(hwnd, super::recycle::WM_BIN_CHANGED, change);
            }
        }
    }
}

pub(super) fn tags_changed() {
    notify_pickers(super::tags::WM_TAGS_CHANGED);
    if let Some(h) = HUB.get() {
        for entry in lock(&h.reg).targets() {
            let _ = platform::post(HWND(entry.hwnd as _), super::tags::WM_TAGS_CHANGED);
        }
    }
}
/// Every kind of window can show a folder, also the preview in its own window.
pub(super) fn folder_icons_changed() {
    let message = super::folder_icons::WM_FOLDER_ICONS;
    notify_pickers(message);
    with_settings_targets(|windows| {
        for (_, hwnd) in windows {
            let _ = platform::post(HWND(hwnd as _), message);
        }
    });
}
pub(super) fn git_invalidated() {
    git_broadcast(2);
}
fn git_broadcast(reason: usize) {
    if let Some(h) = HUB.get() {
        for entry in lock(&h.reg).targets() {
            let _ = platform::post_with(HWND(entry.hwnd as _), super::git::WM_STATUS, reason);
        }
    }
}
pub(crate) const WM_RECENT: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 103;
pub(crate) fn recent_changed() {
    if let Some(h) = HUB.get() {
        for entry in lock(&h.reg).targets().into_iter().filter(|e| !e.hidden) {
            let _ = platform::post(HWND(entry.hwnd as _), WM_RECENT);
        }
    }
}
pub(super) fn favorites_changed() {
    notify_pickers(super::favorites::WM_FAVORITES);
    if let Some(h) = HUB.get() {
        for entry in lock(&h.reg).targets() {
            let _ = platform::post(HWND(entry.hwnd as _), super::favorites::WM_FAVORITES);
        }
    }
}
pub(crate) fn closed(no: WindowNo) {
    super::stall_watch::forget(no);
    if let Some(h) = HUB.get() {
        let (close, successor) = {
            let mut reg = lock(&h.reg);
            let main = is_main(&reg, no);
            let successor = reg.close(no);
            let close = if main {
                reg.tools_to_close_after_main_closed()
            } else {
                Vec::new()
            };
            (close, successor)
        };
        if lock(&h.reg).main_count() == 0 {
            #[cfg(not(feature = "release"))]
            let mut step = super::shutdown_trace(None);
            super::search_window::begin_exit();
            super::index::stop();
            #[cfg(not(feature = "release"))]
            step("index_stop");
            oriel_fs::remote::Service::shutdown_global();
            #[cfg(not(feature = "release"))]
            step("remote_stop");
            super::favorites::stop();
            #[cfg(not(feature = "release"))]
            step("favorites");
            super::tags::stop();
            #[cfg(not(feature = "release"))]
            step("tags");
            super::folder_icons::stop();
            #[cfg(not(feature = "release"))]
            step("folder_icons");
        }
        report_session_owner_transfer(no, successor);
        refresh_settings_owner();
        close_tools(close);
    }
}

fn is_main(reg: &Registry<Delivery>, no: WindowNo) -> bool {
    reg.get(no).is_some_and(|entry| entry.kind == Kind::Main)
}

fn close_tools(hwnds: Vec<isize>) {
    for hwnd in hwnds {
        #[cfg(not(feature = "release"))]
        {
            let kind = [
                ToolKind::Settings,
                ToolKind::Onboarding,
                ToolKind::QuickLook,
                ToolKind::ActionLog,
            ]
            .into_iter()
            .find(|&kind| tool_entry(kind).is_some_and(|e| e.hwnd == hwnd));
            hub_event(
                "tool_close_request",
                &[
                    ("kind", kind.map_or("tool", ToolKind::diagnostic_name)),
                    ("hwnd", &hwnd.to_string()),
                ],
            );
        }
        if tool_entry(ToolKind::Settings).is_some_and(|e| e.hwnd == hwnd) {
            settings_message(super::settings_window::Message::Close { force: true });
        } else {
            post_close(HWND(hwnd as *mut _));
        }
    }
}

pub(crate) fn open_tool(kind: ToolKind, opener: HWND) {
    open_tool_at(kind, opener, None, None);
}

pub(crate) fn open_settings(opener: HWND, section: Option<crate::controls::Page>) {
    open_tool_at(ToolKind::Settings, opener, section, None);
}

pub(super) fn open_onboarding(opener: HWND, reason: super::onboarding::Reason, started: Instant) {
    open_tool_at(ToolKind::Onboarding, opener, None, Some((reason, started)));
}

fn open_tool_at(
    kind: ToolKind,
    opener: HWND,
    section: Option<crate::controls::Page>,
    onboarding: Option<(super::onboarding::Reason, Instant)>,
) {
    let started = onboarding.map_or_else(Instant::now, |(_, started)| started);
    let Some(h) = HUB.get() else {
        return;
    };
    let no = {
        let mut reg = lock(&h.reg);
        if reg.exiting || reg.main_count() == 0 {
            return;
        }
        let action = registry::open_tool(&reg, kind);
        let no = match action {
            OpenTool::Spawn => {
                let no = reg.reserve();
                reg.register(no, 0, 0, false, Kind::Tool(kind));
                no
            }
            _ => reg.tool(kind).expect("reserved tool").no,
        };
        if kind == ToolKind::Settings {
            let mut state = lock(&h.settings_window);
            state.owner = reg
                .targets()
                .into_iter()
                .find(|e| e.hwnd == opener.0 as isize)
                .map(|e| e.no);
            state
                .messages
                .entry(no)
                .or_default()
                .push_back(super::settings_window::Message::Open { section, started });
        }
        if let Some((reason, started)) = onboarding {
            lock(&h.onboarding_inboxes)
                .entry(no)
                .or_default()
                .push_back(super::onboarding::Message::Open { reason, started });
        }
        match action {
            OpenTool::Starting => return,
            OpenTool::Activate(hwnd) => {
                drop(reg);
                let message = if kind == ToolKind::Settings {
                    super::settings_window::WM_SETTINGS_WINDOW
                } else if kind == ToolKind::Onboarding {
                    super::onboarding::WM_ONBOARDING
                } else {
                    tool::WM_TOOL_ACTIVATE
                };
                let _ = platform::post(HWND(hwnd as *mut _), message);
                return;
            }
            OpenTool::Spawn => no,
        }
    };
    let spec = tool::ToolSpec::new(kind, opener, started);
    let shared = h.shared.clone();
    if let Err(error) = std::thread::Builder::new()
        .name(format!("ui-tool-{no}"))
        .spawn(move || startup::run_tool(no, spec, shared))
    {
        unregister(no);
        hub_event(
            "hub_error",
            &[("step", "open_tool"), ("error", &error.to_string())],
        );
    }
}

pub(super) fn settings_message(message: super::settings_window::Message) {
    let Some(h) = HUB.get() else {
        return;
    };
    let reg = lock(&h.reg);
    if let Some(entry) = reg.tool(ToolKind::Settings) {
        lock(&h.settings_window)
            .messages
            .entry(entry.no)
            .or_default()
            .push_back(message);
        if entry.hwnd != 0 {
            let _ = platform::post(
                HWND(entry.hwnd as _),
                super::settings_window::WM_SETTINGS_WINDOW,
            );
        }
    }
}
pub(super) fn take_settings_messages(no: WindowNo) -> VecDeque<super::settings_window::Message> {
    HUB.get()
        .and_then(|h| lock(&h.settings_window).messages.remove(&no))
        .unwrap_or_default()
}
pub(super) fn onboarding_message(no: WindowNo, message: super::onboarding::Message) -> bool {
    let Some(h) = HUB.get() else {
        return false;
    };
    let reg = lock(&h.reg);
    let Some(entry) = reg.get(no).filter(|e| !e.closed) else {
        return false;
    };
    let mut inboxes = lock(&h.onboarding_inboxes);
    inboxes.entry(no).or_default().push_back(message);
    if entry.hwnd != 0
        && platform::post(HWND(entry.hwnd as _), super::onboarding::WM_ONBOARDING).is_err()
    {
        inboxes.remove(&no);
        return false;
    }
    true
}
pub(super) fn take_onboarding_messages(no: WindowNo) -> VecDeque<super::onboarding::Message> {
    HUB.get()
        .and_then(|h| lock(&h.onboarding_inboxes).remove(&no))
        .unwrap_or_default()
}
#[cfg(not(feature = "release"))]
pub(super) fn first_main() -> Option<registry::Entry> {
    HUB.get()
        .and_then(|h| lock(&h.reg).get(1).cloned())
        .filter(|e| e.kind == Kind::Main && !e.closed)
}
pub(super) fn settings_owner() -> Option<(WindowNo, isize)> {
    let h = HUB.get()?;
    let reg = lock(&h.reg);
    let mut state = lock(&h.settings_window);
    let entry = state
        .owner
        .and_then(|no| reg.targets().into_iter().find(|e| e.no == no))
        .or_else(|| reg.targets().into_iter().next());
    state.owner = entry.as_ref().map(|e| e.no);
    entry.map(|e| (e.no, e.hwnd))
}
fn refresh_settings_owner() {
    settings_owner();
    settings_message(super::settings_window::Message::OwnerChanged);
}

pub(super) fn tool_entry(kind: ToolKind) -> Option<registry::Entry> {
    HUB.get().and_then(|h| lock(&h.reg).tool(kind))
}

pub(crate) fn open_in_main(path: PathBuf) {
    submit(Delivery {
        forward: Forward::Folder(path),
        foreground: None,
        received: Instant::now(),
    });
}

pub(crate) fn action_log_changed() {
    if let Some(entry) = tool_entry(ToolKind::ActionLog).filter(|entry| entry.hwnd != 0) {
        let _ = platform::post(HWND(entry.hwnd as *mut _), tool::WM_ACTION_LOG_CHANGED);
    }
}

#[cfg(not(feature = "release"))]
pub(super) fn test_log_window(step: &str, diag: &SharedDiagnostics) {
    let entry = tool_entry(ToolKind::ActionLog);
    let hwnd = entry.as_ref().map_or(0, |entry| entry.hwnd);
    match step {
        "state" => record(
            diag,
            "log_window",
            &[
                ("open", &entry.is_some().to_string()),
                ("hwnd", &hwnd.to_string()),
            ],
        ),
        "close" if hwnd != 0 => post_close(HWND(hwnd as *mut _)),
        _ => {}
    }
}

/// Called after the primary's first frame. A request made before the hub's
/// HWND is published is consumed when that HWND becomes available.
pub(super) fn request_tray(startup: Option<HWND>) -> bool {
    let Some(h) = HUB.get() else { return false };
    *lock(&h.tray_init) = Some(startup.map_or(0, |hwnd| hwnd.0 as isize));
    match h.hwnd.load(Ordering::Acquire) {
        HUB_UNAVAILABLE => false,
        0 => true,
        raw => platform::post(HWND(raw as *mut _), tray::WM_TRAY_INIT).is_ok(),
    }
}

/// Schedule post-first-frame pending-update check and hourly auto-check timer on the hub.
pub(super) fn start_updater() {
    let Some(h) = HUB.get() else { return };
    match h.hwnd.load(Ordering::Acquire) {
        HUB_UNAVAILABLE => {}
        0 => h.updater_init.store(true, Ordering::Release),
        raw => {
            let _ = platform::post_with(HWND(raw as *mut _), updater::WM_UPDATE_HUB, 1);
        }
    }
}

pub(super) fn post_update_notice() {
    let Some(h) = HUB.get() else { return };
    let raw = h.hwnd.load(Ordering::Acquire);
    if raw > 0 {
        let _ = platform::post_with(HWND(raw as *mut _), updater::WM_UPDATE_HUB, 2);
    }
}

/// Brings the windows back from the tray. Returns the one that was used last.
pub(super) fn main_window_from_tray() -> HWND {
    show_hidden(true);
    HUB.get()
        .and_then(|h| lock(&h.reg).targets().into_iter().next())
        .map_or(HWND::default(), |e| HWND(e.hwnd as *mut _))
}

fn tray_hub_unavailable() {
    if let Some(h) = HUB.get() {
        h.hwnd.store(HUB_UNAVAILABLE, Ordering::Release);
        if let Some(raw) = lock(&h.tray_init).take().filter(|&raw| raw != 0) {
            let _ = platform::post(HWND(raw as *mut _), tray::WM_TRAY_STARTUP);
        }
    }
}

fn takeover_enabled(h: &Hub) -> bool {
    h.owner && h.shared.store.explorer_takeover()
}

pub(super) fn takeover_live() -> bool {
    HUB.get()
        .is_some_and(|h| takeover_enabled(h) && !lock(&h.reg).exiting)
}

fn activate_from_win_e() {
    if takeover_live() {
        enqueue(Instant::now(), Request::activate());
    }
}

fn initialize_pending_tray(hwnd: HWND) {
    let Some(h) = HUB.get() else { return };
    let Some(startup) = lock(&h.tray_init).take() else {
        return;
    };
    let takeover = takeover_live();
    win_e::listen(hwnd, takeover);
    key_helper::listen(key_helper::Action::WinE, takeover);
    explorer::listen(takeover);
    let setting = takeover || h.shared.store.minimize_to_tray();
    if !setting {
        // Keep the icon until a main thread has made a hidden window visible.
        // Its WM_TRAY_SHOW handler requests another reconciliation afterwards.
        if tray::available() && post_show_hidden(false, true) {
            return;
        }
        tray::disable_live();
    }
    let available = setting && tray::initialize();
    if startup != 0 {
        let mode = tray::startup_mode(setting, available);
        let _ = platform::post_with(
            HWND(startup as *mut _),
            tray::WM_TRAY_STARTUP,
            usize::from(mode == tray::StartupMode::Tray),
        );
    }
}

pub(super) fn set_hidden(no: WindowNo, hidden: bool) {
    if let Some(h) = HUB.get() {
        lock(&h.reg).set_hidden(no, hidden);
    }
}

pub(super) fn begin_close(no: WindowNo, allow_tray: bool) -> CloseToTray {
    let Some(h) = HUB.get() else {
        return CloseToTray::Close;
    };
    let available = allow_tray && tray::available();
    let setting = available && (takeover_enabled(h) || h.shared.store.minimize_to_tray());
    let mut registry = lock(&h.reg);
    // Recheck under the same lock used to find windows if a re-add fails.
    let answer = registry.begin_close(no, setting, available && tray::available());
    let close = if registry.exiting {
        win_e::begin_exit();
        [
            ToolKind::Settings,
            ToolKind::Onboarding,
            ToolKind::QuickLook,
            ToolKind::ActionLog,
        ]
        .into_iter()
        .filter_map(|kind| registry.tool(kind))
        .filter(|entry| entry.hwnd != 0)
        .map(|entry| entry.hwnd)
        .collect()
    } else {
        Vec::new()
    };
    drop(registry);
    close_tools(close);
    answer
}

pub(crate) fn process_exiting() -> bool {
    HUB.get().is_some_and(|h| lock(&h.reg).exiting)
}

fn post_show_hidden(activate: bool, only_if_all_hidden: bool) -> bool {
    let Some(h) = HUB.get() else { return false };
    let targets = {
        let reg = lock(&h.reg);
        if reg.exiting {
            return false;
        }
        reg.targets()
    };
    if only_if_all_hidden && targets.iter().any(|e| !e.hidden) {
        return false;
    }
    let mut windows = 0;
    for entry in targets.into_iter().filter(|e| e.hidden) {
        let foreground = usize::from(activate && windows == 0);
        if platform::post_with(HWND(entry.hwnd as *mut _), tray::WM_TRAY_SHOW, foreground).is_ok() {
            windows += 1;
        }
    }
    if windows != 0 {
        hub_event("tray_show", &[("windows", &windows.to_string())]);
    }
    windows != 0
}

/// The main window that was used last. It may be in the tray.
pub(super) fn last_main() -> Option<WindowNo> {
    let windows = lock(&HUB.get()?.reg).targets();
    windows.first().map(|entry| entry.no)
}

/// The main window that was used last, unless all of them are in the tray.
pub(super) fn visible_main() -> Option<WindowNo> {
    let mut windows = lock(&HUB.get()?.reg).targets().into_iter();
    windows.find(|entry| !entry.hidden).map(|entry| entry.no)
}

pub(super) fn show_hidden(activate: bool) {
    post_show_hidden(activate, false);
}

pub(super) fn show_if_all_hidden() -> bool {
    post_show_hidden(true, true)
}

pub(super) fn exit_from_tray() {
    let Some(h) = HUB.get() else { return };
    let (targets, no_main) = {
        let mut reg = lock(&h.reg);
        win_e::begin_exit();
        reg.exiting = true;
        (reg.targets(), reg.main_count() == 0)
    };
    explorer::cancel_pending();
    for target in targets {
        post_close(HWND(target.hwnd as *mut _));
    }
    if no_main {
        if let Some(us) = tray::remove() {
            hub_event("tray_removed", &[("us", &us.as_micros().to_string())]);
        }
    }
}

#[cfg(not(feature = "release"))]
pub(super) fn tray_counts() -> (usize, usize) {
    let targets = HUB.get().map_or_else(Vec::new, |h| lock(&h.reg).targets());
    let hidden = targets.iter().filter(|e| e.hidden).count();
    (hidden, targets.len() - hidden)
}

#[cfg(not(feature = "release"))]
pub(super) fn close_active_main() {
    let target = HUB
        .get()
        .and_then(|h| lock(&h.reg).targets().into_iter().next());
    if let Some(target) = target {
        post_close(HWND(target.hwnd as *mut _));
    }
}

#[cfg(not(feature = "release"))]
pub(super) fn test_autostart(step: &str) {
    let Some(h) = HUB.get() else { return };
    let Some(action) = oriel_core::autostart::Action::parse(step) else {
        return;
    };
    let raw = h.hwnd.load(Ordering::Acquire);
    if raw != 0 && raw != HUB_UNAVAILABLE {
        // Only the in-process Dev flag can supply actions. The posted message
        // is a wake, with no authority to choose a registry operation.
        let mut actions = lock(&h.autostart_actions);
        actions.push_back(action);
        if platform::post(HWND(raw as *mut _), tray::WM_AUTOSTART_TEST).is_err() {
            actions.pop_back();
        }
    }
}

#[cfg(not(feature = "release"))]
fn drain_autostart_actions() {
    if let Some(h) = HUB.get() {
        let actions = std::mem::take(&mut *lock(&h.autostart_actions));
        for action in actions {
            let _ = run_autostart_action(action, &mut lock(&h.diag));
        }
    }
}

/// Open windows of the process (diagnostics / tests).
pub(crate) fn open_windows() -> usize {
    HUB.get().map_or(0, |h| lock(&h.reg).open_count())
}

/// Dock target under a screen point: `(window number, HWND)` (M5.4).
pub(crate) fn window_at(point: [i32; 2], exclude: WindowNo) -> Option<(WindowNo, isize)> {
    HUB.get()
        .and_then(|h| lock(&h.reg).window_at(point, exclude))
        .map(|e| (e.no, e.hwnd))
}

/// An owned payload for one specific window (M5.4 dock): inbox + posted wake;
/// `false` when that window is gone (the payload is dropped).
pub(crate) fn deliver(no: WindowNo, forward: Forward) -> bool {
    let Some(h) = HUB.get() else {
        return false;
    };
    let Some(hwnd) = lock(&h.reg).hwnd_of(no) else {
        return false;
    };
    lock(&h.inboxes).entry(no).or_default().push_back(Delivery {
        forward,
        foreground: None,
        received: Instant::now(),
    });
    // SAFETY: payload-free wake; the owned payload waits in the inbox.
    let posted =
        unsafe { PostMessageW(HWND(hwnd as *mut _), WM_FORWARD, WPARAM(0), LPARAM(0)) }.is_ok();
    if !posted {
        lock(&h.inboxes).get_mut(&no).and_then(VecDeque::pop_back);
    }
    posted
}

pub(crate) fn take_inbox(no: WindowNo) -> Vec<Delivery> {
    HUB.get()
        .and_then(|h| lock(&h.inboxes).remove(&no))
        .map(Vec::from)
        .unwrap_or_default()
}

/// M9.9 owns WM_APP+91. Payloads stay owned here, never in a message pointer.
pub(super) fn crash_message(no: WindowNo, message: super::crash_notice::Message) -> bool {
    let Some(h) = HUB.get() else { return false };
    let reg = lock(&h.reg);
    let Some(hwnd) = reg.hwnd_of(no) else {
        return false;
    };
    let mut inboxes = lock(&h.crash_inboxes);
    inboxes.entry(no).or_default().push_back(message);
    if platform::post(HWND(hwnd as _), super::crash_notice::WM_CRASH_NOTICE).is_err() {
        inboxes.get_mut(&no).and_then(VecDeque::pop_back);
        return false;
    }
    true
}
pub(super) fn take_crash_messages(no: WindowNo) -> VecDeque<super::crash_notice::Message> {
    HUB.get()
        .and_then(|h| lock(&h.crash_inboxes).remove(&no))
        .unwrap_or_default()
}

/// M9.10 WM_APP+92: the registry and inbox own all stages, never LPARAM pointers.
pub(super) fn backup_message(no: WindowNo, message: super::config_backup::Update) -> bool {
    let Some(h) = HUB.get() else {
        return false;
    };
    let reg = lock(&h.reg);
    let Some(hwnd) = reg.hwnd_of(no) else {
        return false;
    };
    let mut inboxes = lock(&h.backup_inboxes);
    inboxes.entry(no).or_default().push_back(message);
    if platform::post(HWND(hwnd as _), super::config_backup::WM_BACKUP_DONE).is_err() {
        inboxes.get_mut(&no).and_then(VecDeque::pop_back);
        return false;
    }
    true
}
pub(super) fn take_backup_messages(no: WindowNo) -> VecDeque<super::config_backup::Update> {
    HUB.get()
        .and_then(|h| lock(&h.backup_inboxes).remove(&no))
        .unwrap_or_default()
}
pub(super) fn backup_error(kind: &str) {
    if let Some(h) = HUB.get() {
        let mut log = h.shared.log.clone();
        let _ = log.warn(&format!("config backup: {kind}"));
    }
}

/// The window's thread finished its cleanup. The last one wakes the main thread.
pub(crate) fn unregister(no: WindowNo) {
    if let Some(h) = HUB.get() {
        let (empty, close, successor) = {
            let mut reg = lock(&h.reg);
            let main = is_main(&reg, no);
            let (empty, successor) = reg.remove(no);
            let close = if main {
                reg.tools_to_close_after_main_closed()
            } else {
                Vec::new()
            };
            (empty, close, successor)
        };
        report_session_owner_transfer(no, successor);
        refresh_settings_owner();
        close_tools(close);
        lock(&h.inboxes).remove(&no);
        lock(&h.archives).remove(&no);
        lock(&h.settings_window).messages.remove(&no);
        lock(&h.onboarding_inboxes).remove(&no);
        downloads::show_browser_setup();
        lock(&h.crash_inboxes).remove(&no);
        lock(&h.backup_inboxes).remove(&no);
        super::settings::forget(no);
        super::appearance::forget(no);
        if empty {
            h.empty.notify_all();
        }
    }
}

/// Main thread, after its own window is gone: wait until every window closed.
pub(crate) fn wait_empty() {
    if let Some(h) = HUB.get() {
        let mut reg = lock(&h.reg);
        while !reg.is_empty() {
            reg = h.empty.wait(reg).unwrap_or_else(|e| e.into_inner());
        }
    }
    session::drain_saves();
}

pub(crate) fn retain_action_log(log: Arc<oriel_ops::action_log::ActionLog>) {
    if let Some(h) = HUB.get() {
        let mut logs = lock(&h.action_logs);
        logs.retain(|log| !log.shutdown(Duration::ZERO));
        if !logs.iter().any(|pending| Arc::ptr_eq(pending, &log)) {
            logs.push(log);
        }
    }
}

/// Called after every UI window and its state have gone, before releasing Instance.
/// Only local persistence and the hub message loop are drained; network/Shell workers are abandoned.
pub fn release() -> io::Result<()> {
    #[cfg(not(feature = "release"))]
    let mut step = super::shutdown_trace(None);
    downloads::shutdown();
    super::stall_watch::stop();
    #[cfg(not(feature = "release"))]
    step("watchdog");
    let Some(h) = HUB.get() else { return Ok(()) };
    win_e::begin_exit();
    lock(&h.reg).exiting = true;
    explorer::cancel_pending();
    super::search_window::finish_exit();
    #[cfg(not(feature = "release"))]
    step("search_window");
    lock(&h.probe).take();
    let hwnd = h.hwnd.load(Ordering::Acquire);
    if hwnd > 0 {
        post_close(HWND(hwnd as *mut _));
    }
    if let Some(thread) = lock(&h.thread).take() {
        thread
            .join()
            .map_err(|_| io::Error::other("hub shutdown failed"))?;
    }
    #[cfg(not(feature = "release"))]
    step("hub_join");
    super::index::release();
    #[cfg(not(feature = "release"))]
    step("index_release");
    oriel_fs::remote::Service::release_global();
    #[cfg(not(feature = "release"))]
    step("remote_release");
    let logs = std::mem::take(&mut *lock(&h.action_logs));
    #[cfg(not(feature = "release"))]
    step("collect_logs");
    for log in logs {
        if !log.shutdown(Duration::from_secs(30)) {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "action log flush timed out",
            ));
        }
    }
    #[cfg(not(feature = "release"))]
    step("action_logs");
    let result = h.shared.store.close();
    #[cfg(not(feature = "release"))]
    step("settings_close");
    result
}

/// Starts a secondary window on its own UI thread (`ui-window-N`).
pub(crate) fn spawn_window(spec: startup::WindowSpec) -> io::Result<WindowNo> {
    let shared = shared().ok_or_else(|| io::Error::other("hub not started"))?;
    let h = HUB
        .get()
        .ok_or_else(|| io::Error::other("hub not started"))?;
    let no = {
        let mut reg = lock(&h.reg);
        if reg.exiting {
            return Err(io::Error::other("process is exiting"));
        }
        let no = reg.reserve();
        // Registered before the thread starts (no HWND yet, never a target):
        // closing every other window meanwhile cannot end the process under it.
        reg.register(no, 0, 0, false, Kind::Main);
        no
    };
    std::thread::Builder::new()
        .name(format!("ui-window-{no}"))
        .spawn(move || startup::run_secondary(no, spec, shared))
        .map(|_| no)
        .inspect_err(|_| unregister(no))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn delete_delivery() -> Delivery {
        let request =
            crate::pane::edit_ops::SearchDelete::new(1, r"D:\notes".into(), false, |_, _| {});
        Delivery {
            forward: Forward::SearchDelete(request),
            foreground: None,
            received: Instant::now(),
        }
    }

    #[test]
    fn search_computer_waits_for_startup_then_reaches_the_tray_window_once() {
        let mut reg = Registry::default();
        let main = reg.reserve();
        reg.register(main, 1, 1, true, Kind::Main);
        reg.set_hidden(main, true);
        let delivery = Delivery {
            forward: Forward::SearchComputer("  notes  ".into()),
            foreground: None,
            received: Instant::now(),
        };
        assert!(reg.submit(delivery).is_none());
        assert_eq!(reg.queued(), 1);

        let inboxes = Mutex::default();
        for queued in reg.mark_ready() {
            assert!(post_delivery(&inboxes, &reg, queued, |hwnd| hwnd == 1));
        }
        assert!(reg.mark_ready().is_empty());
        let inboxes = lock(&inboxes);
        assert_eq!(inboxes[&main].len(), 1);
        assert!(matches!(
            &inboxes[&main][0].forward,
            Forward::SearchComputer(text) if text == "  notes  "
        ));
    }

    #[test]
    fn search_computer_can_wait_for_a_secondary_that_has_no_handle_yet() {
        let mut reg = Registry::default();
        reg.register(1, 10, 1, true, Kind::Main);
        reg.mark_ready();
        reg.register(2, 0, 0, false, Kind::Main);
        reg.begin_close(1, false, false);
        reg.close(1);
        assert!(reg.targets().is_empty());

        let inboxes = Mutex::default();
        for forward in [Forward::SearchComputer("notes".into()), Forward::Activate] {
            let delivery = Delivery {
                forward,
                foreground: None,
                received: Instant::now(),
            };
            assert!(post_delivery(&inboxes, &reg, delivery, |_| panic!()));
        }
        assert!(!post_delivery(
            &inboxes,
            &reg,
            delete_delivery(),
            |_| panic!()
        ));
        reg.register(2, 20, 2, false, Kind::Main);
        let queued = lock(&inboxes).remove(&2).unwrap();
        assert_eq!(queued.len(), 2);
        assert!(matches!(&queued[0].forward, Forward::SearchComputer(text) if text == "notes"));
        assert!(matches!(queued[1].forward, Forward::Activate));
    }

    #[test]
    fn nothing_waits_for_a_window_while_the_program_ends() {
        let mut reg = Registry::default();
        reg.register(1, 0, 0, true, Kind::Main);
        reg.exiting = true;
        let delivery = Delivery {
            forward: Forward::SearchComputer("notes".into()),
            foreground: None,
            received: Instant::now(),
        };
        let inboxes = Mutex::default();
        assert!(!post_delivery(&inboxes, &reg, delivery, |_| panic!()));
        assert!(lock(&inboxes).is_empty());
    }

    #[test]
    fn search_delete_without_a_main_window_cannot_be_delivered() {
        let reg = Registry::default();
        let inboxes = Mutex::default();
        assert!(!post_delivery(
            &inboxes,
            &reg,
            delete_delivery(),
            |_| panic!()
        ));
    }

    #[test]
    fn search_delete_rolls_back_a_failed_post_before_trying_the_tray() {
        let mut reg = Registry::default();
        let tray = reg.reserve();
        let recent = reg.reserve();
        reg.register(tray, 1, 1, true, Kind::Main);
        reg.register(recent, 2, 2, false, Kind::Main);
        reg.set_hidden(tray, true);
        reg.activated(recent);
        let inboxes = Mutex::default();
        let mut attempts = Vec::new();
        let sent = post_delivery(&inboxes, &reg, delete_delivery(), |hwnd| {
            attempts.push(hwnd);
            hwnd == 1
        });
        assert!(sent);
        assert_eq!(attempts, [2, 1]);
        let inboxes = lock(&inboxes);
        assert!(inboxes[&recent].is_empty());
        assert_eq!(inboxes[&tray].len(), 1);
        assert!(matches!(
            inboxes[&tray][0].forward,
            Forward::SearchDelete(_)
        ));
    }

    #[test]
    fn search_delete_reports_failure_when_every_post_fails() {
        let mut reg = Registry::default();
        let no = reg.reserve();
        reg.register(no, 1, 1, true, Kind::Main);
        let inboxes = Mutex::default();
        assert!(!post_delivery(&inboxes, &reg, delete_delivery(), |_| false));
        assert!(lock(&inboxes)[&no].is_empty());
    }

    #[test]
    fn bug069_only_real_open_and_scoped_dev_opt_in() {
        assert!(shell_folder(RequestKind::Open, r"D:\files".as_ref()));
        assert!(shell_folder(
            RequestKind::Open,
            r"\\server\share\files".as_ref()
        ));
        assert!(!shell_folder(RequestKind::Select, r"D:\files".as_ref()));
        for path in [
            "archive://D:/a.zip",
            "labels://",
            "::home::",
            "ftp://server",
        ] {
            assert!(!shell_folder(RequestKind::Open, path.as_ref()));
        }
        #[cfg(not(feature = "release"))]
        {
            assert!(dev_select(true, Some("1")));
            assert!(!dev_select(false, Some("1")));
            assert!(!dev_select(true, None));
            assert!(!dev_select(true, Some("true")));
        }
    }

    #[test]
    fn bug069_forward_early_late_and_absent_keep_original_foreground() {
        use mpsc::RecvTimeoutError::{Disconnected, Timeout};
        // Simulated arrival times in ms from listen, with no real sleeps.
        for (contact, selected, opens) in [
            (None, Some(80), false),
            (Some(70), Some(140), false),
            (Some(70), Some(470), false),
            (Some(70), Some(480), true),
            (Some(70), None, true),
            (Some(120), Some(170), true),
            (None, Some(150), true),
            (None, None, true),
        ] {
            let folder = PathBuf::from(r"D:\files");
            let file = folder.join("x.txt");
            let (tx, rx) = mpsc::channel();
            let mut elapsed = 0;
            let mut pending = contact;
            forward_folder(
                folder.clone(),
                Instant::now(),
                42,
                move |limit| {
                    let until = (elapsed + limit.as_millis()).min(5000);
                    if let Some(at) = pending.filter(|&at| at <= until) {
                        elapsed = at;
                        pending = None;
                        return Ok(Selection::Contacted);
                    }
                    elapsed = until;
                    if selected.is_some_and(|at| at <= elapsed) {
                        return Ok(Selection::Selected(vec![file.clone()]));
                    }
                    if elapsed >= 5000 {
                        Err(Disconnected)
                    } else {
                        Err(Timeout)
                    }
                },
                move |d| tx.send(d).unwrap(),
            );
            let mut deliveries = Vec::new();
            while let Ok(d) = rx.recv_timeout(Duration::from_secs(1)) {
                assert_eq!(d.foreground, Some(42));
                deliveries.push(d.forward);
            }
            assert_eq!(
                deliveries.len(),
                usize::from(opens) + usize::from(selected.is_some()),
                "contact={contact:?} selected={selected:?}"
            );
            if opens {
                assert!(matches!(&deliveries[0], Forward::Folder(p) if p == &folder));
            }
            if selected.is_some() {
                assert!(
                    matches!(deliveries.last(), Some(Forward::Reveal {folder: p, names}) if p == &folder && names == &["x.txt"])
                );
            }
        }
    }

    fn w(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }
    fn req(kind: RequestKind, path: &str) -> Request {
        Request {
            kind,
            path: w(path),
        }
    }
    #[test]
    fn bug068_forward_archive_only_for_opening_files() {
        for path in [
            r"D:\dir\a.zip",
            r"D:\dir\中文 空格, & 50%.7Z",
            r"\\srv\share\a.RAR",
        ] {
            let root = format!("archive://{path}");
            assert!(matches!(
                resolve(&req(RequestKind::Open, path), &mut |_| Probe::File),
                Some(Forward::Folder(p)) if p == std::path::Path::new(&root)
            ));
            assert!(matches!(
                resolve(&req(RequestKind::Select, path), &mut |_| Probe::File),
                Some(Forward::Select { parent, name }) if parent.join(&name) == std::path::Path::new(path)
            ));
        }
        let dir = r"D:\dir\photos.zip\";
        assert!(matches!(
            resolve(&req(RequestKind::Open, dir), &mut |_| Probe::Dir),
            Some(Forward::Folder(p)) if p == std::path::Path::new(dir)
        ));
        for path in [
            r"D:\dir\a.tar.gz",
            r"D:\dir\b.cab",
            r"D:\dir\c.txt",
            r"D:\dir\d.tar",
        ] {
            assert!(matches!(
                resolve(&req(RequestKind::Open, path), &mut |_| Probe::File),
                Some(Forward::Select { parent, name }) if parent.join(&name) == std::path::Path::new(path)
            ));
        }
    }

    #[test]
    fn download_site_reaches_main_tray_or_existing_settings_without_a_probe() {
        let request = |host: &str| {
            req(
                RequestKind::Open,
                &format!("{}:{host}", oriel_core::cli::OPEN_DOWNLOADS),
            )
        };
        let mut probe = |_: &str| panic!("unexpected file probe");
        assert!(resolve(&request("portal.test/path"), &mut probe).is_none());
        for (hidden, settings) in [(false, false), (true, false), (false, true)] {
            let mut reg = Registry::default();
            reg.register(1, 10, 1, true, Kind::Main);
            reg.set_hidden(1, hidden);
            if settings {
                reg.register(2, 20, 2, false, Kind::Tool(ToolKind::Settings));
            }
            reg.mark_ready();
            let delivery = Delivery {
                forward: resolve(&request("portal.test"), &mut probe).unwrap(),
                foreground: None,
                received: Instant::now(),
            };
            let inboxes = Mutex::default();
            assert!(post_delivery(&inboxes, &reg, delivery, |hwnd| hwnd == 10));
            assert_eq!(lock(&inboxes)[&1].len(), 1);
            assert!(matches!(
                &lock(&inboxes)[&1][0].forward,
                Forward::DownloadSite(host) if host == "portal.test"
            ));
            let action = registry::open_tool(&reg, ToolKind::Settings);
            assert!(matches!(
                (settings, action),
                (true, OpenTool::Activate(20)) | (false, OpenTool::Spawn)
            ));
        }
    }

    #[test]
    fn forwarded_requests_resolve_like_the_01_table() {
        let mut probe = |p: &str| match p {
            r"D:\a" => Probe::Dir,
            r"D:\a\x.txt" => Probe::File,
            r"D:\a\sub" => Probe::Dir,
            _ => Probe::Missing,
        };
        assert!(matches!(
            resolve(&req(RequestKind::Open, r"D:\a"), &mut probe),
            Some(Forward::Folder(p)) if p == std::path::Path::new(r"D:\a")
        ));
        assert!(matches!(
            resolve(&req(RequestKind::Open, r"D:\a\x.txt"), &mut probe),
            Some(Forward::Select { name, .. }) if name == "x.txt"
        ));
        assert!(matches!(
            resolve(
                &req(RequestKind::Open, "shell:RecycleBinFolder"),
                &mut probe
            ),
            Some(Forward::Special(Location::RecycleBin))
        ));
        assert!(matches!(
            resolve(
                &req(
                    RequestKind::Open,
                    "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}"
                ),
                &mut probe
            ),
            Some(Forward::Activate)
        ));
        // A missing path only brings the window to the front.
        assert!(matches!(
            resolve(&req(RequestKind::Open, r"D:\gone"), &mut probe),
            Some(Forward::Activate)
        ));
        // --select a folder: parent + select, never entered.
        assert!(matches!(
            resolve(&req(RequestKind::Select, r"D:\a\sub"), &mut probe),
            Some(Forward::Select { parent, name }) if parent == std::path::Path::new(r"D:\a") && name == "sub"
        ));
        // --select a not-yet-existing item in an existing folder: waits for it.
        assert!(matches!(
            resolve(&req(RequestKind::Select, r"D:\a\later.txt"), &mut probe),
            Some(Forward::Select { .. })
        ));
        // Unreachable target and parent → dropped.
        assert!(resolve(&req(RequestKind::Select, r"Q:\x\y"), &mut probe).is_none());
        assert!(matches!(
            resolve(&Request::activate(), &mut probe),
            Some(Forward::ActivateAllIfHidden)
        ));
        assert!(matches!(
            resolve(&req(RequestKind::NewWindow, ""), &mut probe),
            Some(Forward::NewWindow)
        ));
    }
}
