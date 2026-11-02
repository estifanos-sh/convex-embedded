//! `memory`: what a device holds resident for a text field, and what opening, a feed answer page
//! and a snapshot install cost it, on the counting allocator. A device's resident bytes are what
//! dropping it frees, read off the process's live bytes, so the deployment the harness runs
//! beside it counts nowhere. `kinds.rs` measures the other kinds the same way.

mod kinds;

use std::path::Path;
use std::process::ExitCode;
use std::time::Instant;

use storage::{Fed, StorageError};

use crate::fixture::deployment::{Deployment, Intent};
use crate::fixture::device::{field_at, Device};
use crate::fixture::{catch_up, fresh, Run};
use crate::HEAP;

/// `bytes` in MiB, for a report.
#[expect(clippy::cast_precision_loss, reason = "a reading in MiB")]
pub(crate) fn mib(bytes: impl TryInto<i64>) -> f64 {
    bytes.try_into().unwrap_or(i64::MAX) as f64 / 1_048_576.0
}

/// The process's live heap bytes.
fn live() -> i64 {
    HEAP.process().live
}

/// What dropping `store` frees: everything the store, its field store and caches hold. The
/// harness's own bookkeeping (what it showed, its handlers' intents) is not the device's.
pub(crate) fn held<T>(store: T) -> i64 {
    let before = live();
    drop(store);
    before - live()
}

fn intent(params: [u32; 4], rank: usize, text: String) -> Intent {
    Intent {
        seen: String::new(),
        diverge: false,
        empty: false,
        params,
        rank,
        remove: 0,
        text,
    }
}

/// A fresh store at `name` holding a text of `chars` scalars and, when the field is rich,
/// `marks` marks spread over it, pushed and caught up; the store closed again.
fn seeded(
    dir: &Path,
    name: &str,
    (chars, marks): (usize, usize),
) -> Result<(String, Deployment, Device), StorageError> {
    let path = fresh(dir, name);
    let mut deployment = Deployment::new();
    let mut device = Device::open(&path)?;
    let mut run = Run::default();
    let body: String = (0..chars)
        .map(|at| if at % 7 == 6 { ' ' } else { 'a' })
        .collect();
    device.write(intent([0; 4], 0, body))?;
    device.push(&mut deployment, usize::MAX)?;
    catch_up(&mut device, &mut deployment, &mut run, 64)?;
    for at in 0..marks {
        let from = u32::try_from(at * (chars / marks.max(1))).unwrap_or(0);
        let key = 3 * u32::try_from(at % 3).unwrap_or(0) + 1;
        device.write(intent([2, key, from, 5], 0, String::new()))?;
        device.push(&mut deployment, usize::MAX)?;
        catch_up(&mut device, &mut deployment, &mut run, 64)?;
    }
    Ok((path, deployment, device))
}

/// `device` reopened from what its store committed, its writer bound again.
fn reopened(device: Device) -> Result<Device, StorageError> {
    let path = device.path.clone();
    device.store.close()?;
    drop(device);
    let device = Device::reopened(&path)?;
    device.store.fields().bind(device.writer)?;
    Ok(device)
}

/// What opening a store again costs: its time, and its peak above what was live before.
pub(crate) fn reopen_cost(
    open: &mut dyn FnMut() -> Result<storage::EmbeddedStore, StorageError>,
) -> Result<(std::time::Duration, i64), StorageError> {
    let before = live();
    HEAP.peak_reset();
    let start = Instant::now();
    let store = open()?;
    let took = start.elapsed();
    let peak = i64::try_from(HEAP.process().peak).unwrap_or(i64::MAX) - before;
    drop(store);
    Ok((took, peak))
}

/// A keystroke at the middle of the text.
fn keystroke(device: &mut Device, at: usize) -> Result<(), StorageError> {
    let chars = device.text()?.chars().count();
    let caret = chars / 2 + at % 2;
    device.write(intent(
        [0, 0, u32::try_from(caret).unwrap_or(0), 1],
        caret,
        "b".to_owned(),
    ))?;
    Ok(())
}

