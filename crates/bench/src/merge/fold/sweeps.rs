//! Unwritten fields, the gate, widened sweeps, seeded floors, lag and snapshots.

use sequence::fold::{Fold, Frontier, Op, PENDING, Row, Work};
use sequence::{Change, Edit, Kind, Step, Values, Writer};
use serde_json::{Value as Json, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use value::{Object, Value};

use super::{
    COUNTERS, DEEP, Fail, Folds, History, Oracle, Random, SWEEP, SWEPT, Seats, TREE, Trace,
    carried, cleared, crossed, crowded, cycled, deepest, dependents, enclosed, heldout, hex, ids,
    inverted, key, lowered, nested, nodes, object, outnamed, plain, readings, restood, restored,
    retirings, schema, swept, tombstone, woken, word,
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

pub(super) fn swept_one(args: &[String]) -> Result<bool, Fail> {
    let [writers, seed, rest @ ..] = args else {
        return Err("usage: fold sweep <writers> <seed> [purged] [cycles] [seeded] [grouped <steps>] [deep] [out.json]".into());
    };
    let (writers, seed): (usize, u64) = (writers.parse()?, seed.parse()?);
    let has = |form: &str| rest.iter().any(|held| held == form);
    let tree = if has("deep") { DEEP } else { TREE };
    let out = rest.iter().find(|held| {
        std::path::Path::new(held)
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("json"))
    });
    let mut history = if has("grouped") {
        let steps = rest
            .iter()
            .find_map(|held| held.parse::<u64>().ok())
            .ok_or("a grouped sweep's steps")?;
        grouping(seed, steps, writers, out.is_some(), tree)
    } else {
        sweep(
            seed,
            writers,
            (has("purged"), has("cycles"), has("seeded")),
            out.is_some(),
            tree,
        )
    };
    let line = history.checks(10);
    println!(
        "{}",
        json!({ "failures": line["failures"], "roots": line["roots"] })
    );
    if let (Some(out), Some(trace)) = (out, history.folds.trace.take()) {
        let json = json!({
            "seed": seed,
            "steps": 0,
            "folds": writers + 2,
            "writers": trace.writers.iter().map(|writer| hex(&writer.0)).collect::<Vec<_>>(),
            "rows": trace.rows,
            "events": trace.events,
        });
        std::fs::write(out, json.to_string())?;
    }
    Ok(history.tally.failures.is_empty())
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

#[expect(clippy::too_many_lines, reason = "one counted shape after another")]
pub(super) fn seed_floors(args: &[String]) -> Result<bool, Fail> {
    let writer = |at: usize| Writer::replica(&format!("seed {at}"));
    let passes = |start: &Frontier, next: &dyn Fn(&Writer, u64) -> Option<Frontier>| {
        let mut floor = start.clone();
        let (mut passes, mut reads, mut meets) = (0_u64, 0_u64, 0_u64);
        loop {
            passes += 1;
            let mut lowered: Vec<(Writer, u64)> = Vec::new();
            for (named, counter) in floor.entries() {
                let Some(frontier) = next(named, *counter) else {
                    continue;
                };
                reads += 1;
                for (other, held) in floor.entries() {
                    meets += 1;
                    let known = frontier.get(other);
                    if other != named && known < *held {
                        lowered.push((*other, known));
                    }
                }
            }
            if lowered.is_empty() {
                return (passes, reads, meets);
            }
            let mut held: BTreeMap<Writer, u64> = floor.entries().iter().copied().collect();
            for (other, known) in lowered {
                if let Some(at) = held.get_mut(&other) {
                    *at = (*at).min(known);
                }
            }
            floor = Frontier::new(held.into_iter().filter(|(_, at)| *at > 0).collect());
        }
    };
    for count in args {
        let count: usize = count.parse()?;
        for writers in [count, count * 10] {
            let ids: Vec<Writer> = (0..writers).map(writer).collect();
            let top = 4_u64;
            let at: HashMap<Writer, usize> =
                ids.iter().enumerate().map(|(at, id)| (*id, at)).collect();
            let start = Frontier::new(ids.iter().map(|id| (*id, top)).collect());
            let chain = |named: &Writer, counter: u64| -> Option<Frontier> {
                let own = at[named];
                let row = if own == 0 { top } else { top - 1 };
                if own + 1 == writers || counter != row {
                    return None;
                }
                let next = ids[own + 1];
                Some(Frontier::new(
                    ids.iter()
                        .map(|id| (*id, if *id == next { top - 1 } else { top }))
                        .collect(),
                ))
            };
            let (floor, reads, meets) = lowered(&start, &ids, &chain);
            let (pass, pass_reads, pass_meets) = passes(&start, &chain);
            println!(
                "{}",
                json!({
                    "shape": "chain",
                    "writers": writers,
                    "worklist": { "reads": reads, "meets": meets },
                    "passes": { "passes": pass, "reads": pass_reads, "meets": pass_meets },
                    "floor": floor.entries().iter().map(|(_, counter)| *counter).sum::<u64>(),
                })
            );
        }
        for (writers, rounds) in [(count, 8), (count * 10, 8), (count, 80), (count * 10, 80)] {
            let ids: Vec<Writer> = (0..writers).map(writer).collect();
            let top = rounds + 1;
            let start = Frontier::new(ids.iter().map(|id| (*id, top)).collect());
            let band = |named: &Writer, counter: u64| -> Option<Frontier> {
                (counter < top + 1).then(|| {
                    Frontier::new(
                        ids.iter()
                            .map(|id| {
                                (
                                    *id,
                                    if id == named {
                                        counter
                                    } else {
                                        counter.saturating_sub(1)
                                    },
                                )
                            })
                            .filter(|(_, at)| *at > 0)
                            .collect(),
                    )
                })
            };
            let (floor, reads, meets) = lowered(&start, &ids, &band);
            println!(
                "{}",
                json!({
                    "shape": "band",
                    "writers": writers,
                    "rounds": rounds,
                    "worklist": { "reads": reads, "meets": meets },
                    "floor": floor.entries().iter().map(|(_, counter)| *counter).sum::<u64>(),
                })
            );
        }
        for (writers, rounds) in [(count, 8), (count * 10, 8), (count, 80), (count * 10, 80)] {
            let ids: Vec<Writer> = (0..writers).map(writer).collect();
            let top = rounds + 1;
            let at: HashMap<Writer, usize> =
                ids.iter().enumerate().map(|(at, id)| (*id, at)).collect();
            let start = Frontier::new(ids.iter().map(|id| (*id, top)).collect());
            let rotating = |named: &Writer, counter: u64| -> Option<Frontier> {
                let own = at[named];
                let next = ids[(own + 1) % writers];
                let lowered = if own == 0 {
                    counter.checked_sub(1)?
                } else {
                    counter
                };
                Some(Frontier::new(
                    ids.iter()
                        .map(|id| (*id, if *id == next { lowered } else { top + 1 }))
                        .filter(|(_, at)| *at > 0)
                        .collect(),
                ))
            };
            let (floor, reads, meets) = lowered(&start, &ids, &rotating);
            println!(
                "{}",
                json!({
                    "shape": "rotating",
                    "writers": writers,
                    "rounds": rounds,
                    "worklist": { "reads": reads, "meets": meets },
                    "floor": floor.entries().iter().map(|(_, counter)| *counter).sum::<u64>(),
                })
            );
        }
        for rounds in [count, count * 10] {
            let ids: Vec<Writer> = (0..2).map(writer).collect();
            let top = rounds as u64 + 2;
            let start = Frontier::new(ids.iter().map(|id| (*id, top)).collect());
            let lagged = |named: &Writer, counter: u64| -> Option<Frontier> {
                if counter >= top + 2 {
                    return None;
                }
                let other = if *named == ids[0] { ids[1] } else { ids[0] };
                Some(Frontier::new(
                    [(*named, counter), (other, counter.saturating_sub(1))]
                        .into_iter()
                        .filter(|(_, at)| *at > 0)
                        .collect(),
                ))
            };
            let (floor, reads, meets) = lowered(&start, &ids, &lagged);
            let (pass, pass_reads, pass_meets) = passes(&start, &lagged);
            println!(
                "{}",
                json!({
                    "shape": "lagged",
                    "rows": 2 * rounds,
                    "worklist": { "reads": reads, "meets": meets },
                    "passes": { "passes": pass, "reads": pass_reads, "meets": pass_meets },
                    "floor": floor.entries().iter().map(|(_, counter)| *counter).sum::<u64>(),
                    "plain": 2 * top,
                })
            );
        }
    }
    Ok(true)
}

/// docs/spec/fields/merge.yaml, Seed
#[expect(clippy::cast_precision_loss, reason = "a reported mean of row counts")]
pub(super) fn seed_lag(args: &[String]) -> Result<bool, Fail> {
    const RUN: u64 = 600_000;
    const SAMPLE: u64 = 250;
    let writer = |at: usize| Writer::replica(&format!("lag {at}"));
    for arg in args {
        let writers: usize = arg.parse()?;
        let ids: Vec<Writer> = (0..writers).map(writer).collect();
        for latency in [50_u64, 300] {
            let mut random = Random(latency * 31 + writers as u64);
            let typed: Vec<Vec<u64>> = (0..writers)
                .map(|_| {
                    let mut times = Vec::new();
                    let mut at = random.below(5_000);
                    while at < RUN {
                        let end = at + 2_000 + random.below(18_001);
                        while at < end.min(RUN) {
                            times.push(at);
                            at += 150 + random.below(151);
                        }
                        at += 1_000 + random.below(29_001);
                    }
                    times
                })
                .collect();
            let arrived =
                |by: u64, of: usize| typed[of].partition_point(|at| *at + 2 * latency <= by) as u64;
            let frontier = |own: usize, counter: u64| {
                let at = typed[own][usize::try_from(counter - 1).unwrap_or(0)];
                Frontier::new(
                    ids.iter()
                        .enumerate()
                        .map(|(of, id)| (*id, if of == own { counter } else { arrived(at, of) }))
                        .collect(),
                )
            };
            let (mut total, mut peak, mut samples, mut behind) = (0, 0, 0, 0);
            let (mut above_peak, mut stall, mut stall_peak, mut last) = (0, 0, 0, None);
            for now in (SAMPLE..=RUN).step_by(usize::try_from(SAMPLE).unwrap_or(1)) {
                let held: Vec<u64> = (0..writers)
                    .map(|of| typed[of].partition_point(|at| *at + latency <= now) as u64)
                    .collect();
                let latest: Vec<Frontier> = (0..writers)
                    .filter(|of| held[*of] > 0)
                    .map(|of| frontier(of, held[of]))
                    .collect();
                if latest.len() < writers {
                    continue;
                }
                let plain = Frontier::meet(&latest);
                let next = |named: &Writer, counter: u64| -> Option<Frontier> {
                    let own = ids.iter().position(|id| id == named)?;
                    (counter < held[own]).then(|| frontier(own, counter + 1))
                };
                let (seed, _, _) = lowered(&plain, &ids, &next);
                let band: u64 = ids.iter().map(|id| plain.get(id) - seed.get(id)).sum();
                let above: u64 = ids
                    .iter()
                    .enumerate()
                    .map(|(of, id)| held[of] - seed.get(id))
                    .sum();
                total += band;
                peak = peak.max(band);
                above_peak = above_peak.max(above);
                samples += 1;
                behind += u64::from(band > 0);
                if last.as_ref() == Some(&seed) && above > 0 {
                    stall += SAMPLE;
                    stall_peak = stall_peak.max(stall);
                } else {
                    stall = 0;
                }
                last = Some(seed);
            }
            println!(
                "{}",
                json!({
                    "writers": writers,
                    "latency_ms": latency,
                    "rows": typed.iter().map(Vec::len).sum::<usize>(),
                    "samples": samples,
                    "mean_between_seed_and_plain": (total as f64 / f64::from(samples.max(1)) * 100.0).round() / 100.0,
                    "peak_between_seed_and_plain": peak,
                    "samples_behind": behind,
                    "peak_rows_above_seed": above_peak,
                    "longest_seed_stall_ms": stall_peak,
                })
            );
        }
    }
    Ok(true)
}

#[expect(clippy::too_many_lines, reason = "one measured form after another")]
#[expect(
    clippy::cast_precision_loss,
    reason = "a reported ratio of byte counts"
)]
pub(super) fn snapshots(args: &[String]) -> Result<bool, Fail> {
    let [n] = args else {
        return Err("usage: fold snapshot <n>".into());
    };
    let n: u64 = n.parse()?;
    let writer = Writer::replica("snapshot author");
    let mut agreed = true;
    let forms: [(&str, u64); 8] = [
        ("replace", n / 250),
        ("scatter", n),
        ("typing", n),
        ("list", n),
        ("items", n),
        ("tree", n),
        ("keyed", n),
        ("live", n),
    ];
    for (form, scale) in forms {
        for rounds in [scale, scale * 10] {
            let kind = match form {
                "tree" => Kind::Tree(Box::new(Kind::Map(Vec::new()))),
                "list" | "live" => Kind::List(Box::new(Kind::Value)),
                "items" => Kind::List(Box::new(Kind::Map(vec![("n".to_owned(), Kind::Count)]))),
                "keyed" => Kind::Map(vec![
                    ("state".to_owned(), Kind::Cell),
                    ("tags".to_owned(), Kind::Set),
                    ("likes".to_owned(), Kind::Count),
                ]),
                _ => Kind::Rich,
            };
            let kind = if form == "keyed" {
                kind
            } else {
                Kind::Map(vec![("f".to_owned(), kind)])
            };
            let mut fold = Fold::new(kind.clone(), Fold::TOP);
            let mut random = Random(rounds | 1);
            let (mut counter, mut clock, mut lifetime, mut gone) =
                (0_u64, 1_u64, 0_u64, Vec::new());
            for round in 0..rounds {
                let view = field(form, &fold.value(None)?);
                counter += 1;
                let dot = (&writer, counter);
                let ops = if form == "list" {
                    let mut values = view.as_array().unwrap_or_default().to_vec();
                    if values.len() >= 100 {
                        let text = values.remove(random.index(values.len()));
                        gone.extend(
                            text.as_str()
                                .and_then(|text| text.split_once('»'))
                                .map(|(mark, _)| format!("{mark}»")),
                        );
                    } else {
                        let text = format!("«{round}» lorem ipsum dolor sit");
                        lifetime += text.len() as u64;
                        values.insert(random.index(values.len() + 1), Value::String(text));
                    }
                    fold.write(None, dot, (&writer, clock), &wrapped(values))?
                } else {
                    let edits =
                        snapshot_edits(form, round, &view, &mut random, &mut gone, &mut lifetime);
                    fold.author(None, dot, (&writer, clock), &edits)?
                };
                clock += ops.iter().map(Op::minted).sum::<u64>();
                fold.settle(&writer, counter, counter)?;
            }
            let bytes = fold.encode()?;
            let mut loaded = Fold::decode(kind, Fold::TOP, &bytes)?;
            let value = fold.value(None)?.encode();
            let mut same = loaded.value(None)?.encode() == value;
            let held: HashSet<&[u8]> = bytes
                .split(|byte| *byte == 0xC2)
                .filter_map(|piece| {
                    let end = piece.iter().position(|byte| *byte == 0xBB)?;
                    piece
                        .first()
                        .is_some_and(|byte| *byte == 0xAB)
                        .then(|| &piece[1..end])
                })
                .collect();
            let leaked = gone
                .iter()
                .filter(|text: &&String| {
                    let digits = text.trim_start_matches('«').trim_end_matches('»');
                    held.contains(digits.as_bytes())
                })
                .count();
            let view = field(form, &fold.value(None)?);
            let dot = (&writer, counter + 1);
            same &= fold.walk(&[key("f")], None) == loaded.walk(&[key("f")], None);
            if form == "list" {
                let mut values = view.as_array().unwrap_or_default().to_vec();
                values.insert(values.len() / 2, Value::String("next".to_owned()));
                let next = wrapped(values);
                same &= fold.write(None, dot, (&writer, clock), &next)?
                    == loaded.write(None, dot, (&writer, clock), &next)?;
            } else {
                let next =
                    snapshot_edits(form, rounds, &view, &mut random, &mut Vec::new(), &mut 0);
                same &= fold.author(None, dot, (&writer, clock), &next)?
                    == loaded.author(None, dot, (&writer, clock), &next)?;
            }
            same &= fold.value(None)?.encode() == loaded.value(None)?.encode();
            same &= fold.items() == loaded.items();
            agreed &= same && leaked == 0;
            println!(
                "{}",
                json!({
                    "form": form,
                    "rows": rounds,
                    "lifetime": lifetime,
                    "positions": fold.items(),
                    "value": value.len(),
                    "snapshot": bytes.len(),
                    "ratio": bytes.len() as f64 / value.len().max(1) as f64,
                    "per_position": bytes.len().saturating_sub(value.len()) as f64 / fold.items().max(1) as f64,
                    "twin": same,
                    "leaked": leaked,
                })
            );
        }
    }
    Ok(agreed)
}

