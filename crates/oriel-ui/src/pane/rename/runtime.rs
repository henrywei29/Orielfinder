use super::super::{navigation::NavigationKind, Pane, PaneContext};
use super::*;
use crate::window::{error, platform, record};
use oriel_ops::{
    action_log::ActionLog,
    history::Op,
    rename::{RenameError, RenameOutcome},
};
use std::{sync::atomic::Ordering, time::Duration};

impl Pane<'_> {
    pub(crate) fn rename_selection_snapshot(
        &self,
    ) -> (PathBuf, Option<usize>, super::super::selection::Selection) {
        let m = self.interaction_model();
        (
            m.root.clone(),
            self.in_miller()
                .then_some(self.s.views.miller.active_index()),
            m.selection.clone(),
        )
    }
    fn rename_model(&self, t: &RenameTarget) -> Option<&FolderModel> {
        let m = if let Some(i) = t.column {
            if !self
                .s
                .views
                .miller
                .path(i)
                .is_some_and(|p| same_folder(p, &t.folder))
            {
                return None;
            }
            self.s.views.miller.model_at(&self.s.model, i)?
        } else {
            &self.s.model
        };
        same_folder(&m.root, &t.folder).then_some(m)
    }
    fn rename_model_mut(&mut self, t: &RenameTarget) -> Option<&mut FolderModel> {
        let m = if let Some(i) = t.column {
            if !self
                .s
                .views
                .miller
                .path(i)
                .is_some_and(|p| same_folder(p, &t.folder))
            {
                return None;
            }
            self.s.views.miller.model_at_mut(&mut self.s.model, i)?
        } else {
            &mut self.s.model
        };
        same_folder(&m.root, &t.folder).then_some(m)
    }
    fn rename_geometry(&self, t: &RenameTarget) -> Option<RenameBox> {
        if self.s.views.mode != t.mode
            || t.column
                .is_some_and(|i| self.s.views.miller.active_index() != i)
        {
            return None;
        }
        let m = self.rename_model(t)?;
        let id = resolve_id(m, t)?;
        self.s
            .views
            .active()
            .rename_box(if t.column.is_some() { &self.s.model } else { m }, id)
    }
    pub(crate) fn begin_rename(&mut self, ctx: &mut PaneContext<'_>) {
        if self.refuse_write(ctx, None) {
            return;
        }
        if !self.s.visible {
            self.s.rename.deferred = true;
            return;
        }
        self.s.rename.deferred = false;
        if let Some(e) = &mut self.s.rename.editor {
            e.cycle += 1;
            e.select = true;
            let _ = platform::post(ctx.hwnd, WM_RENAME_SYNC);
            return;
        }
        if ctx.ui.input.focused != Some(ctx.ui.content)
            || self.s.menu.is_open()
            || self.s.navigation.loading.is_some()
        {
            return;
        }
        let paths = self.s.views.miller.paths();
        let miller = self
            .in_miller()
            .then_some((self.s.views.miller.active_index(), paths.as_slice()));
        let Some(t) = capture_target(
            self.s.views.mode,
            miller,
            self.interaction_model(),
            self.s.views.mode == ViewMode::List && self.s.views.list.up_focus,
        ) else {
            return;
        };
        self.finish_marquee(ctx);
        self.clear_rename_error(ctx);
        self.cancel_miller_open(ctx);
        let Some(m) = self.rename_model_mut(&t) else {
            return;
        };
        if t.column.is_some() && m.selection.selected.is_empty() {
            m.selection.click(&m.indices, t.id, false, false);
        }
        let generation = m.listing_generation;
        self.ensure_focus_visible();
        if let Some(i) = t.column {
            self.s.views.miller.reveal(&self.s.model, i);
        }
        let Some(box_) = self.rename_geometry(&t) else {
            return;
        };
        let text = String::from_utf16_lossy(&t.original);
        record(ctx.diag, "rename_begin", &[("name", &text)]);
        self.s.rename.serial = self.s.rename.serial.wrapping_add(1);
        self.s.rename.editor = Some(Editor {
            serial: self.s.rename.serial,
            target: t,
            generation,
            text,
            cycle: 0,
            box_,
            initial: true,
            select: true,
            keyboard_cues: ctx.ui.input.keyboard_cues,
        });
        let _ = platform::post(ctx.hwnd, WM_RENAME_SYNC);
        ctx.changed(true);
    }
    /// The window's action-log store, created on first use (rename, file
    /// operations or the log page); one per window so panes never race on the file.
    pub(crate) fn rename_log(&mut self) -> Arc<ActionLog> {
        self.w
            .action_log
            .get_or_insert_with(|| {
                let window = self.w.window.clone();
                let tool_window = self.s.log_page.open.then(|| window.clone());
                Arc::new(ActionLog::with_change_hook(
                    self.w.action_log_path.clone(),
                    move || {
                        let raw = window.load(Ordering::Acquire);
                        if raw != 0 {
                            let _ = platform::post(
                                windows::Win32::Foundation::HWND(raw as *mut _),
                                WM_ACTION_LOG,
                            );
                        }
                    },
                    move || {
                        use crate::window::{hub, tool};
                        hub::action_log_changed();
                        // Only this window's Clear uses this worker's local receipt.
                        if let Some(window) = &tool_window {
                            let raw = window.load(Ordering::Acquire);
                            if raw != 0 {
                                let _ = platform::post_with(
                                    windows::Win32::Foundation::HWND(raw as *mut _),
                                    tool::WM_ACTION_LOG_CHANGED,
                                    tool::LOG_CLEAR_WRITTEN,
                                );
                            }
                        }
                    },
                ))
            })
            .clone()
    }
    pub(crate) fn finish_rename(&mut self, ctx: &mut PaneContext<'_>, cancel: bool, _enter: bool) {
        let Some(e) = self.s.rename.take_editor() else {
            return;
        };
        // Resume results that arrived while the editor owned its row.
        if self.in_miller() {
            self.s.rename.window.post(crate::pane::miller::WM_MILLER);
        }
        if !self.s.model.tree.is_empty() {
            self.s.rename.window.post(crate::pane::tree_load::WM_TREE);
        }
        self.s.rename.restore_focus = Some(e.keyboard_cues);
        ctx.ui.input.keyboard_cues = e.keyboard_cues;
        let _ = platform::post(ctx.hwnd, WM_RENAME_SYNC);
        let now = self.now_ms(ctx);
        self.s.rename.quiet.begin(now);
        platform::set_timer(ctx.hwnd, TIMER_RENAME_QUIET, 500);
        ctx.changed(true);
        if cancel {
            return;
        }
        let name = e.text.trim().to_owned();
        if name.encode_utf16().eq(e.target.original.iter().copied()) {
            return;
        }
        if oriel_ops::remote::is_remote(&e.target.path) {
            self.start_job(
                ctx,
                oriel_ops::jobs::JobSpec::Rename {
                    source: e.target.path,
                    new_name: name,
                },
            );
            return;
        }
        record(
            ctx.diag,
            "rename_commit",
            &[
                ("name", &String::from_utf16_lossy(&e.target.original)),
                ("new_name", &name),
            ],
        );
        let log = self.rename_log();
        if let Err(err) = oriel_ops::name::validate(&name) {
            let err = RenameError::Invalid(err);
            log.append(worker::entry(
                &e.target,
                &name,
                Err(&err),
                self.s.model.strings,
            ));
            self.rename_failed(ctx, e.target, &name, &err);
            return;
        }
        let selection = self
            .rename_model(&e.target)
            .map(|m| m.selection.clone())
            .unwrap_or_default();
        // Cancel pre-rename refresh snapshots; the delayed watcher catch-up loads
        // fresh disk state. Never cancel an unrelated navigation's request.
        if same_folder(&self.s.navigation.current, &e.target.folder)
            && self.s.navigation.pending_kind() == Some(NavigationKind::Refresh)
        {
            self.s.load.loader.cancel();
            self.s.load.generation = 0;
            self.s.navigation.fail();
            self.finish_loading(ctx);
        }
        self.s.tree_loads.reset();
        self.s.miller.work.cancel();
        let fallback = e.target.clone();
        let job = worker::Job {
            interaction: self.s.rename.interaction,
            target: e.target,
            name: name.clone(),
            generation: e.generation,
            selection,
        };
        if let Err(err) = self.s.rename.worker.start(
            job,
            log.clone(),
            self.s.model.strings,
            self.s.rename.window.clone(),
        ) {
            let err = RenameError::Other(err.raw_os_error().unwrap_or(1) as u32);
            log.append(worker::entry(
                &fallback,
                &name,
                Err(&err),
                self.s.model.strings,
            ));
            self.rename_failed(ctx, fallback, &name, &err);
        } else {
            self.s.rename.pending += 1;
        }
    }
    fn rename_failed(
        &mut self,
        ctx: &mut PaneContext<'_>,
        target: RenameTarget,
        name: &str,
        err: &RenameError,
    ) {
        record(
            ctx.diag,
            "rename_failed",
            &[("name", &String::from_utf16_lossy(&target.original))],
        );
        let message = self.s.model.strings.rename_error(err, name);
        self.w.shell.message = Some(message.clone());
        self.s.rename.failure = Some(Failure {
            target,
            message,
            layout: None,
        });
        ctx.changed(true);
    }
    pub(crate) fn clear_rename_error(&mut self, ctx: &mut PaneContext<'_>) {
        if let Some(f) = self.s.rename.failure.take() {
            if self.w.shell.message.as_ref() == Some(&f.message) {
                self.w.shell.message = None;
            }
            ctx.changed(true);
        }
    }
    pub(crate) fn poll_rename(&mut self, ctx: &mut PaneContext<'_>) {
        let results: Vec<_> = self.s.rename.worker.rx.try_iter().collect();
        for done in results {
            self.s.rename.pending = self.s.rename.pending.saturating_sub(1);
            let worker::Done { job, outcome } = done;
            let now = self.now_ms(ctx);
            self.s.rename.quiet.begin(now);
            platform::set_timer(ctx.hwnd, TIMER_RENAME_QUIET, 500);
            match outcome {
                Ok(RenameOutcome::Renamed(record_)) => {
                    crate::window::git::invalidate(std::slice::from_ref(&job.target.folder));
                    let moved = vec![(record_.old_path.clone(), record_.new_path.clone())];
                    crate::window::folder_icons::relocate_paths(moved.clone());
                    crate::window::tags::relocate_paths(moved);
                    record(ctx.diag, "rename_done", &[("name", &job.name)]);
                    let unchanged = self.s.rename.interaction == job.interaction;
                    let uia = crate::window::uia::active();
                    let mut name_note = None;
                    if let Some(m) = self.rename_model_mut(&job.target) {
                        let before = if uia {
                            resolve_id(m, &job.target).and_then(|id| {
                                m.entry(id).map(|entry| {
                                    (
                                        id,
                                        String::from_utf16_lossy(
                                            entry.display_name(m.show_file_extensions()),
                                        ),
                                    )
                                })
                            })
                        } else {
                            None
                        };
                        let applied = apply_model(
                            m,
                            &job.target,
                            job.generation,
                            &job.name,
                            unchanged.then_some(&job.selection),
                        );
                        if applied {
                            name_note = before.and_then(|(id, old)| {
                                m.entry(id).map(|entry| {
                                    (
                                        id,
                                        old,
                                        String::from_utf16_lossy(
                                            entry.display_name(m.show_file_extensions()),
                                        ),
                                    )
                                })
                            });
                        }
                    }
                    if let Some((id, old, new)) = name_note {
                        crate::window::uia::renamed(
                            self.s,
                            job.target.column.unwrap_or(0) as u32,
                            id,
                            old,
                            new,
                        );
                    }
                    // Invalidate the actual owning directory even after navigating
                    // away or when a non-current Miller column was renamed. The
                    // loader's existing invalidation cancels its pending request;
                    // re-issue that same navigation below, never another folder.
                    if let Some(parent) = record_.old_path.parent() {
                        if let Err(e) = self.s.load.loader.invalidate(parent) {
                            error(ctx.diag, &format!("rename cache invalidation: {e}"));
                        }
                    }
                    if record_.is_dir {
                        self.s
                            .search
                            .relocate_saved(&record_.old_path, &record_.new_path);
                        self.s.views.miller.relocate(
                            &mut self.s.model,
                            &record_.old_path,
                            &record_.new_path,
                        );
                        self.s
                            .navigation
                            .relocate(&record_.old_path, &record_.new_path);
                        if let Some(p) =
                            relocate(&self.s.load.path, &record_.old_path, &record_.new_path)
                        {
                            self.s.load.path = p;
                        }
                        self.s.miller.relocate(&record_.old_path, &record_.new_path);
                        self.s.tree_loads.reset();
                        self.s.miller.work.invalidate_counts();
                        self.stop_watch(ctx, false);
                        self.clear_miller_watchers();
                        self.schedule_watch(ctx);
                        self.sync_tree_watchers(ctx);
                        self.sync_miller_watchers(ctx);
                        self.post_path_display(ctx);
                    }
                    if let Some(p) = self.s.navigation.loading.clone() {
                        self.load_requested(ctx, p, true);
                    }
                    self.w.ops.history.push(Op::Rename(record_));
                    if self.s.search.active() {
                        self.restart_search(ctx);
                    }
                    self.s.views.active_mut().refresh(&self.s.model);
                    self.rename_relayout(ctx);
                    ctx.changed(true);
                }
                Ok(RenameOutcome::Unchanged) => {}
                Err(err) => self.rename_failed(ctx, job.target, &job.name, &err),
            }
            self.resume_rename_tree_loads(ctx);
        }
    }
    /// Watcher notifications are held during editing, the operation and for 500 ms
    /// afterward. The one catch-up covers unrelated changes in the quiet window.
    pub(crate) fn defer_rename_watch(&mut self, ctx: &mut PaneContext<'_>) -> bool {
        let now = self.now_ms(ctx);
        self.s.rename.defer_watch(now)
    }
    pub(crate) fn rename_quiet_tick(&mut self, ctx: &mut PaneContext<'_>) {
        if self.s.rename.editor.is_some() {
            // A previous edit's timer must not consume this edit's catch-up.
            platform::kill_timer(ctx.hwnd, TIMER_RENAME_QUIET);
            return;
        }
        if self.s.rename.pending > 0 {
            return;
        }
        let now = self.now_ms(ctx);
        let remaining = self.s.rename.quiet.remaining(now);
        if remaining > 0 {
            platform::set_timer(
                ctx.hwnd,
                TIMER_RENAME_QUIET,
                remaining.min(u32::MAX as u64) as u32,
            );
            return;
        }
        platform::kill_timer(ctx.hwnd, TIMER_RENAME_QUIET);
        if self.s.rename.quiet.finish(now) {
            if self.in_miller() {
                self.s.views.miller.invalidate_columns();
                self.s.miller.work.invalidate_counts();
            }
            if self.s.navigation.loading.is_none() {
                self.request_refresh(ctx, false);
            } else {
                self.s.watch.pending = true;
            }
        }
    }
    pub(crate) fn rename_relayout(&mut self, ctx: &mut PaneContext<'_>) {
        let Some(t) = self.s.rename.editor.as_ref().map(|e| e.target.clone()) else {
            return;
        };
        let Some(box_) = self.rename_geometry(&t) else {
            self.finish_rename(ctx, true, false);
            return;
        };
        if let Some(e) = &mut self.s.rename.editor {
            if e.box_ != box_ {
                e.box_ = box_;
                let _ = platform::post(ctx.hwnd, WM_RENAME_SYNC);
            }
        }
    }
    pub(crate) fn prepare_rename(&mut self, ctx: &mut PaneContext<'_>) {
        self.rename_relayout(ctx);
        if let (Some(f), Some(engine)) = (&mut self.s.rename.failure, ctx.text.as_ref()) {
            if f.layout.is_none() {
                let s = ctx.g.dpi() / 96.0;
                let body = self.s.views.active().body();
                // Same wrapped 12 DIP layout as the inline-tree error bubble
                // (its metrics size the bubble; a centred style would not).
                let width = ((body[2] - body[0]) / s - 32.0).clamp(1.0, 340.0);
                f.layout = engine
                    .layout_wrapped(
                        &f.message.encode_utf16().collect::<Vec<_>>(),
                        width,
                        80.0,
                        12.0,
                        4,
                        false,
                    )
                    .ok();
            }
        }
    }
    pub(crate) fn draw_rename_error(&self, frame: &oriel_render::Frame<'_>) {
        let Some(f) = &self.s.rename.failure else {
            return;
        };
        let (Some(box_), Some(text)) = (self.rename_geometry(&f.target), f.layout.as_ref()) else {
            return;
        };
        let s = frame.dpi_scale();
        let bounds = self.s.views.active().body().map(|v| v / s);
        let p = crate::views::tree::error_origin(
            [box_.rect[0] / s, box_.rect[3] / s],
            [text.width() + 16.0, text.height() + 12.0],
            bounds,
        );
        frame.clip(bounds);
        crate::views::tree::draw_error(frame, text, p[0], p[1]);
        frame.unclip();
    }
    pub(crate) fn shutdown_rename(&mut self) {
        self.s.rename.editor = None;
        // One shared 100 ms opportunity for a committed rename and its log.
        // Timeout leaves detached workers owning their inputs; never join them.
        if let Some(log) = &self.w.action_log {
            let _ = self
                .s
                .rename
                .worker
                .shutdown(log, Duration::from_millis(100));
            crate::window::hub::retain_action_log(log.clone());
        }
    }
}

fn resolve_id(m: &FolderModel, t: &RenameTarget) -> Option<u32> {
    let matches = |id| m.path_of(id).is_some_and(|p| same_folder(&p, &t.path));
    if matches(t.id) {
        Some(t.id)
    } else {
        m.indices.iter().copied().find(|&id| matches(id))
    }
}

pub(super) fn apply_model(
    m: &mut FolderModel,
    t: &RenameTarget,
    generation: u64,
    name: &str,
    selection: Option<&super::super::selection::Selection>,
) -> bool {
    if m.listing_generation != generation || !same_folder(&m.root, &t.folder) {
        return false;
    }
    resolve_id(m, t).is_some_and(|id| m.rename_item(id, name, selection).is_some())
}
