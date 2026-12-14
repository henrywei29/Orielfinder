//! WM_APP+15 = one normal-path navigation benchmark step (after presentation).
use super::*;
use std::{
    collections::{BTreeMap, VecDeque},
    path::{Path, PathBuf},
};
pub(crate) const WM_NAV: u32 = WM_APP + 15;
struct Step {
    path: PathBuf,
    pass: Option<&'static str>,
}
struct Sample {
    step: Step,
    started: Duration,
    data: Option<(f64, bool, usize)>,
}
pub(crate) struct Run {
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
impl Pane<'_> {
    fn post_nav(&self, ctx: &mut PaneContext<'_>) {
        // SAFETY: one owned-window step, payload free, after the previous frame.
        let _ = platform::post(ctx.hwnd, WM_NAV);
    }
    pub(crate) fn nav_step(&mut self, ctx: &mut PaneContext<'_>) {
        let next = self.w.nav_bench.as_mut().and_then(|b| {
            if b.pending.is_none() {
                b.steps.pop_front()
            } else {
                None
            }
        });
        if let Some(step) = next {
            let path = step.path.clone();
            let started = ctx
                .diag
                .try_borrow()
                .map_or(Duration::ZERO, |d| d.clock.elapsed());
            if let Some(b) = &mut self.w.nav_bench {
                b.pending = Some(Sample {
                    step,
                    started,
                    data: None,
                });
            }
            self.request_folder(ctx, path, None);
        } else if self
            .w
            .nav_bench
            .as_ref()
            .is_some_and(|b| b.pending.is_none())
        {
            if let Some(b) = self.w.nav_bench.take() {
                for ((path, pass), samples) in b.samples {
                    let (median, p95, max) = stats(&samples);
                    record(
                        ctx.diag,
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
                    error(ctx.diag, "navigation benchmark failed");
                }
            }
            post_close_forced(ctx.hwnd);
        }
    }
    pub(crate) fn nav_accepted(&mut self, ctx: &mut PaneContext<'_>, from_cache: bool) {
        let now = ctx
            .diag
            .try_borrow()
            .map_or(Duration::ZERO, |d| d.clock.elapsed());
        if let Some(sample) = self.w.nav_bench.as_mut().and_then(|b| b.pending.as_mut()) {
            if sample.step.path == self.s.navigation.current {
                sample.data = Some((
                    (now.saturating_sub(sample.started)).as_secs_f64() * 1000.0,
                    from_cache,
                    self.s.model.indices.len(),
                ));
            }
        }
    }
    pub(crate) fn nav_failed(&mut self, ctx: &mut PaneContext<'_>) {
        if let Some(b) = &mut self.w.nav_bench {
            // An unmeasured startup parent can be inaccessible while a requested
            // child is readable. Only an actual measured/alternate step fails a run.
            if !b.started && b.pending.is_none() {
                return;
            }
            b.failed = true;
            b.pending = None;
            b.steps.clear();
            if let Ok(mut d) = ctx.diag.try_borrow_mut() {
                d.failure = Some("navigation benchmark folder failed".into());
            }
            self.post_nav(ctx);
        }
    }
    pub(crate) fn nav_frame(&mut self, ctx: &mut PaneContext<'_>, presented: Duration) {
        if !ctx.gpu_finished || !self.w.first_list_frame {
            return;
        }
        let Some(b) = &mut self.w.nav_bench else {
            return;
        };
        if !b.started {
            b.started = true;
            self.post_nav(ctx);
            return;
        }
        let ready = b
            .pending
            .as_ref()
            .is_some_and(|p| p.data.is_some() && p.step.path == self.s.navigation.current);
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
                    ctx.diag,
                    "nav_bench",
                    &[
                        (
                            "checkboxes",
                            &self.s.views.active().checkboxes_enabled().to_string(),
                        ),
                        ("folder", &sample.step.path.to_string_lossy()),
                        ("pass", pass),
                        ("entries", &entries.to_string()),
                        ("from_cache", if cache { "true" } else { "false" }),
                        ("data_ms", &format!("{data:.3}")),
                        ("frame_ms", &format!("{frame:.3}")),
                        ("mode", if ctx.g.is_gpu() { "gpu" } else { "software" }),
                    ],
                );
            }
        }
        self.post_nav(ctx);
    }
    #[cfg(not(feature = "release"))]
    pub(crate) fn apply_test_hook(&mut self, ctx: &mut PaneContext<'_>) {
        if self
            .w
            .test_hook
            .as_mut()
            .is_some_and(|h| std::mem::take(&mut h.open_menu))
        {
            self.toggle_menu(ctx);
        }
        if self
            .w
            .test_hook
            .as_mut()
            .is_some_and(|h| std::mem::take(&mut h.expand_all))
        {
            let folders: Vec<u32> = self
                .s
                .model
                .indices
                .iter()
                .copied()
                .filter(|&id| self.s.model.entry(id).is_some_and(oriel_fs::Entry::is_dir))
                .collect();
            for id in folders {
                self.toggle_tree(ctx, id);
            }
        }
        if let Some(hook) = &mut self.w.test_hook {
            if let Some(name) = hook.select.take() {
                let wide: Vec<_> = name.encode_utf16().collect();
                if let Some(listing) = &self.s.model.listing {
                    if let Some(id) =
                        crate::pane::navigation::focus_name(listing, &self.s.model.indices, &wide)
                    {
                        self.s
                            .model
                            .selection
                            .click(&self.s.model.indices, id, false, false);
                    }
                }
            }
            if let Some(ms) = hook.refresh_after_ms.take() {
                // SAFETY: opt-in one-shot Dev test timer, same F5 execution path.
                platform::set_timer(
                    ctx.hwnd,
                    TIMER_TEST_HOOK,
                    ms.clamp(1, USER_TIMER_MAXIMUM as u64) as u32,
                );
            }
        }
        if self.w.bench.is_none() && self.w.test_hook.as_ref().is_some_and(|h| !h.ops.is_empty()) {
            platform::set_timer(ctx.hwnd, super::ops::TIMER_TEST_OPS, 1500);
        }
        if self.w.test_hook.as_ref().is_some_and(|h| {
            h.rename || h.action_log || h.home || h.bin_fake.is_some() || h.bin_act.is_some()
        }) {
            // Dev smoke runs: act after startup focus / EDIT creation / the
            // deferred startup path settled (that navigation closes the page).
            platform::set_timer(ctx.hwnd, super::TIMER_TEST_RENAME, 800);
        }
    }
}
impl Pane<'_> {
    /// `--test-hook rename` / `action_log` timer: open the log page, or focus the
    /// list (the window may not be foreground in automated runs) and press F2.
    #[cfg(not(feature = "release"))]
    pub(crate) fn test_rename_tick(&mut self, ctx: &mut PaneContext<'_>) {
        platform::kill_timer(ctx.hwnd, super::TIMER_TEST_RENAME);
        let Some(hook) = self.w.test_hook.as_mut() else {
            return;
        };
        let (rename, log, home, bin) = (
            std::mem::take(&mut hook.rename),
            std::mem::take(&mut hook.action_log),
            std::mem::take(&mut hook.home),
            hook.bin_fake.take().is_some() || hook.bin_act.is_some(),
        );
        if log {
            self.open_action_log(ctx);
        }
        if home {
            self.enter_special(ctx, super::special::Location::Home);
        }
        if bin {
            self.enter_special(ctx, super::special::Location::RecycleBin);
        }
        if rename {
            ctx.ui.input.focus(&ctx.ui.tree, Some(ctx.ui.content), true);
            self.begin_rename(ctx);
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