/// One text's row: resident after open, after 100 keystrokes pushed and caught up, and with
/// 8 and 64 pending; open time and peak; and a feed entry's apply.
fn text(dir: &Path, (chars, marks): (usize, usize)) -> Result<(), StorageError> {
    let name = format!("memory-{chars}-{marks}");

    let (_, _, device) = seeded(dir, &format!("{name}-open"), (chars, marks))?;
    let before = live();
    HEAP.peak_reset();
    let start = Instant::now();
    let device = reopened(device)?;
    device.value()?;
    let open = start.elapsed();
    let peak = i64::try_from(HEAP.process().peak).unwrap_or(i64::MAX) - before;
    let opened = held(device.store);

    let (_, mut deployment, device) = seeded(dir, &format!("{name}-typed"), (chars, marks))?;
    let mut device = reopened(device)?;
    let mut run = Run::default();
    let (mut entries, mut feed_nanos, mut feed_blocks, mut feed_bytes) = (0u64, 0u128, 0, 0);
    let keys = std::env::var("KEYS")
        .ok()
        .and_then(|keys| keys.parse().ok())
        .unwrap_or(100);
    for at in 0..keys {
        keystroke(&mut device, at)?;
        device.push(&mut deployment, usize::MAX)?;
        let seq = device.seq()?;
        let start = Instant::now();
        let (usage, fed) = HEAP.measure(|| device.feed(&mut deployment, 64));
        feed_nanos += start.elapsed().as_nanos();
        feed_blocks += usage.blocks;
        feed_bytes += usage.allocated;
        if let Fed::Applied { seq: now, .. } = fed? {
            entries += now - seq;
        }
        catch_up(&mut device, &mut deployment, &mut run, 64)?;
    }
    let path = device.path.clone();
    let typed = held(device.store);
    let (again, again_peak) = reopen_cost(&mut || {
        let device = Device::reopened(&path)?;
        device.store.fields().bind(device.writer)?;
        device.value()?;
        Ok(device.store)
    })?;

    let mut pending = Vec::new();
    for keep in [8, 64] {
        let (_, _, device) = seeded(dir, &format!("{name}-pending-{keep}"), (chars, marks))?;
        let mut device = reopened(device)?;
        for at in 0..keep {
            keystroke(&mut device, at)?;
        }
        pending.push(held(device.store));
    }

    let entries = entries.max(1);
    println!(
        "text chars={chars} marks={marks}: resident {:.2} MiB open, {:.2} MiB after {keys} keys, \
         {:.2} / {:.2} MiB at 8 / 64 pending; open {:.1} ms, \
         peak {:.2} MiB; open after the keys {:.1} ms, peak {:.2} MiB; feed {} µs, {} blocks, {} \
         bytes an entry",
        mib(opened),
        mib(typed),
        mib(pending[0]),
        mib(pending[1]),
        open.as_secs_f64() * 1e3,
        mib(peak),
        again.as_secs_f64() * 1e3,
        mib(again_peak),
        feed_nanos / u128::from(entries) / 1000,
        feed_blocks / entries,
        feed_bytes / entries,
    );
    Ok(())
}

/// A store holding `count` texts of `chars` scalars, closed and opened again: the open's time,
/// its peak and what it holds once every field is read.
fn store(dir: &Path, count: usize, chars: usize) -> Result<(), StorageError> {
    let path = fresh(dir, &format!("memory-store-{count}"));
    let mut device = Device::open(&path)?;
    let mut run = Run::default();
    let body: String = (0..chars)
        .map(|at| if at % 7 == 6 { ' ' } else { 'a' })
        .collect();
    for row in 0..count {
        let mut deployment = Deployment::new();
        device.add(field_at(row))?;
        device.write(intent([0; 4], 0, body.clone()))?;
        device.push(&mut deployment, usize::MAX)?;
        catch_up(&mut device, &mut deployment, &mut run, 64)?;
    }
    device.store.close()?;
    drop(device);
    let before = live();
    HEAP.peak_reset();
    let start = Instant::now();
    let mut device = Device::reopened(&path)?;
    let opened = start.elapsed();
    for row in 0..count {
        device.field = crate::fixture::device::field_at(row);
        device.value()?;
    }
    let read = start.elapsed();
    let peak = i64::try_from(HEAP.process().peak).unwrap_or(i64::MAX) - before;
    let resident = held(device.store);
    println!(
        "store fields={count} chars={chars}: open {:.1} ms, open and read every field {:.1} ms, \
         peak {:.2} MiB, resident {:.2} MiB",
        opened.as_secs_f64() * 1e3,
        read.as_secs_f64() * 1e3,
        mib(peak),
        mib(resident),
    );
    Ok(())
}

