//! The search worker owns the deadlines. The network thread owns the session and
//! can block in DNS or proxy discovery without delaying a local answer.

use super::{
    engine::{ClockFn, EngineConfig, PerfSink, Shared},
    rows::Row,
};
use oriel_core::web_search::SuggestionQuery;
use oriel_shell::suggestions::{CancelToken, Session, TIMEOUT};
use std::{
    sync::{mpsc, Arc, Mutex},
    time::{Duration, Instant},
};

const PAUSE: Duration = Duration::from_millis(150);

type Fetch = Box<dyn FnMut(&SuggestionQuery, &CancelToken) -> Option<Vec<String>>>;
pub(super) type Source = Arc<dyn Fn() -> Fetch + Send + Sync>;

pub(super) fn online() -> Fetch {
    let mut session = Session::default();
    Box::new(move |query, cancel| session.fetch(query, cancel))
}

pub(super) struct Reply {
    generation: u64,
    rows: Vec<Row>,
}

struct Request {
    query: SuggestionQuery,
    generation: u64,
    cancel: CancelToken,
}

struct Waiting {
    request: Request,
    send_at: Instant,
}

struct Active {
    generation: u64,
    cancel: CancelToken,
    expires: Instant,
}

#[derive(Default)]
pub(super) struct Suggestions {
    mailbox: Option<Mailbox>,
    waiting: Option<Waiting>,
    active: Option<Active>,
    pub rows: Vec<Row>,
}

impl Suggestions {
    pub fn clear(&mut self) {
        self.waiting = None;
        if let Some(active) = self.active.take() {
            active.cancel.cancel();
        }
        self.rows.clear();
    }

    pub fn close(&mut self) {
        self.clear();
        // Disconnecting wakes the thread and drops its session without a join.
        self.mailbox = None;
    }

    pub fn schedule(
        &mut self,
        query: SuggestionQuery,
        generation: u64,
        cancel: CancelToken,
        started: Instant,
    ) {
        let request = Request {
            query,
            generation,
            cancel,
        };
        self.waiting = Some(Waiting {
            request,
            send_at: started + PAUSE,
        });
    }

    pub fn deadline(&self) -> Option<Instant> {
        if let Some(waiting) = &self.waiting {
            return Some(waiting.send_at);
        }
        self.active.as_ref().map(|active| active.expires)
    }

    pub fn advance(
        &mut self,
        config: &EngineConfig,
        shared: &Arc<Shared>,
        wake: &mpsc::SyncSender<()>,
    ) {
        let now = (config.clock)();
        if self.deadline().is_none_or(|due| now < due) {
            return;
        }
        let Some(waiting) = self.waiting.take() else {
            // WinHTTP timeouts apply per operation. Bound the whole request as well.
            self.clear();
            return;
        };
        let request = waiting.request;
        if request.cancel.is_cancelled() {
            return;
        }
        if self.mailbox.is_none() {
            self.mailbox = Mailbox::start(config, shared.clone(), wake.clone());
        }
        if let Some(mailbox) = &self.mailbox {
            self.active = Some(Active {
                generation: request.generation,
                cancel: request.cancel.clone(),
                expires: now + TIMEOUT,
            });
            mailbox.send(request);
        }
    }

    pub fn accept(&mut self, reply: Reply, now: Instant) -> bool {
        let Some(active) = &self.active else {
            return false;
        };
        if reply.generation != active.generation
            || active.cancel.is_cancelled()
            || now >= active.expires
        {
            return false;
        }
        self.active = None;
        self.rows = reply.rows;
        !self.rows.is_empty()
    }
}

/// The channel carries only a wake-up. Replacing the slot cannot queue old text
/// behind a request whose cancellation has not returned yet.
struct Mailbox {
    slot: Arc<Mutex<Option<Request>>>,
    wake: mpsc::SyncSender<()>,
}

impl Mailbox {
    fn start(
        config: &EngineConfig,
        shared: Arc<Shared>,
        wake: mpsc::SyncSender<()>,
    ) -> Option<Self> {
        let source = config.suggestion_source.clone()?;
        let clock = config.clock.clone();
        let perf = config.perf_sink.clone();
        let (tx, rx) = mpsc::sync_channel(1);
        let mailbox = Self {
            slot: Arc::default(),
            wake: tx,
        };
        let slot = mailbox.slot.clone();
        std::thread::Builder::new()
            .name("oriel-search-suggestions".into())
            .spawn(move || {
                let mut fetch = source();
                while rx.recv().is_ok() {
                    let request = slot.lock().unwrap_or_else(|e| e.into_inner()).take();
                    let Some(request) = request else { continue };
                    if request.cancel.is_cancelled() {
                        continue;
                    }
                    let reply = request.fetch(&mut fetch, &clock, &perf);
                    let mut inbox = shared.inbox.lock().unwrap_or_else(|e| e.into_inner());
                    if !request.cancel.is_cancelled() {
                        inbox.suggestions = Some(reply);
                        drop(inbox);
                        let _ = wake.try_send(());
                    }
                }
            })
            .ok()?;
        Some(mailbox)
    }

    fn send(&self, request: Request) {
        *self.slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(request);
        let _ = self.wake.try_send(());
    }
}

impl Request {
    fn fetch(&self, fetch: &mut Fetch, clock: &ClockFn, perf: &PerfSink) -> Reply {
        let started = clock();
        let answer = fetch(&self.query, &self.cancel);
        let elapsed = clock().saturating_duration_since(started);
        let success = answer.is_some() && !self.cancel.is_cancelled() && elapsed < TIMEOUT;
        let words = if success {
            answer.unwrap_or_default()
        } else {
            Vec::new()
        };
        perf(
            "search_window_suggestions",
            &[
                ("ms", &elapsed.as_millis().to_string()),
                ("entries", &words.len().to_string()),
                ("success", &success.to_string()),
            ],
        );
        let row = |word: String| {
            let address = self.query.address_for(&word);
            Row::website(word, address)
        };
        Reply {
            generation: self.generation,
            rows: words.into_iter().map(row).collect(),
        }
    }
}
