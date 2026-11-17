//! The schema a generation was laid out for, as its meta keeps it: the store's record codec, with
//! each declared validator kept as the `ValidatorJSON` the application gave: a merge field's as a
//! value, a table's document as its text, which nests as deep as JSON admits.

use std::sync::Arc;

use super::{
    ColumnDef, IndexDef, MergeFieldDef, MergeFieldKind, StoreSchema, TableDef, TablePlacement,
};
use crate::error::StorageError;
use crate::keyspace::record::{Record, Values};

#[cold]
#[optimize(size)]
#[inline(never)]
fn corrupt(what: &'static str) -> StorageError {
    StorageError::Decode {
        expected: what,
        index: 0,
        got: "a malformed stored schema".to_owned(),
    }
}

fn validator(record: Record, value: Option<&value::Encoded>) -> Record {
    record.opt_bytes(value.map(value::Encoded::bytes))
}

fn read_validator(values: &mut Values<'_>) -> Result<Option<value::Encoded>, StorageError> {
    values
        .opt_bytes()?
        .map(|bytes| value::Encoded::decode(bytes).map_err(|_| corrupt("a validator")))
        .transpose()
}

fn texts(mut record: Record, texts: &[String]) -> Record {
    record = record.count(texts.len());
    for text in texts {
        record = record.text(text);
    }
    record
}

fn read_texts(values: &mut Values<'_>) -> Result<Vec<String>, StorageError> {
    (0..values.count()?).map(|_| values.text()).collect()
}

fn indexes(mut record: Record, indexes: &[IndexDef]) -> Record {
    record = record.count(indexes.len());
    for index in indexes {
        record = texts(record.text(&index.name), &index.fields);
        record = match &index.columns {
            None => record.flag(false),
            Some(columns) => texts(record.flag(true), columns),
        };
    }
    record
}

fn read_indexes(values: &mut Values<'_>) -> Result<Vec<IndexDef>, StorageError> {
    (0..values.count()?)
        .map(|_| {
            Ok(IndexDef {
                name: values.text()?,
                fields: read_texts(values)?,
                columns: if values.flag()? {
                    Some(read_texts(values)?)
                } else {
                    None
                },
            })
        })
        .collect()
}

const fn kind_tag(kind: MergeFieldKind) -> i64 {
    match kind {
        MergeFieldKind::Count => 0,
        MergeFieldKind::Set => 1,
        MergeFieldKind::Object => 2,
        MergeFieldKind::Text => 3,
        MergeFieldKind::Rich => 4,
        MergeFieldKind::List => 5,
        MergeFieldKind::Tree => 6,
    }
}

fn table(mut record: Record, table: &TableDef) -> Record {
    record = record
        .text(&table.name)
        .flag(table.placement == TablePlacement::Device)
        .count(table.columns.len());
    for column in &table.columns {
        record = record.text(&column.name).opt_text(column.field.as_deref());
    }
    record = record.count(table.merge_fields.len());
    for field in &table.merge_fields {
        record = validator(
            record
                .text(&field.field)
                .int(kind_tag(field.kind))
                .flag(field.optional),
            field.validator.as_ref(),
        );
        record = validator(record, field.member.as_ref());
        record = validator(record, field.shape.as_ref());
    }
    record = record.opt_text(table.document.as_deref());
    indexes(indexes(record, &table.indexes), &table.search_indexes)
}

fn read_table(values: &mut Values<'_>) -> Result<TableDef, StorageError> {
    let name = values.text()?;
    let placement = if values.flag()? {
        TablePlacement::Device
    } else {
        TablePlacement::Replicated
    };
    let columns = (0..values.count()?)
        .map(|_| {
            Ok(ColumnDef {
                name: values.text()?,
                field: values.opt_text()?,
            })
        })
        .collect::<Result<_, StorageError>>()?;
    let merge_fields = (0..values.count()?)
        .map(|_| {
            Ok(MergeFieldDef {
                field: values.text()?,
                kind: match values.int()? {
                    0 => MergeFieldKind::Count,
                    1 => MergeFieldKind::Set,
                    2 => MergeFieldKind::Object,
                    3 => MergeFieldKind::Text,
                    4 => MergeFieldKind::Rich,
                    5 => MergeFieldKind::List,
                    6 => MergeFieldKind::Tree,
                    _ => return Err(corrupt("merge field kind")),
                },
                optional: values.flag()?,
                validator: read_validator(values)?,
                member: read_validator(values)?,
                shape: read_validator(values)?,
            })
        })
        .collect::<Result<_, StorageError>>()?;
    Ok(TableDef {
        name,
        placement,
        columns,
        merge_fields,
        document: values.opt_text()?,
        indexes: read_indexes(values)?,
        search_indexes: read_indexes(values)?,
    })
}

impl StoreSchema {
    #[must_use]
    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut record = Record::default().text(&self.hash).count(self.tables.len());
        for def in &self.tables {
            record = table(record, def);
        }
        record.into_bytes()
    }

    pub(crate) fn read(bytes: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(bytes);
        let hash = values.text()?;
        let tables = (0..values.count()?)
            .map(|_| read_table(&mut values).map(Arc::new))
            .collect::<Result<_, _>>()?;
        values.end()?;
        let schema = Self { hash, tables };
        // Only the spelling the schema encodes to is its record.
        if schema.encode() != bytes {
            return Err(corrupt("canonical stored schema"));
        }
        Ok(schema)
    }
}
