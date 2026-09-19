//! The engine against the oracle, over the corpus the oracle is already held to.
//!
//! `reference::evaluate` decides what a scenario means. The engine's only claim is that it reaches
//! the same answer without replaying the history to get there, so the claim is checked the only
//! way it can be: every normative case, every declared delivery, every declared prefix, and every
//! complete permutation of the deliverable groups — because a delivery order the engine has never
//! seen is exactly where an incremental fold goes wrong.
//!
//! Every registered container kind is implemented, so no case is skipped: the differential below
//! covers the whole corpus.

#[path = "support/reference.rs"]
mod reference;

#[allow(dead_code)]
#[path = "support/codec_reference.rs"]
mod codec_reference;
#[path = "support/limits_reference.rs"]
mod limits_reference;
#[path = "support/protocol.rs"]
mod protocol;

use std::{fs, path::PathBuf};

use crate::protocol::{
    CanonicalValue, Container, ContainerKind, Group, Manifest, Operation, Scenario,
};

fn corpus() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../protocol/merge")
}

fn read(path: &str) -> Vec<u8> {
    fs::read(corpus().join(path)).unwrap_or_else(|error| panic!("cannot read {path}: {error}"))
}

fn cases() -> Vec<(String, Scenario)> {
    let manifest = Manifest::decode_json(&read("manifest.json")).expect("valid manifest");
    assert!(
        !manifest.cases.is_empty(),
        "a corpus with no cases would make this differential vacuous"
    );
    manifest
        .cases
        .iter()
        .map(|file| {
            let scenario = Scenario::decode_json(&read(&file.path))
                .unwrap_or_else(|error| panic!("invalid case {}: {error}", file.path));
            (file.path.clone(), scenario)
        })
        .collect()
}

fn concurrent_text_scenario() -> Scenario {
    let groups = ["a", "b", "c", "d"]
        .into_iter()
        .enumerate()
        .map(|(index, actor)| {
            let id = format!("{actor}:1");
            Group {
                id: id.clone(),
                actor_id: actor.to_owned(),
                counter: "1".to_owned(),
                epoch: "1".to_owned(),
                dependency_group_ids: Vec::new(),
                context_root: None,
                context: Vec::new(),
                operations: vec![Operation::TextInsert {
                    id: format!("{id}:0"),
                    container_id: "text".to_owned(),
                    after_scalar_id: None,
                    text: char::from_u32(u32::from(b'A') + u32::try_from(index).unwrap())
                        .expect("fixture character")
                        .to_string(),
                }],
            }
        })
        .collect();
    Scenario {
        law: "engine.concurrent_text".to_owned(),
        name: "reverse_delivery".to_owned(),
        epoch: "1".to_owned(),
        containers: vec![Container {
            id: "text".to_owned(),
            kind: ContainerKind::Text,
        }],
        groups,
        deliveries: Vec::new(),
        prefixes: Vec::new(),
        expected: serde_json::Value::Null,
    }
}

