//! Dev held-Down benchmark. Timers 31 (keys) and 32 (frames) are window-wide.
use super::*;
use crate::{
    pane::bench::{FrameSamples, Sample},
    workspace::PaneId,
};
use oriel_core::cli::HoldBench;
use std::time::Instant;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_DOWN;

pub(super) const TIMER_KEYS: usize = 31;
pub(super) const TIMER_FRAMES: usize = 32;
pub(super) const FRAME_WAKE: usize = 1; // WPARAM for the shared WM_BENCH message.
const SETTLE_MS: u32 = 1000;
const AFTER_MS: u32 = 600;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Loading,
    Settling,
    Holding,
    After(PaneId),
}

#[derive(Default)]
struct PreviewEvents {
    during: usize,
    after: usize,
    last_after: Option<(PaneId, u64)>,
    ready: Option<(String, String)>,
}

impl PreviewEvents {
    fn request(&mut self, phase: Phase, pane: PaneId, generation: u64) {
        match phase {
            Phase::Loading | Phase::Settling => (),
            Phase::Holding => self.during += 1,
            Phase::After(final_pane) => {
                self.after += 1;
                if pane == final_pane {
                    self.last_after = Some((pane, generation));
                    self.ready = None;
                }
            }
        }
    }

    fn ready(&mut self, pane: PaneId, generation: u64, kind: &str, ms: &str) {
        if self.last_after == Some((pane, generation)) {
            self.ready = Some((kind.into(), ms.into()));
        }
    }
}

pub(super) struct Run {
    config: HoldBench,
    steps: usize,
    phase: Phase,
    frames: FrameSamples,
    frame_posted: bool,
    final_frame_pending: bool,
    final_selected_index: Option<usize>,
    preview: PreviewEvents,
}

impl Run {
    pub(super) fn new(config: HoldBench) -> Self {
        Self {
            config,
            steps: 0,
            phase: Phase::Loading,
            frames: FrameSamples::new(0),
            frame_posted: false,
            final_frame_pending: false,
            final_selected_index: None,
            preview: PreviewEvents::default(),
        }
    }

    pub(super) fn preview_request(&mut self, pane: PaneId, generation: u64) {
        self.preview.request(self.phase, pane, generation);
    }

    pub(super) fn preview_ready(&mut self, pane: PaneId, generation: u64, kind: &str, ms: &str) {
        self.preview.ready(pane, generation, kind, ms);
    }

    pub(super) fn driving_frames(&self) -> bool {
        matches!(self.phase, Phase::Settling | Phase::Holding)
    }

    fn frame(&mut self, sample: Sample, start: Instant) {
        match self.phase {
            Phase::Loading => (),
            Phase::Settling => self.frames.warmup(sample, start),
            Phase::Holding => self.frames.sample(sample, start),
            // Include the redraw triggered by the last Down, then stop sampling
            // while the final preview debounces and paints.
            Phase::After(_) if std::mem::take(&mut self.final_frame_pending) => {
                self.frames.sample(sample, start);
            }
            Phase::After(_) => (),
        }
    }

    fn report(&mut self, diag: &SharedDiagnostics) {
        let frame = self.frames.report();
        let (mf_started, _, media_engines) = preview::media_engine::diagnostics();
        let (kind, ready_ms) = self
            .preview
            .ready
            .as_ref()
            .map_or(("", ""), |(kind, ms)| (kind.as_str(), ms.as_str()));
        record(
            diag,
            "hold_bench",
            &[
                ("steps", &self.steps.to_string()),
                ("frames", &frame.frames.to_string()),
                ("p50_ms", &format!("{:.3}", frame.p50)),
                ("p99_ms", &format!("{:.3}", frame.p99)),
                ("max_ms", &format!("{:.3}", frame.max)),
                ("prepare_p99_ms", &format!("{:.3}", frame.prepare_p99)),
                ("draw_p99_ms", &format!("{:.3}", frame.draw_p99)),
                ("missed", &frame.missed.to_string()),
                (
                    "preview_requests_during_hold",
                    &self.preview.during.to_string(),
                ),
                ("preview_requests_after", &self.preview.after.to_string()),
                ("preview_mf_started", &mf_started.to_string()),
                ("preview_media_engines_created", &media_engines.to_string()),
                ("preview_ready_type", kind),
                ("preview_ready_ms", ready_ms),
                (
                    "final_selected_index",
                    &self
                        .final_selected_index
                        .map_or_else(String::new, |i| i.to_string()),
                ),
            ],
        );
    }
}

