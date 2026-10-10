//! A merge field's repository, each record under `[identity][table][row][field]…`:
//!
//! - manifest: `[MergeManifest]…` → the field's kind, version, accepted cursor and checkpoint;
//! - rendered: `[MergeRendered]…` → the manifest version and the value the field renders at it,
//!   written with every version, so a row read reads the value and never the field's history;
//! - checkpoint: `[MergeCheckpoint]…` → its kind, hash, cursor, size and creation time, and
//!   `[MergeCheckpointChunks]…[ordinal]` → its bytes in the chunks they arrived in, so no write or
//!   copy of an image holds it in one record;
//! - image staging: `[MergeImageStaging][identity][owner][staging id][ordinal]` → the verified
//!   chunks of an image a pull is still fetching, written as they arrive and moved into the
//!   field's checkpoint by the page write that installs it; `owner` is the store instance that
//!   staged them, and staging under any other is left over from an instance that ended;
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
    Digest, EffectId, MergeCheckpoint, MergeCheckpointRef, MergeEffectRecord, MergeEffectStatus,
    MergeFieldKind, MergeFieldManifest,
};

type Payload<'v> = dyn FnMut(&EffectId, &[u8]) -> Result<bool, StorageError> + 'v;
/// Each indexed effect's id, status and payload.
type Effect<'v> = dyn FnMut(&EffectId, &str, &[u8]) -> Result<bool, StorageError> + 'v;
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

fn digest(bytes: &[u8]) -> Result<Digest, StorageError> {
    bytes.try_into().map_err(|_| invalid("merge digest"))
}

fn effect_id(fields: &mut Fields<'_>) -> Result<EffectId, StorageError> {
    digest(fields.fixed(std::mem::size_of::<EffectId>())?)
}

