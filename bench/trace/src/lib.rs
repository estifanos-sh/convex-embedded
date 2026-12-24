//! What every bench binary shares: the gate lines `packages/embedded/bench/run.ts` reads, the
//! counting allocator every measure reads, the store key, and the in-process device's fixtures.
#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a harness: its output is its report"
)]
#![expect(
    clippy::must_use_candidate,
    clippy::should_implement_trait,
    reason = "a harness's library: its callers are the bench binaries"
)]

pub mod fixture;
pub mod nested;

/// The listed reds (`packages/embedded/bench/oracle/reds.ts`) as one array: growth rows, the
/// twin's failure classes (rows naming a `class`), scale gates and the oracle's tapes.
pub const REDS: &str = include_str!(concat!(env!("OUT_DIR"), "/listed.json"));

/// The store key every store the bench opens is sealed under (docs/spec/storage/cipher.md, Key),
/// but the slot race's, which opens copies under keys of their own.
pub const KEY: [u8; 32] = [5; 32];

/// The counting allocator over the one a host installs (docs/spec/storage/arenas.md, Regions).
#[global_allocator]
pub static HEAP: heap::Heap<value::region::Regions> =
    heap::Heap::over(value::region::Regions::new());

pub use heap::phases;

/// Counts the work inside each named phase of the store, read with [`phases::take`]; the first use
/// of its thread's tables allocates, which the caller's measures never see.
pub fn phased() {
    lsm::counted::PHASES.get_or_init(|| (heap::phases::enter, heap::phases::leave));
    phases::enter("warmed");
    phases::leave();
    phases::clear();
}

use std::fmt::Display;
use std::path::PathBuf;
use std::process::ExitCode;

/// One gate's line, as `run.ts --race scale` reads it: `gate` and its JSON, the gate's audit
/// item (empty for a gate no audit item names: the row names it by its harness), name and unit, the sizes `n` and `m` it ran at (`10n`, or the larger size its own law
/// names), its count at each, the bound it is held to and whether it holds.
pub fn gate<T: Display>(
    item: impl Display,
    name: &str,
    unit: &str,
    sizes: (u64, u64),
    counts: (T, T),
    bound: &str,
    pass: bool,
) -> String {
    listed(item, name, unit, sizes, counts, bound, pass, None)
}

/// A [`gate`] line whose red the integrator listed: `listed` names the row's owner and the growth
/// it stood at, and `pass` says whether the count stands within that row.
#[expect(
    clippy::too_many_arguments,
    reason = "a gate line's fields, each named in the JSON it prints"
)]
pub fn listed<T: Display>(
    item: impl Display,
    name: &str,
    unit: &str,
    (n, m): (u64, u64),
    (at, at_m): (T, T),
    bound: &str,
    pass: bool,
    listed: Option<&str>,
) -> String {
    let text = |text: &str| serde_json::Value::String(text.to_owned());
    let listed = listed.map_or_else(String::new, |row| format!(",\"listed\":{}", text(row)));
    format!(
        "gate {{\"item\":{},\"gate\":{},\"unit\":{},\"n\":{n},\"m\":{m},\"at\":{at},\"atM\":{at_m},\"bound\":{},\"pass\":{pass}{listed}}}",
        text(&item.to_string()),
        text(name),
        text(unit),
        text(bound),
    )
}

/// A gate flat when its count at `10n` is at most twice its count at `n`; prints its line.
pub fn flat(item: impl Display, name: &str, unit: &str, n: u64, small: u64, large: u64) -> bool {
    let pass = large <= 2 * small.max(1);
    println!(
        "{}",
        gate(item, name, unit, (n, 10 * n), (small, large), "<= 2x", pass)
    );
    pass
}

/// A gate held to `ceiling` at either size, the ceiling a floor's 1.6x; prints its line.
pub fn within(
    item: impl Display,
    name: &str,
    unit: &str,
    n: u64,
    ceiling: u64,
    small: u64,
    large: u64,
) -> bool {
    let pass = small <= ceiling && large <= ceiling;
    println!(
        "{}",
        gate(
            item,
            name,
            unit,
            (n, 10 * n),
            (small, large),
            &format!("<= {ceiling}"),
            pass
        )
    );
    pass
}

/// A gate held to none at either size: a path that must not touch what it counts. Prints its
/// line.
pub fn none(item: impl Display, name: &str, unit: &str, n: u64, small: u64, large: u64) -> bool {
    let pass = small == 0 && large == 0;
    println!(
        "{}",
        gate(item, name, unit, (n, 10 * n), (small, large), "= 0", pass)
    );
    pass
}

/// A gate held to one at either size; prints its line.
pub fn one(item: impl Display, name: &str, unit: &str, n: u64, small: u64, large: u64) -> bool {
    let pass = small == 1 && large == 1;
    println!(
        "{}",
        gate(item, name, unit, (n, 10 * n), (small, large), "= 1", pass)
    );
    pass
}

/// A gate held to exactly `bound`, counted once; prints its line.
pub fn exact(item: impl Display, name: &str, unit: &str, count: u64, bound: u64) -> bool {
    let pass = count == bound;
    println!(
        "{}",
        gate(
            item,
            name,
            unit,
            (1, 1),
            (count, count),
            &format!("= {bound}"),
            pass
        )
    );
    pass
}

/// A gate linear when its count at `10n` is at most twenty times its count at `n`, for a path its
/// law costs by the value it is handed: a quadratic takes a hundred times. Prints its line.
pub fn linear(item: impl Display, name: &str, unit: &str, n: u64, small: u64, large: u64) -> bool {
    let pass = large <= 20 * small.max(1);
    println!(
        "{}",
        gate(
            item,
            name,
            unit,
            (n, 10 * n),
            (small, large),
            "<= 20x",
            pass
        )
    );
    pass
}

/// Runs a harness keeping its stores in `args`' second, or under the temporary directory.
pub fn stores(
    args: &[String],
    run: &dyn Fn(&std::path::Path) -> Result<(), storage::StorageError>,
) -> ExitCode {
    let dir = args.get(1).map_or_else(
        || std::env::temp_dir().join("device-harness"),
        PathBuf::from,
    );
    match run(&dir) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

pub fn lines(lines: Result<Vec<String>, String>) -> ExitCode {
    match lines {
        Ok(lines) => {
            for line in lines {
                println!("{line}");
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

/// A gate run's verdict as a store run answers it: a gate not held fails naming `what`.
pub fn verdict(
    held: Result<bool, storage::StorageError>,
    what: &str,
) -> Result<(), storage::StorageError> {
    if held? {
        Ok(())
    } else {
        Err(storage::StorageError::Invariant(what.to_owned()))
    }
}
