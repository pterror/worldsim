//! Simulation time.
//!
//! Time is an instant in milliseconds on a timeline whose epoch the engine does not interpret. Mods give
//! it meaning (the base mod reads it as milliseconds since 1970-01-01 UTC). There is no tick: time only
//! moves when the scheduler advances to the next event or a driver advances it explicitly.

use serde::{Deserialize, Serialize};
use std::ops::{Add, AddAssign, Sub};

#[derive(
    Copy, Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct Time(pub i64);

/// A span of time in milliseconds. Never negative.
#[derive(
    Copy, Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct Duration(pub u64);

impl Duration {
    pub const ZERO: Duration = Duration(0);
    pub const fn ms(ms: u64) -> Self {
        Duration(ms)
    }
    pub const fn secs(s: u64) -> Self {
        Duration(s * 1000)
    }
    pub const fn mins(m: u64) -> Self {
        Duration(m * 60_000)
    }
    pub const fn hours(h: u64) -> Self {
        Duration(h * 3_600_000)
    }
    pub const fn days(d: u64) -> Self {
        Duration(d * 86_400_000)
    }
    pub fn as_secs_f64(self) -> f64 {
        self.0 as f64 / 1000.0
    }
    pub fn as_hours_f64(self) -> f64 {
        self.0 as f64 / 3_600_000.0
    }
    pub fn from_secs_f64(s: f64) -> Self {
        Duration((s.max(0.0) * 1000.0).round() as u64)
    }
}

impl Time {
    pub const MAX: Time = Time(i64::MAX);
    /// The span from `earlier` to `self`, zero if `earlier` is later.
    pub fn since(self, earlier: Time) -> Duration {
        Duration(self.0.saturating_sub(earlier.0).max(0) as u64)
    }
}

impl Add<Duration> for Time {
    type Output = Time;
    fn add(self, d: Duration) -> Time {
        Time(self.0.saturating_add(d.0.min(i64::MAX as u64) as i64))
    }
}

impl AddAssign<Duration> for Time {
    fn add_assign(&mut self, d: Duration) {
        *self = *self + d;
    }
}

impl Sub<Time> for Time {
    type Output = Duration;
    fn sub(self, rhs: Time) -> Duration {
        self.since(rhs)
    }
}

impl Add for Duration {
    type Output = Duration;
    fn add(self, d: Duration) -> Duration {
        Duration(self.0.saturating_add(d.0))
    }
}
