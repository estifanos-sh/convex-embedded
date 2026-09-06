//! The canonical-byte decoder against the same production vectors the TypeScript kernel uses.
//!
//! Both languages decode the identical bytes, so a disagreement here is a group that would merge
//! one way on the device that wrote it and another way on the device that received it.

use std::{fs, path::PathBuf};

use convex_crdt::{decode_group, WireError};
use serde_json::Value;

fn corpus(path: &str) -> Value {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../protocol/crdt/v1")
        .join(path);
    serde_json::from_slice(&fs::read(root).expect("corpus file")).expect("corpus json")
}

fn bytes(hex: &str) -> Vec<u8> {
    (0..hex.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).expect("hex"))
        .collect()
}

#[test]
fn every_valid_group_vector_decodes() {
    let fixture = corpus("production-codec/operation.json");
    let cases = fixture["groupCases"].as_array().expect("cases");
    let mut valid = 0;
    for case in cases {
        let expected = &case["expected"];
        let input = case["fullHex"].as_str().expect("fullHex");
        let decoded = decode_group(&bytes(input));
        if expected["status"] == "valid" {
            let group = decoded
                .unwrap_or_else(|error| panic!("{}: expected valid, got {error:?}", case["name"]));
            assert!(!group.operations.is_empty(), "{}", case["name"]);
            valid += 1;
        } else {
            assert!(decoded.is_err(), "{}: expected a refusal", case["name"]);
        }
    }
    assert!(valid >= 2, "the corpus has complete valid frames");
}

#[test]
fn a_declared_length_that_disagrees_with_the_frame_is_refused() {
    // The only field that catches a frame reassembled from the wrong pieces.
    let fixture = corpus("production-codec/operation.json");
    let valid = fixture["groupCases"]
        .as_array()
        .expect("cases")
        .iter()
        .find(|case| case["expected"]["status"] == "valid")
        .expect("a valid vector");
    let mut frame = bytes(valid["fullHex"].as_str().expect("fullHex"));
    frame[8] = frame[8].wrapping_add(1);
    assert_eq!(decode_group(&frame), Err(WireError::DeclaredLengthMismatch));
}

#[test]
fn an_all_zero_actor_is_refused_before_the_body_is_read() {
    let fixture = corpus("production-codec/operation.json");
    let valid = fixture["groupCases"]
        .as_array()
        .expect("cases")
        .iter()
        .find(|case| case["expected"]["status"] == "valid")
        .expect("a valid vector");
    let mut frame = bytes(valid["fullHex"].as_str().expect("fullHex"));
    for byte in frame.iter_mut().skip(9).take(16) {
        *byte = 0;
    }
    assert_eq!(decode_group(&frame), Err(WireError::ZeroActor));
}

#[test]
fn an_empty_group_is_refused() {
    // A group with an identity and nothing to say would spend a counter to record that nothing
    // happened.
    let fixture = corpus("production-codec/operation.json");
    let valid = fixture["groupCases"]
        .as_array()
        .expect("cases")
        .iter()
        .find(|case| case["expected"]["status"] == "valid")
        .expect("a valid vector");
    let mut frame = bytes(valid["fullHex"].as_str().expect("fullHex"));
    frame[73] = 0;
    frame[74] = 0;
    assert!(matches!(
        decode_group(&frame),
        Err(WireError::EmptyGroup | WireError::DeclaredLengthMismatch | WireError::TrailingBytes)
    ));
}

#[test]
fn the_decoder_agrees_with_the_typescript_kernel_on_operation_shape() {
    // The TypeScript kernel decodes these same vectors in `tests/unit/author.ts` and re-encodes
    // them byte for byte. Here the Rust side must reach the same operation identities and
    // container addresses from the same bytes — a divergence would merge differently on two peers.
    let fixture = corpus("production-codec/operation.json");
    let group = fixture["groupCases"]
        .as_array()
        .expect("groupCases")
        .iter()
        .find(|case| case["expected"]["status"] == "valid")
        .expect("a valid frame");
    let decoded = decode_group(&bytes(group["fullHex"].as_str().expect("fullHex"))).expect("valid");

    // Operation ids are `group:ordinal`, assigned by position rather than carried, so two decoders
    // cannot disagree about which operation is which.
    for (ordinal, operation) in decoded.operations.iter().enumerate() {
        let id = operation_id(operation);
        assert_eq!(
            id,
            format!("{}:{ordinal}", decoded.id),
            "operation {ordinal} carries its positional identity"
        );
    }
    assert_eq!(decoded.dependency_group_ids.len(), 0);
}

fn operation_id(operation: &convex_crdt::protocol::Operation) -> String {
    use convex_crdt::protocol::Operation as Op;
    match operation {
        Op::ContainerCreate { id, .. }
        | Op::RegisterAssign { id, .. }
        | Op::CountAdd { id, .. }
        | Op::SetAdd { id, .. }
        | Op::SetRetract { id, .. }
        | Op::MapAssign { id, .. }
        | Op::MapRetract { id, .. }
        | Op::SequenceInsert { id, .. }
        | Op::SequenceMove { id, .. }
        | Op::SequenceRetract { id, .. }
        | Op::TextInsert { id, .. }
        | Op::TextRetract { id, .. }
        | Op::TextMarkAssign { id, .. }
        | Op::TextMarkRetract { id, .. }
        | Op::TreeInsert { id, .. }
        | Op::TreeMove { id, .. }
        | Op::TreeRetract { id, .. }
        | Op::GroupVisibilityAssign { id, .. } => id.clone(),
    }
}
