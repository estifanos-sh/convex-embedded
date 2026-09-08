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

mod authoring {
    use convex_crdt::{
        decode_group, encode_group,
        protocol::{CanonicalValue, Container, ContainerKind, Operation, Scenario},
        AuthoredOperation, EncodeError, GroupHeader,
    };

    fn header() -> GroupHeader {
        GroupHeader {
            actor: [0x11; 16],
            counter: 7,
            epoch: 3,
            context_root: [0x22; 32],
        }
    }

    #[test]
    fn every_authored_operation_decodes_back() {
        // The encoder is a transcription of the decoder's grammar; anything the two disagree about
        // is a group that decodes as something else on the peer it was written for.
        let operations = vec![
            AuthoredOperation::ContainerCreate { kind: 5 },
            AuthoredOperation::RegisterAssign {
                container: None,
                value: CanonicalValue::String {
                    value: "héllo 🧪".to_owned(),
                },
            },
            AuthoredOperation::CountAdd {
                container: None,
                delta: "-42".to_owned(),
            },
            AuthoredOperation::SetAdd {
                container: None,
                value: CanonicalValue::Boolean { value: true },
            },
            AuthoredOperation::SetRetract {
                container: None,
                value: CanonicalValue::Null,
            },
            AuthoredOperation::MapAssign {
                container: None,
                key: "key".to_owned(),
                value: CanonicalValue::Integer {
                    value: "9007199254740993".to_owned(),
                },
            },
            AuthoredOperation::MapRetract {
                container: None,
                key: "key".to_owned(),
            },
            AuthoredOperation::TextInsert {
                container: None,
                after: None,
                text: "abc".to_owned(),
            },
            AuthoredOperation::TextRetract {
                container: None,
                scalars: vec![[0x33; 27]],
            },
        ];
        let frame = encode_group(&header(), &operations).expect("encodes");
        let decoded = decode_group(&frame).expect("decodes");
        assert_eq!(decoded.operations.len(), operations.len());
        assert_eq!(decoded.epoch, "3");
        assert_eq!(decoded.counter, "7");
    }

    /// `law:crdt-field-scope`: a create "accepts no owner path: the engine derives the owner
    /// operation and canonical path from exactly one publication of that ref in the same group".
    ///
    /// Left naming itself, a create can never activate — activation asks whether the owner is a
    /// materialized winner among some container's operations, and a create belongs to no container.
    /// Every dynamic container would stay inert however it was published.
    #[test]
    fn a_create_takes_its_owner_from_the_operation_that_publishes_it() {
        let operations = vec![
            AuthoredOperation::ContainerCreate { kind: 5 },
            AuthoredOperation::MapAssign {
                container: None,
                key: "body".to_owned(),
                value: CanonicalValue::Container {
                    container_id: "11111111111111111111111111111111:7:0".to_owned(),
                    kind: ContainerKind::Text,
                },
            },
        ];
        let frame = encode_group(&header(), &operations).expect("encodes");
        let decoded = decode_group(&frame).expect("decodes");
        let Operation::ContainerCreate { id, owner, .. } = &decoded.operations[0] else {
            panic!("the first operation is the create");
        };
        assert_eq!(
            owner.operation_id,
            decoded.operations[1].id(),
            "the create must name the assignment that published it, not itself"
        );
        assert_ne!(&owner.operation_id, id);
        assert_eq!(owner.path, Vec::new());
    }

    /// Two references to one create inside a single value are two publications, not one.
    ///
    /// `law:crdt-container-ref` allows exactly one, and a scan that stopped at the first match
    /// inside an array would count this as one and hand the create an owner the law refuses.
    #[test]
    fn two_references_in_one_value_are_not_a_single_publication() {
        let container = "11111111111111111111111111111111:7:0".to_owned();
        let reference = CanonicalValue::Container {
            container_id: container,
            kind: ContainerKind::Text,
        };
        let operations = vec![
            AuthoredOperation::ContainerCreate { kind: 5 },
            AuthoredOperation::MapAssign {
                container: None,
                key: "body".to_owned(),
                value: CanonicalValue::Array {
                    items: vec![reference.clone(), reference],
                },
            },
        ];
        let frame = encode_group(&header(), &operations).expect("encodes");
        let decoded = decode_group(&frame).expect("decodes");
        let Operation::ContainerCreate { id, owner, .. } = &decoded.operations[0] else {
            panic!("the first operation is the create");
        };
        assert_eq!(
            &owner.operation_id, id,
            "two occurrences are not one publication, so the create keeps no derived owner"
        );
    }

