//! `--trace`: every hop of a keystroke, timestamped on the thread it happens on. The bench marks
//! its own hops (encoding the inputs, `cem_give` entering and returning, a turn received, read
//! and played, `cem_frame` entering and returning); the core thread is seen where the platform
//! sees it, at the performer's entry and exit, and where it is not, at its first allocation after
//! the performer returned: the pass its inbox woke (`Runner::receive` extends the turn's inputs
//! before anything else). The kernel's path marks each `Core::run` and the host's split of its
//! reply (`host::Turn`), done again on a copy. Marks are atomics in a fixed table, so marking
//! never allocates.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::Instant;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(super) enum Hop {
    Begin = 1,
    Encoded,
    Given,
    Woke,
    PerformIn,
    PerformOut,
    AppIn,
    AppOut,
    Received,
    Read,
    Event,
    Played,
    Frame,
    Framed,
    RunIn,
    RunOut,
    Split,
}

impl Hop {
    const ALL: [Self; 17] = [
        Self::Begin,
        Self::Encoded,
        Self::Given,
        Self::Woke,
        Self::PerformIn,
        Self::PerformOut,
        Self::AppIn,
        Self::AppOut,
        Self::Received,
        Self::Read,
        Self::Event,
        Self::Played,
        Self::Frame,
        Self::Framed,
        Self::RunIn,
        Self::RunOut,
        Self::Split,
    ];

    const fn name(self) -> &'static str {
        match self {
            Self::Begin => "bench: run begins",
            Self::Encoded => "bench: inputs encoded, cem_give enters",
            Self::Given => "bench: cem_give returns (decoded, inbox pushed)",
            Self::Woke => "core: pass starts (first allocation after wake)",
            Self::PerformIn => "core: performer `perform` entered",
            Self::PerformOut => "core: performer `perform` returned",
            Self::AppIn => "core: performer `app` entered",
            Self::AppOut => "core: performer `app` returned",
            Self::Received => "bench: turn received (caller woke)",
            Self::Read => "bench: turn decoded",
            Self::Event => "bench: the awaited events all seen",
            Self::Played => "bench: deployment played",
            Self::Frame => "bench: cem_frame enters",
            Self::Framed => "bench: cem_frame returns (core took it)",
            Self::RunIn => "kernel: Core::run enters",
            Self::RunOut => "kernel: Core::run returns",
            Self::Split => "kernel: host::Turn read and split (copy)",
        }
    }
}

const SLOTS: usize = 1 << 14;
static AT: [AtomicU64; SLOTS] = [const { AtomicU64::new(0) }; SLOTS];
static WHAT: [AtomicU64; SLOTS] = [const { AtomicU64::new(0) }; SLOTS];
/// At a turn's start and end: the process's instructions retired and cycles, and the marking
/// thread's CPU time, in nanoseconds. Only one thread runs a turn while the other waits on it,
/// so the process's counters are that turn's.
static INSTRUCTIONS: [AtomicU64; SLOTS] = [const { AtomicU64::new(0) }; SLOTS];
static CYCLES: [AtomicU64; SLOTS] = [const { AtomicU64::new(0) }; SLOTS];
static CPU: [AtomicU64; SLOTS] = [const { AtomicU64::new(0) }; SLOTS];
static NEXT: AtomicUsize = AtomicUsize::new(0);
static ON: AtomicBool = AtomicBool::new(false);
static ARMED: AtomicBool = AtomicBool::new(false);
static ORIGIN: OnceLock<Instant> = OnceLock::new();

thread_local! {
    /// On the core thread, between the performer's return and the next allocation.
    static WAITING: Cell<bool> = const { Cell::new(false) };
}

/// Turns tracing on for the whole run: `measured` arms it around each traced operation.
pub(super) fn enable() {
    ORIGIN.get_or_init(Instant::now);
    ON.store(true, Ordering::Relaxed);
}

pub(super) fn enabled() -> bool {
    ON.load(Ordering::Relaxed)
}

pub(super) fn mark(hop: Hop, value: u32) {
    marked(hop, value);
}

