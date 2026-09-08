use std::{
    fs,
    path::{Path, PathBuf},
};

use crate::protocol::{CanonicalValue, Group, Operation};
use serde::Deserialize;

#[path = "../src/codec_reference.rs"]
mod codec_reference;
#[path = "../src/limits_reference.rs"]
mod limits_reference;
#[path = "support/protocol.rs"]
mod protocol;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ValidVector {
    group: Group,
    canonical_hex: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct InvalidVector {
    input_hex: String,
    expected: ExpectedError,
}

#[derive(Deserialize)]
struct ExpectedError {
    code: String,
}

fn corpus() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../protocol/crdt/v1")
}

fn json_paths(directory: &str) -> Vec<PathBuf> {
    let mut paths: Vec<_> = fs::read_dir(corpus().join(directory))
        .unwrap_or_else(|error| panic!("cannot read {directory}: {error}"))
        .map(|entry| entry.expect("valid directory entry").path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "json")
        })
        .collect();
    paths.sort();
    paths
}

fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> T {
    serde_json::from_slice(
        &fs::read(path).unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display())),
    )
    .unwrap_or_else(|error| panic!("invalid vector {}: {error}", path.display()))
}

fn decode_hex(value: &str) -> Vec<u8> {
    assert!(
        value.len().is_multiple_of(2),
        "hex byte length must be even"
    );
    value
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| {
            let text = std::str::from_utf8(pair).expect("hex is ASCII");
            u8::from_str_radix(text, 16).expect("hex contains bytes")
        })
        .collect()
}

fn group_with_operation(operation: Operation) -> Group {
    Group {
        id: "a:1".to_owned(),
        actor_id: "a".to_owned(),
        counter: "1".to_owned(),
        epoch: "1".to_owned(),
        dependency_group_ids: Vec::new(),
        context_root: None,
        operations: vec![operation],
    }
}

fn push_short_string(bytes: &mut Vec<u8>, value: &str) {
    let length = u8::try_from(value.len()).expect("test string length fits one-byte varint");
    assert!(length < 128, "test string length fits one-byte varint");
    bytes.push(length);
    bytes.extend_from_slice(value.as_bytes());
}

fn raw_group_with_operation(operation: &[u8]) -> Vec<u8> {
    let mut bytes = b"CCRD".to_vec();
    bytes.push(1);
    push_short_string(&mut bytes, "a");
    push_short_string(&mut bytes, "1");
    push_short_string(&mut bytes, "1");
    bytes.push(0);
    bytes.push(1);
    bytes.extend_from_slice(operation);
    bytes
}

#[test]
fn rust_codec_matches_every_canonical_group_vector() {
    for path in json_paths("codec/valid") {
        let vector: ValidVector = read_json(&path);
        let expected = decode_hex(&vector.canonical_hex);
        let encoded = codec_reference::encode_group(&vector.group)
            .unwrap_or_else(|error| panic!("cannot encode {}: {error:?}", path.display()));
        assert_eq!(
            encoded,
            expected,
            "encoder disagrees for {}",
            path.display()
        );

        let decoded = codec_reference::decode_group(&expected)
            .unwrap_or_else(|error| panic!("cannot decode {}: {error:?}", path.display()));
        assert_eq!(
            decoded,
            vector.group,
            "decoder disagrees for {}",
            path.display()
        );
        assert_eq!(
            codec_reference::encode_group(&decoded).expect("decoded groups are canonical"),
            expected,
            "canonical re-encode disagrees for {}",
            path.display()
        );
    }
}

#[test]
fn rust_codec_rejects_every_invalid_group_byte_vector() {
    for path in json_paths("invalid/group-bytes") {
        let vector: InvalidVector = read_json(&path);
        let bytes = decode_hex(&vector.input_hex);
        let Err(error) = codec_reference::decode_group(&bytes) else {
            panic!("invalid vector decoded: {}", path.display());
        };
        assert_eq!(
            error.code(),
            vector.expected.code,
            "wrong error for {}",
            path.display()
        );
    }
}

#[test]
fn rust_codec_rejects_empty_container_id_on_encode_and_decode() {
    let group = group_with_operation(Operation::RegisterAssign {
        id: "a:1:0".to_owned(),
        container_id: String::new(),
        value: CanonicalValue::Null,
    });
    assert_eq!(
        codec_reference::encode_group(&group),
        Err(codec_reference::CodecError::NonCanonical)
    );

    let raw = raw_group_with_operation(&[1, 0, 0]);
    assert_eq!(
        codec_reference::decode_group(&raw),
        Err(codec_reference::CodecError::NonCanonical)
    );
}

#[test]
fn rust_sequence_insert_rejects_invalid_position_on_encode_and_decode() {
    let group = group_with_operation(Operation::SequenceInsert {
        id: "a:1:0".to_owned(),
        container_id: "sequence".to_owned(),
        element_id: "a:1:0".to_owned(),
        after_position_id: Some("invalid".to_owned()),
        value: CanonicalValue::Null,
    });
    assert_eq!(
        codec_reference::encode_group(&group),
        Err(codec_reference::CodecError::NonCanonical)
    );

    let mut operation = vec![7];
    push_short_string(&mut operation, "sequence");
    operation.push(1);
    push_short_string(&mut operation, "invalid");
    operation.push(0);
    assert_eq!(
        codec_reference::decode_group(&raw_group_with_operation(&operation)),
        Err(codec_reference::CodecError::NonCanonical)
    );
}

#[test]
fn rust_float_encoder_rejects_a_leading_plus_hex_spelling() {
    let group = group_with_operation(Operation::RegisterAssign {
        id: "a:1:0".to_owned(),
        container_id: "register".to_owned(),
        value: CanonicalValue::Float {
            bits: "+000000000000000".to_owned(),
        },
    });
    assert_eq!(
        codec_reference::encode_group(&group),
        Err(codec_reference::CodecError::NonCanonical)
    );
}
