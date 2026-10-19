//! The device field store's gates for a text on the v2 engine: real stores, one a device, driven
//! through the field store's receivers against an in-process deployment on the same engine.
//!
//! - `frame` (G1, G2): three devices type at in-flight depth `k`, each record's resolution on the
//!   device compared with the deployment's on its `B`; with `events`, a snapshot install, a
//!   reopen or a reclaim fires on a device at random, counted when the device then holds an
//!   unexpired override above its pin.
//! - `drops` (G6): a device pinned below a drop and one whose pin never landed push records naming
//!   the dropped tombstones.
//!   Every step holds each pending record's after-image to what the device showed when it was
//!   authored; with `DIVERGE=n`, every `n`-th record's run on the deployment writes otherwise, so
//!   it settles Head; with `EMPTY=n`, every `n`-th record's push answers merged and the deployment
//!   then writes its Head with no changes.
//! - `crash` (G10): a crash image of the device's store after every store operation, reopened.
//! - `kinds`, `kinds-crash`, `kinds-cost`, `kinds-memory`: the same gates, costs and memory for
//!   every other kind (`kinds.rs`).
//! - `cost`: a keystroke's allocations and time in the store's write, typing at a caret, at a
//!   text's length, its marks (`RICH=1`) and with that many records pending.
//!
//! - `scale`: the paths the quadratics audit found growing with what the replica held, each at `n`
//!   and `10n`, flat (`scale.rs`).
//!
//! - `ties`: a search over rows equal in score and creation time orders them as Convex does
//!   (`ties.rs`).
//!
//! - `bytes`: where 1,000 synced rows' bytes go, by keyspace and table; `tally <store>` the same
//!   for a store another program left, each keyspace's share of `ROWS` rows (`bytes.rs`).
//!
//! - `migrate`: a schema change against a populated store, step by step, a power cut after each
//!   step reopened (`migrate.rs`, `cut.rs`).
//!
//! With `RICH=1` the field is a text with marks, and every handler is the kinds harness's rich
//! application (`apps::mutate`).
//!
//! `cargo run --release -p storage --example device -- <mode> [dir]`.
#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a harness: its output is its report"
)]
#![expect(
    clippy::disallowed_methods,
    reason = "a harness times its own gates on the host clock"
)]

#[path = "../../../sequence/examples/kinds/apps.rs"]
mod apps;
mod bytes;
mod cut;
mod deployment;
mod device;
mod inputs;
mod kinds;
mod memory;
mod migrate;
mod scale;
mod ties;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use deployment::{Deployment, Intent};
use device::Device;
use storage::{Fed, StorageError, Value};

#[global_allocator]
static HEAP: heap::Heap = heap::Heap::new();

pub(crate) struct Random(u64);

impl Random {
    pub(crate) fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    pub(crate) fn below(&mut self, bound: usize) -> usize {
        usize::try_from(self.next() % (bound.max(1) as u64)).unwrap_or(0)
    }
}

fn intent(random: &mut Random, len: usize) -> Intent {
    let params = [0; 4].map(|_: u32| u32::try_from(random.next() % 1_000_000).unwrap_or(0));
    let rank = random.below(len + 1);
    if len > 0 && random.below(5) == 0 {
        Intent {
            seen: String::new(),
            diverge: false,
            empty: false,
            params,
            rank: rank.min(len - 1),
            remove: 1 + random.below(3),
            text: String::new(),
        }
    } else {
        let letters = ["a", "bc", "déf", "g h"];
        Intent {
            seen: String::new(),
            diverge: false,
            empty: false,
            params,
            rank,
            remove: 0,
            text: letters[random.below(letters.len())].to_owned(),
        }
    }
}

#[derive(Default, Debug)]
struct Run {
    /// Tombstones held at the samples, the most of any device and the deployment's, in the run's
    /// first half and its second.
    tombstones: [[u64; 2]; 2],
    mismatches: u64,
    waits: u64,
    events: [(u64, u64); 3],
    /// After-images held against what the device showed, and those that differed.
    images: (u64, u64),
    /// The after-image checks' nanoseconds and heap blocks.
    cost: (u128, u64),
    converged: bool,
    first: Option<String>,
}

const EVENTS: [&str; 3] = ["snapshot", "reopen", "reclaim"];

