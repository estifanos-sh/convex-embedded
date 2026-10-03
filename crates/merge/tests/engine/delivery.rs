use crate::protocol::{CanonicalValue, Container, ContainerKind, ContainerOwner, Group, Operation};
use merge::{engine::ContainerActivity, Engine};
use serde_json::json;

fn counter(id: &str, delta: &str) -> Group {
    Group {
        lineage: [0; 32],
        id: id.to_owned(),
        actor_id: "alice".to_owned(),
        counter: "1".to_owned(),
        epoch: "1".to_owned(),
        dependency_group_ids: Vec::new(),
        context_root: None,
        witness: merge::witness::Witness::default(),
        operations: vec![Operation::CountAdd {
            id: format!("{id}:0"),
            container_id: "cnt".to_owned(),
            delta: delta.to_owned(),
        }],
    }
}

fn owner_publication(
    id: &str,
    counter: &str,
    dependencies: Vec<String>,
    container_id: &str,
    child_id: &str,
) -> Group {
    let owner = format!("{id}:1");
    Group {
        lineage: [0; 32],
        id: id.to_owned(),
        actor_id: "alice".to_owned(),
        counter: counter.to_owned(),
        epoch: "1".to_owned(),
        dependency_group_ids: dependencies,
        context_root: None,
        witness: merge::witness::Witness::default(),
        operations: vec![
            Operation::ContainerCreate {
                id: child_id.to_owned(),
                kind: ContainerKind::Map,
                owner: ContainerOwner {
                    operation_id: owner.clone(),
                    path: Vec::new(),
                },
            },
            Operation::MapAssign {
                id: owner,
                container_id: container_id.to_owned(),
                key: "child".to_owned(),
                value: CanonicalValue::Container {
                    container_id: child_id.to_owned(),
                    kind: ContainerKind::Map,
                },
            },
        ],
    }
}

fn visibility(
    id: &str,
    counter: &str,
    dependencies: Vec<String>,
    group_id: &str,
    visible: bool,
) -> Group {
    Group {
        lineage: [0; 32],
        id: id.to_owned(),
        actor_id: "alice".to_owned(),
        counter: counter.to_owned(),
        epoch: "1".to_owned(),
        dependency_group_ids: dependencies,
        context_root: None,
        witness: merge::witness::Witness::default(),
        operations: vec![Operation::GroupVisibilityAssign {
            id: format!("{id}:0"),
            group_id: group_id.to_owned(),
            visible,
        }],
    }
}

/// The engine has to be able to live wherever the store puts it, and a reference count that
/// pins it to one thread is the kind of thing only a compile-time check catches.
#[test]
fn the_engine_can_cross_a_thread_boundary() {
    fn assert_send<T: Send>() {}
    assert_send::<Engine>();
}

/// A transport may hand the same group over twice. Counting it twice would be a silent
/// divergence rather than a failure, so it is pinned.
#[test]
fn redelivering_a_group_changes_nothing() {
    let containers = vec![Container {
        id: "cnt".to_owned(),
        kind: ContainerKind::Count,
    }];
    let group = counter("alice:1", "5");
    let mut engine = Engine::new("1", &containers).expect("engine opens");
    engine.deliver(&group).expect("first delivery");
    engine.deliver(&group).expect("second delivery");
    assert_eq!(
        engine.observe(),
        json!({ "cnt": { "kind": "count", "value": "5" } })
    );
}

