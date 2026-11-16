//! Window-bound loader wake-up and locale formatting. WM_APP+8 = folder results,
//! WM_APP+9 = one bench frame, TIMER 2 = smooth scroll, TIMER 3 = software bench.
use super::*;
use oriel_fs::{FolderLoader, LoadResult};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicIsize, Ordering},
        mpsc, Arc,
    },
};
use windows::Win32::{Foundation::*, UI::WindowsAndMessaging::*};

pub const WM_LOADED: u32 = WM_APP + 8;
pub const WM_BENCH: u32 = WM_APP + 9;
pub const TIMER_SCROLL: usize = 2;
pub const TIMER_BENCH: usize = 3;
pub const TIMER_GPU_CAP: usize = 4;

#[derive(Clone)]
pub struct Wake {
    pub window: Arc<AtomicIsize>,
    posted: Arc<AtomicBool>,
}
impl Default for Wake {
    fn default() -> Self {
        Self {
            window: Arc::new(AtomicIsize::new(0)),
            posted: Arc::new(AtomicBool::new(false)),
        }
    }
}
impl Wake {
    pub fn post(&self) {
        let hwnd = self.window.load(Ordering::Acquire);
        if hwnd == 0 || self.posted.swap(true, Ordering::AcqRel) {
            return;
        }
        // SAFETY: payload-free asynchronous wake, never an HWND/COM owner. Failed
        // posts reset the flag; UI also drains once after publishing the slot.
        if platform::post(HWND(hwnd as *mut _), WM_LOADED).is_err() {
            self.posted.store(false, Ordering::Release);
        }
    }
    fn clear(&self) {
        self.posted.store(false, Ordering::Release);
    }
}
pub struct StartupLoad {
    pub loader: FolderLoader,
    pub results: mpsc::Receiver<LoadResult>,
    pub wake: Wake,
    pub generation: u64,
    pub path: PathBuf,
    pub initial_error: Option<String>,
    /// Set when `path` came from settings: a failed load falls back to this.
    pub fallback: Option<PathBuf>,
}
impl StartupLoad {
    pub(crate) fn drain(&self) -> impl Iterator<Item = LoadResult> + '_ {
        self.wake.clear();
        self.results
            .try_iter()
            .filter(|r| r.generation == self.generation)
    }
}

pub(crate) use crate::window::platform::{date, decimal, separator, strings, working_set};

