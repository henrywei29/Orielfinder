//! M9.9: one waitable worker per process, 20 wake-ups/s. WM_APP+91/wParam=1
//! pings use a sequence in lParam, never an owned/raw pointer. UI ack = atomics.
use super::*;
use oriel_core::stall_watch::{Ping, INTERVAL};
use std::{
    sync::{
        atomic::{AtomicBool, AtomicU64},
        Mutex,
    },
    time::Instant,
};
use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForSingleObject};

struct Monitor {
    no: registry::WindowNo,
    hwnd: AtomicIsize,
    epoch: Instant,
    requested: AtomicU64,
    ack_seq: AtomicU64,
    ack_us: AtomicU64,
}
struct Entry {
    monitor: Arc<Monitor>,
    ping: Ping,
    seq: u64,
}
#[derive(Default)]
struct State {
    windows: Mutex<Vec<Entry>>,
    running: AtomicBool,
    ticks: AtomicU64,
    stalls: AtomicU64,
    last_us: AtomicU64,
}
struct Runtime {
    state: Arc<State>,
    stop: usize,
    thread: std::thread::JoinHandle<()>,
}
static RUNTIME: Mutex<Option<Runtime>> = Mutex::new(None);
thread_local! { static MONITOR: RefCell<Option<Arc<Monitor>>> = const { RefCell::new(None) }; }

pub(super) fn monitor(no: registry::WindowNo, hwnd: HWND, shared: &hub::Shared) {
    let mut runtime = RUNTIME.lock().unwrap_or_else(|e| e.into_inner());
    if runtime.is_none() {
        // SAFETY: private manual-reset stop event; the worker is joined before close.
        let stop = match unsafe { CreateEventW(None, true, false, None) } {
            Ok(stop) => stop.0 as usize,
            Err(e) => {
                hub::hub_event("stall_watch_error", &[("error", &e.to_string())]);
                return;
            }
        };
        let state = Arc::new(State::default());
        state.running.store(true, Ordering::Release);
        let worker = state.clone();
        let shared = shared.clone();
        let thread = std::thread::Builder::new()
            .name("oriel-ui-watchdog".into())
            .spawn(move || run(worker, stop, shared));
        match thread {
            Ok(thread) => {
                *runtime = Some(Runtime {
                    state,
                    stop,
                    thread,
                })
            }
            Err(e) => {
                // SAFETY: failed spawn did not publish or use the event.
                unsafe {
                    let _ = CloseHandle(HANDLE(stop as _));
                }
                hub::hub_event("stall_watch_error", &[("error", &e.to_string())]);
                return;
            }
        }
    }
    let runtime = runtime.as_ref().unwrap();
    let monitor = Arc::new(Monitor {
        no,
        hwnd: AtomicIsize::new(hwnd.0 as isize),
        epoch: Instant::now(),
        requested: AtomicU64::new(0),
        ack_seq: AtomicU64::new(0),
        ack_us: AtomicU64::new(0),
    });
    runtime
        .state
        .windows
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(Entry {
            monitor: monitor.clone(),
            ping: Ping::default(),
            seq: 0,
        });
    MONITOR.set(Some(monitor));
}

pub(super) fn ack(sequence: u64) {
    MONITOR.with_borrow(|monitor| {
        if let Some(monitor) = monitor {
            if sequence == monitor.requested.load(Ordering::Acquire)
                && sequence != monitor.ack_seq.load(Ordering::Relaxed)
            {
                monitor.ack_us.store(
                    monitor.epoch.elapsed().as_micros() as u64,
                    Ordering::Relaxed,
                );
                monitor.ack_seq.store(sequence, Ordering::Release);
            }
        }
    });
}

