//! A projection records each inert reference once in work linear in the references it meets,
//! many of them met again: the lookups grow no faster than the references, and the listing is each
//! one once, in the order the walk first met it.

use hegel::generators as gs;
use hegel::{Hegel, TestCase};
use serde_json::{json, Value as JsonValue};
use testkit::{Dimension, Scaling, Shape, Work};

use crate::support;

/// A root map whose entries name `distinct` containers the table does not hold, `met` times in
/// all, in an order the stride permutes; answers the table and the ids in the order they are met.
fn table(distinct: usize, met: usize, stride: usize) -> (JsonValue, Vec<String>) {
    let order: Vec<String> = (0..met)
        .map(|at| format!("missing-{}", at.wrapping_mul(stride) % distinct))
        .collect();
    let entries: Vec<JsonValue> = order
        .iter()
        .enumerate()
        .map(|(at, id)| {
            json!({
                "key": format!("k{at:06}"),
                "value": {"type": "container", "containerId": id},
            })
        })
        .collect();
    let table = json!({"root": {"kind": "map", "entries": entries}});
    (table, order)
}

/// The inert listing and lookups of a projection over `distinct` references met `repeat` times
/// each, checked against the first-met order.
fn projected(shape: &Shape, stride: usize) -> Work {
    let (distinct, repeat) = (shape.count("distinct"), shape.count("repeat"));
    let (table, order) = table(distinct, distinct * repeat, stride);
    let (inert, work) = storage::testkit::projection(&table, "root").expect("projection");
    let mut expected: Vec<&String> = Vec::new();
    for id in &order {
        if !expected.contains(&id) {
            expected.push(id);
        }
    }
    let listed: Vec<&String> = inert.iter().map(|(id, _)| id).collect();
    assert_eq!(
        listed, expected,
        "the listing is not each reference once, first met first"
    );
    assert!(inert.iter().all(|(_, reason)| reason == "unknownReference"));
    Work::new().with("work", work)
}

#[test]
fn a_projection_lists_its_inert_references_in_linear_work_as_it_scales() {
    let scaling = Scaling::new(&[
        Dimension::linear("distinct", 30, 307),
        Dimension::linear("repeat", 1, 4),
    ])
    .slack("work", 64);
    Hegel::new(|tc: TestCase| {
        // A stride sharing no factor with the count permutes every reference into the walk.
        let stride = tc.draw(gs::integers::<usize>().min_value(1).max_value(10_000)) * 2 + 1;
        scaling.check(&tc, &mut |shape| projected(shape, stride));
    })
    .settings(support::settings(8))
    .run();
}
