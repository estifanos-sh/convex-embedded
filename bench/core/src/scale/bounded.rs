//! `bounded <pack> [dir]`: whether a native host's resident memory is bounded by what the
//! application watches rather than by what its store holds. Each shape runs in a fresh process of
//! this binary (`bounded <pack> <dir> <stored> <watches>`), since an allocator keeps the pages a
//! peak reached: the core opened over a fresh store and the pack installed, `stored` rows of 100
//! bytes written 1,000 to a mutation, `watches` cards written one to a mutation, then a watch held
//! over each card, and the store's maintenance run until it idles. It prints the process's
//! `phys_footprint` and peak, the counting allocator's live Rust bytes, what the engine holds
//! (memtables and their sorted runs as filled and as made, the values they hold, cached blocks,
//! segment tables), QuickJS's own count and the bytes every malloc zone holds in use: the
//! footprint past that is pages the allocator keeps dirty after their blocks were freed. With `BOUNDED_UNCACHE` set it also prints
//! the footprint before and after the engine drops its cached blocks, and with `BOUNDED_REGIONS`
//! the footprint's regions. The gate reads what the allocators hold from the system, counted: the
//! turn's and QuickJS's regions' mapped bytes and the bytes every malloc zone holds in use. It is red
//! when that at 100,000 stored rows passes 1.6 times that at 1,000 under the same 10 watches. The
//! footprint is printed beside it and not gated: it moves by whole pages between runs of one binary,
//! with libmalloc's magazine (chosen by the CPU the thread ran on) and with the page-table pages the
//! address space's random layout takes. A single shape takes the rows a mutation writes and each
//! row's bytes as a fifth and sixth argument, and prints after its writes what they and their last
//! `WINDOW` mutations allocated and fetched from segments, and what the regions then hold.

use std::path::Path;
use std::process::{Command, ExitCode};

use binding::{CallKind, CoreInput};
use value::{Object, Value};

use super::Listed;
use super::device::{Driven, Host, place, remote_options, request};
use crate::HEAP;

/// The shapes measured, as stored rows and watches: the stored sweep under 10 watches, then the
/// watch sweep over 1,000 stored rows.
const SHAPES: [(u32, u32); 5] = [
    (1_000, 10),
    (10_000, 10),
    (100_000, 10),
    (1_000, 100),
    (1_000, 1_000),
];
const BATCH: u32 = 1_000;
/// The last mutations of a shape whose allocations and segment fetches `inserts` reads.
const WINDOW: u32 = 1_000;
/// The one-row mutations `inserts` writes, at the small end and ten times it.
const INSERTS: [u32; 2] = [2_000, 20_000];
const INSERTS_GATE: &str = "allocated a one-row insert, by stored rows";
const BYTES: f64 = 100.0;
const BOUND: f64 = 1.6;
const GATE: &str = "regions mapped and malloc in use, 10 watches, by stored rows";

fn object(fields: Vec<(&str, Value)>) -> Value {
    let mut object = Object::new();
    for (name, value) in fields {
        object.insert(name, value);
    }
    Value::Object(object)
}

/// The process's `phys_footprint` and its peak, as `/usr/bin/footprint` reads them.
#[cfg(target_vendor = "apple")]
fn footprint() -> Result<(i64, i64), String> {
    let pid = std::process::id().to_string();
    let out = Command::new("/usr/bin/footprint")
        .args(["--noCategories", "-f", "bytes", &pid])
        .output()
        .map_err(|error| error.to_string())?;
    let text = String::from_utf8_lossy(&out.stdout);
    let field = |name: &str| {
        text.lines()
            .find_map(|line| line.trim().strip_prefix(name))
            .and_then(|rest| rest.trim().trim_end_matches(" B").parse::<i64>().ok())
            .unwrap_or(-1)
    };
    Ok((field("phys_footprint:"), field("phys_footprint_peak:")))
}

/// The bytes every malloc zone holds in use, which counts QuickJS's allocations beside Rust's.
#[cfg(target_vendor = "apple")]
fn malloced() -> usize {
    #[repr(C)]
    #[derive(Default)]
    struct Statistics {
        blocks_in_use: u32,
        size_in_use: usize,
        max_size_in_use: usize,
        size_allocated: usize,
    }
    unsafe extern "C" {
        fn malloc_zone_statistics(zone: *mut std::ffi::c_void, stats: *mut Statistics);
    }
    let mut stats = Statistics::default();
    // SAFETY: a null zone sums every zone into `stats`, which outlives the call.
    unsafe { malloc_zone_statistics(std::ptr::null_mut(), &raw mut stats) };
    stats.size_in_use
}