/// A snapshot of a text of `chars` scalars installed on a store that holds the field empty: the
/// install's peak, the deployment's work done before it.
fn snapshot(dir: &Path, chars: usize) -> Result<(), StorageError> {
    let (_, mut deployment, device) = seeded(dir, &format!("memory-snapshot-{chars}"), (chars, 0))?;
    drop(device);
    let path = fresh(dir, &format!("memory-snapshot-{chars}-fresh"));
    let device = Device::open(&path)?;
    let (seq, pages, tops, root, held_records) = deployment.snapshot(device.writer);
    let bytes: usize = pages.iter().map(Vec::len).sum();
    let before = live();
    HEAP.peak_reset();
    let start = Instant::now();
    let half = pages.len() / 2;
    let fields = device.store.fields();
    let first = fields.stage(
        &device.field,
        b"memory",
        seq,
        &pages[..half],
        None,
        &[],
        None,
        None,
    )?;
    let staged = fields.stage(
        &device.field,
        b"memory",
        seq,
        &pages[half..],
        Some((root, &tops)),
        &held_records,
        None,
        None,
    )?;
    let took = start.elapsed();
    let peak = i64::try_from(HEAP.process().peak).unwrap_or(i64::MAX) - before;
    println!(
        "snapshot chars={chars}: {} pages, {:.2} MiB of them; install {:.1} ms, peak {:.2} MiB \
         above the store ({})",
        pages.len(),
        mib(bytes),
        took.as_secs_f64() * 1e3,
        mib(peak),
        if first.is_ok() && matches!(staged, Ok(Some(_))) {
            "installed"
        } else {
            "refused"
        },
    );
    Ok(())
}

/// A store of `count` texts of `chars` scalars, each pushed and caught up, and their
/// deployments.
fn many(dir: &Path, count: usize, chars: usize) -> Result<(Device, Vec<Deployment>), StorageError> {
    let path = fresh(dir, &format!("memory-many-{count}"));
    let mut device = Device::open(&path)?;
    let mut run = Run::default();
    let body: String = (0..chars)
        .map(|at| if at % 7 == 6 { ' ' } else { 'a' })
        .collect();
    let mut deployments = Vec::with_capacity(count);
    for row in 0..count {
        let mut deployment = Deployment::new();
        device.add(field_at(row))?;
        device.write(intent([0; 4], 0, body.clone()))?;
        device.push(&mut deployment, usize::MAX)?;
        catch_up(&mut device, &mut deployment, &mut run, 64)?;
        deployments.push(deployment);
    }
    let device = reopened(device)?;
    Ok((device, deployments))
}

/// `count` rows each holding one text with one record pending, none pushed: what the store holds
/// resident and its peak while they are written, and what reading the first field again costs.
pub(crate) fn unsynced(dir: &Path, count: usize) -> Result<(), StorageError> {
    let path = fresh(dir, &format!("memory-unsynced-{count}"));
    let mut device = Device::open(&path)?;
    let fields: Vec<_> = (0..count).map(field_at).collect();
    let steps = std::env::var("STEPS").is_ok();
    let before = live();
    HEAP.peak_reset();
    for field in &fields {
        device.add(*field)?;
        device.write(intent([0; 4], 0, "hello world".to_owned()))?;
        device.intents.clear();
        device.shown.clear();
        if steps {
            let maintenance = device.store.maintenance();
            let mut frames = maintenance.due();
            while frames > 0 {
                frames = maintenance.step(frames)?.next;
            }
        }
    }
    let peak = i64::try_from(HEAP.process().peak).unwrap_or(i64::MAX) - before;
    device.field = fields[0];
    let (usage, read) = HEAP.measure(|| device.value());
    read?;
    let held = held(device.store);
    println!(
        "unsynced fields={count}: resident {:.2} MiB, peak {:.2} MiB; the first field's read {} \
         blocks, {} bytes allocated",
        mib(held),
        mib(peak),
        usage.blocks,
        usage.allocated,
    );
    Ok(())
}

/// What `count` texts read in turn leave resident: none, a field leaving when its read ends.
fn residency(dir: &Path, count: usize, chars: usize) -> Result<(), StorageError> {
    let (mut device, _) = many(dir, count, chars)?;
    let before = live();
    for row in 0..count {
        device.field = field_at(row);
        device.value()?;
    }
    println!(
        "residency fields={count} chars={chars}: every field read leaves {:.2} MiB resident",
        mib(live() - before),
    );
    Ok(())
}

fn rows(dir: &Path) -> Result<(), StorageError> {
    if let Ok(count) = std::env::var("UNSYNCED") {
        return unsynced(dir, count.parse().unwrap_or(5_000));
    }
    let (_, _, device) = seeded(dir, "memory-empty", (0, 0))?;
    let device = reopened(device)?;
    device.value()?;
    println!(
        "empty store, its field read: resident {:.2} MiB",
        mib(held(device.store))
    );
    let rich = crate::fixture::device::rich();
    let sizes: &[(usize, usize)] = if rich {
        &[(10_000, 200), (100_000, 200), (1_000_000, 200)]
    } else {
        &[(10_000, 0), (100_000, 0), (1_000_000, 0)]
    };
    for size in sizes {
        text(dir, *size)?;
    }
    if !rich {
        for count in [1, 10, 100] {
            store(dir, count, 10_000)?;
        }
        snapshot(dir, 1_000_000)?;
        residency(dir, 1_000, 10_000)?;
        kinds::memory(dir)?;
    }
    Ok(())
}

pub(crate) fn run(dir: &Path) -> ExitCode {
    match rows(dir) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
