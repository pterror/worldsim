//! Weekly schedules: days of the week, times of day and shifts, read off the base calendar.
//!
//! Civil time is the base mod's reading of engine time; the town keeps that time, so there is no time
//! zone here.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use worldsim_base::calendar;
use worldsim_engine::{Duration, Time};

pub const MS_PER_DAY: i64 = 86_400_000;
const MS_PER_MIN: i64 = 60_000;

/// Monday = 0 … Sunday = 6. 1970-01-01 was a Thursday.
pub fn weekday(t: Time) -> u32 {
    (t.0.div_euclid(MS_PER_DAY) + 3).rem_euclid(7) as u32
}

/// Midnight starting the day of `t`.
pub fn day_start(t: Time) -> Time {
    Time(t.0.div_euclid(MS_PER_DAY) * MS_PER_DAY)
}

pub fn minute_of_day(t: Time) -> u32 {
    (t.0.rem_euclid(MS_PER_DAY) / MS_PER_MIN) as u32
}

/// A time of day, in minutes after midnight. Written `"HH:MM"` in data.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Default, Hash)]
pub struct Tod(pub u16);

impl Tod {
    pub const fn hm(h: u16, m: u16) -> Tod {
        Tod(h * 60 + m)
    }
    pub fn on(self, day: Time) -> Time {
        day_start(day) + Duration::mins(self.0 as u64)
    }
}

impl Serialize for Tod {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&format!("{:02}:{:02}", self.0 / 60, self.0 % 60))
    }
}

impl<'de> Deserialize<'de> for Tod {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        let bad = || serde::de::Error::custom(format!("expected HH:MM, got {s:?}"));
        let (h, m) = s.split_once(':').ok_or_else(bad)?;
        let (h, m): (u16, u16) = (h.parse().map_err(|_| bad())?, m.parse().map_err(|_| bad())?);
        if h > 24 || m > 59 || (h == 24 && m > 0) {
            return Err(bad());
        }
        Ok(Tod(h * 60 + m))
    }
}

/// A set of weekdays, bit 0 = Monday. Written in data as `"mon-fri"`, `"sat,sun"`, `"daily"`,
/// `"weekdays"` or `"weekend"`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub struct Days(pub u8);

const DAY_NAMES: [&str; 7] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];

impl Days {
    pub const ALL: Days = Days(0x7f);
    pub const WEEKDAYS: Days = Days(0x1f);
    pub fn has(self, wd: u32) -> bool {
        self.0 & (1 << wd) != 0
    }
    pub fn count(self) -> u32 {
        self.0.count_ones()
    }
    fn parse(s: &str) -> Option<Days> {
        match s {
            "daily" => return Some(Days::ALL),
            "weekdays" => return Some(Days::WEEKDAYS),
            "weekend" => return Some(Days(0x60)),
            _ => {}
        }
        let idx = |n: &str| DAY_NAMES.iter().position(|d| *d == n.trim());
        let mut bits = 0u8;
        for part in s.split(',') {
            match part.split_once('-') {
                Some((a, b)) => {
                    let (a, b) = (idx(a)?, idx(b)?);
                    let mut i = a;
                    loop {
                        bits |= 1 << i;
                        if i == b {
                            break;
                        }
                        i = (i + 1) % 7;
                    }
                }
                None => bits |= 1 << idx(part)?,
            }
        }
        Some(Days(bits))
    }
}

impl Serialize for Days {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let names: Vec<&str> = (0..7)
            .filter(|i| self.has(*i))
            .map(|i| DAY_NAMES[i as usize])
            .collect();
        s.serialize_str(&names.join(","))
    }
}

impl<'de> Deserialize<'de> for Days {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Days::parse(&s.to_lowercase())
            .ok_or_else(|| serde::de::Error::custom(format!("bad days {s:?}")))
    }
}

/// A recurring stretch of time on some weekdays. `end` before `start` runs past midnight into the next
/// day (a night shift), and belongs to the day it starts.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Shift {
    pub days: Days,
    pub start: Tod,
    pub end: Tod,
}

