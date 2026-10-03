use merge::protocol::CanonicalValue;
use merge::token::{PositionAffinity, PositionAnchor};
use merge::{
    decode_group, encode_group, AuthoredOperation, Boundary, GroupHeader, Holds, Selector,
};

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
fn the_encoder_refuses_a_requirement_the_decoder_would_refuse() {
    let header = GroupHeader {
        lineage: [0; 32],
        actor: [0x0a; 16],
        counter: 3,
        epoch: 7,
        context_root: [0; 32],
        witness: merge::witness::Witness::default(),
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
            fill,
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
        lineage: [0; 32],
        actor: [0x0a; 16],
        counter: 3,
        epoch: 7,
        context_root: [0; 32],
        witness: merge::witness::Witness::default(),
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

#[test]
fn a_slot_is_its_address_tag_and_selector_bytes() {
    let header = GroupHeader {
        lineage: [0; 32],
        actor: [0x0a; 16],
        counter: 3,
        epoch: 7,
        context_root: [0; 32],
        witness: merge::witness::Witness::default(),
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
fn the_encoder_refuses_a_range_the_decoder_would_refuse() {
    use PositionAffinity::{Left, Right};
    let header = GroupHeader {
        lineage: [0; 32],
        actor: [0x0a; 16],
        counter: 3,
        epoch: 7,
        context_root: [0; 32],
        witness: merge::witness::Witness::default(),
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
