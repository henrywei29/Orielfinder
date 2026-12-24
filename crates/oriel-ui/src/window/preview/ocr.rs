//! OCR text layer client of one document (PDF / Office reader or image):
//! the per-page state, the job hand-off to the `oriel-ocr` worker and its results.
//! Results wake the owning HWND with `WM_PDF_READY` (the reader's own wake-up);
//! everything here runs on the owning UI thread. Dropping the client cancels its job.
use super::*;
use oriel_preview::{
    ocr::{self as rules, Notice, Pages, Recognized},
    pdf::TextChar,
};
use oriel_shell::ocr::{self as service, Input, Outcome};
use std::{
    collections::HashMap,
    result::Result,
    sync::{atomic::AtomicIsize, mpsc},
};

static NEXT_OWNER: AtomicIsize = AtomicIsize::new(1);

pub(super) struct Client {
    pub(super) pages: Pages,
    owner: isize,
    wake_hwnd: isize,
    tx: mpsc::Sender<(u64, Outcome)>,
    rx: mpsc::Receiver<(u64, Outcome)>,
    posted: Arc<AtomicBool>,
    /// Submitted job: id, cancel flag, start (page shown + text known).
    running: Option<(u64, Arc<AtomicBool>)>,
    started: HashMap<u64, Instant>,
    notice: Option<Notice>,
    log: Vec<Vec<(&'static str, String)>>,
}

/// A finished job of the active page.
pub(super) struct Done {
    pub(super) page: usize,
    pub(super) result: Result<Recognized, rules::OcrError>,
}

impl Client {
    pub(super) fn new(wake_hwnd: isize) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            pages: Pages::default(),
            owner: NEXT_OWNER.fetch_add(1, Ordering::Relaxed),
            wake_hwnd,
            tx,
            rx,
            posted: Arc::new(AtomicBool::new(false)),
            running: None,
            started: HashMap::new(),
            notice: None,
            log: Vec::new(),
        }
    }

    /// The current page / image is being recognised.
    pub(super) fn busy_on(&self, page: usize) -> bool {
        self.pages.active().is_some_and(|(_, p)| p == page)
    }

    /// A job was started by `Pages::step` (timing starts here).
    pub(super) fn started(&mut self, job: u64) {
        self.started.insert(job, Instant::now());
    }

    /// Hands the job's pixels / image to the worker. `Some(page)` when it could not be
    /// queued: that page then ends with no text and the generic notice.
    pub(super) fn submit(&mut self, job: u64, input: Input) -> Option<usize> {
        let cancel = Arc::new(AtomicBool::new(false));
        let tx = self.tx.clone();
        let posted = self.posted.clone();
        let hwnd = self.wake_hwnd;
        let queued = service::submit(service::Job {
            owner: self.owner,
            input,
            cancel: cancel.clone(),
            done: Box::new(move |outcome| {
                if tx.send((job, outcome)).is_ok() && !posted.swap(true, Ordering::AcqRel) {
                    let _ = platform::post(HWND(hwnd as *mut _), pdf::WM_PDF_READY);
                }
            }),
        });
        match queued {
            Ok(()) => {
                self.running = Some((job, cancel));
                None
            }
            Err(error) => self.fail(job, error),
        }
    }

    /// Cancels a submitted job (another page became current).
    pub(super) fn cancel(&mut self, job: u64) {
        if let Some((_, cancel)) = self.running.take_if(|(running, _)| *running == job) {
            cancel.store(true, Ordering::Release);
        }
        self.started.remove(&job);
    }

    /// The job failed before reaching the worker (render error, queue failure).
    pub(super) fn fail(&mut self, job: u64, error: rules::OcrError) -> Option<usize> {
        let page = self.pages.finish(job, false)?;
        self.notice = Some(error.notice());
        self.log.push(vec![
            ("page", (page + 1).to_string()),
            ("error", error.id().into()),
            ("stage", "client".into()),
        ]);
        self.started.remove(&job);
        let _ = platform::post(HWND(self.wake_hwnd as *mut _), pdf::WM_PDF_READY);
        Some(page)
    }

    /// Finished jobs of the active page (stale / cancelled ones are dropped).
    pub(super) fn drain(&mut self) -> Vec<Done> {
        self.posted.store(false, Ordering::Release);
        let mut done = Vec::new();
        while let Ok((job, outcome)) = self.rx.try_recv() {
            if self
                .running
                .as_ref()
                .is_some_and(|(running, _)| *running == job)
            {
                self.running = None;
            }
            let ms = self
                .started
                .remove(&job)
                .map(|at| at.elapsed().as_secs_f64() * 1000.);
            let Some(page) = self.pages.finish(job, outcome.result.is_ok()) else {
                continue;
            };
            let f = |v: f64| format!("{v:.1}");
            let mut fields = vec![
                ("page", (page + 1).to_string()),
                ("ms", ms.map_or_else(String::new, f)),
                ("job_ms", f(outcome.ms)),
                ("recognize_ms", f(outcome.recognize_ms)),
            ];
            match &outcome.result {
                Ok(recognized) => {
                    fields.push(("words", recognized.word_count().to_string()));
                    fields.push((
                        "px",
                        format!("{}x{}", recognized.size[0], recognized.size[1]),
                    ));
                    fields.push(("language", outcome.language.clone()));
                }
                Err(error) => {
                    self.notice = Some(error.notice());
                    fields.push(("error", error.id().into()));
                    if let Some((stage, hresult)) = outcome.detail {
                        fields.push(("stage", stage.into()));
                        fields.push(("hresult", format!("0x{:08X}", hresult as u32)));
                    }
                }
            }
            self.log.push(fields);
            done.push(Done {
                page,
                result: outcome.result,
            });
        }
        done
    }

    pub(super) fn take_notice(&mut self) -> Option<Notice> {
        self.notice.take()
    }

    /// Writes `ocr_done` / `ocr_failed` lines (no recognised content).
    pub(super) fn flush_log(&mut self, diag: &SharedDiagnostics, surface: &str) {
        for fields in self.log.drain(..) {
            let name = if fields.iter().any(|(k, _)| *k == "error") {
                "ocr_failed"
            } else {
                "ocr_done"
            };
            let mut pairs: Vec<(&str, &str)> = vec![("surface", surface)];
            pairs.extend(fields.iter().map(|(k, v)| (*k, v.as_str())));
            record(diag, name, &pairs);
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        if let Some((_, cancel)) = self.running.take() {
            cancel.store(true, Ordering::Release);
        }
    }
}

/// Recognised words → reader characters (displayed-page points); failures → no text.
pub(super) fn chars(done: &Done, page: [f32; 2]) -> Vec<TextChar> {
    done.result.as_ref().map_or_else(
        |_| Vec::new(),
        |recognized| rules::text_chars(recognized, page),
    )
}

#[cfg(test)]
mod tests {
    use super::Client;

    #[test]
    fn clients_on_one_window_have_distinct_queue_owners() {
        let left = Client::new(42);
        let right = Client::new(42);
        assert_eq!(left.wake_hwnd, right.wake_hwnd);
        assert_ne!(left.owner, right.owner);
    }
}
