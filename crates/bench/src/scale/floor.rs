//! `core <pack> [dir] [--n <n>] [--blocks <b>] [--rounds <r>]`: what each operation of the notes demo costs the
//! core with no platform around it, at `n` and `10n` documents, the deployment played in process
//! (`floor/played.rs`) so replication is in the path and the network is not.
//!
//! Every operation runs twice: on the kernel (`kernel::Core`, driven in this thread as a host
//! drives it, `floor/kernel.rs`), what every platform pays; and through `crates/host`'s C ABI
//! (`floor/host.rs`), its serial thread, inbox and turns, as Swift, Kotlin and React Native reach
//! it. The difference is the host crate's.
//!
//! Each row prints a `core` line of JSON and a table row: wall time to the event the app waits
//! for (median and p95) and to the core's idle, allocations and bytes, store lookups and scans,
//! bytes the store's files grew by, bytes crossing to and from the host, and, on the kernel, the
//! share of `SIGPROF` samples whose leaf is QuickJS's C, and the largest parts by leaf and by the
//! core's activity (`floor/profile.rs`). Wall times are only worth reading run under
//! `lockf /tmp/heavy.lock`.

mod host;
mod kernel;
mod notes;
mod played;
mod profile;
mod trace;

use std::alloc::{GlobalAlloc, Layout};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use binding::{CoreAnswer, CoreInput};
use lsm::counted::{Class, Tally};

use played::Played;
use profile::{Profile, Samples};

/// The identity the device's store opens in: the one the played deployment's identity answer
/// names, so the first connection moves no partition.
const IDENTITY: &str = "unauthenticated";

