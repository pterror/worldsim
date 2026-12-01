//! The base mod's reading of engine time: milliseconds since 1970-01-01T00:00 UTC, proleptic Gregorian.

use serde::{Deserialize, Deserializer, Serializer};
use worldsim_engine::Time;

const MS_PER_DAY: i64 = 86_400_000;

/// Days since 1970-01-01 for a civil date. Howard Hinnant's `days_from_civil`.
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m = m as i64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Civil date for days since 1970-01-01. Howard Hinnant's `civil_from_days`.
pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Civil {
    pub year: i64,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

pub fn to_civil(t: Time) -> Civil {
    let days = t.0.div_euclid(MS_PER_DAY);
    let ms = t.0.rem_euclid(MS_PER_DAY);
    let (year, month, day) = civil_from_days(days);
    let s = (ms / 1000) as u32;
    Civil {
        year,
        month,
        day,
        hour: s / 3600,
        minute: s / 60 % 60,
        second: s % 60,
    }
}

pub fn from_civil(c: Civil) -> Time {
    let days = days_from_civil(c.year, c.month, c.day);
    Time(days * MS_PER_DAY + (c.hour as i64 * 3600 + c.minute as i64 * 60 + c.second as i64) * 1000)
}

/// Parses `YYYY-MM-DD`, `YYYY-MM-DDTHH:MM` or `YYYY-MM-DDTHH:MM:SS` (UTC).
pub fn parse(s: &str) -> Result<Time, String> {
    let bad = || format!("expected YYYY-MM-DD[THH:MM[:SS]], got {s:?}");
    let (date, time) = match s.split_once('T') {
        Some((d, t)) => (d, Some(t)),
        None => (s, None),
    };
    let mut dp = date.splitn(3, '-');
    let year: i64 = dp.next().and_then(|v| v.parse().ok()).ok_or_else(bad)?;
    let month: u32 = dp.next().and_then(|v| v.parse().ok()).ok_or_else(bad)?;
    let day: u32 = dp.next().and_then(|v| v.parse().ok()).ok_or_else(bad)?;
    let (mut hour, mut minute, mut second) = (0, 0, 0);
    if let Some(t) = time {
        let mut tp = t.split(':');
        hour = tp.next().and_then(|v| v.parse().ok()).ok_or_else(bad)?;
        minute = tp.next().and_then(|v| v.parse().ok()).ok_or_else(bad)?;
        if let Some(sec) = tp.next() {
            second = sec.parse().map_err(|_| bad())?;
        }
    }
    let max_day = if month == 12 {
        31
    } else {
        (days_from_civil(year, month + 1, 1) - days_from_civil(year, month, 1)) as u32
    };
    if !(1..=12).contains(&month)
        || day == 0
        || day > max_day
        || hour > 23
        || minute > 59
        || second > 59
    {
        return Err(bad());
    }
    Ok(from_civil(Civil {
        year,
        month,
        day,
        hour,
        minute,
        second,
    }))
}

/// The day of `t` as someone at `now` would say it: "today", "yesterday", "on Sunday" within the past
/// week, else "on 3 May" (with the year if it was another year).
pub fn spoken_day(t: Time, now: Time) -> String {
    const WEEKDAYS: [&str; 7] = [
        "Thursday",
        "Friday",
        "Saturday",
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
    ];
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let day = t.0.div_euclid(MS_PER_DAY);
    let today = now.0.div_euclid(MS_PER_DAY);
    match today - day {
        0 => "today".into(),
        1 => "yesterday".into(),
        2..=6 => format!("on {}", WEEKDAYS[day.rem_euclid(7) as usize]),
        _ => {
            let c = to_civil(t);
            let month = MONTHS[(c.month as usize).saturating_sub(1).min(11)];
            if c.year == to_civil(now).year {
                format!("on {} {month}", c.day)
            } else {
                format!("on {} {month} {}", c.day, c.year)
            }
        }
    }
}

pub fn format(t: Time) -> String {
    let c = to_civil(t);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
        c.year, c.month, c.day, c.hour, c.minute, c.second
    )
}

/// Whole years from `born` to `at`, counting a birthday as reached on its date (29 February birthdays
/// are reached on 1 March in common years).
pub fn age_years(born: Time, at: Time) -> i64 {
    let b = to_civil(born);
    let a = to_civil(at);
    let mut years = a.year - b.year;
    if (a.month, a.day) < (b.month, b.day) {
        years -= 1;
    }
    years
}

/// The instant someone born at `born` turns `years` old.
pub fn birthday(born: Time, years: i64) -> Time {
    let b = to_civil(born);
    let year = b.year + years;
    let (month, day) = if b.month == 2
        && b.day == 29
        && days_from_civil(year, 3, 1) - days_from_civil(year, 2, 1) == 28
    {
        (3, 1)
    } else {
        (b.month, b.day)
    };
    from_civil(Civil {
        year,
        month,
        day,
        hour: 0,
        minute: 0,
        second: 0,
    })
}

/// Serde for a [`Time`] field that data files write as a date string; integers are accepted too.
pub mod serde_time {
    use super::*;

    pub fn serialize<S: Serializer>(t: &Time, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_i64(t.0)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Time, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Ms(i64),
            Civil(String),
        }
        match Raw::deserialize(d)? {
            Raw::Ms(ms) => Ok(Time(ms)),
            Raw::Civil(s) => parse(&s).map_err(serde::de::Error::custom),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips() {
        for s in [
            "1970-01-01T00:00:00",
            "2026-06-01T07:30:00",
            "1950-02-28T23:59:59",
            "2000-02-29T12:00:00",
        ] {
            assert_eq!(format(parse(s).unwrap()), s);
        }
        assert!(parse("2026-02-29").is_err());
        assert!(parse("2026-13-01").is_err());
    }

    #[test]
    fn ages() {
        let born = parse("2008-06-02").unwrap();
        assert_eq!(age_years(born, parse("2026-06-01T23:59").unwrap()), 17);
        assert_eq!(age_years(born, parse("2026-06-02").unwrap()), 18);
        assert_eq!(birthday(born, 18), parse("2026-06-02").unwrap());
        let leap = parse("2004-02-29").unwrap();
        assert_eq!(birthday(leap, 18), parse("2022-03-01").unwrap());
        assert_eq!(age_years(leap, parse("2022-02-28").unwrap()), 17);
        assert_eq!(age_years(leap, parse("2022-03-01").unwrap()), 18);
    }
}
