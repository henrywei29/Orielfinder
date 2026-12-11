//! Reusable native media card. Window code owns hit routing and mouse capture.
use super::{media_engine as engine, panel::inside, *};
use crate::strings::Strings;
use engine::{Binding, Input, Problem, Snapshot, Source, Worker};
use oriel_preview::media::{self, Kind, Phase};
use oriel_render::{video::VideoBitmap, TextLayout, TextStyle};

#[derive(Clone, Copy)]
pub(crate) struct Options {
    pub seekable: bool,
    pub max_height: f32,
    pub frame_bound: [u32; 2],
}

impl Options {
    pub const PANEL: Self = Self {
        seekable: false,
        max_height: 360.0,
        frame_bound: [1280, 720],
    };
}

#[derive(Clone, Copy)]
pub(crate) enum Action {
    Play,
    Pause,
    Seek(f64),
}

pub(crate) struct PlayerView {
    options: Options,
    scale: f32,
    bitmap: Option<VideoBitmap>,
    card_bound: Option<[u32; 2]>,
    current: Snapshot,
    binding: Option<Binding>,
    controls: Option<Controls>,
    label: Option<(u64, TextLayout)>,
    message: Option<(&'static str, f32, TextLayout)>,
    #[cfg(not(feature = "release"))]
    metrics: Metrics,
    #[cfg(not(feature = "release"))]
    poster_drawn: Cell<bool>,
    #[cfg(not(feature = "release"))]
    poster_reported: bool,
}

struct Controls {
    play: TextLayout,
    pause: TextLayout,
    music: TextLayout,
    video: TextLayout,
}

impl PlayerView {
    pub(super) fn accessibility_control(&self, rect: [f32; 4]) -> Option<([f32; 4], bool)> {
        (self.current.phase != Phase::Loading).then(|| {
            (
                if self.bar_visible() {
                    self.transport(rect)
                } else {
                    self.center(rect)
                },
                self.current.phase == Phase::Playing,
            )
        })
    }
    pub(super) fn accessibility_position(&self, rect: [f32; 4]) -> Option<([f32; 4], f64)> {
        (self.bar_visible() && self.current.duration > 0.).then(|| {
            (
                self.progress_rect(rect),
                (100. * self.current.position / self.current.duration).clamp(0., 100.),
            )
        })
    }
    pub fn new(options: Options) -> Self {
        Self {
            options,
            scale: 1.0,
            bitmap: None,
            card_bound: None,
            binding: None,
            current: Snapshot::default(),
            controls: None,
            label: None,
            message: None,
            #[cfg(not(feature = "release"))]
            metrics: Metrics::default(),
            #[cfg(not(feature = "release"))]
            poster_drawn: Cell::new(false),
            #[cfg(not(feature = "release"))]
            poster_reported: false,
        }
    }

    pub fn stop(&mut self) {
        self.bitmap = None;
        self.current = Snapshot::default();
        self.binding = None;
        #[cfg(not(feature = "release"))]
        {
            self.metrics = Metrics::default();
        }
    }

    pub fn card_height(&self, media: &MediaPayload, width: f32, scale: f32) -> f32 {
        let [w, h] = match media.kind {
            Kind::Audio => return 156.0_f32.min(self.options.max_height) * scale,
            Kind::Video if !media.resolution.contains(&0) => media.resolution,
            Kind::Video => media
                .poster
                .as_ref()
                .map_or([16, 9], |p| [p.width, p.height]),
        };
        (width * h as f32 / w as f32).clamp(96.0 * scale, self.options.max_height.max(96.0) * scale)
    }