fn fresh(dir: &Path, name: &str) -> String {
    let path = dir.join(name);
    if path.exists() {
        if let Err(error) = std::fs::remove_dir_all(&path) {
            eprintln!("{}: {error}", path.display());
        }
    }
    if let Err(error) = std::fs::create_dir_all(&path) {
        eprintln!("{}: {error}", path.display());
    }
    path.join("store").to_string_lossy().into_owned()
}

/// Feed a device until it holds the head, installing a snapshot where a page does not hold.
fn catch_up(
    device: &mut Device,
    deployment: &mut Deployment,
    run: &mut Run,
    page: usize,
) -> Result<(), StorageError> {
    for _ in 0..10_000 {
        if device.seq()? >= deployment.seq {
            return Ok(());
        }
        match device.feed(deployment, page)? {
            Fed::Applied { .. } => {}
            Fed::Wait(counter) => {
                run.waits += 1;
                run.first
                    .get_or_insert_with(|| format!("a feed waits on {counter}"));
                return Ok(());
            }
            fed @ (Fed::Gap { .. } | Fed::Mismatch(_)) => {
                run.mismatches += 1;
                run.first.get_or_insert_with(|| format!("{fed:?}"));
                device.snapshot(deployment, b"repair")?;
            }
        }
    }
    Ok(())
}

fn drain(
    devices: &mut [Device],
    deployment: &mut Deployment,
    run: &mut Run,
) -> Result<(), StorageError> {
    for _ in 0..8 {
        for device in devices.iter_mut() {
            device.push(deployment, usize::MAX)?;
        }
        for device in devices.iter_mut() {
            catch_up(device, deployment, run, 64)?;
        }
    }
    let text = deployment.value();
    run.converged = true;
    for device in devices.iter() {
        let shown = device.value()?;
        let pending = device.store.fields().pending(&device::field())?;
        if shown != text || !pending.is_empty() {
            run.converged = false;
            run.first.get_or_insert_with(|| {
                format!(
                    "a device parted: {shown:?} against {text:?}, {} pending",
                    pending.len()
                )
            });
        }
    }
    Ok(())
}

