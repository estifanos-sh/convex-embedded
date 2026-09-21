//! Delivering one more group must cost the group, not the document. Two writers each hold their
//! own clock, so nothing after the first exchange is a delivery prefix for the other: every mark
//! and every retraction a concurrent author writes freezes its view against a state the engine
//! has already moved past. Rebuilding that view from the history is what made a bold toggle in a
//! long document cost the whole document.

use std::time::Instant;

use merge::{
    engine::Engine,
    protocol::{
        CanonicalValue, Container, ContainerKind, ContainerOwner, Group, MarkBoundaryAffinity,
        Operation, TextMarkAffinity,
    },
};

const A: [u8; 16] = [0xaa; 16];
const B: [u8; 16] = [0xbb; 16];

struct Writer {
    actor: [u8; 16],
    counter: u64,
}

impl Writer {
    fn group(&mut self, engine: &Engine, operations: Vec<Operation>) -> Group {
        let id = format!("{}:{}", merge::bytes::hex(&self.actor), self.counter);
        let group = Group {
            id: id.clone(),
            actor_id: merge::bytes::hex(&self.actor),
            counter: self.counter.to_string(),
            epoch: "1".to_owned(),
            dependency_group_ids: Vec::new(),
            context_root: engine.context_root(),
            context: engine.context_leaves().unwrap_or_default(),
            operations: operations
                .into_iter()
                .enumerate()
                .map(|(ordinal, operation)| with_id(operation, &format!("{id}:{ordinal}")))
                .collect(),
        };
        self.counter += 1;
        group
    }
}

fn with_id(operation: Operation, id: &str) -> Operation {
    match operation {
        Operation::ContainerCreate { kind, owner, .. } => Operation::ContainerCreate {
            id: id.to_owned(),
            kind,
            owner,
        },
        Operation::MapAssign {
            container_id,
            key,
            value,
            ..
        } => Operation::MapAssign {
            id: id.to_owned(),
            container_id,
            key,
            value,
        },
        Operation::MapRetract {
            container_id, key, ..
        } => Operation::MapRetract {
            id: id.to_owned(),
            container_id,
            key,
        },
        Operation::TextInsert {
            container_id,
            after_scalar_id,
            text,
            ..
        } => Operation::TextInsert {
            id: id.to_owned(),
            container_id,
            after_scalar_id,
            text,
        },
        Operation::TextMarkAssign {
            container_id,
            scalar_ids,
            key,
            value,
            affinity,
            ..
        } => Operation::TextMarkAssign {
            id: id.to_owned(),
            container_id,
            scalar_ids,
            key,
            value,
            affinity,
        },
        other => other,
    }
}

fn engine() -> Engine {
    Engine::new(
        "1",
        &[Container {
            id: "root".to_owned(),
            kind: ContainerKind::Map,
        }],
    )
    .expect("engine")
}

/// A document of `blocks` paragraphs of `chars` scalars each, written by `a` alone.
fn document(
    engine: &mut Engine,
    a: &mut Writer,
    blocks: usize,
    chars: usize,
    history: &mut Vec<Group>,
) -> Vec<String> {
    let mut paragraphs = Vec::new();
    for block in 0..blocks {
        let create = a.group(
            engine,
            vec![Operation::ContainerCreate {
                id: String::new(),
                kind: ContainerKind::Text,
                owner: ContainerOwner {
                    operation_id: format!("{}:{}:1", merge::bytes::hex(&A), a.counter),
                    path: Vec::new(),
                },
            }],
        );
        let container = create.operations[0].id().to_owned();
        let create = Group {
            operations: vec![
                create.operations[0].clone(),
                Operation::MapAssign {
                    id: format!("{}:1", create.id),
                    container_id: "root".to_owned(),
                    key: format!("block-{block}"),
                    value: CanonicalValue::Container {
                        container_id: container.clone(),
                        kind: ContainerKind::Text,
                    },
                },
            ],
            ..create
        };
        engine.deliver(&create).expect("create block");
        history.push(create);
        let text = a.group(
            engine,
            vec![Operation::TextInsert {
                id: String::new(),
                container_id: container.clone(),
                after_scalar_id: None,
                text: "x".repeat(chars),
            }],
        );
        engine.deliver(&text).expect("fill block");
        history.push(text);
        paragraphs.push(container);
    }
    paragraphs
}

/// The sample at `percent` of the sorted run, `percent` in hundredths.
fn percentile(samples: &mut [u128], percent: usize) -> u128 {
    samples.sort_unstable();
    samples[(samples.len() - 1) * percent / 100]
}