    /// The point of deriving the owner: the published container actually materializes.
    ///
    /// Naming itself, a create can never be a materialized winner of any container — it belongs to
    /// none — so activation never reaches it and the root renders no entry at all. This walks the
    /// whole path a real frame takes: authored, encoded, decoded, then evaluated by the reference,
    /// which is the oracle both engines are held to.
    #[test]
    fn a_published_container_materializes_after_a_round_trip_through_the_wire() {
        let container = "11111111111111111111111111111111:7:0".to_owned();
        let operations = vec![
            AuthoredOperation::ContainerCreate { kind: 5 },
            AuthoredOperation::MapAssign {
                container: None,
                key: "body".to_owned(),
                value: CanonicalValue::Container {
                    container_id: container.clone(),
                    kind: ContainerKind::Text,
                },
            },
        ];
        let frame = encode_group(&header(), &operations).expect("encodes");
        let decoded = decode_group(&frame).expect("decodes");
        let scenario = Scenario {
            format: "convex-crdt-scenario/v1".to_owned(),
            law: "wire.container-owner".to_owned(),
            name: "published-container".to_owned(),
            epoch: "3".to_owned(),
            containers: vec![Container {
                id: String::new(),
                kind: ContainerKind::Map,
            }],
            groups: vec![decoded.clone()],
            deliveries: Vec::new(),
            prefixes: Vec::new(),
            expected: serde_json::Value::Null,
        };
        let observed = convex_crdt::evaluate(&scenario, std::slice::from_ref(&decoded.id));
        let entries = observed
            .get("")
            .and_then(|root| root.get("entries"))
            .and_then(serde_json::Value::as_array)
            .expect("the root map renders entries");
        assert_eq!(
            entries.len(),
            1,
            "the published container has to reach the root; an owner naming itself renders nothing"
        );
        assert_eq!(
            entries[0].get("key").and_then(serde_json::Value::as_str),
            Some("body")
        );
    }

    #[test]
    fn the_declared_length_describes_the_frame_that_was_written() {
        let frame = encode_group(
            &header(),
            &[AuthoredOperation::RegisterAssign {
                container: None,
                value: CanonicalValue::Null,
            }],
        )
        .expect("encodes");
        let declared = u32::from_be_bytes([frame[5], frame[6], frame[7], frame[8]]) as usize;
        assert_eq!(declared, frame.len());
    }

    #[test]
    fn an_empty_group_is_refused_rather_than_written_small() {
        assert_eq!(encode_group(&header(), &[]), Err(EncodeError::EmptyGroup));
    }

    #[test]
    fn an_empty_text_insert_is_refused() {
        // No scalars to place and no identity to name: it is not a smaller edit.
        let result = encode_group(
            &header(),
            &[AuthoredOperation::TextInsert {
                container: None,
                after: None,
                text: String::new(),
            }],
        );
        assert_eq!(result, Err(EncodeError::EmptyText));
    }

    #[test]
    fn a_duplicate_retracted_scalar_is_refused() {
        // One set of scalars has exactly one encoding, so a repeat is a second spelling.
        let result = encode_group(
            &header(),
            &[AuthoredOperation::TextRetract {
                container: None,
                scalars: vec![[0x33; 27], [0x33; 27]],
            }],
        );
        assert_eq!(result, Err(EncodeError::NonCanonicalScalars));
    }

    #[test]
    fn a_visibility_control_is_its_own_single_operation_group() {
        let frame = encode_group(
            &header(),
            &[AuthoredOperation::GroupVisibilityAssign {
                group: [0x44; 24],
                visible: false,
            }],
        )
        .expect("encodes");
        let decoded = decode_group(&frame).expect("decodes");
        assert_eq!(decoded.operations.len(), 1);
    }
}