    pub fn action(
        &mut self,
        action: Action,
        media: &MediaPayload,
        worker: &mut Worker,
        gfx: &Gfx,
        window: &Arc<AtomicIsize>,
        sample: bool,
    ) {
        // The engine owns transport ordering. Consume any pending pause snapshot
        // before deciding whether Play opens a source or resumes this binding.
        if let Some(binding) = &self.binding {
            binding.update(&mut self.current);
        }
        match action {
            Action::Play => match self.current.phase {
                Phase::Poster | Phase::Ended | Phase::Error => {
                    self.stop();
                    let started = Instant::now();
                    let source = Source {
                        path: media.path.clone(),
                        kind: media.kind,
                        gpu: gfx.is_gpu(),
                        frame_bound: self.card_bound.unwrap_or(self.options.frame_bound),
                        sample,
                    };
                    self.binding = worker.open(source, window, started);
                    if self.binding.is_some() {
                        self.current.phase = Phase::Loading;
                        #[cfg(not(feature = "release"))]
                        {
                            self.metrics.play_at = Some(started);
                        }
                    } else {
                        self.fail(Problem::Playback);
                    }
                }
                Phase::Paused | Phase::Playing => self.send(Input::Play),
                Phase::Loading => (),
            },
            Action::Pause => self.send(Input::Pause),
            Action::Seek(time) => self.send(Input::Seek(time)),
        }
    }

    fn send(&self, input: Input) {
        if let Some(binding) = &self.binding {
            binding.send(input);
        }
    }

    fn fail(&mut self, problem: Problem) {
        self.bitmap = None;
        self.binding = None;
        self.current = Snapshot {
            phase: Phase::Error,
            problem: Some(problem),
            ..Snapshot::default()
        };
    }

    fn center(&self, rect: [f32; 4]) -> [f32; 4] {
        let [l, t, r, b] = rect;
        let (x, y) = ((l + r) * 0.5, (t + b) * 0.5);
        let half = 24.0 * self.scale;
        [x - half, y - half, x + half, y + half]
    }

    fn transport(&self, rect: [f32; 4]) -> [f32; 4] {
        let s = self.scale;
        let side = (28.0 * s).max(20.0);
        let x = rect[0] + 6.0 * s;
        let y = rect[3] - 6.0 * s;
        [x, y - side, x + side, y]
    }

    fn progress_rect(&self, rect: [f32; 4]) -> [f32; 4] {
        let s = self.scale;
        let transport = self.transport(rect);
        let middle = (transport[1] + transport[3]) / 2.0;
        let half = (11.0 * s).max(10.0);
        [
            transport[2] + 9.0 * s,
            middle - half,
            rect[2] - 75.0 * s,
            middle + half,
        ]
    }

    fn bar_visible(&self) -> bool {
        self.current.phase == Phase::Playing
            || self.options.seekable && self.current.phase == Phase::Paused
    }

    pub fn control_at(&self, rect: [f32; 4], point: [f32; 2]) -> Option<Action> {
        if self.bar_visible() {
            if inside(self.transport(rect), point) {
                return Some(if self.current.phase == Phase::Playing {
                    Action::Pause
                } else {
                    Action::Play
                });
            }
            if inside(self.progress_rect(rect), point) {
                return self.seek_at(rect, point[0]);
            }
        } else if self.current.phase != Phase::Loading && inside(self.center(rect), point) {
            return Some(Action::Play);
        }
        None
    }

    /// For a captured seek gesture; x may move outside the track while dragging.
    pub fn seek_at(&self, rect: [f32; 4], x: f32) -> Option<Action> {
        let [left, _, right, _] = self.progress_rect(rect);
        (self.options.seekable && self.current.duration > 0.0 && right > left)
            .then(|| Action::Seek(media::seek_time(x, left, right, self.current.duration)))
    }

