use super::{pdf, worker::Request, Update};
use crate::{
    strings::Strings,
    window::{record, SharedDiagnostics},
};
use oriel_preview::office::{Failure, Format, Stage};
use oriel_render::{Frame, TextEngine, TextLayout};
use oriel_shell::{
    office::{Event, OfficeHost, Timings},
    pdf::{PdfError, Source},
};
use std::{
    path::Path,
    sync::{atomic::AtomicIsize, mpsc, Arc},
    time::Duration,
};

#[cfg(not(feature = "release"))]
use std::{
    cell::Cell,
    sync::atomic::{AtomicUsize, Ordering},
    time::Instant,
};

#[cfg(not(feature = "release"))]
static CONVERSIONS: AtomicUsize = AtomicUsize::new(0);

#[cfg(not(feature = "release"))]
pub(in crate::window) fn in_flight() -> bool {
    CONVERSIONS.load(Ordering::Relaxed) != 0
}

#[cfg(not(feature = "release"))]
struct Conversion;

#[cfg(not(feature = "release"))]
impl Conversion {
    fn begin() -> Self {
        CONVERSIONS.fetch_add(1, Ordering::Relaxed);
        Self
    }
}

#[cfg(not(feature = "release"))]
impl Drop for Conversion {
    fn drop(&mut self) {
        CONVERSIONS.fetch_sub(1, Ordering::Relaxed);
    }
}

#[cfg(not(feature = "release"))]
pub(super) fn track_paint(diag: &SharedDiagnostics, started: Instant) -> Option<Instant> {
    diag.try_borrow().ok()?.perf.as_ref()?;
    Some(started)
}

#[derive(Clone, Copy)]
pub(super) enum Status {
    Preparing(Stage),
    Failed(Format, Failure),
}

impl Status {
    pub fn pending() -> Self {
        Self::Preparing(Stage::Copying(0, 0))
    }

    pub fn retry(self) -> bool {
        matches!(self, Self::Failed(_, reason) if reason.retry())
    }
}

pub(super) enum Notice {
    Progress(Stage),
    Spawned { pid: u32, elapsed: Duration },
    Ready { elapsed: Duration, timings: Timings },
    Failed(Format, Failure),
}

impl Notice {
    pub fn apply(self, status: &mut Option<Status>, diag: &SharedDiagnostics, pane: &str) -> bool {
        let millis = |duration: Duration| duration.as_millis().to_string();
        match self {
            Self::Progress(stage) => {
                *status = Some(Status::Preparing(stage));
                record(
                    diag,
                    "office_progress",
                    &[
                        ("pane", pane),
                        ("step", &stage.step().to_string()),
                        ("detail", &format!("{:?}", stage.detail())),
                    ],
                );
            }
            Self::Failed(format, reason) => {
                *status = Some(Status::Failed(format, reason));
                record(
                    diag,
                    "office_failed",
                    &[("pane", pane), ("reason", reason.code())],
                );
            }
            Self::Spawned { pid, elapsed } => {
                record(
                    diag,
                    "office_host",
                    &[("spawn_ms", &millis(elapsed)), ("pid", &pid.to_string())],
                );
                return false;
            }
            Self::Ready { elapsed, timings } => {
                record(
                    diag,
                    "office_ready",
                    &[
                        ("pane", pane),
                        ("ms", &millis(elapsed)),
                        ("warm", &timings.warm.to_string()),
                        ("app", timings.app.label()),
                        ("copy_ms", &millis(timings.copy)),
                        ("check_ms", &millis(timings.check)),
                        ("convert_ms", &millis(timings.convert)),
                    ],
                );
                return false;
            }
        }
        true
    }
}

pub(super) fn format(path: &Path) -> Option<Format> {
    Format::from_extension(path.extension()?.to_str()?)
}

