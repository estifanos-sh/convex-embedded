//! The replication driver's gates (`scale.rs`), and the deployment stand-in the core's gates stand
//! on (`scale::driver`), and the outcome and pages domains' ports of the Lean oracle (`trace.rs`,
//! `pages.rs`). Its binary is `bench-driver scale <measure>`, `bench-driver trace <trace.json>
//! [plain]` or `bench-driver pages <trace.json> [plain]`.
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

pub mod pages;
pub mod scale;
pub mod trace;

use bench_trace::{HEAP, KEY, fixture, nested};