/// The bytes glibc's malloc holds in use, its arenas' and its own mappings'.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn malloced() -> usize {
    #[repr(C)]
    struct Mallinfo2 {
        arena: usize,
        ordblks: usize,
        smblks: usize,
        hblks: usize,
        hblkhd: usize,
        usmblks: usize,
        fsmblks: usize,
        uordblks: usize,
        fordblks: usize,
        keepcost: usize,
    }
    unsafe extern "C" {
        fn mallinfo2() -> Mallinfo2;
    }
    // SAFETY: mallinfo2 takes nothing and returns its statistics by value.
    let info = unsafe { mallinfo2() };
    info.uordblks + info.hblkhd
}

#[cfg(not(any(target_vendor = "apple", all(target_os = "linux", target_env = "gnu"))))]
const fn malloced() -> usize {
    0
}

/// The process's resident set and its peak, as `/proc/self/status` states them.
#[cfg(not(target_vendor = "apple"))]
fn footprint() -> Result<(i64, i64), String> {
    let status = std::fs::read_to_string("/proc/self/status").map_err(|error| error.to_string())?;
    let field = |name: &str| {
        status
            .lines()
            .find_map(|line| line.strip_prefix(name))
            .and_then(|rest| rest.trim().trim_end_matches(" kB").parse::<i64>().ok())
            .map_or(-1, |kib| kib.saturating_mul(1024))
    };
    Ok((field("VmRSS:"), field("VmHWM:")))
}

/// `stored` rows of `bytes` written `batch` to a mutation: prints what the writes and their last
/// `WINDOW` mutations allocated and fetched from segments, and what the regions then hold.
fn writes(driven: &mut Driven, stored: u32, (batch, bytes): (u32, f64)) -> Result<(), String> {
    let churn = HEAP.process();
    let mutations = stored.div_ceil(batch);
    let mut window = (churn, storage::FILES.read()[2].fetched);
    for at in 0..mutations {
        if at + WINDOW == mutations {
            window = (HEAP.process(), storage::FILES.read()[2].fetched);
        }
        driven.call(
            CallKind::Mutation,
            "ceilings:fill",
            &object(vec![
                ("run", Value::String("bounded".into())),
                ("rows", Value::Float64(f64::from(batch))),
                ("bytes", Value::Float64(bytes)),
                ("last", Value::Float64(bytes)),
                ("dry", Value::Boolean(false)),
            ]),
        )?;
    }
    let churned = HEAP.process();
    let fetched = storage::FILES.read()[2].fetched - window.1;
    let (footprint, peak) = footprint()?;
    let turn = value::region::Turn::held();
    let script = driven.core.script_held().unwrap_or_default();
    println!(
        "written {stored} rows {batch} a mutation: footprint {footprint} peak {peak} rust {} allocated {} blocks {} turn-mapped {} turn-lent {} script-mapped {} script-lent {} malloc {} window-allocated {} window-fetched {fetched}",
        churned.live,
        churned.allocated - churn.allocated,
        churned.blocks - churn.blocks,
        turn.mapped,
        turn.lent,
        script.mapped,
        script.lent,
        malloced(),
        churned.allocated - window.0.allocated,
    );
    Ok(())
}

