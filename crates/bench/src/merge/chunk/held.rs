//! Lane 7's gate (arch/writers build5.md, `wreplica`): the device's held field under hybrid H
//! (`storage::held`), counted in process at N and 10N. Each line is one row; a row is red when a
//! per-operation count at 10N passes 3x its count at N (`docs/spec/fields/cost.yaml`, Grown).
//!
//! - `install`: a head typed by ten writers into a router of chunks, installed on a device;
//! - `view`: keystrokes and deletes at random places over the installed head;
//! - `read`: the view rendered;
//! - `pending`: 1,000 and 10,000 offline records held as anchors over a 2,000-char seed;
//! - `nest`: 100 and 1,000 offline writes each nested in the one before (build2.md §7).
//!
//! Memory is reported, never gated: resident bytes are the counting allocator's live bytes the
//! held state adds, peak its high-water above them.

use sequence::chunk::fold::Bound;
use sequence::chunk::key::{Author, Key, Who};
use sequence::chunk::mint::mint;
use sequence::chunk::op::Op;
use sequence::chunk::text::Span;
use sequence::chunk::writers::Writers;
use serde_json::{json, Value};
use storage::held::Field;

use super::world::{fault, ratio, writer, Container, Control, Out, Random};
use crate::HEAP;

const BOUND: Bound = Bound {
    bytes: 4096,
    chars: usize::MAX,
    runs: Bound::RUNS,
};

#[expect(
    clippy::needless_pass_by_value,
    reason = "a harness: every store error becomes its report"
)]
fn held(error: storage::StorageError) -> String {
    error.to_string()
}

/// A head of about `chars` chars: half a seed, half typed by ten writers in runs of five chars at
/// random places, folded a hundred records at a time.
fn typed(chars: usize, random: &mut Random) -> Out<Container> {
    let mut field = Container::new(&".".repeat(chars / 2), BOUND, Control::None);
    let mut writers = Writers::default();
    let mut counters = [0i64; 10];
    let mut typed = 0;
    while typed < chars / 2 {
        let head = field.head().text;
        let n = head.chars();
        let mut records = Vec::new();
        for _ in 0..100 {
            let who = random.below(10);
            let at = random.below(n + 1);
            let left = at.checked_sub(1).and_then(|index| head.at(index));
            let right = head.at(at);
            let left_key = left.as_ref().map(|span| Key::char(&span.run, span.off));
            let right_key = right.as_ref().map(|span| Key::char(&span.run, span.off));
            let counter = counters.get_mut(who).ok_or("writer")?;
            let minted = mint(
                left_key.as_ref(),
                right_key.as_ref(),
                5,
                Author::device(Who::Own),
                counter,
                &field.router,
            )
            .map_err(fault)?;
            records.push((
                writer(who),
                vec![Op::Insert {
                    spans: vec![Span {
                        run: minted.run,
                        off: minted.off,
                        len: 5,
                    }],
                    text: "abcde".to_owned(),
                }],
            ));
            typed += 5;
        }
        let refs: Vec<_> = records
            .iter()
            .map(|(writer, ops)| (*writer, ops.as_slice()))
            .collect();
        field.fold(&refs, &[], &mut writers)?;
    }
    Ok(field)
}

fn steps(field: &Field) -> u64 {
    field.view.tree.steps()
}

#[expect(clippy::cast_precision_loss, reason = "a report's ratio")]
fn per(n: u64, d: usize) -> f64 {
    (n as f64 / d.max(1) as f64 * 100.0).round() / 100.0
}

fn install(chars: usize) -> Out<(Value, Field)> {
    let mut random = Random::new(7);
    let deployment = typed(chars, &mut random)?;
    let head = deployment.head().text;
    let chars_live = head.chars();
    let mut stored = 0;
    let mut chunks = Vec::new();
    for entry in deployment.router.entries() {
        if let Some(chunk) = deployment.store.chunks.get(&entry.inc) {
            stored += chunk.encode().map_err(fault)?.len();
            chunks.push(chunk.clone());
        }
    }
    let router = deployment.router.clone();
    let maps = sequence::chunk::map::Maps::default();
    let (usage, field) = HEAP.measure(|| Field::install(router, &chunks, maps));
    let field = field.map_err(held)?;
    if field.render() != head.render() {
        return Err(format!("install at {chars}: the view is not the head"));
    }
    let resident = usize::try_from(usage.live).unwrap_or(0);
    let line = json!({
        "held": "install",
        "chars": chars_live,
        "segments": head.segs.len(),
        "incarnations": deployment.router.entries().len(),
        "compared/segment": per(field.view.compared, head.segs.len()),
        "steps/segment": per(steps(&field), head.segs.len()),
        "chunkBytes/liveChar": ratio(stored, chars_live),
        "residentBytes/liveChar": ratio(resident, chars_live),
        "peakBytes/liveChar": ratio(usize::try_from(usage.peak).unwrap_or(0), chars_live),
        "pieces": field.view.tree.units(),
        "residentBytes/piece": ratio(resident, field.view.tree.units()),
        "treeBytes/piece": ratio(field.view.tree.heap(), field.view.tree.units()),
        "rekeys": deployment.rekeys,
    });
    Ok((line, field))
}

