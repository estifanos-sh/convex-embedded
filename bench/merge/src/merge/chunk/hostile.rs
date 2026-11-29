//! The hostile span: one row naming 1,000,000 offsets of a run over a chunk of 10 chars in 10
//! segments, as a delete and as a mark. A span's length is bounded only by its message, so the
//! fold's cost must be the segments it holds in the span's range (Principle 7), never the length.

use std::rc::Rc;

use sequence::chunk::fold::Bound;
use sequence::chunk::key::El;
use sequence::chunk::op::Op;
use sequence::chunk::text::Span;
use serde_json::json;
use value::Value;

use super::world::{Dev, Out, Random, World, writer};

pub(super) const LENGTH: usize = 1_000_000;

/// A container of 5 seed chars with a char typed after each, folded: 10 chars in 10 segments.
fn ten() -> Out<World> {
    let bound = Bound {
        bytes: usize::MAX,
        chars: usize::MAX,
        runs: usize::MAX,
    };
    let mut world = World::new(5, bound, Random::new(1), 0.0)?;
    let mut d = Dev::new(1, &world)?;
    for at in [1, 3, 5, 7, 9] {
        d.kind(&mut world, at, 1)?;
    }
    d.send(&mut world, usize::MAX)?;
    world.fold()?;
    Ok(world)
}

fn row(world: &mut World, op: &Op) -> serde_json::Value {
    let chars = world.field.text().chars();
    let segments = world.field.text().segs.len();
    let before = world.field.walked;
    let hostile = writer(99);
    let mut writers = std::mem::take(&mut world.writers);
    let folded = world.field.fold(
        &[(std::slice::from_ref(&hostile), std::slice::from_ref(op))],
        &mut writers,
    );
    world.writers = writers;
    if let Err(error) = folded {
        return json!({ "chars": chars, "segments": segments, "error": error });
    }
    let head = match world.field.head() {
        Ok(head) => head,
        Err(error) => return json!({ "chars": chars, "segments": segments, "error": error }),
    };
    let walked = world.field.walked - before;
    json!({
        "chars": chars,
        "segments": segments,
        "walked": walked,
        "charsAfter": head.text.chars(),
        "stretchesAfter": head.marks.stretches.len(),
    })
}

pub(super) fn run() -> Out<serde_json::Value> {
    let span = Span {
        run: Rc::from([El::inc(1)].as_slice()),
        off: 0,
        len: LENGTH,
    };
    let mut world = ten()?;
    let delete = row(
        &mut world,
        &Op::Delete {
            spans: vec![span.clone()],
        },
    );
    let mut world = ten()?;
    let mark = row(
        &mut world,
        &Op::Mark {
            key: "b".to_owned(),
            value: Some(Value::Boolean(true)),
            spans: vec![span],
        },
    );
    Ok(json!({ "hostile": LENGTH, "delete": delete, "mark": mark }))
}
