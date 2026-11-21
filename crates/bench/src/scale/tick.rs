//! `tick`: what a replication turn costs the host when `n` rows change, counted at
//! `n` and `10n` over the encoded `tick` effect the core hands its host: its bytes and the
//! allocations of building and encoding it. The turn names its changed tables and counts; a row
//! is the core's own business, so the cost is the tables touched, whatever the rows are.

use std::process::ExitCode;

use binding::{CoreEffect, Tick, Writer};
use remote::{ChangedRow, RemoteTick, TickEvent};

use crate::HEAP;

const TABLES: usize = 4;

fn turn(n: usize) -> RemoteTick {
    let mut tick = RemoteTick::default();
    for row in 0..n {
        tick.events.push(TickEvent::Row(ChangedRow {
            table: format!("table{}", row % TABLES),
            id: format!("{row:032x}"),
            fields: Vec::new(),
            paged: false,
            deleted: false,
        }));
    }
    tick.rows_applied = n;
    tick
}

fn cost(n: usize) -> (i64, i64) {
    let tick = turn(n);
    let mut out = Writer::new();
    let (usage, ()) = HEAP.measure(|| {
        CoreEffect::Tick {
            tick: Tick::from(tick),
        }
        .encode(&mut out);
    });
    let blocks = i64::try_from(usage.blocks).unwrap_or(i64::MAX);
    let bytes = i64::try_from(out.finish().len()).unwrap_or(i64::MAX);
    (bytes, blocks)
}

pub(crate) fn run() -> ExitCode {
    let n = 1_000;
    let ((bytes, blocks), (bytes_m, blocks_m)) = (cost(n), cost(10 * n));
    let sizes = (n as u64, 10 * n as u64);
    let bytes_held = bytes == bytes_m;
    let blocks_held = blocks == blocks_m;
    println!(
        "{}",
        super::gate(
            "L2",
            "tick: bytes",
            "encoded bytes",
            sizes,
            (bytes, bytes_m),
            "equal",
            bytes_held
        )
    );
    println!(
        "{}",
        super::gate(
            "L2",
            "tick: allocations",
            "blocks",
            sizes,
            (blocks, blocks_m),
            "equal",
            blocks_held
        )
    );
    if bytes_held && blocks_held {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
