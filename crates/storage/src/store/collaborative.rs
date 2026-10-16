//! A replicated mutation's collaborative writes, authored in the transaction that commits its rows
//! and queues its push, and its rows' collaborative fields rendered from the device's field store
//! (`crate::fields`).

use std::collections::BTreeMap;

use sequence::{Kind, Writer};
use value::{Domain, Hasher, Hex, Value};

use super::{FieldAt, Txn};
use crate::error::StorageError;
use crate::fields::{Field, Held, Meta};
use crate::keyspace::fields::Place;
use crate::types::{FieldWrite, RowKey};

#[cold]
#[inline(never)]
fn pending(table: &str, row: &str, field: &str) -> StorageError {
    StorageError::FieldPending(format!("{table}.{field} of {row}"))
}

/// `fieldRef`: `H(field-lineage-key, 0x00 ‖ lp(lp(table) ‖ lp(lineage) ‖ lp(field)))`, in hex,
/// as the deployment names the field (`component/sequenced/lineage.ts`). A row this replica
/// inserts is its own lineage.
fn reference(table: &str, lineage: &str, field: &str) -> String {
    let mut body = Vec::new();
    for part in [table, lineage, field] {
        let length = u32::try_from(part.len()).unwrap_or(u32::MAX);
        body.extend_from_slice(&length.to_be_bytes());
        body.extend_from_slice(part.as_bytes());
    }
    let mut hasher = Hasher::new(Domain::FIELD_LINEAGE_KEY);
    hasher.fixed(&[0]).bytes(&body);
    Hex::encode(&hasher.finish())
}

