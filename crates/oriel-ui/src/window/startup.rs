use super::*;
use crate::workspace::tabs::{TabKind, TabSnapshot};
use oriel_core::session::Session;
use std::ops::ControlFlow;
use std::path::PathBuf;

mod scheduling;

/// Main and Settings windows share the same input and timer turn before Present.
pub(super) fn finish_turn(
    hwnd: HWND,
    frame: bool,
    timer: bool,
    dispatch: impl FnMut(&MSG) -> bool,
    paint: impl FnOnce(),
) -> bool {
    scheduling::finish_turn(
        frame,
        timer,
        |queue| {
            let mut pending = MSG::default();
            let (window, first, last, flags) = match queue {
                scheduling::Queue::Input => (HWND::default(), 0, 0, PM_REMOVE | PM_QS_INPUT),
                scheduling::Queue::Timer => (hwnd, WM_TIMER, WM_TIMER, PM_REMOVE),
            };
            // SAFETY: live stack MSG on this UI thread; no App borrow.
            unsafe {
                PeekMessageW(&mut pending, window, first, last, flags)
                    .as_bool()
                    .then_some(pending)
            }
        },
        dispatch,
        paint,
    )
}

/// Shared by GetMessageW and the messages drained before a frame's paint.
fn dispatch_message(msg: &MSG) -> ControlFlow<(), bool> {
    if msg.message == WM_QUIT {
        return ControlFlow::Break(());
    }
    // Native child edits and dialog shortcuts may consume input before it
    // reaches the main window procedure.
    if matches!(
        msg.message,
        WM_KEYDOWN | WM_SYSKEYDOWN | WM_CHAR | WM_MOUSEWHEEL | WM_MOUSEHWHEEL
    ) || host::mouse_down(msg.message)
    {
        touchpad::discard();
    }
    // Before native child controls, shortcuts and TranslateMessage (no stray ESC char).
    if matches!(msg.message, WM_KEYDOWN | WM_SYSKEYDOWN)
        && msg.wParam.0 == 27
        && sidebar::cancel_reorder()
    {
        #[cfg(not(feature = "release"))]
        with_app(|app| app.finish_test_sidebar_esc(msg.hwnd));
        return ControlFlow::Continue(false);
    }
    if help::dismiss_message(msg) || dialogs::pre_translate(msg) {
        return ControlFlow::Continue(false);
    }
    let rename_input = rename::pre_dispatch(msg);
    // SAFETY: MSG came from this UI thread's queue; no App borrow spans dispatch.
    unsafe {
        let _ = TranslateMessage(msg);
        DispatchMessageW(msg);
    }
    if rename_input {
        rename::post_dispatch();
    }
    ControlFlow::Continue(true)
}

/// How a window is created (M5.3): the primary (cold start, main thread) or a
/// secondary window on its own UI thread (Ctrl+N, `--new-window`).
pub(crate) struct WindowSpec {
    /// The one tab of a secondary window (legacy DTO: path / view / icon size).
    pub tab: TabSnapshot,
    /// Physical bounds (`None` = default placement).
    pub rect: Option<RECT>,
    /// Ctrl+N press / forwarded request receipt (`window_new`); for a tear-off
    /// the moment the cursor left the source (`tab_tearoff`).
    pub started: std::time::Instant,
    /// M5.4 tear-off: the source drives this window's position until release;
    /// it stays cloaked until placed and drawn, and never activates itself.
    pub follow: Option<Arc<tear::Follow>>,
    /// M5.4 tab transfer (tear-off / "move to new window"): the whole snapshot
    /// (every pane of the workspace) instead of the Ctrl+N DTO.
    pub transfer: bool,
    pub extract: Option<password::Handoff>,
}

struct Spec {
    extract: Option<password::Handoff>,
    no: registry::WindowNo,
    primary: bool,
    rect: Option<(RECT, bool)>,
    icon_size: Option<oriel_core::view_mode::ViewMode>,
    started: Option<std::time::Instant>,
    follow: Option<Arc<tear::Follow>>,
    tool: Option<registry::ToolKind>,
    /// Snapshot to complete after the first pane exists.
    transfer: Option<TabSnapshot>,
    session: Option<Session>,
    session_id: Option<String>,
    restore_folder: bool,
}

/// Owns the Win32/OLE lifetime so app code requires no unsafe blocks. The
/// primary window: after it is destroyed the main thread waits until every
/// other window closed, then the process exits (code 0, no worker joins).
pub fn run(
    cli: &Cli,
    diag: SharedDiagnostics,
    settings: Settings,
    shared: hub::Shared,
    load: browse::StartupLoad,
    session: Option<Session>,
    restore_folder: bool,
) -> io::Result<()> {
    #[cfg(not(feature = "release"))]
    diagnostics::record_buffered(&diag, "window_ole_start", &[]);
    // SAFETY: main UI thread, exactly one matching uninitialize on success.
    let ole = unsafe { OleInitialize(None) };
    #[cfg(not(feature = "release"))]
    diagnostics::record_buffered(&diag, "window_ole_ready", &[]);
    if let Err(e) = &ole {
        error(&diag, &format!("OleInitialize: {e}"));
    }
    // SAFETY: query effective manifest-selected DPI awareness; never override it.
    let awareness = unsafe {
        let context = GetThreadDpiAwarenessContext();
        format!(
            "{:?}; per_monitor_v2={}",
            GetAwarenessFromDpiAwarenessContext(context),
            AreDpiAwarenessContextsEqual(context, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)
                .as_bool()
        )
    };
    if let Ok(mut d) = diag.try_borrow_mut() {
        if let Err(e) = d.log.info(&format!("effective DPI awareness: {awareness}")) {
            d.error(&format!("DPI diagnostic: {e}"));
        }
    }
    let no = hub::reserve();
    let restored = if cli.thumb_bench_ui.is_some()
        || settings.get_bool("RememberWindowPosition") == Some(false)
    {
        None
    } else {
        placement::restore(settings.placement())
    };
    let spec = Spec {
        extract: None,
        no,
        primary: true,
        rect: restored,
        icon_size: session
            .as_ref()
            .and_then(|s| s.tabs.get(s.active))
            .map(|record| crate::workspace::transfer::icon_mode(record.icon_size)),
        started: None,
        follow: None,
        transfer: None,
        tool: None,
        session,
        session_id: None,
        restore_folder,
    };
    let result =
        run_window(cli, diag.clone(), settings, &shared, load, spec).map_err(io::Error::other);
    ole_uninitialize(&diag, ole.is_ok());
    hub::unregister(no);
    let others = hub::open_windows();
    if others > 0 {
        record(
            &diag,
            "waiting_for_windows",
            &[("open", &others.to_string())],
        );
    }
    #[cfg(not(feature = "release"))]
    let wait = std::time::Instant::now();
    hub::wait_empty();
    #[cfg(not(feature = "release"))]
    shutdown_step(&diag, "shutdown_wait_windows_and_saves", wait);
    #[cfg(not(feature = "release"))]
    let stage = std::time::Instant::now();
    oriel_shell::pdf::PdfHost::shutdown_global();
    #[cfg(not(feature = "release"))]
    shutdown_step(&diag, "shutdown_pdf", stage);
    #[cfg(not(feature = "release"))]
    let stage = std::time::Instant::now();
    oriel_shell::office::OfficeHost::shutdown_global();
    #[cfg(not(feature = "release"))]
    shutdown_step(&diag, "shutdown_office", stage);
    #[cfg(not(feature = "release"))]
    let stage = std::time::Instant::now();
    if let Some(elapsed) = tray::remove() {
        record(
            &diag,
            "tray_removed",
            &[("us", &elapsed.as_micros().to_string())],
        );
    }
    #[cfg(not(feature = "release"))]
    shutdown_step(&diag, "shutdown_tray", stage);
    record(&diag, "shutdown_done", &[]);
    if let Ok(mut d) = diag.try_borrow_mut() {
        #[cfg(not(feature = "release"))]
        let stage = std::time::Instant::now();
        d.log.info("shutdown")?;
        d.finish()?;
        #[cfg(not(feature = "release"))]
        {
            d.event(
                "shutdown_diagnostics",
                &[(
                    "ms",
                    &format!("{:.3}", stage.elapsed().as_secs_f64() * 1000.),
                )],
            );
            d.finish()?;
        }
    }
    result
}

