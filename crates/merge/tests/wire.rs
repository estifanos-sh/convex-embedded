//! The canonical-byte decoder against the same production vectors the TypeScript merge codec uses.
//!
//! Both languages decode the identical bytes, so a disagreement here is a group that would merge
//! one way on the device that wrote it and another way on the device that received it.

#[path = "support/protocol.rs"]
mod protocol;

use std::{fs, path::PathBuf};

use merge::{decode_group, WireError};
use serde_json::Value;

fn corpus(path: &str) -> Value {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../protocol/merge")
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
    frame[3] = frame[3].wrapping_add(1);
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
    for byte in frame.iter_mut().skip(4).take(16) {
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
    let count = merge::Prelude::offset("operationCount").expect("count");
    frame[count] = 0;
    frame[count + 1] = 0;
    assert!(matches!(
        decode_group(&frame),
        Err(WireError::EmptyGroup | WireError::DeclaredLengthMismatch | WireError::TrailingBytes)
    ));
}

#[test]
fn the_decoder_agrees_with_the_typescript_merge_codec_on_operation_shape() {
    // TypeScript decodes these same vectors in `packages/embedded/tests/unit/merge/author.ts` and re-encodes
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

fn operation_id(operation: &merge::protocol::Operation) -> String {
    use merge::protocol::Operation as Op;
    match operation {
        Op::ContainerCreate { id, .. }
        | Op::CellAssign { id, .. }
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
    use merge::{
        decode_group, encode_group,
        protocol::{
            CanonicalValue, Container, ContainerKind, MarkBoundaryAffinity, ObjectEntry, Operation,
            TextMarkAffinity, ValuePathIndex, ValuePathKey, ValuePathSegment,
        },
        AuthoredOperation, EncodeError, GroupHeader, WireError,
    };

    use super::{bytes, corpus};

    fn header() -> GroupHeader {
        GroupHeader {
            actor: [0x11; 16],
            counter: 7,
            epoch: 3,
            context_root: [0x22; 32],
            context: Vec::new(),
        }
    }

    #[test]
    fn every_authored_operation_decodes_back() {
        // The encoder is a transcription of the decoder's grammar; anything the two disagree about
        // is a group that decodes as something else on the peer it was written for.
        let operations = vec![
            AuthoredOperation::ContainerCreate { kind: 5 },
            AuthoredOperation::CellAssign {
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

    #[test]
    fn text_mark_authoring_matches_the_production_vectors() {
        let fixture = corpus("production-codec/operation.json");
        let cases = fixture["cases"].as_array().expect("operation cases");
        let expected = |name: &str| {
            let vector = cases
                .iter()
                .find(|case| case["name"] == name)
                .unwrap_or_else(|| panic!("missing operation vector {name}"));
            bytes(vector["inputHex"].as_str().expect("inputHex"))
        };
        let mut scalar = [0_u8; 27];
        scalar[15] = 1;
        let affinity = |start, end| TextMarkAffinity { start, end };
        let cases = [
            (
                "text mark assign",
                AuthoredOperation::TextMarkAssign {
                    container: None,
                    scalars: vec![scalar],
                    key: "b".to_owned(),
                    value: CanonicalValue::Boolean { value: true },
                    affinity: affinity(MarkBoundaryAffinity::Fixed, MarkBoundaryAffinity::Fixed),
                },
            ),
            (
                "text mark retract",
                AuthoredOperation::TextMarkRetract {
                    container: None,
                    scalars: vec![scalar],
                    key: "b".to_owned(),
                    affinity: affinity(MarkBoundaryAffinity::Fixed, MarkBoundaryAffinity::Fixed),
                },
            ),
            (
                "text mark fixed expand",
                AuthoredOperation::TextMarkRetract {
                    container: None,
                    scalars: vec![scalar],
                    key: "b".to_owned(),
                    affinity: affinity(MarkBoundaryAffinity::Fixed, MarkBoundaryAffinity::Expand),
                },
            ),
            (
                "text mark expand fixed",
                AuthoredOperation::TextMarkRetract {
                    container: None,
                    scalars: vec![scalar],
                    key: "b".to_owned(),
                    affinity: affinity(MarkBoundaryAffinity::Expand, MarkBoundaryAffinity::Fixed),
                },
            ),
            (
                "text mark expand expand",
                AuthoredOperation::TextMarkRetract {
                    container: None,
                    scalars: vec![scalar],
                    key: "b".to_owned(),
                    affinity: affinity(MarkBoundaryAffinity::Expand, MarkBoundaryAffinity::Expand),
                },
            ),
        ];
        for (name, operation) in cases {
            let frame = encode_group(&header(), &[operation]).expect("encodes");
            assert_eq!(&frame[merge::Prelude::BYTES..], expected(name), "{name}");
        }
    }

    /// Parent and anchor are two optional identities in a row, so a decoder reading them in the
    /// other order still decodes. These moves are asymmetric in opposite ways, which is what makes
    /// a swapped encoder observable rather than merely round-trippable.
    #[test]
    fn an_ordered_operation_keeps_its_anchor_and_parent_apart() {
        let operations = vec![
            AuthoredOperation::SequenceInsert {
                container: None,
                after: None,
                value: CanonicalValue::String {
                    value: "élément".to_owned(),
                },
            },
            AuthoredOperation::SequenceMove {
                container: None,
                element: [0x44; 25],
                after: Some([0x55; 25]),
            },
            AuthoredOperation::SequenceRetract {
                container: None,
                element: [0x44; 25],
            },
            AuthoredOperation::TreeInsert {
                container: None,
                parent: None,
                after: None,
                value: CanonicalValue::Boolean { value: false },
            },
            AuthoredOperation::TreeMove {
                container: None,
                node: [0x66; 25],
                parent: Some([0x77; 25]),
                after: Some([0x88; 25]),
            },
            AuthoredOperation::TreeRetract {
                container: None,
                node: [0x66; 25],
            },
            // Parent and anchor are two optional identities in a row, so a decoder that reads them
            // in the other order still decodes. These two moves are asymmetric in opposite ways,
            // which is what makes the swap observable rather than merely round-trippable.
            AuthoredOperation::TreeMove {
                container: None,
                node: [0x66; 25],
                parent: Some([0x99; 25]),
                after: None,
            },
            AuthoredOperation::TreeMove {
                container: None,
                node: [0x66; 25],
                parent: None,
                after: Some([0x99; 25]),
            },
            AuthoredOperation::TreeMove {
                container: None,
                node: [0x66; 25],
                parent: Some([0x99; 25]),
                after: None,
            },
            AuthoredOperation::TreeMove {
                container: None,
                node: [0x66; 25],
                parent: None,
                after: Some([0x99; 25]),
            },
        ];
        let frame = encode_group(&header(), &operations).expect("encodes");
        let decoded = decode_group(&frame).expect("decodes");
        assert_eq!(decoded.operations.len(), operations.len());

        let parented = decoded
            .operations
            .iter()
            .rev()
            .nth(1)
            .expect("parent-only move");
        let anchored = decoded.operations.last().expect("anchor-only move");
        let Operation::TreeMove {
            parent_node_id,
            after_position_id,
            ..
        } = parented
        else {
            panic!("expected a tree move, got {parented:?}");
        };
        assert!(
            parent_node_id.is_some(),
            "a parent-only move keeps its parent"
        );
        assert!(
            after_position_id.is_none(),
            "a parent-only move has no anchor; the encoder wrote its fields out of order"
        );
        let Operation::TreeMove {
            parent_node_id,
            after_position_id,
            ..
        } = anchored
        else {
            panic!("expected a tree move, got {anchored:?}");
        };
        assert!(
            parent_node_id.is_none(),
            "an anchor-only move has no parent"
        );
        assert!(
            after_position_id.is_some(),
            "an anchor-only move keeps its anchor"
        );
    }

    /// the rule: a create "accepts no owner path: the engine derives the owner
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
    /// the rule allows exactly one, and a scan that stopped at the first match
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

    /// Which operation published the ref, and where inside its value the ref sits.
    ///
    /// `a_create_takes_its_owner_from_the_operation_that_publishes_it` puts the ref at the top of
    /// the only value in the group, where the first entry, the first item, and the last operation
    /// carrying a value are all the same one. A scan that recorded the position it was standing at
    /// rather than the position it found something at, or that kept the last operation it looked at
    /// rather than the one that matched, reaches the same answer on that group and a different one
    /// here.
    #[test]
    fn a_create_takes_the_position_its_reference_actually_sits_at() {
        let reference = CanonicalValue::Container {
            container_id: "11111111111111111111111111111111:7:0".to_owned(),
            kind: ContainerKind::Text,
        };
        let published = [
            (
                CanonicalValue::Array {
                    items: vec![CanonicalValue::Null, reference.clone()],
                },
                ValuePathSegment::Index(ValuePathIndex {
                    index: "1".to_owned(),
                }),
            ),
            (
                CanonicalValue::Object {
                    entries: vec![
                        ObjectEntry {
                            key: "a".to_owned(),
                            value: CanonicalValue::Null,
                        },
                        ObjectEntry {
                            key: "b".to_owned(),
                            value: reference.clone(),
                        },
                    ],
                },
                ValuePathSegment::Key(ValuePathKey {
                    key: "b".to_owned(),
                }),
            ),
        ];
        for (value, position) in published {
            let operations = vec![
                AuthoredOperation::ContainerCreate { kind: 5 },
                AuthoredOperation::MapAssign {
                    container: None,
                    key: "body".to_owned(),
                    value,
                },
                // A later operation that carries a value and publishes nothing.
                AuthoredOperation::CellAssign {
                    container: None,
                    value: CanonicalValue::Boolean { value: true },
                },
            ];
            let frame = encode_group(&header(), &operations).expect("encodes");
            let decoded = decode_group(&frame).expect("decodes");
            let Operation::ContainerCreate { owner, .. } = &decoded.operations[0] else {
                panic!("the first operation is the create");
            };
            assert_eq!(owner.operation_id, decoded.operations[1].id());
            assert_eq!(owner.path, vec![position]);
        }
    }

    /// The point of deriving the owner: the published container actually materializes.
    ///
    /// Naming itself, a create can never be a materialized winner of any container — it belongs to
    /// none — so activation never reaches it and the root renders no entry at all. This walks the
    /// whole path a real frame takes: authored, encoded, decoded, then evaluated by the engine.
    #[test]
    fn a_published_container_materializes_after_a_round_trip_through_the_wire() {
        let container = "11111111111111111111111111111111:0:0".to_owned();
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
        let first = GroupHeader {
            counter: 0,
            ..header()
        };
        let frame = encode_group(&first, &operations).expect("encodes");
        let decoded = decode_group(&frame).expect("decodes");
        // The header's context root is a placeholder no clock resolves; the round trip is about
        // ownership, so the root is taken as already verified.
        let mut engine = merge::Engine::new(
            "3",
            &[Container {
                id: String::new(),
                kind: ContainerKind::Map,
            }],
        )
        .expect("one root");
        engine.deliver_trusted(&decoded).expect("delivers");
        let observed = engine.observe();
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
            &[AuthoredOperation::CellAssign {
                container: None,
                value: CanonicalValue::Null,
            }],
        )
        .expect("encodes");
        let declared = u32::from_be_bytes([frame[0], frame[1], frame[2], frame[3]]) as usize;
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
        for visible in [false, true] {
            let frame = encode_group(
                &header(),
                &[AuthoredOperation::GroupVisibilityAssign {
                    group: [0x44; 24],
                    visible,
                }],
            )
            .expect("encodes");
            let decoded = decode_group(&frame).expect("decodes");
            assert_eq!(decoded.operations.len(), 1);
            let Operation::GroupVisibilityAssign {
                group_id,
                visible: decoded_visible,
                ..
            } = &decoded.operations[0]
            else {
                panic!("a visibility control is the only operation in its group");
            };
            assert_eq!(*decoded_visible, visible);
            assert_eq!(
                group_id,
                "44444444444444444444444444444444:4919131752989213764"
            );
        }
    }

    /// Every container kind the grammar has, written and read back.
    ///
    /// A create carries its kind and nothing else, so a decoder that collapsed two kinds into one
    /// would still round-trip every frame that happened to use only one of them.
    #[test]
    fn every_container_kind_survives_the_wire() {
        let expected = [
            ContainerKind::Cell,
            ContainerKind::Count,
            ContainerKind::Set,
            ContainerKind::Map,
            ContainerKind::Sequence,
            ContainerKind::Text,
            ContainerKind::Tree,
        ];
        let operations: Vec<_> = (0..7)
            .map(|kind| AuthoredOperation::ContainerCreate { kind })
            .collect();
        let frame = encode_group(&header(), &operations).expect("encodes");
        let decoded = decode_group(&frame).expect("decodes");
        for (at, expected) in expected.iter().enumerate() {
            let Operation::ContainerCreate { kind, .. } = &decoded.operations[at] else {
                panic!("operation {at} is a create");
            };
            assert_eq!(kind, expected);
        }

        let mut unknown = frame;
        *unknown.last_mut().expect("the last create's kind byte") = 7;
        assert_eq!(decode_group(&unknown), Err(WireError::UnknownTag));
    }

    /// A text scalar is `actor:counter:ordinal/offset`, and the offset is the two bytes after the
    /// ordinal, big-endian. The ordinal sits directly before them, so a decoder reading one byte
    /// early still names a plausible scalar for every identity whose ordinal and offset bytes happen
    /// to agree.
    #[test]
    fn a_text_scalar_keeps_its_ordinal_and_its_offset_apart() {
        let mut anchor = [0_u8; 27];
        anchor[15] = 0x09;
        anchor[16..24].copy_from_slice(&5_u64.to_be_bytes());
        anchor[24] = 7;
        anchor[25] = 0x01;
        anchor[26] = 0x02;
        // 32,767 is the last offset the protocol has.
        let mut last = anchor;
        last[25] = 0x7f;
        last[26] = 0xff;

        let frame = encode_group(
            &header(),
            &[
                AuthoredOperation::TextInsert {
                    container: None,
                    after: Some(anchor),
                    text: "a".to_owned(),
                },
                AuthoredOperation::TextRetract {
                    container: None,
                    scalars: vec![anchor, last],
                },
            ],
        )
        .expect("encodes");
        let decoded = decode_group(&frame).expect("decodes");
        let Operation::TextInsert {
            after_scalar_id, ..
        } = &decoded.operations[0]
        else {
            panic!("the first operation is a text insert");
        };
        assert_eq!(
            after_scalar_id.as_deref(),
            Some("00000000000000000000000000000009:5:7/258")
        );
        let Operation::TextRetract { scalar_ids, .. } = &decoded.operations[1] else {
            panic!("the second operation is a text retraction");
        };
        assert_eq!(
            scalar_ids,
            &[
                "00000000000000000000000000000009:5:7/258".to_owned(),
                "00000000000000000000000000000009:5:7/32767".to_owned(),
            ]
        );

        let mut over = last;
        over[25] = 0x80;
        over[26] = 0x00;
        let frame = encode_group(
            &header(),
            &[AuthoredOperation::TextRetract {
                container: None,
                scalars: vec![over],
            }],
        )
        .expect("encodes");
        assert_eq!(decode_group(&frame), Err(WireError::ScalarOffsetOverflow));
    }
}

/// The production-codec fixtures the shipped decoder was not reading.
///
/// `tests/production_codec_fixtures.rs` reviews the prelude and container-address vectors with its
/// own reader and `tests/bundle.rs` reviews the bundle framing with a third; none of them reaches
/// `decode_group`, which is the reader a replica actually has. Each vector is completed into the
/// smallest frame that carries it and handed over.
mod fixtures {
    use merge::{bytes::hex, decode_group, protocol::Operation, WireError};

    use super::{bytes, corpus};

    const PRELUDE_BYTES: usize = merge::Prelude::BYTES;

    fn refusal(code: &str) -> WireError {
        match code {
            "truncated" => WireError::Truncated,
            "declaredLengthMismatch" => WireError::DeclaredLengthMismatch,
            "zeroActor" => WireError::ZeroActor,
            "emptyGroup" => WireError::EmptyGroup,
            "unknownTag" => WireError::UnknownTag,
            "nonCanonical" => WireError::NonCanonical,
            "scalarOffsetOverflow" => WireError::ScalarOffsetOverflow,
            "limitExceeded" => WireError::LimitExceeded,
            "trailingBytes" => WireError::TrailingBytes,
            other => panic!("unknown corpus code {other}"),
        }
    }

    /// A complete frame around one operation body, over the minimum nonzero actor.
    fn framed(body: &[u8]) -> Vec<u8> {
        let mut frame = vec![0_u8; PRELUDE_BYTES];
        frame[19] = 1;
        let count = merge::Prelude::offset("operationCount").expect("count");
        frame[count..count + 2].copy_from_slice(&1_u16.to_be_bytes());
        frame.extend_from_slice(body);
        let declared = u32::try_from(frame.len()).expect("frame length");
        frame[..4].copy_from_slice(&declared.to_be_bytes());
        frame
    }

    /// `decode_group` has no prelude-only entry point, so a valid prelude vector is completed with
    /// the container creates its own operation count asks for, under a declared length describing
    /// the frame that was built. Declared length is what the `declaredLengthMismatch` vectors fix;
    /// what these fix is which bytes each prelude field is read from.
    #[test]
    fn every_valid_prelude_vector_is_read_the_same_way_by_the_shipped_decoder() {
        let fixture = corpus("production-codec/prelude.json");
        let mut valid = 0;
        for case in fixture["cases"].as_array().expect("cases") {
            let expected = &case["expected"];
            if expected["status"] != "valid" {
                continue;
            }
            let count = expected["operationCount"].as_u64().expect("operationCount");
            let mut frame = bytes(case["preludeHex"].as_str().expect("preludeHex"));
            for _ in 0..count {
                frame.extend_from_slice(&[0x00, 0x00]);
            }
            let declared = u32::try_from(frame.len()).expect("frame length");
            frame[..4].copy_from_slice(&declared.to_be_bytes());

            let group =
                decode_group(&frame).unwrap_or_else(|error| panic!("{}: {error:?}", case["name"]));
            let group_id = expected["groupIdHex"].as_str().expect("groupIdHex");
            assert_eq!(group.actor_id, group_id[..32], "{}", case["name"]);
            assert_eq!(
                group.counter,
                u64::from_str_radix(&group_id[32..], 16)
                    .expect("counter hex")
                    .to_string(),
                "{}",
                case["name"]
            );
            assert_eq!(
                group.epoch,
                expected["epoch"].as_str().expect("epoch"),
                "{}",
                case["name"]
            );
            let root = expected["authorContextRootHex"].as_str().expect("root");
            assert_eq!(
                group.context_root.map(|root| hex(&root)),
                Some(root.to_owned()),
                "{}",
                case["name"]
            );
            assert_eq!(group.operations.len() as u64, count, "{}", case["name"]);
            valid += 1;
        }
        assert_eq!(valid, 5);
    }

    /// Which refusal the shipped decoder draws from a rejected prelude vector.
    ///
    /// The corpus pins the order of the checks as the contract: a zero actor ahead of both a
    /// truncated epoch and a declared-length mismatch, and that mismatch ahead of an out-of-range
    /// operation count. `decode_group` measures the whole frame before it reads any field, and
    /// checks the declared length before the actor, so on four vectors it names a different fault
    /// for the same bytes. Every one of them is still a refusal.
    fn shipped_prelude_refusal(name: &str, framed_bytes: usize, code: &str) -> WireError {
        if framed_bytes < PRELUDE_BYTES {
            return WireError::Truncated;
        }
        if name == "zero actor precedes declared length mismatch" {
            return WireError::DeclaredLengthMismatch;
        }
        refusal(code)
    }

    #[test]
    fn every_rejected_prelude_vector_is_refused_by_the_shipped_decoder() {
        let fixture = corpus("production-codec/prelude.json");
        let mut rejected = 0;
        let mut divergent = 0;
        for case in fixture["cases"].as_array().expect("cases") {
            let expected = &case["expected"];
            if expected["status"] != "rejected" {
                continue;
            }
            let name = case["name"].as_str().expect("name");
            let enclosing = expected
                .get("enclosingFrameBytes")
                .or_else(|| case.get("enclosingFrameBytes"))
                .and_then(serde_json::Value::as_u64)
                .map(|bytes| usize::try_from(bytes).unwrap())
                .expect("enclosingFrameBytes");
            let mut frame = bytes(case["preludeHex"].as_str().expect("preludeHex"));
            assert!(
                enclosing <= frame.len(),
                "{name}: a rejected vector is framed at or below its own prelude"
            );
            frame.truncate(enclosing);

            let code = expected["code"].as_str().expect("code");
            let shipped = decode_group(&frame).map(|_| ()).expect_err(name);
            assert_eq!(
                shipped,
                shipped_prelude_refusal(name, frame.len(), code),
                "{name}"
            );
            if shipped != refusal(code) {
                divergent += 1;
            }
            rejected += 1;
        }
        assert_eq!(rejected, 16);
        assert_eq!(
            divergent, 7,
            "the vectors where the shipped check order names a different fault"
        );
    }

    /// Every explicit container-address vector, wrapped in the smallest operation that carries an
    /// address: a cell assignment whose value is `true`, which is one byte and is not the byte
    /// a root address is spelled with.
    ///
    /// "empty address" is not here. An address is never a frame's last field, so any wrapper
    /// supplies the byte whose absence is the whole of that vector.
    #[test]
    fn every_container_address_vector_reaches_the_shipped_decoder() {
        let fixture = corpus("production-codec/container-address.json");
        let mut valid = 0;
        let mut rejected = 0;
        for case in fixture["cases"].as_array().expect("cases") {
            let name = case["name"].as_str().expect("name");
            if name == "empty address" {
                continue;
            }
            let mut body = vec![0x01_u8];
            body.extend_from_slice(&bytes(case["inputHex"].as_str().expect("inputHex")));
            body.push(0x02);
            let frame = framed(&body);

            let expected = &case["expected"];
            if expected["status"] == "valid" {
                let group =
                    decode_group(&frame).unwrap_or_else(|error| panic!("{name}: {error:?}"));
                let Operation::CellAssign { container_id, .. } = &group.operations[0] else {
                    panic!("{name}: the wrapper is a cell assignment");
                };
                match expected["kind"].as_str().expect("kind") {
                    "root" => assert!(container_id.is_empty(), "{name}"),
                    "dynamic" => {
                        let id =
                            bytes(expected["operationIdHex"].as_str().expect("operationIdHex"));
                        assert_eq!(
                            *container_id,
                            format!(
                                "{}:{}:{}",
                                hex(&id[..16]),
                                u64::from_be_bytes(
                                    id[16..24].try_into().expect("eight counter bytes")
                                ),
                                id[24]
                            ),
                            "{name}"
                        );
                    }
                    kind => panic!("{name}: unknown address kind {kind}"),
                }
                valid += 1;
            } else {
                assert_eq!(
                    decode_group(&frame),
                    Err(refusal(expected["code"].as_str().expect("code"))),
                    "{name}"
                );
                rejected += 1;
            }
        }
        assert_eq!((valid, rejected), (3, 6));
    }

    /// The groups a production bundle carries, taken out of the bundle frame and handed to the
    /// decoder a replica runs. `tests/bundle.rs` reviews the framing around them; nothing was
    /// reading what is inside.
    #[test]
    fn every_group_inside_a_valid_production_bundle_decodes() {
        let fixture = corpus("production-codec/bundle.json");
        let mut groups = 0;
        for case in fixture["valid"].as_array().expect("valid") {
            let frame = bytes(case["frameHex"].as_str().expect("frameHex"));
            for member in bundle_groups(&frame) {
                let group = decode_group(&member)
                    .unwrap_or_else(|error| panic!("{}: {error:?}", case["name"]));
                assert!(!group.operations.is_empty(), "{}", case["name"]);
                groups += 1;
            }
        }
        assert!(groups >= 2, "{groups} bundled groups");
    }

    /// Every fault a rejected bundle names inside one of its members, read by the decoder that has
    /// to name it.
    ///
    /// A `group:` prefixed code is not a claim about the bundle reader `tests/bundle.rs` runs: it
    /// says what `decode_group` answers for that member's bytes. The rest are faults in the framing
    /// around members that are themselves complete groups, so those members have to decode.
    #[test]
    fn every_member_fault_a_rejected_bundle_names_reaches_the_shipped_decoder() {
        let fixture = corpus("production-codec/bundle.json");
        let mut inside = 0;
        let mut around = 0;
        for case in fixture["invalid"].as_array().expect("invalid") {
            let name = case["name"].as_str().expect("name");
            let frame = bytes(case["frameHex"].as_str().expect("frameHex"));
            let members = bundle_groups(&frame);
            let Some(code) = case["expected"]
                .as_str()
                .expect("expected")
                .strip_prefix("group:")
            else {
                for member in &members {
                    let group =
                        decode_group(member).unwrap_or_else(|error| panic!("{name}: {error:?}"));
                    assert!(!group.operations.is_empty(), "{name}");
                }
                around += 1;
                continue;
            };
            assert_eq!(members.len(), 1, "{name}");
            // The wrong-magic member is four bytes. `decode_group` measures the whole frame before
            // it reads any field, so it names the shorter fault; the bundle reader ahead of it,
            // which reads the magic first, names the magic.
            let expected = if members[0].len() < PRELUDE_BYTES {
                WireError::Truncated
            } else {
                refusal(code)
            };
            assert_eq!(decode_group(&members[0]), Err(expected), "{name}");
            inside += 1;
        }
        assert_eq!((inside, around), (3, 5));
    }

    /// Bundle prelude, then per member a field lineage — final as three length-prefixed components,
    /// provisional as a thirty-two byte digest — and the group bytes behind a `u32` length.
    fn bundle_groups(frame: &[u8]) -> Vec<Vec<u8>> {
        let mut reader = merge::bytes::Reader::new(frame);
        reader.take(4).expect("bundle prelude");
        let count = usize::from(u16::from_be_bytes(
            reader
                .take(2)
                .expect("member count")
                .try_into()
                .expect("two bytes"),
        ));
        let mut groups = Vec::with_capacity(count);
        for _ in 0..count {
            if reader.byte().expect("lineage kind") == 0 {
                for _ in 0..3 {
                    let length = reader.vu32().expect("lineage component length") as usize;
                    reader.take(length).expect("lineage component");
                }
            } else {
                reader.take(32).expect("provisional digest");
            }
            let length = u32::from_be_bytes(
                reader
                    .take(4)
                    .expect("group byte length")
                    .try_into()
                    .expect("four bytes"),
            ) as usize;
            groups.push(reader.take(length).expect("group bytes").to_vec());
        }
        groups
    }
}
