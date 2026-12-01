use crate::{filters::operator, CompareOp};

/// Validated Gregorian local civil date-time, with nanosecond precision.
/// Years are 1..=9999; no timezone, clock, DST or leap-second conversion is performed.
/// Callers convert last-write timestamps to this representation before matching.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LocalDateTime {
    year: i32,
    month: u8,
    day: u8,
    hour: u8,
    minute: u8,
    second: u8,
    nanosecond: u32,
}

impl LocalDateTime {
    /// Construct a validated civil time; invalid components return `None`.
    pub fn new(
        year: i32,
        month: u8,
        day: u8,
        hour: u8,
        minute: u8,
        second: u8,
        nanosecond: u32,
    ) -> Option<Self> {
        if !(1..=9999).contains(&year)
            || !(1..=12).contains(&month)
            || day == 0
            || day > month_days(year, month)
            || hour > 23
            || minute > 59
            || second > 59
            || nanosecond >= 1_000_000_000
        {
            return None;
        }
        Some(Self {
            year,
            month,
            day,
            hour,
            minute,
            second,
            nanosecond,
        })
    }

    /// Construct a validated date at local midnight.
    pub fn midnight(year: i32, month: u8, day: u8) -> Option<Self> {
        Self::new(year, month, day, 0, 0, 0, 0)
    }

    /// Gregorian year, month and day.
    pub fn date(self) -> (i32, u8, u8) {
        (self.year, self.month, self.day)
    }

    /// Hour, minute, second and nanosecond.
    pub fn time(self) -> (u8, u8, u8, u32) {
        (self.hour, self.minute, self.second, self.nanosecond)
    }

    fn previous_day(self) -> Option<Self> {
        if self.day > 1 {
            Self::midnight(self.year, self.month, self.day - 1)
        } else if self.month > 1 {
            Self::midnight(
                self.year,
                self.month - 1,
                month_days(self.year, self.month - 1),
            )
        } else {
            Self::midnight(self.year - 1, 12, 31)
        }
    }

    fn days_before(self, count: i32) -> Option<Self> {
        let mut date = Self::midnight(self.year, self.month, self.day)?;
        for _ in 0..count {
            date = date.previous_day()?;
        }
        Some(date)
    }

    fn weekday_from_monday(self) -> i32 {
        // 0001-01-01 was Monday in the proleptic Gregorian calendar.
        let prior_year = self.year - 1;
        let mut days = 365 * prior_year + prior_year / 4 - prior_year / 100 + prior_year / 400;
        for month in 1..self.month {
            days += i32::from(month_days(self.year, month));
        }
        (days + i32::from(self.day) - 1) % 7
    }
}

fn month_days(year: i32, month: u8) -> u8 {
    match month {
        4 | 6 | 9 | 11 => 30,
        2 => {
            if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) {
                29
            } else {
                28
            }
        }
        _ => 31,
    }
}

pub(crate) fn parse_date(text: &str, now: LocalDateTime) -> Option<(CompareOp, LocalDateTime)> {
    let preset = match text.to_ascii_lowercase().as_str() {
        "today" => Some(now.days_before(0)),
        "yesterday" => Some(now.days_before(1)),
        "thisweek" => Some(now.days_before(now.weekday_from_monday())),
        "lastweek" => Some(now.days_before(now.weekday_from_monday() + 7)),
        "thismonth" => Some(LocalDateTime::midnight(now.year, now.month, 1)),
        "lastmonth" => Some(if now.month == 1 {
            LocalDateTime::midnight(now.year - 1, 12, 1)
        } else {
            LocalDateTime::midnight(now.year, now.month - 1, 1)
        }),
        "thisyear" => Some(LocalDateTime::midnight(now.year, 1, 1)),
        "lastyear" => Some(LocalDateTime::midnight(now.year - 1, 1, 1)),
        _ => None,
    };
    if let Some(date) = preset {
        return Some((CompareOp::GreaterOrEqual, date?));
    }
    let (op, date) = operator(text);
    let bytes = date.as_bytes();
    if bytes.len() != 10
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || !bytes
            .iter()
            .enumerate()
            .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
    {
        return None;
    }
    Some((
        op,
        LocalDateTime::midnight(
            date[..4].parse().ok()?,
            date[5..7].parse().ok()?,
            date[8..].parse().ok()?,
        )?,
    ))
}
