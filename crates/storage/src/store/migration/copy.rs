use std::ops::{Bound, ControlFlow};
use std::sync::Arc;

use rustc_hash::FxHashMap;

use super::step::{At, Ran};
use crate::keyspace::Keys;
use crate::keyspace::counts::Count;
use crate::keyspace::documents::read_id;
use crate::keyspace::key::{Fields, Key};
use crate::keyspace::names::Kind;
use crate::keyspace::record::{Record, Values};
use crate::keyspace::table::Table;
use crate::store::{
    IDENTITY_STATE_META, OriginCursor, REVISIONS, StorageError, TableDef, TablePlacement, Txn,
};
use crate::types::Origin;

/// docs/spec/storage/migration.md, Carried
type Replicated = FxHashMap<String, Arc<TableDef>>;

#[derive(Debug, Default)]
pub(in crate::store) struct ReplicaCursor {
    pub(in crate::store) identity_key: String,
}

impl ReplicaCursor {
    pub(in crate::store) fn encode(&self) -> Vec<u8> {
        Record::default().text(&self.identity_key).into_bytes()
    }

    fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(bytes);
        values
            .text()
            .and_then(|identity_key| values.end().map(|()| Self { identity_key }))
            .map_err(|error| {
                StorageError::IncompatibleStore(format!(
                    "candidate replica copy cursor is invalid: {error}"
                ))
            })
    }
}

fn held_after(bytes: &[u8]) -> Result<(String, String), StorageError> {
    let mut values = Values::new(bytes);
    let after = (values.text()?, values.text()?);
    values.end()?;
    Ok(after)
}

fn origin_after(bytes: &[u8]) -> Result<OriginCursor, StorageError> {
    OriginCursor::decode(bytes).map_err(|error| {
        StorageError::IncompatibleStore(format!("candidate copy cursor is corrupt: {error}"))
    })
}

