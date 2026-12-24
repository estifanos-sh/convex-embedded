//! `derive <measure>`: what `node tools/generate.ts` derives its contract fixtures from, one measure
//! each. Never shipped:
//!
//! - `frames`: the sequenced protocol's wire fixtures, `name hex` a line (`frames.rs`);
//! - `records`: the bytes every record codec writes for the store's samples
//!   (`storage::Samples`), which the layout identity digests;
//! - `digests`: every registered domain's digest over fixed parts, `name hex` a line
//!   (`tools/contract/digests.ts`);
//! - `rows`: a page change's plain hash and fingerprint as the device names them, over the
//!   fixture `tools/contract/row.json` (`tools/contract/fixtures.ts` names them as the deployment
//!   does);
//! - `answered`: each row's print as a pushing device names it from its image,
//!   over the fixture `tools/contract/answered.json` (`tools/contract/fixtures.ts` names it as
//!   the deployment does from the row its run left, `packages/embedded/src/server/digests.ts`);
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

fn rows(path: Option<&String>) -> ExitCode {
    let Some(text) = path.and_then(|path| std::fs::read_to_string(path).ok()) else {
        eprintln!("usage: derive rows <fixture.json>");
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
    let changes = value::Value::Array(vec![change.clone()]).encode();
    match remote::pull::hashed(&changes).as_deref() {
        Ok([(plain, print)]) => {
            println!("ROW {plain} {}", Hex::encode(&print.print));
            ExitCode::SUCCESS
        }
        Ok(_) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("the row fixture's hashes could not be named: {error}");
            ExitCode::FAILURE
        }
    }
}

/// docs/spec/sync/push.yaml, Answered: each fixture row's image as its device holds it, `null`
/// once deleted, named by its minted id where its record inserts it and by its hosted id else.
fn answered(path: Option<&String>) -> ExitCode {
    let Some(text) = path.and_then(|path| std::fs::read_to_string(path).ok()) else {
        eprintln!("usage: derive answered <fixture.json>");
        return ExitCode::FAILURE;
    };
    let Ok(value::Value::Object(fixture)) = storage::json::value(&text) else {
        eprintln!("the answered fixture is not an object");
        return ExitCode::FAILURE;
    };
    let (Some(value::Value::String(seed)), Some(value::Value::Array(rows))) =
        (fixture.get("seed"), fixture.get("rows"))
    else {
        eprintln!("the answered fixture names no seed and rows");
        return ExitCode::FAILURE;
    };
    let sip = value::Sip::new(value::Domain::PRINT_KEY, seed);
    if rows.is_empty() {
        eprintln!("the answered fixture names no rows");
        return ExitCode::FAILURE;
    }
    for (at, row) in rows.iter().enumerate() {
        let (Some(value::Value::String(table)), Some(value::Value::String(hosted))) =
            (row.get("table"), row.get("rowId"))
        else {
            eprintln!("answered row {at} names no table and row");
            return ExitCode::FAILURE;
        };
        let key = match row.get("minted") {
            Some(value::Value::String(minted)) => minted.clone(),
            _ => hosted.clone(),
        };
        let image = match row.get("image") {
            Some(image) => storage::push::Image::Value {
                table: table.clone(),
                row_id: key.clone(),
                value: image.clone(),
                collaborative: Vec::new(),
                creation_time: 0.0,
            },
            None => storage::push::Image::Deleted {
                table: table.clone(),
                row_id: key.clone(),
            },
        };
        let place = match row.get("place") {
            Some(value::Value::String(place)) => place.parse::<usize>().ok(),
            _ => None,
        };
        let mut wrote = remote::push::Wrote::new(image);
        wrote.print(key, place, &sip);
        println!("ANSWERED {at} {}", Hex::encode(&wrote.print));
    }
    ExitCode::SUCCESS
}

/// docs/spec/sync/contracts.yaml, Linked
fn groups() {
    for group in endpoint::GROUPS {
        println!("{:04x}", u16::from(group.name()));
    }
}

/// docs/spec/sync/contracts.yaml, Wire
fn called() {
    let endpoints = [storage::WIRE_ENDPOINT_PULL, storage::WIRE_ENDPOINT_PUSH];
    let writes: [KeyringWrite; std::mem::variant_count::<KeyringWrite>()] =
        [KeyringWrite::Append, KeyringWrite::Join];
    for path in endpoints
        .into_iter()
        .chain(writes.map(KeyringWrite::path))
        .chain([remote::KEYRING_READS])
    {
        println!("{path}");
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
        Some("rows") => rows(args.get(1)),
        Some("answered") => answered(args.get(1)),
        Some("bytecode") => bytecode::run(),
        _ => {
            eprintln!(
                "usage: derive frames | records | digests | rows | answered | groups | called | bytecode"
            );
            ExitCode::FAILURE
        }
    }
}