/// One shape, in this process: prints its `bounded` line.
fn shape(
    pack: &str,
    dir: &Path,
    stored: u32,
    watches: u32,
    (batch, bytes): (u32, f64),
) -> Result<(), String> {
    std::fs::remove_dir_all(dir).ok();
    std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    let placed = place(pack, &dir.join("pack"))?;
    let options = remote_options(&placed.root)?;
    let db = dir.join("device.db").to_string_lossy().into_owned();
    let mut driven = Driven::after(Host::default(), &db, false, 7, 1)?;
    if let Some(failure) = driven.install(placed.root, None, Vec::new())? {
        return Err(format!("install: {}", failure.message));
    }
    let call = driven.next_call();
    driven.drive(vec![
        CoreInput::Jobs { local: true },
        CoreInput::Start { call, options },
    ])?;
    let (_, before) = footprint()?;
    writes(&mut driven, stored, (batch, bytes))?;
    for n in 0..watches {
        driven.call(
            CallKind::Mutation,
            "cards:seed",
            &object(vec![("n", Value::Float64(f64::from(n)))]),
        )?;
    }
    let (_, written) = footprint()?;
    let first = driven.next_call() + 1_000;
    driven.drive(
        (0..watches)
            .map(|at| CoreInput::Watch {
                watch: first + at,
                provider: 0,
                request: request(
                    CallKind::Query,
                    "cards:one",
                    &object(vec![("n", Value::Float64(f64::from(at)))]),
                ),
                hosted: false,
            })
            .collect(),
    )?;
    let (resident, peak) = footprint()?;
    let malloc = malloced();
    let rust = HEAP.process();
    let [memtables, cache, tables, segments, values, sorted, made] = driven.core.store_memory();
    let quickjs = driven
        .core
        .script_memory()
        .map_or(0, |memory| memory.malloc_size);
    let turn = value::region::Turn::held();
    let script = driven.core.script_held().unwrap_or_default();
    let files = storage::FILES.read();
    let [_, _, segment, _, calls, kept] = files.map(|tally| (tally.bytes, tally.fetched));
    let outbox = (calls.0 + kept.0, calls.1 + kept.1);
    let logged = files[0].bytes;
    println!(
        "bounded {stored} {watches} written {} fetched {} logged {logged} outboxed {} footprint {resident} peak {peak} install-peak {before} write-peak {written} rust {} rust-peak {} memtables {memtables} values {values} sorted {sorted} made {made} cache {cache} tables {tables} segments {segments} quickjs {quickjs} malloc {malloc} turn-mapped {} turn-lent {} script-mapped {} script-lent {}",
        segment.0,
        segment.1,
        outbox.0,
        rust.live,
        rust.peak,
        turn.mapped,
        turn.lent,
        script.mapped,
        script.lent,
    );
    if std::env::var_os("BOUNDED_UNCACHE").is_some() {
        let (before, _) = footprint()?;
        let live = HEAP.process().live;
        driven.core.store_uncache();
        let (after, _) = footprint()?;
        eprintln!(
            "uncached: footprint {before} -> {after}, rust live {live} -> {}",
            HEAP.process().live
        );
    }
    if std::env::var_os("BOUNDED_REGIONS").is_some() {
        let pid = std::process::id().to_string();
        let out = Command::new("/usr/bin/footprint")
            .args(["-f", "bytes", &pid])
            .output()
            .map_err(|error| error.to_string())?;
        eprintln!("{}", String::from_utf8_lossy(&out.stdout));
    }
    let call = driven.next_call();
    driven.drive(vec![CoreInput::Close { call }])?;
    Ok(())
}

#[expect(
    clippy::cast_precision_loss,
    reason = "a process's bytes stay far below 2^52, where an f64 is exact"
)]
fn mib(bytes: i64) -> f64 {
    bytes as f64 / 1_048_576.0
}

/// Every shape, each in a fresh process: prints the table and the plateau gate.
fn shapes(pack: &str, dir: &Path) -> Result<bool, String> {
    let exe = std::env::current_exe().map_err(|error| error.to_string())?;
    let mut helds = Vec::new();
    for (stored, watches) in SHAPES {
        let out = Command::new(&exe)
            .args([
                "scale",
                "bounded",
                pack,
                &dir.join(format!("{stored}-{watches}")).to_string_lossy(),
                &stored.to_string(),
                &watches.to_string(),
            ])
            .output()
            .map_err(|error| error.to_string())?;
        let text = String::from_utf8_lossy(&out.stdout);
        let Some(line) = text.lines().find(|line| line.starts_with("bounded ")) else {
            return Err(format!(
                "{stored} rows, {watches} watches: {}",
                String::from_utf8_lossy(&out.stderr)
            ));
        };
        println!("{line}");
        let words: Vec<&str> = line.split(' ').collect();
        let read = |name: &str| {
            words
                .iter()
                .position(|word| *word == name)
                .and_then(|at| words.get(at + 1))
                .and_then(|word| word.parse::<i64>().ok())
                .unwrap_or(-1)
        };
        let held = read("turn-mapped") + read("script-mapped") + read("malloc");
        println!(
            "bounded {stored:>7} rows {watches:>5} watches: held {:6.2} MiB, footprint {:6.2}, peak {:6.2}, rust {:6.2} (peak {:6.2}), memtables {:5.2} (values {:5.2}, sorted runs {:5.2}, made {:5.2}), cache {:5.2}, tables {:5.2} in {} segments, quickjs {:5.2}, malloc in use {:6.2}, turn lent {:6.2}, past rust {:6.2}",
            mib(held),
            mib(read("footprint")),
            mib(read("peak")),
            mib(read("rust")),
            mib(read("rust-peak")),
            mib(read("memtables")),
            mib(read("values")),
            mib(read("sorted")),
            mib(read("made")),
            mib(read("cache")),
            mib(read("tables")),
            read("segments"),
            mib(read("quickjs")),
            mib(read("malloc")),
            mib(read("turn-lent")),
            mib(read("turn-lent") - read("rust")),
        );
        helds.push(((stored, watches), held));
    }
    let at = |shape: (u32, u32)| {
        helds
            .iter()
            .find(|(each, _)| *each == shape)
            .map_or(-1, |(_, held)| *held)
    };
    let (small, large) = (at((1_000, 10)), at((100_000, 10)));
    #[expect(
        clippy::cast_precision_loss,
        reason = "a process's bytes stay far below 2^52, where an f64 is exact"
    )]
    let growth = large as f64 / small as f64;
    if small <= 0 || large <= 0 {
        return Err(format!(
            "bounded: {GATE} was not measured: {small} and {large} bytes held"
        ));
    }
    let held = growth <= BOUND;
    let listed = Listed::find("bounded", GATE)?;
    let pass = match &listed {
        None => held,
        Some(row) if held => {
            println!(
                "bounded: {growth:.4}x is no longer red: delete its row (owner {}, listed at {}x) in bench/oracle/reds.json",
                row.owner, row.growth
            );
            false
        }
        Some(row) => growth <= row.growth,
    };
    let owner = listed
        .as_ref()
        .map(|row| format!("owner {}, listed at {}x", row.owner, row.growth));
    println!(
        "{}",
        bench_trace::listed(
            "bounded",
            GATE,
            "bytes",
            (1_000, 100_000),
            (small, large),
            "<= 1.6x",
            pass,
            owner.as_deref(),
        )
    );
    Ok(pass)
}

