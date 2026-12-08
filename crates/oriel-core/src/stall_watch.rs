//! Pure watchdog timing. A pending ping is consumed once, only after its ack.
use std::time::Duration;

pub const INTERVAL: Duration = Duration::from_millis(50);
pub const THRESHOLD: Duration = Duration::from_millis(150);
pub const MAX_WAIT: Duration = Duration::from_millis(125);

#[derive(Default)]
pub struct Ping {
    posted: Option<Duration>,
}
impl Ping {
    pub fn pending(&self) -> bool {
        self.posted.is_some()
    }
    pub fn post(&mut self, now: Duration) {
        self.posted = Some(now);
    }
    pub fn poll(&mut self, ack: Option<Duration>, waited: Duration) -> Option<Duration> {
        if waited > MAX_WAIT {
            self.posted = None;
            return None;
        }
        let ack = ack?;
        let delay = ack.saturating_sub(self.posted.take()?);
        (delay >= THRESHOLD).then_some(delay)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn threshold_is_inclusive_and_each_stall_is_reported_once() {
        for (ms, expected) in [(149, false), (150, true), (250, true)] {
            let mut ping = Ping::default();
            ping.post(Duration::from_secs(1));
            let ack = Some(Duration::from_secs(1) + Duration::from_millis(ms));
            assert_eq!(ping.poll(ack, INTERVAL).is_some(), expected);
            assert!(!ping.pending());
            assert_eq!(ping.poll(ack, INTERVAL), None);
        }
    }
    #[test]
    fn missing_ack_waits_and_watchdog_overshoot_resets_without_blame() {
        let mut ping = Ping::default();
        ping.post(Duration::ZERO);
        assert_eq!(ping.poll(None, INTERVAL), None);
        assert!(ping.pending());
        assert_eq!(
            ping.poll(
                Some(Duration::from_secs(60)),
                MAX_WAIT + Duration::from_millis(1)
            ),
            None
        );
        assert!(!ping.pending());
        ping.post(Duration::from_secs(60));
        assert_eq!(
            ping.poll(Some(Duration::from_secs(60) + THRESHOLD), MAX_WAIT),
            Some(THRESHOLD)
        );
    }
}
