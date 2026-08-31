use std::{fs, path::PathBuf};

#[path = "support/text_mark_index.rs"]
mod text_mark_index;

use text_mark_index::{derive, derive_overlay, Fixture, Mutant};

fn fixture() -> Fixture {
    let bytes = fs::read(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../protocol/crdt/v1/hosted/native-component.json"),
    )
    .expect("text-mark fixture is readable");
    let root: serde_json::Value = serde_json::from_slice(&bytes).expect("native fixture is JSON");
    serde_json::from_value(root["textMarkIndex"].clone()).expect("text-mark fixture is strict JSON")
}

#[test]
fn independent_rust_model_matches_every_normative_byte_and_meter() {
    let fixture = fixture();
    let actual = derive(&fixture, None).expect("text-mark index derives");
    assert_eq!(actual, fixture.expected);
}

#[test]
fn million_scalar_overlay_is_source_free_and_bounded() {
    let fixture = fixture();
    let actual = derive_overlay(&fixture, None).expect("text-mark overlay derives");
    assert_eq!(actual, fixture.overlay_probe.expected);
    for mutant in &fixture.overlay_probe.mutants {
        let changed = derive_overlay(&fixture, Some(*mutant));
        if matches!(mutant, text_mark_index::OverlayMutant::StaleOverlaySummary) {
            assert_eq!(changed.unwrap_err(), "mark map summary count mismatch");
        } else {
            assert_ne!(
                changed.expect("overlay mutant executes"),
                fixture.overlay_probe.expected
            );
        }
    }
}

#[test]
fn every_registered_false_green_is_killed() {
    let fixture = fixture();
    for mutant in &fixture.mutants {
        let result = derive(&fixture, Some(*mutant));
        if matches!(
            mutant,
            Mutant::CallerMetrics | Mutant::PartialWrites | Mutant::StaleRankEndSummary
        ) {
            assert!(result.is_err(), "{mutant:?} must reject");
        } else {
            assert_ne!(
                result.expect("mutant executes"),
                fixture.expected,
                "{mutant:?}"
            );
        }
    }
}

#[test]
fn one_record_above_the_hard_page_maximum_rejects() {
    let mut fixture = fixture();
    fixture.split_probe.records = 1;
    fixture.split_probe.payload_bytes = 32_769;
    assert_eq!(derive(&fixture, None).unwrap_err(), "mark page hard bound");
}
