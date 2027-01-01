//! OrielFolder Dev executable entry point.
#![windows_subsystem = "windows"]

use oriel_core::{
    cli::Cli,
    ipc::{Request, RequestKind},
    launch::Launch,
    log::Logger,
    paths::AppPaths,
    perf::{PerfWriter, ProcessClock},
    session::{self, Startup, TabKind},
    settings::{Settings, SettingsStore},
};
use oriel_ui::window::{self, Diagnostics};
use std::{
    cell::RefCell, io, path::PathBuf, process::ExitCode, rc::Rc, sync::mpsc, time::Duration,
};

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(error) => {
            window::debug_error(&format!("startup: {error}"));
            ExitCode::FAILURE
        }
    }
}

fn run() -> io::Result<ExitCode> {
    let clock = ProcessClock::new()?;
    let main_entered = clock.elapsed();
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if matches!(args.as_slice(), [op] if op == "--remove-key-helper") {
        return Ok(window::uninstall_key_helper().into());
    }
    if let Some(code) = window::run_crash_dump_helper(&args) {
        return Ok(ExitCode::from(code));
    }
    // 01 §参数: the raw command line (quotes without escapes, `"C:\"` intact).
    let parsed = Cli::parse_command_line(
        &window::instance::command_line(),
        &window::instance::shell_folder,
    );
    #[cfg(not(feature = "release"))]
    if let Ok(cli) = &parsed {
        // The process is still single-threaded. Apply overrides before any
        // identity-scoped handles or data paths are opened.
        if let Some(scope) = &cli.dev_scope {
            std::env::set_var("ORIEL_INSTANCE_SCOPE", scope);
        }
        if let Some(dir) = &cli.dev_localappdata {
            std::env::set_var("LOCALAPPDATA", dir);
        }
    }
    if let Some(pipe) = parsed
        .as_ref()
        .ok()
        .and_then(|cli| cli.file_dialog_picker.as_deref())
    {
        return window::run_file_dialog_picker(pipe).map(ExitCode::from);
    }
    let bypass = parsed.as_ref().map_or(true, |cli| {
        #[cfg(not(feature = "release"))]
        if cli.dev_autostart.is_some() {
            return true;
        }
        cli.new_instance
    });
    let (mut instance, mutex_warning) = window::instance::Instance::acquire(bypass);
    let mutex_checked = clock.elapsed();
    // Preserve file diagnostics even if parsing fails before/after --out.
    let out = match &parsed {
        Ok(cli) => cli.out.clone(),
        Err(_) => args
            .windows(2)
            .find(|pair| pair[0] == "--out" && !pair[1].to_string_lossy().starts_with('-'))
            .map(|pair| PathBuf::from(&pair[1])),
    };
    let paths = AppPaths::new()?;
    let mut log = Logger::open(&paths, clock)?;
    oriel_core::log::install_global(&log);
    if let Err(error) = window::install_crash_hooks(paths.clone()) {
        if let Err(log_error) = log.warn(&format!(
            "crash hooks unavailable; continuing startup: {error}"
        )) {
            window::debug_error(&format!("crash hook warning log: {log_error}"));
        }
    }
    log.info("main entered")?;
    if let Some(warning) = mutex_warning {
        log.warn(&warning)?;
    }
    let perf = match out.as_deref().map(PerfWriter::create).transpose() {
        Ok(perf) => perf,
        Err(e) => {
            log.error(&format!("startup perf output: {e}"))?;
            log.flush()?;
            return Err(e);
        }
    };
    let mut diagnostics = Diagnostics::new(log, perf, clock);
    diagnostics.event_at("process_start", Duration::ZERO, &[]);
    diagnostics.event_at("main_entered", main_entered, &[]);
    diagnostics.event_at("mutex_checked", mutex_checked, &[]);
    let mut cli = match parsed {
        Ok(cli) => cli,
        Err(message) => {
            diagnostics.event("cli_error", &[("message", &message)]);
            diagnostics.error(&message);
            diagnostics.finish_normal()?;
            return Ok(ExitCode::from(2));
        }
    };
    #[cfg(not(feature = "release"))]
    if let Some(action) = cli.dev_autostart {
        use std::io::Write;
        let result = window::run_autostart_action(action, &mut diagnostics);
        match result {
            Ok(result) => {
                let _ = writeln!(io::stdout().lock(), "{result}");
                diagnostics.finish_normal()?;
                return Ok(ExitCode::SUCCESS);
            }
            Err(error) => {
                let _ = writeln!(io::stderr().lock(), "{error}");
                diagnostics.finish_normal()?;
                return Ok(ExitCode::FAILURE);
            }
        }
    }
    if cli.startup && instance.existing() {
        diagnostics.event("startup_forward_skipped", &[]);
        diagnostics.log.info("startup_forward_skipped")?;
        diagnostics.finish_normal()?;
        return Ok(ExitCode::SUCCESS);
    }
    if let Launch::Delegate(arg) = &cli.launch {
        // Other `::{CLSID}` / unresolvable `shell:`: Explorer, no window, no
        // activation of a running instance (01 §参数完整表).
        let result = window::instance::delegate_to_explorer(arg);
        diagnostics.event("delegated_to_explorer", &[("arg", arg)]);
        diagnostics.log.info("delegated_to_explorer")?;
        if let Err(e) = result {
            diagnostics.error(&format!("explorer delegation: {e}"));
        }
        diagnostics.finish_normal()?;
        return Ok(ExitCode::SUCCESS);
    }
    let current = std::env::current_dir()?;
    let absolute = |p: &std::path::Path| -> Vec<u16> {
        use std::os::windows::ffi::OsStrExt;
        oriel_fs::resolve_path(&p.to_string_lossy(), &current)
            .map(|p| p.as_os_str().encode_wide().collect())
            .unwrap_or_else(|_| p.as_os_str().encode_wide().collect())
    };
    let wide = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
    let request = match &cli.launch {
        Launch::Archive { file, .. } => Request {
            kind: RequestKind::Open,
            path: wide(&file.to_string_lossy()),
        },
        Launch::Folder(p) | Launch::File(p) | Launch::Missing(p) => Request {
            kind: RequestKind::Open,
            path: absolute(p),
        },
        Launch::Select(p) => Request {
            kind: RequestKind::Select,
            path: absolute(p),
        },
        Launch::RecycleBin => Request {
            kind: RequestKind::Open,
            path: wide(oriel_core::location::RECYCLE_BIN_ADDRESS),
        },
        Launch::Home => Request {
            kind: RequestKind::Open,
            path: wide(oriel_core::location::HOME_ADDRESS),
        },
        Launch::NewWindow => Request {
            kind: RequestKind::NewWindow,
            path: Vec::new(),
        },
        Launch::ThisPc => Request {
            kind: RequestKind::Open,
            path: wide(oriel_core::launch::THIS_PC_CLSID),
        },
        Launch::None if cli.download_site.is_some() => Request {
            kind: RequestKind::Open,
            path: wide(&format!(
                "{}:{}",
                oriel_core::cli::OPEN_DOWNLOADS,
                cli.download_site.as_deref().unwrap_or_default()
            )),
        },
        Launch::None | Launch::Delegate(_) => Request::activate(),
    };
    let forwarded = instance.forward(&request).map_err(io::Error::other);
    match forwarded {
        Ok(true) => {
            diagnostics.log.info("forwarded_to_existing")?;
            diagnostics.event("forwarded_to_existing", &[]);
            diagnostics.finish_normal()?;
            return Ok(ExitCode::SUCCESS);
        }
        Err(e) => {
            diagnostics
                .log
                .warn(&format!("forwarding failed; starting normally: {e}"))?;
        }
        Ok(false) => {}
    }
    window::set_app_user_model_id(&mut diagnostics);
    let (settings, warning) = Settings::from_load_result(Settings::load_for_app(&paths.settings()));
    if let Some(warning) = warning {
        diagnostics.log.warn(&warning)?;
    }
    diagnostics.event("settings_loaded", &[]);
    // Process hub before the first window (decision 2): registry, forwarding
    // receiver, activation queue, exit. Its window is created on its own thread.
    let store = SettingsStore::new(&settings, paths.settings());
    let shared = window::hub::Shared {
        log: diagnostics.log.clone(),
        perf: diagnostics.perf.clone(),
        clock,
        paths: paths.clone(),
        store,
    };
    let hub_started = std::time::Instant::now();
    if let Err(e) = window::hub::start(shared.clone(), instance.owner()) {
        diagnostics
            .log
            .warn(&format!("process hub unavailable: {e}"))?;
    } else if matches!(cli.launch, Launch::Folder(_)) {
        window::hub::listen_for_selection(&request);
    }
    let hub_us = hub_started.elapsed().as_micros().to_string();
    diagnostics.event("hub_started", &[("us", &hub_us)]);
    #[cfg(not(feature = "release"))]
    let dev_layout = std::env::var_os("ORIEL_DEV_SPLIT").is_some()
        || std::env::var_os("ORIEL_DEV_MULTI").is_some();
    #[cfg(feature = "release")]
    let dev_layout = false;
    let restore_started = std::time::Instant::now();
    let decision = session::startup(&settings, &cli, dev_layout);

    // Startup folder: CLI path, else the last folder from settings (falling back to
    // the profile if it no longer loads), else USERPROFILE. Lexical only: no I/O.
    let profile = std::env::var_os("USERPROFILE").map(PathBuf::from);
    let resolve = |p: &std::path::Path| {
        oriel_fs::resolve_path(&p.to_string_lossy(), &current).map_err(|e| e.to_string())
    };
    if !cli.nav_bench.is_empty() {
        cli.nav_bench = cli
            .nav_bench
            .iter()
            .map(|p| resolve(p).map_err(io::Error::other))
            .collect::<io::Result<Vec<_>>>()?;
        let mut seen = std::collections::HashSet::new();
        cli.nav_bench
            .retain(|p| seen.insert(p.to_string_lossy().to_lowercase()));
        if cli.nav_bench.len() == 1 && oriel_fs::parent(&cli.nav_bench[0]).is_none() {
            return Err(io::Error::other("a single root has no alternate parent for warm navigation; provide a second folder"));
        }
    }
    let last = settings
        .string_value("lastFolder")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .and_then(|p| resolve(&p).ok());
    let mut session = None;
    let mut restore_folder = false;
    let mut special_start = cli.start_location.is_some();
    let mut fallback = None;
    let resolution = match decision {
        Startup::Restore(saved) => {
            let tab = &saved.tabs[saved.active];
            cli.view = tab.view.is_folder_view().then_some(tab.view);
            cli.start_location = match tab.kind {
                TabKind::Folder => None,
                TabKind::Home | TabKind::Disk => Some(oriel_core::location::SpecialLocation::Home),
                TabKind::Bin => Some(oriel_core::location::SpecialLocation::RecycleBin),
            };
            restore_folder = tab.kind == TabKind::Folder;
            special_start = !restore_folder;
            let result = tab.path.as_deref().filter(|_| restore_folder).map_or_else(
                || Ok(PathBuf::new()),
                |path| resolve(std::path::Path::new(path)),
            );
            diagnostics.event(
                "session_restored",
                &[
                    ("behaviour", "1"),
                    ("source", "session"),
                    ("tabs", &saved.tabs.len().to_string()),
                    ("active", &saved.active.to_string()),
                    ("us", &restore_started.elapsed().as_micros().to_string()),
                ],
            );
            session = Some(saved);
            Some(result)
        }
        Startup::Home { behaviour } => {
            cli.start_location = Some(oriel_core::location::SpecialLocation::Home);
            special_start = true;
            diagnostics.event(
                "session_restored",
                &[
                    ("behaviour", &behaviour.to_string()),
                    ("source", "home"),
                    ("tabs", "1"),
                    ("active", "0"),
                    ("us", &restore_started.elapsed().as_micros().to_string()),
                ],
            );
            Some(Ok(PathBuf::new()))
        }
        Startup::Path { path, view } => {
            cli.view = Some(view);
            restore_folder = true;
            let result = resolve(&path);
            diagnostics.event(
                "session_restored",
                &[
                    ("behaviour", "2"),
                    ("source", "path"),
                    ("tabs", "1"),
                    ("active", "0"),
                    ("us", &restore_started.elapsed().as_micros().to_string()),
                ],
            );
            Some(result)
        }
        Startup::Fallback(reason) => {
            diagnostics.event("session_restore_empty", &[("reason", reason.key())]);
            cli.start_location = Some(oriel_core::location::SpecialLocation::Home);
            special_start = true;
            diagnostics.event(
                "session_restored",
                &[
                    ("behaviour", "1"),
                    ("source", "home"),
                    ("tabs", "1"),
                    ("active", "0"),
                    ("us", &restore_started.elapsed().as_micros().to_string()),
                ],
            );
            Some(Ok(PathBuf::new()))
        }
        Startup::Explicit => None,
    };
    let resolved = if let Some(resolution) = resolution {
        resolution
    } else if let Some(target) = cli.thumb_bench_ui.clone() {
        let target = resolve(&target).map_err(io::Error::other)?;
        let parent = oriel_fs::parent(&target)
            .ok_or_else(|| io::Error::other("thumbnail benchmark folder needs a parent"))?;
        cli.thumb_bench_ui = Some(target);
        Ok(parent)
    } else if let Some(first) = cli.nav_bench.first() {
        let mut start = oriel_fs::parent(first).unwrap_or_else(|| first.clone());
        if oriel_fs::parent(first).is_some() {
            while cli.nav_bench.iter().any(|p| {
                p.to_string_lossy().to_lowercase() == start.to_string_lossy().to_lowercase()
            }) {
                if let Some(parent) = oriel_fs::parent(&start) {
                    start = parent;
                } else {
                    start = current.clone();
                    break;
                }
            }
            if cli.nav_bench.iter().any(|p| {
                p.to_string_lossy().to_lowercase() == start.to_string_lossy().to_lowercase()
            }) {
                return Err(io::Error::other("no distinct benchmark startup folder; omit the current directory or an ancestor from the folder list"));
            }
        }
        Ok(start)
    } else {
        match (&cli.folder, last) {
            (Some(folder), _) if matches!(cli.launch, Launch::Archive { .. }) => Ok(folder.clone()),
            (Some(folder), _) => resolve(folder),
            (None, Some(last)) => {
                fallback = profile.as_deref().and_then(|p| resolve(p).ok());
                Ok(last)
            }
            (None, None) => profile
                .as_deref()
                .ok_or_else(|| "USERPROFILE is unavailable".to_string())
                .and_then(resolve),
        }
    };
    let mut initial_error = resolved.as_ref().err().cloned();
    let path = resolved.unwrap_or_default();
    let wake = window::browse::Wake::default();
    let callback_wake = wake.clone();
    let (tx, results) = mpsc::channel();
    let mut loader = oriel_fs::FolderLoader::new(move |result| {
        if tx.send(result).is_ok() {
            callback_wake.post();
        }
    })?;
    let generation = if initial_error.is_none()
        && !special_start
        && !path.as_os_str().as_encoded_bytes().starts_with(br"\\")
        && !matches!(cli.launch, Launch::Archive { .. })
    {
        // Retain hidden entries for in-memory filtering in Round 3; no UI I/O.
        match loader.request(
            path.clone(),
            oriel_fs::LoadOptions {
                show_hidden: true,
                ..Default::default()
            },
            false,
        ) {
            Ok(ticket) => ticket.generation,
            Err(error) if restore_folder => {
                initial_error = Some(error.to_string());
                0
            }
            Err(error) => return Err(error),
        }
    } else {
        0
    };
    let load = window::browse::StartupLoad {
        loader,
        results,
        wake,
        generation,
        path,
        initial_error,
        fallback,
    };
    if !special_start {
        diagnostics.event("folder_load_requested", &[]);
    }
    #[cfg(not(feature = "release"))]
    let warmup = {
        let mut perf = diagnostics.perf.clone();
        oriel_render::spawn_text_warmup_traced(move |phase| {
            if let Some(perf) = &mut perf {
                let _ = perf.event_at(phase, clock.elapsed(), &[]);
            }
        })
    };
    #[cfg(feature = "release")]
    let warmup = oriel_render::spawn_text_warmup();
    if let Err(error) = warmup {
        diagnostics
            .log
            .warn(&format!("text warm-up unavailable: {error}"))?;
    }
    let diagnostics = Rc::new(RefCell::new(diagnostics));
    let result = window::run(
        &cli,
        diagnostics.clone(),
        settings,
        shared,
        load,
        session,
        restore_folder,
    );
    #[cfg(not(feature = "release"))]
    let mut mark = {
        let mut start = std::time::Instant::now();
        let diagnostics = &diagnostics;
        move |name| {
            diagnostics.borrow_mut().event(
                name,
                &[(
                    "ms",
                    &format!("{:.3}", start.elapsed().as_secs_f64() * 1000.),
                )],
            );
            start = std::time::Instant::now();
        }
    };
    let released = window::hub::release();
    #[cfg(not(feature = "release"))]
    mark("shutdown_hub_release");
    if let Err(e) = &result {
        diagnostics.borrow().log.mark_unclean();
        diagnostics
            .borrow_mut()
            .error(&format!("startup/window: {e}"));
    }
    diagnostics.borrow_mut().finish()?;
    released?;
    #[cfg(not(feature = "release"))]
    mark("shutdown_final_finish");
    diagnostics.borrow_mut().log.close()?;
    #[cfg(not(feature = "release"))]
    mark("shutdown_log_close");
    drop(instance);
    let mut diagnostics = diagnostics.borrow_mut();
    let gpu_wait = oriel_render::wait_exit_releases(Duration::from_millis(300));
    #[cfg(not(feature = "release"))]
    diagnostics.event(
        "shutdown_wait_gpu_release",
        &[
            (
                "ms",
                &format!("{:.3}", gpu_wait.waited.as_secs_f64() * 1000.),
            ),
            (
                "timed_out",
                if gpu_wait.timed_out { "true" } else { "false" },
            ),
            ("remaining", &gpu_wait.remaining.to_string()),
        ],
    );
    #[cfg(feature = "release")]
    let _ = gpu_wait;
    let released_at = diagnostics.clock.elapsed();
    if let Some(perf) = &mut diagnostics.perf {
        #[cfg(not(feature = "release"))]
        let event = Some(("exit_released", released_at));
        #[cfg(feature = "release")]
        let event = {
            let _ = released_at;
            None
        };
        perf.close(event)?;
    }
    result?;
    drop(diagnostics);
    use io::Write as _;
    let _ = io::stdout().flush();
    let _ = io::stderr().flush();
    window::terminate_current_process()
}
