//! `counter [dir]`: a partition whose replica stands `n` and `10n` records short of 2^53 − 1
//! (docs/spec/runtime/limits/fields.yaml, Counter), the records' counter in one store and the
//! clock they mint from in another: every record short of the bound lands, the next is refused
//! `limitExceeded`, and the refused one writes nothing: no record queued, no counter or clock moved.
//! Each record edits the list of a row the device inserted first, whose insert lays its fields on
//! their seed and mints nothing (docs/spec/fields/log.yaml, Born).

use std::sync::Arc;

use storage::{MergeFieldDef, MergeFieldKind, StoreSchema, TableDef, TablePlacement};
use value::{Object, Value};

const TABLE: &str = "notes";
const FIELD: &str = "items";

/// A list whose items hold a nested list, which the field log keeps: a list of plain values, or of
/// maps of texts and entries, is held, and a held record mints no clock.
fn list() -> Value {
    let kind = |kind: &str| Object::from([("kind".to_owned(), Value::String(kind.to_owned()))]);
    let mut item = kind("map");
    item.insert(
        "keys",
        Value::Object(Object::from([(
            "title".to_owned(),
            Value::Object(kind("list")),
        )])),
    );
    let mut shape = kind("list");
    shape.insert("item", Value::Object(item));
    Value::Object(shape)
}

/// The harness's one table with a list field, whose first write mints its items' ids.
pub(super) fn schema() -> StoreSchema {
    StoreSchema {
        hash: "0".repeat(64),
        tables: vec![Arc::new(TableDef {
            name: TABLE.to_owned(),
            placement: TablePlacement::Replicated,
            columns: Vec::new(),
            merge_fields: vec![MergeFieldDef {
                field: FIELD.to_owned(),
                kind: MergeFieldKind::List,
                optional: false,
                validator: None,
                shape: Some(value::Encoded::from(&list())),
                member: None,
            }],
            document: None,
            indexes: Vec::new(),
            search_indexes: Vec::new(),
            vector_indexes: Vec::new(),
            staged_vectors: Vec::new(),
            scope: None,
        })],
    }
}
