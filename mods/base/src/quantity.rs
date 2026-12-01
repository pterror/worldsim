//! Shared ways of representing quantities.
//!
//! There is no default representation. A mod picks per quantity:
//! - a plain number in named units where measurement is the better model (lengths, masses);
//! - [`Level`] for a number that changes continuously at a known rate between events, evaluated lazily so
//!   that nothing is updated on a tick;
//! - [`Mag`] and [`compare`] where people reason by order of magnitude rather than by measuring (much
//!   wider, slightly heavier, about the same);
//! - hand-modelled cases, written as code in the mod that owns them.

use serde::{Deserialize, Serialize};
use worldsim_engine::{Duration, Time};

/// A quantity that changes linearly between events: `value` at `at`, changing by `per_hour` per hour,
/// clamped to `[min, max]`. Read it with [`Level::at`]; change the rate with [`Level::set_rate`]. To act
/// when it crosses a threshold, schedule an event at [`Level::rises_to`] or [`Level::falls_to`] instead of polling.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Level {
    pub value: f64,
    pub per_hour: f64,
    pub at: Time,
    pub min: f64,
    pub max: f64,
}

impl Level {
    pub fn new(value: f64, per_hour: f64, at: Time, min: f64, max: f64) -> Self {
        Level {
            value: value.clamp(min, max),
            per_hour,
            at,
            min,
            max,
        }
    }

    pub fn at(&self, t: Time) -> f64 {
        let hours = if t >= self.at {
            (t - self.at).as_hours_f64()
        } else {
            -(self.at - t).as_hours_f64()
        };
        (self.value + self.per_hour * hours).clamp(self.min, self.max)
    }

    /// Re-bases the level at `t` and changes its rate from then on.
    pub fn set_rate(&mut self, t: Time, per_hour: f64) {
        self.value = self.at(t);
        self.at = t;
        self.per_hour = per_hour;
    }

    /// Re-bases the level at `t` and adds `delta` (clamped).
    pub fn add(&mut self, t: Time, delta: f64) {
        self.value = (self.at(t) + delta).clamp(self.min, self.max);
        self.at = t;
    }

    /// The first instant at or after `from` when the level is at or above `threshold`; `None` if it never
    /// gets there at the current rate.
    pub fn rises_to(&self, threshold: f64, from: Time) -> Option<Time> {
        let now = self.at(from);
        if now >= threshold {
            return Some(from);
        }
        if self.per_hour <= 0.0 || threshold > self.max {
            return None;
        }
        Some(from + Duration::from_secs_f64((threshold - now) / self.per_hour * 3600.0))
    }

    /// The first instant at or after `from` when the level is at or below `threshold`.
    pub fn falls_to(&self, threshold: f64, from: Time) -> Option<Time> {
        let now = self.at(from);
        if now <= threshold {
            return Some(from);
        }
        if self.per_hour >= 0.0 || threshold < self.min {
            return None;
        }
        Some(from + Duration::from_secs_f64((now - threshold) / -self.per_hour * 3600.0))
    }
}

/// An order of magnitude, as a person would judge it without measuring. Adjacent steps differ by about a
/// factor of `MAG_STEP`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Mag(pub i8);

pub const MAG_STEP: f64 = 3.0;

impl Mag {
    /// The magnitude of a positive measured value, relative to `unit`.
    pub fn of(value: f64, unit: f64) -> Mag {
        if value <= 0.0 || unit <= 0.0 {
            return Mag(i8::MIN);
        }
        Mag((value / unit).log(MAG_STEP).round().clamp(-127.0, 127.0) as i8)
    }
}

/// A qualitative comparison of `a` with `b`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cmp {
    MuchLess,
    Less,
    Same,
    More,
    MuchMore,
}

/// Compares two measured values as a person would: within `same` (a ratio, e.g. 1.1) they are the same;
/// beyond `much` (e.g. 2.0) one is much larger.
pub fn compare(a: f64, b: f64, same: f64, much: f64) -> Cmp {
    if a <= 0.0 && b <= 0.0 {
        return Cmp::Same;
    }
    if b <= 0.0 {
        return Cmp::MuchMore;
    }
    if a <= 0.0 {
        return Cmp::MuchLess;
    }
    let r = a / b;
    if r >= much {
        Cmp::MuchMore
    } else if r > same {
        Cmp::More
    } else if r * much <= 1.0 {
        Cmp::MuchLess
    } else if r * same < 1.0 {
        Cmp::Less
    } else {
        Cmp::Same
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn level_is_lazy_and_predicts_crossings() {
        let mut l = Level::new(0.2, 0.1, Time(0), 0.0, 1.0);
        assert!((l.at(Time(0) + Duration::hours(3)) - 0.5).abs() < 1e-9);
        assert_eq!(l.rises_to(0.7, Time(0)), Some(Time(0) + Duration::hours(5)));
        l.set_rate(Time(0) + Duration::hours(1), -0.3);
        assert!((l.at(Time(0) + Duration::hours(2)) - 0.0).abs() < 1e-9);
        assert_eq!(l.rises_to(0.7, Time(0) + Duration::hours(1)), None);
        assert_eq!(
            l.falls_to(0.0, Time(0) + Duration::hours(1)),
            Some(Time(0) + Duration::hours(2))
        );
    }

    #[test]
    fn comparisons() {
        assert_eq!(compare(10.0, 10.5, 1.1, 2.0), Cmp::Same);
        assert_eq!(compare(13.0, 10.0, 1.1, 2.0), Cmp::More);
        assert_eq!(compare(30.0, 10.0, 1.1, 2.0), Cmp::MuchMore);
        assert_eq!(compare(4.0, 10.0, 1.1, 2.0), Cmp::MuchLess);
        assert_eq!(compare(8.0, 10.0, 1.1, 2.0), Cmp::Less);
        assert!(Mag::of(90.0, 1.0) > Mag::of(10.0, 1.0));
    }
}
