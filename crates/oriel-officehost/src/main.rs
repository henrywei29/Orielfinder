#![windows_subsystem = "windows"]

mod automation;
mod dispatch;
mod pipe;
mod process;
mod snapshot;

use automation::{Apartment, Session};
use oriel_core::identity;
use oriel_preview::office::{
    idle_limit, retained,
    wire::{Frame, Message},
    Decision, Failure, IDLE,
};
use pipe::{pump, Pipe};
use process::Process;
use std::{
    ffi::OsString,
    io,
    os::windows::ffi::OsStringExt,
    path::PathBuf,
    process::ExitCode,
    time::{Duration, Instant},
};
use windows::Win32::System::Threading::PROCESS_SYNCHRONIZE;

fn release(session: Session<'_>) {
    if retained(session.safe_to_reuse(), true) == Decision::Quit {
        session.quit();
    }
}

fn expire(sessions: &mut [Option<(Session<'_>, Instant)>; 3], idle: Duration) -> Option<Instant> {
    // PR-23: only the most recently used warm app keeps the full idle time.
    let newest = sessions.iter().flatten().map(|(_, used)| *used).max()?;
    let mut next = None;
    for slot in sessions {
        if let Some((_, used)) = slot {
            let deadline = *used + idle_limit(*used, newest, idle);
            if deadline <= Instant::now() {
                if let Some((session, _)) = slot.take() {
                    release(session);
                }
            } else {
                next = Some(next.map_or(deadline, |previous: Instant| previous.min(deadline)));
            }
        }
    }
    next
}

fn serve(pipe: Pipe, root: PathBuf, apartment: &Apartment) -> io::Result<()> {
    let dev = identity::CURRENT.exe_name == identity::DEV.exe_name;
    let mut idle = IDLE;
    let mut sessions: [Option<(Session<'_>, Instant)>; 3] = [None, None, None];
    let result = (|| loop {
        pump();
        expire(&mut sessions, idle);
        let frame = pipe.receive(|| expire(&mut sessions, idle))?;
        let reply = |message| {
            Frame {
                job: frame.job,
                message,
            }
            .write_to(&pipe)
        };
        match frame.message {
            Message::Quit => break Ok(()),
            Message::State => {
                let owned = sessions
                    .iter()
                    .flatten()
                    .filter(|(session, _)| session.still_owned())
                    .map(|(session, _)| (session.app(), session.pid()))
                    .collect();
                reply(Message::Status {
                    pid: std::process::id(),
                    owned,
                })?;
            }
            Message::TestIdle(ms) if dev => idle = Duration::from_millis(u64::from(ms.max(100))),
            Message::TestIdle(_) => {}
            Message::Convert {
                app,
                source,
                output,
                delay_ms,
                verified_digest,
            } => {
                reply(Message::Accepted)?;
                let slot = &mut sessions[app as usize - 1];
                let result = (|| {
                    let input = snapshot::Input::open(
                        &root,
                        OsString::from_wide(&source).into(),
                        OsString::from_wide(&output).into(),
                        app,
                        verified_digest,
                    )?;
                    let delay = Duration::from_millis(if dev { u64::from(delay_ms) } else { 0 });
                    let started = Instant::now();
                    loop {
                        if !pipe.continuing() {
                            return Err(Failure::HostLost);
                        }
                        let remaining = delay.saturating_sub(started.elapsed());
                        if remaining.is_zero() {
                            break;
                        }
                        pump();
                        std::thread::sleep(Duration::from_millis(20).min(remaining));
                    }
                    let warm = slot.as_ref().is_some_and(|(session, _)| {
                        retained(session.safe_to_reuse(), false) == Decision::Reuse
                    });
                    if !warm {
                        *slot = None;
                        *slot = Some((Session::create(app, apartment)?, Instant::now()));
                    }
                    let (session, used) = slot.as_mut().ok_or(Failure::Convert)?;
                    let converted = session.convert(&input, |message| {
                        if !pipe.continuing() {
                            return Err(io::Error::from(io::ErrorKind::BrokenPipe));
                        }
                        reply(message)
                    });
                    *used = Instant::now();
                    converted.map(|()| warm)
                })();
                if result == Err(Failure::HostLost) {
                    break Ok(());
                }
                reply(match result {
                    Ok(warm) => Message::Done { warm },
                    Err(reason) => Message::Failed(reason),
                })?;
            }
            _ => break Err(invalid()),
        }
    })();
    for (session, _) in sessions.into_iter().flatten() {
        release(session);
    }
    match result {
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        result => result,
    }
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "invalid Office host arguments")
}

fn run() -> io::Result<()> {
    let mut args = std::env::args_os().skip(1);
    let pipe: PathBuf = args.next().ok_or_else(invalid)?.into();
    let parent_pid = args
        .next()
        .and_then(|n| n.to_str()?.parse::<u32>().ok())
        .filter(|n| *n != 0)
        .ok_or_else(invalid)?;
    let root: PathBuf = args.next().ok_or_else(invalid)?.into();
    if args.next().is_some()
        || !root.is_absolute()
        || root
            .file_name()
            .is_none_or(|name| name != identity::CURRENT.preview_cache_dir_name)
        || !pipe
            .to_str()
            .is_some_and(|name| name.starts_with(r"\\.\pipe\oriel-officehost-"))
    {
        return Err(invalid());
    }
    let pipe = Pipe::open(
        &pipe,
        Process::open(parent_pid, PROCESS_SYNCHRONIZE)?,
        parent_pid,
    )?;
    let apartment = Apartment::new()?;
    serve(pipe, root, &apartment)
}

fn main() -> ExitCode {
    if run().is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
