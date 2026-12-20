//! Unwritten fields, the gate, widened sweeps, seeded floors, lag and snapshots.

use serde_json::{Value as Json, json};

use super::{COUNTERS, DEEP, Fail, History, SWEEP, SWEPT, TREE};

#[expect(clippy::too_many_lines, reason = "every sweep of the gate")]
pub(super) fn gate(args: &[String]) -> Result<bool, Fail> {
    let (steps, writers) = args
        .split_first()
        .ok_or("usage: fold gate <steps> <writers>...")?;
    let steps: u64 = steps.parse()?;
    let mut agreed = true;
    for writers in writers {
        let writers: usize = writers.parse()?;
        for purged in [false, true] {
            let mut lines = Vec::new();
            for scale in [1, 10] {
                let seed = 7 + writers as u64;
                let mut history = History::new(seed, steps * scale, writers, false, purged);
                history.tree = DEEP;
                history.run(steps * scale);
                if purged {
                    agreed &= twin(&mut history, seed, steps * scale, writers);
                }
                let mut line = history.checks(10);
                agreed &= history.tally.failures.is_empty();
                if let Json::Object(fields) = &mut line {
                    fields.insert("steps".to_owned(), json!(steps * scale));
                    fields.insert("writers".to_owned(), json!(writers));
                }
                println!("{line}");
                lines.push(line);
            }
            let (grown, floored) = grown(
                &lines[0],
                &lines[1],
                &["apply", "resolve", "settle", "devices"],
            );
            println!(
                "{}",
                json!({ "writers": writers, "purged": purged, "grown": grown, "floored": floored })
            );
            agreed &= grown.is_empty();
            for (cycles, seeded) in [(false, false), (true, false), (false, true), (true, true)] {
                if purged && seeded {
                    continue;
                }
                let (mut failed, mut equal, mut stale) = (Vec::new(), 0, 0);
                let (mut reopened, mut apart) = (0, 0);
                let mut seeds = Vec::new();
                for seed in 1..=SWEPT {
                    let mut history = sweep(seed, writers, (purged, cycles, seeded), false, TREE);
                    history.checks(10);
                    agreed &= history.tally.failures.is_empty();
                    failed.extend(
                        history
                            .tally
                            .failures
                            .iter()
                            .map(|failure| format!("{seed}: {failure}")),
                    );
                    equal += history.tally.equal;
                    stale += history.tally.stale;
                    reopened += history.tally.reopened;
                    apart += history.tally.apart;
                    seeds.extend(history.seeds.iter().map(|at| {
                        json!({
                            "logged": at.logged,
                            "floored": at.floored,
                            "named": at.named,
                            "bytes": at.bytes,
                            "value": at.value,
                            "reads": at.reads,
                            "meets": at.meets,
                        })
                    }));
                }
                println!(
                    "{}",
                    json!({
                        "writers": writers,
                        "purged": purged,
                        "cycles": cycles,
                        "seeded": seeded,
                        "seeds": SWEPT,
                        "steps": SWEEP,
                        "failed": failed,
                        "rebuilt": { "equal": equal, "stale": stale },
                        "reopened": { "times": reopened, "apart": apart },
                        "snapshots": seeds,
                    })
                );
            }
            if !purged {
                let mut failed = Vec::new();
                for seed in 1..=SWEPT {
                    let mut history = grouping(seed, steps, writers, false, TREE);
                    history.checks(10);
                    agreed &= history.tally.failures.is_empty();
                    failed.extend(
                        history
                            .tally
                            .failures
                            .iter()
                            .map(|failure| format!("{seed}: {failure}")),
                    );
                }
                println!(
                    "{}",
                    json!({ "writers": writers, "grouped": true, "seeds": SWEPT, "steps": steps, "failed": failed })
                );
            }
        }
        if writers <= 3 {
            let failed = widened(writers);
            agreed &= failed.is_empty();
            println!(
                "{}",
                json!({ "writers": writers, "widened": WIDENED, "tree": DEEP, "grouped": [200, 300, 400], "cycles": SWEEP, "failed": failed })
            );
        }
    }
    Ok(agreed)
}

pub(super) const WIDENED: u64 = 300;

