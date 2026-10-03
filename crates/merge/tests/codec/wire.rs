//! Groups written by the shipped encoder, read back by the shipped decoder. Drawn groups of every
//! kind are held to the same round trip by `codec_laws`, and the TypeScript codec by the parity
//! property.

mod authoring {
    use merge::{
        decode_group, encode_group,
        protocol::{
            CanonicalValue, Container, ContainerKind, ObjectEntry, Operation, ValuePathIndex,
            ValuePathKey, ValuePathSegment,
        },
        AuthoredOperation, EncodeError, GroupHeader, WireError,
    };

    fn header() -> GroupHeader {
        GroupHeader {
            lineage: [0; 32],
            actor: [0x11; 16],
            counter: 7,
            epoch: 3,
            context_root: [0x22; 32],
            witness: merge::witness::Witness::default(),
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
                            value: reference,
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
                    container_id: container,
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

        // The witness of the empty context, `0x00 0x00`, follows the last create's kind byte.
        let mut unknown = frame;
        let at = unknown.len() - 3;
        unknown[at] = 7;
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
