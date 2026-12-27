//! docs/spec/storage/layout.md, `SchemaMeta`

use std::sync::Arc;

use super::{
    IndexDef, MergeFieldDef, MergeFieldKind, StoreSchema, TableDef, TablePlacement, VectorIndexDef,
};
use crate::error::StorageError;
use crate::keyspace::record::{Record, Values};

#[cold]
#[optimize(size)]
#[inline(never)]
fn corrupt(what: &'static str) -> StorageError {
    StorageError::corrupt(what, "a malformed stored schema".to_owned())
}

trait Stored: Sized {
    fn write(&self, record: Record) -> Record;
    fn read(values: &mut Values<'_>) -> Result<Self, StorageError>;
}

impl<T: Stored> Stored for Vec<T> {
    fn write(&self, record: Record) -> Record {
        self.iter()
            .fold(record.count(self.len()), |record, item| item.write(record))
    }

    fn read(values: &mut Values<'_>) -> Result<Self, StorageError> {
        (0..values.count()?).map(|_| T::read(values)).collect()
    }
}

impl<T: Stored> Stored for Arc<T> {
    fn write(&self, record: Record) -> Record {
        T::write(self, record)
    }

    fn read(values: &mut Values<'_>) -> Result<Self, StorageError> {
        T::read(values).map(Self::new)
    }
}

impl Stored for String {
    fn write(&self, record: Record) -> Record {
        record.text(self)
    }

    fn read(values: &mut Values<'_>) -> Result<Self, StorageError> {
        values.text()
    }
}

impl Stored for Option<value::Encoded> {
    fn write(&self, record: Record) -> Record {
        record.opt_bytes(self.as_ref().map(value::Encoded::bytes))
    }

    fn read(values: &mut Values<'_>) -> Result<Self, StorageError> {
        values
            .opt_bytes()?
            .map(|bytes| value::Encoded::decode(bytes).map_err(|_| corrupt("a validator")))
            .transpose()
    }
}

impl Stored for IndexDef {
    fn write(&self, record: Record) -> Record {
        self.fields.write(record.text(&self.name))
    }

    fn read(values: &mut Values<'_>) -> Result<Self, StorageError> {
        Ok(Self {
            name: values.text()?,
            fields: Vec::read(values)?,
        })
    }
}

impl Stored for VectorIndexDef {
    fn write(&self, record: Record) -> Record {
        let record = record
            .text(&self.name)
            .text(&self.field)
            .int(i64::try_from(self.dimensions).unwrap_or(i64::MAX));
        self.filters.write(record)
    }

    fn read(values: &mut Values<'_>) -> Result<Self, StorageError> {
        Ok(Self {
            name: values.text()?,
            field: values.text()?,
            dimensions: usize::try_from(values.int()?).map_err(|_| corrupt("vector dimensions"))?,
            filters: Vec::read(values)?,
        })
    }
}

const KINDS: [MergeFieldKind; 7] = [
    MergeFieldKind::Count,
    MergeFieldKind::Set,
    MergeFieldKind::Object,
    MergeFieldKind::Text,
    MergeFieldKind::Rich,
    MergeFieldKind::List,
    MergeFieldKind::Tree,
];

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

impl Stored for MergeFieldKind {
    fn write(&self, record: Record) -> Record {
        record.int(kind_tag(*self))
    }

    fn read(values: &mut Values<'_>) -> Result<Self, StorageError> {
        let tag = values.int()?;
        KINDS
            .into_iter()
            .find(|&kind| kind_tag(kind) == tag)
            .ok_or_else(|| corrupt("merge field kind"))
    }
}

impl Stored for MergeFieldDef {
    fn write(&self, record: Record) -> Record {
        let record = self
            .kind
            .write(record.text(&self.field))
            .flag(self.optional);
        self.shape
            .write(self.member.write(self.validator.write(record)))
    }

    fn read(values: &mut Values<'_>) -> Result<Self, StorageError> {
        Ok(Self {
            field: values.text()?,
            kind: MergeFieldKind::read(values)?,
            optional: values.flag()?,
            validator: Option::read(values)?,
            member: Option::read(values)?,
            shape: Option::read(values)?,
        })
    }
}

impl Stored for TableDef {
    fn write(&self, record: Record) -> Record {
        let record = record
            .text(&self.name)
            .flag(self.placement == TablePlacement::Device);
        let record = self
            .merge_fields
            .write(record)
            .opt_text(self.document.as_deref());
        let record = self.search_indexes.write(self.indexes.write(record));
        let record = self.vector_indexes.write(record);
        self.staged_vectors
            .write(record)
            .opt_text(self.scope.as_deref())
    }

    fn read(values: &mut Values<'_>) -> Result<Self, StorageError> {
        Ok(Self {
            name: values.text()?,
            placement: [TablePlacement::Replicated, TablePlacement::Device]
                [usize::from(values.flag()?)],
            merge_fields: Vec::read(values)?,
            document: values.opt_text()?,
            indexes: Vec::read(values)?,
            search_indexes: Vec::read(values)?,
            vector_indexes: Vec::read(values)?,
            staged_vectors: Vec::read(values)?,
            scope: values.opt_text()?,
        })
    }
}

impl StoreSchema {
    #[must_use]
    pub(crate) fn encode(&self) -> Vec<u8> {
        self.tables
            .write(Record::default().text(&self.hash))
            .into_bytes()
    }

    pub(crate) fn read(bytes: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(bytes);
        let schema = Self {
            hash: values.text()?,
            tables: Vec::read(&mut values)?,
        };
        values.end()?;
        if schema.encode() != bytes {
            return Err(corrupt("canonical stored schema"));
        }
        Ok(schema)
    }
}
