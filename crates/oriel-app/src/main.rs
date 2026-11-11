//! OrielFolder Dev executable entry point.
#![windows_subsystem = "windows"]

use oriel_core::{
    cli::Cli,
    log::Logger,
    paths::AppPaths,
    perf::{PerfWriter, ProcessClock},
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
    // Preserve file diagnostics even if parsing fails before/after --out.
    let out = match &parsed {
        Ok(cli) => cli.out.clone(),
        Err(_) => args
            .windows(2)
            .find(|pair| pair[0] == "--out" && !pair[1].to_string_lossy().starts_with('-'))
            .map(|pair| PathBuf::from(&pair[1])),
    };
    let mut log = Logger::open(&AppPaths::new()?, clock)?;
    log.info("main entered")?;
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
    let cli = match parsed {
        Ok(cli) => cli,
        Err(message) => {
            diagnostics.event("cli_error", &[("message", &message)]);
            diagnostics.error(&message);
            diagnostics.finish()?;
            return Ok(ExitCode::from(2));
        }
    };
    let diagnostics = Rc::new(RefCell::new(diagnostics));
    let result = window::run(&cli, diagnostics.clone());
    if let Err(e) = &result {
        diagnostics
            .borrow_mut()
            .error(&format!("startup/window: {e}"));
    }
    diagnostics.borrow_mut().finish()?;
    result.map(|()| ExitCode::SUCCESS)
}
