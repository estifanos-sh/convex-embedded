//! The replication driver's gates (`scale.rs`), and the deployment stand-in the core's gates stand
//! on (`scale::driver`). Its binary is `bench-driver scale <measure>`.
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

pub mod scale;

use bench_trace::{HEAP, KEY, fixture, nested};
