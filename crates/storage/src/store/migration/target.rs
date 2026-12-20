use std::cell::OnceCell;
use std::convert::Infallible;

use rustc_hash::FxHashMap;
use value::{Reader, Validator, Value};

use crate::keyspace::bootstrap::CANDIDATE_CHECK_CURSOR_KEY;
use crate::keyspace::record::{Record, Values};
use crate::objects::Objects;
use crate::store::{
    Arc, ColValue, MigrationStep, ReadSpec, StorageError, StoreSchema, TableDef, TablePlacement,
    Txn,
};
use crate::types::push::{Image, Push};
use crate::types::{MergeFieldKind, Order};

const CHECK_PAGE: usize = 512;

pub struct Target {
    schema: StoreSchema,
    tables: OnceCell<FxHashMap<String, Table>>,
}

struct Table {
    def: Arc<TableDef>,
    wire: Option<Validator>,
    whole: Option<Validator>,
}

#[derive(Default)]
pub(in crate::store) struct Check {
    pub(in crate::store) table: usize,
    pub(in crate::store) after: Option<Vec<ColValue>>,
}

impl Check {
    pub(in crate::store) fn encode(&self) -> Vec<u8> {
        let after = self.after.as_deref().unwrap_or_default();
        let mut record = Record::default()
            .int(i64::try_from(self.table).unwrap_or(i64::MAX))
            .flag(self.after.is_some())
            .int(i64::try_from(after.len()).unwrap_or(i64::MAX));
        for column in after {
            record = record.bytes(&column.encode_key());
        }
        record.into_bytes()
    }

    fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(bytes);
        let table = usize::try_from(values.int()?).map_err(|_| cursor_corrupt())?;
        let resumes = values.flag()?;
        let columns = usize::try_from(values.int()?).map_err(|_| cursor_corrupt())?;
        let mut after = Vec::new();
        for _ in 0..columns {
            after.push(ColValue::decode_key(values.bytes()?).ok_or_else(cursor_corrupt)?);
        }
        values.end()?;
        Ok(Self {
            table,
            after: resumes.then_some(after),
        })
    }
}

impl Target {
    pub fn new(schema: StoreSchema) -> Result<Self, StorageError> {
        StoreSchema::decode(&schema)?;
        Ok(Self {
            schema,
            tables: OnceCell::new(),
        })
    }

    fn tables(&self) -> Result<&FxHashMap<String, Table>, StorageError> {
        if let Some(tables) = self.tables.get() {
            return Ok(tables);
        }
        let mut tables = FxHashMap::default();
        for def in &self.schema.tables {
            let document = def.validator()?;
            let absent: Vec<&str> = def
                .merge_fields
                .iter()
                .map(|field| field.field.as_str())
                .collect();
            tables.insert(
                def.name.clone(),
                Table {
                    def: Arc::clone(def),
                    wire: document
                        .as_ref()
                        .map(|document| Validator::compile(document, &absent)),
                    whole: document
                        .as_ref()
                        .map(|document| Validator::compile(document, &[])),
                },
            );
        }
        Ok(self.tables.get_or_init(|| tables))
    }

    #[must_use]
    pub const fn schema(&self) -> &StoreSchema {
        &self.schema
    }

    pub(crate) fn admits(
        &self,
        push: &Push,
        numbers: &dyn Fn(&str) -> Option<u32>,
    ) -> Result<bool, StorageError> {
        let tables = self.tables()?;
        let replicated = |name: &str| {
            tables
                .get(name)
                .filter(|table| table.def.placement == TablePlacement::Replicated)
        };
        for image in &push.after_images {
            match image {
                Image::Deleted { table, .. } => {
                    if replicated(table).is_none() {
                        return Ok(false);
                    }
                }
                Image::Value { table, value, .. } => {
                    let Some(held) = replicated(table) else {
                        return Ok(false);
                    };
                    if held.wire.as_ref().is_some_and(|wire| {
                        matches!(
                            wire.refusal(value, &held.def.name, &|table| {
                                Ok::<_, Infallible>(numbers(table))
                            }),
                            Ok(Some(_))
                        )
                    }) {
                        return Ok(false);
                    }
                }
            }
        }
        Ok(push
            .revision_checkpoints
            .iter()
            .map(|checkpoint| &checkpoint.table)
            .chain(push.inserts.iter().map(|insert| &insert.table))
            .chain(push.fields.iter().map(|row| &row.table))
            .all(|table| replicated(table).is_some()))
    }
}

