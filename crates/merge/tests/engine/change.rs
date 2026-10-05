//! Deriving the change one delivered group makes costs the same however long the field's history
//! is, for every operation shape that neither publishes nor retires a container.

use merge::change::{ChangeOrigin, OrdinaryKindTag, OrdinaryOrigin, OriginSource};
use merge::protocol::{CanonicalValue, Container, ContainerKind, Group, Operation};
use merge::Engine;

use crate::HEAP;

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
            engine: Engine::new(&containers).expect("engine"),
            counter: 0,
        }
    }

    fn next(&mut self, operation: impl FnOnce(String) -> Operation) -> Group {
        self.counter += 1;
        let counter = self.counter;
        Group {
            lineage: [0; 32],
            id: format!("{ACTOR}:{counter}"),
            actor_id: ACTOR.to_owned(),
            counter: counter.to_string(),
            dependency_group_ids: if counter > 1 {
                vec![format!("{ACTOR}:{}", counter - 1)]
            } else {
                Vec::new()
            },
            context_root: None,
            witness: merge::witness::Witness::default(),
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
    fn cost(&mut self, operation: impl FnOnce(String) -> Operation) -> u64 {
        let group = self.next(operation);
        let mut after = self.engine.clone();
        after.deliver(&group).expect("delivery");
        let origin = ChangeOrigin::Ordinary(OrdinaryOrigin {
            source: OriginSource::Import,
            group_kind: OrdinaryKindTag::Ordinary,
            group_id: group.id.clone(),
        });
        let (usage, _) = HEAP.measure(|| {
            let baseline = self
                .engine
                .changes()
                .baseline(std::slice::from_ref(&group))
                .expect("baseline");
            after
                .changes()
                .since(&baseline, origin, self.counter, None)
                .expect("change")
        });
        usage.blocks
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
fn costs(size: usize) -> Vec<(&'static str, u64)> {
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

fn origin(group_id: &str) -> ChangeOrigin {
    ChangeOrigin::Ordinary(OrdinaryOrigin {
        source: OriginSource::Import,
        group_kind: OrdinaryKindTag::Ordinary,
        group_id: group_id.to_owned(),
    })
}

/// A baseline with nothing delivered since derives no change; one whose delivery moves more tree
/// nodes than the journal keeps derives a reset, never a partial list of what moved; and the
/// journal, having dropped its oldest notes, still reads the next change exactly.
#[test]
fn a_tree_change_past_the_journal_is_a_reset() {
    let mut history = History::new();
    let insert = |parent: Option<String>, after: Option<String>, index: usize| {
        move |id: String| Operation::TreeInsert {
            id: id.clone(),
            container_id: "tree".to_owned(),
            node_id: id,
            parent_node_id: parent,
            after_position_id: after,
            value: string(&index.to_string()),
        }
    };
    let top = history.deliver(insert(None, None, 0));
    let idle = history.engine.changes().whole().expect("baseline");
    let items = history
        .engine
        .changes()
        .since(&idle, origin("idle"), 1, None)
        .expect("change");
    assert!(
        items.is_empty(),
        "nothing delivered derived {} items",
        items.len()
    );
    let mut anchor = None;
    for index in 1..=9_000 {
        anchor = Some(history.deliver(insert(Some(top.clone()), anchor.clone(), index)));
    }
    let group = history.next(|id| Operation::TreeRetract {
        id,
        container_id: "tree".to_owned(),
        node_id: top.clone(),
    });
    let baseline = history
        .engine
        .changes()
        .baseline(std::slice::from_ref(&group))
        .expect("baseline");
    let mut after = history.engine.clone();
    after.deliver(&group).expect("delivery");
    let items = after
        .changes()
        .since(&baseline, origin(&group.id), 2, None)
        .expect("change");
    assert!(
        items
            .iter()
            .any(|item| matches!(item, merge::change::ChangeItem::Reset(_))),
        "a change past the journal listed {} items and no reset",
        items.len()
    );
    assert!(
        !items
            .iter()
            .any(|item| matches!(item, merge::change::ChangeItem::Tree(_))),
        "a change past the journal listed part of what moved"
    );
    history.engine = after;
    let group = history.next(insert(None, None, 9_001));
    let baseline = history
        .engine
        .changes()
        .baseline(std::slice::from_ref(&group))
        .expect("baseline");
    history.engine.deliver(&group).expect("delivery");
    let items = history
        .engine
        .changes()
        .since(&baseline, origin(&group.id), 3, None)
        .expect("change");
    let moved: Vec<&str> = items
        .iter()
        .filter_map(|item| match item {
            merge::change::ChangeItem::Tree(change) => Some(change.node_id.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        moved.len(),
        1,
        "a change read past the journal's dropped notes listed {} nodes",
        moved.len()
    );
}
