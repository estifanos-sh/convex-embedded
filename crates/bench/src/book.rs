//! `book`: what one DNS-SD report costs the device (docs/spec/sync/peers.yaml, Book), with 8 and
//! 80 peers in its address book.
//!
//! - `gate`: allocations and bytes allocated a report, on the loop thread, two ways: the core's
//!   turn as a host's `CoreInput::Found` or `Browsed` reaches it (`Core::run`), every peer
//!   wanted, and the store's write alone (`store.book()`). Each report kind is averaged over every peer of the book, so
//!   no number is one key's.
//! - `lay <path>`: a store laid out with no tables, which the `nearby` check's devices open, since
//!   a store nothing laid out writes nothing.
#![expect(
    clippy::cast_precision_loss,
    reason = "counts printed as ratios a report"
)]

use std::net::SocketAddr;
use std::process::ExitCode;

use binding::CoreInput;
use kernel::{Core, Time};
use storage::{Addresses, EmbeddedStore, StoreSchema};

use crate::HEAP;

const SIGNED_OUT: &str = "unauthenticated";
const PEERS: [u32; 2] = [8, 80];

pub(crate) fn run(args: &[String]) -> ExitCode {
    match args {
        [what] if what == "gate" => match gate() {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("book gate: {error}");
                ExitCode::FAILURE
            }
        },
        [what, path] if what == "lay" => match lay(path) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("book lay: {error}");
                ExitCode::FAILURE
            }
        },
        _ => {
            eprintln!("usage: bench book gate | lay <path>");
            ExitCode::FAILURE
        }
    }
}

fn now(step: u32) -> Time {
    Time::decode(f64::from(step), 1_800_000_000_000.0 + f64::from(step)).unwrap_or(Time::ZERO)
}

