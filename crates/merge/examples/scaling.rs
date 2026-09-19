//! What the engine costs against what the reference costs, as history grows.
//!
//! Two shapes are measured, because they answer different questions. `build` folds the whole
//! history and reads once: it is the cost of catching up. `edit` reads after every applied
//! operation, which is what an index-addressed text edit actually does — an index has to become a
//! causal anchor before it can be authored, so the field is read on every keystroke.
//!
//! Run with `cargo run --release -p merge --example scaling`.

#[path = "../tests/support/reference.rs"]
mod reference;

#[path = "../tests/support/protocol.rs"]
mod protocol;

use std::time::{Duration, Instant};

use crate::protocol::{
    CanonicalValue, Container, ContainerKind, Group, MarkBoundaryAffinity, Operation, Scenario,
    TextMarkAffinity,
};

fn container(id: &str, kind: ContainerKind) -> Container {
    Container {
        id: id.to_owned(),
        kind,
    }
}

fn scenario(containers: Vec<Container>, groups: Vec<Group>) -> Scenario {
    Scenario {
        law: "engine.scaling".to_owned(),
        name: "scaling".to_owned(),
        epoch: "1".to_owned(),
        containers,
        groups,
        deliveries: Vec::new(),
        prefixes: Vec::new(),
        expected: serde_json::Value::Null,
    }
}

fn group(index: usize, operations: Vec<Operation>) -> Group {
    Group {
        id: format!("a:{index}"),
        actor_id: "alice".to_owned(),
        counter: index.to_string(),
        epoch: "1".to_owned(),
        dependency_group_ids: if index == 1 {
            Vec::new()
        } else {
            vec![format!("a:{}", index - 1)]
        },
        context_root: None,
        context: Vec::new(),
        operations,
    }
}

/// One writer appending a character at a time, optionally marking a short run every eighth group.
fn text_history(length: usize, marked: bool) -> Scenario {
    let mut groups = Vec::new();
    for index in 1..=length {
        let anchor = (index > 1).then(|| format!("a:{}:0/0", index - 1));
        let mut operations = vec![Operation::TextInsert {
            id: format!("a:{index}:0"),
            container_id: "tx".to_owned(),
            after_scalar_id: anchor,
            text: "x".to_owned(),
        }];
        if marked && index % 8 == 0 && index >= 3 {
            operations.push(Operation::TextMarkAssign {
                id: format!("a:{index}:1"),
                container_id: "tx".to_owned(),
                scalar_ids: (index - 2..=index)
                    .map(|at| format!("a:{at}:0/0"))
                    .collect(),
                key: format!("k{}", index % 3),
                value: CanonicalValue::Boolean { value: true },
                affinity: Some(TextMarkAffinity {
                    start: MarkBoundaryAffinity::Fixed,
                    end: MarkBoundaryAffinity::Expand,
                }),
            });
        }
        groups.push(group(index, operations));
    }
    scenario(vec![container("tx", ContainerKind::Text)], groups)
}

/// A map whose keys are reassigned and occasionally retracted: the unordered families, with the
/// frozen-coverage path that a retraction goes through.
fn map_history(length: usize) -> Scenario {
    let mut groups = Vec::new();
    for index in 1..=length {
        let key = format!("k{}", index % 16);
        let operation = if index % 7 == 0 {
            Operation::MapRetract {
                id: format!("a:{index}:0"),
                container_id: "mp".to_owned(),
                key,
            }
        } else {
            Operation::MapAssign {
                id: format!("a:{index}:0"),
                container_id: "mp".to_owned(),
                key,
                value: CanonicalValue::Integer {
                    value: index.to_string(),
                },
            }
        };
        groups.push(group(index, vec![operation]));
    }
    scenario(vec![container("mp", ContainerKind::Map)], groups)
}

fn delivery(scenario: &Scenario) -> Vec<String> {
    scenario
        .groups
        .iter()
        .map(|group| group.id.clone())
        .collect()
}

fn reference_build(scenario: &Scenario, delivery: &[String]) -> Duration {
    let start = Instant::now();
    let value = reference::evaluate(scenario, delivery);
    std::hint::black_box(value);
    start.elapsed()
}