fn manifest_encode(manifest: &MergeFieldManifest, updated_ms: i64) -> Vec<u8> {
    let checkpoint = manifest.checkpoint.as_ref();
    Record::default()
        .text(manifest.kind.as_wire())
        .int(manifest.version)
        .opt_int(manifest.accepted_cursor)
        .opt_bytes(checkpoint.map(|reference| reference.hash.as_slice()))
        .opt_int(checkpoint.and_then(|reference| reference.through_cursor))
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
    let accepted_cursor = values.opt_int()?;
    let checkpoint = match (values.opt_bytes()?, values.opt_int()?) {
        (None, None) => None,
        (Some(hash), through_cursor) => Some(MergeCheckpointRef {
            hash: digest(hash)?,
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

/// A field's table, row and field, owned.
pub(crate) type FieldPlace = (String, String, String);

/// A stored checkpoint without its bytes: what its record holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CheckpointHead {
    pub(crate) kind: MergeFieldKind,
    pub(crate) hash: Digest,
    pub(crate) through_cursor: Option<i64>,
    pub(crate) size: usize,
    pub(crate) created_time: i64,
}

impl CheckpointHead {
    fn encode(&self) -> Vec<u8> {
        Record::default()
            .text(self.kind.as_wire())
            .bytes(&self.hash)
            .opt_int(self.through_cursor)
            .int(i64::try_from(self.size).unwrap_or(i64::MAX))
            .int(self.created_time)
            .into_bytes()
    }

    fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(bytes);
        Ok(Self {
            kind: kind(&mut values)?,
            hash: digest(values.bytes()?)?,
            through_cursor: values.opt_int()?,
            size: usize::try_from(values.int()?).map_err(|_| invalid("merge checkpoint size"))?,
            created_time: values.int()?,
        })
    }

    /// The checkpoint this head describes, holding `bytes`.
    pub(crate) fn checkpoint(
        self,
        (table, row_id, field): (String, String, String),
        bytes: Vec<u8>,
    ) -> MergeCheckpoint {
        MergeCheckpoint {
            table,
            row_id,
            field,
            kind: self.kind,
            hash: self.hash,
            through_cursor: self.through_cursor,
            bytes,
            created_time: self.created_time,
        }
    }
}

fn effect_encode(effect: &MergeEffectRecord) -> Vec<u8> {
    Record::default()
        .text(effect.kind.as_wire())
        .bytes(&effect.hash)
        .opt_value(effect.intent.as_ref())
        .text(effect.status.as_wire())
        .opt_int(effect.append_cursor)
        .bytes(&effect.payload)
        .into_bytes()
}

fn effect_decode(
    place: Place<'_>,
    created_time: i64,
    effect_id: EffectId,
    bytes: &[u8],
) -> Result<MergeEffectRecord, StorageError> {
    let mut values = Values::new(bytes);
    let kind = kind(&mut values)?;
    let hash = digest(values.bytes()?)?;
    let intent = values.opt_value()?;
    let status = MergeEffectStatus::decode(values.text_ref()?)
        .ok_or_else(|| invalid("merge effect status"))?;
    Ok(MergeEffectRecord {
        effect_id,
        table: place.table.to_owned(),
        row_id: place.row.to_owned(),
        field: place.field.to_owned(),
        kind,
        hash,
        intent,
        status,
        append_cursor: values.opt_int()?,
        payload: values.bytes()?.to_vec(),
        created_time,
    })
}

/// The effect's status and payload, without decoding the rest of it.
fn effect_payload(bytes: &[u8]) -> Result<(&str, &[u8]), StorageError> {
    let mut values = Values::new(bytes);
    values.text_ref()?;
    values.bytes()?;
    values.opt_bytes()?;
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

    /// Writes `head` as the checkpoint at `place`, dropping the chunks of the one it replaces:
    /// its own chunks are written after.
    pub(crate) fn checkpoint_head_write(&mut self, place: Place<'_>, head: &CheckpointHead) {
        let key = self.field_key(Table::MergeCheckpoint, place).into_bytes();
        self.write(key, head.encode());
        let chunks = self.field_key(Table::MergeCheckpointChunks, place);
        self.clear(&chunks);
    }

    pub(crate) fn checkpoint_chunk_write(
        &mut self,
        place: Place<'_>,
        ordinal: usize,
        bytes: &[u8],
    ) {
        let key = self
            .field_key(Table::MergeCheckpointChunks, place)
            .ordinal(ordinal as u64)
            .into_bytes();
        self.write(key, bytes.to_vec());
    }

    pub(crate) fn checkpoint_head_read(
        &mut self,
        place: Place<'_>,
    ) -> Result<Option<CheckpointHead>, StorageError> {
        let key = self.field_key(Table::MergeCheckpoint, place);
        self.read(key.as_bytes())?
            .map(|bytes| CheckpointHead::decode(&bytes))
            .transpose()
    }

    /// Hands each chunk of the checkpoint at `place` to `visit`, in order.
    pub(crate) fn checkpoint_chunks(
        &mut self,
        place: Place<'_>,
        visit: &mut dyn FnMut(&[u8]),
    ) -> Result<(), StorageError> {
        let prefix = self.field_key(Table::MergeCheckpointChunks, place);
        self.range(
            &prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |_, value| {
                visit(value);
                Ok(true)
            },
        )
    }

    /// The checkpoint at `place` with its bytes, read into one buffer of the size it records.
    pub(crate) fn checkpoint_read(
        &mut self,
        place: Place<'_>,
    ) -> Result<Option<MergeCheckpoint>, StorageError> {
        let Some(head) = self.checkpoint_head_read(place)? else {
            return Ok(None);
        };
        let mut bytes = Vec::with_capacity(head.size);
        self.checkpoint_chunks(place, &mut |chunk| bytes.extend_from_slice(chunk))?;
        if bytes.len() != head.size {
            return Err(invalid("merge checkpoint chunks"));
        }
        Ok(Some(head.checkpoint(
            (
                place.table.to_owned(),
                place.row.to_owned(),
                place.field.to_owned(),
            ),
            bytes,
        )))
    }

    fn staging_key(&self, identity: &str, owner: &[u8; 16]) -> Key {
        self.table(Table::MergeImageStaging)
            .text(identity)
            .fixed(owner)
    }

    /// Stages one verified chunk of an image under `owner`'s staging `id`. The first chunk an
    /// owner stages drops whatever an ended instance left staged.
    pub(crate) fn staging_write(
        &mut self,
        identity: &str,
        owner: &[u8; 16],
        id: &[u8; 16],
        ordinal: usize,
        bytes: &[u8],
    ) {
        if ordinal == 0 {
            let all = self.table(Table::MergeImageStaging).text(identity);
            let own = self.staging_key(identity, owner);
            self.delete_range(all.as_bytes().to_vec(), own.as_bytes().to_vec());
            self.delete_range(own.end(), all.end());
        }
        let key = self
            .staging_key(identity, owner)
            .fixed(id)
            .ordinal(ordinal as u64)
            .into_bytes();
        self.write(key, bytes.to_vec());
    }

    /// Hands each chunk `owner` staged under `id` to `visit`, in order.
    pub(crate) fn staging_chunks(
        &mut self,
        identity: &str,
        owner: &[u8; 16],
        id: &[u8; 16],
        visit: &mut dyn FnMut(&[u8]),
    ) -> Result<(), StorageError> {
        let prefix = self.staging_key(identity, owner).fixed(id);
        self.range(
            &prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |_, value| {
                visit(value);
                Ok(true)
            },
        )
    }

    pub(crate) fn staging_discard(&mut self, identity: &str, owner: &[u8; 16], id: &[u8; 16]) {
        let prefix = self.staging_key(identity, owner).fixed(id);
        self.clear(&prefix);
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

    /// Up to `limit` of `identity`'s checkpoint heads in key order, strictly after `after`, each
    /// with its place.
    pub(crate) fn checkpoints_after(
        &mut self,
        identity: &str,
        after: (&str, &str, &str),
        limit: usize,
    ) -> Result<Vec<(FieldPlace, CheckpointHead)>, StorageError> {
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
                out.push((place, CheckpointHead::decode(value)?));
                Ok(true)
            },
        )?;
        Ok(out)
    }

    fn effect_id_key(&self, place: Place<'_>, effect_id: &EffectId) -> Key {
        self.field_key(Table::MergeEffectsById, place)
            .fixed(effect_id)
    }

    fn effect_key(&self, place: Place<'_>, created_time: i64, effect_id: &EffectId) -> Key {
        self.field_key(Table::MergeEffects, place)
            .int(created_time)
            .fixed(effect_id)
    }

    fn effect_unplaced_key(
        &self,
        place: Place<'_>,
        created_time: i64,
        effect_id: &EffectId,
    ) -> Key {
        self.field_key(Table::MergeEffectsUnplaced, place)
            .int(created_time)
            .fixed(effect_id)
    }

    fn effect_applied_key(
        &self,
        place: Place<'_>,
        cursor: i64,
        created_time: i64,
        effect_id: &EffectId,
    ) -> Key {
        self.field_key(Table::MergeEffectsApplied, place)
            .int(cursor)
            .int(created_time)
            .fixed(effect_id)
    }

    /// Files `effect` under the index its status names, or takes it out of it.
    fn effect_index(&mut self, place: Place<'_>, effect: &MergeEffectRecord, held: bool) {
        let key = if unplaced(effect.status) {
            self.effect_unplaced_key(place, effect.created_time, &effect.effect_id)
        } else if let (MergeEffectStatus::Applied, Some(cursor)) =
            (effect.status, effect.append_cursor)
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
        effect_id: &EffectId,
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
        effect_id: &EffectId,
        from: &[MergeEffectStatus],
        status: MergeEffectStatus,
        cursor: Option<i64>,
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
            effect.append_cursor = Some(cursor);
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
        effect_id: &EffectId,
    ) -> Result<Option<MergeEffectRecord>, StorageError> {
        let Some(created_time) = self.effect_time(place, effect_id)? else {
            return Ok(None);
        };
        let key = self.effect_key(place, created_time, effect_id);
        self.read(key.as_bytes())?
            .map(|bytes| effect_decode(place, created_time, *effect_id, &bytes))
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
        after: Option<i64>,
        visit: &mut dyn FnMut(&[u8]) -> Result<(), StorageError>,
    ) -> Result<(), StorageError> {
        let applied = self.field_key(Table::MergeEffectsApplied, place);
        let start = after.map(|cursor| applied.clone().int(cursor).into_bytes());
        self.effects_indexed(
            place,
            &applied,
            start,
            &mut |fields| Ok(after != Some(fields.int()?)),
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
                    batch.push((entry, Some((own, effect_id(&mut fields)?))));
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
        after: (&str, &str, &str, &[u8]),
        limit: usize,
    ) -> Result<Vec<MergeEffectRecord>, StorageError> {
        let prefix = self.key(Table::MergeEffectsById, &[identity]);
        let after = prefix
            .clone()
            .text(after.0)
            .text(after.1)
            .text(after.2)
            .fixed(after.3)
            .into_bytes();
        let mut found = Vec::new();
        self.range(
            &prefix,
            Some(&after),
            lsm::Order::Asc,
            limit,
            &mut |mut fields, value| {
                let place = (fields.text()?, fields.text()?, fields.text()?);
                let effect_id = effect_id(&mut fields)?;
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
}