fn lay(path: &str) -> Result<(), String> {
    let store = EmbeddedStore::open(path, "", SIGNED_OUT, [9; 32], now(1))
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

fn key(peer: u32) -> [u8; 32] {
    let mut key = [0; 32];
    key[..4].copy_from_slice(&peer.to_be_bytes());
    key[31] = 1;
    key
}

/// A peer's addresses as a resolve reports them: one IPv4 and one IPv6, sorted, at a port of its
/// own, and `moved` past the first when its address changed.
fn addresses(peer: u32, moved: u8) -> Vec<SocketAddr> {
    let [_, _, high, low] = peer.to_be_bytes();
    let port = 40_000 + u16::from_be_bytes([high, low]);
    let mut addresses = vec![
        SocketAddr::from(([10, moved, high, low], port)),
        SocketAddr::from((
            [
                0xfd00,
                0,
                0,
                0,
                0,
                0,
                u16::from(moved),
                u16::from_be_bytes([high, low]),
            ],
            port,
        )),
    ];
    addresses.sort_unstable();
    addresses
}

/// Allocations and bytes, each a report.
#[derive(Clone, Copy)]
struct Cost {
    blocks: f64,
    bytes: f64,
}

/// One report kind's cost on both paths, the book holding `peers`.
struct Row {
    kind: &'static str,
    peers: u32,
    core: Cost,
    store: Cost,
}

/// The reports `peers` peers make, of each kind, in a book that holds them all.
fn reports(peers: u32, kind: &str) -> Vec<(u32, Vec<SocketAddr>)> {
    (0..peers)
        .map(|peer| match kind {
            "moved" => (peer, addresses(peer, 1)),
            "same" => (peer, addresses(peer, 0)),
            _ => (peer, Vec::new()),
        })
        .collect()
}

fn laid(name: &str) -> Result<String, String> {
    let dir = std::env::temp_dir().join(format!("book-gate-{}-{name}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let path = dir.join("store.db").to_string_lossy().into_owned();
    lay(&path)?;
    Ok(path)
}

fn measure(peers: u32, kind: &'static str) -> Result<Row, String> {
    let path = laid(&format!("core-{peers}-{kind}"))?;
    let mut core =
        Core::open(&path, "", SIGNED_OUT, [7; 32], now(2)).map_err(|error| error.to_string())?;
    let mut step = 2;
    let mut give = |core: &mut Core, input: CoreInput<'static>| -> (u64, u64) {
        step += 1;
        let (usage, _) = HEAP.measure(|| core.run(now(step), vec![input]));
        (usage.blocks, usage.allocated)
    };
    give(
        &mut core,
        CoreInput::Wanted {
            keys: (0..peers).flat_map(key).collect(),
        },
    );
    for peer in 0..peers {
        give(
            &mut core,
            CoreInput::Found {
                key: key(peer).to_vec(),
                addresses: Addresses::encode(&addresses(peer, 0)),
            },
        );
    }
    let (mut blocks, mut bytes) = (0, 0);
    if kind == "browsed" {
        (blocks, bytes) = give(&mut core, CoreInput::Browsed);
    } else {
        for (peer, reported) in reports(peers, kind) {
            let input = CoreInput::Found {
                key: key(peer).to_vec(),
                addresses: Addresses::encode(&reported),
            };
            let (b, a) = give(&mut core, input);
            blocks += b;
            bytes += a;
        }
    }
    core.close(now(step + 1))
        .map_err(|error| error.to_string())?;
    let each = if kind == "browsed" {
        1.0
    } else {
        f64::from(peers)
    };
    let core = Cost {
        blocks: blocks as f64 / each,
        bytes: bytes as f64 / each,
    };

    let path = laid(&format!("store-{peers}-{kind}"))?;
    let store = EmbeddedStore::open(&path, "", SIGNED_OUT, [9; 32], now(2))
        .map_err(|error| error.to_string())?;
    for peer in 0..peers {
        store
            .book()
            .found(&key(peer), &addresses(peer, 0))
            .map_err(|error| error.to_string())?;
    }
    let (usage, written) = HEAP.measure(|| -> Result<(), storage::StorageError> {
        if kind == "browsed" {
            return store.book().browsed();
        }
        for (peer, reported) in reports(peers, kind) {
            store.book().found(&key(peer), &reported)?;
        }
        Ok(())
    });
    written.map_err(|error| error.to_string())?;
    if kind != "browsed" {
        let held = store
            .book()
            .read(&key(0))
            .map_err(|error| error.to_string())?;
        let want = reports(1, kind).pop().map(|(_, reported)| reported);
        if Some(held) != want {
            return Err(format!("{kind}: the book does not hold what was reported"));
        }
    }
    store.close().map_err(|error| error.to_string())?;
    Ok(Row {
        kind,
        peers,
        core,
        store: Cost {
            blocks: usage.blocks as f64 / each,
            bytes: usage.allocated as f64 / each,
        },
    })
}

fn gate() -> Result<(), String> {
    let mut rows = Vec::new();
    for kind in ["moved", "same", "lost", "browsed"] {
        for peers in PEERS {
            rows.push(measure(peers, kind)?);
        }
    }
    println!("report   peers  core allocs  core bytes  store allocs  store bytes");
    for row in &rows {
        println!(
            "{:<8} {:>5}  {:>11.1}  {:>10.1}  {:>12.1}  {:>11.1}",
            row.kind, row.peers, row.core.blocks, row.core.bytes, row.store.blocks, row.store.bytes
        );
    }
    for pair in rows.chunks(2) {
        if let [small, large] = pair {
            println!(
                "gate book {}: core allocs {:.1} -> {:.1} ({:.2}x), bytes {:.1} -> {:.1} ({:.2}x); store allocs {:.1} -> {:.1} ({:.2}x), bytes {:.1} -> {:.1} ({:.2}x), {} -> {} peers",
                small.kind,
                small.core.blocks,
                large.core.blocks,
                large.core.blocks / small.core.blocks,
                small.core.bytes,
                large.core.bytes,
                large.core.bytes / small.core.bytes,
                small.store.blocks,
                large.store.blocks,
                large.store.blocks / small.store.blocks,
                small.store.bytes,
                large.store.bytes,
                large.store.bytes / small.store.bytes,
                small.peers,
                large.peers,
            );
        }
    }
    Ok(())
}
