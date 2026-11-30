//! Platform-independent Office preview decisions.
mod cache;
mod ooxml;
pub mod wire;

pub use cache::{Cache, Key, Phase};
pub use ooxml::{check_package, Package};
use std::time::{Duration, Instant};

pub const TIMEOUT: Duration = Duration::from_secs(45);
pub const IDLE: Duration = Duration::from_secs(120);
/// PR-23: warm instances other than the most recently used one quit sooner, so app exit
/// rarely has to quit (sequentially) more than one Office app.
pub const SECONDARY_IDLE: Duration = Duration::from_secs(20);

/// Idle limit of a warm session last used at `used` when the newest warm session was used
/// at `newest`; `idle` is the primary limit (Dev hooks may shorten it).
pub fn idle_limit(used: Instant, newest: Instant, idle: Duration) -> Duration {
    if used >= newest {
        idle
    } else {
        idle.min(SECONDARY_IDLE)
    }
}

pub fn timed_out(elapsed: Duration) -> bool {
    elapsed >= TIMEOUT
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum App {
    Word = 1,
    Excel,
    PowerPoint,
}

impl App {
    pub const ALL: [Self; 3] = [Self::Word, Self::Excel, Self::PowerPoint];

    pub fn label(self) -> &'static str {
        match self {
            Self::Word => "Word",
            Self::Excel => "Excel",
            Self::PowerPoint => "PowerPoint",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Format {
    Doc,
    Docx,
    Xls,
    Xlsx,
    Ppt,
    Pptx,
}

impl Format {
    pub fn from_extension(ext: &str) -> Option<Self> {
        Some(match ext.to_ascii_lowercase().as_str() {
            "doc" => Self::Doc,
            "docx" => Self::Docx,
            "xls" => Self::Xls,
            "xlsx" => Self::Xlsx,
            "ppt" => Self::Ppt,
            "pptx" => Self::Pptx,
            _ => return None,
        })
    }

    pub fn app(self) -> App {
        match self {
            Self::Doc | Self::Docx => App::Word,
            Self::Xls | Self::Xlsx => App::Excel,
            Self::Ppt | Self::Pptx => App::PowerPoint,
        }
    }

    pub fn leaf(self) -> &'static str {
        match self {
            Self::Doc => "source.doc",
            Self::Docx => "source.docx",
            Self::Xls => "source.xls",
            Self::Xlsx => "source.xlsx",
            Self::Ppt => "source.ppt",
            Self::Pptx => "source.pptx",
        }
    }

    pub fn modern(self) -> bool {
        matches!(self, Self::Docx | Self::Xlsx | Self::Pptx)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Failure {
    Convert = 1,
    UserAppRunning,
    TooLarge,
    Unsafe,
    HostLost,
    Timeout,
    Access,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FailureText {
    Modern,
    Legacy,
    /// PR-20: the user's own instance of this app blocks a private one.
    UserAppRunning(App),
    TooLarge,
    Unsafe,
    Access,
}

impl Failure {
    pub fn text(self, format: Format) -> FailureText {
        match self {
            Self::TooLarge => FailureText::TooLarge,
            Self::Unsafe => FailureText::Unsafe,
            Self::Access => FailureText::Access,
            Self::UserAppRunning => FailureText::UserAppRunning(format.app()),
            _ if format.modern() => FailureText::Modern,
            _ => FailureText::Legacy,
        }
    }

    pub fn retry(self) -> bool {
        matches!(self, Self::Timeout | Self::HostLost | Self::UserAppRunning)
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::Convert => "convert",
            Self::UserAppRunning => "user_app_running",
            Self::TooLarge => "too_large",
            Self::Unsafe => "unsafe",
            Self::HostLost => "host_lost",
            Self::Timeout => "timeout",
            Self::Access => "access",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Decision {
    Create,
    Reuse,
    Refuse,
    ReleaseWithoutQuit,
    Quit,
}

pub fn activation(app: App, existing: bool) -> Decision {
    if app == App::PowerPoint && existing {
        Decision::Refuse
    } else {
        Decision::Create
    }
}

pub fn retained(checks_pass: bool, quitting: bool) -> Decision {
    match (checks_pass, quitting) {
        (false, _) => Decision::ReleaseWithoutQuit,
        (true, false) => Decision::Reuse,
        (true, true) => Decision::Quit,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stage {
    Copying(u64, u64),
    Checking,
    Queued,
    Converting,
    Opening,
    Exporting(u64),
    Ready,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Detail {
    Copy,
    Copied(u64, u64),
    Checking,
    Queued,
    Converting,
    Opening,
    Export,
    Exported(u64),
    Ready,
}

impl Stage {
    pub fn step(self) -> u8 {
        match self {
            Self::Copying(..) => 0,
            Self::Checking => 1,
            Self::Queued | Self::Converting => 2,
            Self::Opening => 3,
            Self::Exporting(_) => 4,
            Self::Ready => 5,
        }
    }

    pub fn value(self) -> f32 {
        if let Self::Copying(bytes, total) = self {
            return bytes.min(total) as f32 / total.max(1) as f32;
        }
        f32::from(self.step())
    }

    pub fn detail(self) -> Detail {
        match self {
            Self::Copying(0, _) | Self::Copying(_, 0) => Detail::Copy,
            Self::Copying(bytes, total) => Detail::Copied(bytes, total),
            Self::Checking => Detail::Checking,
            Self::Queued => Detail::Queued,
            Self::Converting => Detail::Converting,
            Self::Opening => Detail::Opening,
            Self::Exporting(0) => Detail::Export,
            Self::Exporting(bytes) => Detail::Exported(bytes),
            Self::Ready => Detail::Ready,
        }
    }
}

pub struct Progress {
    generation: u64,
    pub stage: Stage,
}

impl Progress {
    pub fn new(generation: u64) -> Self {
        Self {
            generation,
            stage: Stage::Copying(0, 0),
        }
    }

    pub fn apply(&mut self, generation: u64, next: Stage) -> bool {
        if generation != self.generation || !self.advances(next) {
            return false;
        }
        self.stage = next;
        true
    }

    fn advances(&self, next: Stage) -> bool {
        match (self.stage, next) {
            (Stage::Exporting(a), Stage::Exporting(b)) => b > a,
            (Stage::Copying(..), Stage::Copying(..)) => next.value() > self.stage.value(),
            (Stage::Queued, Stage::Converting) => true,
            _ => next.step() > self.stage.step(),
        }
    }
}

#[cfg(test)]
mod tests;