pub(super) fn field(form: &str, view: &Value) -> Value {
    if form == "keyed" {
        return view.clone();
    }
    view.get("f").cloned().unwrap_or(Value::Null)
}

pub(super) fn wrapped(values: Vec<Value>) -> Value {
    let mut fields = Object::new();
    fields.insert("f", Value::Array(values));
    Value::Object(fields)
}

#[expect(clippy::too_many_lines, reason = "one edit per workload")]
pub(super) fn snapshot_edits(
    form: &str,
    round: u64,
    view: &Value,
    random: &mut Random,
    gone: &mut Vec<String>,
    lifetime: &mut u64,
) -> Vec<Edit> {
    let unique = |len: usize| -> String {
        let mut out = format!("«{round}»");
        while out.len() < len {
            out.push_str("lorem ipsum dolor ");
        }
        out.truncate(out.floor_char_boundary(len));
        out
    };
    let shown = view
        .get("text")
        .and_then(Value::as_str)
        .map_or_default(|text| text.chars().count());
    let held = ids(Some(view));
    let edit = |path: Vec<Step>, change| Edit {
        path: if form == "keyed" {
            path
        } else {
            Step::child(&[], key("f")).into_iter().chain(path).collect()
        },
        change,
    };
    match form {
        "replace" => {
            let text = unique(64 << 10);
            *lifetime += text.len() as u64;
            if round > 0 {
                gone.push(format!("«{}»", round - 1));
            }
            let mut out = Vec::new();
            if shown > 0 {
                let len = u32::try_from(shown).unwrap_or(0);
                out.push(edit(Vec::new(), Change::Delete { rank: 0, len }));
            }
            out.push(edit(Vec::new(), Change::Insert { rank: 0, text }));
            out
        }
        "typing" => {
            *lifetime += 1;
            let text = "x".to_owned();
            let rank = u32::try_from(shown).unwrap_or(0);
            vec![edit(Vec::new(), Change::Insert { rank, text })]
        }
        "scatter" => {
            let roll = random.below(8);
            if shown > 64 && roll < 3 {
                let rank = random.rank(shown - 8);
                let len = 1 + random.rank(7);
                vec![edit(Vec::new(), Change::Delete { rank, len })]
            } else if shown > 64 && roll == 3 {
                let from = random.rank(shown - 8);
                vec![edit(
                    Vec::new(),
                    Change::Mark {
                        from,
                        to: from + 1 + random.rank(7),
                        key: "b".to_owned(),
                        value: Some(Value::Boolean(true)),
                        covers: Vec::new(),
                    },
                )]
            } else {
                let text = word(random);
                *lifetime += text.len() as u64;
                let rank = random.rank(shown + 1);
                vec![edit(Vec::new(), Change::Insert { rank, text })]
            }
        }
        "live" | "items" => {
            let plain = view.as_array().map_or_default(<[_]>::len);
            if form != "live" && plain >= 100 {
                let at = random.index(plain);
                let values = view.as_array().unwrap_or_default();
                let text = values[at].get("t").and_then(Value::as_str);
                gone.extend(
                    text.and_then(|text| text.split_once('»'))
                        .map(|(mark, _)| format!("{mark}»")),
                );
                return vec![edit(
                    Vec::new(),
                    Change::Retract {
                        parent: None,
                        rank: u32::try_from(at).unwrap_or(0),
                        id: held[at],
                    },
                )];
            }
            let text = unique(32);
            *lifetime += text.len() as u64;
            let value = if form == "items" {
                let mut fields = Object::new();
                fields.insert("t", Value::String(text));
                Value::Object(fields)
            } else {
                Value::String(text)
            };
            vec![edit(
                Vec::new(),
                Change::Place {
                    parent: None,
                    rank: random.rank(plain + 1),
                    values: vec![value],
                },
            )]
        }
        "tree" => {
            let mut nested = Vec::new();
            let mut children = HashMap::new();
            nodes(
                Some(&crate::nested::nested(view)),
                None,
                &mut nested,
                &mut children,
            );
            *lifetime += 1;
            if nested.len() < 100 {
                let parent = (!nested.is_empty())
                    .then(|| nested[random.index(nested.len())].0)
                    .filter(|_| random.below(2) == 0);
                let count = children.get(&parent).copied().unwrap_or(0);
                return vec![edit(
                    Vec::new(),
                    Change::Place {
                        parent,
                        rank: random.rank(count + 1),
                        values: vec![Value::Object(Object::new())],
                    },
                )];
            }
            let (id, from) = nested[random.index(nested.len())];
            let to = (random.below(2) == 0).then(|| nested[random.index(nested.len())].0);
            let count = children.get(&to).copied().unwrap_or(0);
            vec![edit(
                Vec::new(),
                Change::Move {
                    from,
                    at: 0,
                    to,
                    rank: random.rank(if to == from { count } else { count + 1 }),
                    id,
                },
            )]
        }
        _ => {
            let text = unique(32);
            *lifetime += text.len() as u64;
            let mark = format!("«{}»", round.saturating_sub(1));
            gone.extend((round > 0).then_some(mark));
            let mut out = vec![
                edit(
                    vec![key("state")],
                    Change::Cell {
                        value: Value::String(text.clone()),
                    },
                ),
                edit(
                    vec![key("tags")],
                    Change::Add {
                        value: Value::String(text),
                    },
                ),
                edit(vec![key("likes")], Change::Count { delta: 1 }),
            ];
            let tags = view
                .get("tags")
                .and_then(Value::as_array)
                .unwrap_or_default();
            out.extend(tags.iter().map(|value| {
                edit(
                    vec![key("tags")],
                    Change::Remove {
                        value: value.clone(),
                    },
                )
            }));
            out
        }
    }
}
