#![windows_subsystem = "windows"]

mod automation;
mod dispatch;
mod process;
mod snapshot;

use automation::{Apartment, Session};
use oriel_core::identity;
use oriel_preview::office::{
    idle_limit, retained,
    wire::{self, Frame, Message},
    Decision, Failure, IDLE,
};
use process::Process;
use std::{
    ffi::OsString,
    fs::{File, OpenOptions},
    io,
    os::windows::{ffi::OsStringExt, io::AsRawHandle},
    path::PathBuf,
    process::ExitCode,
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::HANDLE,
    System::{
        Pipes::{GetNamedPipeServerProcessId, PeekNamedPipe},
        Threading::PROCESS_SYNCHRONIZE,
    },
    UI::WindowsAndMessaging::{DispatchMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE},
};

const POLL: Duration = Duration::from_millis(20);

fn receive(pipe: &mut File) -> io::Result<Option<Frame>> {
    let mut header = [0; wire::HEADER];
    let (mut peeked, mut available) = (0, 0);
    // SAFETY: The pipe and writable outputs remain live through PeekNamedPipe.
    unsafe {
        PeekNamedPipe(
            HANDLE(pipe.as_raw_handle()),
            Some(header.as_mut_ptr().cast()),
            header.len() as u32,
            Some(&mut peeked),
            Some(&mut available),
            None,
        )?;
    }
    if peeked as usize != header.len() || (available as usize) < wire::frame_size(&header)? {
        return Ok(None);
    }
    Frame::read_from(pipe).map(Some)
}

fn pump() {
    let mut message = MSG::default();
    // SAFETY: Only this STA owns the message loop and the initialized MSG.
    unsafe {
        while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

fn release(session: Session<'_>) {
    if retained(session.safe_to_reuse(), true) == Decision::Quit {
        session.quit();
    }
}

fn continuing(pipe: &mut File, parent: &Process) -> bool {
    // The client sends no other commands while a job is active.
    parent.exited(0) == Some(false) && matches!(receive(pipe), Ok(None))
}

fn serve(mut pipe: File, parent: Process, root: PathBuf, apartment: &Apartment) -> io::Result<()> {
    let dev = identity::CURRENT.exe_name == identity::DEV.exe_name;
    let mut idle = IDLE;
    let mut sessions: [Option<(Session<'_>, Instant)>; 3] = [None, None, None];
    let result = (|| loop {
        pump();
        if parent.exited(0) != Some(false) {
            break Ok(());
        }
        // PR-23: only the most recently used warm app keeps the full idle time.
        let newest = sessions.iter().flatten().map(|(_, used)| *used).max();
        for slot in &mut sessions {
            if slot.as_ref().is_some_and(|(_, used)| {
                newest.is_some_and(|newest| used.elapsed() >= idle_limit(*used, newest, idle))
            }) {
                if let Some((session, _)) = slot.take() {
                    release(session);
                }
            }
        }
        let Some(frame) = receive(&mut pipe)? else {
            std::thread::sleep(POLL);
            continue;
        };
        let reply = |pipe: &mut File, message| {
            Frame {
                job: frame.job,
                message,
            }
            .write_to(pipe)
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
                reply(
                    &mut pipe,
                    Message::Status {
                        pid: std::process::id(),
                        owned,
                    },
                )?;
            }
            Message::TestIdle(ms) if dev => idle = Duration::from_millis(u64::from(ms.max(100))),
            Message::TestIdle(_) => {}
            Message::Convert {
                app,
                source,
                output,
                delay_ms,
            } => {
                reply(&mut pipe, Message::Accepted)?;
                let slot = &mut sessions[app as usize - 1];
                let result = (|| {
                    let input = snapshot::Input::open(
                        &root,
                        OsString::from_wide(&source).into(),
                        OsString::from_wide(&output).into(),
                        app,
                    )?;
                    let delay = Duration::from_millis(if dev { u64::from(delay_ms) } else { 0 });
                    let started = Instant::now();
                    loop {
                        if !continuing(&mut pipe, &parent) {
                            return Err(Failure::HostLost);
                        }
                        let remaining = delay.saturating_sub(started.elapsed());
                        if remaining.is_zero() {
                            break;
                        }
                        pump();
                        std::thread::sleep(POLL.min(remaining));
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
                        if !continuing(&mut pipe, &parent) {
                            return Err(io::Error::from(io::ErrorKind::BrokenPipe));
                        }
                        reply(&mut pipe, message)
                    });
                    *used = Instant::now();
                    converted.map(|()| warm)
                })();
                if result == Err(Failure::HostLost) {
                    break Ok(());
                }
                reply(
                    &mut pipe,
                    match result {
                        Ok(warm) => Message::Done { warm },
                        Err(reason) => Message::Failed(reason),
                    },
                )?;
            }
            _ => break Err(invalid()),
        }
    })();
    for (session, _) in sessions.into_iter().flatten() {
        release(session);
    }
    result
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "invalid Office host arguments")
}

fn run() -> io::Result<()> {
    let mut args = std::env::args_os().skip(1);
    let pipe = args.next().ok_or_else(invalid)?;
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
    let parent = Process::open(parent_pid, PROCESS_SYNCHRONIZE)?;
    let pipe = OpenOptions::new().read(true).write(true).open(pipe)?;
    let mut server = 0;
    // SAFETY: The pipe is live, and the PID output points to a writable local.
    unsafe { GetNamedPipeServerProcessId(HANDLE(pipe.as_raw_handle()), &mut server)? };
    if server != parent_pid || parent.exited(0) != Some(false) {
        return Err(invalid());
    }
    let apartment = Apartment::new()?;
    serve(pipe, parent, root, &apartment)
}

fn main() -> ExitCode {
    if run().is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