fn reference_edit(scenario: &Scenario, delivery: &[String]) -> Duration {
    let start = Instant::now();
    for length in 1..=delivery.len() {
        let value = reference::evaluate(scenario, &delivery[..length]);
        std::hint::black_box(value);
    }
    start.elapsed()
}

fn engine_build(scenario: &Scenario, delivery: &[String]) -> Duration {
    let start = Instant::now();
    let value = protocol::evaluate(scenario, delivery).expect("engine answers");
    std::hint::black_box(value);
    start.elapsed()
}

fn engine_edit(scenario: &Scenario, delivery: &[String]) -> Duration {
    let definitions: std::collections::HashMap<&str, &Group> = scenario
        .groups
        .iter()
        .map(|group| (group.id.as_str(), group))
        .collect();
    let start = Instant::now();
    let mut engine =
        merge::Engine::new(&scenario.epoch, &scenario.containers).expect("engine opens");
    for id in delivery {
        engine
            .deliver(definitions[id.as_str()])
            .expect("engine accepts");
        std::hint::black_box(engine.observe());
    }
    start.elapsed()
}

/// Applying alone, with no read: the cost the engine adds per operation once the reader is paged
/// rather than whole-value.
fn engine_apply(scenario: &Scenario, delivery: &[String]) -> Duration {
    let definitions: std::collections::HashMap<&str, &Group> = scenario
        .groups
        .iter()
        .map(|group| (group.id.as_str(), group))
        .collect();
    let start = Instant::now();
    let mut engine =
        merge::Engine::new(&scenario.epoch, &scenario.containers).expect("engine opens");
    for id in delivery {
        engine
            .deliver(definitions[id.as_str()])
            .expect("engine accepts");
    }
    std::hint::black_box(engine.observe());
    start.elapsed()
}

fn micros(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1e6
}

fn table(title: &str, sizes: &[usize], build: impl Fn(usize) -> Scenario, edits: bool) {
    println!("\n## {title}");
    println!("| ops | reference | x | engine | x | ratio |");
    println!("| --- | --- | --- | --- | --- | --- |");
    let mut previous: Option<(f64, f64)> = None;
    for size in sizes {
        let scenario = build(*size);
        let delivery = delivery(&scenario);
        let (reference, engine) = if edits {
            (
                micros(reference_edit(&scenario, &delivery)),
                micros(engine_edit(&scenario, &delivery)),
            )
        } else {
            (
                micros(reference_build(&scenario, &delivery)),
                micros(engine_build(&scenario, &delivery)),
            )
        };
        let growth = |now: f64, before: Option<f64>| {
            before.map_or_else(|| "-".to_owned(), |old| format!("{:.1}", now / old))
        };
        println!(
            "| {size} | {reference:.0} us | {} | {engine:.0} us | {} | {:.1}x |",
            growth(reference, previous.map(|(value, _)| value)),
            growth(engine, previous.map(|(_, value)| value)),
            reference / engine
        );
        previous = Some((reference, engine));
    }
}

fn apply_only(sizes: &[usize]) {
    println!("\n## text, engine apply only (no read per operation)");
    println!("| ops | engine apply | x | per op |");
    println!("| --- | --- | --- | --- |");
    let mut previous: Option<f64> = None;
    for size in sizes {
        let scenario = text_history(*size, false);
        let delivery = delivery(&scenario);
        let elapsed = micros(engine_apply(&scenario, &delivery));
        println!(
            "| {size} | {elapsed:.0} us | {} | {:.2} us |",
            previous.map_or_else(|| "-".to_owned(), |old| format!("{:.1}", elapsed / old)),
            elapsed / f64::from(u32::try_from(*size).unwrap())
        );
        previous = Some(elapsed);
    }
}

fn main() {
    let sizes = [200_usize, 400, 800, 1600];
    table(
        "text, read after every operation",
        &sizes,
        |size| text_history(size, false),
        true,
    );
    table(
        "text, whole history then one read",
        &sizes,
        |size| text_history(size, false),
        false,
    );
    let marked = [100_usize, 200, 400, 800];
    table(
        "marked text, read after every operation",
        &marked,
        |size| text_history(size, true),
        true,
    );
    table(
        "map with retractions, read after every operation",
        &sizes,
        map_history,
        true,
    );
    apply_only(&[200, 400, 800, 1600, 3200, 6400]);
}
