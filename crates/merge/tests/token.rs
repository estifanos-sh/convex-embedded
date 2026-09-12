use std::{collections::BTreeSet, fs, path::Path};

use merge::token::{
    decode_group_token, decode_identity_token, decode_position_token, encode_group_token,
    encode_identity_token, encode_position_token, group_token_key, identity_token_key,
    position_token_key, scalar_identity_bytes, scalar_identity_key, validate_group_token,
    validate_identity_token, validate_position_token_scope, GroupTokenValue, IdentityKind,
    IdentityTokenValue, PositionAffinity, PositionAnchor, PositionContainer, PositionKind,
    PositionTokenValue,
};
use serde_json::Value;

fn fixture() -> Value {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../protocol/merge/binding/behavior.json");
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap()
}

fn bytes(value: &Value, key: &str) -> Vec<u8> {
    merge::bytes::decode_hex(text(value, key)).unwrap()
}

fn fixed<const N: usize>(value: &Value, key: &str) -> [u8; N] {
    bytes(value, key).try_into().unwrap()
}

fn epoch(value: &Value, key: &str) -> u64 {
    text(value, key).parse().unwrap()
}

fn position_value(fixture: &Value, vector: &Value) -> PositionTokenValue {
    let operation_a = fixed(fixture, "operationA");
    let operation_b = fixed(fixture, "operationB");
    let anchor = match (text(vector, "anchor"), vector["anchorId"].as_str()) {
        ("start", None) => PositionAnchor::Start,
        ("end", None) => PositionAnchor::End,
        ("position", Some("operationA")) => PositionAnchor::Position(operation_a),
        ("position", Some("operationB")) => PositionAnchor::Position(operation_b),
        ("scalar", Some("operationA/1")) => {
            let mut scalar = [0_u8; 27];
            scalar[..25].copy_from_slice(&operation_a);
            scalar[25..].copy_from_slice(&1_u16.to_be_bytes());
            PositionAnchor::Scalar(scalar)
        }
        value => panic!("unknown position anchor {value:?}"),
    };
    PositionTokenValue {
        field_lineage_key: fixed(fixture, "fieldLineageKeyHex"),
        epoch: epoch(fixture, "epoch"),
        container: match text(vector, "container") {
            "root" => PositionContainer::Root,
            "operationA" => PositionContainer::Dynamic(operation_a),
            value => panic!("unknown position container {value}"),
        },
        kind: match text(vector, "kind") {
            "sequence" => PositionKind::Sequence,
            "text" => PositionKind::Text,
            "tree" => PositionKind::Tree,
            value => panic!("unknown position kind {value}"),
        },
        parent: match vector["parent"].as_str() {
            None => None,
            Some("operationB") => Some(operation_b),
            value => panic!("unknown position parent {value:?}"),
        },
        affinity: match text(vector, "affinity") {
            "left" => PositionAffinity::Left,
            "right" => PositionAffinity::Right,
            value => panic!("unknown position affinity {value}"),
        },
        anchor,
    }
}

