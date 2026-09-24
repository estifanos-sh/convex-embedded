use std::{fs, path::PathBuf};

use merge::bytes::{decode_hex, hex};
use merge::checkpoint::Checkpoint;
use merge::protocol::CanonicalValue;
use merge::token::{PositionAffinity, PositionAnchor};
use merge::{
    decode_group, encode_group, AuthoredOperation, Boundary, GroupHeader, Holds, Selector,
    WireError,
};
use serde::Deserialize;

#[derive(Deserialize)]
struct Corpus {
    cases: Vec<Case>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Case {
    name: String,
    frame_hex: String,
    expected: Expected,
}

#[derive(Deserialize)]
#[serde(tag = "status", rename_all = "camelCase")]
enum Expected {
    Valid { contributions: usize },
    Invalid { error: String },
}

fn corpus_at(name: &str) -> Corpus {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../protocol/merge/production-codec")
        .join(name);
    serde_json::from_slice(&fs::read(path).expect("corpus file")).expect("corpus json")
}

fn corpus() -> Corpus {
    corpus_at("requirement.json")
}

/// Every requirement corpus, one selector kind per file.
fn corpora() -> impl Iterator<Item = Case> {
    [
        "requirement.json",
        "requirement-set.json",
        "requirement-tree.json",
        "requirement-sequence.json",
        "requirement-range.json",
    ]
    .into_iter()
    .flat_map(|name| corpus_at(name).cases)
}

fn error_name(error: &WireError) -> &'static str {
    match error {
        WireError::NonCanonical => "nonCanonical",
        WireError::UnknownTag => "unknownTag",
        WireError::ZeroActor => "zeroActor",
        WireError::Truncated => "truncated",
        WireError::LimitExceeded => "limitExceeded",
        WireError::ScalarOffsetOverflow => "scalarOffsetOverflow",
        _ => "other",
    }
}

fn operation(actor: u8, counter: u64, ordinal: u8) -> [u8; 25] {
    let mut id = [actor; 25];
    id[16..24].copy_from_slice(&counter.to_be_bytes());
    id[24] = ordinal;
    id
}

fn one() -> CanonicalValue {
    CanonicalValue::Integer {
        value: "1".to_owned(),
    }
}

fn require(key: Option<&str>, evidence: Option<[u8; 25]>) -> AuthoredOperation {
    AuthoredOperation::Require {
        container: None,
        selector: key.map_or(Selector::Cell, |key| Selector::Key(key.to_owned())),
        holds: Holds::Operation(evidence),
    }
}

#[test]
fn the_decoder_holds_every_requirement_frame_to_the_corpus() {
    for case in corpora() {
        let decoded = decode_group(&decode_hex(&case.frame_hex).expect("hex"));
        match case.expected {
            Expected::Valid { contributions } => {
                let group = decoded.unwrap_or_else(|error| panic!("{}: {error:?}", case.name));
                assert_eq!(group.operations.len(), contributions, "{}", case.name);
            }
            Expected::Invalid { error } => {
                let refused = decoded
                    .err()
                    .unwrap_or_else(|| panic!("{}: decoded", case.name));
                assert_eq!(error_name(&refused), error, "{}", case.name);
            }
        }
    }
}

#[test]
fn the_encoder_writes_the_corpus_requirement_frames() {
    let header = GroupHeader {
        actor: [0x0a; 16],
        counter: 3,
        epoch: 7,
        context_root: [0; 32],
        context: Vec::new(),
    };
    let seen = operation(0x0b, 9, 0);
    let fill = || AuthoredOperation::MapAssign {
        container: None,
        key: "fill".to_owned(),
        value: one(),
    };
    let written = [
        vec![fill(), require(Some("fill"), Some(seen))],
        vec![
            AuthoredOperation::CellAssign {
                container: None,
                value: one(),
            },
            require(None, None),
        ],
        vec![
            fill(),
            require(Some("fill"), Some(seen)),
            require(Some("stroke"), None),
        ],
        vec![
            AuthoredOperation::ContainerCreate { kind: 3 },
            AuthoredOperation::Require {
                container: Some(operation(0x0b, 4, 0)),
                selector: Selector::Key("x".to_owned()),
                holds: Holds::Operation(Some(seen)),
            },
        ],
    ];
    let corpus = corpus();
    for (operations, case) in written.iter().zip(&corpus.cases) {
        let frame = encode_group(&header, operations).expect("encodes");
        assert_eq!(hex(&frame), case.frame_hex, "{}", case.name);
    }
}

