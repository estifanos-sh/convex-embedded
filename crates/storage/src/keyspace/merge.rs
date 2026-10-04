//! A merge field's repository, each record under `[identity][table][row][field]…`:
//!
//! - manifest: `[MergeManifest]…` → the field's kind, epoch, version, frontiers and checkpoint;
//! - checkpoint: `[MergeCheckpoint]…[epoch]` → its kind, hash, cursor and bytes;
//! - effects: `[MergeEffects]…[epoch][created time][effect id]` → the effect, in append order,
//!   and `[MergeEffectsById]…[epoch][effect id]` → its created time, so an effect is found by id;
//!   `[MergeEffectsPending]…[epoch][created time][effect id]` → empty, for each pending effect, so
//!   the pending ones are found without reading the settled history;
//! - change versions: `[MergeChangeVersions]…[version]` → the version's items and image.

use super::key::Key;
use super::record::{Record, Values};
use super::table::Table;
use super::Keys;
use crate::error::StorageError;
use crate::store::FieldAt;
use crate::types::{
    MergeCheckpoint, MergeCheckpointRef, MergeEffectRecord, MergeEffectStatus, MergeFieldKind,
    MergeFieldManifest,
};

/// Where a field's records sit: its identity, table, row and field.
#[derive(Clone, Copy)]
pub(crate) struct Place<'a> {
    pub(crate) identity: &'a str,
    pub(crate) table: &'a str,
    pub(crate) row: &'a str,
    pub(crate) field: &'a str,
}

impl<'a> Place<'a> {
    pub(crate) const fn new(identity: &'a str, at: &FieldAt<'a>) -> Self {
        Self {
            identity,
            table: at.table,
            row: at.row_id,
            field: at.field,
        }
    }
}

/// A stored change version, as `store::change` reads it back.
pub(crate) struct ChangeRecord {
    pub(crate) kind: MergeFieldKind,
    pub(crate) epoch: i64,
    pub(crate) version: i64,
    pub(crate) after_image: Option<Vec<u8>>,
    pub(crate) items: Vec<u8>,
    pub(crate) item_count: i64,
    pub(crate) item_bytes: i64,
    pub(crate) reset: bool,
}

#[cold]
#[inline(never)]
fn invalid(what: &'static str) -> StorageError {
    StorageError::Decode {
        expected: what,
        index: 0,
        got: "an invalid stored value".to_owned(),
    }
}

fn kind(values: &mut Values<'_>) -> Result<MergeFieldKind, StorageError> {
    MergeFieldKind::decode(values.text_ref()?).ok_or_else(|| invalid("merge field kind"))
}

fn manifest_encode(manifest: &MergeFieldManifest, updated_ms: i64) -> Vec<u8> {
    let checkpoint = manifest.checkpoint.as_ref();
    Record::default()
        .text(manifest.kind.as_wire())
        .int(manifest.epoch)
        .int(manifest.version)
        .bytes(&manifest.frontier)
        .bytes(&manifest.accepted_frontier)
        .opt_text(manifest.accepted_cursor.as_deref())
        .opt_text(checkpoint.map(|reference| reference.hash.as_str()))
        .opt_text(checkpoint.and_then(|reference| reference.through_cursor.as_deref()))
        .int(updated_ms)
        .flag(manifest.held)
        .into_bytes()
}

fn manifest_decode(
    table: String,
    row_id: String,
    field: String,
    bytes: &[u8],
) -> Result<MergeFieldManifest, StorageError> {
    let mut values = Values::new(bytes);
    let kind = kind(&mut values)?;
    let epoch = values.int()?;
    let version = values.int()?;
    let frontier = values.bytes()?.to_vec();
    let accepted_frontier = values.bytes()?.to_vec();
    let accepted_cursor = values.opt_text()?;
    let checkpoint = match (values.opt_text()?, values.opt_text()?) {
        (None, None) => None,
        (Some(hash), through_cursor) => Some(MergeCheckpointRef {
            hash,
            through_cursor,
        }),
        (None, Some(_)) => return Err(invalid("merge manifest checkpoint hash")),
    };
    values.int()?;
    Ok(MergeFieldManifest {
        table,
        row_id,
        field,
        kind,
        epoch,
        version,
        frontier,
        accepted_frontier,
        accepted_cursor,
        checkpoint,
        held: values.flag()?,
    })
}

