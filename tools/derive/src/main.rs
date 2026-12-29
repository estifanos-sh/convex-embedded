//! `derive <measure>`: what `node tools/generate.ts` derives its contract fixtures from, one measure
//! each. Never shipped:
//!
//! - `frames`: the sequenced protocol's wire fixtures, `name hex` a line (`frames.rs`);
//! - `records`: the bytes every record codec writes for the store's samples
//!   (`storage::Samples`), which the layout identity digests;
//! - `rows`: the bytes the audience fold's module writes into each column of the component's rows,
//!   for fixed values, `column hex` a line, which the wire identity digests;
//! - `digests`: every registered domain's digest over fixed parts, `name hex` a line
//!   (`tools/contract/digests.ts`);
//! - `groups`: the TLS code point of each key exchange group a peer link offers
//!   (`endpoint::GROUPS`), one a line, which the wire identity digests;
//! - `called`: each function of the deployment the device calls by a name of its own, one a line,
//!   which generation fails on where the wire identity digests no validator of it
//!   (`tools/contract/contract.ts`);
//! - `bytecode`: the bytecode the vendored QuickJS-ng writes for a fixed program, and a fixed
//!   signed manifest's bytes (`bytecode.rs`).

#![feature(variant_count)]
#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a derivation: its output is its report"
)]

mod bytecode;
mod frames;

use std::io::Write as _;
use std::process::ExitCode;

use remote::KeyringWrite;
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

/// docs/spec/sync/contracts.yaml, Linked
fn groups() {
    for group in endpoint::GROUPS {
        println!("{:04x}", u16::from(group.name()));
    }
}

/// docs/spec/sync/contracts.yaml, Wire
fn called() {
    let endpoints = remote::PULLS
        .into_iter()
        .chain([storage::WIRE_ENDPOINT_PUSH, remote::ASK]);
    let writes: [KeyringWrite; std::mem::variant_count::<KeyringWrite>()] =
        [KeyringWrite::Append, KeyringWrite::Join];
    for path in endpoints
        .chain(writes.map(KeyringWrite::path))
        .chain([remote::KEYRING_READS])
    {
        println!("{path}");
    }
}

/// docs/spec/sync/contracts.yaml, Stored
fn rows() {
    for (column, row) in seal::component::samples() {
        println!("{column} {}", Hex::encode(&row));
    }
}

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

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("frames") => {
            frames::run();
            ExitCode::SUCCESS
        }
        Some("records") => records(),
        Some("rows") => {
            rows();
            ExitCode::SUCCESS
        }
        Some("groups") => {
            groups();
            ExitCode::SUCCESS
        }
        Some("called") => {
            called();
            ExitCode::SUCCESS
        }
        Some("digests") => {
            digests();
            ExitCode::SUCCESS
        }
        Some("bytecode") => bytecode::run(),
        _ => {
            eprintln!(
                "usage: derive frames | records | rows | digests | groups | called | bytecode"
            );
            ExitCode::FAILURE
        }
    }
}
