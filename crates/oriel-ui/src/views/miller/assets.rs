use super::*;
use crate::pane::icons;
use oriel_shell::{
    thumbs::{self, ThumbOutcome, ThumbPriority, ThumbRequest, ThumbSize, ThumbSource},
    IconBitmap, IconRequest, IconSize,
};
use std::{os::windows::ffi::OsStringExt, sync::Arc};

pub(super) type AssetPlan = (u64, Vec<(u64, u64, Range<usize>)>);

pub(super) struct IconPlan {
    visible: AssetPlan,
    requests: Vec<(u64, oriel_shell::IconPriority)>,
}

// Use the otherwise unused high bits below the icon kind flags for the
// column lifetime. The existing services continue to receive one batch.
const LOCAL_MASK: u64 = (1 << 32) - 1;
const COLUMN_MASK: u64 = ((1 << 30) - 1) << 32;

fn for_column(key: u64, column: u64) -> u64 {
    key | (column << 32 & COLUMN_MASK)
}

impl Miller {
    pub(crate) fn reset_thumbnails(&mut self, current: &mut FolderModel) {
        current.thumbs.reset();
        for c in &mut self.columns {
            if let Some(model) = &mut c.model {
                model.thumbs.reset();
            }
        }
        self.thumb_plan = None;
        self.thumb_columns.clear();
    }
    pub(crate) fn invalidate_asset_plans(&mut self) {
        self.thumb_plan = None;
        self.icon_plan = None;
        self.icon_columns.clear();
        self.thumb_columns.clear();
    }

    pub(crate) fn plan_icons(
        &mut self,
        current: &mut FolderModel,
        size: IconSize,
    ) -> Option<Vec<IconRequest>> {
        let row = self.row();
        for c in &mut self.columns {
            c.model.as_mut().unwrap_or(current).icons.set_size(size);
        }
        let plan = (
            current.icons.generation,
            self.columns
                .iter()
                .filter(|c| self.shown(c))
                .map(|c| {
                    let model = c.model.as_ref().unwrap_or(current);
                    (
                        c.generation,
                        // The current generation is already tracked at batch level.
                        c.model.as_ref().map_or(0, |m| m.icons.generation),
                        c.visible(model.indices.len(), row),
                    )
                })
                .collect::<Vec<_>>(),
        );
        if self.icon_plan.as_ref().is_some_and(|p| p.visible == plan) {
            return None;
        }
        let columns = self
            .columns
            .iter()
            .filter_map(|c| c.model.as_ref().map(|m| (c.generation, m.icons.generation)))
            .collect::<Vec<_>>();
        if self.icon_columns != columns {
            current.icons.generation += 1;
            self.icon_columns = columns;
        }
        let [left, _, right, _] = self.rect;
        let mut batch = Vec::new();
        for c in &mut self.columns {
            if c.bounds[2] <= left || c.bounds[0] >= right {
                continue;
            }
            let id = if c.model.is_some() { c.generation } else { 0 };
            let model = c.model.as_mut().unwrap_or(current);
            let Some(listing) = &model.listing else {
                continue;
            };
            // Even a search row with a local-looking parent must use type
            // icons only when its column is virtual.
            let virtual_column =
                oriel_core::location::VirtualLocation::from_path(&c.path).is_some();
            let visible = c.y.position;
            let height = (c.bounds[3] - c.bounds[1]).max(0.0);
            let range = scroll::visible_range(visible, height, row, model.indices.len());
            model.icons.replan();
            let pages = model.paged_search().cloned();
            let paths = &model.search_paths;
            if let Some(items) = model.icons.plan_resolved(
                &|id| {
                    Some((
                        listing
                            .entries
                            .get(id as usize)
                            .or_else(|| pages.as_ref()?.entry(id as usize))?,
                        paths
                            .as_ref()
                            .and_then(|p| p.get(id as usize))
                            .or_else(|| pages.as_ref()?.path(id as usize))
                            .and_then(|p| p.parent())
                            .filter(|_| !virtual_column)
                            .unwrap_or(&c.path),
                    ))
                },
                &|folder| icons::may_read_files_in(folder, &c.path),
                &model.indices,
                range,
            ) {
                batch.extend(items.into_iter().map(|mut r| {
                    r.key = for_column(r.key, id);
                    r
                }));
            }
        }
        // Scrolling can change the visible rows without changing any requests.
        // A replacement batch must still include every pending column.
        let requests = batch.iter().map(|r| (r.key, r.priority)).collect();
        let unchanged = self
            .icon_plan
            .as_ref()
            .is_some_and(|p| p.visible.0 == current.icons.generation && p.requests == requests);
        self.icon_plan = Some(IconPlan {
            visible: (current.icons.generation, plan.1),
            requests,
        });
        (!unchanged).then_some(batch)
    }

