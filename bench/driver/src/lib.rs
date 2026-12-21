//! The replication driver's gates (`scale.rs`), the deployment stand-in the core's gates stand on
//! (`scale::driver`) and the outcome domain's port of the Lean oracle (`outcome.rs`). Its binary is
//! `bench-driver scale <measure>` and `bench-driver outcome <oracle> <trace.json> [plain]`.
#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a harness: its output is its report"
)]
#![expect(
    clippy::must_use_candidate,
    reason = "a harness's library: its callers are the bench binaries"
)]
#![expect(
    clippy::unused_result_ok,
    reason = "a harness: its scratch directories and report writes are best effort"
)]

pub mod outcome;
pub mod scale;

use bench_trace::{HEAP, KEY, fixture};