/// `inserts <pack> [dir]`: what one one-row insert allocates and fetches from segments over the
/// last `WINDOW` of `INSERTS` mutations, each count in a fresh process of this binary. An insert
/// costs what it touches times a logarithmic factor (principles.Cost), so the gate is red when its
/// allocation at ten times the stored rows passes twice that at the small end.
pub(crate) fn inserts(args: &[String]) -> ExitCode {
    let Some(pack) = args.first() else {
        eprintln!("usage: bench-core scale inserts <pack> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(1).map_or_else(
        || std::env::temp_dir().join("inserts"),
        std::path::PathBuf::from,
    );
    match inserted(pack, &dir) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("inserts: {error}");
            ExitCode::FAILURE
        }
    }
}

fn inserted(pack: &str, dir: &Path) -> Result<bool, String> {
    let exe = std::env::current_exe().map_err(|error| error.to_string())?;
    let mut each = Vec::new();
    for stored in INSERTS {
        let out = Command::new(&exe)
            .args([
                "scale",
                "bounded",
                pack,
                &dir.join(stored.to_string()).to_string_lossy(),
                &stored.to_string(),
                "0",
                "1",
            ])
            .output()
            .map_err(|error| error.to_string())?;
        let text = String::from_utf8_lossy(&out.stdout);
        let Some(line) = text.lines().find(|line| line.starts_with("written ")) else {
            return Err(format!(
                "{stored} inserts: {}",
                String::from_utf8_lossy(&out.stderr)
            ));
        };
        let words: Vec<&str> = line.split(' ').collect();
        let read = |name: &str| {
            words
                .iter()
                .position(|word| *word == name)
                .and_then(|at| words.get(at + 1))
                .and_then(|word| word.parse::<u64>().ok())
                .unwrap_or_default()
        };
        let window = u64::from(WINDOW.min(stored));
        let (allocated, fetched) = (
            read("window-allocated") / window,
            read("window-fetched") / window,
        );
        println!(
            "inserts {stored:>6} stored: {allocated} B allocated and {fetched} B of segments fetched an insert, over the last {window}"
        );
        each.push(allocated);
    }
    let [small, large] = [each[0], each[1]];
    let pass = small > 0 && large <= 2 * small;
    let listed = Listed::find("inserts", INSERTS_GATE)?;
    let owner = listed
        .as_ref()
        .map(|row| format!("owner {}, listed at {}x", row.owner, row.growth));
    let [n, m] = INSERTS.map(u64::from);
    println!(
        "{}",
        bench_trace::listed(
            "inserts",
            INSERTS_GATE,
            "bytes",
            (n, m),
            (small, large),
            "<= 2x",
            pass,
            owner.as_deref(),
        )
    );
    Ok(pass)
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let Some(pack) = args.first() else {
        eprintln!(
            "usage: bench-core scale bounded <pack> [dir] [stored watches [rows a mutation [bytes a row]]]"
        );
        return ExitCode::FAILURE;
    };
    let dir = args.get(1).map_or_else(
        || std::env::temp_dir().join("bounded"),
        std::path::PathBuf::from,
    );
    let one = match (args.get(2), args.get(3)) {
        (Some(stored), Some(watches)) => stored.parse().ok().zip(watches.parse().ok()),
        _ => None,
    };
    let batch = args
        .get(4)
        .and_then(|batch| batch.parse().ok())
        .unwrap_or(BATCH);
    let bytes = args
        .get(5)
        .and_then(|bytes| bytes.parse().ok())
        .unwrap_or(BYTES);
    let outcome = match one {
        Some((stored, watches)) => {
            shape(pack, &dir, stored, watches, (batch, bytes)).map(|()| true)
        }
        None => shapes(pack, &dir),
    };
    match outcome {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("bounded: {error}");
            ExitCode::FAILURE
        }
    }
}