    pub fn prepare(
        &mut self,
        gfx: &Gfx,
        text: &TextEngine,
        strings: &Strings,
        width: f32,
        scale: f32,
    ) {
        #[cfg(not(feature = "release"))]
        let started = Instant::now();
        #[cfg(not(feature = "release"))]
        {
            self.metrics.submitted.set(None);
            self.poster_drawn.set(false);
        }
        if let Some(binding) = &self.binding {
            binding.update(&mut self.current);
        }
        if self.scale != scale {
            self.scale = scale;
            self.controls = None;
            self.label = None;
            self.message = None;
        }
        // Keep the frame bound stable while resizing an existing player.
        if self.binding.is_none() {
            let dpi = gfx.dpi().max(96.0) / 96.0;
            let pixels = |dips: f32, cap: u32| ((dips * dpi).ceil() as u32).clamp(1, cap.max(1));
            self.card_bound = Some([
                pixels(width, self.options.frame_bound[0]),
                pixels(self.options.max_height * scale, self.options.frame_bound[1]),
            ]);
        }
        if self.prepare_frame(gfx).is_err() {
            self.fail(Problem::Graphics);
        }
        if self.controls.is_none() {
            self.controls = Controls::new(text, scale);
        }
        if self.bar_visible() {
            let second = self.current.position as u64;
            if self
                .label
                .as_ref()
                .is_none_or(|(shown, _)| *shown != second)
            {
                let label = media::time_label(second as f64);
                self.label = shape(
                    text,
                    &label,
                    65.0 * scale,
                    28.0 * scale,
                    TextStyle::Secondary,
                    Some(11.0 * scale),
                )
                .map(|layout| (second, layout));
            }
        }
        let message = match self.current.phase {
            Phase::Loading => Some(strings.preview_media_loading()),
            Phase::Error => self
                .current
                .problem
                .map(|problem| strings.preview_media_error(problem)),
            _ => None,
        };
        if let Some(message) = message {
            if self
                .message
                .as_ref()
                .is_none_or(|(old, _, _)| *old != message)
            {
                self.message = shape(
                    text,
                    message,
                    width - 16.0,
                    30.0 * scale,
                    TextStyle::Secondary,
                    (scale != 1.0).then_some(12.0 * scale),
                )
                .map(|layout| (message, width, layout));
            } else if let Some((_, old_width, layout)) = &mut self.message {
                if *old_width != width {
                    let _ = layout.set_width(width - 16.0);
                    *old_width = width;
                }
            }
        } else {
            self.message = None;
        }
        #[cfg(not(feature = "release"))]
        {
            self.metrics.prepare = started.elapsed();
        }
    }

    fn prepare_frame(&mut self, gfx: &Gfx) -> windows::core::Result<()> {
        let Some(surface) = &self.current.frame else {
            self.bitmap = None;
            return Ok(());
        };
        if self
            .bitmap
            .as_ref()
            .is_none_or(|bitmap| !bitmap.matches(surface) || !gfx.owns_video_bitmap(bitmap))
        {
            self.bitmap = Some(gfx.open_video(surface.clone())?);
            #[cfg(not(feature = "release"))]
            {
                self.metrics.last_drawn = 0;
                self.metrics.pixel = None;
            }
        }
        self.bitmap.as_mut().unwrap().update()
    }

