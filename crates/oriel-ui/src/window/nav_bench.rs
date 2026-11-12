//! WM_APP+15 = one normal-path navigation benchmark step (after presentation).
use super::*;
use std::{
    collections::{BTreeMap, VecDeque},
    path::{Path, PathBuf},
};
pub(super) const WM_NAV: u32 = WM_APP + 15;
struct Step {
    path: PathBuf,
    pass: Option<&'static str>,
}
struct Sample {
    step: Step,
    started: Duration,
    data: Option<(f64, bool, usize)>,
}
pub(super) struct Run {
    steps: VecDeque<Step>,
    pending: Option<Sample>,
    samples: BTreeMap<(PathBuf, &'static str), Vec<f64>>,
    started: bool,
    failed: bool,
}
impl Run {
    pub fn new(paths: &[PathBuf], initial: &Path) -> Option<Self> {
        if paths.is_empty() {
            return None;
        }
        let mut steps = VecDeque::new();
        let mut current = initial.to_path_buf();
        for pass in 0..6 {
            for path in paths {
                if current == *path {
                    if pass == 0 {
                        continue;
                    }
                    if let Some(parent) = oriel_fs::parent(path) {
                        steps.push_back(Step {
                            path: parent.clone(),
                            pass: None,
                        });
                        current = parent;
                    }
                }
                if current != *path {
                    steps.push_back(Step {
                        path: path.clone(),
                        pass: Some(if pass == 0 { "cold" } else { "warm" }),
                    });
                    current = path.clone();
                }
            }
        }
        Some(Self {
            steps,
            pending: None,
            samples: BTreeMap::new(),
            started: false,
            failed: false,
        })
    }
}
pub fn stats(values: &[f64]) -> (f64, f64, f64) {
    let mut values = values.to_vec();
    values.sort_by(f64::total_cmp);
    if values.is_empty() {
        return (0., 0., 0.);
    }
    let n = values.len();
    let middle = n / 2;
    let median = if n.is_multiple_of(2) {
        (values[middle - 1] + values[middle]) * 0.5
    } else {
        values[middle]
    };
    (
        median,
        values[((n as f64 * 0.95).ceil() as usize)
            .saturating_sub(1)
            .min(n - 1)],
        values[n - 1],
    )
}
impl App {
    fn post_nav(&self) {
        // SAFETY: one owned-window step, payload free, after the previous frame.
        unsafe {
            let _ = PostMessageW(self.hwnd, WM_NAV, WPARAM(0), LPARAM(0));
        }
    }
    pub(super) fn nav_step(&mut self) {
        let next = self.nav_bench.as_mut().and_then(|b| {
            if b.pending.is_none() {
                b.steps.pop_front()
            } else {
                None
            }
        });
        if let Some(step) = next {
            let path = step.path.clone();
            let started = self
                .diag
                .try_borrow()
                .map_or(Duration::ZERO, |d| d.clock.elapsed());
            if let Some(b) = &mut self.nav_bench {
                b.pending = Some(Sample {
                    step,
                    started,
                    data: None,
                });
            }
            self.request_folder(path, None);
        } else if self.nav_bench.as_ref().is_some_and(|b| b.pending.is_none()) {
            if let Some(b) = self.nav_bench.take() {
                for ((path, pass), samples) in b.samples {
                    let (median, p95, max) = stats(&samples);
                    record(
                        &self.diag,
                        "nav_bench_summary",
                        &[
                            ("folder", &path.to_string_lossy()),
                            ("pass", pass),
                            ("median_frame_ms", &format!("{median:.3}")),
                            ("p95_frame_ms", &format!("{p95:.3}")),
                            ("max_frame_ms", &format!("{max:.3}")),
                            ("samples", &samples.len().to_string()),
                        ],
                    );
                }
                if b.failed {
                    error(&self.diag, "navigation benchmark failed");
                }
            }
            post_close(self.hwnd);
        }
    }
    pub(super) fn nav_accepted(&mut self, from_cache: bool) {
        let now = self
            .diag
            .try_borrow()
            .map_or(Duration::ZERO, |d| d.clock.elapsed());
        if let Some(sample) = self.nav_bench.as_mut().and_then(|b| b.pending.as_mut()) {
            if sample.step.path == self.navigation.current {
                sample.data = Some((
                    (now.saturating_sub(sample.started)).as_secs_f64() * 1000.0,
                    from_cache,
                    self.details.indices.len(),
                ));
            }
        }
    }
    pub(super) fn nav_failed(&mut self) {
        if let Some(b) = &mut self.nav_bench {
            // An unmeasured startup parent can be inaccessible while a requested
            // child is readable. Only an actual measured/alternate step fails a run.
            if !b.started && b.pending.is_none() {
                return;
            }
            b.failed = true;
            b.pending = None;
            b.steps.clear();
            if let Ok(mut d) = self.diag.try_borrow_mut() {
                d.failure = Some("navigation benchmark folder failed".into());
            }
            self.post_nav();
        }
    }
    pub(super) fn nav_frame(&mut self, presented: Duration) {
        if !self.gpu_finished || !self.first_list_frame {
            return;
        }
        let Some(b) = &mut self.nav_bench else {
            return;
        };
        if !b.started {
            b.started = true;
            self.post_nav();
            return;
        }
        let ready = b
            .pending
            .as_ref()
            .is_some_and(|p| p.data.is_some() && p.step.path == self.navigation.current);
        if !ready {
            return;
        }
        if let Some(sample) = b.pending.take() {
            if let (Some(pass), Some((data, cache, entries))) = (sample.step.pass, sample.data) {
                let frame = presented.saturating_sub(sample.started).as_secs_f64() * 1000.0;
                b.samples
                    .entry((sample.step.path.clone(), pass))
                    .or_default()
                    .push(frame);
                record(
                    &self.diag,
                    "nav_bench",
                    &[
                        ("folder", &sample.step.path.to_string_lossy()),
                        ("pass", pass),
                        ("entries", &entries.to_string()),
                        ("from_cache", if cache { "true" } else { "false" }),
                        ("data_ms", &format!("{data:.3}")),
                        ("frame_ms", &format!("{frame:.3}")),
                        ("mode", if self.g.is_gpu() { "gpu" } else { "software" }),
                    ],
                );
            }
        }
        self.post_nav();
    }
    #[cfg(not(feature = "release"))]
    pub(super) fn apply_test_hook(&mut self) {
        if let Some(hook) = &mut self.test_hook {
            if let Some(name) = hook.select.take() {
                let wide: Vec<_> = name.encode_utf16().collect();
                if let Some(listing) = &self.details.listing {
                    if let Some(id) = crate::details::navigation::focus_name(
                        listing,
                        &self.details.indices,
                        &wide,
                    ) {
                        self.details
                            .selection
                            .click(&self.details.indices, id, false, false);
                    }
                }
            }
            if let Some(ms) = hook.refresh_after_ms.take() {
                // SAFETY: opt-in one-shot Dev test timer, same F5 execution path.
                unsafe {
                    SetTimer(
                        self.hwnd,
                        TIMER_TEST_HOOK,
                        ms.clamp(1, USER_TIMER_MAXIMUM as u64) as u32,
                        None,
                    );
                }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn percentile_and_single_folder_alternation() {
        assert_eq!(stats(&[5., 1., 3., 2., 4.]), (3., 5., 5.));
        let p = PathBuf::from("C:\\a");
        let b = Run::new(std::slice::from_ref(&p), Path::new("C:\\")).unwrap();
        assert_eq!(b.steps.iter().filter(|s| s.pass == Some("cold")).count(), 1);
        assert_eq!(b.steps.iter().filter(|s| s.pass == Some("warm")).count(), 5);
        assert_eq!(b.steps.len(), 11);
    }
}
