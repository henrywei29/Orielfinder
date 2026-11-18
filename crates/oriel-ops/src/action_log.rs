//! Lazy background action log with atomic, cross-process read-modify-write.
mod store;
mod timestamp;
pub use store::read_newest;
pub use timestamp::{Timestamp, TimestampError};

use serde_json::{json, Value};
use std::{
    path::PathBuf,
    sync::{
        mpsc::{self, Receiver, Sender, TryRecvError},
        Arc, Mutex, MutexGuard,
    },
    time::Duration,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogEntry {
    pub timestamp: Timestamp,
    pub operation: String,
    pub sources: Vec<String>,
    pub destination: Option<String>,
    pub success: bool,
    pub error: Option<String>,
    pub description: String,
    pub item_count: u32,
}
impl LogEntry {
    fn from_json(v: &Value) -> Option<Self> {
        fn nullable_string(v: &Value) -> Option<Option<String>> {
            if v.is_null() {
                Some(None)
            } else {
                Some(Some(v.as_str()?.to_owned()))
            }
        }
        Some(Self {
            timestamp: v.get("Timestamp")?.as_str()?.parse().ok()?,
            operation: v.get("OperationType")?.as_str()?.to_owned(),
            sources: v
                .get("SourcePaths")?
                .as_array()?
                .iter()
                .map(|s| Some(s.as_str()?.to_owned()))
                .collect::<Option<_>>()?,
            destination: nullable_string(v.get("DestinationPath")?)?,
            success: v.get("Success")?.as_bool()?,
            error: nullable_string(v.get("ErrorMessage")?)?,
            description: v.get("Description")?.as_str()?.to_owned(),
            item_count: v.get("ItemCount")?.as_u64()?.try_into().ok()?,
        })
    }
    fn to_json(&self) -> Value {
        json!({"Timestamp":self.timestamp.to_string(), "OperationType":self.operation,
            "SourcePaths":self.sources, "DestinationPath":self.destination, "Success":self.success,
            "ErrorMessage":self.error, "Description":self.description, "ItemCount":self.item_count})
    }
}

#[derive(Debug)]
pub enum LogEvent {
    Entries(Vec<LogEntry>),
    Failed(String),
}
enum Command {
    Append(LogEntry),
    Clear,
    Request(usize),
}
type Hook = Box<dyn Fn() + Send>;
type Wake = Arc<Mutex<Hook>>;
struct Control {
    tx: Option<Sender<Command>>,
    finished: Option<Receiver<()>>,
    stopped: bool,
}
/// No I/O or worker at construction. Commands enqueue owned data; only shutdown waits.
/// Commands issued after shutdown are ignored. `wake` should post a UI notification;
/// it is never executed on the caller thread, including worker-start failures.
pub struct ActionLog {
    path: PathBuf,
    control: Mutex<Control>,
    results: Arc<Mutex<Vec<LogEvent>>>,
    wake: Wake,
    changed: Option<Arc<dyn Fn() + Send + Sync>>,
}
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}
fn publish(results: &Mutex<Vec<LogEvent>>, wake: &Wake, event: LogEvent) {
    lock(results).push(event);
    // Result lock is released before waking the UI (which may immediately drain it).
    (lock(wake))();
}
impl ActionLog {
    pub fn new(path: PathBuf, wake: impl Fn() + Send + 'static) -> Self {
        Self::build(path, Box::new(wake), None)
    }
    pub fn with_change_hook(
        path: PathBuf,
        wake: impl Fn() + Send + 'static,
        changed: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        Self::build(path, Box::new(wake), Some(Arc::new(changed)))
    }
    fn build(path: PathBuf, wake: Hook, changed: Option<Arc<dyn Fn() + Send + Sync>>) -> Self {
        Self {
            path,
            control: Mutex::new(Control {
                tx: None,
                finished: None,
                stopped: false,
            }),
            results: Arc::default(),
            wake: Arc::new(Mutex::new(wake)),
            changed,
        }
    }
    pub fn append(&self, entry: LogEntry) {
        self.send(Command::Append(entry));
    }
    pub fn clear(&self) {
        self.send(Command::Clear);
    }
    pub fn request(&self, n: usize) {
        self.send(Command::Request(n));
    }
    pub fn take_results(&self) -> Vec<LogEvent> {
        std::mem::take(&mut *lock(&self.results))
    }
    fn send(&self, command: Command) {
        let mut control = lock(&self.control);
        if control.stopped {
            return;
        }
        let result = (|| {
            if control.tx.is_none() {
                let (tx, rx) = mpsc::channel();
                let (done_tx, done_rx) = mpsc::channel();
                let path = self.path.clone();
                let results = self.results.clone();
                let wake = self.wake.clone();
                let changed = self.changed.clone();
                std::thread::Builder::new()
                    .name("action-log".into())
                    .spawn(move || {
                        worker(path, rx, &results, &wake, changed.as_deref());
                        // The owner may have dropped; completion notification is then unnecessary.
                        let _ = done_tx.send(());
                    })
                    .map_err(|e| format!("action log worker spawn failed: {e}"))?;
                control.tx = Some(tx);
                control.finished = Some(done_rx);
            }
            control
                .tx
                .as_ref()
                .ok_or_else(|| "action log worker unavailable".to_owned())?
                .send(command)
                .map_err(|_| "action log worker disconnected".to_owned())
        })();
        drop(control);
        if let Err(error) = result {
            self.report_send_failure(error);
        }
    }

