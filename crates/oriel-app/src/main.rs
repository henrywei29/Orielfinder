//! OrielFolder Dev executable entry point.
#![windows_subsystem = "windows"]

use oriel_core::{
    cli::Cli,
    log::Logger,
    paths::AppPaths,
    perf::{PerfWriter, ProcessClock},
    settings::Settings,
};
use oriel_ui::window::{self, Diagnostics};
use std::{cell::RefCell, io, path::PathBuf, process::ExitCode, rc::Rc, time::Duration};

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
    let parsed = Cli::parse(args.clone());
    let (instance, mutex_warning) =
        window::instance::Instance::acquire(parsed.as_ref().map_or(true, |cli| cli.new_instance));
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
    let cli = match parsed {
        Ok(cli) => cli,
        Err(message) => {
            diagnostics.event("cli_error", &[("message", &message)]);
            diagnostics.error(&message);
            diagnostics.finish()?;
            return Ok(ExitCode::from(2));
        }
    };
    let forwarded = instance
        .forward(cli.folder.as_deref().map(|p| p.as_os_str()))
        .map_err(io::Error::other);
    match forwarded {
        Ok(true) => {
            diagnostics.log.info("forwarded_to_existing")?;
            diagnostics.event("forwarded_to_existing", &[]);
            diagnostics.finish()?;
            return Ok(ExitCode::SUCCESS);
        }
        Err(e) => {
            diagnostics
                .log
                .warn(&format!("forwarding failed; starting normally: {e}"))?;
        }
        Ok(false) => {}
    }
    let (settings, warning) = Settings::from_load_result(Settings::load(&paths.settings()));
    if let Some(warning) = warning {
        diagnostics.log.warn(&warning)?;
    }
    diagnostics.event("settings_loaded", &[]);
    let diagnostics = Rc::new(RefCell::new(diagnostics));
    let result = window::run(&cli, diagnostics.clone(), settings, paths);
    if let Err(e) = &result {
        diagnostics
            .borrow_mut()
            .error(&format!("startup/window: {e}"));
    }
    diagnostics.borrow_mut().finish()?;
    result.map(|()| ExitCode::SUCCESS)
}
