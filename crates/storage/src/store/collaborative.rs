//! A replicated mutation's collaborative writes, authored in the transaction that commits its rows
//! and queues its push, and its rows' collaborative fields rendered from the device's field store
//! (`crate::fields`).

use sequence::{Kind, Writer};
use value::{Domain, Hasher, Hex, Value};

use super::{FieldAt, Txn};
use crate::error::StorageError;
use crate::fields::{Field, Held, Meta};
use crate::keyspace::merge::Place;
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
    /// The writer this partition's records are named by, bound from the deployment's origin the
    /// first time the partition authors.
    pub(super) fn fields_writer(&self) -> Result<(), StorageError> {
        if self.fields_replica()?.writer.is_some() {
            return Ok(());
        }
        let origin = self.store().origin.lock().clone().ok_or_else(|| {
            StorageError::Unsatisfiable(
                "a collaborative write before the store learned its deployment".to_owned(),
            )
        })?;
        let replica = Hex::encode(&self.replica_id()?);
        self.fields_bind(Writer::replica(&origin, &replica))
    }

    /// The record of the pushed mutation `mutation`: each row it inserted holds its collaborative
    /// fields empty from seq 0, and every value it wrote is diffed against its field's overlay.
    pub(super) fn fields_commit(
        &self,
        mutation: &str,
        fresh: &[RowKey],
        writes: &[FieldWrite],
    ) -> Result<(), StorageError> {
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
        self.fields_author(counter, mutation, &written)?;
        Ok(())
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
            let prefix = keys.field_prefix(Place {
                identity: &identity,
                table,
                row,
                field,
            })?;
            Ok(keys.read(&prefix.meta)?.is_some())
        })
    }

    /// A collaborative field of a stored row as the device holds it: `FieldPending` when no page
    /// discloses it, or the device has not reached what its page disclosed. A pinned read opens
    /// the field from the version it reads and keeps nothing, since the resident fields stand
    /// at the store's newest commit, which a store job may be moving as it reads.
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
            let prefix = keys.field_prefix(Place {
                identity: &identity,
                table,
                row,
                field,
            })?;
            let meta = keys
                .read(&prefix.meta)?
                .map(|bytes| {
                    Meta::decode(&bytes).map_err(|refusal| StorageError::Decode {
                        expected: "a field's meta",
                        index: 0,
                        got: refusal.to_string(),
                    })
                })
                .transpose()?
                .filter(|meta| meta.ready)
                .ok_or_else(|| pending(table, row, field))?;
            let writer = keys.field_replica_read(&identity)?.writer;
            Ok(Held::open(keys, &prefix, meta, writer)?.overlay())
        })
    }
}
