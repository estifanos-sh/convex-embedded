//! `scale`: the device store's paths the quadratics audit found growing with what the replica
//! held, each run at `n` and `10n` and counted on the allocator (blocks and bytes an operation),
//! which no other work on the thread touches. A path is flat when an operation at `10n` takes at
//! most twice the allocations it takes at `n`; one that walked what the replica holds takes ten
//! times. Bytes are reported beside them: a block the engine decodes on a cache miss is a whole
//! block, and a larger store misses more often, which costs a constant an operation.
//!
//! - `drain` (audit 1): one push window (`batch` of 256 and its `send`) with `n` records pending.
//! - `page` (2): a 32-entry feed page of another writer's entries with `n` records pending.
//! - `refusal` (3): one record refused with `n` records pending, and on a text `n` long.
//! - `place` (10): where a pending record writes a field, with `n` records pending.
//! - `fields` (14): one mutation writing `n` fields (each as it holds it, so the record stays
//!   within its command bound), a field's share.
//! - `queue` (7): one scheduled job leased and completed after `n` were, counted in the entries the
//!   engine's scans step onto (reported as blocks).

use std::path::Path;

use storage::{EmbeddedStore, Field, FieldAt, StorageError, Value};
use storage::{ScheduledFunctionKind, ScheduledJob, ScheduledState};

use super::deployment::{Deployment, Intent};
use super::device::{schema, Device};
use super::{catch_up, fresh, Run, HEAP};

/// What an operation cost: its allocated blocks and bytes.
#[derive(Clone, Copy, Default)]
struct Cost {
    blocks: u64,
    bytes: u64,
}

impl Cost {
    fn of(usage: heap::Usage) -> Self {
        Self {
            blocks: usage.blocks,
            bytes: usage.allocated,
        }
    }

    fn per(self, count: u64) -> Self {
        Self {
            blocks: self.blocks / count.max(1),
            bytes: self.bytes / count.max(1),
        }
    }
}

fn typed(at: usize) -> Intent {
    Intent {
        rank: at,
        text: "k".to_owned(),
        ..Intent::default()
    }
}

/// A device holding a text of `chars` characters the deployment holds too, then `pending`
/// keystrokes authored offline.
fn offline(
    dir: &Path,
    label: &str,
    chars: usize,
    pending: usize,
) -> Result<(Deployment, Device), StorageError> {
    let mut deployment = Deployment::new();
    let mut device = Device::open(&fresh(dir, label))?;
    let mut run = Run::default();
    device.write(Intent {
        text: "a".repeat(chars),
        ..Intent::default()
    })?;
    device.push(&mut deployment, usize::MAX)?;
    catch_up(&mut device, &mut deployment, &mut run, 64)?;
    for at in 0..pending {
        device.write(typed(chars / 2 + at))?;
    }
    Ok((deployment, device))
}

fn drain(dir: &Path, n: usize) -> Result<Cost, StorageError> {
    let (_, device) = offline(dir, &format!("scale-drain-{n}"), 100, n)?;
    let fields = device.store.fields();
    let (usage, sent) = HEAP.measure(|| -> Result<(), StorageError> {
        let window = fields.batch(256)?;
        let records: Vec<_> = window.iter().map(|held| &held.record).collect();
        fields.send(&records)
    });
    sent?;
    Ok(Cost::of(usage))
}

fn page(dir: &Path, n: usize) -> Result<Cost, StorageError> {
    let (mut deployment, device) = offline(dir, &format!("scale-page-{n}"), 100, n)?;
    let mut other = Device::open(&fresh(dir, &format!("scale-page-{n}-other")))?;
    let mut run = Run::default();
    catch_up(&mut other, &mut deployment, &mut run, 64)?;
    for at in 0..32 {
        other.write(typed(at))?;
    }
    other.push(&mut deployment, usize::MAX)?;
    // The store's answer alone: the harness's own bookkeeping after it reads every record.
    let seq = usize::try_from(device.seq()?).unwrap_or(usize::MAX);
    let entries = &deployment.log[seq..(seq + 32).min(deployment.log.len())];
    let heads = std::collections::BTreeMap::new();
    let (usage, fed) =
        HEAP.measure(|| device.store.fields().answer(&device.field, entries, &heads));
    fed?;
    Ok(Cost::of(usage))
}

fn refusal(dir: &Path, chars: usize, n: usize) -> Result<Cost, StorageError> {
    let (_, device) = offline(dir, &format!("scale-refusal-{chars}-{n}"), chars, n)?;
    let fields = device.store.fields();
    let window = fields.batch(1)?;
    let Some(first) = window.first() else {
        return Ok(Cost::default());
    };
    fields.send(&[&first.record])?;
    let counter = first.record.counter;
    let (usage, settled) = HEAP.measure(|| {
        fields.settle(&sequence::Answer::Rejected {
            counter,
            data: None,
        })
    });
    settled?;
    Ok(Cost::of(usage))
}

