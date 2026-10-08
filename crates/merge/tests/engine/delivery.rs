use crate::{history, replica::Replica};
use hegel::{Hegel, TestCase};
use merge::{
    engine::ContainerActivity,
    protocol::{CanonicalValue, Container, ContainerKind, Group, Operation},
    token::PositionKind,
    Author, Engine,
};
use serde_json::json;

/// The engine has to be able to live wherever the store puts it, and a reference count that
/// pins it to one thread is the kind of thing only a compile-time check catches.
#[test]
fn the_engine_can_cross_a_thread_boundary() {
    fn assert_send<T: Send>() {}
    assert_send::<Engine>();
}

fn field(kind: ContainerKind) -> Engine {
    Engine::new(&[Container {
        id: String::new(),
        kind,
    }])
    .expect("engine opens")
}

/// A transport may hand the same group over twice. Counting it twice would be a silent
/// divergence rather than a failure, so it is pinned.
#[test]
fn redelivering_a_group_changes_nothing() {
    let (group, ()) = Replica::new(0xaa, ContainerKind::Count).write(|author| {
        author.count_add(None, "5").expect("add");
    });
    let mut engine = field(ContainerKind::Count);
    engine.deliver(&group).expect("first delivery");
    engine.deliver(&group).expect("second delivery");
    assert_eq!(
        engine.observe(),
        json!({ "": { "kind": "count", "value": "5" } })
    );
}

/// A cell with no history reads as its kind's empty value, not as an absent container.
#[test]
fn an_untouched_root_still_reads_as_its_empty_value() {
    let containers = vec![
        Container {
            id: "reg".to_owned(),
            kind: ContainerKind::Cell,
        },
        Container {
            id: "st".to_owned(),
            kind: ContainerKind::Set,
        },
    ];
    let engine = Engine::new(&containers).expect("engine opens");
    assert_eq!(
        engine.observe(),
        json!({
            "reg": { "kind": "cell", "assigned": false },
            "st": { "kind": "set", "values": [] },
        })
    );
}

/// Delivery order is the transport's, not the history's: a group whose cause has not arrived
/// waits and then lands.
#[test]
fn a_group_delivered_before_its_dependency_is_held_and_then_folded() {
    let mut writer = Replica::new(0xaa, ContainerKind::Cell);
    let mut assign = |value: &str| {
        writer
            .write(|author| {
                author
                    .cell_assign(
                        None,
                        CanonicalValue::String {
                            value: value.to_owned(),
                        },
                    )
                    .expect("assign");
            })
            .0
    };
    let first = assign("first");
    let second = assign("second");
    let mut engine = field(ContainerKind::Cell);
    engine.deliver(&second).expect("held");
    assert_eq!(
        engine.observe(),
        json!({ "": { "kind": "cell", "assigned": false } }),
        "a group whose dependency is absent contributes nothing"
    );
    engine.deliver(&first).expect("released");
    assert_eq!(
        engine.observe(),
        json!({
            "": {
                "kind": "cell",
                "assigned": true,
                "value": { "type": "string", "value": "second" }
            }
        })
    );
}

/// One group creating a map and publishing it by the placement `place` writes: the placement's
/// identity, its name, and the map's name.
fn placed<T>(
    writer: &mut Replica,
    place: impl FnOnce(&mut Author, CanonicalValue) -> T,
) -> (T, String, String) {
    let (group, placed) = writer.write(|author| {
        let map = author.container_create(ContainerKind::Map).expect("a map");
        let value = author.container_value(&map).expect("its value");
        place(author, value)
    });
    (
        placed,
        group.operations[1].id().to_owned(),
        group.operations[0].id().to_owned(),
    )
}

/// Every node the tree renders, by name.
fn rendered_nodes(engine: &Engine) -> Vec<String> {
    let view = engine.materialized().tree_read("").expect("the root tree");
    let mut nodes = Vec::new();
    let mut parents = vec![None];
    while let Some(parent) = parents.pop() {
        for entry in view.list(parent.as_deref(), 0) {
            nodes.push(entry.node_id.clone());
            parents.push(Some(entry.node_id.clone()));
        }
    }
    nodes
}