pub(super) fn widened(writers: usize) -> Vec<String> {
    let runs: Vec<(u64, Option<u64>)> = (1..=WIDENED)
        .flat_map(|seed| [Some(200), Some(300), Some(400), None].map(|steps| (seed, steps)))
        .collect();
    let threads = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    let chunk = runs.len().div_ceil(threads);
    std::thread::scope(|scope| {
        #[expect(
            clippy::needless_collect,
            reason = "every thread spawns before any joins"
        )]
        let handles: Vec<_> = runs
            .chunks(chunk)
            .map(|part| {
                scope.spawn(move || {
                    let mut failed = Vec::new();
                    for (seed, steps) in part {
                        let mut history = match steps {
                            Some(steps) => grouping(*seed, *steps, writers, false, DEEP),
                            None => sweep(*seed, writers, (false, true, false), false, DEEP),
                        };
                        history.checks(10);
                        let run = steps.map_or_else(
                            || format!("{seed} cycles"),
                            |steps| format!("{seed} grouped {steps}"),
                        );
                        failed.extend(
                            history
                                .tally
                                .failures
                                .iter()
                                .map(|failure| format!("{run}: {failure}")),
                        );
                    }
                    failed
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|handle| {
                handle
                    .join()
                    .unwrap_or_else(|_| vec!["a widened run panicked".to_owned()])
            })
            .collect()
    })
}

pub(super) fn sweep(
    seed: u64,
    writers: usize,
    (purged, cycles, seeded): (bool, bool, bool),
    traced: bool,
    tree: usize,
) -> History {
    let mut history = History::new(seed, SWEEP, writers, traced, purged);
    history.tree = tree;
    history.quiet = seed.is_multiple_of(2);
    history.cycles = cycles;
    history.seeded = seeded;
    history.paused = seeded && seed.is_multiple_of(3);
    history.reopens = !purged && !seeded && !seed.is_multiple_of(4);
    history.run(SWEEP);
    if seeded {
        let mut plain = History::new(seed, SWEEP, writers, false, false);
        plain.quiet = history.quiet;
        plain.cycles = cycles;
        plain.floors = true;
        plain.tree = tree;
        plain.paused = history.paused;
        plain.run(SWEEP);
        twinned(&mut plain, &mut history, writers);
    }
    history
}

pub(super) fn grouping(
    seed: u64,
    steps: u64,
    writers: usize,
    traced: bool,
    tree: usize,
) -> History {
    let mut history = History::new(seed, steps, writers, traced, false);
    history.grouped = true;
    history.tree = tree;
    history.cycles = seed.is_multiple_of(2);
    history.seeded = seed.is_multiple_of(3);
    history.run(steps);
    if history.seeded {
        let mut plain = History::new(seed, steps, writers, false, false);
        plain.grouped = true;
        plain.cycles = history.cycles;
        plain.floors = true;
        plain.tree = tree;
        plain.run(steps);
        twinned(&mut plain, &mut history, writers);
    }
    history
}

/// docs/spec/fields/merge.yaml, Purged
pub(super) fn twin(purged: &mut History, seed: u64, steps: u64, writers: usize) -> bool {
    let mut plain = History::new(seed, steps, writers, false, false);
    plain.tree = purged.tree;
    plain.run(steps);
    twinned(&mut plain, purged, writers)
}

pub(super) fn twinned(plain: &mut History, other: &mut History, writers: usize) -> bool {
    let rows = |history: &History| -> Vec<Vec<u8>> {
        history.log.iter().map(|entry| entry.row.encode()).collect()
    };
    let same = rows(plain) == rows(other)
        && (0..=writers).all(|fold| {
            plain.folds.value(fold, None).encode() == other.folds.value(fold, None).encode()
        });
    if !same {
        other.fail("a history parts from its twin".to_owned());
    }
    same
}

/// A log factor and a random history's spread stay under three times from n to 10n; a linear walk
/// grows tenfold.
/// docs/spec/fields/cost.yaml, Grown
pub(super) fn grown(small: &Json, large: &Json, groups: &[&str]) -> (Vec<String>, Vec<String>) {
    let (mut out, mut floored) = (Vec::new(), Vec::new());
    for group in groups {
        for name in COUNTERS {
            let at = |line: &Json| line[group][name].as_f64().unwrap_or(0.0);
            let (from, to) = (at(small), at(large));
            let line = format!("{group}.{name} {from} -> {to}");
            if to > 3.0 * from.max(1.0) {
                out.push(line);
            } else if to > 3.0 * from {
                floored.push(line);
            }
        }
    }
    (out, floored)
}
