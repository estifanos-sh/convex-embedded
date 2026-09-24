//! Every group frame the codec corpus records is generated from its structured source: the
//! prelude's parts and the bytes after the prelude. A wire change to the prelude moves only
//! [`Prelude`], and `MERGE_CORPUS_WRITE=1` rewrites every recorded frame from its source, so a
//! frame fixture is never merged or edited by hand.

use std::{fs, path::PathBuf};

use merge::bytes::{decode_hex, hex, write_varint};
use merge::checkpoint::FieldLineage;
use merge::hashing::sha256;
use merge::Prelude;
use serde_json::Value;

/// The frame-bearing fixtures: file, the case arrays in it, and the key each case records its
/// frame under.
const FRAMES: [(&str, &[&str], &str); 7] = [
    ("production-codec/boundary.json", &["cases"], "frameHex"),
    (
        "production-codec/operation.json",
        &["groupCases", "semanticCases"],
        "fullHex",
    ),
    ("production-codec/requirement.json", &["cases"], "frameHex"),
    (
        "production-codec/requirement-range.json",
        &["cases"],
        "frameHex",
    ),
    (
        "production-codec/requirement-sequence.json",
        &["cases"],
        "frameHex",
    ),
    (
        "production-codec/requirement-set.json",
        &["cases"],
        "frameHex",
    ),
    (
        "production-codec/requirement-tree.json",
        &["cases"],
        "frameHex",
    ),
];

fn directory() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../protocol/merge")
}

fn fixed<const N: usize>(source: &Value, key: &str) -> [u8; N] {
    decode_hex(source[key].as_str().expect(key))
        .expect(key)
        .try_into()
        .expect(key)
}

fn prelude(source: &Value, declared_bytes: u32) -> Prelude {
    Prelude {
        declared_bytes,
        group_id: fixed(source, "groupId"),
        epoch: source["epoch"]
            .as_str()
            .expect("epoch")
            .parse()
            .expect("epoch"),
        context_root: fixed(source, "contextRoot"),
        operation_count: u16::try_from(source["operationCount"].as_u64().expect("count"))
            .expect("count"),
    }
}

/// Where a cut-short prelude ends: `bytes` into the named part.
fn cut_length(cut: &Value) -> usize {
    Prelude::offset(cut["section"].as_str().expect("section")).expect("section")
        + usize::try_from(cut["bytes"].as_u64().expect("bytes")).expect("bytes")
}

/// A whole frame: its prelude, declaring the frame's own length unless the source overrides it,
/// then the bytes after it. A frame cut short inside its prelude declares the length it was cut to.
fn frame_bytes(source: &Value) -> Vec<u8> {
    if let Some(cut) = source.get("cut") {
        let length = cut_length(cut);
        let declared = u32::try_from(length).expect("frame length");
        return prelude(source, declared).encode()[..length].to_vec();
    }
    let rest = decode_hex(source["rest"].as_str().expect("rest")).expect("rest");
    let declared = source.get("declaredBytes").map_or_else(
        || u32::try_from(Prelude::BYTES + rest.len()).expect("frame length"),
        |declared| u32::try_from(declared.as_u64().expect("declared")).expect("declared"),
    );
    let mut bytes = prelude(source, declared).encode().to_vec();
    bytes.extend_from_slice(&rest);
    bytes
}

fn frame(source: &Value) -> String {
    hex(&frame_bytes(source))
}

/// A prelude as a case states it: its parts, a declared length the case chooses, and optionally
/// cut short inside one named part.
fn prelude_case(case: &Value) -> String {
    let source = &case["prelude"];
    let declared =
        u32::try_from(source["declaredBytes"].as_u64().expect("declared")).expect("declared");
    let mut bytes = prelude(source, declared).encode().to_vec();
    if let Some(cut) = case.get("cut") {
        bytes.truncate(cut_length(cut));
    }
    hex(&bytes)
}

/// Every recorded frame paired with the frame its source generates.
fn generated() -> Vec<(String, Vec<(String, String)>)> {
    let mut files = Vec::new();
    for (file, arrays, key) in FRAMES {
        let fixture: Value =
            serde_json::from_slice(&fs::read(directory().join(file)).expect(file)).expect(file);
        let mut pairs = Vec::new();
        for array in arrays {
            for case in fixture[array].as_array().expect("cases") {
                if let Some(source) = case.get("frame") {
                    pairs.push((case[key].as_str().expect(key).to_owned(), frame(source)));
                }
            }
        }
        files.push((file.to_owned(), pairs));
    }
    let file = "production-codec/prelude.json";
    let fixture: Value =
        serde_json::from_slice(&fs::read(directory().join(file)).expect(file)).expect(file);
    let pairs = fixture["cases"]
        .as_array()
        .expect("cases")
        .iter()
        .map(|case| {
            (
                case["preludeHex"].as_str().expect("prelude").to_owned(),
                prelude_case(case),
            )
        })
        .collect();
    files.push((file.to_owned(), pairs));
    files
}

#[test]
fn every_recorded_frame_is_the_frame_its_source_generates() {
    let write = std::env::var_os("MERGE_CORPUS_WRITE").is_some();
    for (file, pairs) in generated() {
        let path = directory().join(&file);
        if write {
            let mut text = fs::read_to_string(&path).expect("fixture");
            for (recorded, generated) in &pairs {
                text = text.replace(&format!("\"{recorded}\""), &format!("\"{generated}\""));
            }
            fs::write(&path, text).expect("write fixture");
            continue;
        }
        for (recorded, generated) in pairs {
            assert_eq!(
                recorded, generated,
                "{file}: a recorded frame is not generated"
            );
        }
    }
}

/// The bundle fingerprint's domain, as the bundle reader registers it.
const BUNDLE_FINGERPRINT: &[u8] = b"convex-embedded/merge/bundle-fingerprint\0";