#[expect(clippy::too_many_lines, reason = "the driver's steps and its report")]
fn frame(dir: &Path, k: usize, ops: usize, seed: u64, events: bool) -> Result<(), StorageError> {
    let mut random = Random(seed);
    let mut deployment = Deployment::new();
    let mut devices = (0..3)
        .map(|at| Device::open(&fresh(dir, &format!("frame-{k}-{seed}-{at}"))))
        .collect::<Result<Vec<_>, _>>()?;
    let diverge = std::env::var("DIVERGE")
        .ok()
        .and_then(|every| every.parse().ok())
        .unwrap_or(0);
    let empty = std::env::var("EMPTY")
        .ok()
        .and_then(|every| every.parse().ok())
        .unwrap_or(0);
    for device in &mut devices {
        device.diverge = diverge;
        device.empty = empty;
    }
    deployment.diverging = diverge > 0 || empty > 0;
    let mut run = Run::default();
    for step in 0..ops {
        for device in &mut devices {
            let start = std::time::Instant::now();
            let (usage, checked) = HEAP.measure(|| device.images());
            let (checked, differs) = checked?;
            run.cost.0 += start.elapsed().as_nanos();
            run.cost.1 += usage.blocks;
            run.images.0 += checked;
            if let Some(differs) = differs {
                run.images.1 += 1;
                run.first.get_or_insert(differs);
            }
        }
        let at = random.below(devices.len());
        let device = &mut devices[at];
        match random.below(100) {
            0..60 => {
                if device.store.fields().records()?.len() >= k {
                    continue;
                }
                let len = device.text()?.chars().count();
                let intent = intent(&mut random, len);
                device.write(intent)?;
            }
            60..75 => {
                let room = k.saturating_sub(device.inflight);
                device.push(&mut deployment, room)?;
            }
            75..97 => {
                let page = 1 + random.below(8);
                match device.feed(&mut deployment, page)? {
                    Fed::Applied { .. } => {}
                    Fed::Wait(_) => run.waits += 1,
                    Fed::Gap { .. } | Fed::Mismatch(_) => {
                        run.mismatches += 1;
                        device.snapshot(&mut deployment, format!("s{step}").as_bytes())?;
                    }
                }
            }
            _ if events => {
                let kind = random.below(EVENTS.len());
                let risk = deployment.live(device.writer, device.pin()?) > 0;
                let fired = match kind {
                    0 => device.snapshot(&mut deployment, format!("e{step}").as_bytes())?,
                    1 => {
                        let before = device.value()?;
                        device.reopen()?;
                        if device.value()? != before {
                            run.first.get_or_insert_with(|| {
                                format!("a reopen at {step} changed the overlay")
                            });
                            run.mismatches += 1;
                        }
                        true
                    }
                    _ => {
                        catch_up(device, &mut deployment, &mut run, 64)?;
                        let answered = device
                            .store
                            .fields()
                            .records()?
                            .iter()
                            .any(|held| held.answered);
                        if answered {
                            false
                        } else {
                            let risk = deployment.live(device.writer, device.pin()?) > 0;
                            let before = device.value()?;
                            device.reclaim(&mut deployment)?;
                            if device.value()? != before {
                                run.mismatches += 1;
                                run.first.get_or_insert_with(|| format!("a reclaim at {step} changed the overlay:\n{before:?}\n{:?}", device.value().ok()));
                            }
                            run.events[kind].1 += u64::from(risk);
                            run.events[kind].0 += 1;
                            continue;
                        }
                    }
                };
                if fired {
                    run.events[kind].0 += 1;
                    run.events[kind].1 += u64::from(risk);
                }
            }
            _ => {}
        }
        if step % 40 == 39 {
            deployment.collect();
        }
        if step % 100 == 99 {
            let half = usize::from(step >= ops / 2);
            for device in &devices {
                let held = device.store.fields().tombstones(&device::field())?;
                run.tombstones[half][0] = run.tombstones[half][0].max(held);
            }
            run.tombstones[half][1] = run.tombstones[half][1].max(deployment.tombstones());
        }
    }
    drain(&mut devices, &mut deployment, &mut run)?;
    let counts = &deployment.counts;
    println!(
        "frame k={k:<2} seed={seed} events={events}: records={} merged={} heads={} (empty after a merge {}) differ={} errors={} \
         mismatches={} waits={} drops={} purges={} held-max={} (bound {}) converged={} \
         images={}/{} (checked/differing; {} µs, {} blocks an image) \
         snapshot={}/{} reopen={}/{} reclaim={}/{} (events/at risk) \
         tombstones device {}/{} deployment {}/{} (first half/second){}",
        counts.records,
        counts.merged,
        counts.heads,
        counts.empties,
        counts.differ,
        counts.errors,
        run.mismatches,
        run.waits,
        counts.drops,
        counts.purges,
        counts.held_max,
        2 * k + 10,
        run.converged,
        run.images.0,
        run.images.1,
        run.cost.0 / 1000 / u128::from(run.images.0.max(1)),
        run.cost.1 / run.images.0.max(1),
        run.events[0].0,
        run.events[0].1,
        run.events[1].0,
        run.events[1].1,
        run.events[2].0,
        run.events[2].1,
        run.tombstones[0][0],
        run.tombstones[1][0],
        run.tombstones[0][1],
        run.tombstones[1][1],
        counts
            .first
            .as_ref()
            .or(run.first.as_ref())
            .map_or_else(String::new, |first| format!(" first: {first}")),
    );
    Ok(())
}