fn view(field: &mut Field, ops: usize) -> Out<Value> {
    let mut random = Random::new(11);
    let (compared, steps0) = (field.view.compared, steps(field));
    for index in 0..ops {
        let n = field.view.total().shown;
        let at = random.below(usize::try_from(n).unwrap_or(0));
        let at = u64::try_from(at).unwrap_or(0);
        if index % 4 == 3 && n > 0 {
            field.delete(at, 1).map_err(held)?;
        } else {
            field.insert(at, "x").map_err(held)?;
        }
    }
    let rendered = field.render();
    Ok(json!({
        "held": "view",
        "ops": ops,
        "compared/op": per(field.view.compared - compared, ops),
        "steps/op": per(steps(field) - steps0, ops),
        "shown": rendered.chars().count(),
    }))
}

fn read(field: &Field) -> Value {
    let before = steps(field);
    let (usage, rendered) = HEAP.measure(|| field.render());
    let chars = rendered.chars().count();
    json!({
        "held": "read",
        "chars": chars,
        "steps/char": per(steps(field) - before, chars),
        "pieces/char": per(field.view.tree.units() as u64, chars),
        "allocated/char": per(usage.allocated, chars),
    })
}

fn pending(records: usize) -> Out<Value> {
    let mut random = Random::new(13);
    let mut field = Field::seed(&".".repeat(2000)).map_err(held)?;
    let (compared, steps0) = (field.view.compared, steps(&field));
    let tree0 = field.view.tree.heap();
    let (usage, done) = HEAP.measure(|| -> Out<()> {
        for index in 0..records {
            let n = usize::try_from(field.view.total().shown).unwrap_or(0);
            let at = u64::try_from(random.below(n + 1)).unwrap_or(0);
            if index % 5 == 4 && at > 0 {
                field.delete(at - 1, 1).map_err(held)?;
            } else {
                field.insert(at, "y").map_err(held)?;
            }
        }
        Ok(())
    });
    done?;
    let stored: usize = field
        .records
        .values()
        .map(|record| field.encode(record).len())
        .sum();
    Ok(json!({
        "held": "pending",
        "records": records,
        "compared/record": per(field.view.compared - compared, records),
        "steps/record": per(steps(&field) - steps0, records),
        "storedBytes/record": ratio(stored, records),
        "residentBytes/record": ratio(usize::try_from(usage.live).unwrap_or(0), records),
        "peakBytes/record": ratio(usize::try_from(usage.peak).unwrap_or(0), records),
        "treeBytes/record": ratio(field.view.tree.heap() - tree0, records),
        "recordsBytes/record": ratio(usize::try_from(HEAP.measure(|| field.records.clone()).0.live).unwrap_or(0), records),
        "pieceSize": size_of::<storage::held::Piece>(),
        "recordSize": size_of::<storage::held::Record>(),
        "insertSize": size_of::<storage::held::Insert>(),
        "pieces": field.view.tree.units(),
    }))
}

/// Offline writes, each placed in the middle of the one before: the nest a mint at authoring
/// deepens a key level a write, and positions hold flat.
fn nest(writes: usize) -> Out<Value> {
    let mut field = Field::seed("ab").map_err(held)?;
    let steps0 = steps(&field);
    let mut at = 1u64;
    for _ in 0..writes {
        field.insert(at, "nest").map_err(held)?;
        at += 2;
    }
    let held_bytes: usize = field
        .records
        .values()
        .map(|record| field.encode(record).len())
        .sum();
    Ok(json!({
        "held": "nest",
        "writes": writes,
        "unsentBytesHeld": held_bytes,
        "unsentBytes/write": ratio(held_bytes, writes),
        "steps/write": per(steps(&field) - steps0, writes),
    }))
}

fn grown(red: &mut Vec<String>, what: &str, small: &Value, large: &Value, keys: &[&str]) {
    for key in keys {
        let (few, many) = (super::ratio(small, key), super::ratio(large, key));
        if many.is_nan() || few.is_nan() || many > few.max(1.0) * 3.0 {
            red.push(format!("{what} {key}: {many} at 10x against {few}"));
        }
    }
}

pub(super) fn run() -> Out<()> {
    let mut red = Vec::new();
    let mut lines = Vec::new();
    for chars in [10_000, 100_000] {
        let (line, mut field) = install(chars)?;
        println!("{line}");
        let view = view(&mut field, 2000)?;
        println!("{view}");
        let rendered = read(&field);
        println!("{rendered}");
        lines.push((line, view, rendered));
    }
    if let [(i1, v1, r1), (i2, v2, r2)] = lines.as_slice() {
        grown(
            &mut red,
            "install",
            i1,
            i2,
            &["compared/segment", "steps/segment"],
        );
        grown(&mut red, "view", v1, v2, &["compared/op", "steps/op"]);
        grown(&mut red, "read", r1, r2, &["steps/char"]);
    }
    let (p1, p2) = (pending(1000)?, pending(10_000)?);
    println!("{p1}\n{p2}");
    grown(
        &mut red,
        "pending",
        &p1,
        &p2,
        &["compared/record", "steps/record"],
    );
    let (n1, n2) = (nest(100)?, nest(1000)?);
    println!("{n1}\n{n2}");
    grown(
        &mut red,
        "nest",
        &n1,
        &n2,
        &["unsentBytes/write", "steps/write"],
    );
    if red.is_empty() {
        Ok(())
    } else {
        Err(format!("chunk held: {}", red.join("; ")))
    }
}
