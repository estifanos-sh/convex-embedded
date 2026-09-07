//! The engine against the oracle, over the corpus the oracle is already held to.
//!
//! `reference::evaluate` decides what a scenario means. The engine's only claim is that it reaches
//! the same answer without replaying the history to get there, so the claim is checked the only
//! way it can be: every normative case, every declared delivery, every declared prefix, and every
//! complete permutation of the deliverable groups — because a delivery order the engine has never
//! seen is exactly where an incremental fold goes wrong.
//!
//! Sequence and tree containers are not implemented. This file asserts the refusal rather than
//! skipping them quietly, so a future implementation cannot land untested and a wrong answer
//! cannot be mistaken for an absent one.

#[allow(dead_code)]
#[path = "../src/codec_reference.rs"]
mod codec_reference;
#[path = "../src/limits_reference.rs"]
mod limits_reference;
#[path = "support/protocol.rs"]
mod protocol;

use std::{fs, path::PathBuf};

use convex_crdt::{engine, EngineError};

use crate::protocol::{ContainerKind, Manifest, Operation, Scenario};

fn corpus() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../protocol/crdt/v1")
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

/// Whether every container kind a scenario can reach — declared or created — is one the engine
/// implements.
fn implemented(scenario: &Scenario) -> bool {
    let ordered =
        |kind: ContainerKind| matches!(kind, ContainerKind::Sequence | ContainerKind::Tree);
    if scenario
        .containers
        .iter()
        .any(|container| ordered(container.kind))
    {
        return false;
    }
    !scenario.groups.iter().any(|group| {
        group.operations.iter().any(|operation| match operation {
            Operation::ContainerCreate { kind, .. } => ordered(*kind),
            Operation::SequenceInsert { .. }
            | Operation::SequenceMove { .. }
            | Operation::SequenceRetract { .. }
            | Operation::TreeInsert { .. }
            | Operation::TreeMove { .. }
            | Operation::TreeRetract { .. } => true,
            _ => false,
        })
    })
}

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
        if !implemented(&scenario) {
            continue;
        }
        covered += 1;
        for delivery in &scenario.deliveries {
            let engine = engine::evaluate(&scenario, delivery)
                .unwrap_or_else(|error| panic!("case {path} refused: {error}"));
            assert_eq!(
                engine,
                convex_crdt::evaluate(&scenario, delivery),
                "case {path} disagrees with the reference under delivery {delivery:?}"
            );
            compared += 1;
        }
        for prefix in &scenario.prefixes {
            let engine = engine::evaluate(&scenario, &prefix.delivery)
                .unwrap_or_else(|error| panic!("case {path} refused: {error}"));
            assert_eq!(
                engine,
                convex_crdt::evaluate(&scenario, &prefix.delivery),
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
fn the_engine_agrees_with_the_reference_under_every_delivery_order() {
    for (path, scenario) in cases() {
        if !implemented(&scenario) {
            continue;
        }
        let mut ids: Vec<_> = scenario
            .groups
            .iter()
            .map(|group| group.id.clone())
            .collect();
        let mut orders = Vec::new();
        permutations(&mut ids, 0, &mut orders);
        for delivery in orders {
            let engine = engine::evaluate(&scenario, &delivery)
                .unwrap_or_else(|error| panic!("case {path} refused: {error}"));
            assert_eq!(
                engine,
                convex_crdt::evaluate(&scenario, &delivery),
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
        if !implemented(&scenario) {
            continue;
        }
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
                let engine = engine::evaluate(&scenario, delivery)
                    .unwrap_or_else(|error| panic!("case {path} refused: {error}"));
                assert_eq!(
                    engine,
                    convex_crdt::evaluate(&scenario, delivery),
                    "case {path} disagrees with the reference on partial delivery {delivery:?}"
                );
            }
        }
    }
}

#[test]
fn the_engine_refuses_the_container_kinds_it_does_not_implement() {
    let mut refused = 0_usize;
    for (path, scenario) in cases() {
        if implemented(&scenario) {
            continue;
        }
        let delivery: Vec<_> = scenario
            .groups
            .iter()
            .map(|group| group.id.clone())
            .collect();
        let outcome = engine::evaluate(&scenario, &delivery);
        assert!(
            matches!(outcome, Err(EngineError::UnsupportedKind(_))),
            "case {path} uses an unimplemented kind but the engine answered it anyway"
        );
        refused += 1;
    }
    assert!(
        refused > 0,
        "the refusal is only evidence while some case actually reaches it"
    );
}
