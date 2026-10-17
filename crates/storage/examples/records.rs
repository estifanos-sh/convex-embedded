//! The bytes every record codec writes for the store's samples (`storage::Samples`), which
//! `node scripts/generate.ts` writes to `src/keyspace/records.txt` for the layout identity to
//! digest.
#![expect(clippy::print_stderr, reason = "a harness: its output is its report")]

use std::io::Write as _;
use std::process::ExitCode;

fn main() -> ExitCode {
    match storage::Samples::encode() {
        Ok(text) if std::io::stdout().lock().write_all(text.as_bytes()).is_ok() => {
            ExitCode::SUCCESS
        }
        Ok(_) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("the layout samples could not be written: {error}");
            ExitCode::FAILURE
        }
    }
}
