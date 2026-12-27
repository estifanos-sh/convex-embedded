//! docs/spec/runtime/schema.yaml, Stored

use std::sync::Arc;

use rustc_hash::{FxHashMap, FxHashSet};
use value::{Limits, Validator, Value};

use super::{CommitOptions, CommitSource, Ident};
use crate::StorageError;
use crate::keyspace::documents::Layout;
use crate::walk::Walk;

/// docs/spec/runtime/schema.yaml, Reserved
pub(crate) const EMBEDDED: &str = "embedded";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexDef {
    pub name: String,
    pub fields: Vec<String>,
}

/// docs/spec/search/vector.yaml, Defined
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VectorIndexDef {
    pub name: String,
    pub field: String,
    pub dimensions: usize,
    pub filters: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct TableDef {
    pub name: String,
    pub placement: TablePlacement,
    pub merge_fields: Vec<MergeFieldDef>,
    // docs/spec/storage/layout.md, SchemaMeta
    pub document: Option<String>,
    pub indexes: Vec<IndexDef>,
    pub search_indexes: Vec<IndexDef>,
    pub vector_indexes: Vec<VectorIndexDef>,
    /// docs/spec/runtime/schema.yaml, Stored
    pub staged_vectors: Vec<String>,
    /// docs/spec/mutations/revisions.yaml, Scope
    pub scope: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TablePlacement {
    Replicated,
    Device,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MergeFieldDef {
    pub field: String,
    pub kind: MergeFieldKind,
    /// docs/spec/fields/disclosure.yaml, Absent
    pub optional: bool,
    pub validator: Option<value::Encoded>,
    pub shape: Option<value::Encoded>,
    pub member: Option<value::Encoded>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergeFieldKind {
    Count,
    Set,
    Object,
    Text,
    Rich,
    List,
    Tree,
}

#[derive(Debug, Clone, Default)]
pub struct StoreSchema {
    pub hash: String,
    pub tables: Vec<Arc<TableDef>>,
}

impl StoreSchema {
    pub(crate) fn decode(schema: &Self) -> Result<&Self, StorageError> {
        if schema.hash.len() != 64 || !schema.hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(unsatisfiable(
                "store schema hash must be a 64-character hexadecimal SHA-256 digest".to_owned(),
            ));
        }
        let mut tables = FxHashSet::default();
        for table in &schema.tables {
            Ident::decode(&table.name)?;
            if !tables.insert(table.name.as_str()) {
                return Err(unsatisfiable(format!(
                    "duplicate table definition {}",
                    table.name
                )));
            }
            table.decode_layout()?;
        }
        Ok(schema)
    }

    /// docs/spec/storage/migration.md, Widened
    pub(crate) fn widens(&self, earlier: &Self, refused: bool) -> Result<bool, StorageError> {
        if self.tables.len() != earlier.tables.len() {
            return Ok(false);
        }
        let held: FxHashMap<&str, &TableDef> = (earlier.tables.iter())
            .map(|table| (table.name.as_str(), &**table))
            .collect();
        for table in &self.tables {
            let Some(before) = held.get(table.name.as_str()) else {
                return Ok(false);
            };
            if !table.widens(before, refused)? {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

impl TableDef {
    /// docs/spec/runtime/schema.yaml, Reserved
    pub fn validator(&self) -> Result<Option<Value>, StorageError> {
        let mut document = self
            .document
            .as_deref()
            .map(Value::parse)
            .transpose()
            .map_err(|error| StorageError::corrupt("a table's validator", error))?;
        if self.placement == TablePlacement::Replicated
            && let Some(Value::Object(fields)) = document
                .as_mut()
                .and_then(|document| document.get_mut("value"))
        {
            fields.remove(EMBEDDED);
        }
        Ok(document)
    }

    /// docs/spec/storage/migration.md, Widened
    fn widens(&self, earlier: &Self, refused: bool) -> Result<bool, StorageError> {
        let kept = self.placement == earlier.placement
            && self.merge_fields == earlier.merge_fields
            && self.indexes == earlier.indexes
            && self.search_indexes == earlier.search_indexes
            && self.vector_indexes == earlier.vector_indexes
            && self.staged_vectors == earlier.staged_vectors
            && self.scope == earlier.scope;
        if !kept || self.document == earlier.document {
            return Ok(kept);
        }
        // docs/spec/storage/outbox.md, Restored
        if self.placement == TablePlacement::Device && refused {
            return Ok(false);
        }
        let (document, held) = (self.validator()?, earlier.validator()?);
        // docs/spec/storage/migration.md, Widened
        let walk = |document: Option<&Value>| document.and_then(|held| Walk::compile(held, None));
        if walk(document.as_ref()) != walk(held.as_ref())
            || !Layout::new(self, document.as_ref()).reads_as(&Layout::new(earlier, held.as_ref()))
        {
            return Ok(false);
        }
        let compiled = |document: Value| Validator::compile(&document, &[]);
        Ok(document
            .is_none_or(|target| held.is_some_and(|held| compiled(target).covers(&compiled(held)))))
    }

    fn decode_layout(&self) -> Result<(), StorageError> {
        // docs/spec/principles.yaml, Typed
        if let Some(document) = self.document.as_deref() {
            Value::parse(document).map_err(|error| unparsed(&error))?;
        }
        let mut merge_fields = FxHashSet::default();
        for MergeFieldDef { field, .. } in &self.merge_fields {
            if field.is_empty() || field.contains('.') || !merge_fields.insert(field.as_str()) {
                return Err(self.invalid("invalid or duplicate merge field definition", field));
            }
        }
        if self.placement == TablePlacement::Device && !self.merge_fields.is_empty() {
            return Err(unsatisfiable(format!(
                "device table {} cannot declare replicated merge fields",
                self.name
            )));
        }
        let mut indexes = FxHashSet::default();
        for index in &self.indexes {
            Ident::decode(&index.name)?;
            if !indexes.insert(index.name.as_str()) {
                return Err(self.invalid("duplicate index definition", &index.name));
            }
            if index.fields.is_empty() {
                return Err(unsatisfiable(format!(
                    "index {}.{} has no fields",
                    self.name, index.name
                )));
            }
            if index.name == "by_id" && !index.built_in() {
                return Err(unsatisfiable(format!(
                    "index {}.by_id must target only _id",
                    self.name
                )));
            }
        }
        for index in &self.search_indexes {
            Ident::decode(&index.name)?;
            if !indexes.insert(index.name.as_str())
                || index.fields.is_empty()
                || index.fields.iter().any(String::is_empty)
            {
                return Err(
                    self.invalid("invalid or duplicate search index definition", &index.name)
                );
            }
        }
        // docs/spec/search/vector.yaml, Defined
        let dimensions = Limits::VECTOR_DIMENSIONS_MIN..=Limits::VECTOR_DIMENSIONS_MAX;
        for index in &self.vector_indexes {
            Ident::decode(&index.name)?;
            if !indexes.insert(index.name.as_str())
                || index.field.is_empty()
                || !dimensions.contains(&index.dimensions)
                || index.filters.len() > Limits::VECTOR_FILTER_FIELDS
                || index.filters.iter().any(String::is_empty)
            {
                return Err(
                    self.invalid("invalid or duplicate vector index definition", &index.name)
                );
            }
        }
        Ok(())
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn invalid(&self, what: &str, name: &str) -> StorageError {
        unsatisfiable(format!("{what} {}.{name}", self.name))
    }

    /// docs/spec/runtime/schema.yaml, Stored
    pub(crate) fn slots(&self) -> Vec<&str> {
        let mut slots = Vec::new();
        for field in self.indexes.iter().flat_map(|index| &index.fields) {
            if !matches!(field.as_str(), "_id" | "_creationTime")
                && !slots.contains(&field.as_str())
            {
                slots.push(field.as_str());
            }
        }
        slots
    }

    pub(crate) fn commit_source<'a>(
        &self,
        options: &'a CommitOptions,
    ) -> Result<&'a CommitOptions, StorageError> {
        let device = self.placement == TablePlacement::Device;
        if device != (options.source == CommitSource::Device) {
            return Err(unsatisfiable(format!(
                "{:?} commit cannot write {:?} table {}",
                options.source, self.placement, self.name
            )));
        }
        Ok(options)
    }
}

impl IndexDef {
    pub(crate) fn built_in(&self) -> bool {
        self.name == "by_id" && matches!(self.fields.as_slice(), [id] if id == "_id")
    }

    /// docs/spec/storage/layout.md, Documents
    pub(crate) fn physical(&self) -> Vec<&str> {
        let mut out = self.fields.iter().map(String::as_str).collect::<Vec<_>>();
        for field in ["_creationTime", "_id"] {
            if !out.contains(&field) {
                out.push(field);
            }
        }
        out
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unsatisfiable(message: String) -> StorageError {
    StorageError::Unsatisfiable(message)
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unparsed(error: &str) -> StorageError {
    StorageError::InvalidArgument(format!(
        "Invalid JSON in a table's document validator: {error}"
    ))
}