    pub(crate) fn accept_icon(
        &mut self,
        current: &mut FolderModel,
        generation: u64,
        key: u64,
        bitmap: windows::core::Result<IconBitmap>,
    ) -> bool {
        let column = (key & COLUMN_MASK) >> 32;
        if column == 0 {
            return current.icons.accept(generation, key, bitmap);
        }
        if generation != current.icons.generation {
            return false;
        }
        let Some(model) = self
            .columns
            .iter_mut()
            .find(|c| c.generation == column)
            .and_then(|c| c.model.as_mut())
        else {
            return false;
        };
        model
            .icons
            .accept(model.icons.generation, key & !COLUMN_MASK, bitmap)
    }

    pub(crate) fn plan_thumbnails(
        &mut self,
        current: &mut FolderModel,
        class: ThumbSize,
    ) -> Option<Vec<ThumbRequest>> {
        let row = self.row();
        for c in &mut self.columns {
            c.model.as_mut().unwrap_or(current).thumbs.set_class(class);
        }
        let plan = (
            current.thumbs.generation,
            self.columns
                .iter()
                .filter(|c| self.shown(c))
                .map(|c| {
                    let m = c.model.as_ref().unwrap_or(current);
                    (
                        c.generation,
                        m.thumbs.generation,
                        c.visible(m.indices.len(), row),
                    )
                })
                .collect::<Vec<_>>(),
        );
        if self.thumb_plan.as_ref() == Some(&plan) {
            return None;
        }
        let columns = self
            .columns
            .iter()
            .filter_map(|c| {
                c.model
                    .as_ref()
                    .map(|m| (c.generation, m.thumbs.generation))
            })
            .collect::<Vec<_>>();
        if self.thumb_columns != columns {
            current.thumbs.generation += 1;
            self.thumb_columns = columns;
        }
        self.thumb_plan = Some((current.thumbs.generation, plan.1));
        let [left, _, right, _] = self.rect;
        let mut batch = Vec::new();
        for c in &mut self.columns {
            let id = if c.model.is_some() { c.generation } else { 0 };
            let model = c.model.as_mut().unwrap_or(current);
            if oriel_core::location::VirtualLocation::from_path(&c.path).is_some() {
                continue;
            }
            let Some(listing) = &model.listing else {
                continue;
            };
            let range = if c.bounds[2] > left && c.bounds[0] < right {
                scroll::visible_range(
                    c.y.position,
                    (c.bounds[3] - c.bounds[1]).max(0.0),
                    row,
                    model.indices.len(),
                )
            } else {
                // Evict CPU/GPU pixels for columns scrolled out of view.
                0..0
            };
            model.thumbs.replan();
            let prefetch = if range.is_empty() {
                [0; 2]
            } else {
                [icons::PREFETCH_ROWS; 2]
            };
            let pages = model.paged_search().cloned();
            let paths = &model.search_paths;
            if let Some(items) = model
                .thumbs
                .plan(&model.indices, range, prefetch, |entry_id| {
                    let entry = listing
                        .entries
                        .get(entry_id as usize)
                        .or_else(|| pages.as_ref()?.entry(entry_id as usize))?;
                    if entry.is_dir() || !thumbs::supports_thumbnail_utf16(entry.extension()) {
                        return None;
                    }
                    let path = paths
                        .as_ref()
                        .and_then(|paths| paths.get(entry_id as usize))
                        .or_else(|| pages.as_ref()?.path(entry_id as usize))
                        .cloned()
                        .unwrap_or_else(|| {
                            c.path.join(std::ffi::OsString::from_wide(entry.name()))
                        });
                    if !icons::may_read_files_in(path.parent()?, &c.path) {
                        return None;
                    }
                    Some(ThumbRequest {
                        key: u64::from(entry_id),
                        path,
                        file_size: entry.size,
                        modified: entry.modified,
                        attributes: entry.attributes,
                        priority: ThumbPriority::Visible,
                    })
                })
            {
                batch.extend(items.into_iter().map(|mut r| {
                    r.key = for_column(r.key, id);
                    r
                }));
            }
        }
        batch.sort_by_key(|r| r.priority != ThumbPriority::Visible);
        Some(batch)
    }

    pub(crate) fn accept_thumbnail(
        &mut self,
        current: &mut FolderModel,
        generation: u64,
        key: u64,
        outcome: ThumbOutcome,
        source: Option<ThumbSource>,
    ) -> bool {
        let column = key >> 32;
        if column == 0 {
            return current
                .thumbs
                .accept_sourced(generation, key, outcome, source);
        }
        if generation != current.thumbs.generation {
            return false;
        }
        let Some(model) = self
            .columns
            .iter_mut()
            .find(|c| c.generation == column)
            .and_then(|c| c.model.as_mut())
        else {
            return false;
        };
        model
            .thumbs
            .accept_sourced(model.thumbs.generation, key & LOCAL_MASK, outcome, source)
    }

    pub(crate) fn released_thumbnails(&mut self) -> impl Iterator<Item = Arc<[u8]>> + '_ {
        std::mem::take(&mut self.retired_thumbnails)
            .into_iter()
            .chain(
                self.columns
                    .iter_mut()
                    .filter_map(|c| c.model.as_mut())
                    .flat_map(|m| m.thumbs.take_released()),
            )
    }
}
