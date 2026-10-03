#![cfg(feature = "testkit")]

use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
};

use hegel::{generators as gs, Hegel, TestCase};
use serde_json::{json, Value};

use protocol::{CanonicalValue, Container, ContainerKind, Group, Operation, Scenario};

use crate::{history, protocol};

const MOVE_ACTORS: [&str; 6] = ["a", "b", "m", "z", "é", "Ω"];

#[derive(Clone, Debug)]
struct Program {
    values: Vec<String>,
    target_raw: usize,
    first_anchor_raw: usize,
    second_anchor_raw: usize,
    first_actor_raw: usize,
    second_actor_raw: usize,
    retract_target: bool,
    retract_raw: usize,
    later_value: String,
    delivery_ranks: Vec<u8>,
}

struct Normalized<'a> {
    target: usize,
    anchors: [Option<usize>; 2],
    retract: usize,
    actors: [&'a str; 2],
}

#[derive(Clone)]
struct Priority {
    height: usize,
    actor: String,
    counter: usize,
    ordinal: usize,
}

#[derive(Clone)]
struct Placement {
    id: String,
    element_id: String,
    after_position_id: Option<String>,
    priority: Priority,
}

fn compare_priority(left: &Priority, right: &Priority) -> Ordering {
    left.height
        .cmp(&right.height)
        .then_with(|| left.actor.as_bytes().cmp(right.actor.as_bytes()))
        .then_with(|| left.counter.cmp(&right.counter))
        .then_with(|| left.ordinal.cmp(&right.ordinal))
}

fn normalized(program: &Program) -> Normalized<'_> {
    let target = program.target_raw % program.values.len();
    let alternatives: Vec<_> = (0..program.values.len())
        .filter(|index| *index != target)
        .collect();
    let anchor = |raw: usize| {
        let selected = raw % (alternatives.len() + 1);
        (selected < alternatives.len()).then(|| alternatives[selected])
    };
    let first_actor = program.first_actor_raw % MOVE_ACTORS.len();
    let mut second_actor = program.second_actor_raw % (MOVE_ACTORS.len() - 1);
    if second_actor >= first_actor {
        second_actor += 1;
    }
    Normalized {
        target,
        anchors: [
            anchor(program.first_anchor_raw),
            anchor(program.second_anchor_raw),
        ],
        retract: if program.retract_target {
            target
        } else {
            alternatives[program.retract_raw % alternatives.len()]
        },
        actors: [MOVE_ACTORS[first_actor], MOVE_ACTORS[second_actor]],
    }
}

fn group(actor: &str, dependencies: Vec<String>, operations: Vec<Operation>) -> Group {
    Group {
        lineage: [0; 32],
        id: format!("{actor}:1"),
        actor_id: actor.to_owned(),
        counter: "1".to_owned(),
        epoch: "1".to_owned(),
        dependency_group_ids: dependencies,
        context_root: None,
        witness: merge::witness::Witness::default(),
        operations,
    }
}

fn string_value(value: &str) -> CanonicalValue {
    CanonicalValue::String {
        value: value.to_owned(),
    }
}

