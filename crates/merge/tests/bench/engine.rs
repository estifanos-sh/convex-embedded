//! Delivering one more group must cost the group, not the document. Two writers each hold their
//! own clock, so nothing after the first exchange is a delivery prefix for the other: every mark
//! and every retraction a concurrent author writes freezes its view against a state the engine
//! has already moved past. Rebuilding that view from the history is what made a bold toggle in a
//! long document cost the whole document.

use std::time::Instant;

use merge::{
    engine::Engine,
    protocol::{
        Address, CanonicalValue, ContainerKind, Group, MarkBoundaryAffinity, Operation,
        TextMarkAffinity,
    },
    GroupId, OperationId, ScalarId,
};

use crate::HEAP;

/// Allocations and allocated bytes on this thread while `run` runs.
fn counted<R>(run: impl FnOnce() -> R) -> ((u64, u64), R) {
    let (usage, result) = HEAP.measure(run);
    ((usage.blocks, usage.allocated), result)
}

const A: [u8; 16] = [0xaa; 16];
const B: [u8; 16] = [0xbb; 16];

/// Operation `ordinal` of `group`.
fn op(group: GroupId, ordinal: usize) -> OperationId {
    OperationId::of(group, u16::try_from(ordinal).expect("an ordinal"))
}

/// The identity an operation carries until `Writer::group` names it.
fn unnamed() -> OperationId {
    op(GroupId::of(A, u64::MAX).expect("an actor"), 0)
}

struct Writer {
    actor: [u8; 16],
    counter: u64,
}

impl Writer {
    fn group(&mut self, engine: &Engine, operations: Vec<Operation>) -> Group {
        let identity = GroupId::of(self.actor, self.counter).expect("an actor");
        let group = Group {
            lineage: [0; 32],
            id: identity,
            context_root: engine.context_root(),
            witness: engine.context_witness(&self.actor),
            operations: operations
                .into_iter()
                .enumerate()
                .map(|(ordinal, operation)| with_id(operation, op(identity, ordinal)))
                .collect(),
        };
        self.counter += 1;
        group
    }
}

