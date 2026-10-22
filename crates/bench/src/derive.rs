//! What `node tools/generate.ts` derives its contract fixtures from, one measure each:
//!
//! - `frames`: the sequenced protocol's wire fixtures, `name hex` a line (`derive/frames.rs`);
//! - `records`: the bytes every record codec writes for the store's samples
//!   (`storage::Samples`), which the layout identity digests;
//! - `digests`: every registered domain's digest over fixed parts, `name hex` a line
//!   (`tools/contract/digests.ts`);
//! - `bytecode`: the bytecode the vendored QuickJS-ng writes for a fixed program, and a fixed
//!   signed manifest's bytes (`derive/bytecode.rs`, the `runtime` feature).

#[cfg(all(feature = "runtime", not(target_arch = "wasm32")))]
mod bytecode;
mod frames;

#[cfg(not(target_arch = "wasm32"))]
use std::io::Write as _;
use std::process::ExitCode;

use value::{Domain, Hasher, Hex, Keyed};

const TEXT: &[u8] = b"convex-embedded";

fn digests() {
    let fixed: Vec<u8> = (0..32).collect();
    let secret: Vec<u8> = (32..64).collect();
    for (name, domain) in Domain::ALL {
        let mut hasher = Hasher::new(*domain);
        hasher.bytes(&[]).bytes(TEXT).fixed(&fixed);
        println!("{name} {}", Hex::encode(&hasher.finish()));
    }
    for (name, domain) in Keyed::ALL {
        let mut hasher = Hasher::keyed(*domain, &secret);
        hasher.bytes(&[]).bytes(TEXT).fixed(&fixed);
        println!("{name} {}", Hex::encode(&hasher.finish()));
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn records() -> ExitCode {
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

pub(crate) fn run(args: &[String]) -> ExitCode {
    match args.first().map(String::as_str) {
        Some("frames") => {
            frames::run();
            ExitCode::SUCCESS
        }
        #[cfg(not(target_arch = "wasm32"))]
        Some("records") => records(),
        Some("digests") => {
            digests();
            ExitCode::SUCCESS
        }
        #[cfg(all(feature = "runtime", not(target_arch = "wasm32")))]
        Some("bytecode") => bytecode::run(),
        _ => {
            eprintln!("usage: bench derive frames | records | digests | bytecode");
            ExitCode::FAILURE
        }
    }
}
