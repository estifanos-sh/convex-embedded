//! `floor <pack> [dir]`: what a native host's process is charged for one store, stage by stage,
//! the core driven as a host's core thread drives it: the core opened over a fresh store, the pack
//! installed (verified and the schema set up), its replication started against a deployment that
//! never answers, a first query (the engine made, the shim and the application evaluated) and
//! mutation, 1,000 rows written, then
//! 50 local watches held. Each stage prints the kernel's `phys_footprint` and its peak, as
//! `/usr/bin/footprint` reads them (the ledger jetsam kills on, iOS's as macOS arm64's), the
//! counting allocator's live Rust bytes and blocks, and QuickJS's own count of its runtime
//! (`JS_ComputeMemoryUsage`). With `FLOOR_JSON=<dir>` each stage's region breakdown
//! (`footprint -j -w`) is written there; with `FLOOR_PAUSE=<stage>,...` the run waits for a line on
//! stdin after those stages, for `heap` or `vmmap` to read the process. Each stage also prints the
//! instructions the process retired since the last (`proc_pid_rusage`) and the Rust allocations
//! each named phase of the core made in it. The install is a first placement over a fresh store;
//! with `FLOOR_RETURNING` set the run reopens the store `dir` already holds, a returning launch of a
//! pack whose engine opened there before. Reported, never gated.

use std::path::Path;
use std::process::{Command, ExitCode};

use binding::{CallKind, CoreInput};
use value::{Object, Value};

use super::device::{Driven, place, remote_options, request};
use crate::HEAP;
use bench_trace::phases;

const ROWS: u32 = 1_000;
const WATCHES: u32 = 50;

#[expect(
    clippy::cast_precision_loss,
    reason = "a process's bytes stay far below 2^52, where an f64 is exact"
)]
fn mib(bytes: i64) -> f64 {
    bytes as f64 / 1_048_576.0
}

#[expect(
    clippy::cast_precision_loss,
    reason = "a process's instructions stay far below 2^52, where an f64 is exact"
)]
fn millions(count: u64) -> f64 {
    count as f64 / 1e6
}

struct Stages {
    json: Option<String>,
    last: i64,
    instructions: u64,
}

/// The instructions this process has retired.
fn instructions() -> u64 {
    let mut info = std::mem::MaybeUninit::<libc::rusage_info_v4>::zeroed();
    // SAFETY: `info` is a `rusage_info_v4`, the record `RUSAGE_INFO_V4` asks the kernel to fill.
    let read = unsafe {
        libc::proc_pid_rusage(
            libc::getpid(),
            libc::RUSAGE_INFO_V4,
            info.as_mut_ptr().cast(),
        )
    };
    if read != 0 {
        return 0;
    }
    // SAFETY: the kernel filled the record.
    unsafe { info.assume_init() }.ri_instructions
}

impl Stages {
    fn mark(&mut self, stage: &str, core: Option<&kernel::Core>) -> Result<(), String> {
        let pid = std::process::id().to_string();
        if let Some(dir) = &self.json {
            let file = format!("{dir}/{stage}.footprint.json");
            Command::new("/usr/bin/footprint")
                .args(["-j", &file, "-w", &pid])
                .output()
                .map_err(|error| error.to_string())?;
        }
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
        let footprint = field("phys_footprint:");
        let peak = field("phys_footprint_peak:");
        let rust = HEAP.process();
        let script = core.and_then(kernel::Core::script_memory);
        let quickjs = script.map_or_else(String::new, |memory| {
            format!(
                "  quickjs {} B in {} blocks: functions {} {:5.2} bytecode {:5.2} pc2line {:5.2} objects {} {:5.2} properties {:5.2} shapes {:5.2} atoms {} {:5.2} strings {} {:5.2} arrays {} binary {:5.2}",
                memory.malloc_size,
                memory.malloc_count,
                memory.js_func_count,
                mib(memory.js_func_size),
                mib(memory.js_func_code_size),
                mib(memory.js_func_pc2line_size),
                memory.obj_count,
                mib(memory.obj_size),
                mib(memory.prop_size),
                mib(memory.shape_size),
                memory.atom_count,
                mib(memory.atom_size),
                memory.str_count,
                mib(memory.str_size),
                memory.array_count,
                mib(memory.binary_object_size),
            )
        });
        println!(
            "floor {stage:<10} footprint {:7.2} MiB (+{:6.2}) peak {:7.2}  rust live {:6.2} MiB in {} blocks, peak {:6.2}, allocated {:9.2}{quickjs}",
            mib(footprint),
            mib(footprint - self.last),
            mib(peak),
            mib(rust.live),
            rust.blocks,
            mib(i64::try_from(rust.peak).unwrap_or(i64::MAX)),
            mib(i64::try_from(rust.allocated).unwrap_or(i64::MAX)),
        );
        self.last = footprint;
        let retired = instructions();
        println!(
            "floor {stage:<10} instructions {:.3} M",
            millions(retired - self.instructions)
        );
        self.instructions = instructions();
        for (label, [entries, blocks, bytes]) in phases::take() {
            println!(
                "floor {stage:<10}   phase {label:<24} entered {entries:>6} blocks {blocks:>8} allocated {:8.3} MiB",
                mib(i64::try_from(bytes).unwrap_or(i64::MAX))
            );
        }
        if std::env::var("FLOOR_PAUSE").is_ok_and(|at| at.split(',').any(|at| at == stage)) {
            eprintln!("paused at {stage}: pid {pid}");
            let mut line = String::new();
            std::io::stdin().read_line(&mut line).ok();
        }
        Ok(())
    }
}