impl Txn<'_> {
    /// The writer this partition's records are named by, bound from its replica id the first time
    /// the partition authors: no deployment needs to be known for it.
    fn fields_writer(&self) -> Result<(), StorageError> {
        if self.fields_replica()?.writer.is_some() {
            return Ok(());
        }
        let replica = Hex::encode(&self.replica_id()?);
        self.fields_bind(Writer::replica(&replica))
    }

    /// The record of the pushed mutation `mutation`: each row it inserted holds its collaborative
    /// fields empty from seq 0, and every value it wrote is diffed against its field's overlay.
    /// Answers the place of each field the record writes, those whose value authored edits.
    pub(super) fn fields_commit(
        &self,
        mutation: &str,
        fresh: &[RowKey],
        writes: &[FieldWrite],
    ) -> Result<Vec<super::fields::Owned>, StorageError> {
        self.fields_writer()?;
        let kinds = writes
            .iter()
            .map(|write| self.fields_kind(&write.row.table, &write.field))
            .collect::<Result<Vec<Kind>, _>>()?;
        let names = writes
            .iter()
            .map(|write| {
                if fresh.contains(&write.row) {
                    reference(&write.row.table, &write.row.document_id, &write.field)
                } else {
                    String::new()
                }
            })
            .collect::<Vec<_>>();
        let fields = writes
            .iter()
            .zip(&kinds)
            .zip(&names)
            .map(|((write, kind), name)| {
                Field::new(
                    FieldAt::new(&write.row.table, &write.row.document_id, &write.field),
                    name.as_bytes(),
                    kind,
                )
            })
            .collect::<Vec<_>>();
        for (field, name) in fields.iter().zip(&names) {
            if !name.is_empty() {
                self.fields_create(field)?;
            }
        }
        let written = fields
            .into_iter()
            .zip(writes)
            .map(|(field, write)| (field, write.value.clone()))
            .collect::<Vec<(Field<'_>, Value)>>();
        let counter = self.fields_replica()?.next;
        let (_, places) = self.fields_author(counter, mutation, &written)?;
        Ok(places)
    }

    /// The meta of the field at `table`, `row`, `field`, as the transaction stands.
    fn fields_meta(
        &self,
        table: &str,
        row: &str,
        field: &str,
    ) -> Result<Option<Meta>, StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            let prefix = keys.field_prefix(Place {
                identity: &identity,
                table,
                row,
                field,
            })?;
            keys.read(&prefix.meta)?
                .map(|bytes| {
                    Meta::decode(&bytes).map_err(|refusal| StorageError::Decode {
                        expected: "a field's meta",
                        index: 0,
                        got: refusal.to_string(),
                    })
                })
                .transpose()
        })
    }

    /// The seq each collaborative field of the rows `reads` names, and each field `writes`
    /// writes, stands at, by `fieldRef`: the bases the push's run reads its fields at, each with
    /// the lowest pin of the field's pending records, since the deployment's `B` at that seq folds
    /// them from where each stood. A field of a row this commit inserts has none, since the
    /// deployment starts it.
    pub(super) fn fields_bases(
        &self,
        reads: &[crate::push::Read],
        fresh: &[RowKey],
        writes: &[FieldWrite],
    ) -> Result<Vec<crate::push::Base>, StorageError> {
        let mut places = Vec::new();
        for read in reads {
            for field in &self.store().def(&read.table)?.merge_fields {
                places.push((read.table.clone(), read.row_id.clone(), field.field.clone()));
            }
        }
        places.extend(writes.iter().map(|write| {
            (
                write.row.table.clone(),
                write.row.document_id.clone(),
                write.field.clone(),
            )
        }));
        let mut bases = BTreeMap::new();
        for (table, row, field) in places {
            if fresh
                .iter()
                .any(|fresh| fresh.table == table && fresh.document_id == row)
            {
                continue;
            }
            if let Some(meta) = self.fields_meta(&table, &row, &field)? {
                let floor = self
                    .fields_pin_at((&table, &row, &field))?
                    .map_or(meta.seq, |pin| pin.min(meta.seq));
                bases.insert(
                    String::from_utf8_lossy(&meta.name).into_owned(),
                    (
                        i64::try_from(meta.seq).unwrap_or(i64::MAX),
                        i64::try_from(floor).unwrap_or(i64::MAX),
                    ),
                );
            }
        }
        Ok(bases
            .into_iter()
            .map(|(reference, (seq, floor))| crate::push::Base {
                r#ref: reference,
                seq,
                floor,
            })
            .collect())
    }

    /// Whether the device holds the field at all: a row's optional collaborative field it holds
    /// none of is absent from the row.
    pub(super) fn fields_held(
        &self,
        table: &str,
        row: &str,
        field: &str,
    ) -> Result<bool, StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            let meta = keys.place(
                crate::keyspace::table::Table::FieldMeta,
                Place {
                    identity: &identity,
                    table,
                    row,
                    field,
                },
            )?;
            let mut found = false;
            keys.read_with(meta.as_bytes(), &mut |_| found = true)?;
            Ok(found)
        })
    }

    /// Whether the store holds a meta for each of `fields` of each row `rows` names, row by row.
    pub(super) fn fields_held_many(
        &self,
        table: &str,
        rows: &[String],
        fields: &[String],
    ) -> Result<Vec<bool>, StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.field_metas_held(&identity, table, rows, fields))
    }

    /// A collaborative field of a stored row as the device holds it: `FieldPending` when no page
    /// discloses it, or the device has not reached what its page disclosed. A pinned read takes
    /// the resident field only when its meta is the one the pinned version holds, since the
    /// residents stand at the store's newest commit, which a store job may be moving as it reads;
    /// otherwise it opens the field from the version it reads and keeps nothing.
    pub(super) fn fields_render(
        &self,
        table: &str,
        row: &str,
        field: &str,
    ) -> Result<Value, StorageError> {
        if !self.pinned() {
            let kind = self.fields_kind(table, field)?;
            return self.fields_read(&Field::new(FieldAt::new(table, row, field), &[], &kind));
        }
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            let place = Place {
                identity: &identity,
                table,
                row,
                field,
            };
            // A resident field answers from its meta alone; only a field opened from the version
            // read needs the prefixes of its other records.
            let bytes = keys
                .read(
                    keys.place(crate::keyspace::table::Table::FieldMeta, place)?
                        .as_bytes(),
                )?
                .ok_or_else(|| pending(table, row, field))?;
            let resident = (
                std::sync::Arc::clone(&identity),
                table.to_owned(),
                row.to_owned(),
                field.to_owned(),
            );
            if let Some(held) = self.store().fields.lock().get(&resident) {
                if held.meta().encode() == bytes {
                    return if held.meta().ready {
                        held.overlay()
                    } else {
                        Err(pending(table, row, field))
                    };
                }
            }
            let meta = Meta::decode(&bytes)
                .map_err(|refusal| StorageError::Decode {
                    expected: "a field's meta",
                    index: 0,
                    got: refusal.to_string(),
                })
                .map(Some)?
                .filter(|meta| meta.ready)
                .ok_or_else(|| pending(table, row, field))?;
            let writer = keys.field_replica_read(&identity)?.writer;
            Held::open(keys, &keys.field_prefix(place)?, meta, writer)?.overlay()
        })
    }
}