fn checkpoint_decode(
    place: (String, String, String),
    epoch: i64,
    bytes: &[u8],
) -> Result<MergeCheckpoint, StorageError> {
    let mut values = Values::new(bytes);
    Ok(MergeCheckpoint {
        table: place.0,
        row_id: place.1,
        field: place.2,
        kind: kind(&mut values)?,
        epoch,
        hash: values.text()?,
        through_cursor: values.opt_text()?,
        bytes: values.bytes()?.to_vec(),
        learned: values.bytes()?.to_vec(),
        created_time: values.int()?,
    })
}

fn effect_encode(effect: &MergeEffectRecord) -> Result<Vec<u8>, StorageError> {
    let intent = effect
        .intent
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
    Ok(Record::default()
        .opt_text(effect.actor_id.as_deref())
        .text(effect.kind.as_wire())
        .text(&effect.hash)
        .opt_text(intent.as_deref())
        .text(effect.status.as_wire())
        .opt_text(effect.append_cursor.as_deref())
        .bytes(&effect.payload)
        .into_bytes())
}

fn effect_decode(
    place: Place<'_>,
    epoch: i64,
    created_time: i64,
    effect_id: String,
    bytes: &[u8],
) -> Result<MergeEffectRecord, StorageError> {
    let mut values = Values::new(bytes);
    let actor_id = values.opt_text()?;
    let kind = kind(&mut values)?;
    let hash = values.text()?;
    let intent = values
        .opt_text()?
        .map(|intent| {
            serde_json::from_str(&intent).map_err(|error| StorageError::Decode {
                expected: "merge effect intent JSON",
                index: 0,
                got: error.to_string(),
            })
        })
        .transpose()?;
    let status = MergeEffectStatus::decode(values.text_ref()?)
        .ok_or_else(|| invalid("merge effect status"))?;
    Ok(MergeEffectRecord {
        effect_id,
        actor_id,
        table: place.table.to_owned(),
        row_id: place.row.to_owned(),
        field: place.field.to_owned(),
        kind,
        epoch,
        hash,
        intent,
        status,
        append_cursor: values.opt_text()?,
        payload: values.bytes()?.to_vec(),
        created_time,
    })
}

/// The effect's status field, without decoding the rest of it.
fn effect_pending(bytes: &[u8]) -> Result<Option<&[u8]>, StorageError> {
    let mut values = Values::new(bytes);
    values.opt_text()?;
    values.text_ref()?;
    values.text_ref()?;
    values.opt_text()?;
    if values.text_ref()? != MergeEffectStatus::Pending.as_wire() {
        return Ok(None);
    }
    values.opt_text()?;
    values.bytes().map(Some)
}

fn change_decode(version: i64, bytes: &[u8]) -> Result<ChangeRecord, StorageError> {
    let mut values = Values::new(bytes);
    Ok(ChangeRecord {
        kind: kind(&mut values)?,
        epoch: values.int()?,
        version,
        after_image: values.opt_bytes()?.map(<[u8]>::to_vec),
        items: values.bytes()?.to_vec(),
        item_count: values.int()?,
        item_bytes: values.int()?,
        reset: values.flag()?,
    })
}

fn change_encode(change: &ChangeRecord) -> Vec<u8> {
    Record::default()
        .text(change.kind.as_wire())
        .int(change.epoch)
        .opt_bytes(change.after_image.as_deref())
        .bytes(&change.items)
        .int(change.item_count)
        .int(change.item_bytes)
        .flag(change.reset)
        .into_bytes()
}

#[cold]
#[inline(never)]
fn duplicate(table: &str) -> StorageError {
    StorageError::Unsatisfiable(format!("UNIQUE constraint failed: {table}"))
}

