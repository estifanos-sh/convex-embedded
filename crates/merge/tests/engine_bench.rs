//! Delivering one more group must cost the group, not the document. Two writers each hold their
//! own clock, so nothing after the first exchange is a delivery prefix for the other: every mark
//! and every retraction a concurrent author writes freezes its view against a state the engine
//! has already moved past. Rebuilding that view from the history is what made a bold toggle in a
//! long document cost the whole document.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::time::Instant;

use merge::{
    engine::Engine,
    protocol::{
        CanonicalValue, Container, ContainerKind, ContainerOwner, Group, MarkBoundaryAffinity,
        Operation, TextMarkAffinity,
    },
};

thread_local! {
    static ALLOCATIONS: Cell<u64> = const { Cell::new(0) };
    static BYTES: Cell<u64> = const { Cell::new(0) };
}

/// Counts what this thread allocates, so a gate reads the work a delivery did rather than the
/// time a loaded machine gave it.
struct Counting;

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS
            .try_with(|count| count.set(count.get() + 1))
            .unwrap_or_default();
        BYTES
            .try_with(|bytes| bytes.set(bytes.get() + layout.size() as u64))
            .unwrap_or_default();
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCATIONS
            .try_with(|count| count.set(count.get() + 1))
            .unwrap_or_default();
        BYTES
            .try_with(|bytes| bytes.set(bytes.get() + new_size as u64))
            .unwrap_or_default();
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// Allocations and allocated bytes on this thread while `run` runs.
fn counted<R>(run: impl FnOnce() -> R) -> ((u64, u64), R) {
    let allocations = ALLOCATIONS.with(Cell::get);
    let bytes = BYTES.with(Cell::get);
    let result = run();
    (
        (
            ALLOCATIONS.with(Cell::get) - allocations,
            BYTES.with(Cell::get) - bytes,
        ),
        result,
    )
}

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
        let ((allocations, _), ()) =
            counted(|| engine.deliver(&marked).expect("a receives b's mark"));
        samples.push(u128::from(allocations));
        b_engine.deliver(&typed).expect("b receives a's keystroke");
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

/// The operations that write one editor block: a node whose map owns the block's text.
fn editor_block(
    group_id: &str,
    tree: &str,
    anchor: Option<&str>,
    ordinal: usize,
    line: usize,
) -> Vec<Operation> {
    let map = format!("{group_id}:{ordinal}");
    let insert = format!("{group_id}:{}", ordinal + 1);
    let text = format!("{group_id}:{}", ordinal + 2);
    vec![
        Operation::ContainerCreate {
            id: map.clone(),
            kind: ContainerKind::Map,
            owner: ContainerOwner {
                operation_id: insert.clone(),
                path: Vec::new(),
            },
        },
        Operation::TreeInsert {
            id: insert.clone(),
            container_id: tree.to_owned(),
            node_id: insert,
            parent_node_id: None,
            after_position_id: anchor.map(str::to_owned),
            value: CanonicalValue::Container {
                container_id: map.clone(),
                kind: ContainerKind::Map,
            },
        },
        Operation::ContainerCreate {
            id: text.clone(),
            kind: ContainerKind::Text,
            owner: ContainerOwner {
                operation_id: format!("{group_id}:{}", ordinal + 3),
                path: Vec::new(),
            },
        },
        Operation::MapAssign {
            id: format!("{group_id}:{}", ordinal + 3),
            container_id: map.clone(),
            key: "content".to_owned(),
            value: CanonicalValue::Container {
                container_id: text.clone(),
                kind: ContainerKind::Text,
            },
        },
        Operation::MapAssign {
            id: format!("{group_id}:{}", ordinal + 4),
            container_id: map,
            key: "type".to_owned(),
            value: CanonicalValue::String {
                value: "paragraph".to_owned(),
            },
        },
        Operation::TextInsert {
            id: format!("{group_id}:{}", ordinal + 5),
            container_id: text,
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
    let actor = merge::bytes::hex(&A);
    let first = format!("{actor}:0");
    let tree = format!("{first}:0");
    let mut operations = vec![
        Operation::ContainerCreate {
            id: tree.clone(),
            kind: ContainerKind::Tree,
            owner: ContainerOwner {
                operation_id: format!("{first}:1"),
                path: Vec::new(),
            },
        },
        Operation::MapAssign {
            id: format!("{first}:1"),
            container_id: "root".to_owned(),
            key: "blocks".to_owned(),
            value: CanonicalValue::Container {
                container_id: tree.clone(),
                kind: ContainerKind::Tree,
            },
        },
    ];
    let mut anchor: Option<String> = None;
    let mut written = 0;
    let mut group_id = first.clone();
    while written < blocks {
        let block = editor_block(
            &group_id,
            &tree,
            anchor.as_deref(),
            operations.len(),
            written,
        );
        let insert = block[1].id().to_owned();
        operations.extend(block);
        anchor = Some(insert);
        written += 1;
        if written % per_group == 0 || written == blocks {
            let group = Group {
                id: group_id.clone(),
                actor_id: actor.clone(),
                counter: a.counter.to_string(),
                epoch: "1".to_owned(),
                dependency_group_ids: Vec::new(),
                context_root: engine.context_root(),
                context: engine.context_leaves().unwrap_or_default(),
                operations: std::mem::take(&mut operations),
            };
            engine.deliver(&group).expect("editor group");
            history.push(group);
            a.counter += 1;
            group_id = format!("{actor}:{}", a.counter);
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
                    replay.deliver(group).expect("replay");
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
            replay.deliver(group).expect("replay");
        }
    }
}
