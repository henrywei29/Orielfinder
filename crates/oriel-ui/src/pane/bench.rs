//! CPU samples exclude Present's vsync wait. Refresh is measured from 32 warmup
//! frame intervals on the active renderer, not assumed to be 60 Hz.
use std::time::{Duration, Instant};
pub struct Bench {
    frames: usize,
    pub speed: f64,
    samples: FrameSamples,
    media_ui: Vec<f64>,
    pub started: bool,
}

pub(crate) struct FrameSamples {
    cpu: Vec<f64>,
    prepare: Vec<f64>,
    draw: Vec<f64>,
    refresh_samples: Vec<f64>,
    previous: Option<Instant>,
    previous_sample: Sample,
    misses: Vec<Miss>,
    max_layouts_created: usize,
}
#[derive(Clone, Copy, Default)]
pub struct Sample {
    pub cpu: Duration,
    pub prepare: Duration,
    pub draw: Duration,
    pub layouts_created: usize,
}
pub struct Miss {
    pub frame: usize,
    pub interval_ms: f64,
    pub previous: Sample,
    pub current: Sample,
}
pub struct Report {
    pub frames: usize,
    pub p50: f64,
    pub media_frames: usize,
    pub media_p99: f64,
    pub p99: f64,
    pub max: f64,
    pub missed: usize,
    pub prepare_p99: f64,
    pub draw_p99: f64,
    pub max_layouts_created: usize,
    pub refresh_ms: f64,
    pub missed_tiny_cpu: usize,
    pub missed_prior_over_refresh: usize,
    pub misses: Vec<Miss>,
}
fn percentile(values: &[f64], p: f64) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let mut values = values.to_vec();
    values.sort_by(f64::total_cmp);
    values[((values.len() as f64 * p).ceil() as usize)
        .saturating_sub(1)
        .min(values.len() - 1)]
}
impl Bench {
    pub fn new(frames: usize, speed: f64) -> Self {
        Self {
            frames,
            speed,
            samples: FrameSamples::new(frames),
            media_ui: Vec::new(),
            started: false,
        }
    }
    pub fn warmed(&self) -> bool {
        self.samples.warmed()
    }
    pub fn step_dip(&self) -> f32 {
        let direction = if self.samples.cpu.len() < self.frames / 2 {
            1.0
        } else {
            -1.0
        };
        (direction * self.speed * self.samples.refresh_ms() / 1000.0) as f32
    }
    pub fn record_media(&mut self, media: Option<Duration>, scroll_tick: bool) {
        if self.samples.warmed() && (scroll_tick || !self.samples.cpu.is_empty()) {
            self.media_ui.extend(media.map(ms));
        }
    }
    pub fn sample(&mut self, sample: Sample, now: Instant) -> Option<Report> {
        if self.samples.warmed() {
            self.samples.sample(sample, now);
            if self.samples.cpu.len() >= self.frames {
                let mut report = self.samples.report();
                report.media_frames = self.media_ui.len();
                report.media_p99 = percentile(&self.media_ui, 0.99);
                return Some(report);
            }
        } else {
            self.samples.warmup(sample, now);
        }
        None
    }
}