impl App {
    pub(super) fn hold_frame(&mut self, drawable: bool, sample: Sample, start: Instant) {
        let Some(bench) = &mut self.hold_bench else {
            return;
        };
        if bench.phase != Phase::Loading {
            bench.frame(sample, start);
            if self.g.is_gpu() && bench.driving_frames() && !bench.frame_posted {
                bench.frame_posted =
                    platform::post_with(self.hwnd, browse::WM_BENCH, FRAME_WAKE).is_ok();
            }
            return;
        }
        let pane = self.win.active();
        if pane.model.load_error || pane.location != crate::pane::special::Location::Folder {
            self.fail_hold_bench("could not load the benchmark folder");
        } else if drawable
            && self.gpu_finished
            && !pane.model.panel.loading
            && !pane.model.tree.loading()
        {
            self.start_hold_bench();
        }
    }

    fn start_hold_bench(&mut self) {
        let selected = self.with_pane(|p, ctx| p.hold_select_first(ctx));
        if !selected {
            self.fail_hold_bench("benchmark folder has no selectable entries");
            return;
        }
        if let Some(bench) = &mut self.hold_bench {
            bench.phase = Phase::Settling;
        }
        // Present paces GPU frames. Software uses the scroll bench's 16 ms timer.
        if platform::set_timer(self.hwnd, TIMER_KEYS, SETTLE_MS) == 0
            || (!self.g.is_gpu() && platform::set_timer(self.hwnd, TIMER_FRAMES, 16) == 0)
        {
            self.fail_hold_bench("could not start the hold benchmark timers");
        }
    }

    fn fail_hold_bench(&mut self, message: &str) {
        error(&self.diag, message);
        self.close_hold_bench();
    }

    pub(super) fn abort_hold_on_render_error(&mut self) {
        if self.hold_bench.is_some() {
            self.fail_hold_bench("hold benchmark interrupted by a render failure");
        }
    }

    fn close_hold_bench(&mut self) {
        self.hold_bench = None;
        platform::kill_timer(self.hwnd, TIMER_KEYS);
        platform::kill_timer(self.hwnd, TIMER_FRAMES);
        // Use the normal WM_CLOSE teardown, with close-to-tray suppressed.
        let _ = platform::post_with(self.hwnd, WM_CLOSE, CLOSE_FORCED);
    }

    fn hold_next_key(&mut self) -> Option<bool> {
        let bench = self.hold_bench.as_mut()?;
        match bench.phase {
            Phase::Loading => return None,
            Phase::Settling => {
                if !bench.frames.warmed() {
                    return None;
                }
                bench.frames.reset_interval();
                bench.phase = Phase::Holding;
            }
            Phase::Holding => (),
            Phase::After(_) => {
                bench.report(&self.diag);
                self.close_hold_bench();
                return None;
            }
        }
        bench.steps += 1;
        let last = bench.steps == bench.config.steps;
        if last {
            bench.phase = Phase::After(self.win.panes.active_id());
            bench.final_frame_pending = true;
            platform::kill_timer(self.hwnd, TIMER_FRAMES);
        }
        let period = if last {
            AFTER_MS
        } else {
            bench.config.interval_ms
        };
        if (bench.steps == 1 || last) && platform::set_timer(self.hwnd, TIMER_KEYS, period) == 0 {
            self.fail_hold_bench("could not rearm the hold benchmark key timer");
            return None;
        }
        Some(last)
    }
}

