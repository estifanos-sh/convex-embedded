//! The device twin of the deployment's growth sweep and the gates beside it (`twin.rs`), run as
//! `bench-store twin`.
#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a harness: its output is its report"
)]
#![expect(
    clippy::unused_result_ok,
    reason = "a harness: its scratch directories and report writes are best effort"
)]

#[cfg(not(target_arch = "wasm32"))]
pub mod twin;

use bench_trace::{KEY, fixture};
