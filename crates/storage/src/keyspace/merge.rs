//! A merge field's repository, each record under `[identity][table][row][field]…`:
//!
//! - manifest: `[MergeManifest]…` → the field's kind, version, accepted cursor and checkpoint;
//! - rendered: `[MergeRendered]…` → the manifest version and the value the field renders at it,
//!   written with every version, so a row read reads the value and never the field's history;
//! - checkpoint: `[MergeCheckpoint]…` → its kind, hash, cursor and bytes;
//! - learned: `[MergeLearned]…` → what the field learned beside the image its checkpoint holds,
//!   apart from the checkpoint so a pull that learns more never rewrites the image;
//! - effects: `[MergeEffects]…[created time][effect id]` → the effect, in append order,
//!   and `[MergeEffectsById]…[effect id]` → its created time, so an effect is found by id;
//!   `[MergeEffectsUnplaced]…[created time][effect id]` → empty, for each pending or accepted
//!   effect, and `[MergeEffectsApplied]…[append cursor][created time][effect id]` → empty, for
//!   each applied one, so a hydration reads only what its checkpoint does not cover.

use super::key::{Fields, Key};
use super::record::{Record, Values};
use super::table::Table;
use super::Keys;
use crate::error::StorageError;
use crate::store::FieldAt;
use crate::types::{
    MergeCheckpoint, MergeCheckpointRef, MergeEffectRecord, MergeEffectStatus, MergeFieldKind,
    MergeFieldManifest,
};

type Payload<'v> = dyn FnMut(&str, &[u8]) -> Result<bool, StorageError> + 'v;
/// Each indexed effect's id, status and payload.
type Effect<'v> = dyn FnMut(&str, &str, &[u8]) -> Result<bool, StorageError> + 'v;
type Indexed<'v> = dyn FnMut(&mut Fields<'_>) -> Result<bool, StorageError> + 'v;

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
        .int(manifest.version)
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
    let version = values.int()?;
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
        version,
        accepted_cursor,
        checkpoint,
        held: values.flag()?,
    })
}

fn checkpoint_decode(
    place: (String, String, String),
    bytes: &[u8],
) -> Result<MergeCheckpoint, StorageError> {
    let mut values = Values::new(bytes);
    Ok(MergeCheckpoint {
        table: place.0,
        row_id: place.1,
        field: place.2,
        kind: kind(&mut values)?,
        hash: values.text()?,
        through_cursor: values.opt_text()?,
        bytes: values.bytes()?.to_vec(),
        created_time: values.int()?,
    })
}

fn effect_encode(effect: &MergeEffectRecord) -> Vec<u8> {
    Record::default()
        .opt_text(effect.actor_id.as_deref())
        .text(effect.kind.as_wire())
        .text(&effect.hash)
        .opt_value(effect.intent.as_ref())
        .text(effect.status.as_wire())
        .opt_text(effect.append_cursor.as_deref())
        .bytes(&effect.payload)
        .into_bytes()
}

fn effect_decode(
    place: Place<'_>,
    created_time: i64,
    effect_id: String,
    bytes: &[u8],
) -> Result<MergeEffectRecord, StorageError> {
    let mut values = Values::new(bytes);
    let actor_id = values.opt_text()?;
    let kind = kind(&mut values)?;
    let hash = values.text()?;
    let intent = values.opt_value()?;
    let status = MergeEffectStatus::decode(values.text_ref()?)
        .ok_or_else(|| invalid("merge effect status"))?;
    Ok(MergeEffectRecord {
        effect_id,
        actor_id,
        table: place.table.to_owned(),
        row_id: place.row.to_owned(),
        field: place.field.to_owned(),
        kind,
        hash,
        intent,
        status,
        append_cursor: values.opt_text()?,
        payload: values.bytes()?.to_vec(),
        created_time,
    })
}

/// The effect's status and payload, without decoding the rest of it.
fn effect_payload(bytes: &[u8]) -> Result<(&str, &[u8]), StorageError> {
    let mut values = Values::new(bytes);
    values.opt_text()?;
    values.text_ref()?;
    values.text_ref()?;
    values.opt_text()?;
    let status = values.text_ref()?;
    values.opt_text()?;
    Ok((status, values.bytes()?))
}