pub(super) fn frame_tick(hwnd: HWND) {
    if with_app(|a| a.hold_bench.as_ref().is_some_and(Run::driving_frames)) != Some(true) {
        return;
    }
    // A continuous stream of posted frames can starve low-priority WM_TIMER.
    // Give one due timer a turn before drawing, without holding an App borrow.
    let mut msg = MSG::default();
    // SAFETY: stack MSG and this thread's window. Re-post WM_QUIT if Win32
    // returns it despite the timer filter, so the main loop still sees it.
    unsafe {
        if PeekMessageW(&mut msg, hwnd, WM_TIMER, WM_TIMER, PM_REMOVE).as_bool() {
            if msg.message == WM_QUIT {
                PostQuitMessage(msg.wParam.0 as i32);
                return;
            }
            DispatchMessageW(&msg);
        }
    }
    with_app(|app| {
        if let Some(bench) = &mut app.hold_bench {
            bench.frame_posted = false;
            app.dirty |= bench.driving_frames();
        }
    });
}

pub(super) fn key_tick(hwnd: HWND) {
    let Some(Some(last)) = with_app(App::hold_next_key) else {
        return;
    };
    // The WM_KEYDOWN arm uses this same dispatcher. Call it with the App
    // borrow released, on this UI thread, without injecting system input.
    let handled = handle_key(hwnd, WM_KEYDOWN, WPARAM(usize::from(VK_DOWN.0)), LPARAM(1));
    with_app(|app| {
        if !handled {
            app.fail_hold_bench("hold benchmark Down was not handled by the window");
        } else if last {
            let index = app.with_pane(|p, _| p.hold_selected_index());
            if let Some(bench) = &mut app.hold_bench {
                bench.final_selected_index = index;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_events_exclude_settle_and_pair_the_last_final_pane_request() {
        let mut events = PreviewEvents::default();
        let pane = PaneId(1);
        let other = PaneId(2);
        events.request(Phase::Settling, pane, 1);
        events.ready(pane, 1, "Text", "2.0");
        assert_eq!((events.during, events.after, &events.ready), (0, 0, &None));

        events.request(Phase::Holding, pane, 2);
        events.request(Phase::After(pane), pane, 3);
        events.ready(pane, 3, "Text", "3.0");
        events.request(Phase::After(pane), pane, 4);
        events.request(Phase::After(pane), other, 4);
        events.ready(pane, 3, "Text", "3.0");
        events.ready(other, 4, "Text", "4.0");
        assert_eq!((events.during, events.after, &events.ready), (1, 3, &None));
        events.ready(pane, 4, "Image", "5.0");
        assert_eq!(events.ready, Some(("Image".into(), "5.0".into())));
    }

    #[test]
    fn frames_exclude_warmup_and_preview_wait_and_include_last_down_redraw() {
        let mut run = Run::new(HoldBench {
            steps: 2,
            interval_ms: 33,
        });
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let sample = |ms| Sample {
            cpu: Duration::from_millis(ms),
            ..Default::default()
        };
        run.phase = Phase::Settling;
        for i in 0..33 {
            run.frame(sample(99), at(i * 10));
        }
        assert!(run.frames.warmed());
        run.frames.reset_interval();
        run.phase = Phase::Holding;
        run.frame(sample(1), at(1000));
        run.phase = Phase::After(PaneId(1));
        run.final_frame_pending = true;
        run.frame(sample(4), at(1033));
        run.frame(sample(99), at(1500));

        let report = run.frames.report();
        assert_eq!(report.frames, 2);
        assert_eq!(report.p50, 1.0);
        assert_eq!(report.p99, 4.0);
        assert_eq!(report.missed, 1);
    }
}