fn lineage(source: &Value) -> (FieldLineage, Vec<u8>) {
    let text = |key: &str| source[key].as_str().expect(key).to_owned();
    if source["kind"] == "provisional" {
        let digest: [u8; 32] = decode_hex(&text("digest"))
            .expect("digest")
            .try_into()
            .expect("digest");
        let mut wire = vec![1];
        wire.extend_from_slice(&digest);
        return (FieldLineage::Provisional { digest }, wire);
    }
    let mut wire = vec![0];
    for key in ["table", "hostedRowId", "field"] {
        let part = text(key);
        write_varint(u64::try_from(part.len()).expect("part"), &mut wire);
        wire.extend_from_slice(part.as_bytes());
    }
    (
        FieldLineage::Final {
            table: text("table"),
            hosted_row_id: text("hostedRowId"),
            field: text("field"),
        },
        wire,
    )
}

/// One bundle frame from its members, and what the bundle reader derives from it.
fn bundle(source: &Value) -> (Vec<u8>, Vec<Value>) {
    let members = source["members"].as_array().expect("members");
    let mut frame = vec![0, 0, 0, 0];
    frame.extend_from_slice(&u16::try_from(members.len()).expect("members").to_be_bytes());
    let mut derived = Vec::new();
    for member in members {
        let (lineage, wire) = lineage(&member["lineage"]);
        let group = frame_bytes(&member["group"]);
        frame.extend_from_slice(&wire);
        frame.extend_from_slice(&u32::try_from(group.len()).expect("group").to_be_bytes());
        frame.extend_from_slice(&group);
        derived.push(member_expectation(&lineage, &member["group"], group.len()));
    }
    let declared = source.get("declaredBytes").map_or_else(
        || u32::try_from(frame.len()).expect("frame length"),
        |declared| u32::try_from(declared.as_u64().expect("declared")).expect("declared"),
    );
    frame[..4].copy_from_slice(&declared.to_be_bytes());
    (frame, derived)
}

fn member_expectation(lineage: &FieldLineage, group: &Value, bytes: usize) -> Value {
    let key = hex(&lineage.key());
    let epoch: u64 = group["epoch"]
        .as_str()
        .expect("epoch")
        .parse()
        .expect("epoch");
    serde_json::json!({
        "lineageKeyHex": key,
        "scopeHex": format!("{key}{}", hex(&epoch.to_be_bytes())),
        "groupIdHex": group["groupId"],
        "groupBytes": bytes,
        "operations": group["operationCount"],
    })
}

fn fingerprint(frame: &[u8]) -> String {
    hex(&sha256(&[
        BUNDLE_FINGERPRINT,
        &u32::try_from(frame.len()).expect("frame").to_be_bytes(),
        frame,
    ]))
}

/// The per-group boundary bundle: one provisional member over a zero digest, carrying one group
/// of exactly `group_bytes`, split across two byte-valued operations.
fn boundary_bundle(counter: u64, group_bytes: usize) -> (Vec<u8>, Vec<Value>) {
    let payload = group_bytes - Prelude::BYTES - 12;
    let left = payload / 2;
    let operation = |length: usize| {
        let mut out = vec![1, 0, 6];
        write_varint(u64::try_from(length).expect("length"), &mut out);
        out.resize(out.len() + length, 0);
        out
    };
    let mut rest = operation(left);
    rest.extend(operation(payload - left));
    let mut group_id = [0_u8; 24];
    group_id[15] = 1;
    group_id[16..].copy_from_slice(&counter.to_be_bytes());
    let source = serde_json::json!({
        "members": [{
            "lineage": { "kind": "provisional", "digest": hex(&[0; 32]) },
            "group": {
                "groupId": hex(&group_id),
                "epoch": "0",
                "contextRoot": hex(&[0x42; 32]),
                "operationCount": 2,
                "rest": hex(&rest),
            },
        }],
    });
    bundle(&source)
}

/// Every recorded bundle frame, fingerprint and member expectation, from its source.
fn bundles(fixture: &Value) -> Value {
    let mut generated = fixture.clone();
    for array in ["valid", "invalid"] {
        for case in generated[array].as_array_mut().expect("cases") {
            let (frame, members) = bundle(&case["bundle"]);
            case["frameHex"] = Value::String(hex(&frame));
            if array == "valid" {
                case["expectedFingerprintHex"] = Value::String(fingerprint(&frame));
                case["expectedMembers"] = Value::Array(members);
            }
        }
    }
    for case in generated["perGroupBoundaryCases"]
        .as_array_mut()
        .expect("boundary cases")
    {
        if case["expected"]["status"] != "valid" {
            continue;
        }
        let counter = case["counter"]
            .as_str()
            .expect("counter")
            .parse()
            .expect("counter");
        let bytes = usize::try_from(case["groupBytes"].as_u64().expect("bytes")).expect("bytes");
        let (frame, members) = boundary_bundle(counter, bytes);
        case["expected"]["fingerprintHex"] = Value::String(fingerprint(&frame));
        case["expected"]["members"] = Value::Array(members);
    }
    generated
}

#[test]
fn every_recorded_bundle_is_the_bundle_its_source_generates() {
    let path = directory().join("production-codec/bundle.json");
    let fixture: Value = serde_json::from_slice(&fs::read(&path).expect("bundle")).expect("json");
    let generated = bundles(&fixture);
    if std::env::var_os("MERGE_CORPUS_WRITE").is_some() {
        let mut text = serde_json::to_string_pretty(&generated).expect("json");
        text.push('\n');
        fs::write(&path, text).expect("write bundle");
        return;
    }
    assert_eq!(fixture, generated, "a recorded bundle is not generated");
}
