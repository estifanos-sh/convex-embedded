use std::{fs, path::PathBuf};

#[path = "support/native_value_family.rs"]
mod native_value_family;

use native_value_family::{derive, execute_mutant, Fixture};

fn fixture() -> Fixture {
    let bytes = fs::read(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../protocol/crdt/v1/hosted/native-component.json"),
    )
    .expect("native component fixture is readable");
    let root: serde_json::Value = serde_json::from_slice(&bytes).expect("fixture is JSON");
    serde_json::from_value(root["valueAndFamilyCodec"].clone())
        .expect("strict value/family fixture")
}

#[test]
fn kills_every_value_family_shortcut_independently() {
    let fixture = fixture();
    for mutant in &fixture.mutants {
        assert_eq!(
            execute_mutant(&fixture, &mutant.name).unwrap_err(),
            mutant.expected,
            "{}",
            mutant.name,
        );
    }
}

#[test]
fn derives_scoped_values_and_every_merge_family_independently() {
    let fixture = fixture();
    assert_eq!(fixture.status, "normative-reference-contract");
    assert_eq!(fixture.proof, "independent-models-not-real-convex");
    let actual = derive(&fixture).expect("value/family codec derives");
    if fixture.expected.is_null() {
        return;
    }
    let values = actual["values"].as_array().unwrap();
    for (case, actual) in fixture.value_cases.iter().zip(values) {
        assert_eq!(actual, &case.expected, "{}", case.name);
    }
    let families = actual["families"].as_array().unwrap();
    for (case, actual) in fixture.family_cases.iter().zip(families) {
        assert_eq!(actual, &case.expected, "{}", case.name);
    }
    let counts = actual["exactCounts"].as_array().unwrap();
    for (case, actual) in fixture.exact_count_cases.iter().zip(counts) {
        assert_eq!(actual.as_str(), case.expected_bytes_hex.as_deref());
    }
    assert_eq!(actual["splitProbe"], fixture.split_probe.expected);
    assert_eq!(actual["textRunProbe"], fixture.text_run_probe.expected);
    assert_eq!(actual["coverageProbe"], fixture.coverage_probe.expected);
    assert_eq!(
        actual["winnerFallbackProbe"],
        fixture.winner_fallback_probe.expected
    );
    assert_eq!(
        actual["retractionTransitions"],
        fixture.retraction_transitions.expected
    );
    assert_eq!(
        actual["ownerActivityTransition"],
        fixture.owner_activity_transition.expected
    );
    assert_eq!(actual["expected"], fixture.expected);
}