    pub fn draw(&self, frame: &Frame<'_>, media: &MediaPayload, rect: [f32; 4]) {
        #[cfg(not(feature = "release"))]
        let started = Instant::now();
        let s = self.scale;
        let max_height = self.options.max_height * s;
        frame.rounded_fill(rect, 8.0, crate::theme::viewer::MEDIA_BACKGROUND);
        frame.clip(rect);
        let drawn = self
            .bitmap
            .as_ref()
            .filter(|video| frame.video(video, media::aspect_fit(video.size(), rect, max_height)));
        if drawn.is_none() {
            let center = self.center(rect);
            let poster = media.poster.as_ref().map(|poster| {
                let dest = media::aspect_fit([poster.width, poster.height], rect, max_height);
                frame.bitmap(
                    dest,
                    poster.width,
                    poster.height,
                    poster.stride,
                    &poster.pixels,
                    1.0,
                )
            });
            if media.poster.is_none() {
                if let Some(controls) = &self.controls {
                    let glyph = if media.kind == Kind::Audio {
                        &controls.music
                    } else {
                        &controls.video
                    };
                    let y = (rect[1] + (rect[3] - rect[1]) * 0.17).min(center[1] - 24.0 * s);
                    frame.text_layout(
                        glyph,
                        [center[0], y, center[2], y + 32.0 * s],
                        crate::theme::viewer::MEDIA_MUTED,
                        1.0,
                    );
                }
            }
            #[cfg(not(feature = "release"))]
            self.poster_drawn
                .set(self.poster_drawn.get() || poster.unwrap_or(self.controls.is_some()));
            #[cfg(feature = "release")]
            let _ = poster;
        }
        if let Some(controls) = &self.controls {
            if self.bar_visible() {
                let [l, _, r, b] = rect;
                frame.rounded_fill_alpha(
                    [l, b - (40.0 * s).max(26.0), r, b],
                    8.0 * s,
                    crate::theme::viewer::REDACT,
                    0.88,
                );
                let glyph = if self.current.phase == Phase::Playing {
                    &controls.pause
                } else {
                    &controls.play
                };
                button(frame, self.transport(rect), glyph, s);
                let [left, top, right, bottom] = self.progress_rect(rect);
                if right > left {
                    let y = (top + bottom) / 2.0;
                    let half = 2.0 * s;
                    frame.rounded_fill(
                        [left, y - half, right, y + half],
                        half,
                        crate::theme::viewer::MEDIA_TRACK,
                    );
                    let x = left
                        + (right - left)
                            * media::progress(self.current.position, self.current.duration) as f32;
                    if x > left {
                        frame.rounded_fill(
                            [left, y - half, x, y + half],
                            half,
                            crate::theme::viewer::MEDIA_FILL,
                        );
                    }
                    if self.options.seekable {
                        frame.rounded_fill(
                            [x - 4.0, y - 4.0, x + 4.0, y + 4.0],
                            4.0,
                            crate::theme::viewer::MEDIA_FILL,
                        );
                    }
                }
                if let Some((_, time)) = &self.label {
                    let transport = self.transport(rect);
                    let y = (transport[1] + transport[3] - 28.0 * s) / 2.0;
                    frame.text_layout(
                        time,
                        [r - 68.0 * s, y, r - 3.0 * s, y + 28.0 * s],
                        crate::theme::viewer::WHITE,
                        1.0,
                    );
                }
            } else if self.current.phase != Phase::Loading {
                button(frame, self.center(rect), &controls.play, s);
            }
        }
        if let Some((_, _, layout)) = &self.message {
            let y = if self.current.phase == Phase::Loading {
                self.center(rect)[1] + 9.0 * s
            } else {
                rect[3] - 34.0 * s
            };
            frame.rounded_fill_alpha(
                [rect[0] + 4.0, y, rect[2] - 4.0, y + 30.0 * s],
                5.0,
                crate::theme::viewer::REDACT,
                0.9,
            );
            frame.text_layout(
                layout,
                [rect[0] + 8.0, y, rect[2] - 8.0, y + 30.0 * s],
                crate::theme::viewer::WHITE,
                1.0,
            );
        }
        frame.unclip();
        #[cfg(not(feature = "release"))]
        if let Some(bitmap) = drawn.filter(|v| v.sequence() != self.metrics.last_drawn) {
            self.metrics.submitted.set(Some((
                bitmap.sequence(),
                self.metrics.prepare + started.elapsed(),
            )));
        }
    }
}

impl Controls {
    fn new(text: &TextEngine, scale: f32) -> Option<Self> {
        let icon = |glyph, width, height, size| {
            shape(
                text,
                glyph,
                width * scale,
                height * scale,
                TextStyle::Icon,
                Some(size * scale),
            )
        };
        Some(Self {
            play: icon("\u{e768}", 24.0, 24.0, 14.0)?,
            pause: icon("\u{e769}", 24.0, 24.0, 12.0)?,
            music: icon("\u{e8d6}", 48.0, 32.0, 27.0)?,
            video: icon("\u{e714}", 48.0, 32.0, 26.0)?,
        })
    }
}

fn shape(
    text: &TextEngine,
    value: &str,
    w: f32,
    h: f32,
    style: TextStyle,
    size: Option<f32>,
) -> Option<TextLayout> {
    let layout = text
        .layout_sized(
            &value.encode_utf16().collect::<Vec<_>>(),
            w,
            h,
            style,
            false,
            size,
        )
        .ok()?;
    layout.center().ok()?;
    Some(layout)
}

fn button(frame: &Frame<'_>, rect: [f32; 4], glyph: &TextLayout, scale: f32) {
    let [l, t, r, b] = rect;
    if crate::theme::palette().is_high_contrast {
        let p = crate::controls::button_paint(
            crate::theme::palette(),
            crate::controls::ButtonStyle::Normal,
            true,
            crate::controls::Visual::default(),
        );
        frame.rounded_fill(rect, (r - l) / 2., p.fill);
        frame.rounded_outline(rect, (r - l) / 2., 1., p.border);
        let (x, y) = ((l + r) / 2., (t + b) / 2.);
        frame.text_layout(
            glyph,
            [
                x - 12. * scale,
                y - 12. * scale,
                x + 12. * scale,
                y + 12. * scale,
            ],
            p.foreground,
            1.,
        );
        return;
    }
    frame.rounded_fill_alpha(rect, (r - l) / 2.0, crate::theme::viewer::MEDIA_OSD, 0.88);
    let (x, y) = ((l + r) / 2.0, (t + b) / 2.0);
    frame.text_layout(
        glyph,
        [
            x - 12.0 * scale,
            y - 12.0 * scale,
            x + 12.0 * scale,
            y + 12.0 * scale,
        ],
        crate::theme::viewer::WHITE,
        1.0,
    );
}

impl State {
    pub(super) fn media(&self) -> Option<&MediaPayload> {
        match &self.result.as_ref()?.payload {
            Payload::Media(media) => Some(media),
            _ => None,
        }
    }

