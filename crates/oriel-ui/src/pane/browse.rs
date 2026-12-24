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

/// Folder-loader wake of one pane (`WPARAM` = pane id, coalesced per pane).
#[derive(Clone)]
pub struct Wake {
    pub window: Arc<AtomicIsize>,
    /// The pane whose loader this is (0 until the pane exists; shared by clones
    /// so the loader callback created before the window sees it).
    pane: Arc<std::sync::atomic::AtomicU32>,
    posted: Arc<AtomicBool>,
}
impl Default for Wake {
    fn default() -> Self {
        Self::for_window(Arc::new(AtomicIsize::new(0)))
    }
}
impl Wake {
    /// New tabs share the HWND lifetime slot, but own their pane/coalescing ids.
    pub(crate) fn for_window(window: Arc<AtomicIsize>) -> Self {
        Self {
            window,
            pane: Arc::default(),
            posted: Arc::new(AtomicBool::new(false)),
        }
    }
    /// Names the pane before the window slot is published (no post can precede it).
    pub fn set_pane(&self, pane: crate::workspace::PaneId) {
        self.pane.store(pane.0, Ordering::Release);
    }
    pub fn post(&self) {
        let hwnd = self.window.load(Ordering::Acquire);
        if hwnd == 0 || self.posted.swap(true, Ordering::AcqRel) {
            return;
        }
        // Payload-free asynchronous wake, never an HWND/COM owner. Failed posts
        // reset the flag; UI also drains once after publishing the slot.
        if platform::post_with(
            HWND(hwnd as *mut _),
            WM_LOADED,
            self.pane.load(Ordering::Acquire) as usize,
        )
        .is_err()
        {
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

impl PaneState {
    pub(crate) fn take_session_failure(&mut self) -> Option<special::Location> {
        if self.session_load.take() != Some(self.load.generation) {
            return None;
        }
        self.load.generation = 0;
        self.navigation.fail();
        Some(special::Location::Home)
    }
}

#[cfg(test)]
mod startup_tests {
    use super::*;
    #[test]
    fn missing_startup_folder_falls_back_to_home_only_for_the_requested_load() {
        let wake = Wake::default();
        let (tx, results) = mpsc::channel();
        let loader = FolderLoader::new(move |result| {
            let _ = tx.send(result);
        })
        .unwrap();
        let load = StartupLoad {
            loader,
            results,
            wake,
            generation: 7,
            path: "D:\\missing-m97-folder".into(),
            initial_error: None,
            fallback: None,
        };
        let mut pane = PaneState::new(
            crate::workspace::PaneId(1),
            None,
            &Settings::default(),
            load,
            Arc::default(),
        );
        pane.session_load = Some(7);
        assert_eq!(pane.take_session_failure(), Some(special::Location::Home));
        assert_eq!(pane.load.generation, 0);
        assert_eq!(pane.take_session_failure(), None);
    }
}

impl Pane<'_> {
    pub(crate) fn restore_home_if_needed(
        &mut self,
        ctx: &mut PaneContext<'_>,
        reason: &'static str,
    ) -> bool {
        let Some(location) = self.s.take_session_failure() else {
            return false;
        };
        self.finish_loading(ctx);
        if self.s.visible {
            self.enter_special(ctx, location);
        } else {
            // Hidden results must not update the visible pane's focus/controls.
            // Home's worker starts in prepare_special when this tab is shown.
            self.s.location = location;
        }
        self.w.session_fallbacks.push((self.s.id, reason));
        #[cfg(not(feature = "release"))]
        self.apply_test_hook(ctx);
        true
    }

    pub(crate) fn poll_folder(&mut self, ctx: &mut PaneContext<'_>) {
        if let Some(message) = self.s.load.initial_error.take() {
            error(ctx.diag, &message);
            if !self.restore_home_if_needed(ctx, "invalid_path") {
                self.s.model.set_error(message);
            }
            *ctx.dirty = true;
        }
        let results: Vec<_> = self.s.load.drain().collect();
        for result in results {
            // A new tab and cold start have no history yet. For UNC the worker
            // decides whether the initial path is a file or a directory.
            if self.s.navigation.entries().is_empty() {
                if let Some(archive) = oriel_core::location::archive_location(&result.path) {
                    let file = std::path::Path::new(archive.uri_prefix());
                    if archive.inner().is_empty()
                        && (self.s.load.path == result.path || self.s.load.path == file)
                    {
                        super::shell::note_recent_file(ctx.store, file);
                    }
                }
            }
            // Only the current generation reaches drain(). ZIP address probing can
            // resolve a different identity than the address originally submitted.
            if self.s.address.pending_path.is_some()
                && self.s.address.pending_path == self.s.navigation.loading
            {
                self.s.navigation.resolve_address(&result.path);
                self.s.address.pending_path = Some(result.path.clone());
            }
            match result.listing {
                Ok(listing) => {
                    self.accept_listing(ctx, result.path, listing, result.from_cache);
                }
                Err(error) => {
                    if self.s.address.pending_path.as_ref() != Some(&result.path) {
                        crate::window::error(ctx.diag, &format!("folder load: {error}"));
                    }
                    record(ctx.diag, "folder_load_failed", &[]);
                    if error.kind == oriel_fs::ErrorKind::ArchiveEncrypted {
                        self.s.load.fallback = None;
                        self.accept_error(ctx, result.path, error);
                    } else if let Some(fallback) = self.s.load.fallback.take() {
                        // The remembered last folder is gone: open the profile instead.
                        if fallback == result.path {
                            self.accept_error(ctx, result.path, error);
                        } else {
                            if self.s.location == special::Location::Folder {
                                self.request_folder(ctx, fallback, None);
                            } else if self.s.navigation.begin(fallback.clone(), None) {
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
        if self.s.log_page.open {
            self.prepare_action_log(ctx);
            return false;
        }
        // A result can arrive between HWND publication and this paint. Shape
        // ready rows before starting the GPU worker and loading its driver DLLs.
        self.poll_folder(ctx);
        if self.s.location != special::Location::Folder {
            return self.prepare_special(ctx);
        }
        if self.marquee_pending()
            && (self.s.marquee.model_changed(self.interaction_model())
                || self.s.marquee_cancel_generation != ctx.ui.input.cancel_generation)
        {
            self.finish_marquee(ctx);
        }
        if self.s.model.listing.is_none() && !self.s.model.load_error && !self.s.model.panel.loading
        {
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
        self.s.views.active_mut().refresh(&self.s.model);
        self.s.model.tags_enabled = ctx.settings.folder_tags_enabled()
            && oriel_core::location::VirtualLocation::from_path(&self.s.model.root).is_none();
        if ctx.first_frame
            && self.s.model.tags_enabled
            && self.s.tag_lookup != Some(self.s.model.listing_generation)
        {
            if let Some(store) = crate::window::tags::store().filter(|s| s.load_error().is_none()) {
                let model = &self.s.model;
                let mut paths = Vec::new();
                let mut collect =
                    |m: &super::model::FolderModel, range: std::ops::Range<usize>| {
                        paths.extend(range.filter_map(|i| m.path_of(*m.indices.get(i)?)).filter(
                            |p| {
                                store.get_cached_tag(p).is_none()
                                    && oriel_core::tags::path_key(p).is_some()
                            },
                        ));
                    };
                if self.in_miller() {
                    let miller = &self.s.views.miller;
                    for index in 0..miller.column_count() {
                        if let Some(column) = miller.model_at(model, index) {
                            collect(column, miller.uia_visible_range(model, index));
                        }
                    }
                } else {
                    collect(model, self.s.views.active().visible_range(model));
                }
                if !paths.is_empty()
                    && crate::window::tags::request_lookup(
                        ctx.hwnd,
                        self.s.id,
                        model.listing_generation,
                        paths,
                    )
                {
                    self.s.tag_lookup = Some(model.listing_generation);
                }
            }
        }
        self.prepare_cloud_tip(ctx);
        self.prepare_rename(ctx);
        self.request_folder_sizes();
        self.prepare_miller(ctx);
        self.prepare_shell(ctx);
        self.prepare_thumbs(ctx);
        if let Some(text) = &*ctx.text {
            let model = &self.s.model;
            if let Err(e) = self
                .s
                .views
                .active_mut()
                .prepare(model, text, &date, &self.w.separator)
            {
                error(ctx.diag, &format!("list text layout: {e}"));
                return false;
            }
            if self.s.views.details.take_prefs_dirty() {
                self.s
                    .views
                    .details
                    .prefs()
                    .borrow()
                    .prefs
                    .save(ctx.settings);
            }
            let scale = ctx.g.dpi().max(96.0) / 96.0;
            let body = self.s.views.active().body().map(|v| v / scale);
            let count = self.s.model.display_count();
            let strings = self.s.model.strings;
            if let Err(e) = self
                .s
                .model
                .panel
                .prepare(text, body, count, strings, ctx.first_frame)
            {
                error(ctx.diag, &format!("state panel: {e}"));
            }
            if let Err(e) = self.s.menu.prepare(text, strings) {
                error(ctx.diag, &format!("view menu: {e}"));
            }
            self.prepare_filter_bar(text);
            if ctx.active && self.s.model.panel.encrypted() {
                let _ = platform::post(ctx.hwnd, crate::window::password::WM_SYNC);
            }
        }
        self.prepare_status(ctx);
        if !self.w.first_list_frame {
            record(ctx.diag, "list_layouts_ready", &[]);
        }
        self.s.model.listing.is_some() || self.s.model.load_error
    }
    pub(crate) fn list_frame_finished(
        &mut self,
        ctx: &mut PaneContext<'_>,
        drawable: bool,
        presented: std::time::Duration,
    ) {
        self.thumbs_presented(ctx);
        if drawable {
            if let Some(started) = self.s.group_present.take() {
                record(
                    ctx.diag,
                    "group_set",
                    &[
                        ("view", &self.s.views.mode.value().to_string()),
                        ("mode", self.s.model.group_by().id()),
                        ("groups", &self.s.model.groups.len().to_string()),
                        (
                            "ms",
                            &format!("{:.3}", started.elapsed().as_secs_f64() * 1000.),
                        ),
                    ],
                );
            }
        }
        if drawable && !self.w.first_list_frame {
            self.w.first_list_frame = true;
            self.schedule_watch(ctx);
            // ShellNew scan ~2 s later (never before this frame).
            self.arm_prewarm(ctx);
            if self.s.model.listing.is_some() {
                record_at(
                    ctx.diag,
                    "first_list_frame",
                    presented,
                    &[("entries", &self.s.model.indices.len().to_string())],
                );
                if let Some(started) = self.w.window_new.take() {
                    let ms = started.elapsed().as_secs_f64() * 1000.0;
                    record(ctx.diag, "window_new", &[("ms", &format!("{ms:.3}"))]);
                }
                match working_set() {
                    Ok(bytes) => record(ctx.diag, "working_set", &[("bytes", &bytes.to_string())]),
                    Err(e) => error(ctx.diag, &format!("working set: {e}")),
                }
            } else if self.s.model.load_error {
                record(ctx.diag, "load_error_shown", &[]);
            }
            if self.s.model.load_error && self.w.bench.is_some() {
                post_close_forced(ctx.hwnd);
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
        media_frame: Option<std::time::Duration>,
    ) {
        self.thumb_bench_frame(ctx, presented);
        self.nav_frame(ctx, presented);
        if !drawable || !ctx.gpu_finished || self.w.bench.is_none() {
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
            .w
            .test_hook
            .as_ref()
            .is_some_and(|h| h.bin_fake.is_some());
        #[cfg(feature = "release")]
        let bin_pending = false;
        if self.s.model.tree.loading()
            || bin_pending
            || (self.s.location == special::Location::RecycleBin && !self.s.recycle.loaded)
        {
            return;
        }
        let rows = (
            self.s.model.indices.len(),
            self.s.model.groups.len(),
            self.s.model.depths.iter().filter(|&&d| d > 0).count(),
        );
        if let Some(bench) = &mut self.w.bench {
            if !bench.started {
                bench.started = true;
                record(
                    ctx.diag,
                    "scroll_bench_started",
                    &[
                        (
                            "checkboxes",
                            &self.s.views.active().checkboxes_enabled().to_string(),
                        ),
                        ("mode", mode),
                        ("rows", &rows.0.to_string()),
                        ("groups", &rows.1.to_string()),
                        ("nested", &rows.2.to_string()),
                    ],
                );
                // Let a hook start work during warmup, including short scroll runs.
                #[cfg(not(feature = "release"))]
                if self
                    .w
                    .test_hook
                    .as_ref()
                    .is_some_and(|hook| !hook.ops.is_empty())
                {
                    platform::set_timer(ctx.hwnd, super::ops::TIMER_TEST_OPS, 1);
                }
            }
            let scroll_tick = std::mem::take(&mut self.w.bench_frame);
            bench.record_media(media_frame, scroll_tick);
            if scroll_tick {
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
                            ("media_frames_drawn", &report.media_frames.to_string()),
                            ("media_ui_p99_ms", &format!("{:.3}", report.media_p99)),
                            ("view", &self.s.views.mode.value().to_string()),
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
            self.w.bench = None;
            // SAFETY: stop only this window's benchmark timer; normal close path.
            platform::kill_timer(ctx.hwnd, TIMER_BENCH);
            post_close_forced(ctx.hwnd);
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
        self.w.bench.as_ref().is_some_and(|b| b.started) || self.s.views.active().animating()
    }
    pub(crate) fn bench_tick(&mut self, ctx: &mut PaneContext<'_>) {
        if let Some(bench) = &self.w.bench {
            if !bench.started || self.w.bench_frame {
                return;
            }
            if bench.warmed() {
                let step = bench.step_dip();
                if self.s.location == special::Location::RecycleBin {
                    self.s.recycle.bench_scroll(step);
                } else if let Some(disk) = &mut self.s.disk {
                    disk.bench_scroll(step);
                } else {
                    let model = &self.s.model;
                    self.s.views.active_mut().bench_scroll(model, step);
                }
            }
            self.w.bench_frame = true;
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
        if self.s.menu.is_open() {
            self.s.menu.close();
            *ctx.dirty = true;
        }
        if self.s.log_page.open {
            if !ctrl && !horizontal {
                self.log_page_wheel(ctx, delta);
            }
            return;
        }
        if special::wheel_inert(self.s.location, ctrl) {
            return;
        }
        if self.s.location != special::Location::Folder {
            if self.s.location == special::Location::Home && !horizontal {
                self.hide_tooltip(ctx);
                let dirty = self.s.home_page.wheel(delta, platform::wheel_lines());
                self.sync_home_timer(ctx);
                ctx.changed(dirty);
            } else if self.s.location == special::Location::RecycleBin && !horizontal {
                self.bin_wheel(ctx, delta);
            } else if let Some(disk) = self.s.disk.as_mut().filter(|_| !horizontal) {
                disk.wheel(delta, platform::wheel_lines());
                ctx.changed(true);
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
        let model = &self.s.model;
        if self.s.views.mode == crate::views::ViewMode::MillerColumns {
            let point = point.map(|p| [p.x as f32, p.y as f32]);
            self.s
                .views
                .miller
                .wheel_point(model, point, delta, horizontal, lines, now);
        } else {
            self.s
                .views
                .active_mut()
                .wheel(model, delta, horizontal, lines, now);
        }
        if self.s.views.active().animating() {
            platform::set_timer(ctx.hwnd, TIMER_SCROLL, 10);
        } else {
            platform::kill_timer(ctx.hwnd, TIMER_SCROLL);
        }
        ctx.changed(true);
    }
    pub(crate) fn scroll_tick(&mut self, ctx: &mut PaneContext<'_>) {
        let now = ctx
            .diag
            .try_borrow()
            .map_or(0.0, |d| d.clock.elapsed().as_secs_f64() * 1000.0);
        let active = self.s.views.active_mut().tick(now);
        if self.s.marquee.phase() == crate::views::marquee::Phase::Active {
            self.move_marquee(ctx, self.s.marquee.pointer);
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
