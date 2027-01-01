//! Deterministic progress math. `Sample` is the injected monotonic clock boundary.
use std::{collections::VecDeque, path::PathBuf, time::Duration};
#[derive(Clone, Debug, Default)]
pub struct Progress {
    pub verifying: bool,
    pub current_file: PathBuf,
    pub processed_bytes: u64,
    pub total_bytes: u64,
    pub percent: f64,
    pub index: usize,
    pub total_files: usize,
    pub speed_bps: f64,
    pub remaining: Option<Duration>,
}
pub struct Sample {
    pub now: Duration,
    pub paused: Duration,
    pub bytes: u64,
    pub current_file: PathBuf,
    pub index: usize,
    pub explicit_percent: Option<f64>,
}
pub fn percentage(bytes: u64, total: u64, explicit: Option<f64>) -> f64 {
    explicit
        .unwrap_or_else(|| {
            if total == 0 {
                0.0
            } else {
                bytes as f64 * 100.0 / total as f64
            }
        })
        .clamp(0.0, 100.0)
}
pub struct ProgressMeter {
    total: u64,
    files: usize,
    last: Option<Duration>,
    samples: VecDeque<(Duration, u64)>,
}
impl ProgressMeter {
    pub fn new(total: u64, files: usize) -> Self {
        Self {
            total,
            files,
            last: None,
            samples: VecDeque::new(),
        }
    }
    pub fn update(&mut self, s: Sample, final_event: bool) -> Option<Progress> {
        let active = s.now.saturating_sub(s.paused);
        if !final_event
            && self
                .last
                .is_some_and(|last| s.now.saturating_sub(last) < Duration::from_millis(100))
        {
            return None;
        }
        self.samples.push_back((active, s.bytes));
        while self.samples.len() > 2
            && self
                .samples
                .get(1)
                .is_some_and(|(t, _)| active.saturating_sub(*t) > Duration::from_secs(3))
        {
            self.samples.pop_front();
        }
        self.last = Some(s.now);
        let speed = self.samples.front().map_or(0.0, |(t, b)| {
            let secs = active.saturating_sub(*t).as_secs_f64();
            if secs > 0.0 {
                s.bytes.saturating_sub(*b) as f64 / secs
            } else {
                0.0
            }
        });
        Some(Progress {
            verifying: false,
            current_file: s.current_file,
            processed_bytes: s.bytes,
            total_bytes: self.total,
            percent: percentage(s.bytes, self.total, s.explicit_percent),
            index: s.index,
            total_files: self.files,
            speed_bps: speed,
            remaining: (speed > 0.0 && self.total > 0).then(|| {
                Duration::from_secs_f64(self.total.saturating_sub(s.bytes) as f64 / speed)
            }),
        })
    }
}