    pub(super) fn prepare_media(&mut self, gfx: &Gfx, engine: &TextEngine, strings: &Strings) {
        if self.player.is_none() {
            return;
        }
        let Some([l, _, r, _]) = self.type_rect() else {
            return;
        };
        let scale = self.scale();
        if let Some(player) = &mut self.player {
            player.prepare(gfx, engine, strings, r - l, scale);
        }
    }

    pub(super) fn media_hit(&self, point: [f32; 2]) -> Option<Action> {
        self.player.as_ref()?.control_at(self.type_rect()?, point)
    }

    pub(crate) fn stop_media(&mut self, gfx: &Gfx) {
        if let Some(player) = &mut self.player {
            player.stop();
        }
        if let Some(poster) = self.media().and_then(|media| media.poster.as_ref()) {
            gfx.release_bitmap(&poster.pixels);
        }
    }
}

impl App {
    pub(super) fn preview_media_action(&mut self, id: PaneId, action: Action) {
        self.refresh_preview_inputs();
        if self.closing || !self.win.preview_slots.contains(&Some(id)) {
            return;
        }
        let Some(pane) = self.win.panes.get_mut(id) else {
            return;
        };
        let p = &mut pane.preview;
        if let (Some(player), Some(Payload::Media(media))) =
            (&mut p.player, p.result.as_ref().map(|r| &r.payload))
        {
            #[cfg(not(feature = "release"))]
            let sample = self.media_scroll.is_none()
                && self.diag.try_borrow().is_ok_and(|d| d.perf.is_some());
            #[cfg(feature = "release")]
            let sample = false;
            player.action(
                action,
                media,
                &mut self.win.media_worker,
                &self.g,
                &self.window_slot,
                sample,
            );
            changed(self, true);
        }
    }