/// The process's allocator: the counting one, and the core thread's first allocation after its
/// performer returned marked for `--trace`.
pub(crate) struct Traced(pub(crate) &'static heap::Heap);

// SAFETY: every call forwards to the counting allocator unchanged; the mark never allocates.
unsafe impl GlobalAlloc for Traced {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        trace::allocated();
        // SAFETY: the caller upholds `GlobalAlloc::alloc`'s contract for `layout`.
        unsafe { self.0.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        trace::allocated();
        // SAFETY: as for `alloc`.
        unsafe { self.0.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: `ptr` was returned by this allocator for `layout`.
        unsafe { self.0.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        trace::allocated();
        // SAFETY: as for `dealloc`, and the caller upholds `realloc`'s contract for `new_size`.
        unsafe { self.0.realloc(ptr, layout, new_size) }
    }
}

/// What one run of an operation cost.
#[derive(Clone, Copy, Default)]
struct Sample {
    /// Until the event the application waits for: the call settled, or the watch answered.
    latency: Duration,
    /// Until the core idled, its replication answered.
    total: Duration,
    blocks: u64,
    allocated: u64,
    /// Store lookups and scans.
    reads: u64,
    /// Bytes the store's files grew by.
    written: u64,
    /// Bytes the core handed the host, and the host the core.
    out: u64,
    into: u64,
    turns: u64,
    publishes: u64,
    /// The store's file operations, by class.
    files: [Tally; 5],
}

/// The store's file operations since `before`, by class.
fn files_since(before: &[Tally; 5]) -> [Tally; 5] {
    let now = storage::FILES.read();
    std::array::from_fn(|class| now[class].since(before[class]))
}

/// An event a run waits for.
#[derive(Clone, Copy, Debug)]
enum Until {
    Settled(u32),
    /// The watch answered a value.
    Landed(u32),
}

/// A core as the floor drives it: the kernel in this thread, or the host's.
trait Device {
    fn next(&mut self) -> u32;

    /// Hands the core `inputs` and plays the deployment until the core idles, or for the host,
    /// until every event in `until` arrived.
    fn run(
        &mut self,
        played: &mut Played,
        inputs: Vec<CoreInput<'static>>,
        until: &[Until],
    ) -> Result<Sample, String>;

    fn settled(&mut self, call: u32) -> Option<CoreAnswer>;

    /// The watch's last answer, as its value's bytes.
    fn published(&self, watch: u32) -> Option<&[u8]>;
}

/// The operations, in the order the table prints them; a label is its index plus one.
const OPERATIONS: [&str; 14] = [
    "cold open, store held: store open",
    "cold open, store held: pack load and install",
    "cold open, store held: first run (list landed)",
    "cold open, store held: publish (host decodes the page)",
    "cold open, store fresh: store open",
    "cold open, store fresh: pack load and install",
    "cold open, store fresh: first run (list landed)",
    "cold open, store fresh: publish (host decodes the page)",
    "open a note (5 watches landed)",
    "title keystroke (documents:editTitle)",
    "body keystroke (blocks:edit)",
    "search (documents:search landed)",
    "a list page (next page landed)",
    "remote change applied (list answered)",
];

fn label(operation: &str) -> usize {
    OPERATIONS
        .iter()
        .position(|named| *named == operation)
        .map_or_default(|at| at + 1)
}

/// Every sample of each operation, by its label.
#[derive(Default)]
struct Table {
    rows: BTreeMap<usize, Vec<Sample>>,
}

impl Table {
    fn add(&mut self, operation: &str, sample: &Sample) {
        self.rows.entry(label(operation)).or_default().push(*sample);
    }
}

/// One operation's samples summarized.
#[derive(Clone, Copy, Default)]
struct Row {
    rounds: u64,
    median: f64,
    p95: f64,
    total: f64,
    blocks: u64,
    allocated: u64,
    reads: u64,
    written: u64,
    out: u64,
    into: u64,
    turns: u64,
    publishes: u64,
    /// Every sample's file operations summed, by class.
    files: [Tally; 5],
}

fn millis(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1_000.0
}

impl Row {
    fn of(samples: &[Sample]) -> Self {
        let mut latencies: Vec<f64> = samples
            .iter()
            .map(|sample| millis(sample.latency))
            .collect();
        latencies.sort_by(f64::total_cmp);
        let mut totals: Vec<f64> = samples.iter().map(|sample| millis(sample.total)).collect();
        totals.sort_by(f64::total_cmp);
        let count = samples.len().max(1);
        let rank = |sorted: &[f64], share: usize| {
            sorted
                .get((sorted.len() * share / 100).min(sorted.len().saturating_sub(1)))
                .copied()
                .unwrap_or(0.0)
        };
        let mean = |field: fn(&Sample) -> u64| {
            samples.iter().map(field).sum::<u64>() / u64::try_from(count).unwrap_or(1)
        };
        Self {
            rounds: u64::try_from(samples.len()).unwrap_or(0),
            median: rank(&latencies, 50),
            p95: rank(&latencies, 95),
            total: rank(&totals, 50),
            blocks: mean(|sample| sample.blocks),
            allocated: mean(|sample| sample.allocated),
            reads: mean(|sample| sample.reads),
            written: mean(|sample| sample.written),
            out: mean(|sample| sample.out),
            into: mean(|sample| sample.into),
            turns: mean(|sample| sample.turns),
            publishes: mean(|sample| sample.publishes),
            files: std::array::from_fn(|class| {
                samples.iter().fold(Tally::default(), |sum, sample| {
                    let tally = sample.files[class];
                    Tally {
                        writes: sum.writes + tally.writes,
                        bytes: sum.bytes + tally.bytes,
                        extends: sum.extends + tally.extends,
                        truncates: sum.truncates + tally.truncates,
                        syncs: sum.syncs + tally.syncs,
                        orders: sum.orders + tally.orders,
                        reads: sum.reads + tally.reads,
                        fetched: sum.fetched + tally.fetched,
                        sizes: sum.sizes + tally.sizes,
                    }
                })
            }),
        }
    }
}

/// The operations of one run, at `n` documents, over `device`s `open` makes.
struct Run {
    dir: PathBuf,
    n: u64,
    /// The blocks of the note the session types into.
    blocks: u64,
    rounds: usize,
    table: Table,
    /// Under `--trace`, each keystroke's marks, by operation.
    traced: BTreeMap<String, Vec<trace::Marks>>,
}

fn ratio(small: f64, large: f64) -> String {
    if small <= 0.0 {
        return "-".to_owned();
    }
    format!("{:.2}x", large / small)
}

#[expect(clippy::cast_precision_loss, reason = "counts printed as ratios")]
fn print(
    path: &str,
    (n, m): (u64, u64),
    (small, large): (&Table, &Table),
    shares: (&Samples, &Samples),
) {
    let mut text = format!(
        "\n## {path}: n = {n} and {m} documents\n\n| operation | n | median ms | p95 ms | to idle ms | allocs | alloc KiB | store ops | store +KiB | to host B | from host B | turns | publishes | QuickJS % |\n|---|---|---|---|---|---|---|---|---|---|---|---|---|---|\n"
    );
    for (at, operation) in OPERATIONS.iter().enumerate() {
        let label = at + 1;
        for (size, table, samples) in [(n, small, shares.0), (m, large, shares.1)] {
            let Some(rows) = table.rows.get(&label) else {
                continue;
            };
            let row = Row::of(rows);
            let quickjs = samples.by.get(&label).map_or_else(
                || "-".to_owned(),
                |tally| {
                    format!(
                        "{} ({} samples)",
                        tally.leaves.get("QuickJS").copied().unwrap_or(0) * 100
                            / tally.samples.max(1),
                        tally.samples
                    )
                },
            );
            writeln!(
                text,
                "| {operation} | {size} | {:.3} | {:.3} | {:.3} | {} | {:.1} | {} | {:.1} | {} | {} | {} | {} | {quickjs} |",
                row.median,
                row.p95,
                row.total,
                row.blocks,
                row.allocated as f64 / 1024.0,
                row.reads,
                row.written as f64 / 1024.0,
                row.out,
                row.into,
                row.turns,
                row.publishes,
            ).ok();
            println!(
                "core {{\"path\":\"{path}\",\"op\":\"{operation}\",\"n\":{size},\"rounds\":{},\"medianMs\":{:.4},\"p95Ms\":{:.4},\"idleMs\":{:.4},\"allocs\":{},\"allocBytes\":{},\"storeOps\":{},\"storeBytes\":{},\"toHost\":{},\"fromHost\":{},\"turns\":{},\"publishes\":{}}}",
                row.rounds,
                row.median,
                row.p95,
                row.total,
                row.blocks,
                row.allocated,
                row.reads,
                row.written,
                row.out,
                row.into,
                row.turns,
                row.publishes
            );
        }
        if let (Some(small), Some(large)) = (small.rows.get(&label), large.rows.get(&label)) {
            let (small, large) = (Row::of(small), Row::of(large));
            writeln!(
                text,
                "| ↳ 10n / n | | {} | | {} | {} | {} | {} | | {} | | | | |",
                ratio(small.median, large.median),
                ratio(small.total, large.total),
                ratio(small.blocks as f64, large.blocks as f64),
                ratio(small.allocated as f64, large.allocated as f64),
                ratio(small.reads as f64, large.reads as f64),
                ratio(small.out as f64, large.out as f64),
            )
            .ok();
        }
    }
    files(&mut text, path, (n, m), (small, large));
    {
        let (small, large) = shares;
        write!(
            text,
            "\n### {path}: where the time goes (share of samples)\n\n| operation | n | by leaf | by the core's activity |\n|---|---|---|---|\n"
        ).ok();
        for (at, operation) in OPERATIONS.iter().enumerate() {
            for (size, samples) in [(n, small), (m, large)] {
                let Some(tally) = samples.by.get(&(at + 1)) else {
                    continue;
                };
                let parts = |parts| {
                    tally
                        .shares(parts)
                        .iter()
                        .filter(|(_, share)| *share > 0)
                        .map(|(part, share)| format!("{part} {share}%"))
                        .collect::<Vec<_>>()
                        .join(", ")
                };
                writeln!(
                    text,
                    "| {operation} | {size} | {} | {} |",
                    parts(&tally.leaves),
                    parts(&tally.activities)
                )
                .ok();
            }
        }
    }
    println!("{text}");
}

/// Each operation's store file operations per run, by class: writes, writes that grew the file,
/// truncates, syncs and orders.
#[expect(clippy::cast_precision_loss, reason = "counts printed per run")]
fn files(text: &mut String, path: &str, (n, m): (u64, u64), (small, large): (&Table, &Table)) {
    write!(
        text,
        "\n### {path}: store file operations per run (writes / extends / truncates / syncs / orders)\n\n| operation | n |"
    )
    .ok();
    for class in Class::ALL {
        write!(text, " {} |", class.label()).ok();
    }
    text.push_str("\n|---|---|---|---|---|---|---|\n");
    for (at, operation) in OPERATIONS.iter().enumerate() {
        for (size, table) in [(n, small), (m, large)] {
            let Some(rows) = table.rows.get(&(at + 1)) else {
                continue;
            };
            let row = Row::of(rows);
            let runs = row.rounds.max(1) as f64;
            write!(text, "| {operation} | {size} |").ok();
            let mut json = String::new();
            for (class, tally) in Class::ALL.iter().zip(row.files) {
                let per = |count: u64| count as f64 / runs;
                write!(
                    text,
                    " {:.2} / {:.2} / {:.2} / {:.2} / {:.2} |",
                    per(tally.writes),
                    per(tally.extends),
                    per(tally.truncates),
                    per(tally.syncs),
                    per(tally.orders)
                )
                .ok();
                write!(
                    json,
                    "{}\"{}\":{{\"writes\":{:.3},\"bytes\":{:.1},\"extends\":{:.3},\"truncates\":{:.3},\"syncs\":{:.3},\"orders\":{:.3}}}",
                    if json.is_empty() { "" } else { "," },
                    class.label(),
                    per(tally.writes),
                    per(tally.bytes),
                    per(tally.extends),
                    per(tally.truncates),
                    per(tally.syncs),
                    per(tally.orders)
                )
                .ok();
            }
            text.push('\n');
            println!("files {{\"path\":\"{path}\",\"op\":\"{operation}\",\"n\":{size},{json}}}");
        }
    }
}

fn flag(args: &[String], name: &str) -> Option<usize> {
    args.iter()
        .position(|arg| arg == name)
        .and_then(|at| args.get(at + 1))
        .and_then(|value| value.parse().ok())
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let Some(pack) = args.first() else {
        eprintln!(
            "usage: bench core <pack> [dir] [--n <n>] [--blocks <b>] [--rounds <r>] [--trace | --launch | --held <notes>]"
        );
        return ExitCode::FAILURE;
    };
    let dir = args
        .get(1)
        .filter(|arg| !arg.starts_with("--"))
        .map_or_else(|| std::env::temp_dir().join("core-floor"), PathBuf::from);
    let n = u64::try_from(flag(args, "--n").unwrap_or(1_000)).unwrap_or(1_000);
    let rounds = flag(args, "--rounds").unwrap_or(30);
    let blocks = u64::try_from(flag(args, "--blocks").unwrap_or(1)).unwrap_or(1);
    let measured = if args.iter().any(|arg| arg == "--trace") {
        traced(pack, &dir, n, blocks, rounds)
    } else if args.iter().any(|arg| arg == "--launch") {
        launched(pack, &dir, n, blocks, rounds)
    } else if let Some(notes) = flag(args, "--held") {
        resident(pack, &dir, n, blocks, notes)
    } else {
        measure(pack, &dir, n, blocks, rounds)
    };
    std::fs::remove_dir_all(&dir).ok();
    match measured {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("core: {error}");
            ExitCode::FAILURE
        }
    }
}

fn measure(pack: &str, dir: &Path, n: u64, blocks: u64, rounds: usize) -> Result<(), String> {
    std::fs::remove_dir_all(dir).ok();
    std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    let placed = super::device::place(pack, &dir.join("pack"))?;
    let mut kernels = Vec::new();
    let mut hosts = Vec::new();
    let mut profiles = Vec::new();
    let mut hosted = Vec::new();
    for size in [n, 10 * n] {
        let mut run = Run {
            dir: dir.join(format!("n{size}")),
            n: size,
            blocks,
            rounds,
            table: Table::default(),
            traced: BTreeMap::new(),
        };
        let (image, seeded) = notes::seed(&mut run, &placed.root)?;
        let profile = Profile::start();
        let kernel = notes::session(&mut run, &placed.root, &image, &seeded, &|store| {
            kernel::Driver::open(store).map(|(driver, sample)| {
                let device: Box<dyn Device> = Box::new(driver);
                (device, sample)
            })
        });
        profiles.push(profile.read());
        kernel?;
        kernels.push(std::mem::take(&mut run.table));
        let profile = Profile::start();
        notes::session(&mut run, &placed.root, &image, &seeded, &|store| {
            host::Hosted::open(store).map(|(hosted, sample)| {
                let device: Box<dyn Device> = Box::new(hosted);
                (device, sample)
            })
        })?;
        hosts.push(std::mem::take(&mut run.table));
        hosted.push(profile.read());
        eprintln!("core: {size} documents measured");
    }
    let sizes = (n, 10 * n);
    if let (
        [small, large],
        [small_host, large_host],
        [shares, shares_large],
        [host_shares, host_shares_large],
    ) = (&kernels[..], &hosts[..], &profiles[..], &hosted[..])
    {
        print("kernel", sizes, (small, large), (shares, shares_large));
        print(
            "host (C ABI)",
            sizes,
            (small_host, large_host),
            (host_shares, host_shares_large),
        );
        overhead(sizes, (small, large), (small_host, large_host));
        let mut flat = true;
        for (item, operation) in [
            ("F1", "open a note (5 watches landed)"),
            ("F2", "cold open, store held: first run (list landed)"),
            ("F3", "search (documents:search landed)"),
        ] {
            let label = label(operation);
            for (path, small, large) in [
                ("kernel", small, large),
                ("host (C ABI)", small_host, large_host),
            ] {
                let (Some(small), Some(large)) = (small.rows.get(&label), large.rows.get(&label))
                else {
                    return Err(format!("{operation} was not measured"));
                };
                flat &= super::flat(
                    item,
                    &format!("{operation}, {path}"),
                    "allocations",
                    n,
                    Row::of(small).blocks,
                    Row::of(large).blocks,
                );
            }
        }
        if !flat {
            return Err("an operation grew past twice its allocations at 10n".to_owned());
        }
    }
    Ok(())
}

/// `--launch`: `rounds` cold opens of a held store at `n` documents on the kernel, each part
/// printed as a `launch` line.
fn launched(pack: &str, dir: &Path, n: u64, blocks: u64, rounds: usize) -> Result<(), String> {
    std::fs::remove_dir_all(dir).ok();
    std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    let placed = super::device::place(pack, &dir.join("pack"))?;
    let mut run = Run {
        dir: dir.join(format!("n{n}")),
        n,
        blocks,
        rounds,
        table: Table::default(),
        traced: BTreeMap::new(),
    };
    let (image, seeded) = notes::seed(&mut run, &placed.root)?;
    notes::launch(&run, &placed.root, &image, &seeded)
}

#[expect(
    clippy::cast_precision_loss,
    reason = "bytes per note printed as averages"
)]
fn resident(pack: &str, dir: &Path, n: u64, blocks: u64, notes: usize) -> Result<(), String> {
    std::fs::remove_dir_all(dir).ok();
    std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    let placed = super::device::place(pack, &dir.join("pack"))?;
    let mut run = Run {
        dir: dir.join(format!("n{n}")),
        n,
        blocks,
        rounds: 1,
        table: Table::default(),
        traced: BTreeMap::new(),
    };
    let (image, seeded) = notes::seed(&mut run, &placed.root)?;
    let base = notes::held(&run, &placed.root, &image, &seeded, 0)?;
    let mut freed = Vec::new();
    for count in [notes, 10 * notes] {
        let kept = notes::held(&run, &placed.root, &image, &seeded, count)?;
        let per = |bytes: i64, at: i64| (bytes - at) as f64 / count as f64;
        let mut json = String::new();
        for ((name, bytes), (_, at)) in kept.parts.iter().zip(&base.parts) {
            write!(
                json,
                "{}\"{name}\":{:.0}",
                if json.is_empty() { "" } else { "," },
                per(*bytes, *at)
            )
            .ok();
        }
        println!(
            "held {{\"notes\":{count},\"live\":{:.0},\"freed\":{:.0},\"parts\":{{{json}}}}}",
            per(kept.live, base.live),
            per(kept.freed(), base.freed()),
        );
        freed.push(per(kept.freed(), base.freed()));
    }
    let [small, large] = freed[..] else {
        return Err("a held count went unmeasured".to_owned());
    };
    let held = large <= 2.0 * small.max(1.0);
    println!(
        "{}",
        super::gate(
            "H7",
            "held notes: the core's share",
            "live bytes a note",
            (notes as u64, 10 * notes as u64),
            (small.round(), large.round()),
            "<= 2x",
            held
        )
    );
    if held {
        Ok(())
    } else {
        Err("the core's bytes a held note grew past twice".to_owned())
    }
}