impl Pane {
    pub(crate) fn poll_folder(&mut self, ctx: &mut PaneContext<'_>) {
        if let Some(message) = self.load.initial_error.take() {
            error(ctx.diag, &message);
            self.model.set_error(message);
            *ctx.dirty = true;
        }
        let results: Vec<_> = self.load.drain().collect();
        for result in results {
            match result.listing {
                Ok(listing) => {
                    self.accept_listing(ctx, result.path, listing, result.from_cache);
                }
                Err(error) => {
                    crate::window::error(ctx.diag, &format!("folder load: {error}"));
                    record(ctx.diag, "folder_load_failed", &[]);
                    if let Some(fallback) = self.load.fallback.take() {
                        // The remembered last folder is gone: open the profile instead.
                        if fallback == result.path {
                            self.accept_error(ctx, result.path, error);
                        } else {
                            if self.location == special::Location::Folder {
                                self.request_folder(ctx, fallback, None);
                            } else if self.navigation.begin(fallback.clone(), None) {
                                // Restore a missing remembered folder underneath
                                // the special page; never leave it or flash a folder.
                                self.load_requested(ctx, fallback, false);
                            }
                        }
                    } else {
                        self.accept_error(ctx, result.path, error);
                    }
                }
            }
            *ctx.dirty = true;
        }
        self.apply_pending_select(ctx);
    }
    pub(crate) fn prepare_details(&mut self, ctx: &mut PaneContext<'_>) -> bool {
        // A result can arrive between HWND publication and this paint. Shape
        // ready rows before starting the GPU worker and loading its driver DLLs.
        self.poll_folder(ctx);
        if self.location != special::Location::Folder {
            return self.prepare_special(ctx);
        }
        if self.marquee_pending()
            && (self.marquee.model_changed(self.interaction_model())
                || self.marquee_cancel_generation != ctx.ui.input.cancel_generation)
        {
            self.finish_marquee(ctx);
        }
        if self.model.listing.is_none() && !self.model.load_error && !self.model.panel.loading {
            return false;
        }
        if ctx.text.is_none() {
            record(ctx.diag, "list_text_start", &[]);
            match oriel_render::TextEngine::new_traced(|phase| record(ctx.diag, phase, &[])) {
                Ok(text) => *ctx.text = Some(text),
                Err(e) => {
                    error(ctx.diag, &format!("list DirectWrite: {e}"));
                    return false;
                }
            }
            record(ctx.diag, "list_text_engine_ready", &[]);
        }
        // Planning and drawing must see the same current grid and clamped scroll
        // offset, including diff-sync after a directory shrinks substantially.
        self.views.active_mut().refresh(&self.model);
        self.prepare_rename(ctx);
        self.request_folder_sizes();
        self.prepare_miller(ctx);
        self.prepare_shell(ctx);
        self.prepare_thumbs(ctx);
        if let Some(text) = &*ctx.text {
            let model = &self.model;
            if let Err(e) = self
                .views
                .active_mut()
                .prepare(model, text, &date, &self.separator)
            {
                error(ctx.diag, &format!("list text layout: {e}"));
                return false;
            }
            if self.views.details.take_prefs_dirty() {
                self.views.details.prefs().borrow().prefs.save(ctx.settings);
            }
            let scale = ctx.g.dpi().max(96.0) / 96.0;
            let body = self.views.active().body().map(|v| v / scale);
            let count = self.model.indices.len();
            let strings = self.model.strings;
            if let Err(e) = self
                .model
                .panel
                .prepare(text, body, count, strings, ctx.first_frame)
            {
                error(ctx.diag, &format!("state panel: {e}"));
            }
            if let Err(e) = self.menu.prepare(text, strings) {
                error(ctx.diag, &format!("view menu: {e}"));
            }
            self.prepare_filter_bar(text);
            if let Err(e) = self.log_page.prepare(text, strings) {
                error(ctx.diag, &format!("action log page: {e}"));
            }
        }
        self.prepare_status(ctx);
        if !self.first_list_frame {
            record(ctx.diag, "list_layouts_ready", &[]);
        }
        self.model.listing.is_some() || self.model.load_error
    }
    pub(crate) fn list_frame_finished(
        &mut self,
        ctx: &mut PaneContext<'_>,
        drawable: bool,
        presented: std::time::Duration,
    ) {
        self.thumbs_presented(ctx);
        if drawable && !self.first_list_frame {
            self.first_list_frame = true;
            self.schedule_watch(ctx);
            // ShellNew scan ~2 s later (never before this frame).
            self.arm_prewarm(ctx);
            if self.model.listing.is_some() {
                record_at(
                    ctx.diag,
                    "first_list_frame",
                    presented,
                    &[("entries", &self.model.indices.len().to_string())],
                );
                match working_set() {
                    Ok(bytes) => record(ctx.diag, "working_set", &[("bytes", &bytes.to_string())]),
                    Err(e) => error(ctx.diag, &format!("working set: {e}")),
                }
            } else {
                record(ctx.diag, "load_error_shown", &[]);
            }
            if self.model.load_error && self.bench.is_some() {
                post_close(ctx.hwnd);
            }
        }
    }
    pub(crate) fn finish_benches(
        &mut self,
        ctx: &mut PaneContext<'_>,
        drawable: bool,
        sample: crate::pane::bench::Sample,
        start: std::time::Instant,
        presented: std::time::Duration,
    ) {
        self.thumb_bench_frame(ctx, presented);
        self.nav_frame(ctx, presented);
        if !drawable || !ctx.gpu_finished || self.bench.is_none() {
            return;
        }
        let mode = if !ctx.g.is_gpu() {
            "software"
        } else if ctx.g.adapter_luid == [0, 0] {
            "warp"
        } else {
            "gpu"
        };
        let mut completed = false;
        #[cfg(not(feature = "release"))]
        let bin_pending = self
            .test_hook
            .as_ref()
            .is_some_and(|h| h.bin_fake.is_some());
        #[cfg(feature = "release")]
        let bin_pending = false;
        if self.model.tree.loading()
            || bin_pending
            || (self.location == special::Location::RecycleBin && !self.recycle.loaded)
        {
            return;
        }
        let rows = (
            self.model.indices.len(),
            self.model.groups.len(),
            self.model.depths.iter().filter(|&&d| d > 0).count(),
        );
        if let Some(bench) = &mut self.bench {
            if !bench.started {
                bench.started = true;
                record(
                    ctx.diag,
                    "scroll_bench_started",
                    &[
                        ("mode", mode),
                        ("rows", &rows.0.to_string()),
                        ("groups", &rows.1.to_string()),
                        ("nested", &rows.2.to_string()),
                    ],
                );
            }
            if std::mem::take(&mut self.bench_frame) {
                if let Some(report) = bench.sample(sample, start) {
                    // Emit attribution after sampling is complete, so file flushes
                    // cannot create additional misses inside the measured run.
                    for missed in &report.misses {
                        record(
                            ctx.diag,
                            "scroll_bench_missed",
                            &[
                                ("frame", &missed.frame.to_string()),
                                ("interval_ms", &format!("{:.3}", missed.interval_ms)),
                                (
                                    "previous_cpu_ms",
                                    &format!("{:.3}", missed.previous.cpu.as_secs_f64() * 1000.0),
                                ),
                                (
                                    "previous_prepare_ms",
                                    &format!(
                                        "{:.3}",
                                        missed.previous.prepare.as_secs_f64() * 1000.0
                                    ),
                                ),
                                (
                                    "previous_draw_ms",
                                    &format!("{:.3}", missed.previous.draw.as_secs_f64() * 1000.0),
                                ),
                                (
                                    "cpu_ms",
                                    &format!("{:.3}", missed.current.cpu.as_secs_f64() * 1000.0),
                                ),
                                (
                                    "prepare_ms",
                                    &format!(
                                        "{:.3}",
                                        missed.current.prepare.as_secs_f64() * 1000.0
                                    ),
                                ),
                                (
                                    "draw_ms",
                                    &format!("{:.3}", missed.current.draw.as_secs_f64() * 1000.0),
                                ),
                                (
                                    "layouts_created",
                                    &missed.current.layouts_created.to_string(),
                                ),
                            ],
                        );
                    }
                    record(
                        ctx.diag,
                        "scroll_bench",
                        &[
                            ("frames", &report.frames.to_string()),
                            ("p50_ms", &format!("{:.3}", report.p50)),
                            ("p99_ms", &format!("{:.3}", report.p99)),
                            ("max_ms", &format!("{:.3}", report.max)),
                            ("missed", &report.missed.to_string()),
                            ("mode", mode),
                            ("view", &self.views.mode.value().to_string()),
                            ("speed_dip_per_s", &bench.speed.to_string()),
                            ("refresh_ms", &format!("{:.3}", report.refresh_ms)),
                            ("prepare_p99_ms", &format!("{:.3}", report.prepare_p99)),
                            ("draw_p99_ms", &format!("{:.3}", report.draw_p99)),
                            (
                                "max_layouts_created",
                                &report.max_layouts_created.to_string(),
                            ),
                            ("missed_tiny_cpu", &report.missed_tiny_cpu.to_string()),
                            (
                                "missed_prior_over_refresh",
                                &report.missed_prior_over_refresh.to_string(),
                            ),
                        ],
                    );
                    completed = true;
                }
            }
        }
        if completed {
            self.bench = None;
            // SAFETY: stop only this window's benchmark timer; normal close path.
            platform::kill_timer(ctx.hwnd, TIMER_BENCH);
            post_close(ctx.hwnd);
        } else {
            // SAFETY: GPU Present paces posted frames. Software has no vsync wait,
            // so a window timer supplies its measured fallback frame cadence.
            if ctx.g.is_gpu() {
                let _ = platform::post(ctx.hwnd, WM_BENCH);
            } else {
                platform::set_timer(ctx.hwnd, TIMER_BENCH, 16);
            }
        }
    }
    /// A scroll animation or the bench is producing frames on its own schedule.
    pub(crate) fn frame_driven(&self) -> bool {
        self.bench.as_ref().is_some_and(|b| b.started) || self.views.active().animating()
    }
    pub(crate) fn bench_tick(&mut self, ctx: &mut PaneContext<'_>) {
        if let Some(bench) = &self.bench {
            if !bench.started || self.bench_frame {
                return;
            }
            if bench.warmed() {
                let step = bench.step_dip();
                if self.location == special::Location::RecycleBin {
                    self.recycle.bench_scroll(step);
                } else {
                    let model = &self.model;
                    self.views.active_mut().bench_scroll(model, step);
                }
            }
            self.bench_frame = true;
            *ctx.dirty = true;
        }
    }
    pub(crate) fn wheel(
        &mut self,
        ctx: &mut PaneContext<'_>,
        delta: i16,
        horizontal: bool,
        ctrl: bool,
        point: Option<POINT>,
    ) {
        if self.overlay_wheel(ctx, point, delta) {
            return;
        }
        self.finish_rename(ctx, false, false);
        if self.menu.is_open() {
            self.menu.close();
            *ctx.dirty = true;
        }
        if self.log_page.open {
            if !ctrl && !horizontal {
                self.log_page_wheel(ctx, delta);
            }
            return;
        }
        if special::wheel_inert(self.location, self.log_page.open, ctrl) {
            return;
        }
        if self.location != special::Location::Folder {
            if self.location == special::Location::Home && !horizontal {
                let dirty = self.home_page.wheel(delta, platform::wheel_lines());
                self.sync_home_timer(ctx);
                ctx.changed(dirty);
            } else if self.location == special::Location::RecycleBin && !horizontal {
                self.bin_wheel(ctx, delta);
            }
            return;
        }
        if ctrl && !horizontal {
            // Ctrl+wheel steps the view mode (03 §15.3), one step per message.
            if delta != 0 {
                self.ctrl_wheel(ctx, delta > 0);
            }
            return;
        }
        let lines = platform::wheel_lines();
        let now = ctx
            .diag
            .try_borrow()
            .map_or(0.0, |d| d.clock.elapsed().as_secs_f64() * 1000.0);
        let model = &self.model;
        if self.views.mode == crate::views::ViewMode::MillerColumns {
            let view = &mut self.views.miller;
            let index = point
                .and_then(|p| view.column_at([p.x as f32, p.y as f32]))
                .unwrap_or(view.active_index());
            view.wheel_at(model, index, delta, horizontal, lines, now);
        } else {
            self.views
                .active_mut()
                .wheel(model, delta, horizontal, lines, now);
        }
        // SAFETY: only exists while a short scroll animation is in progress.
        platform::set_timer(ctx.hwnd, TIMER_SCROLL, 10);
    }
    pub(crate) fn scroll_tick(&mut self, ctx: &mut PaneContext<'_>) {
        let now = ctx
            .diag
            .try_borrow()
            .map_or(0.0, |d| d.clock.elapsed().as_secs_f64() * 1000.0);
        let active = self.views.active_mut().tick(now);
        if self.marquee.phase() == crate::views::marquee::Phase::Active {
            self.move_marquee(ctx, self.marquee.pointer);
        }
        if !active {
            // SAFETY: animation is complete; idle returns to blocking GetMessage.
            platform::kill_timer(ctx.hwnd, TIMER_SCROLL);
        }
        *ctx.dirty = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn result_before_hwnd_publication_is_drained_and_stale_generations_are_dropped() {
        let (tx, rx) = mpsc::channel();
        let wake = Wake::default();
        for generation in [1, 2] {
            tx.send(LoadResult {
                generation,
                path: PathBuf::new(),
                listing: Err(oriel_fs::FsError::from_win32(2, false)),
                from_cache: false,
            })
            .unwrap();
            wake.post();
        }
        let loader = FolderLoader::new(|_| {}).unwrap();
        let load = StartupLoad {
            loader,
            results: rx,
            wake,
            generation: 2,
            path: PathBuf::new(),
            initial_error: None,
            fallback: None,
        };
        let received: Vec<_> = load.drain().map(|r| r.generation).collect();
        assert_eq!(received, [2]);
        assert!(!load.wake.posted.load(Ordering::Acquire));
    }
    #[test]
    fn locale_date_handles_invalid_values_and_produces_short_date_and_time() {
        assert_eq!(date(0), "");
        // 2024-01-01 UTC. Check shape via the same locale's nonempty components,
        // not a particular machine's separator, date order or 12/24 hour setting.
        assert!(!date(133_485_408_000_000_000).is_empty());
        assert!(working_set().unwrap() > 0);
    }
}
