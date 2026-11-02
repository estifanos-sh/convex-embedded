//! A replicated mutation's collaborative writes, authored in the transaction that commits its rows
//! and queues its push, and its rows' collaborative fields rendered from the device's field store
//! (`crate::fields`).

use std::collections::{BTreeMap, BTreeSet};

use sequence::{Capability, Kind, Writer};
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
#[must_use]
pub fn reference(table: &str, lineage: &str, field: &str) -> String {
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
    /// fields empty from seq 0, as does an absent field it writes a value of
    /// (docs/spec/fields/disclosure.yaml, Absent), and every value it wrote is diffed against its
    /// field's overlay.
    /// Answers the place of each field the record writes, those whose value authored edits.
    pub(super) fn fields_commit(
        &self,
        mutation: &str,
        fresh: &[RowKey],
        writes: Vec<FieldWrite>,
    ) -> Result<Vec<super::fields::Owned>, StorageError> {
        self.fields_writer()?;
        let (writes, values): (Vec<(RowKey, String)>, Vec<Value>) = writes
            .into_iter()
            .map(|write| ((write.row, write.field), write.value))
            .unzip();
        let kinds = writes
            .iter()
            .map(|(row, field)| self.fields_kind(&row.table, field))
            .collect::<Result<Vec<Kind>, _>>()?;
        let fresh: super::FxHashSet<&RowKey> = fresh.iter().collect();
        let names = writes
            .iter()
            .zip(&values)
            .map(|((row, field), value)| {
                if fresh.contains(row) {
                    return Ok(reference(&row.table, &row.document_id, field));
                }
                if *value != Value::Null && self.fields_absent(row, field)? {
                    return self.fields_reference(&row.table, &row.document_id, field);
                }
                Ok(String::new())
            })
            .collect::<Result<Vec<_>, StorageError>>()?;
        let fields = writes
            .iter()
            .zip(&kinds)
            .zip(&names)
            .map(|(((row, field), kind), name)| {
                Field::new(
                    FieldAt::new(&row.table, &row.document_id, field),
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
            .zip(values)
            .collect::<Vec<(Field<'_>, Value)>>();
        let counter = self.fields_replica()?.next;
        let (_, places) = self.fields_author(counter, mutation, &written)?;
        Ok(places)
    }

    /// docs/spec/fields/disclosure.yaml, Absent
    fn fields_absent(&self, row: &RowKey, field: &str) -> Result<bool, StorageError> {
        let optional = self
            .store()
            .def(&row.table)?
            .merge_fields
            .iter()
            .any(|def| def.field == field && def.optional);
        Ok(optional
            && !self.fields_held(&row.table, &row.document_id, field)?
            && !self.fields_started(&row.table, &row.document_id, field)?)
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
    ) -> Result<(Vec<crate::push::Base>, Vec<Option<Capability>>), StorageError> {
        let fresh: super::FxHashSet<(&str, &str)> = fresh
            .iter()
            .map(|fresh| (fresh.table.as_str(), fresh.document_id.as_str()))
            .collect();
        let written = writes
            .iter()
            .map(|write| {
                (
                    write.row.table.clone(),
                    write.row.document_id.clone(),
                    write.field.clone(),
                )
            })
            .filter(|(table, row, _)| !fresh.contains(&(table.as_str(), row.as_str())))
            .collect::<BTreeSet<_>>();
        let mut read = BTreeSet::new();
        for row in reads {
            if fresh.contains(&(row.table.as_str(), row.row_id.as_str())) {
                continue;
            }
            for field in &self.store().def(&row.table)?.merge_fields {
                let place = (row.table.clone(), row.row_id.clone(), field.field.clone());
                if !written.contains(&place) {
                    read.insert(place);
                }
            }
        }
        let read: Vec<_> = read.into_iter().collect();
        let written: Vec<_> = written.into_iter().collect();
        let mut bases = BTreeMap::new();
        for standing in self
            .fields_standing(&read)?
            .into_iter()
            .filter(|held| held.readable)
            .chain(self.fields_standing(&written)?)
        {
            bases.insert(
                String::from_utf8_lossy(&standing.name).into_owned(),
                standing,
            );
        }
        Ok(bases
            .into_iter()
            .map(|(reference, standing)| {
                (
                    crate::push::Base {
                        r#ref: reference,
                        seq: i64::try_from(standing.seq).unwrap_or(i64::MAX),
                        floor: i64::try_from(standing.pin).unwrap_or(i64::MAX),
                    },
                    standing.cap,
                )
            })
            .unzip())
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
            keys.read_with(meta, &mut |_| found = true)?;
            Ok(found)
        })
    }

    /// Whether the store holds a meta for each of `fields` of each row `rows` names, or a page
    /// disclosed it lazily, row by row.
    pub(super) fn fields_held_many(
        &self,
        table: &str,
        rows: &[String],
        fields: &[String],
    ) -> Result<Vec<bool>, StorageError> {
        let identity = self.identity_key.read();
        let mut held = self
            .driver
            .keys(&mut |keys| keys.field_metas_held(&identity, table, rows, fields))?;
        for (at, held) in held.iter_mut().enumerate() {
            if !*held {
                let (Some(row), Some(field)) =
                    (rows.get(at / fields.len()), fields.get(at % fields.len()))
                else {
                    continue;
                };
                *held = self.fields_started(table, row, field)?;
            }
        }
        Ok(held)
    }

    pub(super) fn fields_reference(
        &self,
        table: &str,
        row: &str,
        field: &str,
    ) -> Result<String, StorageError> {
        let lineage = if value::Minted::decode(row).is_some() {
            None
        } else {
            self.lineage_read(table, row)?
        };
        Ok(reference(table, lineage.as_deref().unwrap_or(row), field))
    }

    /// docs/spec/fields/disclosure.yaml, Absent
    pub(super) fn fields_started(
        &self,
        table: &str,
        row: &str,
        field: &str,
    ) -> Result<bool, StorageError> {
        let name = self.fields_reference(table, row, field)?;
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.field_started(&identity, &name))
    }

    /// A collaborative field of a stored row as the device holds it: `FieldPending` when no page
    /// discloses it, or the device has not reached what its page disclosed. A pinned read takes
    /// the rendering the residents keep only when it was rendered under the meta the pinned
    /// version holds, since a store job may be moving the field as it reads; otherwise it opens
    /// the field from the version it reads, and keeps what it renders only where the residents
    /// keep none.
    pub(super) fn fields_render(
        &self,
        table: &str,
        row: &str,
        field: &str,
        shown: bool,
    ) -> Result<Value, StorageError> {
        match self.fields_render_held(table, row, field) {
            Err(refusal @ StorageError::FieldPending(_)) if shown => {
                self.fields_shown(table, row, field)?.ok_or(refusal)
            }
            rendered => rendered,
        }
    }

    fn fields_render_held(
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
        let place = (table, row, field);
        let (value, rendered) = self.driver.keys(&mut |keys| {
            let at = Place {
                identity: &identity,
                table,
                row,
                field,
            };
            let bytes = keys
                .read(keys.place(crate::keyspace::table::Table::FieldMeta, at)?)?
                .ok_or_else(|| pending(table, row, field))?;
            let kept = self
                .store()
                .fields
                .lock()
                .rendering(&identity, place, &bytes);
            if let Some(value) = kept {
                return Ok((value, None));
            }
            let meta = Meta::decode(&bytes)
                .map_err(|refusal| StorageError::Decode {
                    expected: "a field's meta",
                    index: 0,
                    got: refusal.to_string(),
                })
                .map(Some)?
                .filter(Meta::readable)
                .ok_or_else(|| self.loading(pending(table, row, field)))?;
            let writer = keys.field_replica_read(&identity)?.writer;
            let prefix = keys.field_prefix(at)?;
            #[cfg(feature = "bench")]
            self.fields_rendered();
            let value = Held::open(keys, &prefix, meta, writer)?.overlay((keys, &prefix))?;
            Ok((value, Some(bytes)))
        })?;
        if let Some(meta) = rendered {
            self.store().fields.lock().render_pinned(
                &identity,
                place,
                meta.into_boxed_slice(),
                &value,
            );
        }
        Ok(value)
    }
}
