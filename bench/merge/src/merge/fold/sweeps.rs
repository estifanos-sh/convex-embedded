//! Unwritten fields, the gate, widened sweeps, seeded floors, lag and snapshots.

use sequence::fold::{Fold, Frontier, PENDING, Row, Work};
use sequence::{Kind, Values, Writer};
use serde_json::{Value as Json, json};
use value::Value;

use super::{
    COUNTERS, DEEP, Fail, Folds, History, Oracle, SWEEP, SWEPT, Seats, TREE, Trace, carried,
    cleared, crossed, crowded, cycled, deepest, dependents, enclosed, heldout, hex, inverted,
    nested, object, outnamed, plain, readings, restood, restored, retirings, schema, swept,
    tombstone, woken,
};

/// docs/spec/fields/kinds.yaml, Unwritten
#[expect(clippy::too_many_lines, reason = "one table of what reaches a field")]
pub(super) fn unwritten(out: Option<&String>) -> Result<bool, Fail> {
    const FOLDS: usize = 9;
    let text = |text: &str| {
        object(&[
            ("marks", Value::Array(Vec::new())),
            ("text", Value::String(text.to_owned())),
        ])
    };
    let table = [
        ("body", text("hi"), Some(text("")), text("hi!")),
        (
            "ids",
            Value::Array(vec![Value::String("a".to_owned())]),
            Some(Value::Array(Vec::new())),
            Value::Array(vec![
                Value::String("a".to_owned()),
                Value::String("b".to_owned()),
            ]),
        ),
        (
            "items",
            Value::Array(vec![object(&[("n", Value::Float64(2.0))])]),
            Some(Value::Array(Vec::new())),
            Value::Array(vec![
                object(&[("n", Value::Float64(2.0))]),
                object(&[("n", Value::Float64(5.0))]),
            ]),
        ),
        (
            "likes",
            Value::Float64(3.0),
            Some(Value::Float64(0.0)),
            Value::Float64(5.0),
        ),
        (
            "meta",
            object(&[("n", Value::Float64(2.0))]),
            Some(object(&[("n", Value::Float64(0.0))])),
            object(&[("n", Value::Float64(5.0))]),
        ),
        (
            "nodes",
            Value::Array(vec![object(&[])]),
            Some(Value::Array(Vec::new())),
            Value::Array(vec![object(&[]), object(&[])]),
        ),
        (
            "state",
            Value::String("s".to_owned()),
            None,
            Value::String("t".to_owned()),
        ),
        (
            "tags",
            Value::Array(vec![Value::String("x".to_owned())]),
            Some(Value::Array(Vec::new())),
            Value::Array(vec![
                Value::String("x".to_owned()),
                Value::String("y".to_owned()),
            ]),
        ),
    ];
    let mut folds = Folds {
        all: (0..table.len() * FOLDS)
            .map(|_| Fold::new(schema(), Fold::TOP))
            .collect(),
        trace: out.map(|_| Trace::default()),
        seats: Seats::default(),
        seated: false,
        reads: Work::default(),
        read: 0,
        oracle: Oracle::default(),
    };
    let writer = Writer::replica("fold unwritten");
    let note = |other: &str| ("note", Value::String(other.to_owned()));
    let mut agreed = true;
    for (at, (field, written, empty, more)) in table.iter().enumerate() {
        let (full, purged, dropped, replaced, fresh, wrote) = (
            at * FOLDS,
            at * FOLDS + 1,
            at * FOLDS + 2,
            at * FOLDS + 3,
            at * FOLDS + 4,
            at * FOLDS + 5,
        );
        let landed = |folds: &mut Folds,
                      fold: usize,
                      counter: u64,
                      value: &Value|
         -> Result<(Row, Frontier), Fail> {
            let frontier = folds.all[fold].frontier();
            let ops = folds
                .write(fold, &frontier, (&writer, counter, 100 * counter), value)
                .map_err(|_| "a table's write refused")?;
            let row = Row {
                writer,
                counter,
                stamp: counter,
                frontier,
                ops,
            };
            if !folds.settle(fold, &writer, counter, counter) {
                return Err("a table's row refused".into());
            }
            Ok((row, folds.all[fold].frontier()))
        };
        let holds = |value: &Value| Values::get(value, field).cloned();
        let nothing = holds(&folds.value(full, None)).is_none();
        let (first, unreached) = landed(&mut folds, full, 1, &object(&[note("x")]))?;
        let (second, reaching) = landed(
            &mut folds,
            full,
            2,
            &object(&[note("x"), (field, written.clone())]),
        )?;
        let mut fields = vec![note("x")];
        if let Some(empty) = empty {
            fields.push((field, empty.clone()));
        }
        let (third, emptying) = landed(&mut folds, full, 3, &object(&fields))?;
        let after = folds.value(full, None).encode();
        let before = holds(&folds.value(full, Some(&unreached))).is_none();
        let reached = holds(&folds.value(full, Some(&reaching))).is_some();
        let emptied = empty.as_ref().is_none_or(|empty| {
            holds(&folds.value(full, Some(&emptying)))
                .is_some_and(|held| held.encode() == empty.encode())
        });

        let mut applied = true;
        for row in [&first, &second, &third] {
            applied &= folds.apply(purged, row);
        }
        folds.purge(purged, &emptying);
        let survives = folds.value(purged, None).encode() == after
            && holds(&folds.value(purged, Some(&emptying))).is_some() == empty.is_some();

        let spare = Row {
            writer,
            counter: 2,
            stamp: PENDING,
            frontier: unreached.clone(),
            ops: second.ops.clone(),
        };
        let alone = {
            applied &= folds.apply(dropped, &first) && folds.hold(dropped, &spare);
            let held = holds(&folds.value(dropped, None)).is_some();
            let older = holds(&folds.value(dropped, Some(&unreached))).is_none();
            applied &= folds.remove(dropped, &writer, 2);
            held && older && holds(&folds.value(dropped, None)).is_none()
        };

        let other = Row {
            writer,
            counter: 2,
            stamp: PENDING,
            frontier: unreached.clone(),
            ops: Fold::new(schema(), Fold::TOP)
                .write(None, (&writer, 2), (&writer, 200), &object(&[note("y")]))
                .map_err(|error| format!("{error:?}"))?,
        };
        applied &= folds.apply(replaced, &first)
            && folds.hold(replaced, &spare)
            && folds.replace(replaced, &writer, 2, Some(&other))
            && folds.apply(fresh, &first)
            && folds.hold(fresh, &other);
        let swapped = folds.value(replaced, None).encode() == folds.value(fresh, None).encode()
            && folds.all[replaced].shape() == folds.all[fresh].shape()
            && holds(&folds.value(replaced, None)).is_none();

        let mut ops = Vec::new();
        let mut law = true;
        if let (Some(bare), Some(empty)) = (schema().field(field).and_then(Kind::empty), empty) {
            applied &= folds.apply(wrote, &first);
            let with = |value: &Value| object(&[note("x"), (field, value.clone())]);
            let omit = object(&[note("x")]);
            let steps: [(Value, Option<Value>); 11] = [
                (with(&bare), Some(bare.clone())),
                (with(&bare), Some(bare.clone())),
                (omit.clone(), None),
                (with(&bare), Some(bare.clone())),
                (with(written), Some(written.clone())),
                (with(empty), Some(empty.clone())),
                (with(written), Some(written.clone())),
                (omit.clone(), None),
                (omit.clone(), None),
                (with(&bare), Some(bare.clone())),
                (with(written), Some(written.clone())),
            ];
            for (step, (value, wanted)) in steps.iter().enumerate() {
                let (row, _) = landed(&mut folds, wrote, step as u64 + 2, value)?;
                ops.push(row.ops.len());
                let shown = folds.value(wrote, None);
                let held = holds(&shown).map(|held| plain(&held).encode());
                law &= held == wanted.as_ref().map(|wanted| plain(wanted).encode());
            }
            law &= holds(&folds.value(wrote, Some(&unreached))).is_none();
            law &= ops[0] == 1 && ops[1] == 0 && ops[2] == 1 && ops[3] == 1;
            law &= ops[7] >= 2 && ops[8] == 0 && ops[9] == 1;
            let (_, emptied) = landed(&mut folds, wrote, 13, &with(&bare))?;
            landed(&mut folds, wrote, 14, &omit)?;
            law &= holds(&folds.value(wrote, None)).is_none();
            let other = Writer::replica("fold unwritten concurrent");
            let concurrent = Row {
                writer: other,
                counter: 1,
                stamp: 1500,
                ops: folds
                    .write(wrote, &emptied, (&other, 1, 100), &with(written))
                    .map_err(|_| "a concurrent write refused")?,
                frontier: emptied,
            };
            applied &= folds.apply(wrote, &concurrent);
            law &= holds(&folds.value(wrote, None)).map(|held| plain(&held).encode())
                == Some(plain(written).encode());
        }
        let mut beside = true;
        if let Some(empty) = empty {
            let (omitted, cleared, reversed) = (at * FOLDS + 6, at * FOLDS + 7, at * FOLDS + 8);
            let with = |value: &Value| object(&[note("x"), (field, value.clone())]);
            let (first, after) = landed(&mut folds, omitted, 1, &with(written))?;
            applied &= folds.apply(cleared, &first) && folds.apply(reversed, &first);
            let other = Writer::replica("fold unwritten beside");
            let mut beneath = Fold::new(schema(), Fold::TOP);
            beneath
                .apply(&first)
                .map_err(|error| format!("{error:?}"))?;
            let theirs = Row {
                writer: other,
                counter: 1,
                stamp: 1500,
                ops: beneath
                    .write(Some(&after), (&other, 1), (&other, 100), &with(more))
                    .map_err(|error| format!("{error:?}"))?,
                frontier: after,
            };
            let (omit, _) = landed(&mut folds, omitted, 2, &object(&[note("x")]))?;
            landed(&mut folds, cleared, 2, &with(empty))?;
            applied &= folds.apply(omitted, &theirs)
                && folds.apply(cleared, &theirs)
                && folds.apply(reversed, &theirs)
                && folds.apply(reversed, &omit);
            let shown = |folds: &mut Folds, fold: usize| {
                holds(&folds.value(fold, None)).map(|held| plain(&held).encode())
            };
            let kept = shown(&mut folds, omitted);
            beside = kept.is_some()
                && kept != Some(plain(empty).encode())
                && kept == shown(&mut folds, cleared)
                && kept == shown(&mut folds, reversed);
        }
        let ok = nothing
            && before
            && reached
            && emptied
            && applied
            && survives
            && alone
            && swapped
            && law
            && beside;
        agreed &= ok;
        println!(
            "{}",
            json!({
                "unwritten": field,
                "nothing": nothing,
                "before": before,
                "reached": reached,
                "emptied": emptied,
                "purged": survives,
                "dropped": alone,
                "replaced": swapped,
                "written": law,
                "beside": beside,
                "ops": ops,
                "agreed": ok,
            })
        );
    }
    if let (Some(out), Some(trace)) = (out, folds.trace.take()) {
        let json = json!({
            "folds": table.len() * FOLDS,
            "writers": trace.writers.iter().map(|writer| hex(&writer.0)).collect::<Vec<_>>(),
            "rows": trace.rows,
            "events": trace.events,
        });
        std::fs::write(out, json.to_string())?;
    }
    Ok(agreed)
}

#[expect(clippy::too_many_lines, reason = "every sweep of the gate")]
pub(super) fn gate(args: &[String]) -> Result<bool, Fail> {
    let (steps, writers) = args
        .split_first()
        .ok_or("usage: fold gate <steps> <writers>...")?;
    let steps: u64 = steps.parse()?;
    let mut agreed = dependents(None)?;
    agreed &= unwritten(None)?;
    agreed &= readings()?;
    agreed &= retirings()?;
    agreed &= cleared(None)?;
    agreed &= cycled()?;
    agreed &= swept()?;
    restood()?;
    agreed &= crowded();
    agreed &= heldout()?;
    agreed &= woken()?;
    agreed &= carried()?;
    agreed &= restored()?;
    agreed &= outnamed(None)?;
    agreed &= enclosed(None)?;
    agreed &= inverted(None)?;
    agreed &= crossed(None)?;
    agreed &= nested();
    agreed &= deepest()?;
    agreed &= tombstone()?;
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
