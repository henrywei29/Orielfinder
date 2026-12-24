use super::*;
fn gpu_delay(list_presented: bool, since_first_frame: std::time::Duration) -> std::time::Duration {
    if list_presented {
        std::time::Duration::ZERO
    } else {
        std::time::Duration::from_millis(150).saturating_sub(since_first_frame)
    }
}
fn auto_exit_ready(list_presented: bool, gpu_frame: bool, software_failure: bool) -> bool {
    list_presented && (gpu_frame || software_failure)
}
impl App {
    pub(super) fn start_gpu_if_ready(&mut self) {
        if self.closing || !self.first_frame || self.gpu_rx.is_some() || self.gpu_finished {
            return;
        }
        self.gpu_waiting = true;
        let elapsed = self.first_frame_at.map_or(Duration::ZERO, |t| t.elapsed());
        let delay = gpu_delay(self.win.services.first_list_frame, elapsed);
        if !delay.is_zero() {
            // SAFETY: local one-shot cap, no callback; repeated requests keep the
            // same first-frame deadline rather than extending the waiting time.
            if unsafe {
                SetTimer(
                    self.hwnd,
                    TIMER_GPU_CAP,
                    delay.as_millis().max(1) as u32,
                    None,
                )
            } != 0
            {
                return;
            }
            super::error(
                &self.diag,
                "GPU deferral timer failed; releasing GPU startup",
            );
        }
        // SAFETY: local timer is no longer needed after releasing startup.
        unsafe {
            let _ = KillTimer(self.hwnd, TIMER_GPU_CAP);
        }
        self.gpu_waiting = false;
        super::record(&self.diag, "gpu_init_started", &[]);
        let primary_frame = self.first_frame_at.filter(|_| self.no == 1);
        let slot = self.window_slot.clone();
        let worker = oriel_render::spawn_gpu_init_with(
            self.monitor.0 as isize,
            self.window_slot.clone(),
            move || {
                #[cfg(not(feature = "release"))]
                hub::hub_event("gpu_worker_start", &[]);
                let _ready =
                    primary_frame.is_none_or(|frame| onboarding::wait_for_renderer(frame, &slot));
                #[cfg(not(feature = "release"))]
                hub::hub_event(
                    "gpu_device_start",
                    &[("onboarding_timeout", if _ready { "false" } else { "true" })],
                );
            },
            || {
                #[cfg(not(feature = "release"))]
                hub::hub_event("gpu_worker_end", &[]);
            },
        );
        match worker {
            Ok(rx) => self.gpu_rx = Some(rx),
            Err(e) => {
                super::error(&self.diag, &format!("gpu worker: {e}"));
                super::record(&self.diag, "gpu_unavailable", &[]);
                self.gpu_finished = true;
                self.dirty = true;
            }
        }
        if self.tool.is_none() {
            // Icon STAs start with (never before) GPU init, after the first frame.
            self.with_pane(|p, ctx| p.start_shell(ctx));
            let data = self.paths.data.clone();
            self.with_pane(|p, ctx| p.start_thumbs(ctx, &data));
        }
    }
    pub(super) fn list_frame_finished(
        &mut self,
        drawable: bool,
        sample: crate::pane::bench::Sample,
        start: std::time::Instant,
        presented: Duration,
        media_frame: Option<Duration>,
    ) {
        self.with_pane(|p, ctx| p.list_frame_finished(ctx, drawable, presented));
        if self.gpu_waiting {
            self.start_gpu_if_ready();
        }
        if self.exit_after_first_frame
            && auto_exit_ready(
                self.win.services.first_list_frame,
                self.first_gpu_frame,
                self.gpu_finished && !self.g.is_gpu(),
            )
        {
            super::post_close(self.hwnd);
        }
        #[cfg(not(feature = "release"))]
        if drawable && self.gpu_finished && !self.prepare_media_scroll() {
            return;
        }
        self.with_pane(|p, ctx| {
            p.finish_benches(ctx, drawable, sample, start, presented, media_frame)
        });
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn startup_exit_requires_list_and_a_completed_render_mode() {
        assert!(!auto_exit_ready(false, false, false));
        assert!(!auto_exit_ready(true, false, false));
        assert!(!auto_exit_ready(false, true, false));
        assert!(!auto_exit_ready(false, false, true));
        assert!(auto_exit_ready(true, true, false));
        assert!(auto_exit_ready(true, false, true));
    }
    #[test]
    fn late_listing_gpu_wait_is_bounded_from_the_first_frame() {
        use std::time::Duration;
        assert_eq!(gpu_delay(false, Duration::ZERO), Duration::from_millis(150));
        assert_eq!(
            gpu_delay(false, Duration::from_millis(90)),
            Duration::from_millis(60)
        );
        assert_eq!(gpu_delay(false, Duration::from_millis(151)), Duration::ZERO);
        assert_eq!(gpu_delay(true, Duration::from_millis(1)), Duration::ZERO);
    }
}