/// Establishes the taskbar identity before creating any window.
pub fn set_app_user_model_id(diag: &mut Diagnostics) {
    use oriel_core::identity::{effective_app_user_model_id, instance_scope};
    use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;

    let id = HSTRING::from(effective_app_user_model_id(instance_scope().as_deref()));
    let started = std::time::Instant::now();
    // SAFETY: the identity is a live, NUL-terminated string.
    let result = unsafe { SetCurrentProcessExplicitAppUserModelID(&id) };
    diag.event(
        "aumid_set",
        &[("us", &started.elapsed().as_micros().to_string())],
    );
    if let Err(error) = result {
        diag.error(&format!("AppUserModelID: {error}"));
    }
}

/// Ends the current process immediately with exit code 0, bypassing DLL unload
/// and driver/COM rundown. Call only on a clean exit after every durable file,
/// log, tray icon, and single-instance handle has been flushed and closed.
pub fn terminate_current_process() -> ! {
    use windows::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
    oriel_fs::archive::release_unpacked();
    // SAFETY: GetCurrentProcess returns the current process pseudo-handle.
    // The caller has already flushed and closed all persistent state and IPC handles.
    unsafe {
        let _ = TerminateProcess(GetCurrentProcess(), 0);
    }
    std::process::exit(0)
}

#[cfg(not(feature = "release"))]
fn shutdown_step(diag: &SharedDiagnostics, event: &str, started: std::time::Instant) {
    record(
        diag,
        event,
        &[(
            "ms",
            &format!("{:.3}", started.elapsed().as_secs_f64() * 1000.),
        )],
    );
}

fn ole_uninitialize(diag: &SharedDiagnostics, initialized: bool) {
    #[cfg(not(feature = "release"))]
    let stage = std::time::Instant::now();
    // File-copy workers call OleSetClipboard and immediately flush their own
    // IDataObject. This STA has no retained IDataObject for OleIsCurrentClipboard.
    // Check the owner HWND instead, including OLE's hidden clipboard window.
    let exiting = initialized && hub::process_exiting();
    let mut skip = exiting;
    if exiting {
        use windows::Win32::System::{
            DataExchange::GetClipboardOwner, Threading::GetCurrentThreadId,
        };
        // SAFETY: query only the owner thread. Never fetch another STA's data.
        // RevokeDragDrop has already run and we are still in our OLE apartment.
        unsafe {
            if GetClipboardOwner()
                .is_ok_and(|owner| GetWindowThreadProcessId(owner, None) == GetCurrentThreadId())
            {
                if let Err(e) = OleFlushClipboard() {
                    error(diag, &format!("exit clipboard flush: {e}"));
                    skip = false;
                }
                #[cfg(not(feature = "release"))]
                shutdown_step(diag, "shutdown_clipboard_flush", stage);
            }
        }
    }
    #[cfg(not(feature = "release"))]
    if skip {
        diagnostics::record_buffered(
            diag,
            "shutdown_step",
            &[
                ("step", "ole_process_exit"),
                (
                    "ms",
                    &format!("{:.3}", stage.elapsed().as_secs_f64() * 1000.),
                ),
            ],
        );
    }
    // A Shell menu / action STA still running (a stuck extension may wait on this
    // STA) would make OleUninitialize block: skip it, process exit cleans up.
    let shell_threads = oriel_shell::context_menu::active_threads();
    if shell_threads > 0 {
        record(
            diag,
            "ole_uninitialize_skipped",
            &[("shell_threads", &shell_threads.to_string())],
        );
    }
    if initialized && !skip && shell_threads == 0 {
        // SAFETY: balance this UI thread's successful OleInitialize after
        // normal window closure or if the clipboard could not be flushed.
        unsafe {
            OleUninitialize();
        }
    }
    #[cfg(not(feature = "release"))]
    shutdown_step(diag, "shutdown_ole", stage);
}