/// A group authored against another epoch is not this field's history at all: it is refused
/// `foreignEpoch`, never dropped silently.
#[test]
fn a_foreign_epoch_group_is_refused_and_contributes_nothing() {
    let containers = vec![Container {
        id: "cnt".to_owned(),
        kind: ContainerKind::Count,
    }];
    let mut group = counter("alice:1", "5");
    group.epoch = "2".to_owned();
    let mut engine = Engine::new("1", &containers).expect("engine opens");
    engine.deliver(&group).expect("delivery is accepted");
    assert_eq!(
        engine.refusal(&group.id),
        Some(merge::Refusal::ForeignEpoch)
    );
    assert_eq!(
        engine.observe(),
        json!({ "cnt": { "kind": "count", "value": "0" } })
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
    let engine = Engine::new("1", &containers).expect("engine opens");
    assert_eq!(
        engine.observe(),
        json!({
            "reg": { "kind": "cell", "assigned": false },
            "st": { "kind": "set", "values": [] },
        })
    );
}

#[test]
fn owner_publication_reactivates_nested_containers_after_visibility_changes() {
    let roots = vec![Container {
        id: "root".to_owned(),
        kind: ContainerKind::Map,
    }];
    let first = owner_publication("alice:1", "1", Vec::new(), "root", "first");
    let second = owner_publication("alice:2", "2", vec![first.id.clone()], "first", "second");
    let third = owner_publication("alice:3", "3", vec![second.id.clone()], "second", "third");
    let hide = visibility("alice:4", "4", vec![third.id.clone()], &first.id, false);
    let reveal = visibility("alice:5", "5", vec![hide.id.clone()], &first.id, true);
    let mut engine = Engine::new("1", &roots).expect("engine opens");
    for group in [&first, &second, &third] {
        engine
            .deliver(group)
            .expect("nested owner publication delivers");
    }
    for id in ["first", "second", "third"] {
        assert_eq!(
            engine.container(id).activity(),
            Some(ContainerActivity::Active)
        );
    }
    engine.deliver(&hide).expect("hide delivers");
    assert_eq!(engine.container("first").activity(), None);
    for id in ["second", "third"] {
        assert_eq!(
            engine.container(id).activity(),
            Some(ContainerActivity::Dormant)
        );
    }
    engine.deliver(&reveal).expect("reveal delivers");
    for id in ["first", "second", "third"] {
        assert_eq!(
            engine.container(id).activity(),
            Some(ContainerActivity::Active),
            "{id} after reveal"
        );
    }
}

/// Delivery order is the transport's, not the history's: a group whose cause has not arrived
/// waits and then lands.
#[test]
fn a_group_delivered_before_its_dependency_is_held_and_then_folded() {
    let containers = vec![Container {
        id: "reg".to_owned(),
        kind: ContainerKind::Cell,
    }];
    let assign = |id: &str, counter: &str, value: &str, dependencies: Vec<String>| Group {
        lineage: [0; 32],
        id: id.to_owned(),
        actor_id: "alice".to_owned(),
        counter: counter.to_owned(),
        epoch: "1".to_owned(),
        dependency_group_ids: dependencies,
        context_root: None,
        witness: merge::witness::Witness::default(),
        operations: vec![Operation::CellAssign {
            id: format!("{id}:0"),
            container_id: "reg".to_owned(),
            value: CanonicalValue::String {
                value: value.to_owned(),
            },
        }],
    };
    let first = assign("alice:1", "1", "first", Vec::new());
    let second = assign("alice:2", "2", "second", vec!["alice:1".to_owned()]);
    let mut engine = Engine::new("1", &containers).expect("engine opens");
    engine.deliver(&second).expect("held");
    assert_eq!(
        engine.observe(),
        json!({ "reg": { "kind": "cell", "assigned": false } }),
        "a group whose dependency is absent contributes nothing"
    );
    engine.deliver(&first).expect("released");
    assert_eq!(
        engine.observe(),
        json!({
            "reg": {
                "kind": "cell",
                "assigned": true,
                "value": { "type": "string", "value": "second" }
            }
        })
    );
}

fn group(id: &str, counter: &str, dependencies: Vec<String>, operations: Vec<Operation>) -> Group {
    Group {
        lineage: [0; 32],
        id: id.to_owned(),
        actor_id: "alice".to_owned(),
        counter: counter.to_owned(),
        epoch: "1".to_owned(),
        dependency_group_ids: dependencies,
        context_root: None,
        witness: merge::witness::Witness::default(),
        operations,
    }
}

fn container_value(id: &str) -> CanonicalValue {
    CanonicalValue::Container {
        container_id: id.to_owned(),
        kind: ContainerKind::Map,
    }
}

fn owned_map(container_id: &str, owner: &str) -> Operation {
    Operation::ContainerCreate {
        id: container_id.to_owned(),
        kind: ContainerKind::Map,
        owner: ContainerOwner {
            operation_id: owner.to_owned(),
            path: Vec::new(),
        },
    }
}

/// A retracted node's value container goes dormant with it, and the insert that carried the value
/// stops rendering; the gap the node opened is still an anchor for the sibling placed after it.
#[test]
fn retracting_a_container_valued_node_keeps_the_sibling_placed_after_it() {
    let roots = vec![Container {
        id: "tree".to_owned(),
        kind: ContainerKind::Tree,
    }];
    let insert = |group_id: &str, counter: &str, dependencies: Vec<String>, after: Option<&str>| {
        let map = format!("{group_id}:0");
        group(
            group_id,
            counter,
            dependencies,
            vec![
                owned_map(&map, &format!("{group_id}:1")),
                Operation::TreeInsert {
                    id: format!("{group_id}:1"),
                    container_id: "tree".to_owned(),
                    node_id: format!("{group_id}:node"),
                    parent_node_id: None,
                    after_position_id: after.map(str::to_owned),
                    value: container_value(&map),
                },
            ],
        )
    };
    let one = insert("alice:1", "1", Vec::new(), None);
    let two = insert("alice:2", "2", vec![one.id.clone()], Some("alice:1:1"));
    let three = insert("alice:3", "3", vec![two.id.clone()], Some("alice:2:1"));
    let retract = group(
        "alice:4",
        "4",
        vec![three.id.clone()],
        vec![Operation::TreeRetract {
            id: "alice:4:0".to_owned(),
            container_id: "tree".to_owned(),
            node_id: "alice:2:node".to_owned(),
        }],
    );
    let mut engine = Engine::new("1", &roots).expect("engine opens");
    for group in [&one, &two, &three] {
        engine.deliver(group).expect("group delivers");
    }
    assert_eq!(
        engine
            .materialized()
            .tree("tree")
            .expect("tree is active")
            .len(),
        3
    );
    engine.deliver(&retract).expect("retract delivers");
    let nodes: Vec<String> = engine
        .materialized()
        .tree("tree")
        .expect("tree is active")
        .into_iter()
        .map(|entry| entry.node_id)
        .collect();
    assert_eq!(nodes, vec!["alice:1:node", "alice:3:node"]);
    assert_eq!(
        engine.container("alice:2:0").activity(),
        Some(ContainerActivity::Dormant)
    );
}

#[test]
fn retracting_a_container_valued_element_keeps_the_element_placed_after_it() {
    let roots = vec![Container {
        id: "seq".to_owned(),
        kind: ContainerKind::Sequence,
    }];
    let insert = |group_id: &str, counter: &str, dependencies: Vec<String>, after: Option<&str>| {
        let map = format!("{group_id}:0");
        group(
            group_id,
            counter,
            dependencies,
            vec![
                owned_map(&map, &format!("{group_id}:1")),
                Operation::SequenceInsert {
                    id: format!("{group_id}:1"),
                    container_id: "seq".to_owned(),
                    element_id: format!("{group_id}:element"),
                    after_position_id: after.map(str::to_owned),
                    value: container_value(&map),
                },
            ],
        )
    };
    let one = insert("alice:1", "1", Vec::new(), None);
    let two = insert("alice:2", "2", vec![one.id.clone()], Some("alice:1:1"));
    let three = insert("alice:3", "3", vec![two.id.clone()], Some("alice:2:1"));
    let retract = group(
        "alice:4",
        "4",
        vec![three.id.clone()],
        vec![Operation::SequenceRetract {
            id: "alice:4:0".to_owned(),
            container_id: "seq".to_owned(),
            element_id: "alice:2:element".to_owned(),
        }],
    );
    let mut engine = Engine::new("1", &roots).expect("engine opens");
    for group in [&one, &two, &three] {
        engine.deliver(group).expect("group delivers");
    }
    assert_eq!(
        engine
            .materialized()
            .sequence("seq")
            .expect("sequence is active")
            .len(),
        3
    );
    engine.deliver(&retract).expect("retract delivers");
    let elements: Vec<String> = engine
        .materialized()
        .sequence("seq")
        .expect("sequence is active")
        .into_iter()
        .map(|entry| entry.element_id)
        .collect();
    assert_eq!(elements, vec!["alice:1:element", "alice:3:element"]);
}

/// A deterministic generator, so a failing history is named by its seed and replays exactly.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, bound: usize) -> usize {
        assert!(bound > 0, "an empty range has nothing to choose");
        usize::try_from(self.next() % u64::try_from(bound).expect("bound fits"))
            .expect("below bound")
    }
}

