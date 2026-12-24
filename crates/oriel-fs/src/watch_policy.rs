use std::collections::VecDeque;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WatchAction {
    Changes,
    Reload,
    Rebuild,
    GiveUp,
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
            .is_some_and(|&time| now.saturating_sub(time) >= 60_000)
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
    pub fn rebuilt(&mut self, now: u64) {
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