pub(super) fn load(
    request: &Request,
    path: &Path,
    window: &Arc<AtomicIsize>,
    cancelled: &impl Fn() -> bool,
    send: &impl Fn(Update) -> bool,
) -> Option<Result<pdf::Loaded, PdfError>> {
    let format = format(path)?;
    let send = |notice| send(Update::Office(notice));
    let (tx, rx) = mpsc::channel();
    #[cfg(not(feature = "release"))]
    let conversion = Conversion::begin();
    if OfficeHost::global()
        .and_then(|host| {
            host.request(path.into(), format, request.cancel.clone(), move |event| {
                let _ = tx.send(event);
            })
        })
        .is_err()
    {
        send(Notice::Failed(format, Failure::HostLost));
        return None;
    }
    let (bytes, lease) = loop {
        if cancelled() {
            return None;
        }
        match rx.recv_timeout(Duration::from_millis(20)) {
            Ok(Event::Progress(stage)) => {
                send(Notice::Progress(stage));
            }
            Ok(Event::Spawned { pid, elapsed }) => {
                send(Notice::Spawned { pid, elapsed });
            }
            Ok(Event::Ready { pdf, timings }) => {
                #[cfg(not(feature = "release"))]
                drop(conversion);
                let Ok(bytes) = pdf.read() else {
                    send(Notice::Failed(format, Failure::Convert));
                    return None;
                };
                send(Notice::Ready {
                    elapsed: request.started.elapsed(),
                    timings,
                });
                break (bytes, pdf);
            }
            Ok(Event::Failed(reason)) => {
                send(Notice::Failed(format, reason));
                return None;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                send(Notice::Failed(format, Failure::HostLost));
                return None;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    };
    Some(
        pdf::load_source(request, Source::Bytes(bytes), window, cancelled, || {})
            .map(|loaded| loaded.with_office(lease)),
    )
}

pub(super) struct Card {
    text: TextLayout,
    retry: Option<TextLayout>,
    progress: Option<f32>,
    #[cfg(not(feature = "release"))]
    first_paint: Option<FirstPaint>,
}

#[cfg(not(feature = "release"))]
struct FirstPaint {
    requested: Instant,
    layout: Duration,
    draw: Cell<Option<(Instant, Duration)>>,
}

impl Card {
    pub fn new(
        engine: &TextEngine,
        strings: &Strings,
        width: f32,
        status: Status,
        #[cfg(not(feature = "release"))] requested: Option<Instant>,
    ) -> Option<Self> {
        #[cfg(not(feature = "release"))]
        let layout_started = requested
            .filter(|_| matches!(status, Status::Preparing(_)))
            .map(|requested| (requested, Instant::now()));
        let (text, progress) = match status {
            Status::Preparing(stage) => (strings.office_progress(stage), Some(stage.value() / 5.0)),
            Status::Failed(format, reason) => {
                (strings.office_failure(reason.text(format)).into(), None)
            }
        };
        let text = engine
            .layout_wrapped(
                &text.encode_utf16().collect::<Vec<_>>(),
                (width - 40.0).max(1.0),
                160.0,
                13.0,
                10,
                false,
            )
            .ok()?;
        let retry = status
            .retry()
            .then(|| {
                engine
                    .layout_wrapped(
                        &strings.retry.encode_utf16().collect::<Vec<_>>(),
                        88.0,
                        27.0,
                        13.0,
                        1,
                        true,
                    )
                    .ok()
            })
            .flatten();
        Some(Self {
            text,
            retry,
            progress,
            #[cfg(not(feature = "release"))]
            first_paint: layout_started.map(|(requested, started)| FirstPaint {
                requested,
                layout: started.elapsed(),
                draw: Cell::new(None),
            }),
        })
    }

    /// `office_card_painted`: one successful progress-card frame per request.
    /// `ms` includes the panel debounce if it precedes the first card frame.
    /// `paint_ms` sums card layout and draw submission. `frame_cpu_ms` also
    /// includes the rest of the window's preparation and D2D submission.
    #[cfg(not(feature = "release"))]
    pub(super) fn record_first_paint(
        &mut self,
        diag: &SharedDiagnostics,
        pane: &str,
        frame_started: Instant,
        frame_cpu: Duration,
    ) -> bool {
        let Some(paint) = &self.first_paint else {
            return false;
        };
        let Some((_, draw)) = paint.draw.take().filter(|(at, _)| *at >= frame_started) else {
            return false;
        };
        let ms = |time: Duration| format!("{:.3}", time.as_secs_f64() * 1000.0);
        crate::window::diagnostics::record_buffered(
            diag,
            "office_card_painted",
            &[
                ("pane", pane),
                ("ms", &ms(paint.requested.elapsed())),
                ("paint_ms", &ms(paint.layout + draw)),
                ("layout_ms", &ms(paint.layout)),
                ("draw_ms", &ms(draw)),
                ("frame_cpu_ms", &ms(frame_cpu)),
            ],
        );
        self.first_paint = None;
        true
    }

    pub fn retry_rect(&self, area: [f32; 4]) -> Option<[f32; 4]> {
        self.retry.as_ref()?;
        let [l, t, r, b] = area;
        let top = (t + 26.0 + self.text.height()).min(b - 27.0);
        (top > t).then_some([l + 20.0, top, (l + 108.0).min(r - 20.0), top + 27.0])
    }

    pub fn draw(&self, frame: &Frame<'_>, area: [f32; 4], [layer, ink, border, accent]: [u32; 4]) {
        #[cfg(not(feature = "release"))]
        let started = self.first_paint.as_ref().map(|_| Instant::now());
        let [l, t, r, b] = area;
        let text_bottom = (t + 16.0 + self.text.height()).min(b);
        let button = self.retry_rect(area);
        let bar_y = text_bottom + 10.0;
        let bottom = button.map_or(bar_y + 5.0, |rect| rect[3]);
        frame.clip(area);
        frame.rounded_fill(
            [l + 8.0, t + 8.0, r - 8.0, (bottom + 8.0).min(b)],
            8.0,
            layer,
        );
        frame.text_layout(
            &self.text,
            [
                l + 20.0,
                t + 16.0,
                r - 20.0,
                button.map_or(text_bottom, |rect| text_bottom.min(rect[1])),
            ],
            ink,
            1.0,
        );
        if let Some(value) = self.progress {
            let w = (r - l - 40.0).max(0.0);
            frame.rounded_fill([l + 20.0, bar_y, l + 20.0 + w, bar_y + 5.0], 2.0, border);
            if value > 0.0 {
                frame.rounded_fill(
                    [l + 20.0, bar_y, l + 20.0 + w * value, bar_y + 5.0],
                    2.0,
                    accent,
                );
            }
        }
        if let (Some(text), Some(button)) = (&self.retry, button) {
            if crate::theme::palette().is_high_contrast {
                let p = crate::controls::button_paint(
                    crate::theme::palette(),
                    crate::controls::ButtonStyle::Normal,
                    true,
                    crate::controls::Visual::default(),
                );
                frame.rounded_fill(button, 5., p.fill);
                frame.rounded_outline(button, 5., 1., p.border);
                frame.text_layout(text, button, p.foreground, 1.);
            } else {
                frame.rounded_fill(button, 5.0, border);
                frame.text_layout(text, button, ink, 1.0);
            }
        }
        frame.unclip();
        #[cfg(not(feature = "release"))]
        if let Some((paint, started)) = self.first_paint.as_ref().zip(started) {
            paint.draw.set(Some((started, started.elapsed())));
        }
    }
}