#[expect(
    clippy::too_many_lines,
    reason = "the drop scenario's steps and its report"
)]
fn drops(dir: &Path, seed: u64) -> Result<(), StorageError> {
    let mut random = Random(seed);
    let mut deployment = Deployment::new();
    let mut typist = Device::open(&fresh(dir, &format!("drops-{seed}-c")))?;
    let mut pinned = Device::open(&fresh(dir, &format!("drops-{seed}-a")))?;
    let mut unpinned = Device::open(&fresh(dir, &format!("drops-{seed}-b")))?;
    unpinned.pinned = false;
    let mut run = Run::default();
    for at in 0..200u8 {
        let len = typist.text()?.chars().count();
        // Each scalar unlike its neighbours, so a write's diff lands where its intent does.
        let letter = char::from(b'a' + at % 26);
        typist.write(Intent {
            seen: String::new(),
            diverge: false,
            empty: false,
            params: [0; 4],
            rank: len,
            remove: 0,
            text: letter.to_string(),
        })?;
        typist.push(&mut deployment, usize::MAX)?;
        catch_up(&mut typist, &mut deployment, &mut run, 64)?;
    }
    for at in 0..12 {
        typist.write(Intent {
            seen: String::new(),
            diverge: false,
            empty: false,
            params: [0; 4],
            rank: 90,
            remove: 1 + at % 3,
            text: String::new(),
        })?;
        typist.push(&mut deployment, usize::MAX)?;
        catch_up(&mut typist, &mut deployment, &mut run, 64)?;
    }
    for device in [&mut pinned, &mut unpinned] {
        catch_up(device, &mut deployment, &mut run, 64)?;
        device.push(&mut deployment, usize::MAX)?;
        for at in 0..5 {
            device.write(Intent {
                seen: String::new(),
                diverge: false,
                empty: false,
                params: [0; 4],
                rank: 90,
                remove: 0,
                text: format!("[{at}]"),
            })?;
        }
    }
    for step in 0..400 {
        let len = typist.text()?.chars().count();
        // Away from the dropped span, so no placement names it and the drop rule holds there.
        let rank = 100 + random.below(len.saturating_sub(100) + 1);
        let intent = if step % 3 == 0 && len > 10 {
            Intent {
                seen: String::new(),
                diverge: false,
                empty: false,
                params: [0; 4],
                rank: rank.min(len - 3),
                remove: 2,
                text: String::new(),
            }
        } else {
            Intent {
                seen: String::new(),
                diverge: false,
                empty: false,
                params: [0; 4],
                rank,
                remove: 0,
                text: "y".to_owned(),
            }
        };
        typist.write(intent)?;
        typist.push(&mut deployment, usize::MAX)?;
        catch_up(&mut typist, &mut deployment, &mut run, 64)?;
        if step % 10 == 9 {
            deployment.collect();
        }
        if step == 390 {
            pinned.push(&mut deployment, usize::MAX)?;
            catch_up(&mut pinned, &mut deployment, &mut run, 16)?;
        }
    }
    unpinned.push(&mut deployment, usize::MAX)?;
    let mut devices = [typist, pinned, unpinned];
    drain(&mut devices, &mut deployment, &mut run)?;
    for _ in 0..4 {
        deployment.collect();
        drain(&mut devices, &mut deployment, &mut run)?;
    }
    let counts = &deployment.counts;
    println!(
        "drops seed={seed}: drops={} purges={} pinned records naming dropped={} merged={} \
         unpinned naming dropped or purged={} headed={} heads={} errors={} mismatches={} \
         converged={}{}",
        counts.drops,
        counts.purges,
        counts.named_pinned,
        counts.named_pinned_merged,
        counts.named_unpinned,
        counts.named_unpinned_headed,
        counts.heads,
        counts.errors,
        run.mismatches,
        run.converged,
        counts
            .first
            .as_ref()
            .or(run.first.as_ref())
            .map_or_else(String::new, |first| format!(" first: {first}")),
    );
    Ok(())
}

/// The store's files: the path and the pool beside it.
fn image(from: &str, to: &str) -> std::io::Result<()> {
    let source = Path::new(from);
    let (Some(parent), Some(name)) = (source.parent(), source.file_name()) else {
        return Ok(());
    };
    let target = Path::new(to);
    if let Some(dir) = target.parent() {
        if dir.exists() {
            std::fs::remove_dir_all(dir)?;
        }
        std::fs::create_dir_all(dir)?;
    }
    let name = name.to_string_lossy().into_owned();
    for entry in std::fs::read_dir(parent)? {
        let entry = entry?;
        let file = entry.file_name().to_string_lossy().into_owned();
        if let Some(rest) = file.strip_prefix(&name) {
            let into = format!("{to}{rest}");
            std::fs::copy(entry.path(), into)?;
        }
    }
    Ok(())
}

struct Cuts {
    path: String,
    images: u64,
    inconsistent: u64,
    first: Option<String>,
}

impl Cuts {
    /// A crash image of the device's store now, opened: its field reads as the device's does.
    fn cut(&mut self, device: &Device, what: &str) -> Result<(), StorageError> {
        image(&device.path, &self.path).map_err(StorageError::Owner)?;
        self.images += 1;
        let expected = (
            device.value()?,
            device.seq()?,
            device.store.fields().pending(&device::field())?,
        );
        let opened = (|| -> Result<(storage::Value, u64, Vec<u64>), StorageError> {
            let store = Device::reopened(&self.path)?;
            let read = (
                store.value()?,
                store.seq()?,
                store.store.fields().pending(&device::field())?,
            );
            store.store.close()?;
            Ok(read)
        })();
        match opened {
            Ok(read) if read == expected => {}
            Ok(read) => {
                self.inconsistent += 1;
                self.first.get_or_insert_with(|| {
                    format!(
                        "after {what}: seq {} against {}, pending {:?} against {:?}",
                        read.1, expected.1, read.2, expected.2
                    )
                });
            }
            Err(error) => {
                self.inconsistent += 1;
                self.first
                    .get_or_insert_with(|| format!("after {what}: {error}"));
            }
        }
        Ok(())
    }
}

