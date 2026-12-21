//! The harness's one table: rows of one text field, as the scale gates store them.

use storage::{MergeFieldDef, MergeFieldKind, StoreSchema, TableDef, TablePlacement};

pub const TABLE: &str = "notes";
pub const FIELD: &str = "body";

pub fn schema() -> StoreSchema {
    StoreSchema {
        hash: "0".repeat(64),
        tables: vec![std::sync::Arc::new(TableDef {
            name: TABLE.to_owned(),
            placement: TablePlacement::Replicated,
            columns: Vec::new(),
            merge_fields: vec![MergeFieldDef {
                field: FIELD.to_owned(),
                kind: MergeFieldKind::Text,
                optional: false,
                validator: None,
                shape: None,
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

/// docs/spec/fields/merge.yaml, Holds: a list whose items nest a text, a kind the field log
/// keeps.
pub const LOGGED: &str = r#"{"kind":"list","item":{"kind":"map","keys":{"text":{"kind":"text"}}}}"#;

/// The schema with its field on the field log (docs/spec/fields/merge.yaml, Holds): a held
/// field is followed by no field log (docs/spec/fields/merge.yaml, Unlogged).
pub fn logged() -> StoreSchema {
    let mut schema = schema();
    let shape = storage::json::value(LOGGED)
        .ok()
        .map(|shape| value::Encoded::from(&shape));
    for table in &mut schema.tables {
        let mut def = (**table).clone();
        for field in &mut def.merge_fields {
            field.kind = MergeFieldKind::List;
            field.shape.clone_from(&shape);
        }
        *table = std::sync::Arc::new(def);
    }
    schema
}