/// A secondary window's thread (`ui-window-N`): own OLE apartment, `Gfx`,
/// `TextEngine`, services and workers; its thread-locals are its own.
pub(crate) fn run_secondary(no: registry::WindowNo, spec: WindowSpec, shared: hub::Shared) {
    let mut d = Diagnostics::new(shared.log.clone(), shared.perf.clone(), shared.clock);
    d.window = no;
    let diag = Rc::new(RefCell::new(d));
    record(&diag, "window_thread_started", &[]);
    // SAFETY: this thread's apartment, one matching uninitialize below.
    let ole = unsafe { OleInitialize(None) };
    if let Err(e) = &ole {
        error(&diag, &format!("OleInitialize: {e}"));
    }
    let settings = shared.store.snapshot();
    let mut cli = Cli::default();
    let tab = &spec.tab;
    let folder = (tab.kind == TabKind::Folder)
        .then(|| tab.path.as_deref().map(PathBuf::from))
        .flatten();
    match tab.kind {
        TabKind::Bin => {
            cli.start_location = Some(oriel_core::location::SpecialLocation::RecycleBin)
        }
        TabKind::Folder if folder.is_some() => cli.folder = folder.clone(),
        TabKind::Home | TabKind::Disk | TabKind::Folder => {
            cli.start_location = Some(oriel_core::location::SpecialLocation::Home)
        }
    }
    cli.view = tab.view.is_folder_view().then_some(tab.view);
    let icon_size = Some(crate::workspace::transfer::icon_mode(tab.icon_size));
    let result = start_load(folder.clone())
        .map_err(Error::from)
        .and_then(|load| {
            let spec = Spec {
                no,
                primary: false,
                extract: spec.extract,
                rect: spec.rect.map(|r| (r, false)),
                icon_size,
                started: Some(spec.started),
                follow: spec.follow,
                transfer: spec.transfer.then(|| spec.tab.clone()),
                tool: None,
                session: None,
                session_id: spec.tab.session_id.clone(),
                restore_folder: spec.tab.restore_folder,
            };
            run_window(&cli, diag.clone(), settings, &shared, load, spec)
        });
    if let Err(e) = &result {
        error(&diag, &format!("secondary window: {e}"));
    }
    ole_uninitialize(&diag, ole.is_ok());
    record(&diag, "window_thread_done", &[]);
    if let Ok(mut d) = diag.try_borrow_mut() {
        let _ = d.finish();
    }
    hub::unregister(no);
}

pub(super) fn run_tool(no: registry::WindowNo, spec: tool::ToolSpec, shared: hub::Shared) {
    tool::TOOL_THREAD.set(true);
    let mut d = Diagnostics::new(shared.log.clone(), shared.perf.clone(), shared.clock);
    d.window = no;
    let diag = Rc::new(RefCell::new(d));
    // SAFETY: this tool's UI thread owns its OLE apartment until run_window returns.
    let ole = unsafe { OleInitialize(None) };
    if let Err(e) = &ole {
        error(&diag, &format!("OleInitialize: {e}"));
    }
    let settings = shared.store.snapshot();
    let kind = spec.kind;
    let mut kept_hwnd = false;
    let result = if kind == registry::ToolKind::Settings {
        super::settings_window::run(
            no,
            spec,
            shared.clone(),
            diag.clone(),
            ole.is_ok(),
            &mut kept_hwnd,
        )
    } else if kind == registry::ToolKind::Onboarding {
        super::onboarding::run(no, spec, shared.clone(), diag.clone(), &mut kept_hwnd)
    } else {
        start_load(None).map_err(Error::from).and_then(|load| {
            let spec = Spec {
                no,
                primary: false,
                extract: None,
                rect: spec.placement(&settings),
                icon_size: None,
                started: Some(spec.started),
                follow: None,
                transfer: None,
                tool: Some(kind),
                session: None,
                session_id: None,
                restore_folder: false,
            };
            run_window(&Cli::default(), diag.clone(), settings, &shared, load, spec)
        })
    };
    if let Err(e) = result {
        error(&diag, &format!("tool window: {e}"));
    }
    #[cfg(not(feature = "release"))]
    record(
        &diag,
        "shutdown_tool_thread",
        &[("kind", kind.diagnostic_name())],
    );
    ole_uninitialize(&diag, ole.is_ok());
    if let Ok(mut d) = diag.try_borrow_mut() {
        let _ = d.finish();
    }
    hub::unregister(no);
    if kept_hwnd {
        // Whole-process exit intentionally skipped DestroyWindow on this tool
        // HWND; park after unregistering so exiting the OS thread does not
        // cause win32k to destroy the hidden HWND and invoke wndproc after
        // Rust TLS has already been torn down.
        loop {
            std::thread::park();
        }
    }
}

/// The first pane's loader; `None` = no folder listing (Home / bin).
fn start_load(path: Option<PathBuf>) -> io::Result<browse::StartupLoad> {
    let wake = browse::Wake::default();
    let callback_wake = wake.clone();
    let (tx, results) = mpsc::channel();
    let mut loader = oriel_fs::FolderLoader::new(move |result| {
        if tx.send(result).is_ok() {
            callback_wake.post();
        }
    })?;
    let generation = match &path {
        Some(path)
            if path.as_os_str().as_encoded_bytes().starts_with(br"\\")
                || oriel_core::location::VirtualLocation::from_path(path).is_some() =>
        {
            0
        }
        Some(path) => {
            loader
                .request(
                    path.clone(),
                    oriel_fs::LoadOptions {
                        show_hidden: true,
                        ..Default::default()
                    },
                    false,
                )?
                .generation
        }
        None => 0,
    };
    Ok(browse::StartupLoad {
        loader,
        results,
        wake,
        generation,
        path: path.unwrap_or_default(),
        initial_error: None,
        fallback: None,
    })
}

static CLASS: std::sync::OnceLock<std::result::Result<(), String>> = std::sync::OnceLock::new();

/// The main window class, registered once per process (every window thread
/// uses it; it is never unregistered — process exit cleans up).
pub(super) fn register_class() -> Result<()> {
    CLASS
        .get_or_init(|| {
            let class: Vec<_> = CURRENT.window_class.encode_utf16().chain(Some(0)).collect();
            // SAFETY: class name copied by RegisterClassExW; callback has the correct ABI.
            unsafe {
                let hinst: HINSTANCE = GetModuleHandleW(None).map_err(|e| e.to_string())?.into();
                let wc = WNDCLASSEXW {
                    cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                    style: CS_DBLCLKS,
                    lpfnWndProc: Some(wndproc),
                    hInstance: hinst,
                    hCursor: LoadCursorW(HINSTANCE::default(), IDC_ARROW)
                        .map_err(|e| e.to_string())?,
                    lpszClassName: PCWSTR(class.as_ptr()),
                    ..Default::default()
                };
                if RegisterClassExW(&wc) == 0 {
                    return Err(Error::from_win32().to_string());
                }
            }
            Ok(())
        })
        .clone()
        .map_err(|e| Error::new(E_FAIL, e))
}

