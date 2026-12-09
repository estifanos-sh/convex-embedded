//! The held text's runs (`storage::held::Chars`), counted at L and 10L chars: a write, mint,
//! landing or forget that covers a run of L cells costs what the run holds, never L copies of the
//! rest of its piece (arch/quadratics/engine.md, item 1). Each row is red when its bytes a char
//! at 10L pass 3x its bytes a char at L (`docs/spec/fields/cost.yaml`, Grown).
//!
//! - `delete`: a seeded text of L chars written empty, then minted, folded, landed and forgotten;
//! - `paste`: L chars written into a seed of two, then minted, folded, landed and forgotten;
//! - `steps`: 1,000 and 10,000 records minted and sent one at a time (item 8), and as many
//!   windows taken at the head (item 9);
//! - `own`: that paste's row landed back one insert a char, as a landing hands an own run back
//!   cell by cell (item 3), under chunks of 4,096 and 40,960 bytes: a landed cell costs what it
//!   holds, never the rest of the piece its chunk bounds.
//! - `crowded`: a view one handle short of its local index bound refuses two more local chars
//!   `limitExceeded` before it places either (docs/spec/fields/kinds.yaml, Commands).

use sequence::Kind;
use sequence::chunk::fold::Bound;
use sequence::chunk::key::Run;
use sequence::chunk::op::Op;
use sequence::chunk::text::Span;
use serde_json::{Value as Json, json};
use storage::held::{Chars, Containers, Mutation, ROW_BOUND};
use value::Value;

use super::replica::Deployment;
use super::world::{Out, ratio, writer};
use crate::HEAP;

const BOUND: Bound = bound(4096);

const fn bound(bytes: usize) -> Bound {
    Bound {
        bytes,
        chars: usize::MAX,
        runs: Bound::RUNS,
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "a harness: every store error becomes its report"
)]
fn held(error: storage::StorageError) -> String {
    error.to_string()
}

/// One whole-value write of `written` over a field seeded `seed`, then its mint, the deployment's
/// fold of its rows, their landing and the record forgotten: the bytes each allocates a char of
/// the `chars` the write covers.
fn cycle(name: &str, seed: &str, written: &str, chars: usize) -> Out<Json> {
    let mut field = Chars::seed(seed).map_err(held)?;
    let mut deployment = Deployment::new(seed, BOUND)?;
    let me = writer(1);
    field.tie = me.tie();
    let argument = Value::String(written.to_owned());
    let (write, done) = HEAP.measure(|| field.write(&argument, 0, 0, Mutation::default()));
    done.map_err(held)?;
    let (mint, done) = HEAP.measure(|| field.mint(1, None));
    done.map_err(held)?;
    let count = field.size(ROW_BOUND).map_err(held)?;
    for (counter, ops) in field.send(count) {
        if !deployment.check(me, &ops)? {
            return Err("an honest record refused".to_owned());
        }
        deployment.queue(me, counter, ops);
    }
    let folded = deployment.fold()?;
    let records: Vec<(u32, Option<i64>, &[Op])> = folded
        .records
        .iter()
        .map(|(own, _, counter, ops)| (*own, Some(*counter), ops.as_slice()))
        .collect();
    let own = folded.records.first().map(|(own, _, _, _)| *own);
    let (apply, done) =
        HEAP.measure(|| field.apply(&records, folded.made.clone(), folded.router.clone(), own));
    done.map_err(held)?;
    let counters: Vec<i64> = folded.records.iter().map(|(_, _, c, _)| *c).collect();
    let (forget, done) = HEAP.measure(|| -> Result<(), storage::StorageError> {
        for counter in &counters {
            field.forget(*counter)?;
        }
        Ok(())
    });
    done.map_err(held)?;
    let per = |n: u64| ratio(usize::try_from(n).unwrap_or(usize::MAX), chars);
    Ok(json!({
        "held": "runs",
        "case": name,
        "chars": chars,
        "same": field.render() == written,
        "writeBytes/char": per(write.allocated),
        "mintBytes/char": per(mint.allocated),
        "applyBytes/char": per(apply.allocated),
        "forgetBytes/char": per(forget.allocated),
    }))
}

/// A paste of `chars` chars minted and sent, the deployment's fold of it adopted, then its row
/// landed back one insert a char: the bytes that landing allocates a char.
fn own(chars: usize, bound: Bound) -> Out<Json> {
    let mut field = Chars::seed("ab").map_err(held)?;
    let me = writer(1);
    field.tie = me.tie();
    let pasted = format!("a{}b", "x".repeat(chars));
    field
        .write(&Value::String(pasted.clone()), 0, 0, Mutation::default())
        .map_err(held)?;
    field.mint(1, None).map_err(held)?;
    let count = field.size(ROW_BOUND).map_err(held)?;
    let mut deployment = Deployment::new("ab", bound)?;
    let mut sent = Vec::new();
    for (counter, ops) in field.send(count) {
        sent.extend(ops.iter().cloned());
        deployment.check(me, &ops)?;
        deployment.queue(me, counter, ops);
    }
    let folded = deployment.fold()?;
    let index = folded.records.first().map(|(own, _, _, _)| *own);
    field
        .apply(&[], folded.made.clone(), folded.router.clone(), index)
        .map_err(held)?;
    let mut ops = Vec::new();
    for op in sent {
        let Op::Insert { spans, text } = op else {
            ops.push(op);
            continue;
        };
        let mut each = text.chars();
        for span in spans {
            for k in 0..span.len {
                let char = each.next().ok_or("a span past its text")?;
                ops.push(Op::Insert {
                    spans: vec![Span {
                        run: Run::clone(&span.run),
                        off: span.off + i64::try_from(k).map_err(|_| "an offset")?,
                        len: 1,
                    }],
                    text: char.to_string(),
                });
            }
        }
    }
    let router = folded.router;
    let (apply, done) = HEAP.measure(|| {
        field.apply(
            &[(index.unwrap_or(0), None, ops.as_slice())],
            Vec::new(),
            router,
            index,
        )
    });
    done.map_err(held)?;
    Ok(json!({
        "held": "runs",
        "case": "own",
        "chars": chars,
        "chunkBytes": bound.bytes,
        "same": field.render() == pasted,
        "applyBytes/char": ratio(usize::try_from(apply.allocated).unwrap_or(usize::MAX), chars),
    }))
}