    fn report_send_failure(&self, error: String) {
        lock(&self.results).push(LogEvent::Failed(error));
        let wake = self.wake.clone();
        // A broken/absent worker cannot deliver its wake. A detached notifier also
        // keeps a slow callback (or an existing worker holding it) off the caller.
        if let Err(error) = std::thread::Builder::new()
            .name("action-log-notify".into())
            .spawn(move || (lock(&wake))())
        {
            // If the OS cannot create either thread, retain both errors for the
            // next take_results; no synchronous callback or blocking fallback.
            lock(&self.results).push(LogEvent::Failed(format!(
                "action log failure notification could not start: {error}"
            )));
        }
    }
    /// Disconnects after queued commands; timeout never joins or cancels an in-flight write.
    /// Repeating shutdown after a timeout can observe the eventual completion.
    pub fn shutdown(&self, timeout: Duration) -> bool {
        let mut control = lock(&self.control);
        control.stopped = true;
        control.tx.take();
        let finished = match &control.finished {
            None => true,
            Some(done) => !matches!(
                done.recv_timeout(timeout),
                Err(mpsc::RecvTimeoutError::Timeout)
            ),
        };
        if finished {
            control.finished.take();
        }
        finished
    }
}
impl Drop for ActionLog {
    fn drop(&mut self) {
        // Sender disconnection drains the queue; the detached worker owns its inputs.
        self.control
            .get_mut()
            .unwrap_or_else(|e| e.into_inner())
            .tx
            .take();
    }
}
fn worker(
    path: PathBuf,
    rx: Receiver<Command>,
    results: &Mutex<Vec<LogEvent>>,
    wake: &Wake,
    changed: Option<&(dyn Fn() + Send + Sync)>,
) {
    let mut pending = None;
    loop {
        let command = match pending.take().or_else(|| rx.recv().ok()) {
            Some(c) => c,
            None => return,
        };
        let is_write = !matches!(command, Command::Request(_));
        let result = match command {
            Command::Append(entry) => {
                let mut batch = vec![entry];
                loop {
                    match rx.try_recv() {
                        Ok(Command::Append(entry)) => batch.push(entry),
                        Ok(other) => {
                            pending = Some(other);
                            break;
                        }
                        Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
                    }
                }
                store::mutate(&path, Some(batch))
            }
            Command::Clear => store::mutate(&path, None),
            Command::Request(n) => read_newest(&path, n)
                .map(|entries| publish(results, wake, LogEvent::Entries(entries))),
        };
        match result {
            Ok(()) => {
                if let Some(changed) = changed.filter(|_| is_write) {
                    changed();
                }
            }
            Err(error) => publish(
                results,
                wake,
                LogEvent::Failed(format!("action log {}: {error}", path.display())),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::Temp;
    use std::{
        sync::atomic::{AtomicBool, Ordering},
        thread,
    };

    #[test]
    fn change_hook_observes_published_append_and_clear() {
        // Test files stay under D:\codex\m4-tests like every other fixture here.
        let temp = Temp::new();
        let path = temp.0.join("action_log.json");
        let observed_path = path.clone();
        let (tx, rx) = mpsc::channel();
        let log = ActionLog::with_change_hook(
            path,
            || {},
            move || {
                let _ = tx.send(read_newest(&observed_path, 10));
            },
        );
        let entry = LogEntry {
            timestamp: "2026-11-18T09:30:00Z".parse().unwrap(),
            operation: "Rename".into(),
            sources: vec![],
            destination: None,
            success: true,
            error: None,
            description: "changed".into(),
            item_count: 1,
        };
        log.append(entry.clone());
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(2)).unwrap().unwrap(),
            [entry]
        );
        log.clear();
        assert!(rx
            .recv_timeout(Duration::from_secs(2))
            .unwrap()
            .unwrap()
            .is_empty());
        assert!(log.shutdown(Duration::from_secs(2)));
    }

    #[test]
    fn disconnected_sender_reports_failure_without_waiting_for_worker_callback() {
        let temp = Temp::new();
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let (notified_tx, notified_rx) = mpsc::channel();
        let first = AtomicBool::new(true);
        let log = Arc::new(ActionLog::new(temp.0.join("action_log.json"), move || {
            if first.swap(false, Ordering::Relaxed) {
                entered_tx.send(()).unwrap();
                release_rx.recv().unwrap();
            } else {
                notified_tx.send(()).unwrap();
            }
        }));
        log.request(1);
        entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let (broken_tx, broken_rx) = mpsc::channel();
        drop(broken_rx);
        lock(&log.control).tx = Some(broken_tx);
        let other = log.clone();
        let (done_tx, done_rx) = mpsc::channel();
        let caller = thread::spawn(move || {
            other.request(1);
            done_tx.send(()).unwrap();
        });
        let returned = done_rx.recv_timeout(Duration::from_millis(500)).is_ok();
        assert!(log
            .take_results()
            .iter()
            .any(|e| matches!(e, LogEvent::Failed(_))));
        release_tx.send(()).unwrap();
        caller.join().unwrap();
        notified_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(log.shutdown(Duration::from_secs(2)));
        assert!(returned, "queue failure waited for the worker's callback");
    }
}
