//! `memory`: what a device holds resident for its followed fields and what opening one costs it, on
//! the counting allocator (`fixture/field.rs`).

use std::path::Path;
use std::process::ExitCode;

use storage::StorageError;

fn rows(_dir: &Path) -> Result<(), StorageError> {
    Ok(())
}

pub(crate) fn run(dir: &Path) -> ExitCode {
    match rows(dir) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
