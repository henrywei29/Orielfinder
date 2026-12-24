//! Lazy process-wide Office preview service. Callbacks run on the client worker.
mod launch;
mod worker;
pub use worker::PreviewPdf;

use oriel_core::identity;
use oriel_preview::office::{App, Failure, Format, Stage};
use std::{
    io,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc, Arc, OnceLock,
    },
    time::Duration,
};

static SERVICE: OnceLock<OfficeHost> = OnceLock::new();
static EXITING: AtomicBool = AtomicBool::new(false);

type Callback = Box<dyn Fn(Event) + Send>;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct State {
    pub pid: u32,
    pub owned: Vec<(App, u32)>,
}

#[derive(Clone, Copy, Debug)]
pub struct Timings {
    pub warm: bool,
    pub app: App,
    pub copy: Duration,
    pub check: Duration,
    pub convert: Duration,
}

pub enum Event {
    Progress(Stage),
    Spawned { pid: u32, elapsed: Duration },
    Ready { pdf: PreviewPdf, timings: Timings },
    Failed(Failure),
}

pub struct OfficeHost {
    send: mpsc::Sender<worker::Command>,
    stop: Arc<AtomicBool>,
    delay: Arc<AtomicU32>,
    finished: Arc<worker::FinishedFolders>,
}

impl OfficeHost {
    pub fn global() -> io::Result<&'static Self> {
        if EXITING.load(Ordering::Acquire) {
            return Err(unavailable());
        }
        if SERVICE.get().is_none() {
            // A losing initializer is dropped, disconnecting its idle worker.
            let _ = SERVICE.set(Self::start(None)?);
        }
        let host = SERVICE.get().ok_or_else(unavailable)?;
        if EXITING.load(Ordering::Acquire) {
            return Err(unavailable());
        }
        Ok(host)
    }

    pub fn existing() -> Option<&'static Self> {
        SERVICE.get()
    }

    pub fn shutdown_global() {
        EXITING.store(true, Ordering::Release);
        if let Some(host) = Self::existing() {
            host.shutdown();
        }
    }

    fn start(paths: Option<(PathBuf, PathBuf)>) -> io::Result<Self> {
        let (send, receive) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let delay = Arc::new(AtomicU32::new(0));
        let finished = Arc::new(worker::FinishedFolders::new());
        worker::spawn(
            paths,
            send.clone(),
            receive,
            stop.clone(),
            delay.clone(),
            finished.clone(),
        )?;
        Ok(Self {
            send,
            stop,
            delay,
            finished,
        })
    }

    /// Desktop smoke tests use the same client and pipe under an isolated build directory.
    #[doc(hidden)]
    pub fn dev_isolated(exe: PathBuf, root: PathBuf) -> io::Result<Self> {
        if identity::CURRENT.exe_name != identity::DEV.exe_name {
            return Err(unavailable());
        }
        Self::start(Some((exe, root)))
    }

    pub fn request(
        &self,
        source: PathBuf,
        format: Format,
        cancelled: Arc<AtomicBool>,
        callback: impl Fn(Event) + Send + 'static,
    ) -> io::Result<()> {
        self.send
            .send(worker::Command::Request {
                source: worker::resolve_source(source),
                format,
                cancelled,
                callback: Box::new(callback),
            })
            .map_err(|_| unavailable())
    }

    pub fn state(&self, reply: impl FnOnce(Option<State>) + Send + 'static) {
        let _ = self.send.send(worker::Command::State(Box::new(reply)));
    }

    pub fn delay_next(&self, millis: u32) {
        if identity::CURRENT.exe_name == identity::DEV.exe_name {
            self.delay.store(millis, Ordering::Release);
        }
    }

    #[doc(hidden)]
    pub fn dev_idle(&self, millis: u32) {
        if identity::CURRENT.exe_name == identity::DEV.exe_name {
            let _ = self.send.send(worker::Command::Idle(millis));
        }
    }

    pub fn shutdown(&self) {
        // The worker dropping its cache can hand the last result to the
        // background deleter. Reclaim finished folders before waking it.
        self.finished.discard_all();
        self.stop.store(true, Ordering::Release);
        let _ = self.send.send(worker::Command::Shutdown);
    }
}

impl Drop for OfficeHost {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn unavailable() -> io::Error {
    io::Error::new(
        io::ErrorKind::BrokenPipe,
        "Office preview client unavailable",
    )
}
