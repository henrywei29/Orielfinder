use super::Error;
use crate::http::CancelToken;
use std::{
    sync::{
        atomic::{AtomicU8, Ordering},
        Arc, Condvar, Mutex,
    },
    time::{Duration, Instant, SystemTime},
};

const PAUSE: u8 = 1;
const CANCEL: u8 = 2;

/// One control per invocation. A resumed download gets fresh request handles.
#[derive(Default)]
pub struct Control {
    pub(super) requests: [CancelToken; 4],
    stop: AtomicU8,
    retry: Mutex<Option<SystemTime>>,
    limit: Arc<Limit>,
}

#[derive(Default)]
struct Limit {
    budget: Mutex<Option<Budget>>,
    changed: Condvar,
}

struct Budget {
    rate: u64,
    updated: Instant,
    credit: f64,
}

impl Control {
    pub fn sharing_limit(&self) -> Self {
        Self {
            limit: self.limit.clone(),
            ..Self::default()
        }
    }

    pub fn retry_at(&self) -> Option<SystemTime> {
        *self.retry.lock().unwrap()
    }

    pub fn pause(&self) {
        self.stop(PAUSE);
    }
    pub fn cancel(&self) {
        self.stop(CANCEL);
    }

    pub fn is_stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire) != 0
    }

    fn stop(&self, reason: u8) {
        let budget = self.limit.budget.lock().unwrap();
        self.stop.fetch_max(reason, Ordering::Release);
        drop(budget);
        self.limit.changed.notify_all();
        for token in &self.requests {
            token.cancel();
        }
    }

    pub(super) fn paused(&self) -> bool {
        self.stop.load(Ordering::Acquire) == PAUSE
    }

    pub(super) fn check(&self) -> Result<(), Error> {
        if self.stop.load(Ordering::Acquire) != 0 {
            Err(Error::Cancelled)
        } else {
            Ok(())
        }
    }

    /// Bytes per second across all connections. Zero removes the limit.
    pub fn set_limit(&self, rate: u64) {
        let mut budget = self.limit.budget.lock().unwrap();
        if budget.as_ref().map_or(0, |b| b.rate) == rate {
            return;
        }
        *budget = (rate != 0).then(|| Budget {
            rate,
            updated: Instant::now(),
            credit: 0.0,
        });
        self.limit.changed.notify_all();
    }

    pub(super) fn wait(&self, duration: Duration) {
        *self.retry.lock().unwrap() = SystemTime::now().checked_add(duration);
        let guard = self.limit.budget.lock().unwrap();
        let _wait = self
            .limit
            .changed
            .wait_timeout_while(guard, duration, |_| self.check().is_ok())
            .unwrap();
        *self.retry.lock().unwrap() = None;
    }

    pub(super) fn allowance(&self, max: usize) -> Result<usize, Error> {
        let mut guard = self.limit.budget.lock().unwrap();
        loop {
            self.check()?;
            let Some(budget) = guard.as_mut() else {
                return Ok(max);
            };
            let now = Instant::now();
            let elapsed = now.duration_since(budget.updated).as_secs_f64();
            budget.updated = now;
            let rate = budget.rate as f64;
            // Bound the burst after a stall. Short waits also observe a changed limit.
            budget.credit = (budget.credit + elapsed * rate).min((rate / 10.0).max(1.0));
            let bytes = (budget.credit as usize).min(max);
            if bytes > 0 {
                budget.credit -= bytes as f64;
                return Ok(bytes);
            }
            guard = self
                .limit
                .changed
                .wait_timeout(guard, Duration::from_millis(10))
                .unwrap()
                .0;
        }
    }

    pub(super) fn is_limited(&self) -> bool {
        self.limit.budget.lock().unwrap().is_some()
    }
}
