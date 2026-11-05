//! The harness's one table: rows of one text field, as the scale gates store them.

use storage::{IndexDef, MergeFieldDef, MergeFieldKind, StoreSchema, TableDef, TablePlacement};

pub(crate) const TABLE: &str = "notes";
pub(crate) const ROW: &str = "notes|row";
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
                projection: None,
                shape: None,
                member: None,
            }],
            document: None,
            indexes: Vec::new(),
            search_indexes: Vec::new(),
        })],
    }
}