/// `records` one-char inserts, and as many writes of a count, each at the version the last left,
/// each record then minted and sent alone: the records a mint and a send step over a record
/// (item 8), and those a window at the head steps over (item 9).
fn steps(records: u32) -> Out<Json> {
    let mut text = Chars::seed(&".".repeat(2000)).map_err(held)?;
    for k in 0..records {
        text.insert(u64::from(k), "y").map_err(held)?;
    }
    let mut landings = 0;
    for _ in 0..records {
        landings += text.window(text.sequence, 0);
    }
    let text_windowed = text.windowed.get();
    let before = text.work.stepped;
    for _ in 0..records {
        text.mint(1, None).map_err(held)?;
        let count = text.size(ROW_BOUND).map_err(held)?;
        text.send(count);
    }
    let minted = text.work.stepped - before;
    let mut count = Containers::empty(Kind::Count).map_err(held)?;
    for k in 0..records {
        let version = count.sequence;
        let value = Value::Float64(f64::from(k) + 1.0);
        count
            .write(&value, version, 0, Mutation::default())
            .map_err(held)?;
    }
    let windowed = count.windowed.get();
    for _ in 0..records {
        count.mint(1);
        let n = count.size(ROW_BOUND).map_err(held)?;
        count.send(n);
    }
    let per = |n: u64| ratio(usize::try_from(n).unwrap_or(usize::MAX), records as usize);
    Ok(json!({
        "held": "runs",
        "case": "steps",
        "records": records,
        "textMintSteps/record": per(minted),
        "countMintSteps/record": per(count.folds.stepped),
        "textWindowSteps/call": per(text_windowed),
        "textWindowLandings": landings,
        "countWindowSteps/write": per(windowed),
    }))
}

pub(super) fn crowded(red: &mut Vec<String>) -> Out<()> {
    let mut field = Chars::seed("ab").map_err(held)?;
    field.view.crowd(1);
    let handles = field.view.handles();
    let placed = field.view.place_local(0, "xy").err();
    let inserted = field.insert(0, "xy").err();
    let line = json!({
        "held": "crowded",
        "placed": placed.as_ref().map(ToString::to_string),
        "inserted": inserted.as_ref().map(ToString::to_string),
        "handles": [handles, field.view.handles()],
        "records": field.records.is_empty(),
        "text": field.render(),
    });
    println!("{line}");
    let refused = |error: &Option<storage::StorageError>| {
        matches!(
            error,
            Some(storage::StorageError::Inadmissible(
                storage::Refusal::LimitExceeded,
                _
            ))
        )
    };
    if !refused(&placed) || !refused(&inserted) {
        red.push(
            "crowded: a local write past the index bound is not refused limitExceeded".to_owned(),
        );
    }
    if field.view.handles() != handles || !field.records.is_empty() || field.render() != "ab" {
        red.push("crowded: a refused local write placed cells".to_owned());
    }
    Ok(())
}

pub(super) fn run(red: &mut Vec<String>) -> Out<()> {
    let mut rows = Vec::new();
    for chars in [10_000, 100_000] {
        let deleted = cycle("delete", &"a".repeat(chars), "", chars)?;
        let pasted = cycle("paste", "ab", &format!("a{}b", "x".repeat(chars)), chars)?;
        println!("{deleted}\n{pasted}");
        rows.push((deleted, pasted));
    }
    let small = steps(1_000)?;
    let large = steps(10_000)?;
    println!("{small}\n{large}");
    super::held::grown(
        red,
        "runs steps",
        &small,
        &large,
        &[
            "textMintSteps/record",
            "countMintSteps/record",
            "textWindowSteps/call",
            "countWindowSteps/write",
        ],
    );
    let small = own(10_000, BOUND)?;
    let large = own(10_000, bound(BOUND.bytes * 10))?;
    println!("{small}\n{large}");
    super::held::grown(red, "runs own", &small, &large, &["applyBytes/char"]);
    for line in [&small, &large] {
        if line.get("same") != Some(&Json::Bool(true)) {
            red.push("runs own: the landed paste renders other than written".to_owned());
        }
    }
    if let [(d1, p1), (d2, p2)] = rows.as_slice() {
        for (name, small, large) in [("delete", d1, d2), ("paste", p1, p2)] {
            super::held::grown(
                red,
                &format!("runs {name}"),
                small,
                large,
                &[
                    "writeBytes/char",
                    "mintBytes/char",
                    "applyBytes/char",
                    "forgetBytes/char",
                ],
            );
            for line in [small, large] {
                if line.get("same") != Some(&Json::Bool(true)) {
                    red.push(format!("runs {name}: the field renders other than written"));
                }
            }
        }
    }
    Ok(())
}
