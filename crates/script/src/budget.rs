//! A run's execution budget. Convex ends a query or a mutation whose JavaScript has run for one
//! second (`DATABASE_UDF_USER_TIMEOUT`, `crates/common/src/knobs.rs` in convex-backend), with
//! "Function execution timed out (maximum duration: 1s)" (`crates/isolate/src/termination.rs`).
//! Only a run Convex also runs is held to it, a replicated query's or mutation's: a local
//! function's, an action's among them, never reaches Convex and has no budget
//! (`docs/laws/identity.md`, Bounds). The engine reads no clock: it counts the work QuickJS does
//! instead, in QuickJS's interrupt polls (one each function call, backward jump, iteration of a
//! builtin's loop, and block of regular-expression steps), and ends a bounded run past the polls
//! that match V8's work in that time on typical hardware.
//!
//! The same count is the clock a mutation's and an action's `performance.now()` advances by,
//! which Convex advances with the time its JavaScript runs.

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

/// Convex's text for a bounded run past its limit.
pub(crate) const MESSAGE: &str = "Function execution timed out (maximum duration: 1s)";

/// The interrupt handler calls a bounded run may spend: one second's.
pub(crate) const CALLS: u64 = POLLS_PER_SECOND / POLLS_PER_CALL;

/// Milliseconds of V8's time one poll stands for.
#[expect(
    clippy::cast_precision_loss,
    reason = "POLLS_PER_SECOND is far below 2^53 and converts to f64 exactly"
)]
pub(crate) const MS_PER_POLL: f64 = 1000.0 / POLLS_PER_SECOND as f64;