/// `b` marks a run in the last paragraph while `a` keeps typing in the first, so every group of
/// `b`'s is concurrent with one of `a`'s. Measured at two document sizes; the second is eight
/// times the first and must not cost more than twice as much per group.
fn concurrent_marks_cost(blocks: usize, chars: usize) -> u128 {
    let mut engine = engine();
    let mut a = Writer {
        actor: A,
        counter: 0,
    };
    let mut b = Writer {
        actor: B,
        counter: 0,
    };
    let paragraphs = document(&mut engine, &mut a, blocks, chars, &mut Vec::new());
    let last = paragraphs.last().expect("a paragraph").clone();
    let first_scalar = |engine: &Engine, container: &str| {
        engine
            .materialized()
            .plain_text(container)
            .expect("text")
            .first()
            .expect("a scalar")
            .scalar_id
            .clone()
    };
    let mut b_engine = engine.clone();
    let mut samples = Vec::new();
    for round in 0..64 {
        let typed = a.group(
            &engine,
            vec![Operation::TextInsert {
                id: String::new(),
                container_id: paragraphs[0].clone(),
                after_scalar_id: Some(first_scalar(&engine, &paragraphs[0])),
                text: "y".to_owned(),
            }],
        );
        engine.deliver(&typed).expect("a types");
        let target = first_scalar(&b_engine, &last);
        let marked = b.group(
            &b_engine,
            vec![
                Operation::TextMarkAssign {
                    id: String::new(),
                    container_id: last.clone(),
                    scalar_ids: vec![target],
                    key: "bold".to_owned(),
                    value: CanonicalValue::Boolean {
                        value: round % 2 == 0,
                    },
                    affinity: Some(TextMarkAffinity {
                        start: MarkBoundaryAffinity::Expand,
                        end: MarkBoundaryAffinity::Expand,
                    }),
                },
                Operation::MapRetract {
                    id: String::new(),
                    container_id: "root".to_owned(),
                    key: format!("missing-{round}"),
                },
            ],
        );
        b_engine.deliver(&marked).expect("b marks");
        let started = Instant::now();
        engine.deliver(&marked).expect("a receives b's mark");
        samples.push(started.elapsed().as_micros());
        b_engine.deliver(&typed).expect("b receives a's keystroke");
    }
    let p50 = percentile(&mut samples, 50);
    println!(
        "concurrent mark @ {blocks}x{chars}: p50={p50}us max={}us",
        percentile(&mut samples, 100)
    );
    p50
}

#[test]
fn a_concurrent_mark_costs_the_same_in_a_document_eight_times_larger() {
    let small = concurrent_marks_cost(25, 40);
    let large = concurrent_marks_cost(200, 40);
    assert!(
        large <= small.max(20) * 2,
        "a concurrent mark grew with the document: {small}us at 25 blocks, {large}us at 200"
    );
}

#[test]
fn replaying_a_history_costs_its_groups() {
    let mut engine = engine();
    let mut a = Writer {
        actor: A,
        counter: 0,
    };
    let mut groups = Vec::new();
    let paragraphs = document(&mut engine, &mut a, 1, 1, &mut groups);
    let mut anchor = engine
        .materialized()
        .plain_text(&paragraphs[0])
        .expect("text")[0]
        .scalar_id
        .clone();
    for _ in 0..3000 {
        let typed = a.group(
            &engine,
            vec![Operation::TextInsert {
                id: String::new(),
                container_id: paragraphs[0].clone(),
                after_scalar_id: Some(anchor.clone()),
                text: "y".to_owned(),
            }],
        );
        engine.deliver(&typed).expect("type");
        anchor = format!("{}/0", typed.operations[0].id());
        groups.push(typed);
    }
    // A fresh thread has none of the trie chains this thread derived while authoring: what a
    // replica opening the field cold pays.
    let elapsed = std::thread::spawn(move || {
        let started = Instant::now();
        let mut replay = self::engine();
        for group in &groups {
            replay.deliver(group).expect("replay");
        }
        (started.elapsed(), groups.len())
    })
    .join()
    .expect("replay thread");
    let (elapsed, count) = elapsed;
    let groups = vec![(); count];
    println!(
        "replay of {} groups: {:?} ({:?}/group)",
        groups.len(),
        elapsed,
        elapsed / u32::try_from(groups.len()).unwrap_or(u32::MAX)
    );
}