/// `--trace`: the session at `n` documents on the kernel and then through the C ABI, unsampled,
/// each keystroke's hops timed (`floor/trace.rs`).
fn traced(pack: &str, dir: &Path, n: u64, blocks: u64, rounds: usize) -> Result<(), String> {
    std::fs::remove_dir_all(dir).ok();
    std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    let placed = super::device::place(pack, &dir.join("pack"))?;
    trace::enable();
    let mut run = Run {
        dir: dir.join(format!("n{n}")),
        n,
        blocks,
        rounds,
        table: Table::default(),
        traced: BTreeMap::new(),
    };
    let (image, seeded) = notes::seed(&mut run, &placed.root)?;
    notes::session(&mut run, &placed.root, &image, &seeded, &|store| {
        kernel::Driver::open(store).map(|(driver, sample)| {
            let device: Box<dyn Device> = Box::new(driver);
            (device, sample)
        })
    })?;
    let kernel = std::mem::take(&mut run.traced);
    notes::session(&mut run, &placed.root, &image, &seeded, &|store| {
        host::Hosted::open(store).map(|(hosted, sample)| {
            let device: Box<dyn Device> = Box::new(hosted);
            (device, sample)
        })
    })?;
    let mut text = format!("\n## Traced keystrokes, n = {n}, {rounds} rounds\n");
    text.push_str(&host::threads());
    text.push_str(&trace::report("kernel", &kernel));
    text.push_str(&trace::report("host (C ABI)", &run.traced));
    println!("{text}");
    Ok(())
}

/// The host crate's share: each operation's median through the C ABI less the kernel's.
fn overhead(
    (n, m): (u64, u64),
    (small, large): (&Table, &Table),
    (small_host, large_host): (&Table, &Table),
) {
    let mut text = "\n## Host crate overhead (C ABI median less kernel median, to the event)\n\n| operation | n | kernel ms | host ms | overhead ms | host allocs | kernel allocs |\n|---|---|---|---|---|---|---|\n".to_owned();
    for (at, operation) in OPERATIONS.iter().enumerate() {
        for (size, kernel, host) in [(n, small, small_host), (m, large, large_host)] {
            let (Some(kernel), Some(host)) = (kernel.rows.get(&(at + 1)), host.rows.get(&(at + 1)))
            else {
                continue;
            };
            let (kernel, host) = (Row::of(kernel), Row::of(host));
            writeln!(
                text,
                "| {operation} | {size} | {:.3} | {:.3} | {:.3} | {} | {} |",
                kernel.median,
                host.median,
                host.median - kernel.median,
                host.blocks,
                kernel.blocks
            )
            .ok();
        }
    }
    println!("{text}");
}