/// A tear-off window at the latest origin the drag asked for (own window,
/// synchronous; on top of the source without taking activation).
fn place_follower(hwnd: HWND, follow: Option<&tear::Follow>) {
    let Some(follow) = follow else {
        return;
    };
    let p = follow.origin();
    // SAFETY: own live window on its own thread; no APP borrow is held.
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            HWND_TOP,
            p[0],
            p[1],
            0,
            0,
            SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

/// A cloaked window counts as shown, but nobody can see it yet.
pub(super) fn cloak(hwnd: HWND, on: bool) -> bool {
    let value = i32::from(on);
    // SAFETY: attribute reads a stack i32 of the specified size synchronously.
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_CLOAK,
            &value as *const _ as *const _,
            std::mem::size_of::<i32>() as u32,
        )
        .is_ok()
    }
}

fn initial_window_style_and_show(
    startup: bool,
    maximized: bool,
) -> (WINDOW_STYLE, SHOW_WINDOW_CMD) {
    let style = WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN;
    match (startup, maximized) {
        // Create the window hidden and maximized. SW_SHOWNA preserves that state
        // through the cloaked first frame and tray restore. Minimizing it lets
        // Windows remember to restore it maximized from the taskbar.
        (true, true) => (style | WS_MAXIMIZE, SW_SHOWNA),
        (false, true) => (style, SW_SHOWMAXIMIZED),
        (_, false) => (style, SW_SHOWNOACTIVATE),
    }
}

