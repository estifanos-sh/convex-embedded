//! The schema a generation was laid out for, as its meta keeps it: the store's record codec, with
//! each declared validator kept as the `ValidatorJSON` text the application gave, which the store
//! never reads.

use super::{
    ColumnDef, IndexDef, LocalFieldDef, MergeFieldDef, MergeFieldKind, StoreSchema, TableDef,
    TablePlacement,
};
use crate::error::StorageError;
use crate::keyspace::record::{Record, Values};

#[cold]
#[inline(never)]
fn corrupt(what: &'static str) -> StorageError {
    StorageError::Decode {
        expected: what,
        index: 0,
        got: "a malformed stored schema".to_owned(),
    }
}

fn len(count: usize) -> i64 {
    i64::try_from(count).unwrap_or(i64::MAX)
}

/// A count of entries that follow, refused when the bytes left cannot hold that many.
fn count(values: &mut Values<'_>) -> Result<usize, StorageError> {
    usize::try_from(values.int()?)
        .ok()
        .filter(|count| *count <= values.remaining())
        .ok_or_else(|| corrupt("schema entry count"))
}

fn validator(record: Record, value: Option<&serde_json::Value>) -> Record {
    record.opt_text(value.map(serde_json::Value::to_string).as_deref())
}

fn read_validator(values: &mut Values<'_>) -> Result<Option<serde_json::Value>, StorageError> {
    values
        .opt_text()?
        .map(|text| serde_json::from_str(&text).map_err(|_| corrupt("schema validator")))
        .transpose()
}

fn texts(mut record: Record, texts: &[String]) -> Record {
    record = record.int(len(texts.len()));
    for text in texts {
        record = record.text(text);
    }
    record
}

fn read_texts(values: &mut Values<'_>) -> Result<Vec<String>, StorageError> {
    (0..count(values)?).map(|_| values.text()).collect()
}

fn indexes(mut record: Record, indexes: &[IndexDef]) -> Record {
    record = record.int(len(indexes.len()));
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
    (0..count(values)?)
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
        MergeFieldKind::Doc => 2,
        MergeFieldKind::Text => 3,
    }
}

fn table(mut record: Record, table: &TableDef) -> Record {
    record = record
        .text(&table.name)
        .flag(table.placement == TablePlacement::Device)
        .int(len(table.columns.len()));
    for column in &table.columns {
        record = record.text(&column.name).opt_text(column.field.as_deref());
    }
    record = record.int(len(table.merge_fields.len()));
    for field in &table.merge_fields {
        record = validator(
            record
                .text(&field.field)
                .int(kind_tag(field.kind))
                .flag(field.optional),
            field.projection.as_ref(),
        )
        .flag(field.paged);
        record = validator(record, field.member.as_ref());
    }
    record = record.int(len(table.local_fields.len()));
    for field in &table.local_fields {
        record = validator(record.text(&field.field), field.validator.as_ref());
    }
    record = validator(record, table.document.as_ref());
    indexes(indexes(record, &table.indexes), &table.search_indexes)
}

fn read_table(values: &mut Values<'_>) -> Result<TableDef, StorageError> {
    let name = values.text()?;
    let placement = if values.flag()? {
        TablePlacement::Device
    } else {
        TablePlacement::Replicated
    };
    let columns = (0..count(values)?)
        .map(|_| {
            Ok(ColumnDef {
                name: values.text()?,
                field: values.opt_text()?,
            })
        })
        .collect::<Result<_, StorageError>>()?;
    let merge_fields = (0..count(values)?)
        .map(|_| {
            Ok(MergeFieldDef {
                field: values.text()?,
                kind: match values.int()? {
                    0 => MergeFieldKind::Count,
                    1 => MergeFieldKind::Set,
                    2 => MergeFieldKind::Doc,
                    3 => MergeFieldKind::Text,
                    _ => return Err(corrupt("merge field kind")),
                },
                optional: values.flag()?,
                projection: read_validator(values)?,
                paged: values.flag()?,
                member: read_validator(values)?,
            })
        })
        .collect::<Result<_, StorageError>>()?;
    let local_fields = (0..count(values)?)
        .map(|_| {
            Ok(LocalFieldDef {
                field: values.text()?,
                validator: read_validator(values)?,
            })
        })
        .collect::<Result<_, StorageError>>()?;
    Ok(TableDef {
        name,
        placement,
        columns,
        merge_fields,
        local_fields,
        document: read_validator(values)?,
        indexes: read_indexes(values)?,
        search_indexes: read_indexes(values)?,
    })
}

impl StoreSchema {
    #[must_use]
    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut record = Record::default()
            .text(&self.hash)
            .text(&self.setup_hash)
            .int(len(self.tables.len()));
        for def in &self.tables {
            record = table(record, def);
        }
        record.into_bytes()
    }

    pub(crate) fn read(bytes: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(bytes);
        let hash = values.text()?;
        let setup_hash = values.text()?;
        let tables = (0..count(&mut values)?)
            .map(|_| read_table(&mut values))
            .collect::<Result<_, _>>()?;
        values.end()?;
        Ok(Self {
            hash,
            setup_hash,
            tables,
        })
    }
}