#[expect(clippy::too_many_lines, reason = "the driver's steps and its report")]
fn crash(dir: &Path, seed: u64) -> Result<(), StorageError> {
    let mut random = Random(seed);
    let mut deployment = Deployment::new();
    let mut device = Device::open(&fresh(dir, &format!("crash-{seed}-d")))?;
    let mut other = Device::open(&fresh(dir, &format!("crash-{seed}-o")))?;
    let mut cuts = Cuts {
        path: fresh(dir, &format!("crash-{seed}-image")),
        images: 0,
        inconsistent: 0,
        first: None,
    };
    let mut run = Run::default();
    let mut kinds = [0u64; 6];
    for step in 0..240 {
        let len = other.text()?.chars().count();
        other.write(intent(&mut random, len))?;
        other.push(&mut deployment, usize::MAX)?;
        catch_up(&mut other, &mut deployment, &mut run, 64)?;
        match random.below(10) {
            0..4 => {
                let len = device.text()?.chars().count();
                if device.write(intent(&mut random, len))? {
                    kinds[0] += 1;
                    cuts.cut(&device, "an edit")?;
                }
            }
            4..6 => {
                if device.push(&mut deployment, 4)? > 0 {
                    kinds[1] += 1;
                    cuts.cut(&device, "a push's answers")?;
                }
            }
            6..9 => {
                if device.seq()? < deployment.seq {
                    if let Fed::Applied { .. } =
                        device.feed(&mut deployment, 1 + random.below(6))?
                    {
                        kinds[2] += 1;
                        cuts.cut(&device, "a feed page")?;
                    } else {
                        run.mismatches += 1;
                    }
                }
            }
            _ => {
                if step % 2 == 0 {
                    let (seq, pages, tops, root, held) = deployment.snapshot(device.writer);
                    let half = pages.len() / 2;
                    let answer = format!("c{step}");
                    let first = device.store.fields().stage(
                        &device::field(),
                        answer.as_bytes(),
                        seq,
                        &pages[..half],
                        None,
                        &[],
                    )?;
                    run.mismatches += u64::from(first.is_err());
                    cuts.cut(&device, "a snapshot page")?;
                    let last = device.store.fields().stage(
                        &device::field(),
                        answer.as_bytes(),
                        seq,
                        &pages[half..],
                        Some((root, &tops)),
                        &held,
                    )?;
                    run.mismatches += u64::from(last.is_err());
                    kinds[3] += 1;
                    cuts.cut(&device, "a snapshot's swap")?;
                } else {
                    catch_up(&mut device, &mut deployment, &mut run, 64)?;
                    let answered = device
                        .store
                        .fields()
                        .records()?
                        .iter()
                        .any(|held| held.answered);
                    if !answered {
                        device.reclaim(&mut deployment)?;
                        kinds[4] += 1;
                        cuts.cut(&device, "a reclaim")?;
                    }
                }
            }
        }
        if step % 30 == 29 {
            deployment.collect();
            kinds[5] += 1;
        }
    }
    println!(
        "crash seed={seed}: images={} inconsistent={} (edits {}, pushes {}, feed pages {}, \
         snapshots {}, reclaims {}, collections {}; drops {}, purges {}) mismatches={}{}",
        cuts.images,
        cuts.inconsistent,
        kinds[0],
        kinds[1],
        kinds[2],
        kinds[3],
        kinds[4],
        kinds[5],
        deployment.counts.drops,
        deployment.counts.purges,
        run.mismatches,
        cuts.first
            .as_ref()
            .map_or_else(String::new, |first| format!(" first: {first}")),
    );
    Ok(())
}

