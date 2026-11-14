//! Native timer wiring for the shared pure marquee controller.
use super::*;
use crate::views::marquee::{edge_step, Phase};
pub(crate) const TIMER_MARQUEE: usize = 9;
impl Pane {
    pub(crate) fn marquee_pending(&self) -> bool {
        self.marquee.phase() != Phase::Inactive
    }
    fn sync_marquee_timer(&mut self, ctx: &PaneContext<'_>) {
        let active = self.marquee.phase() == Phase::Active;
        if active && !self.marquee_timer {
            self.marquee_timer = platform::set_timer(ctx.hwnd, TIMER_MARQUEE, 16) != 0;
            if !self.marquee_timer {
                error(ctx.diag, "marquee timer failed");
            }
        } else if !active && self.marquee_timer {
            platform::kill_timer(ctx.hwnd, TIMER_MARQUEE);
            self.marquee_timer = false;
        }
    }
    pub(crate) fn finish_marquee(&mut self, ctx: &mut PaneContext<'_>) {
        let changed = self.marquee.finish();
        self.sync_marquee_timer(ctx);
        ctx.changed(changed);
    }
    pub(crate) fn release_marquee(&mut self, ctx: &mut PaneContext<'_>) {
        let pending = self.marquee_pending();
        let click = self.marquee.phase() == Phase::Starting
            && self.marquee_cancel_generation == ctx.ui.input.cancel_generation
            && !self.marquee.model_changed(self.interaction_model());
        if self.marquee_cancel_generation != ctx.ui.input.cancel_generation {
            self.marquee.finish();
        }
        if self.in_miller() {
            self.marquee
                .release_in_view(self.views.miller.active_model_mut(&mut self.model));
        } else {
            self.marquee.release_in_view(&mut self.model);
        }
        self.sync_marquee_timer(ctx);
        if self.in_miller() && click && pending {
            self.miller_selection_changed(ctx);
        }
        ctx.changed(pending);
    }
    pub(crate) fn move_marquee(&mut self, ctx: &mut PaneContext<'_>, p: [f32; 2]) {
        let phase = self.marquee.phase();
        let miller = self.in_miller();
        let mut detached = if miller {
            self.views.miller.take_active()
        } else {
            None
        };
        let model = detached.as_mut().unwrap_or(&mut self.model);
        let changed = self
            .marquee
            .update_view(self.views.active(), model, p, ctx.g.dpi() / 96.0);
        let started = phase == Phase::Starting && self.marquee.phase() == Phase::Active;
        if started {
            model.double_click = Default::default();
        }
        if miller {
            self.views.miller.restore_active(detached);
            if started {
                self.cancel_miller_load(ctx, None);
            }
        }
        self.sync_marquee_timer(ctx);
        ctx.changed(changed);
    }
    pub(crate) fn marquee_tick(&mut self, ctx: &mut PaneContext<'_>) {
        if self.marquee.phase() != Phase::Active {
            self.sync_marquee_timer(ctx);
            return;
        }
        if !self.marquee_pending()
            || self.marquee.model_changed(self.interaction_model())
            || self.marquee_cancel_generation != ctx.ui.input.cancel_generation
        {
            self.finish_marquee(ctx);
            return;
        }
        let view = self.views.active();
        let body = view.body();
        let axis = usize::from(self.views.mode != crate::views::ViewMode::List);
        let scale = ctx.g.dpi() / 96.0;
        let step = edge_step(
            self.marquee.pointer[axis],
            body[axis],
            body[axis + 2],
            scale,
        );
        if step != 0.0 {
            self.views
                .active_mut()
                .bench_scroll(&self.model, step / scale);
        }
        self.move_marquee(ctx, self.marquee.pointer);
    }
    pub(crate) fn draw_marquee(&self, frame: &Frame<'_>, scale: f32) {
        let Some(r) = self.marquee.rect() else {
            return;
        };
        let view = self.views.active();
        let body = view.body();
        let offset = view.scroll_offset();
        let r = [
            r[0] + body[0] - offset[0],
            r[1] + body[1] - offset[1],
            r[2] + body[0] - offset[0],
            r[3] + body[1] - offset[1],
        ]
        .map(|n| n / scale);
        frame.clip(body.map(|n| n / scale));
        frame.selection_rect(r, crate::theme::marquee_highlight());
        frame.unclip();
    }
}