/// A retracted node's value container goes dormant with it, and the insert that carried the value
/// stops rendering; the gap the node opened is still an anchor for the sibling placed after it.
#[test]
fn retracting_a_container_valued_node_keeps_the_sibling_placed_after_it() {
    let mut writer = Replica::new(0xaa, ContainerKind::Tree);
    let nodes: Vec<_> = (0..3)
        .map(|_| {
            placed(&mut writer, |author, value| {
                let end = author
                    .position_end(None, None, PositionKind::Tree)
                    .expect("the end");
                author.tree_insert_at(None, &end, value).expect("a node")
            })
        })
        .collect();
    assert_eq!(rendered_nodes(&writer.engine).len(), 3);
    writer.write(|author| {
        author.tree_retract(None, &nodes[1].0).expect("retract");
    });
    assert_eq!(
        rendered_nodes(&writer.engine),
        vec![nodes[0].1.clone(), nodes[2].1.clone()]
    );
    assert_eq!(
        writer.engine.container(&nodes[1].2).activity(),
        Some(ContainerActivity::Dormant)
    );
}

#[test]
fn retracting_a_container_valued_element_keeps_the_element_placed_after_it() {
    let mut writer = Replica::new(0xaa, ContainerKind::Sequence);
    let elements: Vec<_> = (0..3)
        .map(|_| {
            placed(&mut writer, |author, value| {
                let end = author
                    .position_end(None, None, PositionKind::Sequence)
                    .expect("the end");
                author
                    .sequence_insert_at(None, &end, value)
                    .expect("an element")
            })
        })
        .collect();
    let rendered = |engine: &Engine| -> Vec<String> {
        let (_, entries) = engine
            .materialized()
            .sequence_page("", 0, usize::MAX)
            .expect("sequence is active");
        entries.into_iter().map(|entry| entry.element_id).collect()
    };
    assert_eq!(rendered(&writer.engine).len(), 3);
    writer.write(|author| {
        author
            .sequence_retract(None, &elements[1].0)
            .expect("retract");
    });
    assert_eq!(
        rendered(&writer.engine),
        vec![elements[0].1.clone(), elements[2].1.clone()]
    );
}

/// The container each root-tree node publishes, by the node's name.
fn published(groups: &[Group]) -> Vec<(String, String)> {
    groups
        .iter()
        .flat_map(|group| &group.operations)
        .filter_map(|operation| match operation {
            Operation::TreeInsert {
                node_id,
                container_id,
                value:
                    CanonicalValue::Container {
                        container_id: published,
                        ..
                    },
                ..
            } if container_id.is_empty() => Some((node_id.clone(), published.clone())),
            _ => None,
        })
        .collect()
}

/// Activation follows a tree's nodes as they are inserted, moved and retracted: at every prefix of
/// a drawn history, what it says about the container a root-tree node publishes is what the
/// rendered tree says about the node.
#[test]
fn activation_agrees_with_the_rendered_tree_at_every_prefix_of_a_drawn_history() {
    Hegel::new(|tc: TestCase| {
        let groups = history::groups(&tc, ContainerKind::Tree);
        let mut engine = field(ContainerKind::Tree);
        for (at, group) in groups.iter().enumerate() {
            engine.deliver(group).expect("a group delivers");
            let rendered = rendered_nodes(&engine);
            for (node, container) in published(&groups[..=at]) {
                let shown = rendered.contains(&node);
                let activity = engine.container(&container).activity();
                assert_eq!(
                    activity == Some(ContainerActivity::Active),
                    shown,
                    "group {at}: node {node} rendered={shown} but its container is {activity:?}"
                );
            }
        }
    })
    .settings(history::settings(200))
    .run();
}
