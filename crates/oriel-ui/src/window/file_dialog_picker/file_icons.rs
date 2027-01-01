//! List icons belong to the listing, independently of the graphics device.
use super::*;
use crate::{
    pane::icons::IconStore,
    views::image::{draw_best_icon, small_icon_dip, Fit, IconChoices},
};
use oriel_shell::{IconBitmap, IconRequest, IconService, IconSize, ShellResult};
use std::ops::Range;

struct Worker {
    service: IconService,
    results: mpsc::Receiver<ShellResult>,
}

#[derive(Default)]
pub(super) struct FileIcons {
    worker: Option<Worker>,
    pub(super) store: IconStore,
    pub(super) pending: Vec<u64>,
}

impl Picker {
    pub(super) fn start_file_icons(
        &mut self,
        start: impl FnOnce(
            mpsc::Sender<ShellResult>,
            Arc<dyn Fn() + Send + Sync>,
        ) -> io::Result<IconService>,
    ) {
        let (sender, results) = mpsc::channel();
        let slot = self.slot.clone();
        if let Ok(service) = start(sender, Arc::new(move || worker::wake(&slot))) {
            self.model.icons.worker = Some(Worker { service, results });
        }
    }
}

impl FileIcons {
    pub(super) fn new_listing(&mut self) {
        self.store.new_listing();
        self.pending.clear();
    }

    pub(super) fn receive(&mut self) -> bool {
        let mut changed = false;
        while let Some(result) = self.worker.as_ref().and_then(|w| w.results.try_recv().ok()) {
            if let ShellResult::Icon {
                generation,
                key,
                bitmap,
                ..
            } = result
            {
                changed |= self.accept(generation, key, bitmap);
            }
        }
        changed
    }

    pub(super) fn accept(&mut self, generation: u64, key: u64, bitmap: Result<IconBitmap>) -> bool {
        let ready = bitmap.is_ok();
        if !self.pending.contains(&key) || !self.store.accept(generation, key, bitmap) {
            return false;
        }
        self.pending.retain(|&k| k != key);
        ready
    }
}

impl Model {
    pub(super) fn plan_icons(
        &mut self,
        visible: Range<usize>,
        size: IconSize,
    ) -> Option<Vec<IconRequest>> {
        let icons = &mut self.icons;
        if icons.store.set_size(size) {
            icons.pending.clear();
        }
        let batch = icons
            .store
            .plan(&self.entries, &self.rows, visible, &self.folder)?;
        // A partial delivery shrinks the batch. Replacing it would also resubmit
        // the requests that are already running on the two Shell threads.
        if icons
            .pending
            .iter()
            .copied()
            .eq(batch.iter().map(|r| r.key))
        {
            return None;
        }
        icons.pending.clear();
        icons.pending.extend(batch.iter().map(|r| r.key));
        Some(batch)
    }

    pub(super) fn request_icons(&mut self, visible: Range<usize>, metrics: Metrics, dpi: u32) {
        if self.icons.worker.is_none() {
            return;
        }
        let size = IconSize::new((small_icon_dip(metrics) * dpi as f32 / 96.).round() as u32);
        if let Some(batch) = self.plan_icons(visible, size) {
            if let Some(worker) = &self.icons.worker {
                worker
                    .service
                    .request_batch(self.icons.store.generation, size, batch);
            }
        }
    }

    pub(super) fn icon_choices(&self, row: usize) -> Option<IconChoices<'_>> {
        let entry = self.entry(row)?;
        let id = self.rows[row];
        let store = &self.icons.store;
        Some(IconChoices {
            extension: entry.extension(),
            is_dir: entry.is_dir(),
            thumb: None,
            own: store.per_file_icon(id),
            shell: store.icon(id, entry),
            generic: None,
        })
    }

    pub(super) fn draw_file_icon(
        &self,
        frame: &Frame<'_>,
        row: usize,
        rect: BoxDip,
        ink: u32,
        opacity: f32,
    ) -> bool {
        let Some(choices) = self.icon_choices(row) else {
            return false;
        };
        let drawn = draw_best_icon(
            frame,
            rect,
            Fit::Fit,
            &choices,
            || self.entry_path(row),
            (false, ink, opacity),
        );
        // Pack glyphs do not return a bitmap rectangle.
        drawn.is_some() || appearance_assets::has_icon_pack()
    }
}
