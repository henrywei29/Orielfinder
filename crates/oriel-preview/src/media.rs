//! Shared media transport and layout rules. Time is supplied by the caller.
use std::{path::Path, time::Duration};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Audio,
    Video,
}

pub fn kind(path: &Path, content_type: &str) -> Kind {
    match content_type.split_once('/').map(|(major, _)| major) {
        Some(major) if major.eq_ignore_ascii_case("video") => Kind::Video,
        Some(major) if major.eq_ignore_ascii_case("audio") => Kind::Audio,
        _ if path.extension().is_some_and(|ext| {
            ["mp4", "avi", "mkv", "mov", "wmv", "m4v", "webm"]
                .iter()
                .any(|video| ext.eq_ignore_ascii_case(video))
        }) =>
        {
            Kind::Video
        }
        _ => Kind::Audio,
    }
}

pub fn duration_label(seconds: u64) -> String {
    format!(
        "{:02}:{:02}:{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )
}

pub fn time_label(position: f64) -> String {
    let seconds = position as u64;
    if seconds >= 3600 {
        format!(
            "{}:{:02}:{:02}",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        )
    } else {
        format!("{}:{:02}", seconds / 60, seconds % 60)
    }
}

pub fn progress(position: f64, duration: f64) -> f64 {
    if position.is_finite() && duration.is_finite() && duration > 0.0 {
        (position / duration).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

pub fn seek_time(x: f32, left: f32, right: f32, duration: f64) -> f64 {
    if duration.is_finite() && duration > 0.0 {
        progress(f64::from(x - left), f64::from(right - left)) * duration
    } else {
        0.0
    }
}

pub fn is_ended(paused: bool, position: f64, duration: f64) -> bool {
    paused && progress(position, duration) == 1.0
}

pub fn aspect_fit([w, h]: [u32; 2], [l, t, r, b]: [f32; 4], max_height: f32) -> [f32; 4] {
    if w == 0 || h == 0 || r <= l || b <= t || max_height <= 0.0 {
        return [l, t, l, t];
    }
    let scale = ((r - l) / w as f32).min((b - t).min(max_height) / h as f32);
    let (w, h) = (w as f32 * scale, h as f32 * scale);
    let (x, y) = ((l + r - w) / 2.0, (t + b - h) / 2.0);
    [x, y, x + w, y + h]
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Poster,
    Loading,
    Playing,
    Paused,
    Ended,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Transport {
    Open,
    Resume,
    Pause,
    Seek(f64),
    Release,
}

#[derive(Default)]
pub struct Player {
    phase: Phase,
    next_sample: Duration,
    seeking: bool,
    pending_seek: Option<f64>,
    resume_after_seek: bool,
}

impl Player {
    pub fn phase(&self) -> Phase {
        self.phase
    }

    pub fn play(&mut self) -> Option<Transport> {
        match self.phase {
            Phase::Poster | Phase::Ended | Phase::Error => {
                self.phase = Phase::Loading;
                Some(Transport::Open)
            }
            Phase::Paused if self.seeking => {
                self.resume_after_seek = true;
                None
            }
            Phase::Paused => Some(Transport::Resume),
            _ => None,
        }
    }

    pub fn pause(&mut self) -> Option<Transport> {
        self.resume_after_seek = false;
        (self.phase == Phase::Playing).then_some(Transport::Pause)
    }

    pub fn seek(&mut self, time: f64, duration: f64) -> Option<Transport> {
        if !matches!(self.phase, Phase::Playing | Phase::Paused)
            || !time.is_finite()
            || !duration.is_finite()
            || duration <= 0.0
        {
            return None;
        }
        let time = time.clamp(0.0, duration);
        if self.seeking {
            self.pending_seek = Some(time);
            return None;
        }
        self.seeking = true;
        Some(Transport::Seek(time))
    }

    pub fn seeked(&mut self) -> Option<Transport> {
        if let Some(time) = self.pending_seek.take() {
            return Some(Transport::Seek(time));
        }
        self.seeking = false;
        (std::mem::take(&mut self.resume_after_seek) && self.phase == Phase::Paused)
            .then_some(Transport::Resume)
    }

    pub fn playing(&mut self) {
        if matches!(self.phase, Phase::Loading | Phase::Paused) {
            self.phase = Phase::Playing;
            self.next_sample = Duration::ZERO;
        }
    }

    pub fn paused(&mut self) {
        if self.phase == Phase::Playing {
            self.phase = Phase::Paused;
        }
    }

    pub fn ended(&mut self) {
        self.phase = Phase::Ended;
    }

    pub fn failed(&mut self) {
        self.phase = Phase::Error;
    }

    pub fn release(&mut self) -> Option<Transport> {
        let previous = std::mem::take(self);
        (previous.phase != Phase::Poster).then_some(Transport::Release)
    }

    pub fn sample_due(&mut self, now: Duration) -> bool {
        if self.phase != Phase::Playing || now < self.next_sample {
            return false;
        }
        self.next_sample = now.saturating_add(Duration::from_millis(500));
        true
    }
}
