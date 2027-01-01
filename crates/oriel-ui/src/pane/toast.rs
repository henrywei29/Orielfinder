//! Toast overlay (02 §11.2, 12 A5 / A6): bottom-centre of the content area, one
//! at a time (a new toast replaces the text and animates from the current state),
//! passive unless given an action. Pure timing with an injected clock. M9.13: the window's
//! animation clock (timer 52) delivers the A5 / A6 frames; `TIMER_FEEDBACK`
//! only waits for the 3 s / 5 s deadline. Animations off → instant show / hide.
use oriel_render::{Frame, TextEngine, TextLayout, TextStyle};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastKind {
    /// ✓ in the accent colour.
    Success,
    /// Neutral notice (cancelled, nothing to undo): ⓘ in the secondary colour.
    Info,
    /// ✕ in `#EB5757`, 5000 ms by default.
    Error,
}
impl ToastKind {
    pub fn default_duration(self) -> Duration {
        Duration::from_millis(if self == Self::Error { 5000 } else { 3000 })
    }
    fn glyph(self) -> u16 {
        match self {
            Self::Success => 0xE73E,
            Self::Info => 0xE946,
            Self::Error => 0xE783,
        }
    }
}
const SHOW_MS: f32 = 200.0;
const HIDE_MS: f32 = 300.0;
/// Hidden state of A5 / A6: transparent, 20 DIP below its resting place.
const HIDDEN: (f32, f32) = (0.0, 20.0);
const MAX_TEXT_W: f32 = 500.0;

#[derive(Clone, Copy, Debug)]
struct Anim {
    from: (f32, f32),
    to: (f32, f32),
    start: Instant,
    ms: f32,
    ease_out: bool,
}
impl Anim {
    fn value(&self, now: Instant) -> (f32, f32) {
        let t = (now.saturating_duration_since(self.start).as_secs_f32() * 1000.0 / self.ms)
            .clamp(0.0, 1.0);
        // Cubic ease-out (show) / ease-in (hide), as the legacy CubicEase.
        let k = crate::anim::ease(
            if self.ease_out {
                crate::anim::Easing::CubicOut
            } else {
                crate::anim::Easing::CubicIn
            },
            t,
        );
        (
            self.from.0 + (self.to.0 - self.from.0) * k,
            self.from.1 + (self.to.1 - self.from.1) * k,
        )
    }
    fn done(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.start).as_secs_f32() * 1000.0 >= self.ms
    }
}

/// What a click on the toast does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ToastAction {
    Update(UpdateNotice),
    /// M9.9 local diagnostics.
    OpenFolder(std::path::PathBuf),
    /// Opens the settings where the shortcut of the search window can be changed.
    ChangeSearchShortcut,
}

use oriel_core::catalogue::{current, format_pattern, Key};
use oriel_shell::update::manifest::Version;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UpdateNotice {
    Available(Version),
    Downloaded(Version),
}

impl UpdateNotice {
    pub(crate) fn version(self) -> Version {
        match self {
            Self::Available(v) | Self::Downloaded(v) => v,
        }
    }