fn scenario_for(program: &Program) -> Scenario {
    let normalized = normalized(program);
    let seed = group(
        "seed",
        Vec::new(),
        program
            .values
            .iter()
            .enumerate()
            .map(|(ordinal, value)| Operation::SequenceInsert {
                id: format!("seed:1:{ordinal}"),
                container_id: "sequence".to_owned(),
                element_id: format!("seed:1:{ordinal}"),
                after_position_id: ordinal
                    .checked_sub(1)
                    .map(|prior| format!("seed:1:{prior}")),
                value: string_value(value),
            })
            .collect(),
    );
    let moves: Vec<_> = normalized
        .actors
        .iter()
        .enumerate()
        .map(|(index, actor)| {
            group(
                actor,
                vec![seed.id.clone()],
                vec![Operation::SequenceMove {
                    id: format!("{actor}:1:0"),
                    container_id: "sequence".to_owned(),
                    element_id: format!("seed:1:{}", normalized.target),
                    after_position_id: normalized.anchors[index]
                        .map(|anchor| format!("seed:1:{anchor}")),
                }],
            )
        })
        .collect();
    let retract = group(
        "retract",
        vec![seed.id.clone()],
        vec![Operation::SequenceRetract {
            id: "retract:1:0".to_owned(),
            container_id: "sequence".to_owned(),
            element_id: format!("seed:1:{}", normalized.retract),
        }],
    );
    let losing_actor = normalized
        .actors
        .iter()
        .min_by(|left, right| left.as_bytes().cmp(right.as_bytes()))
        .expect("two actors");
    let mut later_dependencies = vec![moves[0].id.clone(), moves[1].id.clone(), retract.id.clone()];
    later_dependencies.sort_by(|left, right| left.as_bytes().cmp(right.as_bytes()));
    let later = group(
        "later",
        later_dependencies,
        vec![Operation::SequenceInsert {
            id: "later:1:0".to_owned(),
            container_id: "sequence".to_owned(),
            element_id: "later:1:0".to_owned(),
            after_position_id: Some(format!("{losing_actor}:1:0")),
            value: string_value(&program.later_value),
        }],
    );
    let groups = vec![seed, moves[0].clone(), moves[1].clone(), retract, later];
    let mut ranked: Vec<_> = groups
        .iter()
        .enumerate()
        .map(|(index, current)| {
            (
                program
                    .delivery_ranks
                    .get(index)
                    .copied()
                    .unwrap_or_default(),
                std::cmp::Reverse(index),
                current.id.clone(),
            )
        })
        .collect();
    ranked.sort();
    let scenario = Scenario {
        law: "sequence.stable-placement".to_owned(),
        name: "drawn operation content".to_owned(),
        epoch: "1".to_owned(),
        containers: vec![Container {
            id: "sequence".to_owned(),
            kind: ContainerKind::Sequence,
        }],
        groups,
        deliveries: vec![ranked.into_iter().map(|(_, _, id)| id).collect()],
        prefixes: Vec::new(),
        expected: json!({}),
    };
    scenario.validate().expect("generated scenario is valid");
    scenario
}

fn simple_model(program: &Program) -> Value {
    let normalized = normalized(program);
    let mut values: HashMap<String, CanonicalValue> = program
        .values
        .iter()
        .enumerate()
        .map(|(ordinal, value)| (format!("seed:1:{ordinal}"), string_value(value)))
        .collect();
    values.insert("later:1:0".to_owned(), string_value(&program.later_value));
    let mut placements: Vec<_> = program
        .values
        .iter()
        .enumerate()
        .map(|(ordinal, _)| Placement {
            id: format!("seed:1:{ordinal}"),
            element_id: format!("seed:1:{ordinal}"),
            after_position_id: ordinal
                .checked_sub(1)
                .map(|prior| format!("seed:1:{prior}")),
            priority: Priority {
                height: 0,
                actor: "seed".to_owned(),
                counter: 1,
                ordinal,
            },
        })
        .collect();
    for (index, actor) in normalized.actors.iter().enumerate() {
        placements.push(Placement {
            id: format!("{actor}:1:0"),
            element_id: format!("seed:1:{}", normalized.target),
            after_position_id: normalized.anchors[index].map(|anchor| format!("seed:1:{anchor}")),
            priority: Priority {
                height: 1,
                actor: (*actor).to_owned(),
                counter: 1,
                ordinal: 0,
            },
        });
    }
    let losing_actor = normalized
        .actors
        .iter()
        .min_by(|left, right| left.as_bytes().cmp(right.as_bytes()))
        .expect("two actors");
    placements.push(Placement {
        id: "later:1:0".to_owned(),
        element_id: "later:1:0".to_owned(),
        after_position_id: Some(format!("{losing_actor}:1:0")),
        priority: Priority {
            height: 2,
            actor: "later".to_owned(),
            counter: 1,
            ordinal: 0,
        },
    });
    let mut winners = HashMap::<String, Placement>::new();
    let mut children = HashMap::<String, Vec<Placement>>::new();
    for placement in placements {
        if winners.get(&placement.element_id).is_none_or(|previous| {
            compare_priority(&previous.priority, &placement.priority).is_lt()
        }) {
            winners.insert(placement.element_id.clone(), placement.clone());
        }
        children
            .entry(placement.after_position_id.clone().unwrap_or_default())
            .or_default()
            .push(placement);
    }
    for bucket in children.values_mut() {
        bucket.sort_by(|left, right| compare_priority(&right.priority, &left.priority));
    }
    let retracted = format!("seed:1:{}", normalized.retract);
    let mut ordered = Vec::new();
    visit(
        "",
        &children,
        &winners,
        &retracted,
        &mut HashSet::new(),
        &mut ordered,
    );
    json!({
        "sequence": {
            "kind": "sequence",
            "elements": ordered
                .into_iter()
                .map(|id| json!({ "id": id, "value": values[&id] }))
                .collect::<Vec<_>>()
        }
    })
}