fn place(dir: &Path, n: usize) -> Result<Cost, StorageError> {
    let (_, device) = offline(dir, &format!("scale-place-{n}"), 100, n)?;
    let fields = device.store.fields();
    let counter = fields.replica()?.next - 1;
    let name = device.field.name.to_vec();
    let (usage, found) = HEAP.measure(|| fields.place(counter, &name));
    found?;
    Ok(Cost::of(usage))
}

fn written(dir: &Path, n: usize) -> Result<Cost, StorageError> {
    let device = Device::open(&fresh(dir, &format!("scale-fields-{n}")))?;
    let kind = &sequence::Kind::Text;
    let rows: Vec<(String, Vec<u8>)> = (0..n)
        .map(|at| {
            (
                format!("notes|r{at}"),
                format!("notes-r{at}-body").into_bytes(),
            )
        })
        .collect();
    let fields: Vec<Field<'_>> = rows
        .iter()
        .map(|(row, name)| Field::new(FieldAt::new("notes", row, "body"), name, kind))
        .collect();
    for field in &fields {
        device.store.fields().create(field)?;
    }
    let values: Vec<(Field<'_>, Value)> = fields
        .iter()
        .map(|field| (*field, Value::String(String::new())))
        .collect();
    let counter = device.store.fields().replica()?.next;
    let (usage, wrote) = HEAP.measure(|| device.store.fields().author(counter, "m", &values));
    wrote?;
    Ok(Cost::of(usage).per(n as u64))
}

fn job(at: usize) -> ScheduledJob {
    ScheduledJob {
        job_id: format!("job{at:08}"),
        kind: ScheduledFunctionKind::Mutation,
        name: "local/tick".to_owned(),
        args: Value::Null,
        due_time: 0,
        state: ScheduledState::Pending,
        created_time: i64::try_from(at).unwrap_or(i64::MAX),
        updated_time: 0,
        error: None,
    }
}

/// Leases the next due job and completes it.
fn pop(store: &EmbeddedStore) -> Result<(), StorageError> {
    let schedule = store.schedule();
    if let Some(job) = schedule.lease().write(1, true)? {
        schedule.complete(&job.job_id, 1)?;
    }
    Ok(())
}

/// The entries the engine's scans step onto to lease and complete one job after `n` were, each a
/// delete of its pending entry a scan of the queue from its prefix would step over until a merge
/// drops it; a queue is read from its kept front.
fn queue(dir: &Path, n: usize) -> Result<Cost, StorageError> {
    let store = EmbeddedStore::open(
        &fresh(dir, &format!("scale-queue-{n}")),
        "selector",
        "identity",
    )?;
    store.setup(&schema())?;
    for at in 0..=n {
        store.schedule().write(&job(at))?;
    }
    for _ in 0..n {
        pop(&store)?;
    }
    let before = store.maintenance().steps();
    pop(&store)?;
    Ok(Cost {
        blocks: store.maintenance().steps() - before,
        bytes: 0,
    })
}

/// One gate: its costs at `n` and `10n`, whether flat, and the line it prints.
fn report(name: &str, n: usize, small: Cost, large: Cost) -> bool {
    let flat = large.blocks <= 2 * small.blocks.max(1);
    println!(
        "scale {name}: n={n} {} blocks {} bytes, n={} {} blocks {} bytes; ratio {:.2} blocks {:.2} bytes; flat: {flat}",
        small.blocks,
        small.bytes,
        10 * n,
        large.blocks,
        large.bytes,
        ratio(large.blocks, small.blocks),
        ratio(large.bytes, small.bytes),
    );
    flat
}

#[expect(clippy::cast_precision_loss, reason = "a ratio for a report")]
fn ratio(large: u64, small: u64) -> f64 {
    large as f64 / small.max(1) as f64
}

pub(crate) fn run(dir: &Path) -> Result<(), StorageError> {
    let mut flat = true;
    flat &= report("drain", 1_000, drain(dir, 1_000)?, drain(dir, 10_000)?);
    flat &= report("page", 500, page(dir, 500)?, page(dir, 5_000)?);
    flat &= report(
        "refusal pending",
        500,
        refusal(dir, 1_000, 500)?,
        refusal(dir, 1_000, 5_000)?,
    );
    flat &= report(
        "refusal text",
        1_000,
        refusal(dir, 1_000, 200)?,
        refusal(dir, 10_000, 200)?,
    );
    flat &= report("place", 1_000, place(dir, 1_000)?, place(dir, 10_000)?);
    flat &= report("fields", 1_000, written(dir, 1_000)?, written(dir, 10_000)?);
    flat &= report("queue", 2_000, queue(dir, 2_000)?, queue(dir, 20_000)?);
    if flat {
        Ok(())
    } else {
        Err(StorageError::Invariant(
            "a scale gate is not flat".to_owned(),
        ))
    }
}