#[test]
fn the_encoder_refuses_a_requirement_the_decoder_would_refuse() {
    let header = GroupHeader {
        actor: [0x0a; 16],
        counter: 3,
        epoch: 7,
        context_root: [0; 32],
        context: Vec::new(),
    };
    let fill = AuthoredOperation::MapAssign {
        container: None,
        key: "fill".to_owned(),
        value: one(),
    };
    for operations in [
        vec![require(Some("fill"), None), fill.clone()],
        vec![require(Some("fill"), None)],
        vec![
            fill.clone(),
            require(Some("fill"), None),
            require(Some("fill"), Some(operation(0x0b, 9, 0))),
        ],
    ] {
        assert!(encode_group(&header, &operations).is_err());
    }
}

#[test]
fn a_requirement_spends_an_ordinal_after_every_contribution() {
    let header = GroupHeader {
        actor: [0x0a; 16],
        counter: 3,
        epoch: 7,
        context_root: [0; 32],
        context: Vec::new(),
    };
    let frame = encode_group(
        &header,
        &[
            AuthoredOperation::CellAssign {
                container: None,
                value: one(),
            },
            require(None, None),
        ],
    )
    .expect("encodes");
    let group = decode_group(&frame).expect("decodes");
    assert_eq!(group.operations.len(), 1);
    assert!(group.operations[0].id().ends_with(":0"));
    let count = merge::Prelude::offset("operationCount").expect("count");
    assert_eq!(u16::from_be_bytes([frame[count], frame[count + 1]]), 2);
}

fn text(value: &str) -> CanonicalValue {
    CanonicalValue::String {
        value: value.to_owned(),
    }
}

fn object(entries: &[(&str, &str)]) -> CanonicalValue {
    CanonicalValue::Object {
        entries: entries
            .iter()
            .map(|(key, value)| merge::protocol::ObjectEntry {
                key: (*key).to_owned(),
                value: text(value),
            })
            .collect(),
    }
}

fn member(value: CanonicalValue, evidence: Option<[u8; 25]>) -> AuthoredOperation {
    AuthoredOperation::Require {
        container: None,
        selector: Selector::Member(value),
        holds: Holds::Operation(evidence),
    }
}

#[test]
fn the_encoder_writes_the_corpus_set_member_frames() {
    let header = GroupHeader {
        actor: [0x0a; 16],
        counter: 3,
        epoch: 7,
        context_root: [0; 32],
        context: Vec::new(),
    };
    let seen = operation(0x0b, 9, 0);
    let add = |value: CanonicalValue| AuthoredOperation::SetAdd {
        container: None,
        value,
    };
    let float_one = CanonicalValue::Float {
        bits: format!("{:016x}", 1.0_f64.to_bits()),
    };
    let written = [
        vec![add(text("a")), member(text("a"), Some(seen))],
        vec![
            add(text("a")),
            member(text("a"), Some(seen)),
            member(text("a "), None),
        ],
        vec![
            add(one()),
            member(one(), Some(seen)),
            member(float_one, None),
        ],
        vec![
            add(text("a")),
            member(object(&[("x", "1,y=string:2")]), None),
            member(object(&[("x", "1"), ("y", "2")]), None),
        ],
    ];
    let corpus = corpus_at("requirement-set.json");
    for (operations, case) in written.iter().zip(&corpus.cases) {
        let frame = encode_group(&header, operations).expect("encodes");
        assert_eq!(hex(&frame), case.frame_hex, "{}", case.name);
    }
    let twice = [
        add(text("a")),
        member(text("a"), None),
        member(text("a"), Some(seen)),
    ];
    assert!(encode_group(&header, &twice).is_err());
}

#[test]
fn the_encoder_writes_the_corpus_tree_requirement_frames() {
    let header = GroupHeader {
        actor: [0x0a; 16],
        counter: 3,
        epoch: 7,
        context_root: [0; 32],
        context: Vec::new(),
    };
    let x = || AuthoredOperation::MapAssign {
        container: None,
        key: "x".to_owned(),
        value: one(),
    };
    let node = |evidence, node| AuthoredOperation::Require {
        container: Some(operation(0x0b, 4, 0)),
        selector: Selector::Node(node),
        holds: Holds::Operation(evidence),
    };
    let first = operation(0x0b, 5, 2);
    let placed = Some(operation(0x0b, 6, 0));
    let written = [
        vec![x(), node(placed, first)],
        vec![x(), node(None, first)],
        vec![x(), node(placed, first), node(None, operation(0x0b, 5, 3))],
    ];
    let corpus = corpus_at("requirement-tree.json");
    for (operations, case) in written.iter().zip(&corpus.cases) {
        let frame = encode_group(&header, operations).expect("encodes");
        assert_eq!(hex(&frame), case.frame_hex, "{}", case.name);
    }
    assert!(encode_group(&header, &[x(), node(None, first), node(placed, first)]).is_err());
}

