//! Local calendar fields with the UTC offset in force at capture time.
use std::{fmt, str::FromStr};
use windows::Win32::System::{
    SystemInformation::GetLocalTime,
    Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timestamp {
    pub year: u16,
    pub month: u16,
    pub day: u16,
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
    pub millisecond: u16,
    pub offset_minutes: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimestampError;

impl Timestamp {
    pub fn now() -> Self {
        let mut zone = TIME_ZONE_INFORMATION::default();
        // SAFETY: zone is a writable output buffer; GetLocalTime returns an owned value.
        let (local, kind) = unsafe { (GetLocalTime(), GetTimeZoneInformation(&mut zone)) };
        let seasonal = match kind {
            1 => zone.StandardBias,
            2 => zone.DaylightBias,
            _ => 0,
        };
        Self {
            year: local.wYear,
            month: local.wMonth,
            day: local.wDay,
            hour: local.wHour,
            minute: local.wMinute,
            second: local.wSecond,
            millisecond: local.wMilliseconds,
            offset_minutes: -(zone.Bias + seasonal),
        }
    }

    pub fn parse(input: &str) -> Result<Self, TimestampError> {
        input.parse()
    }

    /// Local calendar day since 0001-01-01; deliberately independent of the UTC offset.
    pub fn day_number(&self) -> i32 {
        let year = i32::from(self.year) - 1;
        let preceding_months: i32 = (1..self.month)
            .map(|m| i32::from(days_in_month(self.year, m)))
            .sum();
        365 * year + year / 4 - year / 100 + year / 400 + preceding_months + i32::from(self.day) - 1
    }

    pub(super) fn backup_stamp(&self) -> String {
        format!(
            "{:04}{:02}{:02}{:02}{:02}{:02}",
            self.year, self.month, self.day, self.hour, self.minute, self.second
        )
    }
}

fn days_in_month(year: u16, month: u16) -> u16 {
    match month {
        4 | 6 | 9 | 11 => 30,
        2 if year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)) => {
            29
        }
        2 => 28,
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        _ => 0,
    }
}

impl FromStr for Timestamp {
    type Err = TimestampError;
    fn from_str(input: &str) -> Result<Self, Self::Err> {
        let b = input.as_bytes();
        if b.len() < 20
            || !b.is_ascii()
            || b[4] != b'-'
            || b[7] != b'-'
            || b[10] != b'T'
            || b[13] != b':'
            || b[16] != b':'
        {
            return Err(TimestampError);
        }
        let number = |start, end| -> Result<u16, TimestampError> {
            let bytes = &b[start..end];
            if !bytes.iter().all(u8::is_ascii_digit) {
                return Err(TimestampError);
            }
            Ok(bytes.iter().fold(0u16, |n, c| n * 10 + u16::from(c - b'0')))
        };
        let mut zone_start = 19;
        let mut millisecond = 0;
        if b[19] == b'.' {
            zone_start = 20;
            while b.get(zone_start).is_some_and(u8::is_ascii_digit) {
                zone_start += 1;
            }
            let digits = zone_start - 20;
            if !(1..=9).contains(&digits) {
                return Err(TimestampError);
            }
            // The public representation has millisecond resolution, like GetLocalTime.
            millisecond = number(20, 20 + digits.min(3))? * 10u16.pow(3 - digits.min(3) as u32);
        }
        let (hours, minutes, sign) = match b.get(zone_start..) {
            Some([b'Z']) => (0, 0, 1),
            Some([sign @ (b'+' | b'-'), _, _, b':', _, _]) => (
                number(zone_start + 1, zone_start + 3)?,
                number(zone_start + 4, zone_start + 6)?,
                if *sign == b'-' { -1 } else { 1 },
            ),
            _ => return Err(TimestampError),
        };
        let value = Self {
            year: number(0, 4)?,
            month: number(5, 7)?,
            day: number(8, 10)?,
            hour: number(11, 13)?,
            minute: number(14, 16)?,
            second: number(17, 19)?,
            millisecond,
            offset_minutes: (i32::from(hours) * 60 + i32::from(minutes)) * sign,
        };
        if value.year == 0
            || value.month == 0
            || value.month > 12
            || value.day == 0
            || value.day > days_in_month(value.year, value.month)
            || value.hour > 23
            || value.minute > 59
            || value.second > 59
            || hours > 23
            || minutes > 59
        {
            return Err(TimestampError);
        }
        Ok(value)
    }
}

impl fmt::Display for Timestamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let offset = self.offset_minutes.unsigned_abs();
        write!(
            f,
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}{}{:02}:{:02}",
            self.year,
            self.month,
            self.day,
            self.hour,
            self.minute,
            self.second,
            self.millisecond,
            if self.offset_minutes < 0 { '-' } else { '+' },
            offset / 60,
            offset % 60
        )
    }
}