fn run_window(
    cli: &Cli,
    diag: SharedDiagnostics,
    settings: Settings,
    shared: &hub::Shared,
    load: browse::StartupLoad,
    mut spec: Spec,
) -> Result<()> {
    language::initialize(&settings);
    let appearance = appearance::initialize(&settings, &diag);
    #[cfg(not(feature = "release"))]
    diagnostics::record_buffered(&diag, "window_class_start", &[]);
    register_class()?;
    let class: Vec<_> = CURRENT.window_class.encode_utf16().chain(Some(0)).collect();
    let title = cli.start_location.map(|location| {
        let mode = match location {
            oriel_core::location::SpecialLocation::Home => oriel_core::view_mode::ViewMode::Home,
            oriel_core::location::SpecialLocation::RecycleBin => {
                oriel_core::view_mode::ViewMode::RecycleBin
            }
        };
        format!(
            "{} - {}",
            browse::strings().view_name(mode),
            CURRENT.display_name
        )
    });
    let restored = spec.rect;
    // A login start waits in the tray unless the user asked for the window.
    let startup =
        spec.primary && cli.startup && settings.get_bool("StartupShowWindow") != Some(true);
    let (window_style, initial_show) =
        initial_window_style_and_show(startup, restored.is_some_and(|p| p.1));
    let (default_width, default_height) = if spec.tool.is_some() {
        (900.0, 640.0)
    } else {
        (1120.0, 740.0)
    };
    // SAFETY: module is borrowed for process lifetime; class buffer remains live
    // through the call. The class was registered once above.
    let hwnd = unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(None)?.into();
        let scale = GetDpiForSystem().max(96) as f32 / 96.0;
        #[cfg(not(feature = "release"))]
        diagnostics::record_buffered(&diag, "window_create_enter", &[]);
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            PCWSTR(class.as_ptr()),
            &HSTRING::from(title.as_deref().unwrap_or(CURRENT.display_name)),
            window_style,
            restored.map_or(CW_USEDEFAULT, |p| p.0.left),
            restored.map_or(CW_USEDEFAULT, |p| p.0.top),
            restored.map_or((default_width * scale) as i32, |p| p.0.right - p.0.left),
            restored.map_or((default_height * scale) as i32, |p| p.0.bottom - p.0.top),
            HWND::default(),
            HMENU::default(),
            hinst,
            None,
        )?
    };
    #[cfg(not(feature = "release"))]
    diagnostics::record_buffered(&diag, "window_create_return", &[]);
    if spec.tool.is_none() {
        #[cfg(not(feature = "release"))]
        diagnostics::monitor_messages(hwnd, &diag);
        hub::register(spec.no, hwnd, spec.primary, registry::Kind::Main);
        if startup {
            hub::set_hidden(spec.no, true);
        }
    }
    record(
        &diag,
        "window_created",
        &[("hwnd", &(hwnd.0 as isize).to_string())],
    );
    appearance::apply_window_dwm(hwnd, &appearance.palette);
    let mut cloaked = false;
    if !spec.primary || startup {
        // Composed but invisible until its first frame (no flash; 01 §防闪烁).
        cloaked = cloak(hwnd, true);
    }
    if let Some(follow) = &spec.follow {
        // Tear-off: no DWM show / move animation while it follows the cursor.
        tear::disable_transitions(hwnd);
        tear::set_follower(Some(follow.clone()));
        let state = follow.set_hwnd(hwnd);
        if state != tear::DRAGGING {
            // The drag ended before this window existed.
            let _ = platform::post_with(hwnd, tear::WM_DRAG_END, state as usize);
        }
    }
    let result = (|| -> Result<()> {
        if let Some(tool) = spec.tool {
            // SAFETY: own HWND and live string, no APP borrow across SetWindowTextW.
            unsafe { SetWindowTextW(hwnd, &HSTRING::from(tool.title()))? };
        }
        // SAFETY: immediate frame recalculation on the newly created HWND. No
        // application-state borrow is held while Windows re-enters NCCALCSIZE.
        unsafe {
            SetWindowPos(
                hwnd,
                HWND::default(),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            )?;
        }
        if cli.thumb_bench_ui.is_some() {
            placement::size_for_thumb_bench(hwnd)?;
        }
        // This early, the icons are there before the first folder is drawn.
        if let Err(e) = folder_icons::start(&shared.paths) {
            error(&diag, &format!("folder icons: {e}"));
        }
        if cli.mica {
            let backdrop = 2i32;
            // SAFETY: attribute reads a stack i32 of the specified size synchronously.
            if let Err(e) = unsafe {
                DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_SYSTEMBACKDROP_TYPE,
                    &backdrop as *const _ as *const _,
                    std::mem::size_of::<i32>() as u32,
                )
            } {
                error(&diag, &format!("optional Mica unavailable: {e}"));
            }
        }
        // SAFETY: HWND is live and UI-owned through explicit shutdown below.
        let (g, monitor) = unsafe {
            (
                Gfx::new_soft(hwnd, GetDpiForWindow(hwnd).max(96), |phase| {
                    record(&diag, phase, &[])
                })?,
                MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST),
            )
        };
        record(&diag, "software_ready", &[]);
        let window_slot = load.wake.window.clone();
        // The first pane's id is named on its loader wake before the window slot is
        // published, so every folder result posted afterwards carries it.
        let mut first = make_pane(cli.view, &settings, load, window_slot.clone());
        if spec.restore_folder {
            first.session_load = Some(first.load.generation);
        }
        window_slot.store(hwnd.0 as isize, Ordering::Release);
        let mut sidebar = sidebar::SidebarState::new(&settings);
        sidebar.visible = spec.tool.is_none();
        let size = client_size(hwnd);
        let geometry = caption_geometry(size.0, size.1, g.dpi() as u32, 0);
        let mut ui = Demo::new((geometry.width, geometry.height), g.dpi() as u32);
        if spec.tool.is_some() {
            ui.set_tool_window();
        }
        record(&diag, "ui_ready", &[]);
        let initial_path: Vec<u16> = first.load.path.as_os_str().encode_wide().collect();
        let mut services = crate::pane::Services::new(
            cli,
            &settings,
            &first.load.path,
            window_slot.clone(),
            shared.paths.action_log(),
        );
        services.window_new = if spec.tool.is_none() {
            spec.started
        } else {
            None
        };
        let mut app = App {
            hwnd,
            no: spec.no,
            primary: spec.primary,
            tool: spec.tool,
            tool_caption: None,
            store: shared.store.clone(),
            shortcuts: None,
            help: None,
            palette: Default::default(),
            icon_picker: None,
            nav_popup: Default::default(),
            anim: Default::default(),
            g,
            diag: diag.clone(),
            geometry,
            ui,
            win: WindowState::new(services, first),
            tabs: Default::default(),
            sidebar,
            cloud: cloud::State::default(),
            git: git::State::default(),
            remote: remote::State::default(),
            network: network::State::default(),
            command_bar: Default::default(),
            split: Default::default(),
            fullscreen: Default::default(),
            fullscreen_placement: None,
            text: None,
            edit: None,
            edit_owner: None,
            filter_edit: None,
            password: Default::default(),
            search: Default::default(),
            rename_edit: None,
            batch_edits: Vec::new(),
            initial_path: initial_path.iter().copied().chain(Some(0)).collect(),
            // The loader already owns this request. Replaying it as typed input
            // can navigate back to the UNC file after its root has resolved.
            pending_path: cli
                .folder
                .as_ref()
                .filter(|p| {
                    !(matches!(cli.launch, oriel_core::launch::Launch::Archive { .. })
                        || p.as_os_str().as_encoded_bytes().starts_with(br"\\")
                            && oriel_core::location::local_zip_root(p, false).is_some())
                })
                .map(|_| initial_path),
            pending_activate: false,
            folder_text: HWND::default(),
            folder_text_last: None,
            folder_message: 0,
            settings,
            paths: shared.paths.clone(),
            suppressed_char: input::CharSuppression::default(),
            hover: None,
            pressed: None,
            dirty: true,
            closing: false,
            startup_pending: startup,
            tray_placement: None,
            shelf: shelf::ShelfState::default(),
            settings_live: settings::LiveApply::default(),
            language: Arc::new(language::Snapshot::new(0)),
            lang_painted_generation: 0,
            appearance,
            theme_painted_generation: 0,
            assets: Default::default(),
            window_active: true,
            first_frame: false,
            first_frame_at: None,
            gpu_waiting: false,
            first_gpu_frame: false,
            prewarm_quick_look: !cli.exit_after_first_frame
                && cli.exit_after_ms.is_none()
                && !cli.scroll_bench,
            parked_quick_look: None,
            quick_look_requested: None,
            exit_after_first_frame: cli.exit_after_first_frame,
            monitor,
            monitor_posted: false,
            monitor_dirty: false,
            topology_changed: false,
            in_size_move: false,
            window_slot,
            gpu_rx: None,
            gpu_finished: false,
            retention_rx: None,
            recovery_pending: false,
            render_suspended: false,
            discard: false,
            #[cfg(not(feature = "release"))]
            inject_loss: false,
            #[cfg(not(feature = "release"))]
            hold_bench: cli.hold_bench.map(super::hold_bench::Run::new),
            #[cfg(not(feature = "release"))]
            media_scroll: cli
                .bench_play
                .clone()
                .map(super::preview::MediaScroll::Select),
        };
        let disk_root = spec
            .session
            .as_ref()
            .and_then(|s| s.tabs.get(s.active))
            .filter(|t| t.kind == TabKind::Disk)
            .and_then(|t| t.path.as_deref())
            .or_else(|| {
                spec.transfer
                    .as_ref()
                    .filter(|t| t.kind == TabKind::Disk)
                    .and_then(|t| t.path.as_deref())
            })
            .map(PathBuf::from);
        if let Some(session) = spec.session.take() {
            app.win.panes.install_session(session);
        } else {
            app.win.panes.tabs[0].session_id = spec.session_id.take();
        }
        app.relayout_shell(size);
        #[cfg(not(feature = "release"))]
        let dev_disk = spec
            .primary
            .then(|| std::env::var_os("ORIEL_DEV_DISK_USAGE").map(PathBuf::from))
            .flatten();
        #[cfg(feature = "release")]
        let dev_disk: Option<PathBuf> = None;
        let scan = dev_disk.is_some();
        if let Some(root) = dev_disk.or(disk_root) {
            app.with_pane(|p, ctx| p.enter_disk(ctx, root, scan));
        } else if let Some(location) = cli.start_location {
            app.with_pane(|p, ctx| p.enter_special(ctx, location.into()));
        }
        if let Some(size) = spec.icon_size {
            app.win.active_mut().prefs.icon_size = size;
        }
        // Dev perf only: `ORIEL_DEV_SPLIT=left|right` opens the classic split on
        // the start folder in both panes before the first frame (M5.7 benches).
        #[cfg(not(feature = "release"))]
        if spec.tool.is_none() && spec.transfer.is_none() {
            if let Some(count) = std::env::var("ORIEL_DEV_MULTI")
                .ok()
                .and_then(|s| s.parse().ok())
                .filter(|n| (2..=crate::workspace::multi::LIMIT).contains(n))
            {
                app.dev_multi_start(count);
            } else if let Some(side) = std::env::var_os("ORIEL_DEV_SPLIT") {
                app.dev_split_start(side.to_string_lossy().eq_ignore_ascii_case("right"));
            }
        }
        if let Some(handoff) = &spec.extract {
            app.with_pane(|p, ctx| {
                p.show_extract(ctx, handoff.batch());
                p.s.views.set_mode(oriel_core::view_mode::ViewMode::Details);
                p.s.persist_view = false;
                p.layout(ctx);
            });
        }
        if let Some(tab) = &spec.transfer {
            // The first pane is the snapshot's active pane; the others join
            // it in the snapshot's shape.
            app.adopt_snapshot_shape(tab);
        }
        if let Some(name) = &cli.select_name {
            // File / --select at a cold start: select the item once listed,
            // never navigating into it (waits ≤ 2 s for it to appear).
            let folder = app.win.active().load.path.clone();
            app.select_when_listed(app.win.panes.active_id(), folder, name);
        }
        #[cfg(not(feature = "release"))]
        if let Some(count) = cli.test_hook.as_ref().and_then(|h| h.bin_fake) {
            // Entered by the test-hook timer once the startup path settled.
            app.win.active_mut().bin.factory = Some(crate::pane::recycle_view::fake_factory(count));
        }
        // Clear the coalescing flag before draining: this also receives results
        // sent before HWND publication, when the callback could not post a wake.
        if spec.tool.is_none() {
            app.with_pane(|p, ctx| p.poll_folder(ctx));
            app.with_pane(|p, ctx| p.sync_navigation_buttons(ctx));
        }
        #[cfg(not(feature = "release"))]
        if app.win.active().load.generation == 0
            && app.win.active().location != crate::pane::special::Location::Folder
        {
            app.with_pane(|p, ctx| p.apply_test_hook(ctx));
        }

        APP.with(|cell| {
            if let Ok(mut state) = cell.try_borrow_mut() {
                *state = Some(Box::new(app));
            }
        });
        if let Some(kind) = spec.tool {
            // Publish the HWND only after its App can handle messages, and
            // before requesting entries, so changes since that read wake it.
            if !hub::register(spec.no, hwnd, false, registry::Kind::Tool(kind)) {
                return Ok(()); // The last main closed during tool startup.
            }
            match kind {
                registry::ToolKind::QuickLook => unreachable!("Quick Look uses the main UI thread"),
                registry::ToolKind::ActionLog => {
                    with_app(|a| a.with_pane(|p, ctx| p.show_action_log(ctx)));
                }
                registry::ToolKind::Settings => unreachable!("settings has no panes"),
                registry::ToolKind::Onboarding => unreachable!("onboarding has no panes"),
            }
        }
        #[cfg(all(test, not(feature = "release")))]
        if let Some(check) = activation_test::BEFORE_SHOW.take() {
            with_app(check).expect("hidden test window");
            return Ok(());
        }
        // A tear-off goes to the cursor's latest position before it shows.
        place_follower(hwnd, spec.follow.as_deref());
        // SAFETY: show without activation first; software EndDraw completes before
        // any GPU worker is spawned or window activation loads input services.
        if !startup || cloaked {
            unsafe {
                let _ = ShowWindow(hwnd, initial_show);
            }
        }
        record(&diag, "window_shown", &[]);
        with_app(|a| a.paint());
        let discarded = spec
            .follow
            .as_ref()
            .is_some_and(|f| f.state() == tear::DISCARD);
        if cloaked && !discarded {
            if startup {
                // SAFETY: keep the window hidden before lifting the DWM cloak.
                unsafe {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
            }
            place_follower(hwnd, spec.follow.as_deref());
            // Uncloak even when the first frame failed: never stuck invisible.
            cloak(hwnd, false);
            cloaked = false;
            record(&diag, "window_uncloaked", &[]);
            if let (Some(_), Some(started)) = (&spec.follow, spec.started) {
                let ms = started.elapsed().as_secs_f64() * 1000.0;
                record(&diag, "tab_tearoff", &[("ms", &format!("{ms:.3}"))]);
            }
        }
        let Some(first_frame_at) = with_app(|a| a.first_frame_at).flatten() else {
            if spec.tool.is_some() && with_app(|a| a.closing).unwrap_or(false) {
                return Ok(());
            }
            return Err(Error::new(E_FAIL, "software first frame failed"));
        };
        // Only release the originating window's fallback after a successful first frame.
        if let Some(handoff) = spec.extract.take() {
            handoff.accept();
        }
        if let (Some(kind), Some(started)) = (spec.tool, spec.started) {
            let ms = first_frame_at.duration_since(started).as_secs_f64() * 1000.0;
            record(
                &diag,
                "tool_window_opened",
                &[
                    ("kind", kind.diagnostic_name()),
                    ("ms", &format!("{ms:.3}")),
                ],
            );
        } else if !spec.primary {
            // A Home / bin window has no folder listing: its first frame is it.
            with_app(|a| {
                if a.win.active().location != crate::pane::special::Location::Folder {
                    if let Some(started) = a.win.services.window_new.take() {
                        let ms = started.elapsed().as_secs_f64() * 1000.0;
                        record(&a.diag, "window_new", &[("ms", &format!("{ms:.3}"))]);
                    }
                }
            });
        }
        if spec.primary {
            onboarding::schedule_first_run(hwnd, first_frame_at);
        }
        #[cfg(not(feature = "release"))]
        let post_show = std::time::Instant::now();
        uia::auxiliary::first_frame(hwnd);
        #[cfg(not(feature = "release"))]
        let uia_ms = post_show.elapsed().as_secs_f64() * 1000.;
        with_app(|a| a.anim_refresh_switch("first_frame"));
        #[cfg(not(feature = "release"))]
        record(
            &diag,
            "post_first_frame",
            &[
                ("uia_ms", &format!("{uia_ms:.3}")),
                (
                    "animations_ms",
                    &format!("{:.3}", post_show.elapsed().as_secs_f64() * 1000. - uia_ms),
                ),
            ],
        );
        if spec.tool.is_some() {
            let _ = platform::post(hwnd, appearance_assets::WM_APPEARANCE_ASSET_READY);
        }

        if spec.tool.is_none() {
            stall_watch::monitor(spec.no, hwnd, shared);
            downloads::first_frame(hwnd);
        }
        if spec.primary {
            if let Some(host) = &cli.download_site {
                downloads::open_for_site(hwnd, host.clone());
            }
            let requested = hub::request_tray(startup.then_some(hwnd));
            if startup && !requested {
                tray::finish_startup(hwnd, false);
            }
            jump_list::start(cli, shared, first_frame_at);
            if let Err(e) = crash::start_worker() {
                error(&diag, &format!("crash dump worker: {e}"));
            }
            hub::start_updater();
            search_window::trigger::start();
            autostart_hook::follow_moved_program(&shared.store, &shared.log);
        }
        #[cfg(not(feature = "release"))]
        if let Some(kind) = &cli.crash_test {
            // SAFETY: explicit Dev CLI trigger, posted after reporter initialization.
            unsafe {
                let _ = PostMessageW(hwnd, WM_CRASH, WPARAM(usize::from(kind == "av")), LPARAM(0));
            }
        }
        // A close may already be queued while the software first frame is
        // shown. Let it run before loading a graphics driver. A close-to-tray
        // window still gets the deferred GPU start on its next message.
        // SAFETY: own HWND and stack MSG, no application borrow across PeekMessage.
        let closing = unsafe {
            PeekMessageW(&mut MSG::default(), hwnd, WM_CLOSE, WM_CLOSE, PM_NOREMOVE).as_bool()
        };
        let deferred =
            closing && platform::post_with(hwnd, WM_TIMER, browse::TIMER_GPU_CAP).is_ok();
        with_app(|a| {
            if !deferred {
                a.start_gpu_if_ready();
            }
            if spec.primary {
                start_retention(a, shared);
            }
        });
        // Apply the queued title and path before edit_ready, without waiting
        // for the redraw requested by the first frame.
        for message in [navigate::WM_PATH_DISPLAY, WM_CREATE_EDIT] {
            if closing || spec.tool.is_some() || spec.follow.is_some() || hub::process_exiting() {
                break;
            }
            let mut queued = MSG::default();
            // SAFETY: own HWND and stack MSG; no App borrow spans either reentrant call.
            unsafe {
                if PeekMessageW(&mut queued, hwnd, message, message, PM_REMOVE).as_bool() {
                    // WM_QUIT bypasses the filter. PeekMessageW can also deliver a sent close.
                    if queued.message == WM_QUIT || with_app(|a| a.closing).unwrap_or(true) {
                        return Ok(());
                    }
                    DispatchMessageW(&queued);
                }
            }
        }
        #[cfg(not(feature = "release"))]
        let holding_bench = cli.hold_bench.is_some();
        #[cfg(feature = "release")]
        let holding_bench = false;
        // SAFETY: no state borrow is held across activation and focus re-entrancy.
        if !startup
            && !cli.exit_after_first_frame
            && cli.exit_after_ms.is_none()
            && !cli.scroll_bench
            && !holding_bench
            && cli.nav_bench.is_empty()
            && cli.thumb_bench_ui.is_none()
            && spec.follow.is_none()
        {
            // SAFETY: normal interactive launch only; automated startup/exit runs
            // remain unactivated and inject no input.
            unsafe {
                let _ = SetForegroundWindow(hwnd);
                let _ = SetFocus(hwnd);
            }
        }
        if let Some(delay) = cli
            .exit_after_ms
            .or(cli.exit_after_first_frame.then_some(5000))
            .map(|delay| {
                if cli.exit_after_first_frame {
                    delay.min(5000)
                } else {
                    delay
                }
            })
        {
            if delay == 0 {
                let _ = platform::post_with(hwnd, WM_CLOSE, CLOSE_FORCED);
            } else {
                // SAFETY: own UI window and unique timer ID; no callback pointer.
                if unsafe {
                    SetTimer(
                        hwnd,
                        TIMER_EXIT,
                        delay.min(USER_TIMER_MAXIMUM as u64) as u32,
                        None,
                    )
                } == 0
                {
                    return Err(Error::from_win32());
                }
            }
        }
        #[cfg(not(feature = "release"))]
        let scroll_hook =
            cli.scroll_bench && cli.test_hook.as_ref().is_some_and(|h| !h.ops.is_empty());
        let mut msg = MSG::default();
        loop {
            // SAFETY: valid stack MSG, blocking idle loop on our UI thread.
            let got = unsafe { GetMessageW(&mut msg, HWND::default(), 0, 0) }.0;
            if got == -1 {
                return Err(Error::from_win32());
            }
            match dispatch_message(&msg) {
                ControlFlow::Break(()) => break,
                ControlFlow::Continue(false) => continue,
                ControlFlow::Continue(true) => {}
            }
            let frame = msg.message == frame_pump::WM_FRAME_PUMP;
            let timer = false;
            #[cfg(not(feature = "release"))]
            let timer =
                timer || (scroll_hook && msg.hwnd == hwnd && msg.message == browse::WM_BENCH);
            // Posted frames beat hardware input and WM_TIMER in GetMessageW.
            // Present(1) can leave the next frame queued: drain input, give one
            // due timer a turn, then paint once so animation cannot starve them.
            if !finish_turn(
                hwnd,
                frame,
                timer,
                |pending| dispatch_message(pending).is_continue(),
                || {
                    with_app(|a| {
                        a.poll_retention();
                        if a.dirty {
                            a.paint();
                        }
                    });
                },
            ) {
                break;
            }
        }
        Ok(())
    })();
    if cloaked {
        cloak(hwnd, false);
    }
    #[cfg(not(feature = "release"))]
    let mut step = shutdown_trace(Some(diag.clone()));
    hub::closed(spec.no);
    #[cfg(not(feature = "release"))]
    step("loop_cleanup");
    // SAFETY: clean up even on a startup error; destruction precedes resource drop.
    unsafe {
        if IsWindow(hwnd).as_bool() {
            let _ = DestroyWindow(hwnd);
        }
    }
    // Take state out before COM releases can pump window messages.
    let app = APP.with(|cell| {
        cell.try_borrow_mut()
            .ok()
            .and_then(|mut state| state.take())
    });
    if let Some(app) = app {
        let mut app = *app;
        app.cloud.close();
        app.git.close();
        app.remote.close();
        app.network.close();
        app.sidebar.close(&app.window_slot);
        if let Some(rx) = app.gpu_rx.take() {
            // The cleared slot cancels startup at the next checkpoint. Never
            // join a worker that is still inside a driver call.
            let _ = rx.recv_timeout(Duration::from_millis(5));
        }
        drop(app.retention_rx.take());
        app.shutdown_panes();
        #[cfg(not(feature = "release"))]
        step("services");
        #[cfg(feature = "release")]
        let mut step = |_: &str| {};
        app.g.shutdown_window(hub::process_exiting(), &mut step);
    }
    #[cfg(not(feature = "release"))]
    step("app_drop");
    result
}