#[test]
fn the_encoder_writes_the_corpus_sequence_requirement_frames() {
    let header = GroupHeader {
        actor: [0x0a; 16],
        counter: 3,
        epoch: 7,
        context_root: [0; 32],
        context: Vec::new(),
    };
    let sequence = Some(operation(0x0b, 4, 0));
    let placed = Some(operation(0x0b, 6, 0));
    let insert = || AuthoredOperation::SequenceInsert {
        container: sequence,
        after: None,
        value: one(),
    };
    let element = |ordinal, evidence| AuthoredOperation::Require {
        container: sequence,
        selector: Selector::Element(operation(0x0b, 5, ordinal)),
        holds: Holds::Operation(evidence),
    };
    let written = [
        vec![insert(), element(0, placed)],
        vec![insert(), element(0, None)],
        vec![insert(), element(0, placed), element(1, None)],
        vec![
            AuthoredOperation::MapAssign {
                container: None,
                key: "fill".to_owned(),
                value: one(),
            },
            require(Some("fill"), None),
            element(0, placed),
        ],
    ];
    let corpus = corpus_at("requirement-sequence.json");
    for (operations, case) in written.iter().zip(&corpus.cases) {
        let frame = encode_group(&header, operations).expect("encodes");
        assert_eq!(hex(&frame), case.frame_hex, "{}", case.name);
    }
    let twice = [insert(), element(0, None), element(0, placed)];
    assert!(encode_group(&header, &twice).is_err());
}

#[test]
fn a_restore_carries_requirements_into_the_new_epoch_untouched() {
    for case in corpora() {
        let Expected::Valid { .. } = case.expected else {
            continue;
        };
        let mut frame = decode_hex(&case.frame_hex).expect("hex");
        // The codec corpus spells arbitrary roots; a restore carries only frames whose root digests
        // their leaves, as every admitted frame's does.
        let group = decode_group(&frame).unwrap_or_else(|error| panic!("{}: {error:?}", case.name));
        let scope = merge::checkpoint::CausalScope {
            lineage_key: [0; 32],
            epoch: group.epoch.parse().expect("epoch"),
        };
        let clock = merge::checkpoint::actor_clock_root(&group.context).expect("clock");
        frame[36..68].copy_from_slice(&merge::checkpoint::context_digest(&scope, &clock));
        let mut checkpoint = u32::try_from(frame.len())
            .expect("length")
            .to_be_bytes()
            .to_vec();
        checkpoint.extend_from_slice(&frame);
        let rekeyed = Checkpoint::decode(&checkpoint)
            .and_then(|checkpoint| checkpoint.rekey(9))
            .unwrap_or_else(|error| panic!("{}: {error:?}", case.name));
        let carried = Checkpoint::decode(&rekeyed).expect("rekeyed checkpoint");
        let carried = carried.frames()[0];
        let epoch = merge::Prelude::offset("epoch").expect("epoch");
        let count = merge::Prelude::offset("operationCount").expect("count");
        assert_eq!(
            &carried[epoch..epoch + 8],
            &9_u64.to_be_bytes(),
            "{}",
            case.name
        );
        assert_eq!(&carried[count..], &frame[count..], "{}", case.name);
        decode_group(carried).unwrap_or_else(|error| panic!("{}: {error:?}", case.name));
    }
}

#[test]
fn a_slot_is_its_address_tag_and_selector_bytes() {
    let header = GroupHeader {
        actor: [0x0a; 16],
        counter: 3,
        epoch: 7,
        context_root: [0; 32],
        context: Vec::new(),
    };
    let address = Some(operation(0x0b, 4, 0));
    let identity = operation(0x0b, 5, 0);
    let slot = |selector: Selector, evidence| AuthoredOperation::Require {
        container: address,
        selector,
        holds: Holds::Operation(evidence),
    };
    let write = AuthoredOperation::CellAssign {
        container: None,
        value: one(),
    };
    let distinct = [
        write.clone(),
        slot(Selector::Cell, None),
        slot(Selector::Key("x".to_owned()), None),
        slot(Selector::Member(text("x")), None),
        slot(Selector::Node(identity), None),
        slot(Selector::Element(identity), None),
    ];
    let frame = encode_group(&header, &distinct).expect("distinct slots encode");
    decode_group(&frame).expect("distinct slots decode");
    for selector in [
        Selector::Key("x".to_owned()),
        Selector::Member(text("x")),
        Selector::Node(identity),
        Selector::Element(identity),
    ] {
        let twice = [
            write.clone(),
            slot(selector.clone(), None),
            slot(selector, Some(identity)),
        ];
        assert!(encode_group(&header, &twice).is_err());
    }
}

fn gap(affinity: PositionAffinity, anchor: PositionAnchor) -> Boundary {
    Boundary { affinity, anchor }
}

fn scalar(operation: [u8; 25], offset: u16) -> [u8; 27] {
    let mut id = [0; 27];
    id[..25].copy_from_slice(&operation);
    id[25..].copy_from_slice(&offset.to_be_bytes());
    id
}

