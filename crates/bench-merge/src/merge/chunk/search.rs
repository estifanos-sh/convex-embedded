//! k4fix.md's adversarial search over the chunk core: devices type, erase, send, fold, sync and go
//! offline at random, with refusals, under a run bound, a size bound or both, and the shapes built
//! to break K4 (nest-then-delete, prepend-at-top). Every snapshot of every view must be a
//! subsequence of the final order, with no char lost, extra or duplicated, and every device must
//! end on the head. The control seats re-keyed incarnations at the router's end and must fail.
//!
//! With marks, 15% of steps are wmarkspike.md's mark ops (`b` and `i` set or cleared, `a` one of
//! four values or cleared, over 1 to 6 visible chars), and the mark oracle reads every surviving
//! char's marks after every fold and at the end. Its three controls (no translation, no key
//! identity, no commit order) must fail.

use sequence::chunk::fold::Bound;
use serde_json::json;
use value::Value;

use super::world::{Control, Dev, Faults, Out, Random, World, check};

/// wmarkspike.md's mark rate a step.
const MARKS: f64 = 0.15;
const MARK_KEYS: [&str; 3] = ["b", "i", "a"];

fn mark(d: &mut Dev, world: &mut World) -> Out<()> {
    let n = d.len(world)?;
    let key = MARK_KEYS
        .get(world.random.below(MARK_KEYS.len()))
        .copied()
        .unwrap_or("b");
    let value = if key == "a" {
        if world.random.next() < 0.3 {
            None
        } else {
            Some(Value::String(format!("u{}", world.random.below(4))))
        }
    } else if world.random.next() < 0.5 {
        Some(Value::Boolean(true))
    } else {
        None
    };
    let pos = world.random.below(n.max(1));
    let len = 1 + world.random.below(6);
    d.mark(world, pos, len, key, value)
}

#[derive(Clone, Copy)]
pub(super) enum Shape {
    Any,
    Nest,
    Prepend,
}

#[derive(Clone, Copy)]
pub(super) struct Config {
    pub(super) name: &'static str,
    pub(super) devices: usize,
    pub(super) steps: usize,
    pub(super) runs: usize,
    pub(super) bytes: usize,
    pub(super) refuse: f64,
    pub(super) max_ins: usize,
    pub(super) max_del: usize,
    pub(super) seed_len: usize,
    pub(super) shape: Shape,
}

const NONE: usize = usize::MAX;

#[expect(clippy::too_many_arguments, reason = "one row of k4fix's config table")]
const fn config(
    name: &'static str,
    devices: usize,
    steps: usize,
    runs: usize,
    bytes: usize,
    refuse: f64,
    ins_del: (usize, usize),
    seed_len: usize,
    shape: Shape,
) -> Config {
    Config {
        name,
        devices,
        steps,
        runs,
        bytes,
        refuse,
        max_ins: ins_del.0,
        max_del: ins_del.1,
        seed_len,
        shape,
    }
}

