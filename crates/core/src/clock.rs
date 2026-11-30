//! A clock that distinguishes time in use from time away.
//!
//! A wall-clock timer unloads a whole working set over lunch, or the moment a
//! laptop wakes. Away time still counts, at a configurable weight.

use crate::MINUTE;
use serde::{Deserialize, Serialize};

/// The host ticks every minute. A longer silence means the machine slept.
const SLEEP_GAP: i64 = 5 * MINUTE;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Clock {
    pub used: i64,
    pub away: i64,
    pub last: i64,
    pub present: bool,
}

/// A moment on both dials. May be negative for tabs older than the clock.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mark {
    pub used: i64,
    pub away: i64,
}

impl Clock {
    pub fn new(now: i64) -> Self {
        Clock {
            used: 0,
            away: 0,
            last: now,
            present: true,
        }
    }

    /// Advances to `now` and returns the milliseconds of use that elapsed.
    pub fn advance(&mut self, now: i64) -> i64 {
        let delta = now - self.last;
        self.last = now;
        if delta <= 0 {
            return 0; // The system clock was set back.
        }
        if self.present && delta <= SLEEP_GAP {
            self.used += delta;
            delta
        } else {
            self.away += delta;
            0
        }
    }

    pub fn mark(&self) -> Mark {
        Mark {
            used: self.used,
            away: self.away,
        }
    }

    /// A mark for something last touched `age` ms ago, before we were watching.
    pub fn mark_before(&self, age: i64) -> Mark {
        Mark {
            used: self.used,
            away: self.away - age.max(0),
        }
    }

    /// Weighted milliseconds since `mark`.
    pub fn since(&self, mark: Mark, away_weight: f64) -> f64 {
        (self.used - mark.used) as f64 + (self.away - mark.away) as f64 * away_weight
    }
}