fn marked(hop: Hop, value: u32) -> Option<usize> {
    if !ARMED.load(Ordering::Relaxed) {
        return None;
    }
    let origin = ORIGIN.get()?;
    let at = u64::try_from(origin.elapsed().as_nanos()).unwrap_or(u64::MAX);
    let slot = NEXT.fetch_add(1, Ordering::Relaxed);
    if slot >= SLOTS {
        return None;
    }
    AT[slot].store(at, Ordering::Relaxed);
    WHAT[slot].store(((hop as u64) << 32) | u64::from(value), Ordering::Release);
    Some(slot)
}

/// Marks a turn's start or end with the counters beside it.
pub(super) fn counted(hop: Hop, value: u32) {
    let Some(slot) = marked(hop, value) else {
        return;
    };
    // SAFETY: an all-zero `rusage_info_v4` is valid, and `proc_pid_rusage` writes one in place;
    // `clock_gettime` writes the `timespec` it is handed. Neither allocates.
    let (usage, cpu) = unsafe {
        let mut usage: libc::rusage_info_v4 = std::mem::zeroed();
        libc::proc_pid_rusage(
            libc::getpid(),
            libc::RUSAGE_INFO_V4,
            (&raw mut usage).cast(),
        );
        let mut time: libc::timespec = std::mem::zeroed();
        libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &raw mut time);
        (usage, time)
    };
    INSTRUCTIONS[slot].store(usage.ri_instructions, Ordering::Relaxed);
    CYCLES[slot].store(usage.ri_cycles, Ordering::Relaxed);
    CPU[slot].store(
        u64::try_from(cpu.tv_sec).unwrap_or(0) * 1_000_000_000
            + u64::try_from(cpu.tv_nsec).unwrap_or(0),
        Ordering::Relaxed,
    );
}

/// The performer was entered on the core thread: no pass starts until it returns.
pub(super) fn handing(hop: Hop, len: usize) {
    WAITING.with(|waiting| waiting.set(false));
    counted(hop, u32::try_from(len).unwrap_or(u32::MAX));
}

/// The performer returned to the core thread: its next allocation starts a pass.
pub(super) fn handed(hop: Hop) {
    mark(hop, 0);
    WAITING.with(|waiting| waiting.set(true));
}

/// The allocator's hook: the first allocation of the core thread after its performer returned.
pub(crate) fn allocated() {
    if ARMED.load(Ordering::Relaxed) && WAITING.with(Cell::get) {
        WAITING.with(|waiting| waiting.set(false));
        counted(Hop::Woke, 0);
    }
}

/// One traced run's marks, in time order, in nanoseconds from its `Begin`, each with its
/// counters when it has them.
pub(super) type Marks = Vec<(u64, Hop, u32, Counters)>;

/// Instructions retired, cycles, and the thread's CPU nanoseconds.
#[derive(Clone, Copy, Default)]
pub(super) struct Counters {
    instructions: u64,
    cycles: u64,
    cpu: u64,
}

pub(super) fn arm() {
    NEXT.store(0, Ordering::Relaxed);
    ARMED.store(true, Ordering::Relaxed);
    mark(Hop::Begin, 0);
}

pub(super) fn disarm() -> Marks {
    ARMED.store(false, Ordering::Relaxed);
    let count = NEXT.load(Ordering::Relaxed).min(SLOTS);
    let mut marks: Marks = (0..count)
        .filter_map(|slot| {
            let what = WHAT[slot].load(Ordering::Acquire);
            let hop = Hop::ALL
                .iter()
                .copied()
                .find(|hop| *hop as u64 == what >> 32)?;
            Some((
                AT[slot].load(Ordering::Relaxed),
                hop,
                u32::try_from(what & 0xffff_ffff).unwrap_or(0),
                Counters {
                    instructions: INSTRUCTIONS[slot].swap(0, Ordering::Relaxed),
                    cycles: CYCLES[slot].swap(0, Ordering::Relaxed),
                    cpu: CPU[slot].swap(0, Ordering::Relaxed),
                },
            ))
        })
        .collect();
    marks.sort_by_key(|(at, hop, _, _)| (*at, *hop));
    let begin = marks.first().map_or_default(|(at, _, _, _)| *at);
    for (at, _, _, _) in &mut marks {
        *at -= begin;
    }
    marks
}

#[expect(
    clippy::cast_precision_loss,
    reason = "nanoseconds printed as microseconds"
)]
fn micros(nanos: u64) -> f64 {
    nanos as f64 / 1_000.0
}

fn median(values: &mut [u64]) -> u64 {
    values.sort_unstable();
    values.get(values.len() / 2).copied().unwrap_or(0)
}