fn object(fields: Vec<(&str, Value)>) -> Value {
    let mut object = Object::new();
    for (name, value) in fields {
        object.insert(name, value);
    }
    Value::Object(object)
}

fn floor(pack: &str, dir: &Path) -> Result<(), String> {
    if std::env::var_os("FLOOR_RETURNING").is_none() {
        std::fs::remove_dir_all(dir).ok();
    }
    std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    bench_trace::phased();
    let mut stages = Stages {
        json: std::env::var("FLOOR_JSON").ok(),
        last: 0,
        instructions: instructions(),
    };
    if let Some(json) = &stages.json {
        std::fs::create_dir_all(json).map_err(|error| error.to_string())?;
    }
    let placed = place(pack, &dir.join("pack"))?;
    let options = remote_options(&placed.root)?;
    let db = dir.join("device.db").to_string_lossy().into_owned();
    stages.mark("before", None)?;
    let mut driven = Driven::after(&db, false, 7, 1)?;
    stages.mark("open", Some(&driven.core))?;
    if let Some(failure) = driven.install(placed.root, None, Vec::new())? {
        return Err(format!("install: {}", failure.message));
    }
    stages.mark("install", Some(&driven.core))?;
    let call = driven.next_call();
    driven.drive(vec![
        CoreInput::Jobs { local: true },
        CoreInput::Start { call, options },
    ])?;
    stages.mark("start", Some(&driven.core))?;
    driven.call(
        CallKind::Query,
        "cards:page",
        &object(vec![("limit", Value::Float64(10.0))]),
    )?;
    stages.mark("query", Some(&driven.core))?;
    driven.call(
        CallKind::Mutation,
        "cards:seed",
        &object(vec![("n", Value::Float64(0.0))]),
    )?;
    stages.mark("mutation", Some(&driven.core))?;
    for n in 1..ROWS {
        driven.call(
            CallKind::Mutation,
            "cards:seed",
            &object(vec![("n", Value::Float64(f64::from(n)))]),
        )?;
    }
    stages.mark("rows", Some(&driven.core))?;
    let first = driven.next_call() + 1_000;
    driven.drive(
        (0..WATCHES)
            .map(|at| CoreInput::Watch {
                watch: first + at,
                provider: 0,
                request: request(
                    CallKind::Query,
                    "cards:one",
                    &object(vec![("n", Value::Float64(f64::from(at * 7)))]),
                ),
                hosted: false,
            })
            .collect(),
    )?;
    stages.mark("watches", Some(&driven.core))?;
    let call = driven.next_call();
    driven.drive(vec![CoreInput::Close { call }])?;
    drop(driven);
    stages.mark("closed", None)
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let Some(pack) = args.first() else {
        eprintln!("usage: bench-core scale floor <pack> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(1).map_or_else(
        || std::env::temp_dir().join("floor"),
        std::path::PathBuf::from,
    );
    match floor(pack, &dir) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("floor: {error}");
            ExitCode::FAILURE
        }
    }
}
