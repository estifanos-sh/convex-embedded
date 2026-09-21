#[path = "support/protocol.rs"]
mod protocol;

use crate::protocol::{
    CanonicalValue, Container, ContainerKind, ContainerOwner, Group, Operation, Scenario,
};
use merge::{engine::ContainerActivity, Engine, EngineError};
use serde_json::json;

fn scenario(containers: Vec<Container>, groups: Vec<Group>) -> Scenario {
    Scenario {
        law: "engine.unit".to_owned(),
        name: "unit".to_owned(),
        epoch: "1".to_owned(),
        containers,
        groups,
        deliveries: Vec::new(),
        prefixes: Vec::new(),
        expected: serde_json::Value::Null,
    }
}

fn counter(id: &str, delta: &str) -> Group {
    Group {
        id: id.to_owned(),
        actor_id: "alice".to_owned(),
        counter: "1".to_owned(),
        epoch: "1".to_owned(),
        dependency_group_ids: Vec::new(),
        context_root: None,
        context: Vec::new(),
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
        id: id.to_owned(),
        actor_id: "alice".to_owned(),
        counter: counter.to_owned(),
        epoch: "1".to_owned(),
        dependency_group_ids: dependencies,
        context_root: None,
        context: Vec::new(),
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
        id: id.to_owned(),
        actor_id: "alice".to_owned(),
        counter: counter.to_owned(),
        epoch: "1".to_owned(),
        dependency_group_ids: dependencies,
        context_root: None,
        context: Vec::new(),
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

#[test]
fn a_delivery_naming_a_group_the_scenario_lacks_is_refused() {
    let scenario = scenario(
        vec![Container {
            id: "cnt".to_owned(),
            kind: ContainerKind::Count,
        }],
        Vec::new(),
    );
    assert_eq!(
        protocol::evaluate(&scenario, &["missing".to_owned()]),
        Err(EngineError::UnknownGroup("missing".to_owned()))
    );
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

/// A group authored against another epoch is not this field's history at all.
#[test]
fn a_foreign_epoch_group_contributes_nothing() {
    let containers = vec![Container {
        id: "cnt".to_owned(),
        kind: ContainerKind::Count,
    }];
    let mut group = counter("alice:1", "5");
    group.epoch = "2".to_owned();
    let mut engine = Engine::new("1", &containers).expect("engine opens");
    engine.deliver(&group).expect("delivery is accepted");
    assert_eq!(
        engine.observe(),
        json!({ "cnt": { "kind": "count", "value": "0" } })
    );
}

/// A register with no history reads as its kind's empty value, not as an absent container.
#[test]
fn an_untouched_root_still_reads_as_its_empty_value() {
    let containers = vec![
        Container {
            id: "reg".to_owned(),
            kind: ContainerKind::Register,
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
            "reg": { "kind": "register", "assigned": false },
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
            Some(ContainerActivity::Active)
        );
    }
}

/// Delivery order is the transport's, not the history's: a group whose cause has not arrived
/// waits and then lands.
#[test]
fn a_group_delivered_before_its_dependency_is_held_and_then_folded() {
    let containers = vec![Container {
        id: "reg".to_owned(),
        kind: ContainerKind::Register,
    }];
    let assign = |id: &str, counter: &str, value: &str, dependencies: Vec<String>| Group {
        id: id.to_owned(),
        actor_id: "alice".to_owned(),
        counter: counter.to_owned(),
        epoch: "1".to_owned(),
        dependency_group_ids: dependencies,
        context_root: None,
        context: Vec::new(),
        operations: vec![Operation::RegisterAssign {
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
        json!({ "reg": { "kind": "register", "assigned": false } }),
        "a group whose dependency is absent contributes nothing"
    );
    engine.deliver(&first).expect("released");
    assert_eq!(
        engine.observe(),
        json!({
            "reg": {
                "kind": "register",
                "assigned": true,
                "value": { "type": "string", "value": "second" }
            }
        })
    );
}
