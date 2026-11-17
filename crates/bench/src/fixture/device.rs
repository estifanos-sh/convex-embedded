//! The harness's one table: rows of one text field, as the scale gates store them.

use storage::{MergeFieldDef, MergeFieldKind, StoreSchema, TableDef, TablePlacement};

pub(crate) const TABLE: &str = "notes";
pub(crate) const FIELD: &str = "body";

pub(crate) fn schema() -> StoreSchema {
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
        })],
    }
}

/// The schema with its field rich: a held text field is followed by no field log
/// (docs/spec/fields/merge.yaml, Unlogged).
pub(crate) fn rich() -> StoreSchema {
    let mut schema = schema();
    for table in &mut schema.tables {
        let mut def = (**table).clone();
        for field in &mut def.merge_fields {
            field.kind = MergeFieldKind::Rich;
        }
        *table = std::sync::Arc::new(def);
    }
    schema
}
