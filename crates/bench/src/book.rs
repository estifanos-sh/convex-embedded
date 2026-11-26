//! `book`: the address book the `nearby` check's devices open.
//!
//! - `lay <path>`: a store laid out with no tables, which the `nearby` check's devices open, since
//!   a store nothing laid out writes nothing.
//! - `members <path> <principal> <key>...`: the keys, in hex, as the directory of the partition
//!   `principal`, as its answer leaves the book (docs/spec/sync/peers.yaml, Members): the
//!   `nearby` check's devices then want each other once their endpoints open.

use std::process::ExitCode;

use kernel::Time;
use storage::{EmbeddedStore, Member, StoreSchema};

const SIGNED_OUT: &str = "unauthenticated";

pub(crate) fn run(args: &[String]) -> ExitCode {
    match args {
        [what, path] if what == "lay" => match lay(path) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("book lay: {error}");
                ExitCode::FAILURE
            }
        },
        [what, path, principal, keys @ ..] if what == "members" => {
            match listed(path, principal, keys) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("book members: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        _ => {
            eprintln!("usage: bench book lay <path> | members <path> <principal> <key>...");
            ExitCode::FAILURE
        }
    }
}

fn now(step: u32) -> Time {
    Time::decode(f64::from(step), 1_800_000_000_000.0 + f64::from(step)).unwrap_or(Time::ZERO)
}

fn lay(path: &str) -> Result<(), String> {
    let store = EmbeddedStore::open(path, "", SIGNED_OUT, [9; 32], crate::KEY, now(1))
        .map_err(|error| error.to_string())?;
    store
        .migration()
        .prepare(&StoreSchema {
            hash: "0".repeat(64),
            tables: Vec::new(),
        })
        .map_err(|error| error.to_string())?;
    store.close().map_err(|error| error.to_string())
}

fn listed(path: &str, principal: &str, keys: &[String]) -> Result<(), String> {
    let members = keys
        .iter()
        .zip(1..)
        .map(|(key, index)| {
            value::Hex::array::<32>(key).map(|key| (key, Member { relay: None, index }))
        })
        .collect::<Option<Vec<_>>>()
        .ok_or("a key is not 32 bytes of hex")?;
    let store = EmbeddedStore::open(path, "", SIGNED_OUT, [9; 32], crate::KEY, now(1))
        .map_err(|error| error.to_string())?;
    store
        .book()
        .members(principal, &members)
        .map_err(|error| error.to_string())?;
    store.close().map_err(|error| error.to_string())
}
