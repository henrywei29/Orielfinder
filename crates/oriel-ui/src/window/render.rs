use super::*;
use crate::{
    demo::{Bank, Demo, Slot},
    theme,
    workspace::{multi::LIMIT, PaneId, Workspace},
};

#[derive(Clone, Copy)]
struct PanePaint {
    id: PaneId,
    bank: Bank,
    clip: Option<[f32; 4]>,
    editing: bool,
}

fn draw_panes(
    frame: &Frame<'_>,
    ui: &Demo,
    split: &split::SplitState,
    win: &mut WindowState,
    panes: [Option<PanePaint>; LIMIT],
    client: [f32; 2],
    active_id: PaneId,
) {
    for PanePaint {
        id,
        bank,
        clip,
        editing,
    } in panes.into_iter().flatten()
    {
        let Some(state) = win.panes.get_mut(id) else {
            continue;
        };
        if let Some(rect) = clip {
            frame.clip(rect);
            frame.fill(rect, theme::palette().content.rgb);
            ui.draw_multi_bank(frame, bank);
        }
        let pane = Pane {
            s: state,
            w: &mut win.services,
        };
        let active = id == active_id;
        pane.draw_pane(frame, ui, &bank, client, active, editing);
        if let Some(rect) = clip {
            split.draw_multi_pane_chrome(frame, ui, bank, rect, pane.s, active);
            frame.unclip();
        }
    }
}

impl App {
    /// Snapshot in paint order. A floating workspace uses its stored z-order.
    fn pane_paint_order(&self) -> [Option<PanePaint>; LIMIT] {
        let mut out = [None; LIMIT];
        let workspace = &self.win.panes.active_tab().workspace;
        if matches!(workspace, Workspace::Multi { .. }) {
            for (entry, slot) in out.iter_mut().zip(self.ui.multi_draw_order()) {
                let Slot::Multi(index) = slot else { continue };
                if let Some((id, rect)) = workspace
                    .pane_at_index(index)
                    .zip(self.ui.column_rect(slot))
                {
                    *entry = Some(PanePaint {
                        id,
                        bank: self.ui.bank(slot),
                        clip: Some(self.ui.dip_rect(rect)),
                        editing: self.edit_owner == Some(id),
                    });
                }
            }
        } else {
            for (entry, id) in out.iter_mut().zip(workspace.pane_ids()) {
                *entry = Some(PanePaint {
                    id,
                    bank: self.ui.bank(self.slot_of(id)),
                    clip: None,
                    editing: self.edit_owner == Some(id),
                });
            }
        }
        out
    }

