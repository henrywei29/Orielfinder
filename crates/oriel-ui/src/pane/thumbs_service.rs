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
    batch_started: Option<(u64, Instant)>,
    ready: Option<u64>,
    /// Drained results by requesting pane (generation tag), untagged.
    inbox: crate::workspace::route::Inbox<ThumbResult>,
}
impl Thumbs {
    pub(crate) fn is_ready(&self) -> bool {
        self.service
            .as_ref()
            .is_some_and(ThumbnailService::is_ready)
    }
    /// Drops queued / in-flight thumbnail work of panes no longer shown (M5.7).
    pub(crate) fn retain_owners(&self, owners: &[u64]) {
        if let Some(service) = &self.service {
            service.retain_owners(owners);
        }
    }
    pub(crate) fn new(window: Arc<AtomicIsize>) -> Self {
        let (sender, results) = mpsc::channel();
        Self {
            service: None,
            sender,
            results,
            poster: shell::Poster::new(window, WM_THUMBS),
            batch_started: None,
            ready: None,
            inbox: Default::default(),
        }
    }
    /// Moves arrived results into the inbox by pane and returns this pane's
    /// plus the window-wide ones (worker errors).
    pub(crate) fn take_for(&mut self, pane: crate::workspace::PaneId) -> Vec<ThumbResult> {
        use crate::workspace::{route::untag, PaneId};
        while let Ok(result) = self.results.try_recv() {
            match result {
                ThumbResult::Thumb {
                    generation,
                    key,
                    outcome,
                    source,
                    elapsed,
                } => {
                    let (owner, generation) = untag(generation);
                    let r = ThumbResult::Thumb {
                        generation,
                        key,
                        outcome,
                        source,
                        elapsed,
                    };
                    self.inbox.push(owner, r);
                }
                other => self.inbox.push(PaneId::WINDOW, other),
            }
        }
        self.inbox.take_for(pane)
    }
    pub(crate) fn waiting(&self) -> Vec<crate::workspace::PaneId> {
        self.inbox.waiting()
    }
    pub(crate) fn discard(&mut self, pane: crate::workspace::PaneId) {
        self.inbox.discard(pane);
    }
    pub(crate) fn stop_service(&mut self) -> Option<ThumbnailService> {
        let service = self.service.take()?;
        service.request_stop();
        Some(service)
    }
}
impl Pane<'_> {
    pub(crate) fn apply_thumbnails(&mut self, ctx: &mut PaneContext<'_>, data: &Path) {
        self.s.views.miller.reset_thumbnails(&mut self.s.model);
        self.s.plan.thumbs_scanned = None;
        if ctx.settings.get_bool("showThumbnails") == Some(false) {
            if let Some(service) = &self.w.thumbs.service {
                service.request_batch(
                    crate::workspace::route::tag(self.s.id, self.s.model.thumbs.generation),
                    self.s.model.thumbs.class,
                    Vec::new(),
                );
            }
        } else if ctx.first_frame {
            self.start_thumbs(ctx, data);
        }
        self.release_thumbs(ctx);
        ctx.changed(true);
    }
    pub(crate) fn icon_area_dip(&self) -> f32 {
        use oriel_core::view_mode::ViewMode::*;
        match self.s.views.mode {
            IconMedium => 44.0,
            IconLarge => 84.0,
            IconExtraLarge => 204.0,
            IconSmall => self.s.metrics.icon_font,
            _ => crate::views::image::small_icon_dip(self.s.metrics),
        }
    }
    pub(crate) fn start_thumbs(&mut self, ctx: &mut PaneContext<'_>, data: &Path) {
        if self.w.thumbs.service.is_some()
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
        let poster = self.w.thumbs.poster.clone();
        match ThumbnailService::start(
            config,
            self.w.thumbs.sender.clone(),
            Arc::new(move || poster.post()),
        ) {
            Ok(service) => {
                self.w.thumbs.service = Some(service);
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
        if let Some(service) = &self.w.thumbs.service {
            let _ = service.cleanup_disk_cache();
        }
    }
    fn release_thumbs(&mut self, ctx: &PaneContext<'_>) {
        for pixels in self
            .s
            .model
            .thumbs
            .take_released()
            .into_iter()
            .chain(self.s.views.miller.released_thumbnails())
        {
            ctx.g.release_bitmap(&pixels);
        }
    }
    pub(crate) fn poll_thumbs(&mut self, ctx: &mut PaneContext<'_>) {
        self.w.thumbs.poster.clear();
        let mut changed = false;
        // Aggregate at most one event per source per drain, never per item.
        let mut counts = std::collections::BTreeMap::<String, (usize, f64)>::new();
        for result in self.w.thumbs.take_for(self.s.id) {
            match result {
                ThumbResult::Thumb {
                    generation,
                    key,
                    outcome,
                    source,
                    elapsed,
                } => {
                    if self.s.views.miller.accept_thumbnail(
                        &mut self.s.model,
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
        if ctx.settings.get_bool("showThumbnails") == Some(false) {
            self.release_thumbs(ctx);
            return;
        }
        if oriel_core::location::VirtualLocation::from_path(&self.s.model.root).is_some() {
            return;
        }
        let Some(service) = &self.w.thumbs.service else {
            self.release_thumbs(ctx);
            return;
        };
        let class =
            ThumbSize::for_pixels((self.icon_area_dip() * ctx.g.dpi() / 96.0).round() as u32);
        self.s.model.thumbs.set_class(class);
        let Some(listing) = &self.s.model.listing else {
            self.s.plan.thumbs_scanned = None;
            if let Some(batch) = self.s.model.thumbs.plan(&[], 0..0, [0, 0], |_| None) {
                service.request_batch(
                    crate::workspace::route::tag(self.s.id, self.s.model.thumbs.generation),
                    class,
                    batch,
                );
            }
            self.release_thumbs(ctx);
            return;
        };
        // Diff-sync also resets the store's generation. Scan only once per
        // listing identity; pixel-class changes must not rescan a 25k folder.
        if !self
            .s
            .plan
            .thumbs_scanned
            .as_ref()
            .is_some_and(|old| Arc::ptr_eq(old, listing))
        {
            self.s.plan.thumbs_scanned = Some(listing.clone());
            if listing
                .entries
                .iter()
                .any(|e| !e.is_dir() && thumbs::needs_worker_utf16(e.extension()))
            {
                service.prewarm_worker();
            }
        }
        if self.s.views.mode == crate::views::ViewMode::MillerColumns {
            if let Some(batch) = self
                .s
                .views
                .miller
                .plan_thumbnails(&mut self.s.model, class)
            {
                service.request_batch(
                    crate::workspace::route::tag(self.s.id, self.s.model.thumbs.generation),
                    class,
                    batch,
                );
            }
            self.release_thumbs(ctx);
            return;
        }
        let visible = self.s.views.active().visible_range(&self.s.model);
        let prefetch = if self.s.views.mode.is_icon() {
            let cols = self.s.views.icon.geometry.columns;
            [cols, 2 * cols]
        } else {
            [icons::PREFETCH_ROWS; 2]
        };
        let path = self.s.navigation.current.as_path();
        let tree = &self.s.model.tree;
        let pages = self.s.model.paged_search().cloned();
        let search_paths = &self.s.model.search_paths;
        let batch = self
            .s
            .model
            .thumbs
            .plan(&self.s.model.indices, visible, prefetch, |id| {
                let (e, folder) = if id >= crate::pane::tree::BASE {
                    tree.entry(id)?
                } else {
                    (
                        listing
                            .entries
                            .get(id as usize)
                            .or_else(|| pages.as_ref()?.entry(id as usize))?,
                        search_paths
                            .as_ref()
                            .and_then(|paths| paths.get(id as usize))
                            .or_else(|| pages.as_ref()?.path(id as usize))
                            .and_then(|p| p.parent())
                            .unwrap_or(path),
                    )
                };
                if e.is_dir() || !thumbs::supports_thumbnail_utf16(e.extension()) {
                    return None;
                }
                if !icons::may_read_files_in(folder, path) {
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
            let generation = self.s.model.thumbs.generation;
            if let Some(b) = &mut self.w.thumb_bench {
                if self.s.navigation.current == b.target && self.s.navigation.loading.is_none() {
                    let now = ctx
                        .diag
                        .try_borrow()
                        .map_or(Duration::ZERO, |d| d.clock.elapsed());
                    b.batch(now, generation);
                }
            }
            if !batch.is_empty() && self.w.thumbs.batch_started.map(|b| b.0) != Some(generation) {
                self.w.thumbs.batch_started = Some((generation, Instant::now()));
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
            service.request_batch(
                crate::workspace::route::tag(self.s.id, generation),
                class,
                batch,
            );
        }
        self.release_thumbs(ctx);
    }
    /// Called after a successful present; CPU completion alone is insufficient.
    pub(crate) fn thumbs_presented(&mut self, ctx: &PaneContext<'_>) {
        let Some((generation, start)) = self.w.thumbs.batch_started else {
            return;
        };
        if generation == self.s.model.thumbs.generation
            && self.w.thumbs.ready != Some(generation)
            && self
                .s
                .model
                .thumbs
                .visible_ready(|p| ctx.g.bitmap_cached(p))
        {
            self.w.thumbs.ready = Some(generation);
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
