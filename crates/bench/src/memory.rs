//! `memory`: what a device holds resident for a followed field and what reopening it costs, on
//! the counting allocator (`scale/fold.rs`).

use std::path::Path;
use std::process::ExitCode;

pub(crate) fn run(dir: &Path) -> ExitCode {
    match crate::scale::fold::memory(dir) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