#[test]
fn group_tokens_match_the_corpus_and_refuse_foreign_stale_or_unknown_groups() {
    let fixture = fixture();
    let fixture = &fixture["groupToken"];
    let source = GroupTokenValue {
        field_lineage_key: fixed(fixture, "fieldLineageKeyHex"),
        epoch: epoch(fixture, "sourceEpoch"),
        raw_group_id: fixed(fixture, "rawGroupIdHex"),
    };
    let known = BTreeSet::from([source.raw_group_id]);
    for (value, bytes_key, key) in [
        (source.clone(), "sourceBytesHex", "sourceKey"),
        (
            GroupTokenValue {
                epoch: epoch(fixture, "restoredEpoch"),
                ..source.clone()
            },
            "restoredBytesHex",
            "restoredKey",
        ),
    ] {
        let encoded = encode_group_token(&value).unwrap();
        assert_eq!(encoded.as_slice(), bytes(fixture, bytes_key));
        assert_eq!(group_token_key(&encoded), text(fixture, key));
        assert_eq!(decode_group_token(&encoded).unwrap(), value);
        validate_group_token(&value, &value.field_lineage_key, value.epoch, &known).unwrap();
    }
    let expected = &fixture["expected"];
    assert_eq!(
        validate_group_token(
            &source,
            &fixed(fixture, "otherLineageKeyHex"),
            source.epoch,
            &known
        )
        .unwrap_err(),
        text(expected, "crossScope")
    );
    assert_eq!(
        validate_group_token(
            &source,
            &source.field_lineage_key,
            epoch(fixture, "restoredEpoch"),
            &known
        )
        .unwrap_err(),
        text(expected, "staleAfterRestore")
    );
    let unknown = GroupTokenValue {
        raw_group_id: fixed(fixture, "unknownGroupIdHex"),
        ..source.clone()
    };
    assert_eq!(
        validate_group_token(&unknown, &source.field_lineage_key, source.epoch, &known)
            .unwrap_err(),
        text(expected, "forged")
    );
}

#[test]
fn group_tokens_are_one_current_fixed_layout() {
    let fixture = fixture();
    let fixture = &fixture["groupToken"];
    let encoded = encode_group_token(&GroupTokenValue {
        field_lineage_key: fixed(fixture, "fieldLineageKeyHex"),
        epoch: epoch(fixture, "sourceEpoch"),
        raw_group_id: fixed(fixture, "rawGroupIdHex"),
    })
    .unwrap();

    assert_eq!(encoded.len(), 68);
    assert_eq!(&encoded[..4], b"CCGI");
    assert_eq!(&encoded[4..36], fixed::<32>(fixture, "fieldLineageKeyHex"));
    assert_eq!(
        u64::from_be_bytes(encoded[36..44].try_into().unwrap()),
        epoch(fixture, "sourceEpoch")
    );
    assert_eq!(&encoded[44..], fixed::<24>(fixture, "rawGroupIdHex"));

    let mut malformed = encoded.to_vec();
    malformed.push(0);
    assert_eq!(
        decode_group_token(&malformed).unwrap_err(),
        "group token has invalid width"
    );
}

#[test]
fn identity_tokens_match_the_corpus_and_validate_scope() {
    let fixture = fixture();
    let fixture = &fixture["identityToken"];
    let expected = &fixture["expected"];
    for vector in fixture["vectors"].as_array().unwrap() {
        let kind = match text(vector, "kind") {
            "operation" => IdentityKind::Operation,
            "container" => IdentityKind::Container,
            "element" => IdentityKind::Element,
            "node" => IdentityKind::Node,
            "position" => IdentityKind::Position,
            value => panic!("unknown identity kind {value}"),
        };
        let source = IdentityTokenValue {
            kind,
            field_lineage_key: fixed(fixture, "fieldLineageKeyHex"),
            epoch: epoch(fixture, "sourceEpoch"),
            raw_identity: fixed(fixture, "rawIdentityHex"),
        };
        let known = BTreeSet::from([source.raw_identity]);
        let encoded = encode_identity_token(&source).unwrap();
        assert_eq!(encoded.as_slice(), bytes(vector, "bytesHex"));
        assert_eq!(u64::from(encoded[0]), vector["tag"].as_u64().unwrap());
        assert_eq!(identity_token_key(&encoded), text(vector, "key"));
        assert_eq!(decode_identity_token(&encoded).unwrap(), source);
        validate_identity_token(
            &source,
            &source.field_lineage_key,
            source.epoch,
            kind,
            &known,
        )
        .unwrap();
        assert_eq!(
            validate_identity_token(
                &source,
                &fixed(fixture, "otherLineageKeyHex"),
                source.epoch,
                kind,
                &known
            )
            .unwrap_err(),
            text(expected, "crossScope")
        );
        assert_eq!(
            validate_identity_token(
                &source,
                &source.field_lineage_key,
                epoch(fixture, "restoredEpoch"),
                kind,
                &known
            )
            .unwrap_err(),
            text(expected, "staleAfterRestore")
        );
        let wrong_kind = if kind == IdentityKind::Operation {
            IdentityKind::Node
        } else {
            IdentityKind::Operation
        };
        assert_eq!(
            validate_identity_token(
                &source,
                &source.field_lineage_key,
                source.epoch,
                wrong_kind,
                &known
            )
            .unwrap_err(),
            text(expected, "wrongKind")
        );
        let unknown = IdentityTokenValue {
            raw_identity: fixed(fixture, "unknownIdentityHex"),
            ..source.clone()
        };
        assert_eq!(
            validate_identity_token(
                &unknown,
                &source.field_lineage_key,
                source.epoch,
                kind,
                &known
            )
            .unwrap_err(),
            text(expected, "forged")
        );
        if kind != IdentityKind::Operation {
            assert!(scalar_identity_bytes(&encoded, 0).is_err());
        }
    }
}

