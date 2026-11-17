use super::*;
/// Owns the Win32/OLE lifetime so app code requires no unsafe blocks.
pub fn run(
    cli: &Cli,
    diag: SharedDiagnostics,
    settings: Settings,
    paths: AppPaths,
    load: browse::StartupLoad,
) -> io::Result<()> {
    // SAFETY: main UI thread, exactly one matching uninitialize on success.
    let ole = unsafe { OleInitialize(None) };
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
    let result = run_window(cli, diag.clone(), settings, paths, load).map_err(io::Error::other);
    // SAFETY: run_window destroyed HWND and explicitly dropped graphics/state
    // on this same UI thread. No worker owns an STA object or is joined here.
    // A Shell menu / action STA still running (a stuck extension may wait on this
    // main STA) would make OleUninitialize block: skip it, process exit cleans up.
    let shell_threads = oriel_shell::context_menu::active_threads();
    if shell_threads > 0 {
        record(
            &diag,
            "ole_uninitialize_skipped",
            &[("shell_threads", &shell_threads.to_string())],
        );
    }
    if ole.is_ok() && shell_threads == 0 {
        unsafe {
            OleUninitialize();
        }
    }
    record(&diag, "shutdown_done", &[]);
    if let Ok(mut d) = diag.try_borrow_mut() {
        d.log.info("shutdown")?;
        d.finish()?;
    }
    result
}