impl Txn<'_> {
    pub(crate) fn migration_check_page(
        &self,
        target: &Target,
        generation: i64,
    ) -> Result<MigrationStep, StorageError> {
        let mut at = self
            .bootstrap_read(CANDIDATE_CHECK_CURSOR_KEY)?
            .map(|bytes| Check::decode(&bytes))
            .transpose()?
            .unwrap_or_default();
        let Some(def) = target.schema.tables.get(at.table) else {
            return Ok(MigrationStep {
                done: true,
                records: 0,
            });
        };
        let Some(table) = target.tables()?.get(&def.name) else {
            return Err(held(&def.name));
        };
        let spec = ReadSpec {
            table: def.name.clone(),
            index: None,
            bounds: None,
            order: Order::Asc,
            page_size: Some(CHECK_PAGE),
            resume_after_key: at.after.take(),
        };
        let mut rows = Objects::default();
        let (_, next) = self.scan_page(&spec, &mut rows)?;
        let records = rows.len();
        if let Some(whole) = &table.whole {
            for document in rows.iter() {
                let mut row = match Value::read(&mut Reader::new(document.bytes)) {
                    Ok(Value::Object(row)) => row,
                    Ok(_) => return Err(held(&def.name)),
                    Err(refusal) => {
                        return Err(StorageError::unread("a stored document", &refusal));
                    }
                };
                let id = row.remove("_id");
                row.remove("_creationTime");
                let numbers = self.numbers();
                if let Ok(Some(detail)) = whole.refusal(&Value::Object(row), &def.name, &|table| {
                    Ok::<_, Infallible>(numbers(table))
                }) {
                    let id = match id {
                        Some(Value::String(id)) => id,
                        _ => String::new(),
                    };
                    return Err(rejected(def, &id, generation, &detail));
                }
            }
        }
        match next {
            Some(after) => at.after = Some(after),
            None => at.table += 1,
        }
        self.atomic(|| self.write_bootstrap(CANDIDATE_CHECK_CURSOR_KEY, &at.encode()))?;
        Ok(MigrationStep {
            done: at.table >= target.schema.tables.len(),
            records,
        })
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn cursor_corrupt() -> StorageError {
    StorageError::IncompatibleStore(
        "candidate check cursor is corrupt; the active store was preserved".to_owned(),
    )
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn held(what: &str) -> StorageError {
    StorageError::Invariant(format!("a migration target's validator: {what}"))
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn rejected(table: &TableDef, id: &str, generation: i64, detail: &str) -> StorageError {
    let mut quoted = String::new();
    crate::json::write_text(id, &mut quoted);
    StorageError::Rejected(format!(
        "Candidate migration generation {generation} rejected {} row {quoted}: {detail}. {}; the active generation was preserved.",
        table.name,
        remedy(table, detail)
    ))
}

fn remedy(table: &TableDef, detail: &str) -> String {
    let replicated = table.placement == TablePlacement::Replicated;
    let merge = table
        .merge_fields
        .iter()
        .filter(|_| replicated)
        .find(|field| {
            let path = format!("{}.{}", table.name, field.field);
            detail
                .strip_prefix(path.as_str())
                .is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', '.']))
        });
    let name = &table.name;
    if let Some(merge) = merge {
        let kind = match merge.kind {
            MergeFieldKind::Count => "count",
            MergeFieldKind::Set => "set",
            MergeFieldKind::Object => "object",
            MergeFieldKind::List => "list",
            MergeFieldKind::Tree => "tree",
            MergeFieldKind::Text => "text",
            MergeFieldKind::Rich => "rich text",
        };
        return format!(
            "{name}.{} is declared a collaborative {kind} field by the target schema, and rows written before that declaration carry no value the candidate can hydrate into it. Declare it optional so those rows stay valid, or declare it as a plain field in this release and promote it to a collaborative field in a later release, once every row carries a value",
            merge.field
        );
    }
    let writer = if replicated {
        "mutation or migration"
    } else {
        "local mutation"
    };
    format!("Fix the {writer} that writes {name} so every hydrated row satisfies the target schema")
}
