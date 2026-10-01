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
    ColumnDef, IndexDef, LocalFieldDef, MergeFieldDef, MergeFieldKind, StoreSchema, TableDef,
    TablePlacement,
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
fn validator(tc: &TestCase) -> Option<serde_json::Value> {
    tc.draw(gs::booleans()).then(|| {
        serde_json::json!({
            "type": text(tc),
            "value": { text(tc): { "optional": tc.draw(gs::booleans()), "n": tc.draw(gs::integers::<i32>()) } },
        })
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
                paged: tc.draw(gs::booleans()),
                member: validator(tc),
            })
            .collect(),
        local_fields: (0..few(tc))
            .map(|_| LocalFieldDef {
                field: text(tc),
                validator: validator(tc),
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
            setup_hash: text(&tc),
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
    .run();
}
