/// The host's reading for one core call. It is never a reason to wake the core.
#[derive(Clone, Copy)]
pub struct Time {
    mono_ms: f64,
    wall_ms: f64,
}

impl Time {
    pub const ZERO: Self = Self {
        mono_ms: 0.0,
        wall_ms: 0.0,
    };

    /// Both readings must fit the counters and signed nanosecond timestamps the store uses.
    #[must_use]
    pub fn decode(mono_ms: f64, wall_ms: f64) -> Option<Self> {
        ((0.0..18_446_744_073_709_551_616.0).contains(&mono_ms)
            && (0.0..9_223_372_036_854_775_808.0).contains(&(wall_ms * 1_000_000.0)))
        .then_some(Self { mono_ms, wall_ms })
    }

    /// The monotonic reading as the clock gave it, milliseconds.
    #[must_use]
    pub const fn mono_ms(self) -> f64 {
        self.mono_ms
    }

    #[must_use]
    pub const fn wall_ms(self) -> f64 {
        self.wall_ms
    }

    #[expect(
        clippy::cast_possible_truncation,
        reason = "decode bounds the reading to signed nanoseconds, hence signed milliseconds"
    )]
    #[must_use]
    pub fn now_ms(self) -> i64 {
        self.wall_ms as i64
    }

    #[expect(
        clippy::cast_possible_truncation,
        reason = "decode bounds the reading to signed nanoseconds"
    )]
    #[must_use]
    pub fn wall_ns(self) -> i64 {
        (self.wall_ms * 1_000_000.0) as i64
    }

    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "decode bounds the reading to nonnegative u64 milliseconds"
    )]
    #[must_use]
    pub fn monotonic_ms(self) -> u64 {
        self.mono_ms as u64
    }
}
