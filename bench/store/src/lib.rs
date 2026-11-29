//! The store domain's gates (`scale.rs`), and the device store's harness the driver's and the
//! core's gates stand on (`scale::store`). Its binary is `bench-store scale <measure>`.
#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a harness: its output is its report"
)]
#![expect(
    clippy::must_use_candidate,
    clippy::return_self_not_must_use,
    reason = "a harness's library: its callers are the bench binaries"
)]
#![expect(
    clippy::unused_result_ok,
    reason = "a harness: its scratch directories and report writes are best effort"
)]

pub mod scale;
#[cfg(not(target_arch = "wasm32"))]
pub mod trace;
#[cfg(not(target_arch = "wasm32"))]
pub mod twin;

use bench_trace::{HEAP, KEY, fixture};