    pub(crate) fn label(self) -> Key {
        match self {
            Self::Available(_) => Key::Settings_UpdateNow,
            Self::Downloaded(_) => Key::Settings_UpdateInstall,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ToastButton {
    Action,
    Close,
}

#[derive(Default)]
pub struct Toast {
    /// Ordinary toasts remain passive.
    pub(crate) action: Option<ToastAction>,
    pub(crate) action_pressed: Option<ToastButton>,
    // Ordinary feedback temporarily covers the persistent notice.
    update: Option<UpdateNotice>,
    buttons: Option<(TextLayout, TextLayout)>,
    text: String,
    kind: Option<ToastKind>,
    anim: Option<Anim>,
    hide_at: Option<Instant>,
    hiding: bool,
    /// Content area (DIP) the toast centres in.
    pub area: [f32; 4],
    layout: Option<(f32, TextLayout, TextLayout)>,
}
impl Toast {
    pub(crate) fn accessibility(&self) -> Option<(String, [f32; 4])> {
        self.kind?;
        let (_, text, _) = self.layout.as_ref()?;
        Some((self.text.clone(), self.rect([text.width(), text.height()])))
    }
    pub(crate) fn set_update(&mut self, update: Option<UpdateNotice>) {
        if self.update == update {
            return;
        }
        self.update = update;
        if self.kind.is_some() && !matches!(self.action, Some(ToastAction::Update(_))) {
            return;
        }
        self.clear();
    }

    fn restore_update(&mut self, notice: UpdateNotice) {
        let key = match notice {
            UpdateNotice::Available(_) => Key::Settings_UpdateStatusAvailable,
            UpdateNotice::Downloaded(_) => Key::Settings_UpdateStatusDownloaded,
        };
        self.text = format_pattern(current(key), &[&notice.version()]);
        self.kind = Some(ToastKind::Info);
        self.action = Some(ToastAction::Update(notice));
        crate::window::uia::notify(&self.text);
    }

    pub fn show(
        &mut self,
        text: impl Into<String>,
        kind: ToastKind,
        duration: Duration,
        now: Instant,
    ) {
        let from = self.visual(now).unwrap_or(HIDDEN);
        self.text = text.into();
        crate::window::uia::notify(&self.text);
        self.action = None;
        self.action_pressed = None;
        self.buttons = None;
        self.layout = None;
        self.kind = Some(kind);
        self.hiding = false;
        self.anim = crate::anim::enabled().then_some(Anim {
            from,
            to: (1.0, 0.0),
            start: now,
            ms: SHOW_MS,
            ease_out: true,
        });
        self.hide_at = Some(now + duration);
    }
    #[cfg(any(test, not(feature = "release")))]
    pub fn text(&self) -> Option<(&str, ToastKind)> {
        self.kind.map(|k| (self.text.as_str(), k))
    }
    /// Opacity and downward offset (DIP) at `now`; `None` when nothing is shown.
    pub fn visual(&self, now: Instant) -> Option<(f32, f32)> {
        self.kind?;
        Some(self.anim.map_or((1.0, 0.0), |a| a.value(now)))
    }
    /// Fades out the toast if it still shows `text`; a newer one stays.
    pub fn dismiss(&mut self, text: &str, now: Instant) -> bool {
        let showing = self.kind.is_some() && self.text == text;
        if showing {
            self.hide_at = Some(now);
        }
        showing
    }
    /// Advances the state machine; returns when the deadline timer is needed
    /// (`None` = no deadline pending). Starts the hide animation at the deadline;
    /// the animation frames themselves come from the window's animation clock.
    pub fn tick(&mut self, now: Instant) -> Option<u32> {
        self.kind?;
        if !self.hiding && self.hide_at.is_some_and(|t| now >= t) {
            if !crate::anim::enabled() {
                self.clear();
                return None;
            }
            let from = self.visual(now).unwrap_or((1.0, 0.0));
            self.hiding = true;
            self.anim = Some(Anim {
                from,
                to: HIDDEN,
                start: now,
                ms: HIDE_MS,
                ease_out: false,
            });
        }
        self.frame(now);
        if self.kind.is_none() || self.hiding {
            return None;
        }
        self.hide_at
            .map(|t| (t.saturating_duration_since(now).as_millis() as u32).clamp(1, u32::MAX / 2))
    }
    /// An A5 / A6 animation has state to finish: the clock must keep ticking.
    pub fn animating(&self) -> bool {
        self.kind.is_some() && self.anim.is_some()
    }
    /// Clock frame: writes the end state of a finished show / hide.
    pub fn frame(&mut self, now: Instant) {
        if self.anim.is_some_and(|a| a.done(now)) {
            if self.hiding {
                self.clear();
            } else {
                self.anim = None;
            }
        }
    }
    /// Cancel (animations switched off): jump to the end state.
    pub fn finish_animation(&mut self) {
        if self.anim.is_some() {
            if self.hiding {
                self.clear();
            } else {
                self.anim = None;
            }
        }
    }
    pub fn clear(&mut self) {
        crate::window::uia::toast_changed();
        self.action = None;
        self.action_pressed = None;
        self.buttons = None;
        self.layout = None;
        self.kind = None;
        self.anim = None;
        self.hide_at = None;
        self.hiding = false;
        if let Some(notice) = self.update {
            self.restore_update(notice);
        }
    }
    pub(crate) fn button_rects(&self, card: [f32; 4]) -> Option<[[f32; 4]; 2]> {
        let (label, _) = self.buttons.as_ref()?;
        let right = card[2] - 6.;
        let y = (card[1] + card[3]) / 2.;
        Some([
            [right - 48. - label.width(), y - 14., right - 32., y + 14.],
            [right - 28., y - 14., right, y + 14.],
        ])
    }
    pub(crate) fn action_hit(&self, point: [f32; 2], now: Instant) -> Option<ToastButton> {
        self.action.as_ref()?;
        let (alpha, dy) = self.visual(now)?;
        if alpha <= 0. {
            return None;
        }
        let (_, text, _) = self.layout.as_ref()?;
        let card = self.rect([text.width(), text.height()]);
        let inside = |r: [f32; 4]| {
            point[0] >= r[0] && point[0] <= r[2] && point[1] >= r[1] + dy && point[1] <= r[3] + dy
        };
        if let Some([action, close]) = self.button_rects(card) {
            if inside(close) {
                return Some(ToastButton::Close);
            }
            return inside(action).then_some(ToastButton::Action);
        }
        inside(card).then_some(ToastButton::Action)
    }
    pub fn prepare(&mut self, engine: &TextEngine) -> windows::core::Result<()> {
        let Some(kind) = self.kind else {
            self.layout = None;
            return Ok(());
        };
        // Showing or clearing a toast invalidates the layouts. Only an update
        // can wrap differently on resize. Avoid building a string key per frame.
        let available = if matches!(self.action, Some(ToastAction::Update(_))) {
            self.area[2] - self.area[0]
        } else {
            MAX_TEXT_W
        };
        if self
            .layout
            .as_ref()
            .is_some_and(|(w, _, _)| *w == available)
        {
            return Ok(());
        }
        let wide: Vec<u16> = self.text.encode_utf16().collect();
        let mut width = MAX_TEXT_W;
        if let Some(ToastAction::Update(notice)) = self.action {
            let caption = current(notice.label()).encode_utf16().collect::<Vec<_>>();
            let label = engine.layout(&caption, 140., 28., TextStyle::Strong, false)?;
            let close =
                engine.layout_sized(&[0xE711], 20., 28., TextStyle::Icon, false, Some(12.))?;
            width = (available - 116. - label.width()).clamp(80., MAX_TEXT_W);
            self.buttons = Some((label, close));
        }
        let text = engine.layout_wrapped(&wide, width, 18.0 * 6.0, 13.0, 6, false)?;
        let icon = engine.layout_sized(
            &[kind.glyph()],
            20.0,
            20.0,
            TextStyle::Icon,
            false,
            Some(14.0),
        )?;
        self.layout = Some((available, text, icon));
        crate::window::uia::toast_changed();
        Ok(())
    }
    /// Card rectangle (DIP) at rest, for tests and drawing.
    pub fn rect(&self, text: [f32; 2]) -> [f32; 4] {
        let extra = self
            .buttons
            .as_ref()
            .map_or(0., |(label, _)| label.width() + 50.);
        let w = 16.0 + 14.0 + 8.0 + text[0].min(MAX_TEXT_W) + 16.0 + extra;
        let h = text[1].max(18.0) + 20.0;
        let cx = (self.area[0] + self.area[2]) / 2.0;
        let bottom = self.area[3] - 16.0;
        [cx - w / 2.0, bottom - h, cx + w / 2.0, bottom]
    }
    pub fn draw(&self, frame: &Frame<'_>, now: Instant) {
        let (Some((opacity, dy)), Some(kind), Some((_, text, icon))) =
            (self.visual(now), self.kind, self.layout.as_ref())
        else {
            return;
        };
        if opacity <= 0.0 {
            return;
        }
        let r = self.rect([text.width(), text.height()]);
        let r = [r[0], r[1] + dy, r[2], r[3] + dy];
        let contrast = crate::theme::marquee_highlight();
        if contrast.is_none() {
            frame.soft_shadow(
                r,
                8.0,
                20.0,
                crate::theme::palette().soft_shadow_opacity * opacity,
            );
        }
        frame.rounded_fill_alpha(r, 8.0, crate::theme::palette().content.rgb, opacity);
        frame.rounded_outline_alpha(
            r,
            8.0,
            1.0,
            if contrast.is_some() {
                crate::theme::palette().text_primary
            } else {
                crate::theme::palette().border_subtle
            },
            opacity,
        );
        let icon_color = match kind {
            ToastKind::Success => contrast.unwrap_or(crate::theme::palette().accent.rgb),
            ToastKind::Info => {
                if contrast.is_some() {
                    crate::theme::palette().text_primary.rgb
                } else {
                    crate::theme::palette().text_secondary.rgb
                }
            }
            ToastKind::Error => crate::theme::palette().danger_toast.rgb,
        };
        let top = r[1] + 10.0;
        frame.text_layout(
            icon,
            [r[0] + 14.0, top - 1.0, r[0] + 34.0, top + 19.0],
            icon_color,
            opacity,
        );
        frame.text_layout(
            text,
            [r[0] + 38.0, top, r[2] - 16.0, r[3] - 10.0],
            crate::theme::palette().text_primary.rgb,
            opacity,
        );
        if let (Some((label, close)), Some([b, x])) = (&self.buttons, self.button_rects(r)) {
            let palette = crate::theme::palette();
            frame.rounded_outline_alpha(
                b,
                crate::theme::metrics::CONTROL_RADIUS,
                1.,
                palette.border_subtle,
                opacity,
            );
            frame.text_layout(
                label,
                [b[0] + 8., b[1], b[2] - 8., b[3]],
                palette.text_primary.rgb,
                opacity,
            );
            frame.text_layout(
                close,
                [x[0] + 4., x[1], x[2] - 4., x[3]],
                palette.text_primary.rgb,
                opacity,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ms(base: Instant, n: u64) -> Instant {
        base + Duration::from_millis(n)
    }
    #[test]
    fn update_notice_survives_deadlines_and_temporary_feedback_until_closed() {
        let mut toast = Toast::default();
        let now = Instant::now();
        let notice = UpdateNotice::Available(Version::parse("2.0.6").unwrap());
        toast.set_update(Some(notice));
        assert_eq!(toast.tick(ms(now, 60000)), None);
        assert_eq!(toast.action, Some(ToastAction::Update(notice)));
        toast.show("done", ToastKind::Success, Duration::from_secs(3), now);
        assert_eq!(toast.action, None);
        toast.tick(ms(now, 3001));
        toast.frame(ms(now, 3400));
        assert_eq!(toast.action, Some(ToastAction::Update(notice)));
        toast.set_update(None);
        assert_eq!(toast.visual(ms(now, 61000)), None);
    }
    #[test]
    fn dismissing_a_notice_leaves_a_newer_one_alone() {
        let now = Instant::now();
        let mut toast = Toast::default();
        assert!(!toast.dismiss("loading", now));
        toast.show("loading", ToastKind::Info, Duration::from_secs(120), now);
        assert!(toast.dismiss("loading", ms(now, 500)));
        toast.tick(ms(now, 500));
        toast.frame(ms(now, 900));
        assert_eq!(toast.text(), None);
        toast.show("copied", ToastKind::Success, Duration::from_secs(3), now);
        assert!(!toast.dismiss("loading", now));
        assert_eq!(toast.text(), Some(("copied", ToastKind::Success)));
    }
    #[test]
    fn show_fades_in_then_waits_then_fades_out_and_clears() {
        let t0 = Instant::now();
        let mut t = Toast::default();
        assert_eq!(t.visual(t0), None);
        assert_eq!(t.tick(t0), None);
        t.show("done", ToastKind::Success, Duration::from_millis(3000), t0);
        assert_eq!(t.visual(t0), Some(HIDDEN));
        let (o, y) = t.visual(ms(t0, 100)).unwrap();
        assert!(o > 0.8 && o < 1.0 && y > 0.0 && y < 4.0, "{o} {y}");
        assert_eq!(t.tick(ms(t0, 100)), Some(2900));
        assert!(t.animating());
        // After the 200 ms show the next tick is the 3 s deadline.
        assert_eq!(t.tick(ms(t0, 250)), Some(2750));
        assert_eq!(t.visual(ms(t0, 250)), Some((1.0, 0.0)));
        // Deadline: ease-in hide over 300 ms, then nothing.
        assert_eq!(t.tick(ms(t0, 3000)), None, "the clock drives the hide");
        assert!(t.animating());
        let (o, y) = t.visual(ms(t0, 3150)).unwrap();
        assert!(o > 0.8 && y < 3.0, "ease-in starts slowly: {o} {y}");
        assert_eq!(t.tick(ms(t0, 3301)), None);
        assert_eq!(t.visual(ms(t0, 3301)), None);
        assert!(t.text().is_none());
    }
    #[test]
    fn a_new_toast_replaces_the_text_and_continues_from_the_current_state() {
        let t0 = Instant::now();
        let mut t = Toast::default();
        t.show("first", ToastKind::Success, Duration::from_millis(3000), t0);
        t.tick(ms(t0, 3000));
        let mid = t.visual(ms(t0, 3200)).unwrap();
        t.show(
            "second",
            ToastKind::Error,
            ToastKind::Error.default_duration(),
            ms(t0, 3200),
        );
        assert_eq!(t.text(), Some(("second", ToastKind::Error)));
        // No jump: the new show animation starts where the hide was.
        assert_eq!(t.visual(ms(t0, 3200)), Some(mid));
        assert_eq!(t.tick(ms(t0, 3500)), Some(5000 - 300));
    }
    #[test]
    fn animations_off_shows_and_hides_at_once() {
        crate::anim::set_enabled(false);
        let t0 = Instant::now();
        let mut t = Toast::default();
        t.show("x", ToastKind::Success, Duration::from_millis(3000), t0);
        assert_eq!(t.visual(t0), Some((1.0, 0.0)));
        assert!(!t.animating());
        assert_eq!(t.tick(ms(t0, 3000)), None);
        assert!(t.text().is_none());
        crate::anim::set_enabled(true);
    }
    #[test]
    fn durations_by_kind_and_layout_is_bottom_centre() {
        assert_eq!(
            ToastKind::Error.default_duration(),
            Duration::from_millis(5000)
        );
        assert_eq!(
            ToastKind::Success.default_duration(),
            Duration::from_millis(3000)
        );
        let t = Toast {
            area: [100.0, 50.0, 900.0, 650.0],
            ..Default::default()
        };
        let r = t.rect([200.0, 18.0]);
        assert_eq!(r[3], 634.0);
        assert_eq!((r[0] + r[2]) / 2.0, 500.0);
        assert_eq!(r[2] - r[0], 254.0);
        // Long text is capped at 500 DIP.
        let r = t.rect([900.0, 36.0]);
        assert_eq!(r[2] - r[0], 554.0);
        assert_eq!(r[3] - r[1], 56.0);
    }
}
