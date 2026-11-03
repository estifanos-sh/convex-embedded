//! Monotonic storage clock. `next()` never goes backward and is unique within a wall-clock
//! millisecond; `observe()` applies a remote floor and recovers the high-water mark on open.
use value::Time;

const EPSILON: f64 = 1.0 / 64.0;

/// A monotonic float-ms clock. Owned by the store.
pub(crate) struct Clock {
    pub(crate) reading: Time,
    last: f64,
    /// The reading the store's creation-time mark holds durably.
    marked: f64,
}

impl Clock {
    #[must_use]
    pub(crate) fn new(reading: Time) -> Self {
        Self {
            reading,
            last: 0.0,
            marked: 0.0,
        }
    }

    /// The next creation time is `max(wall, last + EPSILON)`, even if the host's clock regresses.
    pub(crate) fn next(&mut self) -> f64 {
        let wall = self.reading.wall_ms();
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

/// A deployment timestamp in nanoseconds as the milliseconds a creation time is counted in.
#[expect(
    clippy::cast_precision_loss,
    reason = "a creation time is Convex's f64 milliseconds; the clock only rises past it"
)]
#[must_use]
pub(crate) fn creation(ts: i64) -> f64 {
    ts as f64 / 1_000_000.0
}