impl Txn<'_> {
    pub(super) fn copy_replicas(&self, unit: &At<'_>) -> Result<Ran, StorageError> {
        let after = unit.cursor.map(ReplicaCursor::decode).transpose()?;
        let after = after.unwrap_or_default();
        let page = self
            .driver
            .keys(&mut |keys| keys.replicas_after(&after.identity_key, lsm::STEP))?;
        self.under(unit.generation, &mut || {
            for (identity_key, replica) in &page {
                self.write_replica_for_identity(identity_key, replica)?;
            }
            Ok(())
        })?;
        Ok(Ran {
            cursor: page.last().map(|(identity_key, _)| {
                ReplicaCursor {
                    identity_key: identity_key.clone(),
                }
                .encode()
            }),
            records: page.len(),
        })
    }

    pub(super) fn copy_tables(&self, unit: &At<'_>) -> Result<Ran, StorageError> {
        let after = unit.cursor.and_then(<[u8]>::split_first);
        let replicated = self.candidate_replicated(unit.generation)?;
        let first = after.map_or_default(|(at, _)| *at);
        let (copied, next) = self.driver.keys(&mut |keys| {
            let keys: &Keys<'_> = keys;
            let (mut copied, mut bytes) = (Vec::new(), 0);
            for (at, table) in (0u8..).zip(Table::CARRIED).skip(usize::from(first)) {
                let from = Keys::table_at(table, unit.source).into_bytes();
                let to = Keys::table_at(table, unit.generation).into_bytes();
                let end = Key::past(&from);
                let lower = after
                    .filter(|(resumed, _)| **resumed == at)
                    .map_or(Bound::Included(from.as_slice()), |(_, key)| {
                        Bound::Excluded(key)
                    });
                let mut full = None;
                keys.visit_read(
                    (lower, Bound::Excluded(end.as_slice())),
                    &mut |key, value| {
                        let rest = key.get(from.len()..).unwrap_or_default();
                        if carried(keys, &replicated, table, rest)? {
                            bytes += key.len() + value.len();
                            copied.push(([&to[..], rest].concat(), value.to_vec()));
                        }
                        Ok(if bytes < lsm::STEP {
                            ControlFlow::Continue(())
                        } else {
                            full = Some(key.to_vec());
                            ControlFlow::Break(())
                        })
                    },
                )?;
                if let Some(last) = full {
                    return Ok((copied, Some((at, last))));
                }
            }
            Ok((copied, None))
        })?;
        let records = copied.len();
        let mut copied = copied.into_iter();
        self.driver.keys(&mut |keys| {
            for (key, value) in &mut copied {
                keys.write(key, value);
            }
            Ok(())
        })?;
        Ok(Ran {
            cursor: next.map(|(at, last)| [&[at][..], &last].concat()),
            records,
        })
    }

    pub(super) fn copy_holds(&self, unit: &At<'_>) -> Result<Ran, StorageError> {
        let after = unit.cursor.map(held_after).transpose()?;
        let after = after
            .as_ref()
            .map(|(identity, storage_id)| (identity.as_str(), storage_id.as_str()));
        let page = self
            .driver
            .keys(&mut |keys| keys.holds_page(unit.source, None, after, lsm::STEP))?;
        for (identity, storage_id) in &page {
            let held = self
                .driver
                .keys(&mut |keys| keys.hold_read(unit.source, identity, storage_id))?;
            if let Some(sha256) = held {
                self.file_hold(unit.generation, identity, storage_id, &sha256)?;
            }
        }
        Ok(Ran {
            cursor: page.last().map(|(identity, storage_id)| {
                Record::default()
                    .text(identity)
                    .text(storage_id)
                    .into_bytes()
            }),
            records: page.len(),
        })
    }

    pub(super) fn copy_origins(&self, unit: &At<'_>) -> Result<Ran, StorageError> {
        let after = unit.cursor.map(origin_after).transpose()?;
        let after = after.unwrap_or_default();
        let page = self.driver.keys(&mut |keys| {
            keys.origin_page(
                unit.source,
                (&after.identity_key, after.kind, &after.record_key),
                usize::MAX,
                lsm::STEP,
            )
        })?;
        for record in &page {
            Origin::decode(record.kind, &record.payload)?;
            self.origin_record_write(unit.generation, record)?;
        }
        Ok(Ran {
            cursor: page.last().map(|record| record.cursor().encode()),
            records: page.len(),
        })
    }

    fn candidate_replicated(&self, generation: i64) -> Result<Replicated, StorageError> {
        let schema = self
            .under(generation, &mut || self.stored_schema_manifest())?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "the candidate generation has no stored schema manifest".to_owned(),
                )
            })?;
        Ok(schema
            .tables
            .into_iter()
            .filter(|table| table.placement == TablePlacement::Replicated)
            .map(|table| (table.name.clone(), table))
            .collect())
    }
}

/// docs/spec/storage/migration.md, Policy, Carried
fn carried(
    keys: &Keys<'_>,
    replicated: &Replicated,
    table: Table,
    rest: &[u8],
) -> Result<bool, StorageError> {
    let mut fields = Fields::new(rest, 0);
    Ok(match table {
        Table::Counts => {
            fields.ordinal()?;
            let name = fields.text()?;
            [Count::Uploads, Count::Stood, Count::Envelopes]
                .iter()
                .any(|count| count.name() == name)
        }
        Table::Meta => {
            fields.ordinal()?;
            fields.text()? == IDENTITY_STATE_META
        }
        Table::DirtyHeads | Table::PendingByDoc | Table::Copies | Table::Uncarried => {
            fields.ordinal()?;
            let name = keys.table_of(&mut fields)?;
            replicated.contains_key(&name) || name == REVISIONS && table == Table::DirtyHeads
        }
        Table::FieldHeld
        | Table::FieldHeldDocs
        | Table::FieldHeldRecords
        | Table::FieldReplaced => {
            fields.ordinal()?;
            let name = keys.table_of(&mut fields)?;
            read_id(&mut fields, &name)?;
            let field = keys.named(Kind::Field, fields.ordinal()?)?;
            replicated
                .get(&name)
                .is_some_and(|def| def.merge_fields.iter().any(|merge| merge.field == field))
        }
        _ => true,
    })
}
