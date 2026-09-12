#[path = "support/reference.rs"]
mod reference;

use std::{fs, path::PathBuf};

use crate::protocol::{Manifest, Scenario};

#[path = "support/protocol.rs"]
mod protocol;

fn corpus() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../protocol/merge")
}

fn read(path: &str) -> Vec<u8> {
    fs::read(corpus().join(path)).unwrap_or_else(|error| panic!("cannot read {path}: {error}"))
}

#[test]
fn rust_reference_evaluates_every_logical_case_and_prefix() {
    let manifest = Manifest::decode_json(&read("manifest.json")).expect("valid manifest");
    for file in &manifest.cases {
        let scenario = Scenario::decode_json(&read(&file.path))
            .unwrap_or_else(|error| panic!("invalid case {}: {error}", file.path));
        for delivery in &scenario.deliveries {
            assert_eq!(
                reference::evaluate(&scenario, delivery),
                scenario.expected,
                "case {} disagrees for delivery {delivery:?}",
                file.path
            );
        }
        for prefix in &scenario.prefixes {
            assert_eq!(
                reference::evaluate(&scenario, &prefix.delivery),
                prefix.expected,
                "case {} disagrees for prefix {:?}",
                file.path,
                prefix.delivery
            );
        }
    }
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
fn rust_reference_converges_for_every_complete_delivery_order() {
    let manifest = Manifest::decode_json(&read("manifest.json")).expect("valid manifest");
    for file in &manifest.cases {
        let scenario = Scenario::decode_json(&read(&file.path))
            .unwrap_or_else(|error| panic!("invalid case {}: {error}", file.path));
        let mut ids: Vec<_> = scenario
            .groups
            .iter()
            .map(|group| group.id.clone())
            .collect();
        let mut deliveries = Vec::new();
        permutations(&mut ids, 0, &mut deliveries);
        for delivery in deliveries {
            assert_eq!(
                reference::evaluate(&scenario, &delivery),
                scenario.expected,
                "case {} did not converge for {delivery:?}",
                file.path
            );
        }
    }
}

#[test]
fn mark_affinity_fixture_kills_collapsed_boundary_mutant() {
    let scenario =
        Scenario::decode_json(&read("cases/text/marks-affinity.json")).expect("valid scenario");
    let delivery: Vec<_> = scenario
        .groups
        .iter()
        .map(|group| group.id.clone())
        .collect();
    assert_ne!(
        reference::evaluate_with_text_mark_mutant(
            &scenario,
            &delivery,
            Some(reference::TextMarkMutant::CollapseFixedToExpand),
        ),
        scenario.expected
    );
}

#[test]
fn known_hidden_fixture_kills_enclosed_known_scalar_mutant() {
    let scenario = Scenario::decode_json(&read("cases/text/marks-concurrent-visibility.json"))
        .expect("valid scenario");
    let delivery: Vec<_> = scenario
        .groups
        .iter()
        .map(|group| group.id.clone())
        .collect();
    assert_ne!(
        reference::evaluate_with_text_mark_mutant(
            &scenario,
            &delivery,
            Some(reference::TextMarkMutant::CoverKnownEnclosed),
        ),
        scenario.expected
    );
}
