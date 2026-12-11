//! docs/spec/runtime/limits/transactions.yaml, Execution; docs/spec/runtime/limits/local.yaml, Unbound; docs/spec/runtime/engine.yaml, Polled, Clock

/// docs/spec/runtime/engine.yaml, Polled
pub(crate) const POLLS_PER_SECOND: u64 = 1_000_000_000;

/// docs/spec/runtime/engine.yaml, Polled
pub(crate) const POLLS_PER_CALL: u64 = 10_000;

/// docs/spec/runtime/engine.yaml, Ended
pub(crate) const MESSAGE: &str = "Function execution timed out (maximum duration: 1s)";

/// docs/spec/runtime/engine.yaml, Polled
pub(crate) const CALLS: u64 = POLLS_PER_SECOND / POLLS_PER_CALL;

/// docs/spec/runtime/engine.yaml, Polled, Clock
#[expect(
    clippy::cast_precision_loss,
    reason = "POLLS_PER_SECOND is far below 2^53 and converts to f64 exactly"
)]
pub(crate) const MS_PER_POLL: f64 = 1000.0 / POLLS_PER_SECOND as f64;