/// Each operation's runs, as one timeline: the runs whose hops came in the order most of them
/// did, each hop at its median offset and the median of its step from the hop before it.
pub(super) fn report(path: &str, traced: &BTreeMap<String, Vec<Marks>>) -> String {
    let mut text = String::new();
    for (operation, runs) in traced {
        let mut shapes: BTreeMap<Vec<Hop>, Vec<&Marks>> = BTreeMap::new();
        for run in runs {
            shapes
                .entry(run.iter().map(|(_, hop, _, _)| *hop).collect())
                .or_default()
                .push(run);
        }
        let Some((shape, modal)) = shapes.iter().max_by_key(|(_, runs)| runs.len()) else {
            continue;
        };
        writeln!(
            text,
            "\n### {path}: {operation} ({} of {} runs share this order; {} orders)\n\n| # | hop | value | at µs (median) | step µs (median) | step µs (min) |\n|---|---|---|---|---|---|",
            modal.len(),
            runs.len(),
            shapes.len()
        )
        .ok();
        for (at, hop) in shape.iter().enumerate() {
            let mut offsets: Vec<u64> = modal.iter().map(|run| run[at].0).collect();
            let mut steps: Vec<u64> = modal
                .iter()
                .map(|run| run[at].0 - at.checked_sub(1).map_or(run[at].0, |before| run[before].0))
                .collect();
            let mut values: Vec<u64> = modal.iter().map(|run| u64::from(run[at].2)).collect();
            let least = steps.iter().copied().min().unwrap_or(0);
            writeln!(
                text,
                "| {at} | {} | {} | {:.1} | {:.1} | {:.1} |",
                hop.name(),
                median(&mut values),
                micros(median(&mut offsets)),
                micros(median(&mut steps)),
                micros(least)
            )
            .ok();
        }
        text.push_str(&costs(modal));
        for (other, runs) in &shapes {
            if other == shape {
                continue;
            }
            let names: Vec<String> = other.iter().map(|hop| format!("{hop:?}")).collect();
            writeln!(
                text,
                "\nother order ({} runs): {}",
                runs.len(),
                names.join(" > ")
            )
            .ok();
        }
    }
    text
}

/// Each turn's cost in the runs `modal` holds: from a turn's start (`RunIn`, or the core's pass
/// starting) to its end (`RunOut`, or the performer entered first after it).
#[expect(clippy::cast_precision_loss, reason = "counts printed as ratios")]
fn costs(modal: &[&Marks]) -> String {
    let mut turns: Vec<[Vec<u64>; 4]> = Vec::new();
    for run in modal {
        let mut start = None;
        let mut turn = 0;
        for (at, hop, _, counters) in *run {
            match hop {
                Hop::RunIn | Hop::Woke => start = Some((*at, *counters)),
                Hop::RunOut | Hop::PerformIn | Hop::AppIn => {
                    let Some((began, from)) = start.take() else {
                        continue;
                    };
                    if turns.len() <= turn {
                        turns.push(Default::default());
                    }
                    let [wall, instructions, cycles, cpu] = &mut turns[turn];
                    wall.push(at - began);
                    instructions.push(counters.instructions.saturating_sub(from.instructions));
                    cycles.push(counters.cycles.saturating_sub(from.cycles));
                    cpu.push(counters.cpu.saturating_sub(from.cpu));
                    turn += 1;
                }
                _ => {}
            }
        }
    }
    let mut text = "\n| turn | wall µs | thread CPU µs | instructions (M) | cycles (M) | GHz (cycles / wall) | IPC |\n|---|---|---|---|---|---|---|\n".to_owned();
    for (at, [wall, instructions, cycles, cpu]) in turns.iter_mut().enumerate() {
        let (wall, instructions, cycles, cpu) = (
            median(wall),
            median(instructions),
            median(cycles),
            median(cpu),
        );
        writeln!(
            text,
            "| {} | {:.1} | {:.1} | {:.2} | {:.2} | {:.2} | {:.2} |",
            at + 1,
            micros(wall),
            micros(cpu),
            instructions as f64 / 1e6,
            cycles as f64 / 1e6,
            cycles as f64 / wall.max(1) as f64,
            instructions as f64 / cycles.max(1) as f64
        )
        .ok();
    }
    text
}
