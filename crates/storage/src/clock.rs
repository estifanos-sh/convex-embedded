//! Monotonic storage clock. `next()` never goes backward and is unique within a wall-clock
//! millisecond; `observe()` applies a remote floor and recovers the high-water mark on open.
#![expect(
    clippy::disallowed_methods,
    reason = "the storage clock is the one reader of absolute wall time"
)]

use std::time::{SystemTime, UNIX_EPOCH};

use crate::error::StorageError;

const EPSILON: f64 = 1.0 / 64.0;

/// A monotonic float-ms clock. Owned by the store.
pub(crate) struct Clock {
    last: f64,
    /// The reading the store's creation-time mark holds durably.
    marked: f64,
}

impl Clock {
    /// Create a clock seeded at `0`.
    #[must_use]
    pub(crate) fn new() -> Self {
        Self {
            last: 0.0,
            marked: 0.0,
        }
    }

    /// Return the next creation time: `max(wall, last + EPSILON)`. Never goes backward. The wall is
    /// passed in (the store reads [`wall_ms`]; tests and conformance feed a controlled value).
    pub(crate) fn now(&mut self, wall: f64) -> f64 {
        let next = if wall > self.last {
            wall
        } else {
            let candidate = self.last + EPSILON;
            if candidate > self.last {
                candidate
            } else {
                next_f64(self.last)
            }
        };
        self.last = next;
        next
    }

    /// Raise the high-water mark to `t` if it is ahead of the current floor.
    pub(crate) fn observe(&mut self, t: f64) {
        if t > self.last {
            self.last = t;
        }
    }

    /// The reading the store's mark must take to cover every time the clock has given, or `None`
    /// while it does.
    pub(crate) fn unmarked(&self) -> Option<f64> {
        (self.last > self.marked).then_some(self.last)
    }

    /// Notes that the store's mark durably holds `reading`.
    pub(crate) fn mark(&mut self, reading: f64) {
        self.marked = self.marked.max(reading);
    }
}

fn next_f64(value: f64) -> f64 {
    if !value.is_finite() {
        return value;
    }
    if value < 0.0 {
        return 0.0;
    }
    f64::from_bits(value.to_bits() + 1)
}

impl Default for Clock {
    fn default() -> Self {
        Self::new()
    }
}

/// Wall clock in integer milliseconds since the Unix epoch.
#[expect(
    clippy::cast_precision_loss,
    reason = "milliseconds since 1970 stay under f64's 53-bit mantissa for another 280,000 years"
)]
pub fn wall_ms() -> Result<f64, StorageError> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| StorageError::Clock)?
        .as_millis() as f64)
}

/// The whole milliseconds of a clock reading; the sub-millisecond ordering epsilon is dropped.
#[expect(
    clippy::cast_possible_truncation,
    reason = "a clock reading is whole milliseconds plus an epsilon below one; the epsilon is meant to go"
)]
#[must_use]
pub(crate) fn millis(clock: f64) -> i64 {
    clock as i64
}

/// A millisecond count as the float the clock and Convex creation times use.
#[expect(
    clippy::cast_precision_loss,
    reason = "millisecond counts stay under f64's 53-bit mantissa"
)]
#[must_use]
pub(crate) fn float(ms: i64) -> f64 {
    ms as f64
}

/// Wall clock in signed nanoseconds since the Unix epoch. Commit timestamps use this only as a
/// lower bound; the durable floor supplies monotonicity across processes and clock regressions.
pub fn wall_ns() -> Result<i64, StorageError> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| StorageError::Clock)?
        .as_nanos();
    i64::try_from(nanos).map_err(|_| StorageError::Clock)
}