/// Activation follows a tree's nodes as they are inserted, moved, retracted, hidden and revealed:
/// what it says about each node's container must be what the rendered tree says about the node,
/// under every one of those operations and in every order the deliveries land.
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one generator drives every tree operation the comparison has to cover"
)]
fn activation_agrees_with_the_rendered_tree_under_random_editing() {
    let mut rng = Rng(0x5eed_1234_abcd);
    let roots = vec![Container {
        id: "tree".to_owned(),
        kind: ContainerKind::Tree,
    }];
    for round in 0..60 {
        let mut engine = Engine::new("1", &roots).expect("engine opens");
        let mut groups: Vec<Group> = Vec::new();
        let mut nodes: Vec<(String, String)> = Vec::new();
        let mut placements: Vec<(String, Option<String>)> = Vec::new();
        let actors = ["alice", "bob"];
        let mut counters = [0_u64, 0_u64];
        for step in 0..60 {
            let actor = rng.below(2);
            counters[actor] += 1;
            let group_id = format!("{}:{}", actors[actor], counters[actor]);
            let dependencies: Vec<String> = groups
                .iter()
                .rev()
                .take(rng.below(3))
                .map(|group| group.id.clone())
                .collect();
            let parent = if nodes.is_empty() || rng.below(3) == 0 {
                None
            } else {
                Some(nodes[rng.below(nodes.len())].0.clone())
            };
            // An anchor is a gap under the placement's own parent; once in a while one is not,
            // which authoring refuses and rendering ignores.
            let under: Vec<&(String, Option<String>)> = placements
                .iter()
                .filter(|(_, placed_under)| *placed_under == parent || rng.below(12) == 0)
                .collect();
            let anchor = if under.is_empty() || rng.below(3) == 0 {
                None
            } else {
                Some(under[rng.below(under.len())].0.clone())
            };
            let choice = rng.below(10);
            let operations = if choice < 5 || nodes.is_empty() {
                let map = format!("{group_id}:0");
                let insert = format!("{group_id}:1");
                nodes.push((insert.clone(), map.clone()));
                placements.push((insert.clone(), parent.clone()));
                vec![
                    owned_map(&map, &insert),
                    Operation::TreeInsert {
                        id: insert.clone(),
                        container_id: "tree".to_owned(),
                        node_id: insert,
                        parent_node_id: parent,
                        after_position_id: anchor,
                        value: container_value(&map),
                    },
                ]
            } else if choice < 7 {
                let (node, _) = nodes[rng.below(nodes.len())].clone();
                let id = format!("{group_id}:0");
                placements.push((id.clone(), parent.clone()));
                vec![Operation::TreeMove {
                    id,
                    container_id: "tree".to_owned(),
                    node_id: node,
                    parent_node_id: parent,
                    after_position_id: anchor,
                }]
            } else if choice < 9 {
                let (node, _) = nodes[rng.below(nodes.len())].clone();
                vec![Operation::TreeRetract {
                    id: format!("{group_id}:0"),
                    container_id: "tree".to_owned(),
                    node_id: node,
                }]
            } else {
                let target = groups[rng.below(groups.len())].id.clone();
                vec![Operation::GroupVisibilityAssign {
                    id: format!("{group_id}:0"),
                    group_id: target,
                    visible: rng.below(2) == 0,
                }]
            };
            let mut group = group(
                &group_id,
                &counters[actor].to_string(),
                dependencies,
                operations,
            );
            group.actor_id = actors[actor].to_owned();
            engine.deliver(&group).expect("group delivers");
            groups.push(group);
            let rendered: std::collections::HashSet<String> = engine
                .materialized()
                .tree("tree")
                .unwrap_or_default()
                .into_iter()
                .map(|entry| entry.node_id)
                .collect();
            for (node, map) in &nodes {
                let expected = if rendered.contains(node) {
                    Some(ContainerActivity::Active)
                } else {
                    Some(ContainerActivity::Dormant)
                };
                let actual = engine.container(map).activity();
                assert!(
                    actual == expected
                        || (actual.is_none() && expected == Some(ContainerActivity::Dormant)),
                    "round {round} step {step}: node {node} rendered={} but its map is {actual:?}\n{}",
                    rendered.contains(node),
                    groups
                        .iter()
                        .map(|group| format!(
                            "{} deps={:?} {:?}",
                            group.id,
                            group.dependency_group_ids,
                            group.operations
                        ))
                        .collect::<Vec<_>>()
                        .join("\n")
                );
            }
        }
    }
}
