//! Every group frame the codec corpus records is generated from its structured source: the
//! prelude's parts and the bytes after the prelude. A wire change to the prelude moves only
//! [`Prelude`], and `MERGE_CORPUS_WRITE=1` rewrites every recorded frame from its source, so a
//! frame fixture is never merged or edited by hand.

use std::{fs, path::PathBuf};

use merge::bytes::{decode_hex, hex};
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

/// A whole frame: its prelude, declaring the frame's own length, then the bytes after it. A frame
/// cut short inside its prelude declares the length it was cut to.
fn frame(source: &Value) -> String {
    if let Some(cut) = source.get("cut") {
        let length = cut_length(cut);
        let declared = u32::try_from(length).expect("frame length");
        return hex(&prelude(source, declared).encode()[..length]);
    }
    let rest = decode_hex(source["rest"].as_str().expect("rest")).expect("rest");
    let declared = u32::try_from(Prelude::BYTES + rest.len()).expect("frame length");
    let mut bytes = prelude(source, declared).encode().to_vec();
    bytes.extend_from_slice(&rest);
    hex(&bytes)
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