#[test]
fn restored_operation_and_scalar_tokens_match_the_corpus() {
    let fixture = fixture();
    let fixture = &fixture["identityToken"];
    let restored = IdentityTokenValue {
        kind: IdentityKind::Operation,
        field_lineage_key: fixed(fixture, "fieldLineageKeyHex"),
        epoch: epoch(fixture, "restoredEpoch"),
        raw_identity: fixed(fixture, "rawIdentityHex"),
    };
    let encoded = encode_identity_token(&restored).unwrap();
    assert_eq!(
        encoded.as_slice(),
        bytes(fixture, "restoredOperationBytesHex")
    );
    assert_eq!(
        identity_token_key(&encoded),
        text(fixture, "restoredOperationKey")
    );
    assert_eq!(decode_identity_token(&encoded).unwrap(), restored);
    validate_identity_token(
        &restored,
        &restored.field_lineage_key,
        restored.epoch,
        restored.kind,
        &BTreeSet::from([restored.raw_identity]),
    )
    .unwrap();
    let offset = u16::try_from(fixture["scalarOffset"].as_u64().unwrap()).unwrap();
    assert!(scalar_identity_bytes(&encoded, offset + 1).is_err());
    assert_eq!(
        scalar_identity_bytes(&encoded, offset).unwrap(),
        bytes(fixture, "scalarBytesHex")
    );
    assert_eq!(
        scalar_identity_key(&encoded, offset).unwrap(),
        text(fixture, "scalarKey")
    );
}

#[test]
fn tokens_refuse_malformed_frames() {
    let fixture = fixture();
    let group = bytes(&fixture["groupToken"], "sourceBytesHex");
    let identity = bytes(&fixture["identityToken"]["vectors"][0], "bytesHex");
    assert!(decode_group_token(&group[..group.len() - 1]).is_err());
    let mut extra = group.clone();
    extra.push(0);
    assert!(decode_group_token(&extra).is_err());
    let mut invalid_magic = group.clone();
    invalid_magic[0] ^= 1;
    assert!(decode_group_token(&invalid_magic).is_err());
    let mut zero = group;
    zero[44..60].fill(0);
    assert!(decode_group_token(&zero).is_err());
    assert!(decode_identity_token(&identity[..identity.len() - 1]).is_err());
    let mut extra = identity.clone();
    extra.push(0);
    assert!(decode_identity_token(&extra).is_err());
    let mut invalid = identity.clone();
    invalid[0] = 255;
    assert!(decode_identity_token(&invalid).is_err());
    let mut zero = identity;
    zero[41..57].fill(0);
    assert!(decode_identity_token(&zero).is_err());
}