fn run_window(
    cli: &Cli,
    diag: SharedDiagnostics,
    settings: Settings,
    paths: AppPaths,
    load: browse::StartupLoad,
) -> Result<()> {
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
    let restored = if cli.thumb_bench_ui.is_some() {
        None
    } else {
        placement::restore(settings.placement())
    };
    // SAFETY: module is borrowed for process lifetime; class buffer remains live
    // until registration/window cleanup. Callback has the correct ABI.
    let (hwnd, hinst) = unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(None)?.into();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(wndproc),
            hInstance: hinst,
            hCursor: LoadCursorW(HINSTANCE::default(), IDC_ARROW)?,
            lpszClassName: PCWSTR(class.as_ptr()),
            ..Default::default()
        };
        if RegisterClassExW(&wc) == 0 {
            return Err(Error::from_win32());
        }
        let scale = GetDpiForSystem().max(96) as f32 / 96.0;
        let created = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            PCWSTR(class.as_ptr()),
            &HSTRING::from(title.as_deref().unwrap_or(CURRENT.display_name)),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            restored.map_or(CW_USEDEFAULT, |p| p.0.left),
            restored.map_or(CW_USEDEFAULT, |p| p.0.top),
            restored.map_or((1120.0 * scale) as i32, |p| p.0.right - p.0.left),
            restored.map_or((740.0 * scale) as i32, |p| p.0.bottom - p.0.top),
            HWND::default(),
            HMENU::default(),
            hinst,
            None,
        );
        match created {
            Ok(hwnd) => (hwnd, hinst),
            Err(e) => {
                let _ = UnregisterClassW(PCWSTR(class.as_ptr()), hinst);
                return Err(e);
            }
        }
    };
    record(&diag, "window_created", &[]);
    let result = (|| -> Result<()> {
        if !cli.new_instance {
            // SAFETY: non-owning marker on our HWND distinguishes the mutex owner
            // from --new-instance windows with the same class. Removed on destroy.
            unsafe {
                SetPropW(hwnd, &HSTRING::from(CURRENT.mutex_name), HANDLE(hwnd.0))?;
            }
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
        let first = make_pane(cli.view, &settings, load, window_slot.clone());
        window_slot.store(hwnd.0 as isize, Ordering::Release);
        let geometry = geometry(hwnd);
        let ui = Demo::new((geometry.width, geometry.height), g.dpi() as u32);
        record(&diag, "ui_ready", &[]);
        let initial_path: Vec<u16> = first.load.path.as_os_str().encode_wide().collect();
        let mut app = App {
            hwnd,
            g,
            diag: diag.clone(),
            geometry,
            ui,
            win: WindowState::new(
                crate::pane::Services::new(
                    cli,
                    &settings,
                    &first.load.path,
                    window_slot.clone(),
                    paths.action_log(),
                ),
                first,
            ),
            tabs: Default::default(),
            text: None,
            edit: None,
            filter_edit: None,
            rename_edit: None,
            batch_edits: Vec::new(),
            initial_path: initial_path.iter().copied().chain(Some(0)).collect(),
            pending_path: cli.folder.as_ref().map(|_| initial_path),
            pending_activate: false,
            listary_text: HWND::default(),
            listary_messages: Vec::new(),
            settings,
            paths,
            suppressed_char: input::CharSuppression::default(),
            hover: None,
            pressed: None,
            dirty: true,
            closing: false,
            first_frame: false,
            first_frame_at: None,
            gpu_waiting: false,
            first_gpu_frame: false,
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
            #[cfg(not(feature = "release"))]
            inject_loss: false,
        };
        relayout(&mut app);
        if let Some(location) = cli.start_location {
            app.with_pane(|p, ctx| p.enter_special(ctx, location.into()));
        }
        #[cfg(not(feature = "release"))]
        if let Some(count) = cli.test_hook.as_ref().and_then(|h| h.bin_fake) {
            // Entered by the test-hook timer once the startup path settled.
            app.win.active_mut().bin.factory = Some(crate::pane::recycle_view::fake_factory(count));
        }
        // Clear the coalescing flag before draining: this also receives results
        // sent before HWND publication, when the callback could not post a wake.
        app.with_pane(|p, ctx| p.poll_folder(ctx));
        app.with_pane(|p, ctx| p.sync_navigation_buttons(ctx));
        crate::theme::set_high_contrast(platform::high_contrast_highlight());
        APP.with(|cell| {
            if let Ok(mut state) = cell.try_borrow_mut() {
                *state = Some(app);
            }
        });
        // SAFETY: show without activation first; software EndDraw completes before
        // any GPU worker is spawned or window activation loads input services.
        unsafe {
            let _ = ShowWindow(
                hwnd,
                if restored.is_some_and(|p| p.1) {
                    SW_SHOWMAXIMIZED
                } else {
                    SW_SHOWNOACTIVATE
                },
            );
        }
        record(&diag, "window_shown", &[]);
        with_app(|a| a.paint());
        if !with_app(|a| a.first_frame).unwrap_or(false) {
            return Err(Error::new(E_FAIL, "software first frame failed"));
        }
        if let Err(e) = crash::start_worker() {
            error(&diag, &format!("crash dump worker: {e}"));
        }
        #[cfg(not(feature = "release"))]
        if let Some(kind) = &cli.crash_test {
            // SAFETY: explicit Dev CLI trigger, posted after reporter initialization.
            unsafe {
                let _ = PostMessageW(hwnd, WM_CRASH, WPARAM(usize::from(kind == "av")), LPARAM(0));
            }
        }
        with_app(|a| {
            a.start_gpu_if_ready();
            start_retention(a);
        });
        // SAFETY: no state borrow is held across activation and focus re-entrancy.
        if !cli.exit_after_first_frame
            && cli.exit_after_ms.is_none()
            && !cli.scroll_bench
            && cli.nav_bench.is_empty()
            && cli.thumb_bench_ui.is_none()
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
                post_close(hwnd);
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
        let mut msg = MSG::default();
        loop {
            // SAFETY: valid stack MSG, blocking idle loop on our UI thread.
            let got = unsafe { GetMessageW(&mut msg, HWND::default(), 0, 0) }.0;
            if got == -1 {
                return Err(Error::from_win32());
            }
            if got == 0 {
                break;
            }
            let rename_input = rename::pre_dispatch(&msg);
            // SAFETY: MSG was filled by GetMessageW and remains live through dispatch.
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if rename_input {
                rename::post_dispatch();
            }
            with_app(|a| {
                a.poll_retention();
                if a.dirty {
                    a.paint();
                }
            });
        }
        Ok(())
    })();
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
    if let Some(mut app) = app {
        app.window_slot.store(0, Ordering::Release);
        drop(app.gpu_rx.take());
        drop(app.retention_rx.take());
        app.shutdown_panes();
        app.g.shutdown();
    }
    // SAFETY: all windows of the registered class have been destroyed.
    unsafe {
        let _ = UnregisterClassW(PCWSTR(class.as_ptr()), hinst);
    }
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

fn start_retention(app: &mut App) {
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
    match std::thread::Builder::new()
        .name("log-retention".into())
        .spawn(move || {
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
        Err(e) => error(&app.diag, &format!("retention worker: {e}")),
    }
}
