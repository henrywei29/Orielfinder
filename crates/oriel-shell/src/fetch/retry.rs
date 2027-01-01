use super::{Control, Error};
use std::time::{Duration, SystemTime};
use windows::{
    core::HSTRING,
    Win32::{
        Foundation::{FILETIME, SYSTEMTIME},
        Networking::WinHttp::WinHttpTimeToSystemTime,
        System::Time::SystemTimeToFileTime,
    },
};

pub(super) trait Clock: Sync {
    fn now(&self) -> SystemTime;
    fn wait(&self, control: &Control, duration: Duration);
}

pub(super) struct RealClock;

impl Clock for RealClock {
    fn now(&self) -> SystemTime {
        SystemTime::now()
    }
    fn wait(&self, control: &Control, duration: Duration) {
        control.wait(duration);
    }
}

pub(super) fn retry_after(value: &str, now: SystemTime) -> Option<Duration> {
    if let Ok(seconds) = value.trim().parse() {
        return Some(Duration::from_secs(seconds));
    }
    let when = http_date(value)?;
    Some(when.duration_since(now).unwrap_or_default())
}

pub(super) fn http_date(value: &str) -> Option<SystemTime> {
    let mut date = SYSTEMTIME::default();
    let mut file = FILETIME::default();
    // SAFETY: the UTF-16 date lives through parsing and both outputs are initialized.
    unsafe {
        WinHttpTimeToSystemTime(&HSTRING::from(value), &mut date).ok()?;
        SystemTimeToFileTime(&date, &mut file).ok()?;
    }
    let ticks = (u64::from(file.dwHighDateTime) << 32) | u64::from(file.dwLowDateTime);
    let seconds = (ticks / 10_000_000).saturating_sub(11_644_473_600);
    SystemTime::UNIX_EPOCH.checked_add(Duration::from_secs(seconds))
}

impl Error {
    pub(super) fn retryable(&self) -> bool {
        matches!(
            self,
            Self::Transient | Self::Http(408 | 429 | 500 | 502 | 503 | 504)
        )
    }
}

#[derive(Default)]
pub(super) struct Retries {
    attempts: u32,
    high_water: u64,
}

impl Retries {
    pub fn delay(
        &mut self,
        error: Error,
        after: Option<Duration>,
        written: u64,
        clock: &dyn Clock,
        control: &Control,
    ) -> Result<(), Error> {
        if !error.retryable() {
            return Err(error);
        }
        if written > self.high_water {
            self.high_water = written;
            self.attempts = 0;
        }
        let duration = after.unwrap_or_else(|| Duration::from_secs(1 << self.attempts));
        if duration > Duration::from_secs(600) {
            return Err(clock
                .now()
                .checked_add(duration)
                .map_or(Error::InvalidResponse, Error::RetryAt));
        }
        if self.attempts >= 5 {
            return Err(error);
        }
        self.attempts += 1;
        clock.wait(control, duration);
        control.check()
    }
}
