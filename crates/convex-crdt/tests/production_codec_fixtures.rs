use std::{fs, path::PathBuf};

use crate::protocol::Manifest;
use serde::Deserialize;
use sha2::{Digest, Sha256};

#[path = "support/protocol.rs"]
mod protocol;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
enum ErrorCode {
    DeclaredLengthMismatch,
    EmptyGroup,
    InvalidMagic,
    LimitExceeded,
    TrailingBytes,
    Truncated,
    UnknownTag,
    UnsupportedVersion,
    ZeroActor,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PreludeCorpus {
    format: String,
    prelude_bytes: u8,
    cases: Vec<PreludeCase>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PreludeCase {
    name: String,
    prelude_hex: String,
    enclosing_frame_bytes: u32,
    expected: PreludeExpected,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "status", rename_all = "camelCase", deny_unknown_fields)]
enum PreludeExpected {
    Valid {
        #[serde(rename = "declaredBytes")]
        declared_bytes: u32,
        #[serde(rename = "groupIdHex")]
        group_id_hex: String,
        epoch: String,
        #[serde(rename = "authorContextRootHex")]
        author_context_root_hex: String,
        #[serde(rename = "operationCount")]
        operation_count: u16,
    },
    Rejected {
        code: ErrorCode,
    },
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AddressCorpus {
    format: String,
    cases: Vec<AddressCase>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AddressCase {
    name: String,
    input_hex: String,
    expected: AddressExpected,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "status", rename_all = "camelCase", deny_unknown_fields)]
enum AddressExpected {
    Valid {
        kind: AddressKind,
        #[serde(default, rename = "operationIdHex")]
        operation_id_hex: Option<String>,
    },
    Rejected {
        code: ErrorCode,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
enum AddressKind {
    Root,
    Dynamic,
}

#[derive(Debug, Eq, PartialEq)]
enum PreludeOutcome {
    Valid {
        declared_bytes: u32,
        group_id_hex: String,
        epoch: String,
        author_context_root_hex: String,
        operation_count: u16,
    },
    Rejected(ErrorCode),
}

#[derive(Debug, Eq, PartialEq)]
enum AddressOutcome {
    Root,
    Dynamic(String),
    Rejected(ErrorCode),
}

fn corpus() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../protocol/crdt/v1")
}

fn read(path: &str) -> Vec<u8> {
    fs::read(corpus().join(path)).unwrap_or_else(|error| panic!("cannot read {path}: {error}"))
}

fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut text, byte| {
            use std::fmt::Write as _;
            write!(text, "{byte:02x}").expect("writing to a String cannot fail");
            text
        })
}

fn decode_hex(value: &str) -> Vec<u8> {
    assert!(
        value.len().is_multiple_of(2),
        "fixture hex has an even width"
    );
    value
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| {
            let text = std::str::from_utf8(pair).expect("fixture hex is UTF-8");
            assert!(
                text.bytes()
                    .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f')),
                "fixture hex is canonical lowercase"
            );
            u8::from_str_radix(text, 16).expect("fixture hex contains bytes")
        })
        .collect()
}

fn decode_prelude_hex(value: &str) -> Result<Vec<u8>, &'static str> {
    let bytes = decode_hex(value);
    if bytes.len() > 75 {
        return Err("fixture prelude must contain at most 75 bytes");
    }
    Ok(bytes)
}

fn read_prelude(bytes: &[u8], enclosing_frame_bytes: u32) -> PreludeOutcome {
    if bytes.len() < 4 {
        return PreludeOutcome::Rejected(ErrorCode::Truncated);
    }
    if &bytes[..4] != b"CGRP" {
        return PreludeOutcome::Rejected(ErrorCode::InvalidMagic);
    }
    if bytes.len() < 5 {
        return PreludeOutcome::Rejected(ErrorCode::Truncated);
    }
    if bytes[4] != 1 {
        return PreludeOutcome::Rejected(ErrorCode::UnsupportedVersion);
    }
    if bytes.len() < 9 {
        return PreludeOutcome::Rejected(ErrorCode::Truncated);
    }
    let declared_bytes = u32::from_be_bytes(bytes[5..9].try_into().expect("checked four bytes"));
    if bytes.len() < 33 {
        return PreludeOutcome::Rejected(ErrorCode::Truncated);
    }
    if bytes[9..25].iter().all(|byte| *byte == 0) {
        return PreludeOutcome::Rejected(ErrorCode::ZeroActor);
    }
    if bytes.len() < 41 {
        return PreludeOutcome::Rejected(ErrorCode::Truncated);
    }
    let epoch = u64::from_be_bytes(bytes[33..41].try_into().expect("checked eight bytes"));
    if bytes.len() < 73 {
        return PreludeOutcome::Rejected(ErrorCode::Truncated);
    }
    if bytes.len() < 75 {
        return PreludeOutcome::Rejected(ErrorCode::Truncated);
    }
    if bytes.len() > 75 {
        return PreludeOutcome::Rejected(ErrorCode::TrailingBytes);
    }
    if declared_bytes < 75 || enclosing_frame_bytes < 75 {
        return PreludeOutcome::Rejected(ErrorCode::DeclaredLengthMismatch);
    }
    if declared_bytes != enclosing_frame_bytes {
        return PreludeOutcome::Rejected(ErrorCode::DeclaredLengthMismatch);
    }
    let operation_count = u16::from_be_bytes(bytes[73..75].try_into().expect("checked two bytes"));
    if operation_count == 0 {
        return PreludeOutcome::Rejected(ErrorCode::EmptyGroup);
    }
    if operation_count > 256 {
        return PreludeOutcome::Rejected(ErrorCode::LimitExceeded);
    }
    PreludeOutcome::Valid {
        declared_bytes,
        group_id_hex: hex(&bytes[9..33]),
        epoch: epoch.to_string(),
        author_context_root_hex: hex(&bytes[41..73]),
        operation_count,
    }
}