fn run(state: Arc<State>, stop: usize, shared: hub::Shared) {
    let mut diag = Diagnostics::new(shared.log, shared.perf, shared.clock);
    state.running.store(true, Ordering::Release);
    let mut previous = Instant::now();
    loop {
        // SAFETY: the event outlives this joined thread. There is no UI timer.
        if unsafe { WaitForSingleObject(HANDLE(stop as _), INTERVAL.as_millis() as u32) }
            != WAIT_TIMEOUT
        {
            break;
        }
        let now = Instant::now();
        let waited = now.duration_since(previous);
        previous = now;
        state.ticks.fetch_add(1, Ordering::Relaxed);
        let mut stalls = Vec::new(); // allocates only on the exceptional stall path
        let mut windows = state.windows.lock().unwrap_or_else(|e| e.into_inner());
        windows.retain(|entry| entry.monitor.hwnd.load(Ordering::Acquire) != 0);
        for entry in windows.iter_mut() {
            let monitor = &entry.monitor;
            let ack = (monitor.ack_seq.load(Ordering::Acquire) == entry.seq)
                .then(|| Duration::from_micros(monitor.ack_us.load(Ordering::Relaxed)));
            if let Some(delay) = entry.ping.poll(ack, waited) {
                state.stalls.fetch_add(1, Ordering::Relaxed);
                state
                    .last_us
                    .store(delay.as_micros() as u64, Ordering::Relaxed);
                stalls.push((delay, monitor.no));
            }
            if !entry.ping.pending() {
                entry.seq += 1;
                entry.ping.post(monitor.epoch.elapsed());
                monitor.requested.store(entry.seq, Ordering::Release);
            }
            let hwnd = monitor.hwnd.load(Ordering::Acquire);
            // SAFETY: scalar sequence only; forget() clears the HWND before its
            // owner is destroyed. PostMessage neither blocks nor borrows UI state.
            if hwnd != 0
                && unsafe {
                    PostMessageW(
                        HWND(hwnd as _),
                        super::crash_notice::WM_CRASH_NOTICE,
                        WPARAM(1),
                        LPARAM(entry.seq as isize),
                    )
                }
                .is_err()
            {
                monitor.hwnd.store(0, Ordering::Release);
            }
        }
        drop(windows);
        // Never hold the monitor-list lock while flushing an exceptional event.
        for (delay, no) in stalls {
            let ms = format!("{:.3}", delay.as_secs_f64() * 1000.);
            let window = no.to_string();
            let _ = diag
                .log
                .warn(&format!("ui_stall {{ ms: {ms}, window: {window} }}"));
            diag.event("ui_stall", &[("ms", &ms), ("window", &window)]);
        }
    }
    state.running.store(false, Ordering::Release);
}

pub(super) fn forget(no: registry::WindowNo) {
    let runtime = RUNTIME.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(runtime) = &*runtime {
        for entry in runtime
            .state
            .windows
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
        {
            if entry.monitor.no == no {
                entry.monitor.hwnd.store(0, Ordering::Release);
            }
        }
    }
}

/// Main exit thread, after all main HWNDs close, before the process log is sealed.
pub(super) fn stop() {
    let runtime = RUNTIME.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(runtime) = runtime {
        // SAFETY: wake and join the sole event user before closing its handle.
        unsafe {
            let _ = SetEvent(HANDLE(runtime.stop as _));
        }
        let _ = runtime.thread.join();
        // SAFETY: the joined worker was the last possible event waiter.
        unsafe {
            let _ = CloseHandle(HANDLE(runtime.stop as _));
        }
    }
}

#[cfg(not(feature = "release"))]
pub(super) fn test_hook(a: &mut App, op: &str) -> bool {
    if op == "stall:state" {
        let runtime = RUNTIME.lock().unwrap_or_else(|e| e.into_inner());
        let (running, ticks, monitored, stalls, last) =
            runtime.as_ref().map_or((false, 0, 0, 0, 0), |r| {
                (
                    r.state.running.load(Ordering::Acquire),
                    r.state.ticks.load(Ordering::Relaxed),
                    r.state
                        .windows
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .iter()
                        .filter(|e| e.monitor.hwnd.load(Ordering::Acquire) != 0)
                        .count(),
                    r.state.stalls.load(Ordering::Relaxed),
                    r.state.last_us.load(Ordering::Relaxed),
                )
            });
        record(
            &a.diag,
            "stall_state",
            &[
                ("running", &running.to_string()),
                ("ticks", &ticks.to_string()),
                ("monitored", &monitored.to_string()),
                ("stalls", &stalls.to_string()),
                ("last_ms", &format!("{:.3}", last as f64 / 1000.)),
            ],
        );
        return true;
    }
    if let Some(ms) = op
        .strip_prefix("stall:block:")
        .and_then(|s| s.parse::<u64>().ok())
    {
        let ms = ms.min(10_000);
        std::thread::sleep(Duration::from_millis(ms));
        record(&a.diag, "stall_block", &[("ms", &ms.to_string())]);
        return true;
    }
    false
}