pub(super) const CONFIGS: [Config; 14] = [
    config(
        "single-char edits",
        3,
        120,
        3,
        96,
        0.0,
        (1, 1),
        6,
        Shape::Any,
    ),
    config(
        "single-char edits, refusals",
        4,
        160,
        3,
        96,
        0.15,
        (1, 1),
        6,
        Shape::Any,
    ),
    config(
        "multi-char inserts, single deletes",
        3,
        120,
        3,
        96,
        0.1,
        (4, 1),
        6,
        Shape::Any,
    ),
    config(
        "multi-char inserts and deletes",
        3,
        120,
        3,
        96,
        0.1,
        (4, 4),
        6,
        Shape::Any,
    ),
    config(
        "multi-char, run bound only",
        4,
        200,
        4,
        NONE,
        0.1,
        (3, 3),
        8,
        Shape::Any,
    ),
    config(
        "multi-char, size bound only",
        4,
        200,
        NONE,
        80,
        0.1,
        (3, 3),
        8,
        Shape::Any,
    ),
    config(
        "deep: 5 devices, 400 steps, runs 2",
        5,
        400,
        2,
        NONE,
        0.1,
        (3, 3),
        4,
        Shape::Any,
    ),
    config(
        "deep: 5 devices, 400 steps, bytes 64",
        5,
        400,
        NONE,
        64,
        0.1,
        (3, 3),
        4,
        Shape::Any,
    ),
    config(
        "deep: 2 devices, 600 steps, runs 3 and bytes 120",
        2,
        600,
        3,
        120,
        0.2,
        (5, 5),
        4,
        Shape::Any,
    ),
    config(
        "deep: single-char, 6 devices, 500 steps, runs 2",
        6,
        500,
        2,
        64,
        0.1,
        (1, 1),
        4,
        Shape::Any,
    ),
    config(
        "nest-then-delete: 4 devices, 400 steps, runs 3",
        4,
        400,
        3,
        NONE,
        0.1,
        (2, 3),
        4,
        Shape::Nest,
    ),
    config(
        "nest-then-delete: 3 devices, 400 steps, bytes 80",
        3,
        400,
        NONE,
        80,
        0.1,
        (2, 3),
        4,
        Shape::Nest,
    ),
    config(
        "prepend-at-top: 3 devices, 1,500 steps, bytes 64",
        3,
        1500,
        NONE,
        64,
        0.05,
        (4, 2),
        4,
        Shape::Prepend,
    ),
    config(
        "prepend-at-top: 4 devices, 1,500 steps, runs 2",
        4,
        1500,
        2,
        96,
        0.05,
        (4, 2),
        4,
        Shape::Prepend,
    ),
];

pub(super) struct Ran {
    pub(super) world: World,
    pub(super) bad: bool,
    pub(super) kinds: [bool; 5],
    pub(super) marks: Faults,
}

#[expect(clippy::too_many_lines, reason = "one run of k4fix's search")]
fn fuzz(seed: u32, o: &Config, control: Control, marks: bool) -> Out<Ran> {
    let bound = Bound {
        bytes: o.bytes,
        chars: NONE,
        runs: o.runs,
    };
    let mut world = World::new(o.seed_len, bound, Random::new(seed), o.refuse, control)?;
    let mut devices: Vec<Dev> = (0..o.devices)
        .map(|index| Dev::new(index + 1, &world))
        .collect();
    let mut carets = vec![0usize; o.devices];
    for _ in 0..o.steps {
        let which = world.random.below(devices.len());
        let Some(d) = devices.get_mut(which) else {
            continue;
        };
        if marks && world.random.next() < MARKS {
            mark(d, &mut world)?;
            continue;
        }
        let roll = world.random.next();
        let nest = matches!(o.shape, Shape::Nest) && roll < 0.55;
        let prepend = matches!(o.shape, Shape::Prepend) && roll < 0.55;
        if nest {
            let n = d.len(&world)?;
            let caret = carets.get(which).copied().unwrap_or(0);
            let at = caret.min(n);
            let inside = at > 0 && at < n;
            if roll < 0.3 || n < 3 {
                let pos = if inside {
                    at
                } else {
                    world.random.below(n + 1)
                };
                d.kind(&mut world, pos, 2)?;
                if let Some(caret) = carets.get_mut(which) {
                    *caret = (if inside { at } else { 0 }) + 1;
                }
            } else if roll < 0.45 {
                d.erase(&mut world, at.saturating_sub(2), 1)?;
            } else {
                let len = 1 + world.random.below(o.max_del);
                d.erase(&mut world, (n - 1).min(at + 1), len)?;
            }
        } else if prepend {
            if roll < 0.45 {
                let len = 1 + world.random.below(o.max_ins);
                d.kind(&mut world, 0, len)?;
            } else {
                let n = d.len(&world)?;
                let pos = world.random.below(n + 1);
                let len = 1 + world.random.below(o.max_del);
                d.erase(&mut world, pos, len)?;
            }
        } else if roll < 0.35 {
            let n = d.len(&world)?;
            let pos = world.random.below(n + 1);
            let len = 1 + world.random.below(o.max_ins);
            d.kind(&mut world, pos, len)?;
        } else if roll < 0.55 {
            let n = d.len(&world)?;
            let pos = world.random.below(n + 1);
            let len = 1 + world.random.below(o.max_del);
            d.erase(&mut world, pos, len)?;
        } else if roll < 0.7 {
            if !d.offline {
                let max = 1 + world.random.below(4);
                d.send(&mut world, max)?;
            }
        } else if roll < 0.82 {
            world.fold()?;
        } else if roll < 0.95 {
            if !d.offline {
                d.sync(&mut world)?;
            }
        } else {
            d.offline = !d.offline;
        }
    }
    for d in &mut devices {
        d.offline = false;
    }
    for _ in 0..1000 {
        if devices.iter().all(|d| d.pending.is_empty()) {
            break;
        }
        for d in &mut devices {
            d.send(&mut world, usize::MAX)?;
        }
        world.fold()?;
        for d in &mut devices {
            d.sync(&mut world)?;
        }
    }
    world.fold()?;
    for d in &mut devices {
        d.sync(&mut world)?;
    }
    let result = check(&world, &mut devices)?;
    Ok(Ran {
        bad: result.bad(),
        kinds: [
            !result.converged,
            result.dup > 0,
            result.lost > 0,
            result.extra > 0,
            result.inversions > 0,
        ],
        marks: result.marks,
        world,
    })
}