    pub(in crate::window) fn preview_media_ready(&mut self) {
        uia::chrome::invalidate_surface(uia::chrome::Surface::Preview);
        self.win.media_worker.acknowledge();
        #[cfg(not(feature = "release"))]
        while let Some(release) = self.win.media_worker.released() {
            let [before, engine, device] = release.working_set.map(|bytes| bytes.to_string());
            record(
                &self.diag,
                "preview_media_released",
                &[
                    ("ms", &ms(release.elapsed)),
                    ("ws_before_shutdown_bytes", &before),
                    ("ws_after_engine_bytes", &engine),
                    ("ws_after_device_bytes", &device),
                ],
            );
        }
        changed(self, !self.closing);
    }

    pub(in crate::window) fn stop_preview_media(&mut self) {
        for id in self.win.preview_slots.into_iter().flatten() {
            if let Some(pane) = self.win.panes.get_mut(id) {
                pane.preview.stop_media(&self.g);
            }
        }
    }
}

#[cfg(not(feature = "release"))]
#[derive(Default)]
struct Metrics {
    play_at: Option<Instant>,
    audio_reported: bool,
    last_drawn: u64,
    frames: u64,
    submitted: Cell<Option<(u64, Duration)>>,
    prepare: Duration,
    max: [u64; 2],
    samples: std::collections::VecDeque<[u64; 2]>,
    pixel: Option<(u64, [u8; 4])>,
}

#[cfg(not(feature = "release"))]
impl Metrics {
    fn record_submission(&mut self, window_cpu: Duration) -> Option<(u64, Duration)> {
        let (sequence, elapsed) = self.submitted.take()?;
        self.last_drawn = sequence;
        self.frames += 1;
        let sample = [elapsed, window_cpu].map(|time| time.as_micros() as u64);
        for (max, us) in self.max.iter_mut().zip(sample) {
            *max = (*max).max(us);
        }
        const SAMPLES: usize = 1024;
        if self.samples.len() == SAMPLES {
            self.samples.pop_front();
        }
        self.samples.push_back(sample);
        Some((sequence, elapsed))
    }
}

#[cfg(not(feature = "release"))]
impl PlayerView {
    pub(super) fn take_poster_paint(&mut self) -> bool {
        let drawn = self.poster_drawn.replace(false);
        if drawn && !self.poster_reported {
            self.poster_reported = true;
            true
        } else {
            false
        }
    }

    pub(super) fn scroll_state(&self) -> (Phase, bool) {
        (self.current.phase, self.metrics.frames != 0)
    }

    pub(super) fn painted(
        &mut self,
        diag: &SharedDiagnostics,
        window_cpu: Duration,
    ) -> Option<Duration> {
        if let Some(t) = self
            .current
            .audio_started
            .filter(|_| !self.metrics.audio_reported)
        {
            self.metrics.audio_reported = true;
            Self::record_play(
                &self.current.trace,
                diag,
                "preview_media_audio_started",
                ms(t),
            );
        }
        let m = &mut self.metrics;
        let (sequence, elapsed) = m.record_submission(window_cpu)?;
        if m.frames == 1 {
            if let Some(start) = m.play_at {
                Self::record_play(
                    &self.current.trace,
                    diag,
                    "preview_media_first_frame",
                    elapsed_ms(start),
                );
            }
        }
        if let Some(pixel) = self.bitmap.as_ref().and_then(VideoBitmap::pixel) {
            m.pixel = Some((sequence, pixel));
        }
        Some(elapsed)
    }

