//! M9.13 main-window animation clock (12 §动画总表): one frame timer (52) for
//! every decorative animation of this window — Toast A5 / A6, Miller entrance
//! A1 / A2, Home card shadow A11, `UnifiedButton` hover fades A15 and the Shelf
//! A7–A10. It runs only while one of them has unfinished state: every paint ends
//! with [`App::anim_sync`], which arms the timer on the idle → busy edge and
//! kills it on the busy → idle edge. Timer 53 is reserved for this clock.
//!
//! The A3 / A4 Miller scrolls share the pane's scroll axis (and timer 2) with
//! wheel scrolling; they obey the same switch and are reported as `miller_scroll`.
use super::*;
use crate::anim::{Clock, TimerChange};
use std::time::{Duration, Instant};

pub(super) const TIMER_FRAME: usize = 52;
/// Reserved with the clock (prd id table: `52`–`53` M9.13); not armed.
#[allow(dead_code)]
pub(super) const TIMER_RESERVED: usize = 53;
/// Fallback `WM_TIMER` period only: armed, the clock ticks from `frame_pump`
/// at the display refresh rate (WM_TIMER really fires about every 15.6 ms).
const FRAME_MS: u32 = 10;
const MAX_NAMES: usize = 8;

#[derive(Default)]
pub(super) struct State {
    clock: Clock,
    /// The next paint is an animation frame (perf `anim_frame`).
    frame_pending: bool,
    /// The effective switch was resolved once (after the first frame).
    resolved: bool,
}

/// Running animation names without a per-frame allocation.
struct Names {
    list: [&'static str; MAX_NAMES],
    len: usize,
}
impl Names {
    fn push(&mut self, name: &'static str) {
        if self.len < MAX_NAMES && !self.list[..self.len].contains(&name) {
            self.list[self.len] = name;
            self.len += 1;
        }
    }
    fn as_slice(&self) -> &[&'static str] {
        &self.list[..self.len]
    }
}

impl App {
    /// The visible panes without allocating (runs on every paint).
    fn anim_panes(&self) -> [Option<crate::workspace::PaneId>; crate::workspace::multi::LIMIT] {
        let workspace = &self.win.panes.active_tab().workspace;
        std::array::from_fn(|index| workspace.pane_at_index(index))
    }
    fn miller_scrolling(&self) -> bool {
        self.anim_panes().into_iter().flatten().any(|id| {
            self.win
                .panes
                .get(id)
                .is_some_and(|s| s.views.miller.scrolling_x())
        })
    }
    fn anim_names(&self) -> Names {
        let mut names = Names {
            list: [""; MAX_NAMES],
            len: 0,
        };
        if self.win.services.ops.toast.animating() {
            names.push("toast");
        }
        for id in self.anim_panes().into_iter().flatten() {
            if let Some(s) = self.win.panes.get(id) {
                if s.views.miller.entrance_active() {
                    names.push("miller");
                }
                if s.location == crate::pane::special::Location::Home
                    && s.home_page.hover.animating()
                {
                    names.push("home");
                }
                if s.location == crate::pane::special::Location::Folder
                    && s.views.mode == crate::views::ViewMode::Details
                    && s.views.details.shows_size()
                    && s.model.panel.page(s.model.indices.len()) == crate::pane::state::Page::Rows
                    && !s.model.folder_sizes_pending.is_empty()
                    && crate::anim::enabled()
                {
                    names.push("folder_size");
                }
            }
        }
        if self.shelf_animating() {
            names.push("shelf");
        }
        if self.sidebar.sliding() {
            names.push("sidebar");
        }
        if self.command_bar.fade.active() || self.tabs.fade.active() || self.sidebar.fade.active() {
            names.push("button");
        }
        names
    }

    /// Arms / kills the frame timer to match what is running (every paint).
    pub(super) fn anim_sync(&mut self) {
        let names = self.anim_names();
        match self.anim.clock.sync(names.as_slice()) {
            TimerChange::Arm => {
                if platform::set_timer(self.hwnd, TIMER_FRAME, FRAME_MS) == 0 {
                    self.anim.clock.disarm();
                }
            }
            TimerChange::Kill => platform::kill_timer(self.hwnd, TIMER_FRAME),
            TimerChange::Keep => {}
        }
    }

    /// Timer 52: advance every running animation; the last frame writes the
    /// end state, the paint it requests then stops the clock.
    pub(super) fn anim_frame(&mut self) {
        if !self.anim.clock.tick() {
            platform::kill_timer(self.hwnd, TIMER_FRAME);
            return;
        }
        if self.closing || self.render_suspended {
            self.anim_finish_all();
            self.anim_sync();
            return;
        }
        self.win.services.ops.toast.frame(Instant::now());
        let hover_now = crate::anim::now_ms();
        for id in self.anim_panes().into_iter().flatten() {
            if let Some(s) = self.win.panes.get_mut(id) {
                s.views.miller.entrance_tick();
                if s.home_page.hover.animating() {
                    s.home_page.hover.tick(hover_now);
                }
                if s.location == crate::pane::special::Location::Folder
                    && s.views.mode == crate::views::ViewMode::Details
                    && !s.model.folder_sizes_pending.is_empty()
                {
                    s.model.folder_size_phase = hover_now as f32 * 0.006;
                }
            }
        }
        self.shelf_anim_frame();
        self.command_bar.fade.tick(hover_now);
        self.tabs.fade.tick(hover_now);
        self.sidebar.fade.tick(hover_now);
        self.sidebar_tick(hover_now, true);
        self.anim.frame_pending = true;
        changed(self, true);
    }