impl FrameSamples {
    pub(crate) fn new(frames: usize) -> Self {
        Self {
            cpu: Vec::with_capacity(frames),
            prepare: Vec::with_capacity(frames),
            draw: Vec::with_capacity(frames),
            refresh_samples: Vec::with_capacity(32),
            previous: None,
            previous_sample: Sample::default(),
            misses: Vec::new(),
            max_layouts_created: 0,
        }
    }
    pub(crate) fn warmed(&self) -> bool {
        self.refresh_samples.len() == 32
    }
    fn refresh_ms(&self) -> f64 {
        percentile(&self.refresh_samples, 0.5)
    }
    pub(crate) fn warmup(&mut self, sample: Sample, now: Instant) {
        if !self.warmed() {
            if let Some(previous) = self.previous.replace(now) {
                self.refresh_samples.push(ms(now.duration_since(previous)));
            }
            self.previous_sample = sample;
        }
    }
    #[cfg(not(feature = "release"))]
    pub(crate) fn reset_interval(&mut self) {
        self.previous = None;
    }
    pub(crate) fn sample(&mut self, sample: Sample, now: Instant) {
        let interval = self
            .previous
            .replace(now)
            .map(|t| ms(now.duration_since(t)));
        let previous = std::mem::replace(&mut self.previous_sample, sample);
        let refresh = self.refresh_ms();
        if let Some(interval) = interval {
            if interval > refresh * 1.5 {
                self.misses.push(Miss {
                    frame: self.cpu.len(),
                    interval_ms: interval,
                    previous,
                    current: sample,
                });
            }
        }
        self.cpu.push(ms(sample.cpu));
        self.prepare.push(ms(sample.prepare));
        self.draw.push(ms(sample.draw));
        self.max_layouts_created = self.max_layouts_created.max(sample.layouts_created);
    }
    pub(crate) fn report(&mut self) -> Report {
        let refresh = self.refresh_ms();
        Report {
            media_frames: 0,
            media_p99: 0.0,
            frames: self.cpu.len(),
            p50: percentile(&self.cpu, 0.5),
            p99: percentile(&self.cpu, 0.99),
            max: percentile(&self.cpu, 1.0),
            missed: self.misses.len(),
            prepare_p99: percentile(&self.prepare, 0.99),
            draw_p99: percentile(&self.draw, 0.99),
            max_layouts_created: self.max_layouts_created,
            refresh_ms: refresh,
            missed_tiny_cpu: self
                .misses
                .iter()
                .filter(|m| {
                    m.previous.cpu.as_secs_f64() < 0.001 && m.current.cpu.as_secs_f64() < 0.001
                })
                .count(),
            missed_prior_over_refresh: self
                .misses
                .iter()
                .filter(|m| ms(m.previous.cpu) >= refresh)
                .count(),
            misses: std::mem::take(&mut self.misses),
        }
    }
}

fn ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scroll_speed_uses_measured_refresh_and_misses_attribute_previous_cpu() {
        let mut bench = Bench::new(4, 6000.0);
        let start = Instant::now();
        let sample = |cpu_ms: f64, layouts| Sample {
            cpu: Duration::from_secs_f64(cpu_ms / 1000.0),
            prepare: Duration::from_micros(100),
            draw: Duration::from_micros(100),
            layouts_created: layouts,
        };
        for i in 0..33 {
            assert!(bench
                .sample(sample(0.2, 0), start + Duration::from_millis(i * 10))
                .is_none());
        }
        assert!((bench.step_dip() - 60.0).abs() < 0.001);
        assert!(bench
            .sample(sample(0.2, 4), start + Duration::from_millis(340))
            .is_none());
        assert!(bench
            .sample(sample(11.0, 8), start + Duration::from_millis(350))
            .is_none());
        assert!((bench.step_dip() + 60.0).abs() < 0.001);
        assert!(bench
            .sample(sample(0.2, 2), start + Duration::from_millis(380))
            .is_none());
        let result = bench
            .sample(sample(0.2, 0), start + Duration::from_millis(390))
            .unwrap();
        assert_eq!(result.max_layouts_created, 8);
        assert_eq!(result.missed, 2);
        assert_eq!(result.missed_tiny_cpu, 1);
        assert_eq!(result.missed_prior_over_refresh, 1);
        assert_eq!(result.misses[1].previous.cpu, Duration::from_millis(11));
        assert!((result.prepare_p99 - 0.1).abs() < 0.001);
    }
    #[test]
    fn bench_uses_measured_refresh_and_counts_frame_interval_misses() {
        let mut bench = Bench::new(4, 6000.0);
        let start = Instant::now();
        for i in 0..33 {
            assert!(bench
                .sample(Sample::default(), start + Duration::from_millis(i * 10))
                .is_none());
        }
        for i in 1..4 {
            assert!(bench
                .sample(
                    Sample {
                        cpu: Duration::from_millis(i),
                        ..Default::default()
                    },
                    start + Duration::from_millis(320 + i * 10)
                )
                .is_none());
        }
        let result = bench
            .sample(
                Sample {
                    cpu: Duration::from_millis(8),
                    ..Default::default()
                },
                start + Duration::from_millis(380),
            )
            .unwrap();
        assert_eq!(result.frames, 4);
        assert_eq!(result.p50, 2.0);
        assert_eq!(result.p99, 8.0);
        assert_eq!(result.max, 8.0);
        assert_eq!(result.missed, 1);
    }
}