fn concurrent_sequence_placement_scenario() -> Scenario {
    let seed = Group {
        id: "seed:1".to_owned(),
        actor_id: "seed".to_owned(),
        counter: "1".to_owned(),
        epoch: "1".to_owned(),
        dependency_group_ids: Vec::new(),
        context_root: None,
        context: Vec::new(),
        operations: vec![Operation::SequenceInsert {
            id: "seed:0".to_owned(),
            container_id: "sequence".to_owned(),
            element_id: "seed:0".to_owned(),
            after_position_id: None,
            value: CanonicalValue::String {
                value: "seed".to_owned(),
            },
        }],
    };
    let groups = std::iter::once(seed.clone())
        .chain(["a", "b", "c", "d"].into_iter().map(|actor| {
            let id = format!("{actor}:1");
            Group {
                id: id.clone(),
                actor_id: actor.to_owned(),
                counter: "1".to_owned(),
                epoch: "1".to_owned(),
                dependency_group_ids: vec![seed.id.clone()],
                context_root: None,
                context: Vec::new(),
                operations: vec![
                    Operation::SequenceInsert {
                        id: format!("{id}:0"),
                        container_id: "sequence".to_owned(),
                        element_id: format!("{id}:0"),
                        after_position_id: Some("seed:0".to_owned()),
                        value: CanonicalValue::String {
                            value: actor.to_owned(),
                        },
                    },
                    Operation::SequenceMove {
                        id: format!("{id}:1"),
                        container_id: "sequence".to_owned(),
                        element_id: "seed:0".to_owned(),
                        after_position_id: None,
                    },
                ],
            }
        }))
        .collect();
    Scenario {
        law: "engine.concurrent_sequence".to_owned(),
        name: "reverse_delivery".to_owned(),
        epoch: "1".to_owned(),
        containers: vec![Container {
            id: "sequence".to_owned(),
            kind: ContainerKind::Sequence,
        }],
        groups,
        deliveries: Vec::new(),
        prefixes: Vec::new(),
        expected: serde_json::Value::Null,
    }
}

fn concurrent_tree_placement_scenario() -> Scenario {
    let seed = Group {
        id: "seed:1".to_owned(),
        actor_id: "seed".to_owned(),
        counter: "1".to_owned(),
        epoch: "1".to_owned(),
        dependency_group_ids: Vec::new(),
        context_root: None,
        context: Vec::new(),
        operations: vec![Operation::TreeInsert {
            id: "seed:0".to_owned(),
            container_id: "tree".to_owned(),
            node_id: "seed:0".to_owned(),
            parent_node_id: None,
            after_position_id: None,
            value: CanonicalValue::String {
                value: "seed".to_owned(),
            },
        }],
    };
    let groups = std::iter::once(seed.clone())
        .chain(["a", "b", "c", "d"].into_iter().map(|actor| {
            let id = format!("{actor}:1");
            Group {
                id: id.clone(),
                actor_id: actor.to_owned(),
                counter: "1".to_owned(),
                epoch: "1".to_owned(),
                dependency_group_ids: vec![seed.id.clone()],
                context_root: None,
                context: Vec::new(),
                operations: vec![
                    Operation::TreeInsert {
                        id: format!("{id}:0"),
                        container_id: "tree".to_owned(),
                        node_id: format!("{id}:0"),
                        parent_node_id: None,
                        after_position_id: Some("seed:0".to_owned()),
                        value: CanonicalValue::String {
                            value: actor.to_owned(),
                        },
                    },
                    Operation::TreeMove {
                        id: format!("{id}:1"),
                        container_id: "tree".to_owned(),
                        node_id: "seed:0".to_owned(),
                        parent_node_id: None,
                        after_position_id: None,
                    },
                ],
            }
        }))
        .collect();
    Scenario {
        law: "engine.concurrent_tree".to_owned(),
        name: "reverse_delivery".to_owned(),
        epoch: "1".to_owned(),
        containers: vec![Container {
            id: "tree".to_owned(),
            kind: ContainerKind::Tree,
        }],
        groups,
        deliveries: Vec::new(),
        prefixes: Vec::new(),
        expected: serde_json::Value::Null,
    }
}

/// Whether every container kind a scenario can reach — declared or created — is one the engine
/// implements.
fn permutations(values: &mut [String], start: usize, output: &mut Vec<Vec<String>>) {
    if start == values.len() {
        output.push(values.to_vec());
        return;
    }
    for index in start..values.len() {
        values.swap(start, index);
        permutations(values, start + 1, output);
        values.swap(start, index);
    }
}

