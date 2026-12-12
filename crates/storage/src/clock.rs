//! docs/spec/storage/layout.md, Clock

use value::Time;

const EPSILON: f64 = 1.0 / 64.0;

pub(crate) struct Clock {
    pub(crate) reading: Time,
    last: f64,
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

    pub(crate) fn observe(&mut self, t: f64) {
        if t > self.last {
            self.last = t;
        }
    }

    pub(crate) fn unmarked(&self) -> Option<f64> {
        (self.last > self.marked).then_some(self.last)
    }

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

#[expect(
    clippy::cast_possible_truncation,
    reason = "a clock reading is whole milliseconds plus an epsilon below one; the epsilon is meant to go"
)]
#[must_use]
pub(crate) fn millis(clock: f64) -> i64 {
    clock as i64
}

#[expect(
    clippy::cast_precision_loss,
    reason = "millisecond counts stay under f64's 53-bit mantissa"
)]
#[must_use]
pub(crate) fn float(ms: i64) -> f64 {
    ms as f64
}

/// docs/spec/mutations/commit/timestamps.yaml, Creation
#[must_use]
pub(crate) fn creation(ts: i64) -> f64 {
    float(ts / 1_000_000 + i64::from(ts % 1_000_000 > 0))
}