impl Keys<'_> {
    fn field_key(&self, table: Table, place: Place<'_>) -> Key {
        self.table(table)
            .text(place.identity)
            .text(place.table)
            .text(place.row)
            .text(place.field)
    }

    pub(crate) fn manifest_write(
        &mut self,
        identity: &str,
        manifest: &MergeFieldManifest,
        updated_ms: i64,
    ) {
        let key = self
            .field_key(
                Table::MergeManifest,
                Place {
                    identity,
                    table: &manifest.table,
                    row: &manifest.row_id,
                    field: &manifest.field,
                },
            )
            .into_bytes();
        self.write(key, manifest_encode(manifest, updated_ms));
    }

    pub(crate) fn manifest_read(
        &mut self,
        place: Place<'_>,
    ) -> Result<Option<MergeFieldManifest>, StorageError> {
        let key = self.field_key(Table::MergeManifest, place);
        self.read(key.as_bytes())?
            .map(|bytes| {
                manifest_decode(
                    place.table.to_owned(),
                    place.row.to_owned(),
                    place.field.to_owned(),
                    &bytes,
                )
            })
            .transpose()
    }

    /// The manifests of one row whose field `select` admits, by field.
    pub(crate) fn manifests_row(
        &mut self,
        identity: &str,
        table: &str,
        row: &str,
        select: &dyn Fn(&str) -> bool,
    ) -> Result<Vec<MergeFieldManifest>, StorageError> {
        let prefix = self
            .table(Table::MergeManifest)
            .text(identity)
            .text(table)
            .text(row);
        let mut out = Vec::new();
        self.range(
            &prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, value| {
                let field = fields.text()?;
                if select(&field) {
                    out.push(manifest_decode(
                        table.to_owned(),
                        row.to_owned(),
                        field,
                        value,
                    )?);
                }
                Ok(true)
            },
        )?;
        Ok(out)
    }

    pub(crate) fn manifest_delete(&mut self, place: Place<'_>) {
        let key = self.field_key(Table::MergeManifest, place).into_bytes();
        self.delete(key);
    }

    /// Up to `limit` of `identity`'s manifests in key order, strictly after `after`.
    pub(crate) fn manifests_after(
        &mut self,
        identity: &str,
        after: Option<(&str, &str, &str)>,
        limit: usize,
    ) -> Result<Vec<MergeFieldManifest>, StorageError> {
        let prefix = self.key(Table::MergeManifest, &[identity]);
        let after = after.map(|(table, row, field)| {
            prefix
                .clone()
                .text(table)
                .text(row)
                .text(field)
                .into_bytes()
        });
        let mut out = Vec::new();
        self.range(
            &prefix,
            after.as_deref(),
            lsm::Order::Asc,
            limit,
            &mut |mut fields, value| {
                let (table, row, field) = (fields.text()?, fields.text()?, fields.text()?);
                out.push(manifest_decode(table, row, field, value)?);
                Ok(true)
            },
        )?;
        Ok(out)
    }

    pub(crate) fn checkpoint_write(&mut self, identity: &str, checkpoint: &MergeCheckpoint) {
        let key = self
            .field_key(
                Table::MergeCheckpoint,
                Place {
                    identity,
                    table: &checkpoint.table,
                    row: &checkpoint.row_id,
                    field: &checkpoint.field,
                },
            )
            .int(checkpoint.epoch)
            .into_bytes();
        let value = Record::default()
            .text(checkpoint.kind.as_wire())
            .text(&checkpoint.hash)
            .opt_text(checkpoint.through_cursor.as_deref())
            .bytes(&checkpoint.bytes)
            .bytes(&checkpoint.learned)
            .int(checkpoint.created_time)
            .into_bytes();
        self.write(key, value);
    }

    pub(crate) fn checkpoint_read(
        &mut self,
        place: Place<'_>,
        epoch: i64,
    ) -> Result<Option<MergeCheckpoint>, StorageError> {
        let key = self.field_key(Table::MergeCheckpoint, place).int(epoch);
        self.read(key.as_bytes())?
            .map(|bytes| {
                checkpoint_decode(
                    (
                        place.table.to_owned(),
                        place.row.to_owned(),
                        place.field.to_owned(),
                    ),
                    epoch,
                    &bytes,
                )
            })
            .transpose()
    }

    /// Up to `limit` of `identity`'s checkpoints in key order, strictly after `after`.
    pub(crate) fn checkpoints_after(
        &mut self,
        identity: &str,
        after: (&str, &str, &str, i64),
        limit: usize,
    ) -> Result<Vec<MergeCheckpoint>, StorageError> {
        let prefix = self.key(Table::MergeCheckpoint, &[identity]);
        let after = prefix
            .clone()
            .text(after.0)
            .text(after.1)
            .text(after.2)
            .int(after.3)
            .into_bytes();
        let mut out = Vec::new();
        self.range(
            &prefix,
            Some(&after),
            lsm::Order::Asc,
            limit,
            &mut |mut fields, value| {
                let place = (fields.text()?, fields.text()?, fields.text()?);
                let epoch = fields.int()?;
                out.push(checkpoint_decode(place, epoch, value)?);
                Ok(true)
            },
        )?;
        Ok(out)
    }

    fn effect_id_key(&self, place: Place<'_>, epoch: i64, effect_id: &str) -> Key {
        self.field_key(Table::MergeEffectsById, place)
            .int(epoch)
            .text(effect_id)
    }

    fn effect_key(&self, place: Place<'_>, epoch: i64, created_time: i64, effect_id: &str) -> Key {
        self.field_key(Table::MergeEffects, place)
            .int(epoch)
            .int(created_time)
            .text(effect_id)
    }

    fn effect_pending_key(
        &self,
        place: Place<'_>,
        epoch: i64,
        created_time: i64,
        effect_id: &str,
    ) -> Key {
        self.field_key(Table::MergeEffectsPending, place)
            .int(epoch)
            .int(created_time)
            .text(effect_id)
    }

    fn effect_time(
        &mut self,
        place: Place<'_>,
        epoch: i64,
        effect_id: &str,
    ) -> Result<Option<i64>, StorageError> {
        let key = self.effect_id_key(place, epoch, effect_id);
        self.read(key.as_bytes())?
            .map(|bytes| Values::new(&bytes).int())
            .transpose()
    }

    /// Adds an effect the field does not hold yet.
    pub(crate) fn effect_insert(
        &mut self,
        identity: &str,
        effect: &MergeEffectRecord,
    ) -> Result<(), StorageError> {
        let place = Place {
            identity,
            table: &effect.table,
            row: &effect.row_id,
            field: &effect.field,
        };
        if self
            .effect_time(place, effect.epoch, &effect.effect_id)?
            .is_some()
        {
            return Err(duplicate("merge effect"));
        }
        let by_id = self
            .effect_id_key(place, effect.epoch, &effect.effect_id)
            .into_bytes();
        self.write(
            by_id,
            Record::default().int(effect.created_time).into_bytes(),
        );
        let key = self
            .effect_key(place, effect.epoch, effect.created_time, &effect.effect_id)
            .into_bytes();
        self.write(key, effect_encode(effect)?);
        if effect.status == MergeEffectStatus::Pending {
            let pending = self
                .effect_pending_key(place, effect.epoch, effect.created_time, &effect.effect_id)
                .into_bytes();
            self.write(pending, Vec::new());
        }
        Ok(())
    }

    /// Moves a held effect whose status is in `from` to `status`, replacing its append cursor
    /// when `cursor` names one; answers whether it moved.
    pub(crate) fn effect_settle(
        &mut self,
        place: Place<'_>,
        epoch: i64,
        effect_id: &str,
        from: &[MergeEffectStatus],
        status: MergeEffectStatus,
        cursor: Option<&str>,
    ) -> Result<bool, StorageError> {
        let Some(mut effect) = self.effect_read(place, epoch, effect_id)? else {
            return Ok(false);
        };
        if !from.contains(&effect.status) {
            return Ok(false);
        }
        let pending = (
            effect.status == MergeEffectStatus::Pending,
            status == MergeEffectStatus::Pending,
        );
        effect.status = status;
        if let Some(cursor) = cursor {
            effect.append_cursor = Some(cursor.to_owned());
        }
        let key = self
            .effect_key(place, epoch, effect.created_time, effect_id)
            .into_bytes();
        self.write(key, effect_encode(&effect)?);
        if pending.0 != pending.1 {
            let key = self
                .effect_pending_key(place, epoch, effect.created_time, effect_id)
                .into_bytes();
            if pending.1 {
                self.write(key, Vec::new());
            } else {
                self.delete(key);
            }
        }
        Ok(true)
    }

    pub(crate) fn effect_read(
        &mut self,
        place: Place<'_>,
        epoch: i64,
        effect_id: &str,
    ) -> Result<Option<MergeEffectRecord>, StorageError> {
        let Some(created_time) = self.effect_time(place, epoch, effect_id)? else {
            return Ok(None);
        };
        let key = self.effect_key(place, epoch, created_time, effect_id);
        self.read(key.as_bytes())?
            .map(|bytes| effect_decode(place, epoch, created_time, effect_id.to_owned(), &bytes))
            .transpose()
    }

    /// Up to `limit` of the field's effects at `epoch` in append order, strictly after `after`.
    pub(crate) fn effects_page(
        &mut self,
        place: Place<'_>,
        epoch: i64,
        after: Option<(i64, &str)>,
        limit: usize,
    ) -> Result<Vec<MergeEffectRecord>, StorageError> {
        let prefix = self.field_key(Table::MergeEffects, place).int(epoch);
        let after = after.map(|(time, id)| prefix.clone().int(time).text(id).into_bytes());
        let mut out = Vec::new();
        self.range(
            &prefix,
            after.as_deref(),
            lsm::Order::Asc,
            limit,
            &mut |mut fields, value| {
                let created_time = fields.int()?;
                let effect_id = fields.text()?;
                out.push(effect_decode(place, epoch, created_time, effect_id, value)?);
                Ok(true)
            },
        )?;
        Ok(out)
    }

    /// The payload of each of the field's pending effects at `epoch`, in append order, until
    /// `visit` answers `false`.
    pub(crate) fn effects_pending(
        &mut self,
        place: Place<'_>,
        epoch: i64,
        visit: &mut dyn FnMut(&[u8]) -> Result<bool, StorageError>,
    ) -> Result<(), StorageError> {
        const BATCH: usize = 64;
        let index = self.field_key(Table::MergeEffectsPending, place).int(epoch);
        let effects = self.field_key(Table::MergeEffects, place).int(epoch);
        let mut after: Option<Vec<u8>> = None;
        let mut outcome = Ok(true);
        loop {
            let mut batch = Vec::with_capacity(BATCH);
            self.range(
                &index,
                after.as_deref(),
                lsm::Order::Asc,
                BATCH,
                &mut |fields, _| {
                    batch.push(fields.rest().to_vec());
                    Ok(true)
                },
            )?;
            for rest in &batch {
                let mut key = effects.as_bytes().to_vec();
                key.extend_from_slice(rest);
                let held = self.read_with(&key, &mut |value| {
                    outcome = match effect_pending(value) {
                        Ok(Some(payload)) => visit(payload),
                        Ok(None) => Err(invalid("pending merge effect status")),
                        Err(error) => Err(error),
                    };
                })?;
                if !held {
                    return Err(invalid("pending merge effect"));
                }
                if !matches!(outcome, Ok(true)) {
                    return outcome.map(|_| ());
                }
            }
            let Some(last) = batch.last() else {
                return Ok(());
            };
            if batch.len() < BATCH {
                return Ok(());
            }
            let mut resume = index.as_bytes().to_vec();
            resume.extend_from_slice(last);
            after = Some(resume);
        }
    }

    /// Up to `limit` of `identity`'s effects in (table, row, field, epoch, id) order, strictly
    /// after `after`.
    pub(crate) fn effects_after(
        &mut self,
        identity: &str,
        after: (&str, &str, &str, i64, &str),
        limit: usize,
    ) -> Result<Vec<MergeEffectRecord>, StorageError> {
        let prefix = self.key(Table::MergeEffectsById, &[identity]);
        let after = prefix
            .clone()
            .text(after.0)
            .text(after.1)
            .text(after.2)
            .int(after.3)
            .text(after.4)
            .into_bytes();
        let mut found = Vec::new();
        self.range(
            &prefix,
            Some(&after),
            lsm::Order::Asc,
            limit,
            &mut |mut fields, value| {
                let place = (fields.text()?, fields.text()?, fields.text()?);
                let epoch = fields.int()?;
                let effect_id = fields.text()?;
                found.push((place, epoch, effect_id, Values::new(value).int()?));
                Ok(true)
            },
        )?;
        let mut out = Vec::with_capacity(found.len());
        for ((table, row, field), epoch, effect_id, created_time) in found {
            let place = Place {
                identity,
                table: &table,
                row: &row,
                field: &field,
            };
            let key = self.effect_key(place, epoch, created_time, &effect_id);
            let bytes = self
                .read(key.as_bytes())?
                .ok_or_else(|| invalid("merge effect by id"))?;
            out.push(effect_decode(
                place,
                epoch,
                created_time,
                effect_id,
                &bytes,
            )?);
        }
        Ok(out)
    }

    pub(crate) fn change_insert(
        &mut self,
        place: Place<'_>,
        change: &ChangeRecord,
    ) -> Result<(), StorageError> {
        let key = self
            .field_key(Table::MergeChangeVersions, place)
            .int(change.version)
            .into_bytes();
        if self.read(&key)?.is_some() {
            return Err(duplicate("merge change version"));
        }
        self.write(key, change_encode(change));
        Ok(())
    }

    pub(crate) fn change_after_image_write(
        &mut self,
        place: Place<'_>,
        version: i64,
        image: Vec<u8>,
    ) -> Result<(), StorageError> {
        let key = self
            .field_key(Table::MergeChangeVersions, place)
            .int(version)
            .into_bytes();
        let Some(bytes) = self.read(&key)? else {
            return Ok(());
        };
        let mut change = change_decode(version, &bytes)?;
        change.after_image = Some(image);
        self.write(key, change_encode(&change));
        Ok(())
    }

    /// Whether any retained version of the field holds an after image.
    pub(crate) fn change_baseline_has(&mut self, place: Place<'_>) -> Result<bool, StorageError> {
        let prefix = self.field_key(Table::MergeChangeVersions, place);
        let mut held = false;
        self.range(
            &prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |_, value| {
                let mut values = Values::new(value);
                values.text_ref()?;
                values.int()?;
                held = values.opt_bytes()?.is_some();
                Ok(!held)
            },
        )?;
        Ok(held)
    }

    /// Up to `limit` versions of the field from `from` on, ascending.
    pub(crate) fn changes_read(
        &mut self,
        place: Place<'_>,
        from: i64,
        limit: usize,
    ) -> Result<Vec<ChangeRecord>, StorageError> {
        let prefix = self.field_key(Table::MergeChangeVersions, place);
        let after = from
            .checked_sub(1)
            .map(|before| prefix.clone().int(before).into_bytes());
        let mut out = Vec::new();
        self.range(
            &prefix,
            after.as_deref(),
            lsm::Order::Asc,
            limit,
            &mut |mut fields, value| {
                out.push(change_decode(fields.int()?, value)?);
                Ok(true)
            },
        )?;
        Ok(out)
    }

    /// Up to `limit` of the field's newest versions from `from` on, descending, as (version,
    /// item bytes).
    pub(crate) fn changes_retained(
        &mut self,
        place: Place<'_>,
        from: i64,
        limit: usize,
    ) -> Result<Vec<(i64, i64)>, StorageError> {
        let prefix = self.field_key(Table::MergeChangeVersions, place);
        let mut out = Vec::new();
        self.range(
            &prefix,
            None,
            lsm::Order::Desc,
            limit,
            &mut |mut fields, value| {
                let version = fields.int()?;
                if version < from {
                    return Ok(false);
                }
                out.push((version, change_decode(version, value)?.item_bytes));
                Ok(true)
            },
        )?;
        Ok(out)
    }

    pub(crate) fn changes_delete_before(&mut self, place: Place<'_>, floor: i64) {
        let prefix = self.field_key(Table::MergeChangeVersions, place);
        let upper = prefix.clone().int(floor).into_bytes();
        self.delete_range(prefix.into_bytes(), upper);
    }
}
