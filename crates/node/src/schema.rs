//! The schema as JavaScript hands it over.

use napi_derive::napi;
use storage::{
    ColumnDef, IndexDef, LocalFieldDef, MergeFieldDef, Order, StoreSchema, TableDef, TablePlacement,
};

use crate::merge::merge_field_kind;

/// A user-declared index column. Index columns store an order-preserving key (any value type),
/// so they carry no affinity.
#[napi(object)]
pub struct JsColumn {
    pub name: String,
    pub field: Option<String>,
}

#[napi(object)]
pub struct JsIndex {
    pub name: String,
    pub fields: Vec<String>,
    pub columns: Option<Vec<String>>,
}

#[napi(object)]
pub struct JsTable {
    pub name: String,
    pub placement: String,
    pub columns: Vec<JsColumn>,
    pub merge_fields: Option<Vec<JsMergeField>>,
    pub local_fields: Option<Vec<JsLocalField>>,
    /// The declared `ValidatorJSON` for the table's document. The store never reads it; it is
    /// carried so the schema a candidate reports back is the schema TypeScript declared.
    pub document: Option<serde_json::Value>,
    pub indexes: Vec<JsIndex>,
}

#[napi(object)]
pub struct JsLocalField {
    pub field: String,
    pub validator: Option<serde_json::Value>,
}

#[napi(object)]
pub struct JsMergeField {
    pub paged: Option<bool>,
    pub field: String,
    pub kind: String,
    pub optional: Option<bool>,
    pub projection: Option<serde_json::Value>,
    pub member: Option<serde_json::Value>,
}

#[napi(object)]
pub struct JsSchema {
    pub hash: String,
    pub setup_hash: Option<String>,
    pub tables: Vec<JsTable>,
}

impl JsSchema {
    pub(crate) fn decode(self) -> napi::Result<StoreSchema> {
        let hash = self.hash;
        let setup_hash = self.setup_hash.unwrap_or_default();
        let mut tables = Vec::with_capacity(self.tables.len());
        for t in self.tables {
            let mut columns = Vec::with_capacity(t.columns.len());
            for c in t.columns {
                columns.push(ColumnDef {
                    name: c.name,
                    field: c.field,
                });
            }
            tables.push(TableDef {
                name: t.name,
                placement: match t.placement.as_str() {
                    "replicated" => TablePlacement::Replicated,
                    "device" => TablePlacement::Device,
                    other => {
                        return Err(napi::Error::from_reason(format!(
                            "unknown embedded table placement {other}"
                        )));
                    }
                },
                columns,
                merge_fields: t
                    .merge_fields
                    .unwrap_or_default()
                    .into_iter()
                    .map(JsMergeField::decode)
                    .collect::<napi::Result<Vec<_>>>()?,
                local_fields: t
                    .local_fields
                    .unwrap_or_default()
                    .into_iter()
                    .map(|field| LocalFieldDef {
                        field: field.field,
                        validator: field.validator,
                    })
                    .collect(),
                document: t.document,
                indexes: t
                    .indexes
                    .into_iter()
                    .map(JsIndex::decode)
                    .collect::<napi::Result<Vec<_>>>()?,
            });
        }
        Ok(StoreSchema {
            hash,
            setup_hash,
            tables,
        })
    }
}

impl JsMergeField {
    pub(crate) fn decode(self) -> napi::Result<MergeFieldDef> {
        let kind = merge_field_kind(&self.kind)?;
        Ok(MergeFieldDef {
            paged: self.paged.unwrap_or(false),
            field: self.field,
            kind,
            optional: self.optional.unwrap_or(false),
            projection: self.projection,
            member: self.member,
        })
    }
}

impl JsIndex {
    pub(crate) fn decode(self) -> napi::Result<IndexDef> {
        if let Some(columns) = &self.columns {
            if columns.len() != self.fields.len() {
                return Err(napi::Error::from_reason(format!(
                    "index {} has {} fields but {} storage columns",
                    self.name,
                    self.fields.len(),
                    columns.len(),
                )));
            }
        }
        Ok(IndexDef {
            name: self.name,
            fields: self.fields,
            columns: self.columns,
        })
    }
}

pub(crate) fn parse_order(s: &str) -> napi::Result<Order> {
    match s {
        "asc" => Ok(Order::Asc),
        "desc" => Ok(Order::Desc),
        other => Err(napi::Error::from_reason(format!("invalid order: {other}"))),
    }
}