/// Same constructor for cold start and tabs; name the wake before publishing it.
pub(super) fn make_pane(
    view: Option<oriel_core::view_mode::ViewMode>,
    settings: &Settings,
    load: browse::StartupLoad,
    window: Arc<AtomicIsize>,
) -> crate::pane::PaneState {
    let id = crate::workspace::PaneId::next();
    load.wake.set_pane(id);
    crate::pane::PaneState::new(id, view, settings, load, window)
}

fn start_retention(app: &mut App, shared: &hub::Shared) {
    let paths = app.paths.clone();
    let path = app
        .diag
        .try_borrow()
        .ok()
        .map(|d| d.log.path().to_path_buf());
    let Some(path) = path else {
        return;
    };
    let (tx, rx) = mpsc::channel();
    let window = app.window_slot.clone();
    let no = app.no;
    let shared = shared.clone();
    match std::thread::Builder::new()
        .name("log-retention".into())
        .spawn(move || {
            crash_notice::check(no, shared);
            let result = retain_logs(&path)
                .and_then(|()| oriel_core::crash_files::retain_dumps(&paths.dumps()));
            if tx.send(result).is_ok() {
                let raw = window.load(Ordering::Acquire);
                if raw != 0 {
                    // SAFETY: payload-free posted wake-up; no worker owns the window.
                    unsafe {
                        let _ =
                            PostMessageW(HWND(raw as *mut _), WM_RETENTION, WPARAM(0), LPARAM(0));
                    }
                }
            }
        }) {
        Ok(_) => app.retention_rx = Some(rx),
        Err(e) => {
            record(&app.diag, "crash_check_error", &[("error", &e.to_string())]);
            error(&app.diag, &format!("retention worker: {e}"));
        }
    }
}

