//! The harness's one table: rows of one text field, as the scale gates store them.

use storage::{
    ColumnDef, IndexDef, MergeFieldDef, MergeFieldKind, StoreSchema, TableDef, TablePlacement,
};

pub const TABLE: &str = "notes";
pub const FIELD: &str = "body";

/// docs/spec/sync/retention.yaml, Revisions: the table a store keeps each revision in, which every
/// store schema holds.
pub const REVISIONS: &str = "__e_revisions";

/// The [`REVISIONS`] table, as every store schema holds it.
#[must_use]
pub fn revisions() -> std::sync::Arc<TableDef> {
    std::sync::Arc::new(TableDef {
        name: REVISIONS.to_owned(),
        placement: TablePlacement::Replicated,
        columns: ["revId", "mutationId", "origin", "place", "createdAt"]
            .into_iter()
            .map(|name| ColumnDef {
                name: name.to_owned(),
                field: Some(name.to_owned()),
            })
            .collect(),
        merge_fields: Vec::new(),
        document: None,
        indexes: [
            ("by_revid", vec!["revId"]),
            ("by_mutationid", vec!["mutationId"]),
            (
                "by_origin_and_createdat_and_revid",
                vec!["origin", "createdAt", "revId"],
            ),
            (
                "by_origin_and_place_and_createdat_and_revid",
                vec!["origin", "place", "createdAt", "revId"],
            ),
        ]
        .into_iter()
        .map(|(name, fields)| IndexDef {
            name: name.to_owned(),
            fields: fields.into_iter().map(str::to_owned).collect(),
            columns: None,
        })
        .collect(),
        search_indexes: Vec::new(),
        vector_indexes: Vec::new(),
        staged_vectors: Vec::new(),
        scope: None,
    })
}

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