fn read_address(bytes: &[u8]) -> AddressOutcome {
    let Some(tag) = bytes.first() else {
        return AddressOutcome::Rejected(ErrorCode::Truncated);
    };
    match tag {
        0 => {
            if bytes.len() > 1 {
                return AddressOutcome::Rejected(ErrorCode::TrailingBytes);
            }
            AddressOutcome::Root
        }
        1 => {
            if bytes.len() < 26 {
                return AddressOutcome::Rejected(ErrorCode::Truncated);
            }
            if bytes[1..17].iter().all(|byte| *byte == 0) {
                return AddressOutcome::Rejected(ErrorCode::ZeroActor);
            }
            if bytes.len() > 26 {
                return AddressOutcome::Rejected(ErrorCode::TrailingBytes);
            }
            AddressOutcome::Dynamic(hex(&bytes[1..]))
        }
        _ => AddressOutcome::Rejected(ErrorCode::UnknownTag),
    }
}

#[test]
fn rust_independently_reviews_every_explicit_production_prelude_vector() {
    let corpus: PreludeCorpus = serde_json::from_slice(&read("production-codec/prelude.json"))
        .expect("strict prelude corpus");
    assert_eq!(corpus.format, "convex-crdt-production-prelude-vectors/v1");
    assert_eq!(corpus.prelude_bytes, 75);
    for vector in corpus.cases {
        let expected = match vector.expected {
            PreludeExpected::Valid {
                declared_bytes,
                group_id_hex,
                epoch,
                author_context_root_hex,
                operation_count,
            } => PreludeOutcome::Valid {
                declared_bytes,
                group_id_hex,
                epoch,
                author_context_root_hex,
                operation_count,
            },
            PreludeExpected::Rejected { code } => PreludeOutcome::Rejected(code),
        };
        assert_eq!(
            read_prelude(
                &decode_prelude_hex(&vector.prelude_hex).expect("strict prelude width"),
                vector.enclosing_frame_bytes
            ),
            expected,
            "{}",
            vector.name
        );
    }
}

#[test]
fn rust_prelude_fixture_shape_rejects_a_suffix() {
    assert_eq!(
        decode_prelude_hex(&"00".repeat(76)),
        Err("fixture prelude must contain at most 75 bytes")
    );
}

#[test]
fn rust_independently_reviews_every_explicit_container_address_vector() {
    let corpus: AddressCorpus =
        serde_json::from_slice(&read("production-codec/container-address.json"))
            .expect("strict container-address corpus");
    assert_eq!(
        corpus.format,
        "convex-crdt-production-container-address-vectors/v1"
    );
    for vector in corpus.cases {
        let expected = match vector.expected {
            AddressExpected::Valid {
                kind: AddressKind::Root,
                operation_id_hex: None,
            } => AddressOutcome::Root,
            AddressExpected::Valid {
                kind: AddressKind::Dynamic,
                operation_id_hex: Some(operation),
            } => AddressOutcome::Dynamic(operation),
            AddressExpected::Valid { .. } => {
                panic!("{} has a mismatched valid address shape", vector.name)
            }
            AddressExpected::Rejected { code } => AddressOutcome::Rejected(code),
        };
        assert_eq!(
            read_address(&decode_hex(&vector.input_hex)),
            expected,
            "{}",
            vector.name
        );
    }
}

#[test]
fn manifest_lists_only_the_reviewed_production_codec_fixtures_and_digests() {
    let manifest = Manifest::decode_json(&read("manifest.json")).expect("valid manifest");
    let paths: Vec<_> = manifest
        .production_codec
        .iter()
        .map(|entry| entry.path.as_str())
        .collect();
    assert_eq!(
        paths,
        [
            "production-codec/bundle.json",
            "production-codec/container-address.json",
            "production-codec/operation.json",
            "production-codec/prelude.json",
            "production-codec/value.json",
            "production-codec/workload.json"
        ]
    );
    for entry in manifest.production_codec {
        assert_eq!(
            entry.sha256,
            hex(&Sha256::digest(read(&entry.path))),
            "{}",
            entry.path
        );
    }
}