impl App {
    /// Deferred through the existing asset wake, after keyboard readiness.
    pub(super) fn post_edit_startup(&mut self) {
        #[cfg(not(feature = "release"))]
        let started = std::time::Instant::now();
        self.start_appearance_assets();
        #[cfg(not(feature = "release"))]
        let assets_ms = started.elapsed().as_secs_f64() * 1000.;
        if self.tool.is_none() {
            preview::pdf::prewarm();
        }
        #[cfg(not(feature = "release"))]
        record(
            &self.diag,
            "post_first_frame_assets",
            &[
                ("assets_ms", &format!("{assets_ms:.3}")),
                (
                    "pdf_ms",
                    &format!("{:.3}", started.elapsed().as_secs_f64() * 1000. - assets_ms),
                ),
            ],
        );
    }

    /// Issue the first remote/virtual listing as soon as software presentation
    /// succeeds. ZIP decoding must use the configured code page from that request.
    pub(super) fn post_frame_navigation(&mut self) {
        #[cfg(not(feature = "release"))]
        let started = std::time::Instant::now();
        static ZIP_INIT: std::sync::Once = std::sync::Once::new();
        ZIP_INIT.call_once(|| {
            oriel_fs::archive::set_code_page(self.settings.zip_legacy_code_page());
            #[cfg(not(feature = "release"))]
            oriel_fs::archive::observe_lists(|m| {
                if let Some(t) = m.index_time {
                    hub::hub_event(
                        "archive_index",
                        &[
                            ("entries", &m.indexed.to_string()),
                            ("ms", &(t.as_secs_f64() * 1000.).to_string()),
                            ("bytes", &m.bytes.to_string()),
                            ("codepage", &m.codepage.to_string()),
                        ],
                    );
                }
                hub::hub_event(
                    "archive_list",
                    &[
                        ("ms", &(m.list_time.as_secs_f64() * 1000.).to_string()),
                        ("entries", &m.entries.to_string()),
                        ("from_cache", &m.from_cache.to_string()),
                    ],
                );
            });
        });

        #[cfg(not(feature = "release"))]
        let zip_ms = started.elapsed().as_secs_f64() * 1000.;
        if self.tool.is_none() {
            let pane = self.win.active();
            if pane.load.generation == 0
                && pane.location == crate::pane::special::Location::Folder
                && (pane
                    .load
                    .path
                    .as_os_str()
                    .as_encoded_bytes()
                    .starts_with(br"\\")
                    || oriel_core::location::VirtualLocation::from_path(&pane.load.path).is_some())
            {
                self.with_pane(|p, ctx| {
                    let path = p.s.load.path.clone();
                    p.s.navigation.request(
                        path.clone(),
                        crate::pane::navigation::NavigationKind::Refresh,
                        None,
                    );
                    p.s.address.pending_path = Some(path.clone());
                    p.load_requested(ctx, path, false)
                });
            }
        }
        #[cfg(not(feature = "release"))]
        diagnostics::record_buffered(
            &self.diag,
            "post_first_frame_navigation",
            &[
                ("zip_ms", &format!("{zip_ms:.3}")),
                (
                    "navigation_ms",
                    &format!("{:.3}", started.elapsed().as_secs_f64() * 1000. - zip_ms),
                ),
            ],
        );
    }
}

#[cfg(all(test, not(feature = "release")))]
pub(super) mod activation_test;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_keeps_maximized_placement_without_an_activating_show() {
        for (startup, maximized, style_maximized, show) in [
            (true, true, true, SW_SHOWNA),
            (true, false, false, SW_SHOWNOACTIVATE),
            (false, true, false, SW_SHOWMAXIMIZED),
            (false, false, false, SW_SHOWNOACTIVATE),
        ] {
            let (style, actual_show) = initial_window_style_and_show(startup, maximized);
            assert_eq!(style.contains(WS_MAXIMIZE), style_maximized);
            assert_eq!(actual_show, show);
        }
    }
}
