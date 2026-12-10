//! `ingest` (P1): `n` and `10n` rows of a device table with one index written in one mutation,
//! and in `n` and `10n` mutations of one row each, the host paying each commit's maintenance as
//! it comes due and one fence closing the run (docs/spec/storage/durability.md, Commit and Fence).
//! Counted a row: the allocations and bytes allocated, the bytes and writes the outbox's file (the
//! log, docs/spec/storage/outbox.md, Batch) and the segments and manifests took, the syncs, and
//! the frames of fold and merge work the commits owed, which one commit's pacing share keeps at
//! none below the backlog (docs/spec/storage/maintenance.md, Debt).
//!
//! Beside them, the bench's two write tiers (`packages/embedded/bench/SPEC.md`, "Transaction
//! boundaries" and "Durability"): the load, 500 rows a mutation at `10n` and `100n` rows, where
//! the log passes its backlog and folds, counted in the bytes every file took a row; and strict
//! writes, one row a mutation each fenced, counted in syncs a write.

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
    Load,
    Strict,
}

impl Shape {
    /// Rows a mutation of a run of `n`.
    const fn rows(self, n: usize) -> usize {
        match self {
            Self::One => n,
            Self::Many | Self::Strict => 1,
            Self::Load => 500,
        }
    }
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
        Shape::Load => "load",
        Shape::Strict => "strict",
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
        let rows = shape.rows(n);
        for first in (0..n).step_by(rows) {
            start(&store)?;
            for at in first..n.min(first + rows) {
                insert(&store, at)?;
            }
            finish(&store)?;
            frames += paid(&store)?;
            if matches!(shape, Shape::Strict) {
                store.replica().fence()?;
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
    for (shape, n, label, gate, floor) in [
        (
            Shape::One,
            N,
            "one mutation",
            "ingest one mutation, allocations a row (1.6x its floor)",
            7,
        ),
        (
            Shape::Many,
            N,
            "a mutation a row",
            "ingest one mutation a row, allocations a row (1.6x its floor)",
            9,
        ),
        (
            Shape::Load,
            10 * N,
            "a load",
            "ingest a load, allocations a row (1.6x its floor)",
            7,
        ),
        (
            Shape::Strict,
            N,
            "strict writes",
            "ingest strict writes, allocations a row (1.6x its floor)",
            9,
        ),
    ] {
        let (small, large) = (ingest(dir, shape, n)?, ingest(dir, shape, 10 * n)?);
        let per = |count: u64, cost: &Ingest| count / cost.commits.max(1);
        let written = |cost: &Ingest| cost.outbox.bytes + cost.segment.bytes + cost.manifest.bytes;
        let files = match shape {
            // The load's log passes its backlog between its two sizes and folds: what each row
            // costs the files is their bytes together, which a fold moves from one to another.
            Shape::Load => vec![("bytes written", written(&small), written(&large))],
            Shape::One | Shape::Many | Shape::Strict => vec![
                ("segment bytes", small.segment.bytes, large.segment.bytes),
                ("manifest bytes", small.manifest.bytes, large.manifest.bytes),
            ],
        };
        for (unit, at, at_m) in [
            ("allocations", small.blocks, large.blocks),
            ("bytes allocated", small.allocated, large.allocated),
            ("outbox bytes", small.outbox.bytes, large.outbox.bytes),
            (
                "outbox writes x1000",
                1000 * small.outbox.writes,
                1000 * large.outbox.writes,
            ),
        ]
        .into_iter()
        .chain(files)
        .chain(matches!(shape, Shape::Many | Shape::Strict).then_some((
            "maintenance frames x1000",
            1000 * small.frames,
            1000 * large.frames,
        ))) {
            pass &= bench_trace::flat(
                "P1",
                &format!("ingest {label}, {unit} a row"),
                unit,
                n as u64,
                per(at, &small),
                per(at_m, &large),
            );
        }
        pass &= bench_trace::within(
            "P1",
            gate,
            "allocations",
            n as u64,
            floor * 8 / 5,
            per(small.blocks, &small),
            per(large.blocks, &large),
        );
        let (syncs, whole) = match shape {
            Shape::Strict => (
                format!("ingest {label}, syncs a write (one fence each)"),
                (per(small.syncs, &small), per(large.syncs, &large)),
            ),
            Shape::One | Shape::Many | Shape::Load => (
                format!("ingest {label}, syncs a run (one fence)"),
                (small.syncs, large.syncs),
            ),
        };
        pass &= bench_trace::within("P1", &syncs, "syncs", n as u64, 1, whole.0, whole.1);
    }
    if pass {
        Ok(())
    } else {
        Err(StorageError::Invariant("an ingest row is red".to_owned()))
    }
}
