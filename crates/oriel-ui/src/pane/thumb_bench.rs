//! End-to-end thumbnail bench: injected-clock state machine plus UI wiring.
use super::thumbs::VisibleStats;
use super::*;
use std::path::PathBuf;

pub(crate) const TIMER_THUMB_BENCH: usize = 10;
const IDLE: Duration = Duration::from_millis(300);
const TIMEOUT: Duration = Duration::from_secs(15);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Open,
    Parent,
    Timeout,
}
enum Stage {
    Preparing {
        parent_presented: bool,
    },
    Idle {
        open: usize,
        until: Duration,
    },
    Opening {
        open: usize,
        nav: Duration,
        batch: Option<(u64, Duration)>,
    },
    Returning {
        since: Duration,
        requested: bool,
    },
    Done,
}
#[derive(Clone, Copy, Debug)]
struct Meta {
    client: [u32; 2],
    view: i64,
    class: u32,
}
struct Record {
    phase: &'static str,
    nav_ms: Option<f64>,
    batch_ms: Option<f64>,
    stats: VisibleStats,
    meta: Meta,
    timeout: bool,
}
pub(crate) struct Run {
    pub target: PathBuf,
    parent: PathBuf,
    stage: Stage,
    armed: bool,
}
impl Run {
    pub fn new(target: PathBuf, parent: PathBuf) -> Self {
        Self {
            target,
            parent,
            stage: Stage::Preparing {
                parent_presented: false,
            },
            armed: false,
        }
    }
    fn done(&self) -> bool {
        matches!(self.stage, Stage::Done)
    }
    fn parent_presented(&mut self, now: Duration) {
        match &mut self.stage {
            Stage::Preparing { parent_presented } => *parent_presented = true,
            Stage::Returning {
                requested: true, ..
            } => {
                self.stage = Stage::Idle {
                    open: 1,
                    until: now + IDLE,
                }
            }
            _ => {}
        }
    }
    fn poll(&mut self, now: Duration, ready: bool) -> Option<Action> {
        match self.stage {
            Stage::Preparing {
                parent_presented: true,
            } if ready => {
                self.stage = Stage::Idle {
                    open: 0,
                    until: now + IDLE,
                };
                None
            }
            Stage::Preparing { .. } if now >= TIMEOUT => Some(Action::Timeout),
            Stage::Idle { open, until } if now >= until => {
                self.stage = Stage::Opening {
                    open,
                    nav: now,
                    batch: None,
                };
                Some(Action::Open)
            }
            Stage::Opening { nav, .. } if now.saturating_sub(nav) >= TIMEOUT => {
                Some(Action::Timeout)
            }
            Stage::Returning { since, .. } if now.saturating_sub(since) >= TIMEOUT => {
                Some(Action::Timeout)
            }
            Stage::Returning {
                ref mut requested, ..
            } if !*requested => {
                *requested = true;
                Some(Action::Parent)
            }
            _ => None,
        }
    }
    pub fn batch(&mut self, now: Duration, generation: u64) {
        if let Stage::Opening { batch, .. } = &mut self.stage {
            if batch.is_none_or(|(g, _)| g != generation) {
                *batch = Some((generation, now));
            }
        }
    }
    fn record(&self, now: Duration, stats: VisibleStats, meta: Meta, timeout: bool) -> Record {
        let (open, nav, batch) = match self.stage {
            Stage::Opening { open, nav, batch } => (open, Some(nav), batch.map(|(_, t)| t)),
            Stage::Returning { .. } => (1, None, None),
            _ => (0, None, None),
        };
        let elapsed = |t: Duration| now.saturating_sub(t).as_secs_f64() * 1000.0;
        Record {
            phase: if open == 0 { "cold" } else { "warm-memory" },
            nav_ms: nav.map(elapsed),
            batch_ms: batch.map(elapsed),
            stats,
            meta,
            timeout,
        }
    }
    fn timeout_record(&mut self, now: Duration, stats: VisibleStats, meta: Meta) -> Record {
        let r = self.record(now, stats, meta, true);
        self.stage = Stage::Done;
        r
    }
    fn presented(
        &mut self,
        now: Duration,
        generation: u64,
        stats: VisibleStats,
        meta: Meta,
    ) -> Option<Record> {
        let Stage::Opening {
            open,
            nav,
            batch: Some((g, _)),
        } = self.stage
        else {
            return None;
        };
        if g != generation {
            return None;
        }
        let timeout = now.saturating_sub(nav) >= TIMEOUT;
        let r = self.record(now, stats, meta, timeout);
        self.stage = if timeout || open == 1 {
            Stage::Done
        } else {
            Stage::Returning {
                since: now,
                requested: false,
            }
        };
        Some(r)
    }
}
impl Pane<'_> {
    fn thumb_bench_meta(&self, ctx: &PaneContext<'_>) -> Meta {
        let client = ctx.ui.rects.get(ctx.ui.tree.root()).map_or([0, 0], |r| {
            [
                (r.right - r.left).max(0) as u32,
                (r.bottom - r.top).max(0) as u32,
            ]
        });
        Meta {
            client,
            view: self.s.views.mode.value(),
            class: self.s.model.thumbs.class.pixels(),
        }
    }
    fn emit_thumb_bench(&mut self, ctx: &mut PaneContext<'_>, now: Duration, r: Record) {
        let number = |v: Option<f64>| v.map_or_else(String::new, |v| format!("{v:.3}"));
        record_at(
            ctx.diag,
            "thumb_bench_ui",
            now,
            &[
                ("phase", r.phase),
                ("nav_to_ready_ms", &number(r.nav_ms)),
                ("batch_to_ready_ms", &number(r.batch_ms)),
                ("visible", &r.stats.visible.to_string()),
                ("bitmaps", &r.stats.bitmaps.to_string()),
                ("none", &r.stats.none.to_string()),
                ("sources", &r.stats.sources_json()),
                ("client_w", &r.meta.client[0].to_string()),
                ("client_h", &r.meta.client[1].to_string()),
                ("view", &r.meta.view.to_string()),
                ("class", &r.meta.class.to_string()),
                ("timeout", if r.timeout { "true" } else { "false" }),
            ],
        );
        if r.timeout {
            if let Ok(mut d) = ctx.diag.try_borrow_mut() {
                d.failure = Some("thumbnail UI benchmark timed out".into());
            }
        }
        if self.w.thumb_bench.as_ref().is_some_and(Run::done) {
            platform::kill_timer(ctx.hwnd, TIMER_THUMB_BENCH);
            post_close_forced(ctx.hwnd);
        }
    }
    pub(crate) fn thumb_bench_tick(&mut self, ctx: &mut PaneContext<'_>) {
        let now = ctx
            .diag
            .try_borrow()
            .map_or(Duration::ZERO, |d| d.clock.elapsed());
        let ready = self.w.thumbs.is_ready() && ctx.gpu_finished;
        let action = self.w.thumb_bench.as_mut().and_then(|b| b.poll(now, ready));
        match action {
            Some(Action::Open) => {
                if let Some(b) = &self.w.thumb_bench {
                    self.request_folder(ctx, b.target.clone(), None);
                }
            }
            Some(Action::Parent) => {
                if let Some(b) = &self.w.thumb_bench {
                    self.request_folder(ctx, b.parent.clone(), None);
                }
            }
            Some(Action::Timeout) => {
                let stats = self
                    .s
                    .model
                    .thumbs
                    .visible_stats(|p| ctx.g.bitmap_cached(p))
                    .1;
                let meta = self.thumb_bench_meta(ctx);
                if let Some(b) = &mut self.w.thumb_bench {
                    let r = b.timeout_record(now, stats, meta);
                    self.emit_thumb_bench(ctx, now, r);
                }
            }
            None => {}
        }
    }
    /// Only invoked after successful frame presentation, never from a drain.
    pub(crate) fn thumb_bench_frame(&mut self, ctx: &mut PaneContext<'_>, presented: Duration) {
        let Some(b) = &mut self.w.thumb_bench else {
            return;
        };
        if !b.armed {
            b.armed = true;
            if platform::set_timer(ctx.hwnd, TIMER_THUMB_BENCH, 10) == 0 {
                error(ctx.diag, "thumbnail UI bench timer failed");
                if let Ok(mut d) = ctx.diag.try_borrow_mut() {
                    d.failure = Some("thumbnail bench timer failed".into());
                }
                post_close_forced(ctx.hwnd);
                return;
            }
        }
        if !self.w.first_list_frame || self.s.navigation.loading.is_some() {
            return;
        }
        if self.s.navigation.current == b.parent && !self.s.model.load_error {
            b.parent_presented(presented);
        }
        if self.s.navigation.current != b.target || self.s.model.load_error {
            return;
        }
        let (ready, stats) = self
            .s
            .model
            .thumbs
            .visible_stats(|p| ctx.g.bitmap_cached(p));
        if !ready {
            return;
        }
        let meta = self.thumb_bench_meta(ctx);
        let generation = self.s.model.thumbs.generation;
        if let Some(r) = self
            .w
            .thumb_bench
            .as_mut()
            .and_then(|b| b.presented(presented, generation, stats, meta))
        {
            self.emit_thumb_bench(ctx, presented, r);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }
    fn run() -> Run {
        Run::new("D:/parent/photos".into(), "D:/parent".into())
    }
    fn meta() -> Meta {
        Meta {
            client: [1920, 1080],
            view: 3,
            class: 96,
        }
    }
    #[test]
    fn phase_order_waits_for_parent_readiness_idle_batch_and_present() {
        let mut b = run();
        assert_eq!(b.poll(ms(0), true), None);
        b.parent_presented(ms(0));
        assert_eq!(b.poll(ms(10), false), None);
        assert_eq!(b.poll(ms(10), true), None);
        assert_eq!(b.poll(ms(309), true), None);
        assert_eq!(b.poll(ms(310), true), Some(Action::Open));
        assert!(b
            .presented(ms(311), 9, VisibleStats::default(), meta())
            .is_none());
        b.batch(ms(315), 9);
        let stats = VisibleStats {
            visible: 3,
            bitmaps: 2,
            none: 1,
            sources: [1, 1, 0, 0, 0, 0, 1],
        };
        let r = b.presented(ms(320), 9, stats.clone(), meta()).unwrap();
        assert_eq!(r.phase, "cold");
        assert_eq!(r.nav_ms, Some(10.0));
        assert_eq!(r.batch_ms, Some(5.0));
        assert!(!r.timeout);
        assert_eq!(r.stats, stats);
        assert_eq!(r.meta.client, [1920, 1080]);
        assert_eq!((r.meta.view, r.meta.class), (3, 96));
        b.parent_presented(ms(320));
        assert_eq!(b.poll(ms(321), true), Some(Action::Parent));
        b.parent_presented(ms(330));
        assert_eq!(b.poll(ms(629), true), None);
        assert_eq!(b.poll(ms(630), true), Some(Action::Open));
        b.batch(ms(631), 11);
        let r = b.presented(ms(640), 11, stats, meta()).unwrap();
        assert_eq!(r.phase, "warm-memory");
        assert!(b.done());
    }
    #[test]
    fn timeouts_emit_partial_fields_and_stale_generations_cannot_finish() {
        let mut b = run();
        b.parent_presented(ms(0));
        b.poll(ms(0), true);
        b.poll(ms(300), true);
        b.batch(ms(301), 4);
        assert!(b
            .presented(ms(302), 3, VisibleStats::default(), meta())
            .is_none());
        assert_eq!(b.poll(ms(15299), true), None);
        assert_eq!(b.poll(ms(15300), true), Some(Action::Timeout));
        let r = b.timeout_record(
            ms(15300),
            VisibleStats {
                visible: 2,
                ..Default::default()
            },
            meta(),
        );
        assert!(r.timeout);
        assert_eq!(r.phase, "cold");
        assert_eq!(r.nav_ms, Some(15000.0));
        assert_eq!(r.batch_ms, Some(14999.0));
        assert_eq!(r.stats.visible, 2);
        assert!(b.done());
        let mut b = run();
        assert_eq!(b.poll(ms(15000), false), Some(Action::Timeout));
        let r = b.timeout_record(ms(15000), Default::default(), meta());
        assert_eq!(r.batch_ms, None);
        assert_eq!(r.nav_ms, None);
    }
    #[test]
    fn empty_visible_set_finishes_and_late_present_is_a_timeout() {
        let mut b = run();
        b.parent_presented(ms(0));
        b.poll(ms(0), true);
        b.poll(ms(300), true);
        b.batch(ms(301), 8);
        assert!(b
            .presented(ms(302), 8, Default::default(), meta())
            .is_some());
        let mut b = run();
        b.parent_presented(ms(0));
        b.poll(ms(0), true);
        b.poll(ms(300), true);
        b.batch(ms(301), 8);
        assert!(
            b.presented(ms(15300), 8, Default::default(), meta())
                .unwrap()
                .timeout
        );
        assert!(b.done());
    }
}
