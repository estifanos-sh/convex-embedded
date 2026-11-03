//! What `node tools/generate.ts` derives its contract fixtures from, one measure each:
//!
//! - `frames`: the sequenced protocol's wire fixtures, `name hex` a line (`derive/frames.rs`);
//! - `records`: the bytes every record codec writes for the store's samples
//!   (`storage::Samples`), which the layout identity digests;
//! - `digests`: every registered domain's digest over fixed parts, `name hex` a line
//!   (`tools/contract/digests.ts`);
//! - `rows`: a page change's plain hash and fingerprint as the device names them, over the
//!   fixture `tools/contract/row.json` (`tools/contract/fixtures.ts` names them as the deployment
//!   does);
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
fn rows(path: Option<&String>) -> ExitCode {
    let Some(text) = path.and_then(|path| std::fs::read_to_string(path).ok()) else {
        eprintln!("usage: bench derive rows <fixture.json>");
        return ExitCode::FAILURE;
    };
    let fixture = match storage::json::value(&text) {
        Ok(fixture) => fixture,
        Err(error) => {
            eprintln!("the row fixture is no Convex JSON: {error}");
            return ExitCode::FAILURE;
        }
    };
    let Some(change) = fixture.get("change") else {
        eprintln!("the row fixture names no change");
        return ExitCode::FAILURE;
    };
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the fixture's seqs are small whole numbers"
    )]
    let seq = |name: &str| match fixture.get("moved")?.get(name)? {
        storage::Value::Float64(seq) => Some(*seq as u64),
        _ => None,
    };
    let row = |name| change.get(name).and_then(storage::Value::as_str);
    let (Some(table), Some(id), Some(field), Some(from), Some(to)) = (
        row("table"),
        row("rowId"),
        fixture
            .get("moved")
            .and_then(|moved| moved.get("field"))
            .and_then(storage::Value::as_str),
        seq("from"),
        seq("to"),
    ) else {
        eprintln!("the row fixture names no row or no move");
        return ExitCode::FAILURE;
    };
    match remote::pull::hashes(std::slice::from_ref(change), fixture.get("files")).as_deref() {
        Ok([(plain, print)]) => {
            let Some(moved) = print.moved(table, id, field, (from, to)) else {
                eprintln!("the row fixture's {field} is not at seq {from}");
                return ExitCode::FAILURE;
            };
            println!("ROW {plain} {}", Hex::encode(&print.print));
            println!("MOVED {}", Hex::encode(&moved.print));
            ExitCode::SUCCESS
        }
        Ok(_) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("the row fixture's hashes could not be named: {error}");
            ExitCode::FAILURE
        }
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
        #[cfg(not(target_arch = "wasm32"))]
        Some("rows") => rows(args.get(1)),
        #[cfg(all(feature = "runtime", not(target_arch = "wasm32")))]
        Some("bytecode") => bytecode::run(),
        _ => {
            eprintln!("usage: bench derive frames | records | digests | rows | bytecode");
            ExitCode::FAILURE
        }
    }
}