/// One line a config: its failures by kind, what it re-keyed, and a digest of every seed's final
/// chunks and router, which the TypeScript port must print the same.
pub(super) fn search(
    o: &Config,
    seeds: u32,
    control: Control,
    marks: bool,
) -> Out<serde_json::Value> {
    let mut failures = 0;
    let mut threw = 0;
    let mut first: Option<String> = None;
    let mut kinds = [0usize; 5];
    let mut faults = Faults::default();
    let (mut mark_ops, mut marked, mut walked) = (0, 0, 0);
    let (mut rekeys, mut by_levels, mut most, mut applied, mut sent_deepest) = (0, 0, 0, 0, 0);
    let (mut translated, mut bytes) = (0, 0);
    let mut hash: u32 = 0x811c_9dc5;
    for seed in 1..=seeds {
        let ran = match fuzz(seed, o, control, marks) {
            Ok(ran) => ran,
            Err(error) => {
                threw += 1;
                failures += 1;
                first.get_or_insert_with(|| format!("seed {seed}: {error}"));
                continue;
            }
        };
        let field = &ran.world.field;
        rekeys += field.rekeys;
        by_levels += field.by_levels;
        most = most.max(field.rekeys);
        translated += field.translated;
        applied += ran.world.applied.len();
        sent_deepest = sent_deepest.max(ran.world.sent_deepest);
        bytes += field.digest(&mut hash)?;
        walked += field.walked;
        mark_ops += ran
            .world
            .applied
            .iter()
            .filter(|rec| rec.mark.is_some())
            .count();
        marked += ran.marks.marked;
        let mut runs = [0usize; 4];
        for (count, n) in runs.iter_mut().zip([
            ran.marks.lost,
            ran.marks.resurrected,
            ran.marks.wrong,
            ran.marks.extra,
        ]) {
            *count = usize::from(n > 0);
        }
        faults.add(&Faults {
            lost: runs[0],
            resurrected: runs[1],
            wrong: runs[2],
            extra: runs[3],
            marked: 0,
        });
        if ran.bad {
            failures += 1;
            first.get_or_insert_with(|| format!("seed {seed}"));
            for (count, bad) in kinds.iter_mut().zip(ran.kinds) {
                *count += usize::from(bad);
            }
        }
    }
    let marks = marks.then(|| {
        json!({
            "opsApplied": mark_ops,
            "charKeysMarkedAtEnd": marked,
            "runsLost": faults.lost,
            "runsResurrected": faults.resurrected,
            "runsWrong": faults.wrong,
            "runsExtra": faults.extra,
        })
    });
    Ok(json!({
        "search": o.name,
        "control": control.name(),
        "seeds": seeds,
        "failures": failures,
        "kinds": {
            "converged": kinds[0], "dup": kinds[1], "lost": kinds[2], "extra": kinds[3],
            "inversions": kinds[4],
        },
        "threw": threw,
        "first": first,
        "rekeys": rekeys,
        "rekeysByLevelsOnly": by_levels,
        "mostRekeysInARun": most,
        "appliedRecords": applied,
        "deepestKeySent": sent_deepest,
        "mapsTranslatedThrough": translated,
        "finalChunkBytes": bytes,
        "segmentsWalked": walked,
        "marks": marks,
        "digest": format!("{hash:08x}"),
    }))
}
