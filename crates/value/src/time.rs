/// docs/engineering/shape.yaml, Time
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

    /// docs/engineering/shape.yaml, Time
    #[must_use]
    pub fn decode(mono_ms: f64, wall_ms: f64) -> Option<Self> {
        ((0.0..18_446_744_073_709_551_616.0).contains(&mono_ms)
            && (0.0..9_223_372_036_854_775_808.0).contains(&(wall_ms * 1_000_000.0)))
        .then_some(Self { mono_ms, wall_ms })
    }

    /// docs/engineering/shape.yaml, Time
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

/// docs/spec/runtime/kernel.yaml, Woken
#[derive(Clone, Copy, Debug)]
pub struct Mono(f64);

impl Mono {
    /// docs/spec/runtime/kernel.yaml, Woken
    #[must_use]
    pub const fn new(ms: f64) -> Self {
        Self(ms)
    }

    /// docs/spec/runtime/kernel.yaml, Woken
    #[must_use]
    pub const fn ms(self) -> f64 {
        self.0
    }

    /// docs/spec/runtime/kernel.yaml, Woken
    #[must_use]
    pub fn min(self, other: Self) -> Self {
        if other.0 < self.0 { other } else { self }
    }
}

/// docs/spec/runtime/kernel.yaml, Woken
#[derive(Clone, Copy, Debug)]
pub struct Wall(f64);

impl Wall {
    /// docs/spec/runtime/kernel.yaml, Woken
    #[must_use]
    pub const fn new(ms: f64) -> Self {
        Self(ms)
    }

    /// docs/spec/runtime/kernel.yaml, Woken
    #[must_use]
    pub fn on(self, now: Time) -> Mono {
        Mono(now.mono_ms + (self.0 - now.wall_ms).max(0.0))
    }

    /// docs/spec/runtime/kernel.yaml, Woken
    #[must_use]
    pub fn min(self, other: Self) -> Self {
        if other.0 < self.0 { other } else { self }
    }
}