    /// After a presented frame: `anim_frame { name, cpu_us }` per running
    /// animation (timer frames and Miller scroll frames), then clock sync.
    pub(super) fn anim_painted(&mut self, cpu: Duration) {
        let clock_frame = std::mem::take(&mut self.anim.frame_pending);
        let scrolling = self.miller_scrolling();
        if clock_frame || scrolling {
            let cpu_us = cpu.as_micros().to_string();
            if clock_frame {
                self.anim.clock.painted();
                for name in self.anim.clock.running() {
                    record(
                        &self.diag,
                        "anim_frame",
                        &[("name", name), ("cpu_us", &cpu_us)],
                    );
                }
            }
            if scrolling {
                record(
                    &self.diag,
                    "anim_frame",
                    &[("name", "miller_scroll"), ("cpu_us", &cpu_us)],
                );
            }
        }
        self.anim_sync();
    }

    /// Cancel: every running animation jumps to its end state.
    fn anim_finish_all(&mut self) {
        self.win.services.ops.toast.finish_animation();
        for id in self.anim_panes().into_iter().flatten() {
            if let Some(s) = self.win.panes.get_mut(id) {
                s.views.miller.finish_animations();
                s.home_page.hover.finish();
            }
        }
        self.finish_shelf_animation();
        self.command_bar.fade.finish();
        self.tabs.fade.finish();
        self.sidebar.fade.finish();
        self.sidebar_tick(crate::anim::now_ms(), false);
    }

    /// Re-resolves the effective switch (`AnimationsEnabled` and Windows "show
    /// animations", prd decision 8) for this UI thread; off → end states now.
    pub(super) fn anim_refresh_switch(&mut self, reason: &str) {
        let on = appearance::animations_enabled(&self.settings);
        let was = crate::anim::enabled();
        crate::anim::set_enabled(on);
        let first = !std::mem::replace(&mut self.anim.resolved, true);
        if !on {
            self.anim_finish_all();
        }
        if was != on {
            for id in self.anim_panes().into_iter().flatten() {
                if let Some(s) = self.win.panes.get_mut(id) {
                    if !s.model.folder_sizes_pending.is_empty() {
                        s.model.size_generation += 1;
                    }
                }
            }
        }
        if first || was != on {
            record(
                &self.diag,
                "anim_switch",
                &[
                    ("enabled", if on { "1" } else { "0" }),
                    ("setting", bool01(self.settings.animations_enabled())),
                    ("reason", reason),
                ],
            );
        }
        if !on {
            changed(self, true);
        }
    }

    #[cfg(not(feature = "release"))]
    pub(super) fn test_anim(&mut self, step: &str) {
        if step == "state" {
            let names = self.anim_names();
            let scrolling = self.miller_scrolling();
            record(
                &self.diag,
                "anim_state",
                &[
                    ("running", &names.as_slice().join(",")),
                    ("ticks", &self.anim.clock.ticks().to_string()),
                    ("frames", &self.anim.clock.frames().to_string()),
                    ("armed", bool01(self.anim.clock.armed())),
                    ("enabled", bool01(crate::anim::enabled())),
                    ("setting", bool01(self.settings.animations_enabled())),
                    ("miller_scroll", bool01(scrolling)),
                ],
            );
        } else if let Some(v) = step
            .strip_prefix("set:")
            .filter(|v| matches!(*v, "0" | "1"))
        {
            // The real setting through the single write path + broadcast.
            if let Err(e) = self.store.set(
                oriel_core::settings::KEY_ANIMATIONS_ENABLED,
                (v == "1").into(),
            ) {
                error(&self.diag, &e.to_string());
            }
        } else if let Some(arg) = step.strip_prefix("demo:") {
            self.test_anim_demo(arg);
        }
    }

    /// Dev triggers for the perf runs: `toast`, `open-home`, `home:<i|none>`,
    /// `button:<i|none>` (command-bar button), `disk:<x,y>` (DIP), `tab:<new|none>`.
    #[cfg(not(feature = "release"))]
    fn test_anim_demo(&mut self, arg: &str) {
        let (what, value) = arg.split_once(':').unwrap_or((arg, ""));
        let index = value.parse::<usize>().ok();
        match what {
            "toast" => self.with_pane(|p, ctx| {
                p.toast(
                    ctx,
                    "anim demo",
                    crate::pane::toast::ToastKind::Info,
                    Some(Duration::from_millis(500)),
                )
            }),
            "open-home" => self.tab_request(super::tabs::TabRequest::NewHome),
            "home" => self.with_pane(|p, ctx| p.test_home_hover(ctx, index)),
            "button" => self.test_bar_hover(index),
            "disk" => self.with_pane(|p, ctx| p.test_disk_hover(ctx, value)),
            "tab" => {
                self.strip_hover((value == "new").then_some(crate::workspace::tabs::StripHit::New))
            }
            _ => return,
        }
        changed(self, true);
    }
}

fn bool01(v: bool) -> &'static str {
    if v {
        "1"
    } else {
        "0"
    }
}