fn visit(
    anchor: &str,
    children: &HashMap<String, Vec<Placement>>,
    winners: &HashMap<String, Placement>,
    retracted: &str,
    visiting: &mut HashSet<String>,
    ordered: &mut Vec<String>,
) {
    for placement in children.get(anchor).into_iter().flatten() {
        if !visiting.insert(placement.id.clone()) {
            continue;
        }
        if winners
            .get(&placement.element_id)
            .is_some_and(|winner| winner.id == placement.id)
            && placement.element_id != retracted
        {
            ordered.push(placement.element_id.clone());
        }
        visit(
            &placement.id,
            children,
            winners,
            retracted,
            visiting,
            ordered,
        );
        visiting.remove(&placement.id);
    }
}

fn check(program: &Program) {
    let scenario = scenario_for(program);
    assert_eq!(
        protocol::evaluate(&scenario, &scenario.deliveries[0])
            .expect("the engine implements sequence"),
        simple_model(program)
    );
}

#[test]
fn the_engine_matches_a_simple_model_for_randomized_sequence_operation_content() {
    Hegel::new(|tc: TestCase| {
        let word = || gs::from_regex("[a-z]{0,4}");
        check(&Program {
            values: tc.draw(gs::vecs(word()).min_size(2).max_size(6)),
            target_raw: tc.draw(gs::integers::<usize>()),
            first_anchor_raw: tc.draw(gs::integers::<usize>()),
            second_anchor_raw: tc.draw(gs::integers::<usize>()),
            first_actor_raw: tc.draw(gs::integers::<usize>()),
            second_actor_raw: tc.draw(gs::integers::<usize>()),
            retract_target: tc.draw(gs::booleans()),
            retract_raw: tc.draw(gs::integers::<usize>()),
            later_value: tc.draw(word()),
            delivery_ranks: tc.draw(gs::vecs(gs::integers::<u8>()).min_size(5).max_size(5)),
        });
    })
    .settings(history::settings(512))
    .run();
}

/// A past shrunk failure: of two concurrent moves of one element, the first goes to the head.
#[test]
fn a_move_to_the_head_beside_a_concurrent_move_matches_the_simple_model() {
    check(&Program {
        values: vec![String::new(); 3],
        target_raw: 0,
        first_anchor_raw: 5_232_278_198_856_849_452,
        second_anchor_raw: 0,
        first_actor_raw: 0,
        second_actor_raw: 0,
        retract_target: false,
        retract_raw: 0,
        later_value: String::new(),
        delivery_ranks: vec![0; 5],
    });
}
