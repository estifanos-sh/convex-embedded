//! A run's execution budget. Convex ends a query or a mutation whose JavaScript has run for one
//! second (`DATABASE_UDF_USER_TIMEOUT`, `crates/common/src/knobs.rs` in convex-backend) and an
//! action past 1800 seconds (`V8_ACTION_USER_TIMEOUT`), with "Function execution timed out
//! (maximum duration: 1s)" (`crates/isolate/src/termination.rs`). The engine reads no clock: it
//! counts the work QuickJS does instead, in QuickJS's interrupt polls (one each function call,
//! backward jump, iteration of a builtin's loop, and block of regular-expression steps), and ends
//! a run past the polls that match V8's work in that time on typical hardware.
//!
//! The same count is the clock a mutation's and an action's `performance.now()` advances by,
//! which Convex advances with the time its JavaScript runs.

use crate::port::Kind;

/// The interrupt polls that match one second of V8's work.
///
/// Derived once (lane notes, `compat/notes.md`, "The budget"): six handler-shaped workloads
/// (records, JSON, strings, calls, regular expressions, arithmetic), each timed by its own
/// mutation's `performance.now()` inside Convex's runtime (a local backend, V8 with its JIT, on
/// an Apple M5) and its polls counted in QuickJS-ng over the same iterations. Their polls per
/// V8 second ranged from 15.6 million (JSON, whose work is inside builtins that never poll) to
/// 939 million (recursive calls, which V8's JIT runs fastest); the budget takes the highest,
/// rounded to 10^9, so no handler Convex finishes within its limit is refused on a device, and a
/// runaway ends after at most that much work.
pub(crate) const POLLS_PER_SECOND: u64 = 1_000_000_000;

/// QuickJS calls the interrupt handler once per this many polls (`JS_INTERRUPT_COUNTER_INIT`).
pub(crate) const POLLS_PER_CALL: u64 = 10_000;

const QUERY_SECONDS: u64 = 1;
const ACTION_SECONDS: u64 = 1800;

/// Convex's text for a run past its limit, by the kind's limit in seconds.
pub(crate) const fn message(kind: Kind) -> &'static str {
    match kind {
        Kind::Query | Kind::Mutation => "Function execution timed out (maximum duration: 1s)",
        Kind::Action => "Function execution timed out (maximum duration: 1800s)",
    }
}

/// The interrupt handler calls a run of `kind` may spend.
pub(crate) const fn calls(kind: Kind) -> u64 {
    let seconds = match kind {
        Kind::Query | Kind::Mutation => QUERY_SECONDS,
        Kind::Action => ACTION_SECONDS,
    };
    seconds * POLLS_PER_SECOND / POLLS_PER_CALL
}

/// Milliseconds of V8's time one poll stands for.
#[expect(
    clippy::cast_precision_loss,
    reason = "POLLS_PER_SECOND is far below 2^53 and converts to f64 exactly"
)]
pub(crate) const MS_PER_POLL: f64 = 1000.0 / POLLS_PER_SECOND as f64;
