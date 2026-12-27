use crate::{
    filters::{operator, split_range, Limit},
    CompareOp,
};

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

    fn end_of_day(self) -> Self {
        Self {
            hour: 23,
            minute: 59,
            second: 59,
            nanosecond: 999_999_999,
            ..self
        }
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

/// `date:` takes a word such as `today`, a day, a month, a year, or a range of them.
pub(crate) fn parse_date(text: &str, now: LocalDateTime) -> Option<Limit<LocalDateTime>> {
    if let Some(start) = start_of_preset(text, now) {
        return Some(Limit::Compared(CompareOp::GreaterOrEqual, start));
    }
    if let Some((from, to)) = split_range(text) {
        return Limit::from_to(Period::parse(from)?.first, Period::parse(to)?.last);
    }
    let (op, period) = operator(text);
    Some(Period::parse(period)?.limit(op))
}

/// Whether a time is within the limit.
pub(crate) fn allows(limit: Limit<LocalDateTime>, time: LocalDateTime) -> bool {
    match limit {
        // The threshold is a midnight, and the whole day counts.
        Limit::Compared(CompareOp::Equals, day) => time.date() == day.date(),
        _ => limit.allows(time),
    }
}

/// The midnight from which on everything counts.
fn start_of_preset(text: &str, now: LocalDateTime) -> Option<LocalDateTime> {
    match text.to_ascii_lowercase().as_str() {
        "today" => now.days_before(0),
        "yesterday" => now.days_before(1),
        // A midnight again, so that the oldest day is there as a whole.
        "week" => now.days_before(7),
        "month" => now.days_before(30),
        "year" => now.days_before(365),
        "thisweek" => now.days_before(now.weekday_from_monday()),
        "lastweek" => now.days_before(now.weekday_from_monday() + 7),
        "thismonth" => LocalDateTime::midnight(now.year, now.month, 1),
        "lastmonth" if now.month == 1 => LocalDateTime::midnight(now.year - 1, 12, 1),
        "lastmonth" => LocalDateTime::midnight(now.year, now.month - 1, 1),
        "thisyear" => LocalDateTime::midnight(now.year, 1, 1),
        "lastyear" => LocalDateTime::midnight(now.year - 1, 1, 1),
        _ => None,
    }
}

/// `2026`, `2026-07` or `2026-07-15`: its first and its last moment.
struct Period {
    first: LocalDateTime,
    last: LocalDateTime,
    is_day: bool,
}

impl Period {
    fn parse(text: &str) -> Option<Self> {
        let parts: Vec<_> = text.split('-').collect();
        let (first, last_day) = match parts[..] {
            [year] => {
                let year = number(year, 4)?;
                (
                    LocalDateTime::midnight(year, 1, 1)?,
                    LocalDateTime::midnight(year, 12, 31)?,
                )
            }
            [year, month] => {
                let (year, month) = (number(year, 4)?, number(month, 2)?);
                (
                    LocalDateTime::midnight(year, month, 1)?,
                    LocalDateTime::midnight(year, month, month_days(year, month))?,
                )
            }
            [year, month, day] => {
                let (year, month) = (number(year, 4)?, number(month, 2)?);
                let day = LocalDateTime::midnight(year, month, number(day, 2)?)?;
                (day, day)
            }
            _ => return None,
        };
        Some(Self {
            first,
            last: last_day.end_of_day(),
            is_day: parts.len() == 3,
        })
    }

    fn limit(self, op: Option<CompareOp>) -> Limit<LocalDateTime> {
        use CompareOp::*;
        if self.is_day {
            // `>2026-07-15` has always meant "after that midnight".
            return Limit::Compared(op.unwrap_or(Equals), self.first);
        }
        match op {
            None | Some(Equals) => Limit::Range(self.first, self.last),
            Some(op @ (GreaterOrEqual | LessThan)) => Limit::Compared(op, self.first),
            Some(op @ (GreaterThan | LessOrEqual)) => Limit::Compared(op, self.last),
        }
    }
}

/// A number that is written with exactly so many digits.
fn number<T: std::str::FromStr>(text: &str, digits: usize) -> Option<T> {
    let is_number = text.len() == digits && text.bytes().all(|byte| byte.is_ascii_digit());
    is_number.then(|| text.parse().ok())?
}