#[test]
fn position_tokens_match_the_corpus_and_own_their_bytes() {
    let fixture = fixture();
    let fixture = &fixture["position"];
    for vector in fixture["vectors"].as_array().unwrap() {
        let mut value = position_value(fixture, vector);
        let encoded = encode_position_token(&value).unwrap();
        assert_eq!(encoded, bytes(vector, "bytesHex"));
        assert_eq!(position_token_key(&encoded), text(vector, "key"));
        assert_eq!(decode_position_token(&encoded).unwrap(), value);

        let decoded = decode_position_token(&encoded).unwrap();
        let encoded_copy = encoded.clone();
        value.field_lineage_key.fill(0);
        assert_eq!(encoded, encoded_copy);
        let mut changed = encoded;
        changed.fill(0);
        assert_ne!(decoded.field_lineage_key, value.field_lineage_key);
    }
}

#[test]
fn position_tokens_refuse_malformed_structure_and_foreign_scope() {
    let fixture = fixture();
    let fixture = &fixture["position"];
    let root = bytes(&fixture["vectors"][0], "bytesHex");
    let container_offset = 32 + 8;

    assert!(decode_position_token(&[]).is_err());
    assert!(decode_position_token(&[0; 161]).is_err());
    let mut trailing = root.clone();
    trailing.push(0);
    assert!(decode_position_token(&trailing).is_err());
    for offset in [
        container_offset,
        container_offset + 1,
        container_offset + 2,
        container_offset + 3,
    ] {
        let mut invalid = root.clone();
        invalid[offset] = 0xff;
        assert!(decode_position_token(&invalid).is_err());
    }
    let tree = bytes(&fixture["vectors"][3], "bytesHex");
    let mut invalid_parent = tree;
    invalid_parent[container_offset + 27] = 0xff;
    assert!(decode_position_token(&invalid_parent).is_err());

    let value = position_value(fixture, &fixture["vectors"][1]);
    assert!(validate_position_token_scope(
        &value,
        &[0x22; 32],
        value.epoch,
        &value.container,
        value.kind,
        value.parent,
    )
    .is_err());
    assert!(validate_position_token_scope(
        &value,
        &value.field_lineage_key,
        value.epoch + 1,
        &value.container,
        value.kind,
        value.parent,
    )
    .is_err());
    assert!(validate_position_token_scope(
        &value,
        &value.field_lineage_key,
        value.epoch,
        &PositionContainer::Root,
        value.kind,
        value.parent,
    )
    .is_err());
    assert!(validate_position_token_scope(
        &value,
        &value.field_lineage_key,
        value.epoch,
        &value.container,
        PositionKind::Tree,
        value.parent,
    )
    .is_err());

    let tree = position_value(fixture, &fixture["vectors"][3]);
    assert!(validate_position_token_scope(
        &tree,
        &tree.field_lineage_key,
        tree.epoch,
        &tree.container,
        tree.kind,
        None,
    )
    .is_err());
}

#[test]
fn position_tokens_enforce_kind_parent_affinity_and_identity_invariants() {
    let fixture = fixture();
    let fixture = &fixture["position"];
    let mut value = position_value(fixture, &fixture["vectors"][0]);

    value.parent = Some(fixed(fixture, "operationB"));
    assert!(encode_position_token(&value).is_err());
    value.parent = None;
    value.anchor = PositionAnchor::Scalar({
        let mut scalar = [0_u8; 27];
        scalar[..25].copy_from_slice(&fixed::<25>(fixture, "operationA"));
        scalar
    });
    assert!(encode_position_token(&value).is_err());
    value.anchor = PositionAnchor::Start;
    value.affinity = PositionAffinity::Right;
    assert!(encode_position_token(&value).is_err());
    value.affinity = PositionAffinity::Left;
    value.container = PositionContainer::Dynamic([0; 25]);
    assert!(encode_position_token(&value).is_err());

    let mut text = position_value(fixture, &fixture["vectors"][2]);
    text.anchor = PositionAnchor::Position(fixed(fixture, "operationA"));
    assert!(encode_position_token(&text).is_err());
}
