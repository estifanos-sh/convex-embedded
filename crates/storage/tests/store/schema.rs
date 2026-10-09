//! schema — the laws of the record codec a generation's meta keeps its schema in, over drawn
//! schemas with every table shape, field kind and validator:
//!
//! - Round trip: decoding what was encoded gives back the same schema, validators as given.
//! - Truncation: every strict prefix of an encoding is refused as a decode error.
//! - Garbling: bytes with one byte changed, or one appended, are refused as a decode error or read
//!   as the schema that encodes to exactly those bytes.
//!
//! Run with `--features testkit`.

use crate::support::codec::laws_by;
use hegel::generators as gs;
use hegel::{Hegel, TestCase};
use storage::testkit::{schema_decode, schema_encode};
use storage::{
    ColumnDef, IndexDef, MergeFieldDef, MergeFieldKind, StoreSchema, TableDef, TablePlacement,
};

fn text(tc: &TestCase) -> String {
    tc.draw(gs::text().max_size(8))
}

fn few(tc: &TestCase) -> usize {
    tc.draw(gs::integers::<usize>().max_value(2))
}

fn texts(tc: &TestCase) -> Vec<String> {
    (0..few(tc)).map(|_| text(tc)).collect()
}

/// A validator as the application declares one: JSON the store carries without reading.
fn validator(tc: &TestCase) -> Option<storage::Value> {
    tc.draw(gs::booleans()).then(|| {
        storage::testkit::validator(serde_json::json!({
            "type": text(tc),
            "value": { text(tc): { "optional": tc.draw(gs::booleans()), "n": tc.draw(gs::integers::<i32>()) } },
        }))
    })
}

fn index(tc: &TestCase) -> IndexDef {
    IndexDef {
        name: text(tc),
        fields: texts(tc),
        columns: tc.draw(gs::booleans()).then(|| texts(tc)),
    }
}

fn table(tc: &TestCase) -> TableDef {
    TableDef {
        name: text(tc),
        placement: if tc.draw(gs::booleans()) {
            TablePlacement::Replicated
        } else {
            TablePlacement::Device
        },
        columns: (0..few(tc))
            .map(|_| ColumnDef {
                name: text(tc),
                field: tc.draw(gs::booleans()).then(|| text(tc)),
            })
            .collect(),
        merge_fields: (0..few(tc))
            .map(|_| MergeFieldDef {
                field: text(tc),
                kind: match tc.draw(gs::integers::<u8>().max_value(3)) {
                    0 => MergeFieldKind::Count,
                    1 => MergeFieldKind::Set,
                    2 => MergeFieldKind::Doc,
                    _ => MergeFieldKind::Text,
                },
                optional: tc.draw(gs::booleans()),
                projection: validator(tc),
                member: validator(tc),
                shape: validator(tc),
            })
            .collect(),
        document: validator(tc),
        indexes: (0..few(tc)).map(|_| index(tc)).collect(),
        search_indexes: (0..few(tc)).map(|_| index(tc)).collect(),
    }
}

/// Law: a stored schema round-trips, and truncated or garbled bytes are refused or read only as
/// the schema they exactly encode.
#[test]
fn a_stored_schema_round_trips_and_refuses_damaged_bytes() {
    Hegel::new(|tc: TestCase| {
        let schema = StoreSchema {
            hash: text(&tc),
            tables: (0..few(&tc)).map(|_| table(&tc)).collect(),
        };
        laws_by(
            &tc,
            &schema,
            &schema_encode(&schema),
            &schema_decode,
            &schema_encode,
            &|left, right| {
                serde_json::to_value(left).expect("schema serializes")
                    == serde_json::to_value(right).expect("schema serializes")
            },
        );
    })
    .settings(crate::support::settings(100))
    .run();
}

/// Pinned from the garbling law: a validator's text grown by a trailing space still parses to the
/// same validator, so it read as the schema although those are not the bytes that schema
/// encodes. A stored schema is read only from its one encoding.
#[test]
fn a_stored_validator_text_spelled_another_way_is_refused() {
    let schema = StoreSchema {
        hash: "h".to_owned(),
        tables: vec![TableDef {
            name: "t".to_owned(),
            placement: TablePlacement::Replicated,
            columns: Vec::new(),
            merge_fields: Vec::new(),
            document: Some(storage::testkit::validator(
                serde_json::json!({ "type": "any" }),
            )),
            indexes: Vec::new(),
            search_indexes: Vec::new(),
        }],
    };
    let encoded = schema_encode(&schema);
    let text = br#"{"type":"any"}"#;
    let at = encoded
        .windows(text.len())
        .position(|window| window == text)
        .expect("the validator's text");
    assert_eq!(
        usize::from(encoded[at - 1]),
        text.len(),
        "a one-byte length prefix"
    );
    let mut garbled = encoded[..at - 1].to_vec();
    garbled.push(encoded[at - 1] + 1);
    garbled.extend_from_slice(text);
    garbled.push(b' ');
    garbled.extend_from_slice(&encoded[at + text.len()..]);
    assert!(
        schema_decode(&garbled).is_err(),
        "a validator spelled with a trailing space read as the schema"
    );
}