#[test]
fn the_engine_agrees_with_the_reference_on_every_declared_delivery() {
    let mut compared = 0_usize;
    let mut covered = 0_usize;
    for (path, scenario) in cases() {
        covered += 1;
        for delivery in &scenario.deliveries {
            let engine = protocol::evaluate(&scenario, delivery)
                .unwrap_or_else(|error| panic!("case {path} refused: {error}"));
            assert_eq!(
                engine,
                reference::evaluate(&scenario, delivery),
                "case {path} disagrees with the reference under delivery {delivery:?}"
            );
            compared += 1;
        }
        for prefix in &scenario.prefixes {
            let engine = protocol::evaluate(&scenario, &prefix.delivery)
                .unwrap_or_else(|error| panic!("case {path} refused: {error}"));
            assert_eq!(
                engine,
                reference::evaluate(&scenario, &prefix.delivery),
                "case {path} disagrees with the reference under prefix {:?}",
                prefix.delivery
            );
            compared += 1;
        }
    }
    eprintln!(
        "differential: {covered} cases covered, {compared} comparisons, {} refused",
        cases().len() - covered
    );
    assert!(
        covered >= 25,
        "the differential corpus shrank to {covered} cases; a shrinking corpus proves less, not more"
    );
    assert!(
        compared >= covered,
        "every case must be compared at least once"
    );
}

#[test]
fn the_engine_matches_the_reference_for_reverse_delivered_concurrent_text_inserts() {
    let scenario = concurrent_text_scenario();
    let delivery = scenario
        .groups
        .iter()
        .rev()
        .map(|group| group.id.clone())
        .collect::<Vec<_>>();
    assert_eq!(
        protocol::evaluate(&scenario, &delivery).expect("engine accepts concurrent text"),
        reference::evaluate(&scenario, &delivery),
    );
}

#[test]
fn the_engine_matches_the_reference_for_reverse_delivered_concurrent_sequence_placements() {
    let scenario = concurrent_sequence_placement_scenario();
    let delivery = scenario
        .groups
        .iter()
        .rev()
        .map(|group| group.id.clone())
        .collect::<Vec<_>>();
    assert_eq!(
        protocol::evaluate(&scenario, &delivery).expect("engine accepts concurrent sequence"),
        reference::evaluate(&scenario, &delivery),
    );
}

#[test]
fn the_engine_matches_the_reference_for_reverse_delivered_concurrent_tree_placements() {
    let scenario = concurrent_tree_placement_scenario();
    let delivery = scenario
        .groups
        .iter()
        .rev()
        .map(|group| group.id.clone())
        .collect::<Vec<_>>();
    assert_eq!(
        protocol::evaluate(&scenario, &delivery).expect("engine accepts concurrent tree"),
        reference::evaluate(&scenario, &delivery),
    );
}

#[test]
fn the_engine_agrees_with_the_reference_under_every_delivery_order() {
    for (path, scenario) in cases() {
        let mut ids: Vec<_> = scenario
            .groups
            .iter()
            .map(|group| group.id.clone())
            .collect();
        let mut orders = Vec::new();
        permutations(&mut ids, 0, &mut orders);
        for delivery in orders {
            let engine = protocol::evaluate(&scenario, &delivery)
                .unwrap_or_else(|error| panic!("case {path} refused: {error}"));
            assert_eq!(
                engine,
                reference::evaluate(&scenario, &delivery),
                "case {path} disagrees with the reference under order {delivery:?}"
            );
        }
    }
}

/// Every strict prefix of every delivery order, which is where a fold that reads state it should
/// not yet have shows up.
#[test]
fn the_engine_agrees_with_the_reference_on_partial_deliveries() {
    for (path, scenario) in cases() {
        let mut ids: Vec<_> = scenario
            .groups
            .iter()
            .map(|group| group.id.clone())
            .collect();
        let mut orders = Vec::new();
        permutations(&mut ids, 0, &mut orders);
        for order in orders {
            for length in 0..order.len() {
                let delivery = &order[..length];
                let engine = protocol::evaluate(&scenario, delivery)
                    .unwrap_or_else(|error| panic!("case {path} refused: {error}"));
                assert_eq!(
                    engine,
                    reference::evaluate(&scenario, delivery),
                    "case {path} disagrees with the reference on partial delivery {delivery:?}"
                );
            }
        }
    }
}
