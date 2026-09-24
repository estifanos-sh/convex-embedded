//! The engine against the corpus.
//!
//! Each case records the state every declared delivery and prefix must expose. The engine reaches
//! it without replaying the history, so the claim is checked the only way it can be: every
//! normative case, every declared delivery, every declared prefix, and every complete permutation
//! of the deliverable groups — because a delivery order the engine has never seen is exactly
//! where an incremental fold goes wrong.

#[path = "support/protocol.rs"]
mod protocol;

use std::{collections::HashMap, fs, path::PathBuf};

use crate::protocol::{
    fixtures, CanonicalValue, Container, ContainerKind, Group, Operation, Scenario,
};

fn corpus() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../protocol/merge")
}

fn read(path: &str) -> Vec<u8> {
    fs::read(corpus().join(path)).unwrap_or_else(|error| panic!("cannot read {path}: {error}"))
}

fn cases() -> Vec<(String, Scenario)> {
    fixtures("cases")
        .into_iter()
        .map(|path| {
            let scenario = Scenario::decode_json(&read(&path))
                .unwrap_or_else(|error| panic!("invalid case {path}: {error}"));
            (path, scenario)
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

#[test]
fn the_engine_reaches_the_expected_state_on_every_declared_delivery() {
    let mut compared = 0_usize;
    let mut covered = 0_usize;
    for (path, scenario) in cases() {
        covered += 1;
        assert!(
            !scenario.deliveries.is_empty(),
            "case {path} declares no delivery, so it asserts nothing about convergence"
        );
        for delivery in &scenario.deliveries {
            let engine = protocol::evaluate(&scenario, delivery)
                .unwrap_or_else(|error| panic!("case {path} refused: {error}"));
            assert_eq!(
                engine, scenario.expected,
                "case {path} diverged under delivery {delivery:?}"
            );
            compared += 1;
        }
        for prefix in &scenario.prefixes {
            let engine = protocol::evaluate(&scenario, &prefix.delivery)
                .unwrap_or_else(|error| panic!("case {path} refused: {error}"));
            assert_eq!(
                engine, prefix.expected,
                "case {path} diverged under prefix {:?}",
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
fn the_engine_converges_for_reverse_delivered_concurrent_text_inserts() {
    let scenario = concurrent_text_scenario();
    let delivery = scenario
        .groups
        .iter()
        .rev()
        .map(|group| group.id.clone())
        .collect::<Vec<_>>();
    let forward: Vec<_> = scenario
        .groups
        .iter()
        .map(|group| group.id.clone())
        .collect();
    assert_eq!(
        protocol::evaluate(&scenario, &delivery).expect("engine accepts concurrent text"),
        protocol::evaluate(&scenario, &forward).expect("engine accepts concurrent text"),
    );
}

#[test]
fn the_engine_converges_for_reverse_delivered_concurrent_sequence_placements() {
    let scenario = concurrent_sequence_placement_scenario();
    let delivery = scenario
        .groups
        .iter()
        .rev()
        .map(|group| group.id.clone())
        .collect::<Vec<_>>();
    let forward: Vec<_> = scenario
        .groups
        .iter()
        .map(|group| group.id.clone())
        .collect();
    assert_eq!(
        protocol::evaluate(&scenario, &delivery).expect("engine accepts concurrent sequence"),
        protocol::evaluate(&scenario, &forward).expect("engine accepts concurrent sequence"),
    );
}

#[test]
fn the_engine_converges_for_reverse_delivered_concurrent_tree_placements() {
    let scenario = concurrent_tree_placement_scenario();
    let delivery = scenario
        .groups
        .iter()
        .rev()
        .map(|group| group.id.clone())
        .collect::<Vec<_>>();
    let forward: Vec<_> = scenario
        .groups
        .iter()
        .map(|group| group.id.clone())
        .collect();
    assert_eq!(
        protocol::evaluate(&scenario, &delivery).expect("engine accepts concurrent tree"),
        protocol::evaluate(&scenario, &forward).expect("engine accepts concurrent tree"),
    );
}

/// Every complete delivery order, walked as the tree of orders so each prefix is delivered once,
/// onto a clone of its parent prefix's engine; every leaf must expose the case's expected state.
#[test]
fn the_engine_converges_under_every_delivery_order() {
    for (path, scenario) in cases() {
        let empty = merge::Engine::new(&scenario.epoch, &scenario.containers)
            .unwrap_or_else(|error| panic!("case {path} refused: {error}"));
        let walk = Prefixes {
            path: &path,
            scenario: &scenario,
        };
        let orders = if scenario.groups.len() < 2 {
            walk.complete(&empty, &mut Vec::new())
        } else {
            // Each first delivery roots an independent subtree of orders.
            std::thread::scope(|scope| {
                let subtrees: Vec<_> = (0..scenario.groups.len())
                    .map(|first| {
                        let (walk, empty) = (&walk, empty.clone());
                        scope.spawn(move || {
                            let engine = walk.deliver(&empty, first);
                            walk.complete(&engine, &mut vec![first])
                        })
                    })
                    .collect();
                subtrees
                    .into_iter()
                    .map(|subtree| subtree.join().expect("an order subtree completes"))
                    .sum()
            })
        };
        let every: usize = (1..=scenario.groups.len()).product();
        assert_eq!(
            orders, every,
            "case {path} walked {orders} of its {every} orders"
        );
    }
}

/// Every strict prefix of every delivery order, which is where a fold that reads state it should
/// not yet have shows up: the same set of groups, in whatever order, is one state.
#[test]
fn the_engine_converges_on_partial_deliveries() {
    for (path, scenario) in cases() {
        let empty = merge::Engine::new(&scenario.epoch, &scenario.containers)
            .unwrap_or_else(|error| panic!("case {path} refused: {error}"));
        let walk = Prefixes {
            path: &path,
            scenario: &scenario,
        };
        walk.check(&empty, &[], &mut HashMap::new());
        if scenario.groups.len() < 2 {
            continue;
        }
        // Each first delivery roots an independent subtree of orders.
        std::thread::scope(|scope| {
            for first in 0..scenario.groups.len() {
                let (walk, empty) = (&walk, empty.clone());
                scope.spawn(move || {
                    let engine = walk.deliver(&empty, first);
                    walk.walk(&engine, &mut vec![first], &mut HashMap::new());
                });
            }
        });
    }
}

/// Every proper prefix of every delivery order of one case, walked as the tree of orders so each
/// prefix is delivered once, onto its parent prefix's engine: each must expose what the same
/// groups delivered in sorted order do.
struct Prefixes<'a> {
    path: &'a str,
    scenario: &'a Scenario,
}

impl Prefixes<'_> {
    fn deliver(&self, engine: &merge::Engine, group: usize) -> merge::Engine {
        let mut next = engine.clone();
        next.deliver(&self.scenario.groups[group])
            .unwrap_or_else(|error| panic!("case {} refused: {error}", self.path));
        next
    }

    /// Every order extending `delivery`, each complete one checked against the expected state.
    fn complete(&self, engine: &merge::Engine, delivery: &mut Vec<usize>) -> usize {
        if delivery.len() == self.scenario.groups.len() {
            assert_eq!(
                engine.observe(),
                self.scenario.expected,
                "case {} did not converge under order {:?}",
                self.path,
                delivery
                    .iter()
                    .map(|group| self.scenario.groups[*group].id.as_str())
                    .collect::<Vec<_>>()
            );
            return 1;
        }
        let mut orders = 0;
        for group in 0..self.scenario.groups.len() {
            if delivery.contains(&group) {
                continue;
            }
            let next = self.deliver(engine, group);
            delivery.push(group);
            orders += self.complete(&next, delivery);
            delivery.pop();
        }
        orders
    }

    fn walk(
        &self,
        engine: &merge::Engine,
        delivery: &mut Vec<usize>,
        sorted: &mut HashMap<u32, serde_json::Value>,
    ) {
        self.check(engine, delivery, sorted);
        if delivery.len() + 1 >= self.scenario.groups.len() {
            return;
        }
        for group in 0..self.scenario.groups.len() {
            if delivery.contains(&group) {
                continue;
            }
            let next = self.deliver(engine, group);
            delivery.push(group);
            self.walk(&next, delivery, sorted);
            delivery.pop();
        }
    }

    fn check(
        &self,
        engine: &merge::Engine,
        delivery: &[usize],
        sorted: &mut HashMap<u32, serde_json::Value>,
    ) {
        let set = delivery.iter().fold(0_u32, |set, group| set | 1 << group);
        let expected = sorted.entry(set).or_insert_with(|| {
            let mut ids = delivery
                .iter()
                .map(|group| self.scenario.groups[*group].id.clone())
                .collect::<Vec<_>>();
            ids.sort();
            protocol::evaluate(self.scenario, &ids)
                .unwrap_or_else(|error| panic!("case {} refused: {error}", self.path))
        });
        assert_eq!(
            engine.observe(),
            *expected,
            "case {} did not converge on partial delivery {:?}",
            self.path,
            delivery
                .iter()
                .map(|group| self.scenario.groups[*group].id.as_str())
                .collect::<Vec<_>>()
        );
    }
}