    pub(super) fn paint(&mut self) {
        if self.closing || self.render_suspended {
            self.dirty = false;
            return;
        }
        self.dirty = false;
        if self.first_frame {
            self.apply_appearance_assets();
        }
        let frame_started = std::time::Instant::now();
        if self.first_frame && appearance::rebuilds_pending() != 0 {
            appearance::palette_frame(&self.diag, &self.no.to_string());
        }
        self.refresh_preview_inputs();
        self.sync_git_inputs();
        self.prepare_git();
        // Every visible pane prepares (M5.7 classic split: the inactive pane
        // first, so the active pane's window-level state — status — wins).
        let active_id = self.win.panes.active_id();
        let visible: [_; LIMIT] =
            std::array::from_fn(|index| self.win.panes.active_tab().workspace.pane_at_index(index));
        for id in visible.into_iter().flatten().filter(|&id| id != active_id) {
            self.on_pane(id, |p, ctx| {
                p.prepare_details(ctx);
            });
        }
        let list_drawable = self.with_pane(|p, ctx| p.prepare_details(ctx));
        self.sync_quick_look();
        // A loader result can deliver a tab request during preparation.
        let active_id = self.win.panes.active_id();
        let visible: [_; LIMIT] =
            std::array::from_fn(|index| self.win.panes.active_tab().workspace.pane_at_index(index));
        if let Some(kind) = self.tool {
            if let Some(engine) = self.text.as_ref().filter(|_| self.tool_caption.is_none()) {
                match tool::Caption::new(engine, kind) {
                    Ok(caption) => self.tool_caption = Some(caption),
                    Err(e) => error(&self.diag, &format!("tool caption: {e}")),
                }
            }
        } else {
            for id in visible.into_iter().flatten() {
                self.on_pane(id, |p, ctx| p.prepare_navigation(ctx));
            }
            self.with_pane(|p, ctx| p.prepare_overlays(ctx));
            self.prepare_tab_strip();
            self.prepare_sidebar();
            self.prepare_command_bar();
            self.prepare_search();
            self.prepare_split();
            self.prepare_preview();
            self.prepare_shelf();
            self.prepare_palette();
            self.prepare_help();
            if let Some(engine) = &self.text {
                let scale = self.g.dpi().max(96.) / 96.;
                if let Err(e) = self.nav_popup.prepare(
                    engine,
                    [
                        self.geometry.width as f32 / scale,
                        self.geometry.height as f32 / scale,
                    ],
                ) {
                    error(&self.diag, &format!("navigation popup text: {e}"));
                }
            }
        }
        let prepare_cpu = frame_started.elapsed();
        let geometry = &self.geometry;
        let hover = self.hover;
        let pressed = self.pressed;
        // SAFETY: live UI-owned HWND; IsZoomed does not retain or mutate app state.
        let zoomed = unsafe { IsZoomed(self.hwnd).as_bool() };
        #[cfg(not(feature = "release"))]
        let inject = std::mem::take(&mut self.inject_loss);
        #[cfg(feature = "release")]
        let inject = false;
        let dpi = self.g.dpi();
        let display_list = self.ui.display_list();
        let prep_cpu = frame_started.elapsed();
        let active_index = self.win.panes.active_tab;
        let active_kind = self.win.active().tab_kind();
        let sidebar_tooltip = self.tool.is_none() && !self.strip_blocked();
        let sidebar = &self.sidebar;
        let command_bar = &self.command_bar;
        let search = &self.search;
        let bar = self.bar_layout();
        let first_frame = self.first_frame;
        let chrome = self.split_chrome();
        let banks = self.pane_paint_order();
        let multi = matches!(
            self.win.panes.active_tab().workspace,
            Workspace::Multi { .. }
        );
        let split = &self.split;
        let win = &mut self.win;
        let ui = &self.ui;
        let client = [
            geometry.width as f32 * 96.0 / dpi,
            geometry.height as f32 * 96.0 / dpi,
        ];
        let strip = &self.tabs;
        match self.g.draw(
            |frame| {
                if self.tool.is_none() {
                    sidebar.draw(frame, geometry, dpi);
                }
                paint_caption(
                    frame,
                    geometry,
                    hover,
                    pressed,
                    zoomed,
                    dpi,
                    self.window_active,
                );
                frame.display_list(&display_list);
                if self.tool.is_none() {
                    command_bar.draw(frame, &bar, dpi / 96.0, first_frame);
                    search.draw(frame);
                    tab_strip::draw_tab_strip(frame, strip, active_index, active_kind);
                } else if let Some(title) = &self.tool_caption {
                    title.draw(frame, geometry.buttons[0].left as f32 * 96.0 / dpi);
                }
                draw_panes(frame, ui, split, win, banks, client, active_id);
                if let Some(chrome) = &chrome {
                    split.draw_chrome(frame, chrome);
                }
                if multi {
                    split.draw_multi_dividers(frame, ui);
                    if let Some(id) = split.hover_pane.filter(|&id| id != active_id) {
                        if let Some(state) = win.panes.get_mut(id) {
                            let pane = Pane {
                                s: state,
                                w: &mut win.services,
                            };
                            pane.draw_multi_overlays(frame, ui, client, false, true);
                        }
                    }
                }
                if let Some(state) = win.panes.get_mut(active_id) {
                    let pane = Pane {
                        s: state,
                        w: &mut win.services,
                    };
                    self.shelf.draw(frame, &pane.s.model.icons);
                    // Progress panel, toast and modal dialogs sit above every pane.
                    if multi {
                        pane.draw_multi_overlays(
                            frame,
                            ui,
                            client,
                            true,
                            split.hover_pane == Some(active_id),
                        );
                    } else if ui.has_headers() {
                        pane.s.address.draw_path_error(frame, client);
                    }
                    pane.draw_overlays(frame);
                }
                if sidebar_tooltip {
                    command_bar.draw_tooltip(frame, &bar, client);
                    search.draw_tooltip(frame, client);
                }
                if self.tool.is_none() {
                    tab_strip::draw_tab_tooltip(frame, strip, client[0]);
                }
                if sidebar_tooltip {
                    sidebar.draw_tooltip(frame, client);
                }
                self.nav_popup.draw(frame, client);
                if ui.input.keyboard_cues
                    && !self.nav_popup.popup.is_open()
                    && !self.palette.is_open()
                    && self.help.is_none()
                {
                    uia::chrome::draw_focus(frame);
                }
                self.palette.draw(frame, client);
                if let Some(help) = &self.help {
                    help.draw(frame, client);
                }
            },
            inject,
        ) {
            Ok(()) => {
                self.nav_popup.painted(&self.diag);
                if self.theme_painted_generation != self.appearance.generation {
                    self.theme_painted_generation = self.appearance.generation;
                    appearance::painted(&self.diag, &self.no.to_string(), &self.appearance);
                }
                self.shelf
                    .painted(&self.diag, prep_cpu + self.g.submission_cpu);
                self.anim_painted(prep_cpu + self.g.submission_cpu);
                let snapshot_ms = self
                    .tool
                    .is_none()
                    .then(|| self.sidebar.snapshot_paint_ms(client[1]))
                    .flatten()
                    .or_else(|| {
                        banks
                            .iter()
                            .flatten()
                            .filter_map(|p| self.win.panes.get(p.id))
                            .filter(|s| {
                                !s.log_page.open
                                    && s.location == crate::pane::special::Location::Home
                            })
                            .find_map(|s| s.home_page.snapshot_paint_ms())
                    });
                if let Some(ms) = snapshot_ms {
                    record(
                        &self.diag,
                        "favorites_snapshot_painted",
                        &[("ms", &ms.to_string())],
                    );
                }
                self.palette.painted(&self.diag, self.hwnd);
                if let Some(help) = &mut self.help {
                    help.painted(&self.diag);
                }
                let presented = self
                    .diag
                    .try_borrow()
                    .map_or(Duration::ZERO, |d| d.clock.elapsed());
                if self.lang_painted_generation != self.language.generation {
                    self.lang_painted_generation = self.language.generation;
                    record_at(
                        &self.diag,
                        "language_painted",
                        presented,
                        &[
                            ("target", &self.no.to_string()),
                            ("lang", self.win.active().model.strings.lang().code()),
                            ("generation", &self.language.generation.to_string()),
                        ],
                    );
                }
                if self.g.is_gpu() {
                    self.recovery_pending = false;
                }
                if self.g.upload_deferred() && !self.win.active_pane().frame_driven() {
                    // Icon uploads are capped per frame; finish them next frame
                    // (an active animation already schedules that frame).
                    invalidate(self.hwnd);
                }
                if !self.first_frame {
                    // Initial language is part of startup, not a live-switch sample.
                    self.first_frame = true;
                    uia::auxiliary::first_frame(self.hwnd);
                    self.first_frame_at = Some(std::time::Instant::now());
                    record_at(&self.diag, "first_frame", presented, &[]);
                    // M9.13: the effective animation switch (setting + Windows)
                    // is resolved after the first frame, never before it.
                    self.anim_refresh_switch("first_frame");
                    self.start_appearance_assets();
                    appearance::apply_native(self.hwnd, &self.appearance.palette, &self.diag);
                    language::apply_native();
                    static ZIP_INIT: std::sync::Once = std::sync::Once::new();
                    ZIP_INIT.call_once(|| {
                        oriel_fs::archive::set_code_page(self.settings.zip_legacy_code_page());
                        #[cfg(not(feature = "release"))]
                        oriel_fs::archive::observe_lists(|m| {
                            if let Some(t) = m.index_time {
                                hub::hub_event(
                                    "archive_index",
                                    &[
                                        ("entries", &m.indexed.to_string()),
                                        ("ms", &(t.as_secs_f64() * 1000.).to_string()),
                                        ("bytes", &m.bytes.to_string()),
                                        ("codepage", &m.codepage.to_string()),
                                    ],
                                );
                            }
                            hub::hub_event(
                                "archive_list",
                                &[
                                    ("ms", &(m.list_time.as_secs_f64() * 1000.).to_string()),
                                    ("entries", &m.entries.to_string()),
                                    ("from_cache", &m.from_cache.to_string()),
                                ],
                            );
                        });
                    });
                    invalidate(self.hwnd);
                    if self.tool.is_none() {
                        let pane = self.win.active();
                        if pane.load.generation == 0
                            && pane.location == crate::pane::special::Location::Folder
                            && (pane
                                .load
                                .path
                                .as_os_str()
                                .as_encoded_bytes()
                                .starts_with(br"\\")
                                || oriel_core::location::VirtualLocation::from_path(
                                    &pane.load.path,
                                )
                                .is_some())
                        {
                            self.with_pane(|p, ctx| {
                                let path = p.s.load.path.clone();
                                p.s.navigation.request(
                                    path.clone(),
                                    crate::pane::navigation::NavigationKind::Refresh,
                                    None,
                                );
                                p.s.address.pending_path = Some(path.clone());
                                p.load_requested(ctx, path, false)
                            });
                        }
                        preview::pdf::prewarm();
                        let _ = platform::post(self.hwnd, WM_CREATE_EDIT);
                    }
                }
                let media_frame = self.preview_painted(
                    prep_cpu + self.g.submission_cpu,
                    presented,
                    #[cfg(not(feature = "release"))]
                    frame_started,
                );
                self.search_painted();
                if self.g.is_gpu() && !self.first_gpu_frame {
                    self.first_gpu_frame = true;
                    record(&self.diag, "first_gpu_frame", &[]);
                    self.arm_quick_look_prewarm();
                }
                self.finish_lazy_frame(active_id, list_drawable);
                let sample = crate::details::bench::Sample {
                    cpu: prep_cpu + self.g.submission_cpu,
                    prepare: prepare_cpu,
                    draw: self.g.submission_cpu,
                    layouts_created: self.win.active().views.active().layouts_created(),
                };
                self.list_frame_finished(
                    list_drawable,
                    sample,
                    frame_started,
                    presented,
                    media_frame,
                );
                #[cfg(not(feature = "release"))]
                self.hold_frame(list_drawable, sample, frame_started);
                self.tab_frame_finished();
            }
            Err(failure) => {
                self.anim_sync();
                if self.first_frame {
                    self.handle_device_error(failure);
                } else {
                    self.render_suspended = true;
                    error(
                        &self.diag,
                        &format!("software first frame {}: {}", failure.source, failure.error),
                    );
                }
            }
        }
    }
    pub(super) fn handle_device_error(&mut self, failure: DrawError) {
        #[cfg(not(feature = "release"))]
        self.abort_hold_on_render_error();
        let hr = format!("0x{:08X}", failure.error.code().0 as u32);
        let removed = self.g.removed_reason();
        record(
            &self.diag,
            "device_lost",
            &[
                ("source", failure.source),
                ("hresult", &hr),
                ("removed_reason", &removed),
            ],
        );
        error(
            &self.diag,
            &format!("{} failed: {hr}; removed_reason={removed}", failure.source),
        );
        self.dirty = false;
        if self.recovery_pending {
            self.render_suspended = true;
            error(
                &self.diag,
                "device recovery frame failed; automatic redraw/recovery stopped",
            );
            if self.exit_after_first_frame {
                post_close(self.hwnd);
            }
            return;
        }
        self.rebuild_gpu();
    }
    pub(super) fn rebuild_gpu(&mut self) {
        // SAFETY: monitor lookup only, no graphics work during WM_WINDOWPOSCHANGED.
        let monitor = unsafe { MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST) };
        self.monitor = monitor;
        match self.g.recover(monitor) {
            Ok(()) => {
                self.recovery_pending = true;
                self.render_suspended = false;
                self.dirty = true;
                record(
                    &self.diag,
                    "device_recovery",
                    &[("adapter", &self.g.adapter_name)],
                );
                invalidate(self.hwnd);
            }
            Err(e) => {
                #[cfg(not(feature = "release"))]
                self.abort_hold_on_render_error();
                error(
                    &self.diag,
                    &format!(
                        "device recovery failed: {e}; staying on software, no automatic retry"
                    ),
                );
                record(&self.diag, "device_recovery_failed", &[]);
                self.render_suspended = true;
                // Draw the software fallback once. Failed fallback remains suspended.
                let dpi = self.g.dpi();
                let display_list = self.ui.display_list();
                let active_index = self.win.panes.active_tab;
                let active_kind = self.win.active().tab_kind();
                let bar = self.bar_layout();
                let multi = matches!(
                    self.win.panes.active_tab().workspace,
                    Workspace::Multi { .. }
                );
                let banks = multi.then(|| self.pane_paint_order());
                let client = [
                    self.geometry.width as f32 * 96.0 / dpi,
                    self.geometry.height as f32 * 96.0 / dpi,
                ];
                let active_id = self.win.panes.active_id();
                let ui = &self.ui;
                let split = &self.split;
                let win = &mut self.win;
                let fallback = self
                    .g
                    .draw(
                        |f| {
                            self.sidebar.draw(f, &self.geometry, dpi);
                            paint_caption(
                                f,
                                &self.geometry,
                                self.hover,
                                self.pressed,
                                false,
                                dpi,
                                self.window_active,
                            );
                            f.display_list(&display_list);
                            self.command_bar.draw(f, &bar, dpi / 96.0, self.first_frame);
                            self.search.draw(f);
                            if self.tool.is_none() {
                                tab_strip::draw_tab_strip(f, &self.tabs, active_index, active_kind);
                            } else if let Some(title) = &self.tool_caption {
                                title.draw(f, self.geometry.buttons[0].left as f32 * 96.0 / dpi);
                            }
                            if let Some(banks) = banks {
                                draw_panes(f, ui, split, win, banks, client, active_id);
                                split.draw_multi_dividers(f, ui);
                                win.services.status.draw(f);
                            } else {
                                let pane = Pane {
                                    s: win.panes.active_mut(),
                                    w: &mut win.services,
                                };
                                pane.draw_fallback(f, ui.input.active);
                            }
                        },
                        false,
                    )
                    .map_err(|e| error(&self.diag, &format!("software fallback: {}", e.error)));
                // A working software target may redraw on demand; only hardware
                // recovery is latched until an explicit topology change.
                self.render_suspended = fallback.is_err();
                self.recovery_pending = true;
                if self.exit_after_first_frame {
                    post_close(self.hwnd);
                }
            }
        }
    }
    pub(super) fn poll_gpu(&mut self) {
        let result = self.gpu_rx.as_ref().map(|rx| rx.try_recv());
        let Some(Ok(result)) = result else {
            return;
        };
        self.gpu_rx = None;
        self.gpu_finished = true;
        let result = result.and_then(|gpu| self.g.upgrade(gpu));
        match result {
            Ok(()) => {
                record(
                    &self.diag,
                    "gpu_ready",
                    &[("adapter", &self.g.adapter_name)],
                );
                self.dirty = true;
                // A monitor move while the device worker ran must not leave an old adapter active.
                self.monitor_dirty = true;
                self.schedule_monitor(false);
            }
            Err(e) => {
                error(
                    &self.diag,
                    &format!("GPU unavailable, keeping software: {e}"),
                );
                record(&self.diag, "gpu_unavailable", &[]);
                self.dirty = true;
            }
        }
    }
    pub(super) fn schedule_monitor(&mut self, topology: bool) {
        // SAFETY: borrowed live window; compare handles only on the hot move path.
        let current = unsafe { MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST) };
        if !topology && current == self.monitor && !self.monitor_dirty {
            return;
        }
        self.monitor = current;
        self.monitor_dirty = true;
        self.topology_changed |= topology;
        if self.in_size_move || self.monitor_posted {
            return;
        }
        self.monitor_posted = true;
        // SAFETY: payload-free work deferred until after the move handler returns.
        unsafe {
            let _ = PostMessageW(self.hwnd, WM_MONITOR, WPARAM(0), LPARAM(0));
        }
    }
    pub(super) fn check_monitor(&mut self) {
        self.monitor_posted = false;
        if self.in_size_move {
            return;
        }
        let force = std::mem::take(&mut self.topology_changed);
        if self.gpu_rx.is_some() {
            self.topology_changed |= force;
            return;
        }
        self.monitor_dirty = false;
        let desired = adapter_luid(self.monitor).unwrap_or([0, 0]);
        if force || desired != self.g.adapter_luid {
            self.rebuild_gpu();
        }
    }
    pub(super) fn poll_retention(&mut self) {
        if let Some(Ok(result)) = self.retention_rx.as_ref().map(|rx| rx.try_recv()) {
            self.retention_rx = None;
            if let Err(e) = result {
                if let Ok(mut d) = self.diag.try_borrow_mut() {
                    let _ = d.log.warn(&format!("log retention: {e}"));
                }
            }
        }
    }
}
