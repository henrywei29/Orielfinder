//! Lazy worker shared by the two special-location services.
use crate::lock;
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    mpsc, Arc, Mutex,
};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub(crate) struct Mailbox<E> {
    pub generation: AtomicU64,
    pub stopped: AtomicBool,
    events: Mutex<Vec<E>>,
    wake: Box<dyn Fn() + Send + Sync>,
}
impl<E> Mailbox<E> {
    pub fn current(&self, generation: u64) -> bool {
        !self.stopped.load(Ordering::Acquire)
            && self.generation.load(Ordering::Acquire) == generation
    }
    pub fn push(&self, events: Vec<E>) {
        let mut pending = lock(&self.events);
        if self.stopped.load(Ordering::Acquire) || events.is_empty() {
            return;
        }
        pending.extend(events);
        drop(pending);
        // Callers promise a quick, non-panicking wake; isolate accidental unwinds
        // in test/debug profiles too. No callback runs while a lock is held.
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (self.wake)()));
    }
    pub fn next<R>(&self, rx: &mpsc::Receiver<R>) -> Option<R> {
        loop {
            if self.stopped.load(Ordering::Acquire) {
                return None;
            }
            pump();
            // A request wakes the worker at once; the timeout only paces the message pump
            // (Shell UI such as a properties sheet) while idle.
            match rx.recv_timeout(Duration::from_millis(50)) {
                Ok(request) => return (!self.stopped.load(Ordering::Acquire)).then_some(request),
                Err(mpsc::RecvTimeoutError::Disconnected) => return None,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
    }
}

type Runner<R, E> = Box<dyn FnOnce(mpsc::Receiver<R>, Arc<Mailbox<E>>) + Send>;
struct Control<R, E> {
    tx: Option<mpsc::Sender<R>>,
    pending: Option<(mpsc::Receiver<R>, Runner<R, E>)>,
    handle: Option<JoinHandle<()>>,
    exited: Option<mpsc::Receiver<()>>,
    started: bool,
    detached: bool,
}
pub(crate) struct LazyWorker<R, E> {
    name: &'static str,
    pub shared: Arc<Mailbox<E>>,
    control: Mutex<Control<R, E>>,
}
impl<R: Send + 'static, E: Send + 'static> LazyWorker<R, E> {
    pub fn new(
        name: &'static str,
        wake: impl Fn() + Send + Sync + 'static,
        run: Runner<R, E>,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            name,
            shared: Arc::new(Mailbox {
                generation: AtomicU64::new(0),
                stopped: AtomicBool::new(false),
                events: Mutex::new(Vec::new()),
                wake: Box::new(wake),
            }),
            control: Mutex::new(Control {
                tx: Some(tx),
                pending: Some((rx, run)),
                handle: None,
                exited: None,
                started: false,
                detached: false,
            }),
        }
    }
    /// Serialized generation assignment and queue insertion preserve request order.
    pub fn submit(&self, invalidate: bool, request: impl FnOnce(u64) -> R) -> Result<u64, R> {
        let mut control = lock(&self.control);
        if self.shared.stopped.load(Ordering::Acquire) {
            return Err(request(self.shared.generation.load(Ordering::Acquire)));
        }
        let generation = if invalidate {
            self.shared
                .generation
                .fetch_add(1, Ordering::AcqRel)
                .wrapping_add(1)
        } else {
            self.shared.generation.load(Ordering::Acquire)
        };
        let request = request(generation);
        if let Some((rx, run)) = control.pending.take() {
            let shared = self.shared.clone();
            let (tx, exited) = mpsc::channel();
            match std::thread::Builder::new()
                .name(self.name.into())
                .spawn(move || {
                    run(rx, shared);
                    // All backend objects and apartment guards have been dropped.
                    let _ = tx.send(());
                }) {
                Ok(handle) => {
                    control.started = true;
                    control.handle = Some(handle);
                    control.exited = Some(exited);
                }
                Err(_) => {
                    control.tx = None;
                    return Err(request);
                }
            }
        }
        match &control.tx {
            Some(tx) => tx.send(request).map_err(|e| e.0)?,
            None => return Err(request),
        }
        Ok(generation)
    }
    pub fn take(&self, keep: impl Fn(&E, u64) -> bool) -> Vec<E> {
        let mut events = lock(&self.shared.events);
        let generation = self.shared.generation.load(Ordering::Acquire);
        std::mem::take(&mut *events)
            .into_iter()
            .filter(|e| keep(e, generation))
            .collect()
    }
    #[cfg(test)]
    pub fn is_started(&self) -> bool {
        lock(&self.control).started
    }
    pub fn shutdown(&self, timeout: Duration) -> bool {
        let start = Instant::now();
        self.shared.stopped.store(true, Ordering::Release);
        self.shared.generation.fetch_add(1, Ordering::AcqRel);
        let mut control = lock(&self.control);
        control.tx = None;
        control.pending = None;
        lock(&self.shared.events).clear();
        if control.detached {
            return false;
        }
        if let Some(exited) = control.exited.take() {
            if exited
                .recv_timeout(timeout.saturating_sub(start.elapsed()))
                .is_err()
            {
                control.handle = None;
                control.detached = true;
                return false;
            }
        }
        if let Some(handle) = control.handle.take() {
            // The acknowledgement follows COM teardown, but the OS thread may
            // still be scheduled between send and return. Never join until it
            // is finished, so even that final interval respects the budget.
            while !handle.is_finished() {
                if start.elapsed() >= timeout {
                    control.detached = true;
                    return false;
                }
                std::thread::yield_now();
            }
            return handle.join().is_ok();
        }
        true
    }
}

pub(crate) fn pump() {
    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE,
    };
    // SAFETY: drains only this worker's thread queue; MSG is initialized, no Rust
    // locks/borrows are held across dispatch, and no HWND crosses the boundary.
    unsafe {
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