fn cost(dir: &Path, (chars, marks): (usize, usize), keep: usize) -> Result<(), StorageError> {
    let mut deployment = Deployment::new();
    let mut device = Device::open(&fresh(dir, &format!("cost-{chars}-{keep}")))?;
    let mut run = Run::default();
    let body: String = (0..chars)
        .map(|at| if at % 7 == 6 { ' ' } else { 'a' })
        .collect();
    let rich = device::rich();
    device.write(Intent {
        seen: String::new(),
        diverge: false,
        empty: false,
        params: [0; 4],
        rank: 0,
        remove: 0,
        text: body,
    })?;
    device.push(&mut deployment, usize::MAX)?;
    catch_up(&mut device, &mut deployment, &mut run, 64)?;
    if rich {
        // `marks` marks spread over the text, every key a third of them.
        for at in 0..marks {
            let from = u32::try_from(at * (chars / marks.max(1))).unwrap_or(0);
            device.write(Intent {
                seen: String::new(),
                diverge: false,
                empty: false,
                params: [2, 3 * u32::try_from(at % 3).unwrap_or(0) + 1, from, 5],
                rank: 0,
                remove: 0,
                text: String::new(),
            })?;
            device.push(&mut deployment, usize::MAX)?;
            catch_up(&mut device, &mut deployment, &mut run, 64)?;
        }
    }
    let mut blocks = 0;
    let mut bytes = 0;
    let mut nanos = 0;
    let edits = 400;
    // Typing at a caret in the middle, with `keep` records pending at every keystroke: each
    // keystroke's write is computed outside the measure, so only the store's work is counted.
    let caret = chars / 2;
    for at in 0..edits + keep {
        let intent = Intent {
            seen: String::new(),
            diverge: false,
            empty: false,
            params: [0, 0, u32::try_from(caret + at).unwrap_or(0), 1],
            rank: caret + at,
            remove: 0,
            text: "b".to_owned(),
        };
        let written = if rich {
            intent.write(&device.value()?)
        } else {
            Value::String(intent.apply(&device.text()?))
        };
        let counter = device.store.fields().replica()?.next;
        let start = std::time::Instant::now();
        let (usage, wrote) = HEAP.measure(|| {
            device
                .store
                .fields()
                .author(counter, "m", &[(device::field(), written)])
        });
        let took = start.elapsed().as_nanos();
        wrote?;
        if at >= keep {
            blocks += usage.blocks;
            bytes += usage.allocated;
            nanos += took;
        }
        while device.store.fields().records()?.len() > keep {
            device.push(&mut deployment, 1)?;
            catch_up(&mut device, &mut deployment, &mut run, 64)?;
        }
    }
    let edits = edits as u64;
    println!(
        "cost chars={chars} marks={marks} pending={keep}: {} blocks, {} bytes, {} µs a keystroke",
        blocks / edits,
        bytes / edits,
        nanos / u128::from(edits) / 1000
    );
    Ok(())
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let mode = args.next().unwrap_or_else(|| "frame".to_owned());
    let dir = args.next().map_or_else(
        || std::env::temp_dir().join("device-harness"),
        PathBuf::from,
    );
    let result = match mode.as_str() {
        "frame" => {
            let ops = std::env::var("OPS")
                .ok()
                .and_then(|ops| ops.parse().ok())
                .unwrap_or(1500);
            let ks: Vec<usize> = std::env::var("KS").ok().map_or_else(
                || vec![1, 8, 64],
                |ks| ks.split(',').filter_map(|k| k.parse().ok()).collect(),
            );
            ks.into_iter().try_for_each(|k| {
                [3u64, 11].into_iter().try_for_each(|seed| {
                    frame(&dir, k, ops, seed, false)?;
                    frame(&dir, k, ops, seed, true)
                })
            })
        }
        "drops" => [5u64, 9, 13]
            .into_iter()
            .try_for_each(|seed| drops(&dir, seed)),
        "crash" => [2u64, 4].into_iter().try_for_each(|seed| crash(&dir, seed)),
        "kinds" => kinds::kinds(&dir),
        "kinds-crash" => kinds::crashes(&dir),
        "kinds-cost" => kinds::costs(&dir),
        "kinds-memory" => kinds::memory(&dir),
        "cost" => [
            ((1_000, 20), 0),
            ((10_000, 20), 0),
            ((100_000, 20), 0),
            ((100_000, 20), 1),
            ((100_000, 20), 8),
            ((100_000, 200), 0),
        ]
        .into_iter()
        .try_for_each(|(size, keep)| cost(&dir, size, keep)),
        "memory" => memory::run(&dir),
        "scale" => scale::run(&dir),
        "ties" => ties::ties(&dir),
        "migrate" => migrate::run(&dir),
        "bytes" => bytes::run(&dir),
        "tally" => bytes::tally(
            &dir.to_string_lossy(),
            std::env::var("ROWS")
                .ok()
                .and_then(|rows| rows.parse().ok())
                .unwrap_or(1),
        ),
        _ => Err(StorageError::InvalidArgument(format!("no mode {mode}"))),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
