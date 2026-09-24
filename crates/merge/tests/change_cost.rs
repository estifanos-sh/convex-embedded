//! Deriving the change one delivered group makes costs the same however long the field's history
//! is, for every operation shape that neither publishes nor retires a container.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use merge::change::{ChangeOrigin, OrdinaryKindTag, OrdinaryOrigin, OriginSource};
use merge::protocol::{CanonicalValue, Container, ContainerKind, Group, Operation};
use merge::Engine;

thread_local! {
    static CALLS: Cell<usize> = const { Cell::new(0) };
}

struct Counting;

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        CALLS.with(|calls| calls.set(calls.get() + 1));
        unsafe { System.alloc(layout) }
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        CALLS.with(|calls| calls.set(calls.get() + 1));
        unsafe { System.realloc(pointer, layout, size) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        unsafe { System.dealloc(pointer, layout) };
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

const ACTOR: &str = "a11ce00000000000000000000000000a";

fn string(value: &str) -> CanonicalValue {
    CanonicalValue::String {
        value: value.to_owned(),
    }
}

struct History {
    engine: Engine,
    counter: u64,
}

impl History {
    fn new() -> Self {
        let containers = [
            ("seq", ContainerKind::Sequence),
            ("tree", ContainerKind::Tree),
            ("map", ContainerKind::Map),
        ]
        .map(|(id, kind)| Container {
            id: id.to_owned(),
            kind,
        });
        Self {
            engine: Engine::new("1", &containers).expect("engine"),
            counter: 0,
        }
    }

    fn next(&mut self, operation: impl FnOnce(String) -> Operation) -> Group {
        self.counter += 1;
        let counter = self.counter;
        Group {
            id: format!("{ACTOR}:{counter}"),
            actor_id: ACTOR.to_owned(),
            counter: counter.to_string(),
            epoch: "1".to_owned(),
            dependency_group_ids: if counter > 1 {
                vec![format!("{ACTOR}:{}", counter - 1)]
            } else {
                Vec::new()
            },
            context_root: None,
            context: Vec::new(),
            operations: vec![operation(format!("{ACTOR}:{counter}:0"))],
        }
    }

    fn deliver(&mut self, operation: impl FnOnce(String) -> Operation) -> String {
        let group = self.next(operation);
        let id = group.operations[0].id().to_owned();
        self.engine.deliver(&group).expect("delivery");
        id
    }

    /// Allocations deriving the change of one more group.
    fn cost(&mut self, operation: impl FnOnce(String) -> Operation) -> usize {
        let group = self.next(operation);
        let mut after = self.engine.clone();
        after.deliver(&group).expect("delivery");
        let origin = ChangeOrigin::Ordinary(OrdinaryOrigin {
            source: OriginSource::Import,
            group_kind: OrdinaryKindTag::Ordinary,
            group_id: group.id.clone(),
        });
        let before = CALLS.with(Cell::get);
        let baseline = self
            .engine
            .changes()
            .baseline(std::slice::from_ref(&group))
            .expect("baseline");
        after
            .changes()
            .since(&baseline, origin, self.counter, None)
            .expect("change");
        CALLS.with(Cell::get) - before
    }
}

/// A history of `size` sequence elements, tree nodes and map keys, and the ids to aim at.
fn history(size: usize) -> (History, Vec<String>, Vec<String>) {
    let mut history = History::new();
    let mut elements = Vec::new();
    let mut nodes = Vec::new();
    for index in 0..size {
        let anchor = elements.last().cloned();
        elements.push(history.deliver(|id| Operation::SequenceInsert {
            id: id.clone(),
            container_id: "seq".to_owned(),
            element_id: id,
            after_position_id: anchor,
            value: string(&index.to_string()),
        }));
        let anchor = nodes.last().cloned();
        nodes.push(history.deliver(|id| Operation::TreeInsert {
            id: id.clone(),
            container_id: "tree".to_owned(),
            node_id: id,
            parent_node_id: None,
            after_position_id: anchor,
            value: string(&index.to_string()),
        }));
        history.deliver(|id| Operation::MapAssign {
            id,
            container_id: "map".to_owned(),
            key: format!("k{index}"),
            value: string(&index.to_string()),
        });
    }
    (history, elements, nodes)
}

/// Allocations per shape of deriving one change over a history of `size`.
fn costs(size: usize) -> Vec<(&'static str, usize)> {
    let (mut history, elements, nodes) = history(size);
    let middle = size / 2;
    let element = elements[middle].clone();
    let node = nodes[middle].clone();
    let anchor = elements[1].clone();
    let node_anchor = nodes[1].clone();
    vec![
        (
            "sequenceMove",
            history.cost(|id| Operation::SequenceMove {
                id,
                container_id: "seq".to_owned(),
                element_id: element.clone(),
                after_position_id: Some(anchor),
            }),
        ),
        (
            "sequenceRetract",
            history.cost(|id| Operation::SequenceRetract {
                id,
                container_id: "seq".to_owned(),
                element_id: elements[middle + 1].clone(),
            }),
        ),
        (
            "mapRetract",
            history.cost(|id| Operation::MapRetract {
                id,
                container_id: "map".to_owned(),
                key: format!("k{middle}"),
            }),
        ),
        (
            "treeInsert",
            history.cost(|id| Operation::TreeInsert {
                id: id.clone(),
                container_id: "tree".to_owned(),
                node_id: id,
                parent_node_id: Some(node.clone()),
                after_position_id: None,
                value: string("child"),
            }),
        ),
        (
            "treeMove",
            history.cost(|id| Operation::TreeMove {
                id,
                container_id: "tree".to_owned(),
                node_id: node.clone(),
                parent_node_id: None,
                after_position_id: Some(node_anchor),
            }),
        ),
        (
            "treeRetract",
            history.cost(|id| Operation::TreeRetract {
                id,
                container_id: "tree".to_owned(),
                node_id: nodes[middle + 1].clone(),
            }),
        ),
    ]
}

#[test]
fn a_delivered_group_derives_its_change_at_a_cost_independent_of_history() {
    let small = costs(100);
    let large = costs(800);
    println!("change derivation allocations, 100 -> 800: {small:?} -> {large:?}");
    for ((shape, small), (_, large)) in small.iter().zip(&large) {
        assert!(
            *large <= small + small / 4 + 16,
            "{shape}: {small} allocations at 100, {large} at 800"
        );
    }
}