#[test]
fn the_encoder_writes_the_corpus_range_frames() {
    use PositionAffinity::{Left, Right};
    let header = GroupHeader {
        actor: [0x0a; 16],
        counter: 3,
        epoch: 7,
        context_root: [0; 32],
        context: Vec::new(),
    };
    let fill = || AuthoredOperation::MapAssign {
        container: None,
        key: "fill".to_owned(),
        value: one(),
    };
    let list = operation(0x0b, 4, 0);
    let [a, b, c, d] = [1, 2, 3, 4].map(|ordinal| operation(0x0b, 4, ordinal));
    let typed = operation(0x0b, 5, 1);
    let range = |from, to, members: Vec<[u8; 25]>| AuthoredOperation::Require {
        container: Some(list),
        selector: Selector::SequenceRange { from, to },
        holds: Holds::Placements(members),
    };
    let inner = || {
        range(
            gap(Left, PositionAnchor::Position(a)),
            gap(Right, PositionAnchor::Position(d)),
            vec![b, c],
        )
    };
    let whole = |members| {
        range(
            gap(Left, PositionAnchor::Start),
            gap(Right, PositionAnchor::End),
            members,
        )
    };
    let written = [
        vec![fill(), inner()],
        vec![fill(), whole(Vec::new())],
        vec![
            fill(),
            AuthoredOperation::Require {
                container: Some(operation(0x0b, 5, 0)),
                selector: Selector::TextRange {
                    from: gap(Left, PositionAnchor::Scalar(scalar(typed, 0))),
                    to: gap(Right, PositionAnchor::End),
                },
                holds: Holds::Scalars((1..4).map(|offset| scalar(typed, offset)).collect()),
            },
        ],
        vec![
            fill(),
            inner(),
            AuthoredOperation::Require {
                container: Some(list),
                selector: Selector::Element(b),
                holds: Holds::Operation(Some(b)),
            },
        ],
        vec![
            fill(),
            whole((0..64).map(|ordinal| operation(0x0b, 9, ordinal)).collect()),
        ],
    ];
    let corpus = corpus_at("requirement-range.json");
    for (operations, case) in written.iter().zip(&corpus.cases) {
        let frame = encode_group(&header, operations).expect("encodes");
        assert_eq!(hex(&frame), case.frame_hex, "{}", case.name);
    }
}

#[test]
fn the_encoder_refuses_a_range_the_decoder_would_refuse() {
    use PositionAffinity::{Left, Right};
    let header = GroupHeader {
        actor: [0x0a; 16],
        counter: 3,
        epoch: 7,
        context_root: [0; 32],
        context: Vec::new(),
    };
    let fill = || AuthoredOperation::MapAssign {
        container: None,
        key: "fill".to_owned(),
        value: one(),
    };
    let list = operation(0x0b, 4, 0);
    let [a, b, c, d] = [1, 2, 3, 4].map(|ordinal| operation(0x0b, 4, ordinal));
    let typed = operation(0x0b, 5, 1);
    let range = |from, to, members: Vec<[u8; 25]>| AuthoredOperation::Require {
        container: Some(list),
        selector: Selector::SequenceRange { from, to },
        holds: Holds::Placements(members),
    };
    let inner = || {
        range(
            gap(Left, PositionAnchor::Position(a)),
            gap(Right, PositionAnchor::Position(d)),
            vec![b, c],
        )
    };
    let whole = |members| {
        range(
            gap(Left, PositionAnchor::Start),
            gap(Right, PositionAnchor::End),
            members,
        )
    };
    for refused in [
        vec![fill(), inner(), inner()],
        vec![
            fill(),
            whole((0..65).map(|ordinal| operation(0x0b, 9, ordinal)).collect()),
        ],
        vec![fill(), whole(vec![b, b])],
        vec![
            fill(),
            range(
                gap(Left, PositionAnchor::End),
                gap(Right, PositionAnchor::End),
                Vec::new(),
            ),
        ],
        vec![
            fill(),
            range(
                gap(Left, PositionAnchor::Scalar(scalar(typed, 0))),
                gap(Right, PositionAnchor::End),
                Vec::new(),
            ),
        ],
        vec![
            fill(),
            AuthoredOperation::Require {
                container: Some(list),
                selector: Selector::SequenceRange {
                    from: gap(Left, PositionAnchor::Start),
                    to: gap(Right, PositionAnchor::End),
                },
                holds: Holds::Operation(None),
            },
        ],
        vec![
            fill(),
            AuthoredOperation::Require {
                container: None,
                selector: Selector::Cell,
                holds: Holds::Placements(Vec::new()),
            },
        ],
    ] {
        assert_eq!(
            encode_group(&header, &refused),
            Err(merge::EncodeError::NonCanonicalRequirements)
        );
    }
}
