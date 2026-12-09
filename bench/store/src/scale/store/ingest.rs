//! `ingest` (P1): `n` and `10n` rows of a device table with one index written in one mutation,
//! and in `n` and `10n` mutations of one row each, the host paying each commit's maintenance as
//! it comes due and one fence closing the run (docs/spec/storage/durability.md, Commit and Fence).
//! Counted a row: the allocations and bytes allocated, the bytes and writes the outbox's file (the
//! log, docs/spec/storage/outbox.md, Batch) and the segments and manifests took, the syncs, and
//! the frames of fold and merge work the commits owed, which one commit's pacing share keeps at
//! none below the backlog (docs/spec/storage/maintenance.md, Debt).

use std::path::Path;

use lsm::counted::{Class, Tally};
use storage::{RunEffects, RunFinish, StorageError};

use super::{insert, items, start};
use crate::HEAP;
use crate::fixture::fresh;

#[derive(Clone, Copy)]
enum Shape {
    One,
    Many,
}

/// What an ingest cost, summed over its rows.
#[derive(Clone, Copy, Default)]
struct Ingest {
    blocks: u64,
    allocated: u64,
    outbox: Tally,
    segment: Tally,
    manifest: Tally,
    syncs: u64,
    frames: u64,
    commits: u64,
}

fn finish(store: &storage::EmbeddedStore) -> Result<(), StorageError> {
    store.run().finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects::default(),
        changes: false,
    })?;
    Ok(())
}

fn paid(store: &storage::EmbeddedStore) -> Result<u64, StorageError> {
    let due = store.maintenance().due();
    if due == 0 {
        return Ok(0);
    }
    Ok(store.maintenance().step(due)?.frames)
}

fn ingest(dir: &Path, shape: Shape, n: usize) -> Result<Ingest, StorageError> {
    let label = match shape {
        Shape::One => "one",
        Shape::Many => "many",
    };
    let path = fresh(dir, &format!("scale-ingest-{label}-{n}"));
    let inputs = crate::fixture::inputs::Inputs::open(&path)?;
    let store = storage::EmbeddedStore::open(
        &path,
        "selector",
        "identity",
        inputs.entropy,
        crate::KEY,
        inputs.now,
    )?;
    store.migration().prepare(&items())?;
    while store.maintenance().idle()? {}
    store.replica().fence()?;
    let before = storage::FILES.read();
    let mut frames = 0;
    let (usage, ran) = HEAP.measure(|| -> Result<(), StorageError> {
        match shape {
            Shape::One => {
                start(&store)?;
                for at in 0..n {
                    insert(&store, at)?;
                }
                finish(&store)?;
                frames += paid(&store)?;
            }
            Shape::Many => {
                for at in 0..n {
                    start(&store)?;
                    insert(&store, at)?;
                    finish(&store)?;
                    frames += paid(&store)?;
                }
            }
        }
        store.replica().fence()
    });
    ran?;
    let after = storage::FILES.read();
    let tally = |class: Class| {
        let at = Class::ALL
            .iter()
            .position(|each| *each == class)
            .unwrap_or(0);
        after[at].since(before[at])
    };
    let syncs = (0..before.len())
        .map(|class| after[class].since(before[class]).syncs)
        .sum();
    Ok(Ingest {
        blocks: usage.blocks,
        allocated: usage.allocated,
        outbox: tally(Class::Outbox),
        segment: tally(Class::Segment),
        manifest: tally(Class::Manifest),
        syncs,
        frames,
        commits: n as u64,
    })
}

const N: usize = 1_000;

pub fn run(dir: &Path) -> Result<(), StorageError> {
    let mut pass = true;
    for (shape, label, gate, floor) in [
        (
            Shape::One,
            "one mutation",
            "ingest one mutation, allocations a row (1.6x its floor)",
            7,
        ),
        (
            Shape::Many,
            "a mutation a row",
            "ingest one mutation a row, allocations a row (1.6x its floor)",
            9,
        ),
    ] {
        let (small, large) = (ingest(dir, shape, N)?, ingest(dir, shape, 10 * N)?);
        let per = |count: u64, cost: &Ingest| count / cost.commits.max(1);
        for (unit, at, at_m) in [
            ("allocations", small.blocks, large.blocks),
            ("bytes allocated", small.allocated, large.allocated),
            ("outbox bytes", small.outbox.bytes, large.outbox.bytes),
            ("segment bytes", small.segment.bytes, large.segment.bytes),
            ("manifest bytes", small.manifest.bytes, large.manifest.bytes),
            (
                "outbox writes x1000",
                1000 * small.outbox.writes,
                1000 * large.outbox.writes,
            ),
        ]
        .into_iter()
        .chain(matches!(shape, Shape::Many).then_some((
            "maintenance frames x1000",
            1000 * small.frames,
            1000 * large.frames,
        ))) {
            pass &= bench_trace::flat(
                "P1",
                &format!("ingest {label}, {unit} a row"),
                unit,
                N as u64,
                per(at, &small),
                per(at_m, &large),
            );
        }
        pass &= bench_trace::within(
            "P1",
            gate,
            "allocations",
            N as u64,
            floor * 8 / 5,
            per(small.blocks, &small),
            per(large.blocks, &large),
        );
        pass &= bench_trace::within(
            "P1",
            &format!("ingest {label}, syncs a run (one fence)"),
            "syncs",
            N as u64,
            1,
            small.syncs,
            large.syncs,
        );
    }
    if pass {
        Ok(())
    } else {
        Err(StorageError::Invariant("an ingest row is red".to_owned()))
    }
}