fn with_id(operation: Operation, id: OperationId) -> Operation {
    match operation {
        Operation::ContainerCreate { kind, owner, .. } => {
            Operation::ContainerCreate { id, kind, owner }
        }
        Operation::MapAssign {
            container_id,
            key,
            value,
            ..
        } => Operation::MapAssign {
            id,
            container_id,
            key,
            value,
        },
        Operation::MapRetract {
            container_id, key, ..
        } => Operation::MapRetract {
            id,
            container_id,
            key,
        },
        Operation::TextInsert {
            container_id,
            after_scalar_id,
            text,
            ..
        } => Operation::TextInsert {
            id,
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
            id,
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
    Engine::new(ContainerKind::Map)
}

/// A document of `blocks` paragraphs of `chars` scalars each, written by `a` alone.
fn document(
    engine: &mut Engine,
    a: &mut Writer,
    blocks: usize,
    chars: usize,
    history: &mut Vec<Group>,
) -> Vec<Address> {
    let mut paragraphs = Vec::new();
    for block in 0..blocks {
        let create = a.group(
            engine,
            vec![Operation::ContainerCreate {
                id: unnamed(),
                kind: ContainerKind::Text,
                owner: op(GroupId::of(A, a.counter).expect("an actor"), 1),
            }],
        );
        let container = create.operations[0].id();
        let create = Group {
            operations: vec![
                create.operations[0].clone(),
                Operation::MapAssign {
                    id: op(create.id, 1),
                    container_id: Address::Root,
                    key: format!("block-{block}"),
                    value: CanonicalValue::Container {
                        container_id: container,
                        kind: ContainerKind::Text,
                    },
                },
            ],
            ..create
        };
        engine.deliver(&create);
        history.push(create);
        let text = a.group(
            engine,
            vec![Operation::TextInsert {
                id: unnamed(),
                container_id: Address::Created(container),
                after_scalar_id: None,
                text: "x".repeat(chars),
            }],
        );
        engine.deliver(&text);
        history.push(text);
        paragraphs.push(Address::Created(container));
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
    let last = *paragraphs.last().expect("a paragraph");
    let first_scalar = |engine: &Engine, container: Address| {
        engine
            .materialized()
            .text_scalars(container, 0)
            .and_then(|mut scalars| scalars.next())
            .expect("a scalar")
            .scalar_id
    };
    let mut b_engine = engine.clone();
    let mut samples = Vec::new();
    for round in 0..64 {
        let typed = a.group(
            &engine,
            vec![Operation::TextInsert {
                id: unnamed(),
                container_id: paragraphs[0],
                after_scalar_id: Some(first_scalar(&engine, paragraphs[0])),
                text: "y".to_owned(),
            }],
        );
        engine.deliver(&typed);
        let target = first_scalar(&b_engine, last);
        let marked = b.group(
            &b_engine,
            vec![
                Operation::TextMarkAssign {
                    id: unnamed(),
                    container_id: last,
                    scalar_ids: vec![target],
                    key: "bold".to_owned(),
                    value: CanonicalValue::Boolean {
                        value: round % 2 == 0,
                    },
                    affinity: TextMarkAffinity {
                        start: MarkBoundaryAffinity::Expand,
                        end: MarkBoundaryAffinity::Expand,
                    },
                },
                Operation::MapRetract {
                    id: unnamed(),
                    container_id: Address::Root,
                    key: format!("missing-{round}"),
                },
            ],
        );
        b_engine.deliver(&marked);
        let ((allocations, _), ()) = counted(|| engine.deliver(&marked));
        samples.push(u128::from(allocations));
        b_engine.deliver(&typed);
    }
    let p50 = percentile(&mut samples, 50);
    println!(
        "cost matrix: concurrent mark text blocks={blocks}x{chars} allocations p50={p50} max={}",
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
        "a concurrent mark grew with the document: {small} allocations at 25 blocks, {large} at 200"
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
        .text_scalars(paragraphs[0], 0)
        .and_then(|mut scalars| scalars.next())
        .expect("a scalar")
        .scalar_id;
    for _ in 0..3000 {
        let typed = a.group(
            &engine,
            vec![Operation::TextInsert {
                id: unnamed(),
                container_id: paragraphs[0],
                after_scalar_id: Some(anchor),
                text: "y".to_owned(),
            }],
        );
        engine.deliver(&typed);
        anchor = ScalarId {
            operation_id: typed.operations[0].id(),
            scalar_offset: 0,
        };
        groups.push(typed);
    }
    // A fresh thread has none of the trie chains this thread derived while authoring: what a
    // replica opening the field cold pays.
    let elapsed = std::thread::spawn(move || {
        let started = Instant::now();
        let mut replay = self::engine();
        for group in &groups {
            replay.deliver(group);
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

/// The operations that write one editor block: a node whose map owns the block's text.
fn editor_block(
    group: GroupId,
    tree: OperationId,
    anchor: Option<OperationId>,
    ordinal: usize,
    line: usize,
) -> Vec<Operation> {
    let map = op(group, ordinal);
    let insert = op(group, ordinal + 1);
    let text = op(group, ordinal + 2);
    let content = op(group, ordinal + 3);
    vec![
        Operation::ContainerCreate {
            id: map,
            kind: ContainerKind::Map,
            owner: insert,
        },
        Operation::TreeInsert {
            id: insert,
            container_id: Address::Created(tree),
            parent_node_id: None,
            after_position_id: anchor,
            value: CanonicalValue::Container {
                container_id: map,
                kind: ContainerKind::Map,
            },
        },
        Operation::ContainerCreate {
            id: text,
            kind: ContainerKind::Text,
            owner: content,
        },
        Operation::MapAssign {
            id: content,
            container_id: Address::Created(map),
            key: "content".to_owned(),
            value: CanonicalValue::Container {
                container_id: text,
                kind: ContainerKind::Text,
            },
        },
        Operation::MapAssign {
            id: op(group, ordinal + 4),
            container_id: Address::Created(map),
            key: "type".to_owned(),
            value: CanonicalValue::String {
                value: "paragraph".to_owned(),
            },
        },
        Operation::TextInsert {
            id: op(group, ordinal + 5),
            container_id: Address::Created(text),
            after_scalar_id: None,
            text: format!("line {line} of the pasted document"),
        },
    ]
}

/// The editor's document: a tree under the root whose nodes each own a map that owns a text,
/// written `per_group` blocks at a time the way a paste lands.
fn editor_history(blocks: usize, per_group: usize) -> Vec<Group> {
    let mut engine = engine();
    let mut a = Writer {
        actor: A,
        counter: 0,
    };
    let mut history = Vec::new();
    let first = GroupId::of(A, 0).expect("an actor");
    let tree = op(first, 0);
    let mut operations = vec![
        Operation::ContainerCreate {
            id: tree,
            kind: ContainerKind::Tree,
            owner: op(first, 1),
        },
        Operation::MapAssign {
            id: op(first, 1),
            container_id: Address::Root,
            key: "blocks".to_owned(),
            value: CanonicalValue::Container {
                container_id: tree,
                kind: ContainerKind::Tree,
            },
        },
    ];
    let mut anchor = None;
    let mut written = 0;
    let mut current = first;
    while written < blocks {
        let block = editor_block(current, tree, anchor, operations.len(), written);
        let insert = block[1].id();
        operations.extend(block);
        anchor = Some(insert);
        written += 1;
        if written % per_group == 0 || written == blocks {
            let group = Group {
                lineage: [0; 32],
                id: GroupId::of(a.actor, a.counter).expect("an actor"),
                context_root: engine.context_root(),
                witness: engine.context_witness(&A),
                operations: std::mem::take(&mut operations),
            };
            engine.deliver(&group);
            history.push(group);
            a.counter += 1;
            current = GroupId::of(A, a.counter).expect("an actor");
        }
    }
    history
}

#[test]
fn replaying_a_pasted_document_costs_its_blocks_not_their_square() {
    let cost = |blocks: usize| {
        let history = editor_history(blocks, 16);
        std::thread::spawn(move || {
            counted(|| {
                let mut replay = self::engine();
                for group in &history {
                    replay.deliver(group);
                }
            })
            .0
        })
        .join()
        .expect("replay thread")
    };
    let small = cost(125);
    let large = cost(500);
    println!(
        "cost matrix: replay editor blocks=125 allocations={} bytes={} | blocks=500 allocations={} bytes={}",
        small.0, small.1, large.0, large.1
    );
    assert!(
        large.0 < small.0 * 8 && large.1 < small.1 * 8,
        "replaying four times the blocks cost more than eight times as much: {small:?} vs {large:?}"
    );
}

#[test]
#[ignore = "a long replay to sample under a profiler"]
fn profile_editor_replay() {
    let history = editor_history(4_000, 16);
    for _ in 0..2 {
        let mut replay = self::engine();
        for group in &history {
            replay.deliver(group);
        }
    }
}
