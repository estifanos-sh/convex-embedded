//! The fixture the driver's gates seed: a table whose validator types `parent` as an id of the
//! table itself, indexed, and a page of rows each naming the row before it.

use storage::{
    AuthoritativeRow, ColumnDef, IndexDef, Membership, MergeFieldDef, MergeFieldKind, RemoteMember,
    RemotePageWrite, StoreSchema, TableDef, TablePlacement, Value,
};
use value::Object;

use super::store::convex_id;

pub(super) const REFS: &str = "refs";
const TEXTS: &str = "texts";
const ATTACHMENTS: &str = "attachments";

fn field(validator: Value, optional: bool) -> Value {
    Value::Object(Object::from([
        ("fieldType".to_owned(), validator),
        ("optional".to_owned(), Value::Boolean(optional)),
    ]))
}

fn typed(kind: &str) -> Value {
    Value::Object(Object::from([(
        "type".to_owned(),
        Value::String(kind.to_owned()),
    )]))
}

pub(super) fn schema() -> StoreSchema {
    let id = Value::Object(Object::from([
        ("type".to_owned(), Value::String("id".to_owned())),
        ("tableName".to_owned(), Value::String(REFS.to_owned())),
    ]));
    let document = Value::Object(Object::from([
        ("type".to_owned(), Value::String("object".to_owned())),
        (
            "value".to_owned(),
            Value::Object(Object::from([
                ("parent".to_owned(), field(id, true)),
                ("n".to_owned(), field(typed("number"), false)),
            ])),
        ),
    ]));
    StoreSchema {
        hash: "0".repeat(64),
        tables: vec![
            std::sync::Arc::new(TableDef {
                name: REFS.to_owned(),
                placement: TablePlacement::Replicated,
                columns: vec![ColumnDef {
                    name: "parent".to_owned(),
                    field: None,
                }],
                merge_fields: Vec::new(),
                document: Some(storage::json::text(&document)),
                indexes: vec![IndexDef {
                    name: "by_parent".to_owned(),
                    fields: vec!["parent".to_owned()],
                    columns: None,
                }],
                search_indexes: Vec::new(),
            }),
            std::sync::Arc::new(TableDef {
                name: TEXTS.to_owned(),
                placement: TablePlacement::Replicated,
                columns: Vec::new(),
                merge_fields: vec![MergeFieldDef {
                    field: "body".to_owned(),
                    kind: MergeFieldKind::Text,
                    optional: false,
                    validator: None,
                    shape: None,
                    member: None,
                }],
                document: Some(storage::json::text(&Value::Object(Object::from([
                    ("type".to_owned(), Value::String("object".to_owned())),
                    (
                        "value".to_owned(),
                        Value::Object(Object::from([(
                            "body".to_owned(),
                            field(typed("string"), false),
                        )])),
                    ),
                ])))),
                indexes: Vec::new(),
                search_indexes: Vec::new(),
            }),
            std::sync::Arc::new(TableDef {
                name: ATTACHMENTS.to_owned(),
                placement: TablePlacement::Replicated,
                columns: Vec::new(),
                merge_fields: Vec::new(),
                document: Some(storage::json::text(&Value::Object(Object::from([
                    ("type".to_owned(), Value::String("object".to_owned())),
                    (
                        "value".to_owned(),
                        Value::Object(Object::from([(
                            "file".to_owned(),
                            field(
                                Value::Object(Object::from([
                                    ("type".to_owned(), Value::String("id".to_owned())),
                                    ("tableName".to_owned(), Value::String("_storage".to_owned())),
                                ])),
                                false,
                            ),
                        )])),
                    ),
                ])))),
                indexes: Vec::new(),
                search_indexes: Vec::new(),
            }),
        ],
    }
}

/// The `at`th row a page carries: named by its hosted id, naming the row before it, the first
/// naming a row no page carries.
pub(super) fn pulled(at: usize) -> AuthoritativeRow {
    let mut row = Object::new();
    row.insert("_id", Value::String(convex_id(at + 1)));
    row.insert("_creationTime", Value::Float64(1.0));
    row.insert("parent", Value::String(convex_id(at)));
    row.insert(
        "n",
        Value::Float64(f64::from(u32::try_from(at).unwrap_or(u32::MAX))),
    );
    AuthoritativeRow {
        table: REFS.to_owned(),
        local_document_id: None,
        server_document_id: convex_id(at + 1),
        plain_hash: format!("{at:064x}"),
        row: Some(Value::Object(row)),
        logical_clock: Some(1),
        received_time: 1,
    }
}

pub(super) fn page(rows: Vec<AuthoritativeRow>) -> RemotePageWrite {
    RemotePageWrite {
        withheld: Vec::new(),
        subscription: "s".to_owned(),
        members: Membership::Whole(
            rows.iter()
                .map(|row| RemoteMember {
                    table: REFS.to_owned(),
                    server_document_id: row.server_document_id.clone(),
                })
                .collect(),
        ),
        projections: rows,
        holdings: Vec::new(),
        files: Vec::new(),
        received_time: 1,
        results: Vec::new(),
        kept: false,
        stands: false,
        observed: None,
        read_at: None,
        tails: Vec::new(),
    }
}