impl Shift {
    pub fn length(&self) -> Duration {
        let mins = if self.end > self.start {
            self.end.0 - self.start.0
        } else {
            self.end.0 + 24 * 60 - self.start.0
        };
        Duration::mins(mins as u64)
    }

    /// The occurrence of this shift running at `t`: (start, end).
    pub fn current(&self, t: Time) -> Option<(Time, Time)> {
        for back in 0..2 {
            let day = Time(day_start(t).0 - back * MS_PER_DAY);
            if !self.days.has(weekday(day)) {
                continue;
            }
            let s = self.start.on(day);
            let e = s + self.length();
            if s <= t && t < e {
                return Some((s, e));
            }
        }
        None
    }

    /// The first occurrence starting at or after `t`.
    pub fn next_start(&self, t: Time) -> Option<Time> {
        if self.days.0 == 0 {
            return None;
        }
        (0..8)
            .map(|d| self.start.on(day_start(t) + Duration::days(d)))
            .find(|s| *s >= t && self.days.has(weekday(*s)))
    }

    /// Time this shift runs within `[from, to)`.
    pub fn overlap(&self, from: Time, to: Time) -> Duration {
        let mut total = 0u64;
        let mut day = Time(day_start(from).0 - MS_PER_DAY);
        while day < to {
            if self.days.has(weekday(day)) {
                let s = self.start.on(day);
                let e = s + self.length();
                let (a, b) = (s.max(from), e.min(to));
                if b > a {
                    total += (b - a).0;
                }
            }
            day += Duration::days(1);
        }
        Duration(total)
    }
}

/// Whether any of `shifts` runs at `t`, and until when.
pub fn running(shifts: &[Shift], t: Time) -> Option<Time> {
    shifts
        .iter()
        .filter_map(|s| s.current(t))
        .map(|(_, e)| e)
        .max()
}

pub fn next_start(shifts: &[Shift], t: Time) -> Option<Time> {
    shifts.iter().filter_map(|s| s.next_start(t)).min()
}

/// A date range, inclusive of both days, written as date strings in data.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Span {
    #[serde(with = "calendar::serde_time")]
    pub start: Time,
    #[serde(with = "calendar::serde_time")]
    pub end: Time,
}

impl Span {
    pub fn contains_day(&self, t: Time) -> bool {
        let d = day_start(t);
        d >= day_start(self.start) && d <= day_start(self.end)
    }
}

/// The first of September starting the school year that `t` falls in.
pub fn school_year_start(t: Time) -> Time {
    let c = calendar::to_civil(t);
    let year = if c.month >= 9 { c.year } else { c.year - 1 };
    calendar::parse(&format!("{year:04}-09-01")).expect("valid date")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> Time {
        calendar::parse(s).unwrap()
    }

    #[test]
    fn weekdays_and_shifts() {
        assert_eq!(weekday(t("2026-06-01")), 0); // a Monday
        assert_eq!(weekday(t("2026-06-07T23:00")), 6);
        let d: Days = serde_json::from_str("\"mon-fri\"").unwrap();
        assert_eq!(d, Days::WEEKDAYS);
        let d: Days = serde_json::from_str("\"fri-mon\"").unwrap();
        assert!(d.has(4) && d.has(6) && d.has(0) && !d.has(2));
        let s = Shift {
            days: Days::WEEKDAYS,
            start: Tod::hm(9, 0),
            end: Tod::hm(17, 0),
        };
        assert!(s.current(t("2026-06-01T10:00")).is_some());
        assert!(s.current(t("2026-06-06T10:00")).is_none());
        assert_eq!(
            s.next_start(t("2026-06-05T18:00")),
            Some(t("2026-06-08T09:00"))
        );
        assert_eq!(
            s.overlap(t("2026-06-01"), t("2026-06-08")),
            Duration::hours(40)
        );
        let night = Shift {
            days: Days(1),
            start: Tod::hm(22, 0),
            end: Tod::hm(6, 0),
        };
        assert_eq!(night.length(), Duration::hours(8));
        assert!(night.current(t("2026-06-02T03:00")).is_some());
        assert_eq!(
            night.overlap(t("2026-06-01"), t("2026-06-08")),
            Duration::hours(8)
        );
    }
}
