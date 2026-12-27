use std::collections::VecDeque;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WatchAction {
    Changes,
    Reload,
    Rebuild,
    GiveUp,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Failure {
    /// Pane and Git watches stop after three failures within a minute.
    GiveUp,
    /// A network share hands recovery back to its owner on the first failure.
    End,
    /// The local index keeps trying until the watch succeeds or the root is removed.
    Retry { interval_ms: u64 },
}

const FAILURE_WINDOW_MS: u64 = 60_000;
impl Failure {
    pub(crate) const INDEX: Self = Self::Retry {
        interval_ms: 60_000,
    };
}

/// One independent state machine per watched directory. All times are injected
/// monotonic milliseconds: tests never wait for wall time or filesystem activity.
#[derive(Default, Debug)]
pub struct WatchPolicy {
    due: Option<(u64, WatchAction)>,
    first_change: Option<u64>,
    quiet_only: bool,
    suppressed_until: u64,
    failures: VecDeque<u64>,
    slow_retry: bool,
}
impl WatchPolicy {
    /// Recursive watchers wait for a quiet period even during sustained activity.
    pub fn quiet_only() -> Self {
        Self {
            quiet_only: true,
            ..Self::default()
        }
    }
    pub fn notify(&mut self, now: u64) {
        if self.is_suppressed(now) {
            return;
        }
        if !matches!(self.due, Some((_, WatchAction::Reload))) {
            let mut due = now.saturating_add(300);
            if !self.quiet_only {
                let first = self.first_change.get_or_insert(now);
                due = due.min(first.saturating_add(1500));
            }
            self.due = Some((due, WatchAction::Changes));
        }
    }
    pub fn overflow(&mut self, now: u64) {
        self.first_change = None;
        if !self.is_suppressed(now) {
            self.due = Some((now.saturating_add(1000), WatchAction::Reload));
        }
    }
    pub fn explicit_refresh(&mut self, now: u64) {
        self.first_change = None;
        self.suppressed_until = now.saturating_add(500);
        self.due = None;
    }
    pub fn is_suppressed(&self, now: u64) -> bool {
        now < self.suppressed_until
    }
    pub fn failure(&mut self, now: u64) -> WatchAction {
        self.first_change = None;
        self.due = None;
        while self
            .failures
            .front()
            .is_some_and(|&time| now.saturating_sub(time) >= FAILURE_WINDOW_MS)
        {
            self.failures.pop_front();
        }
        self.failures.push_back(now);
        if self.failures.len() >= 3 {
            WatchAction::GiveUp
        } else {
            WatchAction::Rebuild
        }
    }

    /// Returns the next attempt's deadline in monotonic milliseconds, or None to stop.
    pub(crate) fn retry(&mut self, mode: Failure, now: u64, delay: u64) -> Option<u64> {
        self.slow_retry |= self.failure(now) == WatchAction::GiveUp;
        match mode {
            Failure::End => None,
            Failure::GiveUp if self.slow_retry => None,
            Failure::Retry { interval_ms } if self.slow_retry => {
                Some(now.saturating_add(interval_ms))
            }
            _ => Some(now.saturating_add(delay)),
        }
    }

    pub fn rebuilt(&mut self, now: u64) {
        self.slow_retry = false;
        self.overflow(now);
    }
    pub fn deadline(&self) -> Option<u64> {
        self.due.map(|(due, _)| due)
    }
    pub fn poll(&mut self, now: u64) -> Option<WatchAction> {
        if self.due.is_some_and(|(due, _)| due <= now) {
            self.first_change = None;
            self.due.take().map(|(_, action)| action)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_retries_each_minute_until_rearmed() {
        let mut policy = WatchPolicy::quiet_only();
        for now in [0, 1000] {
            assert_eq!(policy.retry(Failure::INDEX, now, 1000), Some(now + 1000));
        }
        for now in [2000, 62000, 122000] {
            assert_eq!(policy.retry(Failure::INDEX, now, 1000), Some(now + 60000));
        }
        policy.rebuilt(182000);
        assert_eq!(policy.poll(182999), None);
        assert_eq!(policy.poll(183000), Some(WatchAction::Reload));
        assert_eq!(policy.retry(Failure::INDEX, 184000, 0), Some(184000));
    }

    #[test]
    fn local_and_network_failure_limits_stay_unchanged() {
        for mut policy in [WatchPolicy::default(), WatchPolicy::quiet_only()] {
            assert_eq!(policy.retry(Failure::GiveUp, 0, 0), Some(0));
            assert_eq!(policy.retry(Failure::GiveUp, 1, 1000), Some(1001));
            assert_eq!(policy.retry(Failure::GiveUp, 1001, 1000), None);
        }
        assert_eq!(WatchPolicy::quiet_only().retry(Failure::End, 0, 1000), None);
    }
}