const fn unplaced(status: MergeEffectStatus) -> bool {
    matches!(
        status,
        MergeEffectStatus::Pending | MergeEffectStatus::Accepted
    )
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

    /// The field's value as it renders at a manifest version, and that version.
    pub(crate) fn rendered_read(
        &mut self,
        place: Place<'_>,
    ) -> Result<Option<(i64, value::Value)>, StorageError> {
        let key = self.field_key(Table::MergeRendered, place);
        self.read(key.as_bytes())?
            .map(|bytes| {
                let mut values = Values::new(&bytes);
                Ok((values.int()?, values.value()?))
            })
            .transpose()
    }

    /// The manifest version the field's rendered copy stands at, its value left undecoded.
    pub(crate) fn rendered_version(
        &mut self,
        place: Place<'_>,
    ) -> Result<Option<i64>, StorageError> {
        let key = self.field_key(Table::MergeRendered, place);
        self.read(key.as_bytes())?
            .map(|bytes| Values::new(&bytes).int())
            .transpose()
    }

    pub(crate) fn rendered_write(&mut self, place: Place<'_>, version: i64, value: &value::Value) {
        let key = self.field_key(Table::MergeRendered, place).into_bytes();
        let record = Record::default().int(version).value(value);
        self.write(key, record.into_bytes());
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
            .into_bytes();
        let value = Record::default()
            .text(checkpoint.kind.as_wire())
            .text(&checkpoint.hash)
            .opt_text(checkpoint.through_cursor.as_deref())
            .bytes(&checkpoint.bytes)
            .int(checkpoint.created_time)
            .into_bytes();
        self.write(key, value);
    }

    pub(crate) fn checkpoint_read(
        &mut self,
        place: Place<'_>,
    ) -> Result<Option<MergeCheckpoint>, StorageError> {
        let key = self.field_key(Table::MergeCheckpoint, place);
        self.read(key.as_bytes())?
            .map(|bytes| {
                checkpoint_decode(
                    (
                        place.table.to_owned(),
                        place.row.to_owned(),
                        place.field.to_owned(),
                    ),
                    &bytes,
                )
            })
            .transpose()
    }

    pub(crate) fn learned_read(
        &mut self,
        place: Place<'_>,
    ) -> Result<Option<Vec<u8>>, StorageError> {
        let key = self.field_key(Table::MergeLearned, place);
        self.read(key.as_bytes())
    }

    /// Keeps `learned` beside the field's checkpoint, or drops what was kept when it is `None`.
    pub(crate) fn learned_write(&mut self, place: Place<'_>, learned: Option<&[u8]>) {
        let key = self.field_key(Table::MergeLearned, place).into_bytes();
        match learned {
            Some(learned) => self.write(key, learned.to_vec()),
            None => self.delete(key),
        }
    }

    /// Up to `limit` of `identity`'s checkpoints in key order, strictly after `after`.
    pub(crate) fn checkpoints_after(
        &mut self,
        identity: &str,
        after: (&str, &str, &str),
        limit: usize,
    ) -> Result<Vec<MergeCheckpoint>, StorageError> {
        let prefix = self.key(Table::MergeCheckpoint, &[identity]);
        let after = prefix
            .clone()
            .text(after.0)
            .text(after.1)
            .text(after.2)
            .into_bytes();
        let mut out = Vec::new();
        self.range(
            &prefix,
            Some(&after),
            lsm::Order::Asc,
            limit,
            &mut |mut fields, value| {
                let place = (fields.text()?, fields.text()?, fields.text()?);
                out.push(checkpoint_decode(place, value)?);
                Ok(true)
            },
        )?;
        Ok(out)
    }

    fn effect_id_key(&self, place: Place<'_>, effect_id: &str) -> Key {
        self.field_key(Table::MergeEffectsById, place)
            .text(effect_id)
    }

    fn effect_key(&self, place: Place<'_>, created_time: i64, effect_id: &str) -> Key {
        self.field_key(Table::MergeEffects, place)
            .int(created_time)
            .text(effect_id)
    }

    fn effect_unplaced_key(&self, place: Place<'_>, created_time: i64, effect_id: &str) -> Key {
        self.field_key(Table::MergeEffectsUnplaced, place)
            .int(created_time)
            .text(effect_id)
    }

    fn effect_applied_key(
        &self,
        place: Place<'_>,
        cursor: &str,
        created_time: i64,
        effect_id: &str,
    ) -> Key {
        self.field_key(Table::MergeEffectsApplied, place)
            .text(cursor)
            .int(created_time)
            .text(effect_id)
    }

    /// Files `effect` under the index its status names, or takes it out of it.
    fn effect_index(&mut self, place: Place<'_>, effect: &MergeEffectRecord, held: bool) {
        let key = if unplaced(effect.status) {
            self.effect_unplaced_key(place, effect.created_time, &effect.effect_id)
        } else if let (MergeEffectStatus::Applied, Some(cursor)) =
            (effect.status, effect.append_cursor.as_deref())
        {
            self.effect_applied_key(place, cursor, effect.created_time, &effect.effect_id)
        } else {
            return;
        };
        if held {
            self.write(key.into_bytes(), Vec::new());
        } else {
            self.delete(key.into_bytes());
        }
    }

    fn effect_time(
        &mut self,
        place: Place<'_>,
        effect_id: &str,
    ) -> Result<Option<i64>, StorageError> {
        let key = self.effect_id_key(place, effect_id);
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
        if self.effect_time(place, &effect.effect_id)?.is_some() {
            return Err(duplicate("merge effect"));
        }
        let by_id = self.effect_id_key(place, &effect.effect_id).into_bytes();
        self.write(
            by_id,
            Record::default().int(effect.created_time).into_bytes(),
        );
        let key = self
            .effect_key(place, effect.created_time, &effect.effect_id)
            .into_bytes();
        self.write(key, effect_encode(effect));
        self.effect_index(place, effect, true);
        Ok(())
    }

    /// Moves a held effect whose status is in `from` to `status`, replacing its append cursor
    /// when `cursor` names one; answers whether it moved.
    pub(crate) fn effect_settle(
        &mut self,
        place: Place<'_>,
        effect_id: &str,
        from: &[MergeEffectStatus],
        status: MergeEffectStatus,
        cursor: Option<&str>,
    ) -> Result<bool, StorageError> {
        let Some(mut effect) = self.effect_read(place, effect_id)? else {
            return Ok(false);
        };
        if !from.contains(&effect.status) {
            return Ok(false);
        }
        let both = unplaced(effect.status) && unplaced(status);
        if !both {
            self.effect_index(place, &effect, false);
        }
        effect.status = status;
        if let Some(cursor) = cursor {
            effect.append_cursor = Some(cursor.to_owned());
        }
        let key = self
            .effect_key(place, effect.created_time, effect_id)
            .into_bytes();
        self.write(key, effect_encode(&effect));
        if !both {
            self.effect_index(place, &effect, true);
        }
        Ok(true)
    }

    pub(crate) fn effect_read(
        &mut self,
        place: Place<'_>,
        effect_id: &str,
    ) -> Result<Option<MergeEffectRecord>, StorageError> {
        let Some(created_time) = self.effect_time(place, effect_id)? else {
            return Ok(None);
        };
        let key = self.effect_key(place, created_time, effect_id);
        self.read(key.as_bytes())?
            .map(|bytes| effect_decode(place, created_time, effect_id.to_owned(), &bytes))
            .transpose()
    }

    /// The id and payload of each of the field's pending effects, in append order, until
    /// `visit` answers `false`.
    pub(crate) fn effects_pending(
        &mut self,
        place: Place<'_>,
        visit: &mut Payload<'_>,
    ) -> Result<(), StorageError> {
        let index = self.field_key(Table::MergeEffectsUnplaced, place);
        self.effects_indexed(
            place,
            &index,
            None,
            &mut |_| Ok(true),
            &mut |id, status, payload| {
                if status == MergeEffectStatus::Pending.as_wire() {
                    visit(id, payload)
                } else {
                    Ok(true)
                }
            },
        )
        .map(|_| ())
    }

    /// The payload of each effect a hydration replays over a checkpoint folded through `after`:
    /// the applied ones past it in append-cursor order, then the pending and accepted ones in
    /// append order.
    pub(crate) fn effects_replay(
        &mut self,
        place: Place<'_>,
        after: Option<&str>,
        visit: &mut dyn FnMut(&[u8]) -> Result<(), StorageError>,
    ) -> Result<(), StorageError> {
        let applied = self.field_key(Table::MergeEffectsApplied, place);
        let start = after.map(|cursor| applied.clone().text(cursor).into_bytes());
        self.effects_indexed(
            place,
            &applied,
            start,
            &mut |fields| Ok(after != Some(fields.text()?.as_str())),
            &mut |_, _, payload| visit(payload).map(|()| true),
        )?;
        let unplaced = self.field_key(Table::MergeEffectsUnplaced, place);
        self.effects_indexed(
            place,
            &unplaced,
            None,
            &mut |_| Ok(true),
            &mut |_, _, payload| visit(payload).map(|()| true),
        )
        .map(|_| ())
    }

    /// Hands each effect `index` names past `after`, with its status and payload, to `visit`
    /// until it answers `false`; `admit` reads an entry's fields up to the effect's own key and
    /// answers whether to visit it. Answers whether every entry was visited.
    fn effects_indexed(
        &mut self,
        place: Place<'_>,
        index: &Key,
        mut after: Option<Vec<u8>>,
        admit: &mut Indexed<'_>,
        visit: &mut Effect<'_>,
    ) -> Result<bool, StorageError> {
        const BATCH: usize = 64;
        let effects = self.field_key(Table::MergeEffects, place);
        let mut outcome = Ok(true);
        loop {
            let mut batch = Vec::with_capacity(BATCH);
            self.range(
                index,
                after.as_deref(),
                lsm::Order::Asc,
                BATCH,
                &mut |mut fields, _| {
                    let entry = fields.rest().to_vec();
                    if !admit(&mut fields)? {
                        batch.push((entry, None));
                        return Ok(true);
                    }
                    let own = fields.rest().to_vec();
                    fields.int()?;
                    batch.push((entry, Some((own, fields.text()?))));
                    Ok(true)
                },
            )?;
            for (_, effect) in &batch {
                let Some((own, effect_id)) = effect else {
                    continue;
                };
                let mut key = effects.as_bytes().to_vec();
                key.extend_from_slice(own);
                let held = self.read_with(&key, &mut |value| {
                    outcome = effect_payload(value)
                        .and_then(|(status, payload)| visit(effect_id, status, payload));
                })?;
                if !held {
                    return Err(invalid("indexed merge effect"));
                }
                if !matches!(outcome, Ok(true)) {
                    return outcome;
                }
            }
            let Some((last, _)) = batch.last() else {
                return Ok(true);
            };
            if batch.len() < BATCH {
                return Ok(true);
            }
            let mut resume = index.as_bytes().to_vec();
            resume.extend_from_slice(last);
            after = Some(resume);
        }
    }

    /// Up to `limit` of `identity`'s effects in (table, row, field, id) order, strictly
    /// after `after`.
    pub(crate) fn effects_after(
        &mut self,
        identity: &str,
        after: (&str, &str, &str, &str),
        limit: usize,
    ) -> Result<Vec<MergeEffectRecord>, StorageError> {
        let prefix = self.key(Table::MergeEffectsById, &[identity]);
        let after = prefix
            .clone()
            .text(after.0)
            .text(after.1)
            .text(after.2)
            .text(after.3)
            .into_bytes();
        let mut found = Vec::new();
        self.range(
            &prefix,
            Some(&after),
            lsm::Order::Asc,
            limit,
            &mut |mut fields, value| {
                let place = (fields.text()?, fields.text()?, fields.text()?);
                let effect_id = fields.text()?;
                found.push((place, effect_id, Values::new(value).int()?));
                Ok(true)
            },
        )?;
        let mut out = Vec::with_capacity(found.len());
        for ((table, row, field), effect_id, created_time) in found {
            let place = Place {
                identity,
                table: &table,
                row: &row,
                field: &field,
            };
            let key = self.effect_key(place, created_time, &effect_id);
            let bytes = self
                .read(key.as_bytes())?
                .ok_or_else(|| invalid("merge effect by id"))?;
            out.push(effect_decode(place, created_time, effect_id, &bytes)?);
        }
        Ok(out)
    }

    /// Drops the field's checkpoint, every effect it holds and its text projection.
    pub(crate) fn history_clear(&mut self, place: Place<'_>) {
        for table in [
            Table::MergeCheckpoint,
            Table::MergeLearned,
            Table::MergeEffects,
            Table::MergeEffectsById,
            Table::MergeEffectsUnplaced,
            Table::MergeEffectsApplied,
            Table::MergeRendered,
            Table::ProjectionRoots,
            Table::ProjectionPages,
        ] {
            let prefix = self.field_key(table, place);
            self.clear(&prefix);
        }
    }
}
