//! UI-thread service holder. Decoding / COM / cache I/O stay in oriel-shell.
use super::*;
use oriel_shell::thumbs::{
    self, ThumbConfig, ThumbPriority, ThumbRequest, ThumbResult, ThumbSize, ThumbnailService,
};
use std::{os::windows::ffi::OsStringExt, path::Path, time::Instant};

pub(crate) const WM_THUMBS: u32 = WM_APP + 16;
pub(crate) const TIMER_THUMBS_CLEANUP: usize = 8;
pub(crate) struct Thumbs {
    service: Option<ThumbnailService>,
    sender: mpsc::Sender<ThumbResult>,
    results: mpsc::Receiver<ThumbResult>,
    poster: shell::Poster,
    scanned: Option<Arc<oriel_fs::FolderListing>>,
    batch_started: Option<(u64, Instant)>,
    ready: Option<u64>,
}
impl Thumbs {
    pub(crate) fn is_ready(&self) -> bool {
        self.service
            .as_ref()
            .is_some_and(ThumbnailService::is_ready)
    }
    pub(crate) fn new(window: Arc<AtomicIsize>) -> Self {
        let (sender, results) = mpsc::channel();
        Self {
            service: None,
            sender,
            results,
            poster: shell::Poster::new(window, WM_THUMBS),
            scanned: None,
            batch_started: None,
            ready: None,
        }
    }
    pub(crate) fn stop_service(&mut self) -> Option<ThumbnailService> {
        let service = self.service.take()?;
        service.request_stop();
        Some(service)
    }
}
impl Pane {
    pub(crate) fn icon_area_dip(&self) -> f32 {
        use oriel_core::view_mode::ViewMode::*;
        match self.views.mode {
            IconMedium => 44.0,
            IconLarge => 84.0,
            IconExtraLarge => 204.0,
            IconSmall => self.metrics.icon_font,
            _ => crate::views::image::small_icon_dip(self.metrics),
        }
    }
    pub(crate) fn start_thumbs(&mut self, ctx: &mut PaneContext<'_>, data: &Path) {
        if self.thumbs.service.is_some()
            || ctx.closing
            || ctx.settings.bool_value("showThumbnails") == Some(false)
        {
            return;
        }
        let count = super::thumbs::thread_count(
            std::thread::available_parallelism().map_or(1, usize::from),
        );
        let config = ThumbConfig {
            threads: count,
            ..ThumbConfig::new(Some(thumbs::default_cache_dir(data)))
        };
        let poster = self.thumbs.poster.clone();
        match ThumbnailService::start(
            config,
            self.thumbs.sender.clone(),
            Arc::new(move || poster.post()),
        ) {
            Ok(service) => {
                self.thumbs.service = Some(service);
                record(
                    ctx.diag,
                    "thumb_service_started",
                    &[("threads", &count.to_string())],
                );
                if platform::set_timer(ctx.hwnd, TIMER_THUMBS_CLEANUP, 4000) == 0 {
                    error(ctx.diag, "thumbnail cleanup timer failed");
                }
                *ctx.dirty = true;
            }
            Err(e) => error(ctx.diag, &format!("thumbnail service: {e}")),
        }
    }
    pub(crate) fn cleanup_thumbs(&mut self, ctx: &mut PaneContext<'_>) {
        platform::kill_timer(ctx.hwnd, TIMER_THUMBS_CLEANUP);
        if let Some(service) = &self.thumbs.service {
            let _ = service.cleanup_disk_cache();
        }
    }
    fn release_thumbs(&mut self, ctx: &PaneContext<'_>) {
        for pixels in self
            .model
            .thumbs
            .take_released()
            .into_iter()
            .chain(self.views.miller.released_thumbnails())
        {
            ctx.g.release_bitmap(&pixels);
        }
    }
    pub(crate) fn poll_thumbs(&mut self, ctx: &mut PaneContext<'_>) {
        self.thumbs.poster.clear();
        let mut changed = false;
        // Aggregate at most one event per source per drain, never per item.
        let mut counts = std::collections::BTreeMap::<String, (usize, f64)>::new();
        while let Ok(result) = self.thumbs.results.try_recv() {
            match result {
                ThumbResult::Thumb {
                    generation,
                    key,
                    outcome,
                    source,
                    elapsed,
                } => {
                    if self.views.miller.accept_thumbnail(
                        &mut self.model,
                        generation,
                        key,
                        outcome,
                        source,
                    ) {
                        changed = true;
                        let entry = counts.entry(format!("{source:?}")).or_default();
                        entry.0 += 1;
                        entry.1 += elapsed.as_secs_f64() * 1000.0;
                    }
                }
                ThumbResult::WorkerError { worker, error: e } => {
                    error(ctx.diag, &format!("thumbnail worker {worker}: {e}"))
                }
            }
        }
        for (source, (count, ms)) in counts {
            record(
                ctx.diag,
                "thumb_result",
                &[
                    ("source", &source),
                    ("count", &count.to_string()),
                    ("ms", &ms.to_string()),
                ],
            );
        }
        self.release_thumbs(ctx);
        if changed && !self.frame_driven() {
            ctx.changed(true);
        }
    }
    pub(crate) fn prepare_thumbs(&mut self, ctx: &mut PaneContext<'_>) {
        let Some(service) = &self.thumbs.service else {
            self.release_thumbs(ctx);
            return;
        };
        let class =
            ThumbSize::for_pixels((self.icon_area_dip() * ctx.g.dpi() / 96.0).round() as u32);
        self.model.thumbs.set_class(class);
        let Some(listing) = &self.model.listing else {
            self.thumbs.scanned = None;
            if let Some(batch) = self.model.thumbs.plan(&[], 0..0, [0, 0], |_| None) {
                service.request_batch(self.model.thumbs.generation, class, batch);
            }
            self.release_thumbs(ctx);
            return;
        };
        // Diff-sync also resets the store's generation. Scan only once per
        // listing identity; pixel-class changes must not rescan a 25k folder.
        if !self
            .thumbs
            .scanned
            .as_ref()
            .is_some_and(|old| Arc::ptr_eq(old, listing))
        {
            self.thumbs.scanned = Some(listing.clone());
            if listing
                .entries
                .iter()
                .any(|e| !e.is_dir() && thumbs::needs_worker_utf16(e.extension()))
            {
                service.prewarm_worker();
            }
        }
        if self.views.mode == crate::views::ViewMode::MillerColumns {
            if let Some(batch) = self.views.miller.plan_thumbnails(&mut self.model, class) {
                service.request_batch(self.model.thumbs.generation, class, batch);
            }
            self.release_thumbs(ctx);
            return;
        }
        let visible = self.views.active().visible_range(&self.model);
        let prefetch = if self.views.mode.is_icon() {
            let cols = self.views.icon.geometry.columns;
            [cols, 2 * cols]
        } else {
            [icons::PREFETCH_ROWS; 2]
        };
        let path = self.navigation.current.as_path();
        let tree = &self.model.tree;
        let batch = self
            .model
            .thumbs
            .plan(&self.model.indices, visible, prefetch, |id| {
                let (e, folder) = if id >= crate::pane::tree::BASE {
                    tree.entry(id)?
                } else {
                    (listing.entries.get(id as usize)?, path)
                };
                if e.is_dir() || !thumbs::supports_thumbnail_utf16(e.extension()) {
                    return None;
                }
                Some(ThumbRequest {
                    key: u64::from(id),
                    path: folder.join(std::ffi::OsString::from_wide(e.name())),
                    file_size: e.size,
                    modified: e.modified,
                    attributes: e.attributes,
                    priority: ThumbPriority::Visible,
                })
            });
        if let Some(batch) = batch {
            let generation = self.model.thumbs.generation;
            if let Some(b) = &mut self.thumb_bench {
                if self.navigation.current == b.target && self.navigation.loading.is_none() {
                    let now = ctx
                        .diag
                        .try_borrow()
                        .map_or(Duration::ZERO, |d| d.clock.elapsed());
                    b.batch(now, generation);
                }
            }
            if !batch.is_empty() && self.thumbs.batch_started.map(|b| b.0) != Some(generation) {
                self.thumbs.batch_started = Some((generation, Instant::now()));
            }
            record(
                ctx.diag,
                "thumb_batch",
                &[
                    ("generation", &generation.to_string()),
                    ("count", &batch.len().to_string()),
                    ("class", &class.pixels().to_string()),
                ],
            );
            service.request_batch(generation, class, batch);
        }
        self.release_thumbs(ctx);
    }
    /// Called after a successful present; CPU completion alone is insufficient.
    pub(crate) fn thumbs_presented(&mut self, ctx: &PaneContext<'_>) {
        let Some((generation, start)) = self.thumbs.batch_started else {
            return;
        };
        if generation == self.model.thumbs.generation
            && self.thumbs.ready != Some(generation)
            && self.model.thumbs.visible_ready(|p| ctx.g.bitmap_cached(p))
        {
            self.thumbs.ready = Some(generation);
            record(
                ctx.diag,
                "thumbs_visible_ready",
                &[
                    ("generation", &generation.to_string()),
                    (
                        "ms",
                        &start
                            .elapsed()
                            .as_secs_f64()
                            .mul_add(1000.0, 0.0)
                            .to_string(),
                    ),
                ],
            );
        }
    }
}