    fn record_play(
        trace: &engine::PlayTrace,
        diag: &SharedDiagnostics,
        event: &str,
        elapsed: String,
    ) {
        let mut fields = vec![
            ("ms", elapsed),
            ("frame_texture_bytes", trace.frame_bytes.to_string()),
        ];
        fields.extend(
            engine::PlayTrace::TIMES
                .into_iter()
                .zip(trace.times)
                .filter_map(|(name, time)| time.map(|time| (name, ms(time)))),
        );
        fields.extend(
            engine::PlayTrace::MEMORY
                .into_iter()
                .zip(trace.memory)
                .filter(|(_, bytes)| *bytes != 0)
                .map(|(name, bytes)| (name, bytes.to_string())),
        );
        record(
            diag,
            event,
            &fields
                .iter()
                .map(|(k, v)| (*k, v.as_str()))
                .collect::<Vec<_>>(),
        );
    }

    pub(super) fn diagnostic_fields(&mut self, strings: &Strings) -> Vec<(&'static str, String)> {
        if let Some(binding) = &self.binding {
            binding.update(&mut self.current);
        }
        let state = &self.current;
        let frame = &self.metrics;
        let phase = match state.phase {
            Phase::Poster => "poster",
            Phase::Loading => "loading",
            Phase::Playing => "playing",
            Phase::Paused => "paused",
            Phase::Ended => "ended",
            Phase::Error => "error",
        };
        let p99 = |index| {
            let mut sorted: Vec<u64> = frame.samples.iter().map(|sample| sample[index]).collect();
            let rank = (sorted.len() * 99).div_ceil(100);
            if rank == 0 {
                return 0;
            }
            *sorted.select_nth_unstable(rank - 1).1
        };
        vec![
            ("player_state", phase.into()),
            (
                "player_message",
                state
                    .problem
                    .map_or("", |problem| strings.preview_media_error(problem))
                    .into(),
            ),
            ("position_s", format!("{:.3}", state.position)),
            (
                "transport_pause_seek_play_seeked",
                format!("{:?}", state.transport),
            ),
            ("ws_bytes", engine::working_set().to_string()),
            ("duration_s", format!("{:.3}", state.duration)),
            ("time_label", media::time_label(state.position)),
            ("frames_drawn", frame.frames.to_string()),
            ("frame_sequence", frame.last_drawn.to_string()),
            (
                "pixel_frame_sequence",
                frame
                    .pixel
                    .map_or_else(String::new, |(number, _)| number.to_string()),
            ),
            (
                "pixel_bgra",
                frame.pixel.map_or_else(String::new, |(_, [b, g, r, a])| {
                    format!("{b:02X}{g:02X}{r:02X}{a:02X}")
                }),
            ),
            (
                "ui_frame_max_ms",
                format!("{:.3}", frame.max[0] as f64 / 1000.0),
            ),
            ("ui_frame_p99_ms", format!("{:.3}", p99(0) as f64 / 1000.0)),
            (
                "window_cpu_max_ms",
                format!("{:.3}", frame.max[1] as f64 / 1000.0),
            ),
            (
                "window_cpu_p99_ms",
                format!("{:.3}", p99(1) as f64 / 1000.0),
            ),
            ("ui_frame_samples", frame.samples.len().to_string()),
        ]
    }
}

#[cfg(all(test, not(feature = "release")))]
mod tests {
    use super::*;

    #[test]
    fn presented_video_submission_counts_once_and_records_both_cpu_samples() {
        let mut metrics = Metrics::default();
        let video_cpu = Duration::from_micros(1250);
        let window_cpu = Duration::from_micros(2700);
        metrics.submitted.set(Some((7, video_cpu)));

        assert_eq!(metrics.record_submission(window_cpu), Some((7, video_cpu)));
        assert_eq!(metrics.record_submission(window_cpu), None);
        assert_eq!((metrics.last_drawn, metrics.frames), (7, 1));
        assert_eq!(metrics.max, [1250, 2700]);
        assert_eq!(metrics.samples, [[1250, 2700]]);
    }
}

#[cfg(not(feature = "release"))]
fn ms(duration: Duration) -> String {
    format!("{:.3}", duration.as_secs_f64() * 1000.0)
}
