//! A merge field's repository, each record under `[identity][table][row][field]…`:
//!
//! - manifest: `[MergeManifest]…` → the field's kind, version, accepted cursor and checkpoint;
//! - rendered: `[MergeRendered]…` → the manifest version and the value the field renders at it,
//!   written with every version, so a row read reads the value and never the field's history; a
//!   root text keeps none, its paged projection (`keyspace/pages.rs`) being its rendered copy;
//! - checkpoint: `[MergeCheckpoint]…` → its kind, hash, cursor, size, creation time and the id
//!   of the image holding its bytes;
//! - images: `[MergeImageChunks][identity][image id][ordinal]` → an image's bytes in the chunks
//!   they arrived in, so no write, copy or read holds an image in one record; a pull writes them as
//!   it verifies them, and the checkpoint that installs the image names them where they lie;
//! - image staging: `[MergeImageStaging][identity][owner][image id]` → empty, for each image a
//!   store instance (`owner`) is staging and no checkpoint names yet: what the write that would
//!   install it refuses, supersedes or loses goes with it, and staging under any other owner is
//!   left over from an instance that ended;
//! - learned: `[MergeLearned]…` → what the field learned beside the image its checkpoint holds,
//!   apart from the checkpoint so a pull that learns more never rewrites the image;
//! - effects: `[MergeEffects]…[created time][effect id]` → the effect, in append order,
//!   and `[MergeEffectsById]…[effect id]` → its created time, so an effect is found by id;
//!   `[MergeEffectsUnplaced]…[created time][effect id]` → empty, for each pending or accepted
//!   effect, and `[MergeEffectsApplied]…[append cursor][created time][effect id]` → empty, for
//!   each applied one, so a hydration reads only what its checkpoint does not cover.

use super::documents::{id_field, read_id};
use super::key::{Fields, Key};
use super::record::{Record, Values};
use super::table::Table;
use super::Keys;
use crate::error::StorageError;
use crate::store::FieldAt;
use crate::types::{
    Digest, EffectId, MergeCheckpointRef, MergeEffectRecord, MergeEffectStatus, MergeFieldKind,
    MergeFieldManifest,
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
    /// The image whose chunks hold the checkpoint's bytes.
    pub(crate) image: [u8; 16],
}

impl CheckpointHead {
    /// Refuses a head to stand at `at` whose key, creation time, or cursor is malformed. Whether
    /// the hash names the bytes is checked once, where they enter the store.
    pub(crate) fn check(&self, at: &crate::store::FieldAt<'_>) -> Result<(), StorageError> {
        crate::store::FieldAt::decode(at)?;
        if self.created_time < 0 || self.through_cursor.is_some_and(|cursor| cursor <= 0) {
            return Err(StorageError::Unsatisfiable(
                "merge checkpoint creation time or cursor is invalid".to_owned(),
            ));
        }
        Ok(())
    }

    fn encode(&self) -> Vec<u8> {
        Record::default()
            .text(self.kind.as_wire())
            .bytes(&self.hash)
            .opt_int(self.through_cursor)
            .int(i64::try_from(self.size).unwrap_or(i64::MAX))
            .int(self.created_time)
            .bytes(&self.image)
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
            image: values
                .bytes()?
                .try_into()
                .map_err(|_| invalid("merge checkpoint image"))?,
        })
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
    /// The prefix of `place`'s records in `table`: its identity, table and field by their
    /// ordinals and its row as a document key holds it ([`super::documents::id_field`]).
    pub(crate) fn place(&self, table: Table, place: Place<'_>) -> Result<Key, StorageError> {
        let key = self.table_named(self.scoped(table, place.identity)?, place.table)?;
        self.field_named(id_field(key, place.table, place.row), place.field)
    }

    /// `prefix` with a field's table, row and field after it, as [`Self::place`] files them.
    fn place_after(
        &self,
        prefix: Key,
        (table, row, field): (&str, &str, &str),
    ) -> Result<Key, StorageError> {
        let key = self.table_named(prefix, table)?;
        self.field_named(id_field(key, table, row), field)
    }

    /// The table, row and field a key's next fields name, as [`Self::place`] files them.
    fn place_of(&self, fields: &mut Fields<'_>) -> Result<FieldPlace, StorageError> {
        let table = self.table_of(fields)?;
        let row = read_id(fields, &table)?;
        Ok((table, row, self.field_of(fields)?))
    }

    pub(crate) fn manifest_write(
        &mut self,
        identity: &str,
        manifest: &MergeFieldManifest,
        updated_ms: i64,
    ) -> Result<(), StorageError> {
        let key = self
            .place(
                Table::MergeManifest,
                Place {
                    identity,
                    table: &manifest.table,
                    row: &manifest.row_id,
                    field: &manifest.field,
                },
            )?
            .into_bytes();
        self.write(key, manifest_encode(manifest, updated_ms));
        Ok(())
    }

    pub(crate) fn manifest_read(
        &mut self,
        place: Place<'_>,
    ) -> Result<Option<MergeFieldManifest>, StorageError> {
        let key = self.place(Table::MergeManifest, place)?;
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
        let prefix = id_field(
            self.table_named(self.scoped(Table::MergeManifest, identity)?, table)?,
            table,
            row,
        );
        let keys = &*self;
        let mut out = Vec::new();
        self.range(
            &prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, value| {
                let field = keys.field_of(&mut fields)?;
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
        let key = self.place(Table::MergeRendered, place)?;
        let mut rendered = None;
        self.read_with(key.as_bytes(), &mut |bytes| {
            let mut values = Values::new(bytes);
            rendered = Some(
                values
                    .int()
                    .and_then(|version| Ok((version, values.value()?))),
            );
        })?;
        rendered.transpose()
    }

    /// The manifest version the field's rendered copy stands at, its value left undecoded.
    pub(crate) fn rendered_version(
        &mut self,
        place: Place<'_>,
    ) -> Result<Option<i64>, StorageError> {
        let key = self.place(Table::MergeRendered, place)?;
        let mut version = None;
        self.read_with(key.as_bytes(), &mut |bytes| {
            version = Some(Values::new(bytes).int());
        })?;
        version.transpose()
    }

    pub(crate) fn rendered_write(
        &mut self,
        place: Place<'_>,
        version: i64,
        value: &value::Value,
    ) -> Result<(), StorageError> {
        let key = self.place(Table::MergeRendered, place)?.into_bytes();
        let record = Record::default().int(version).value(value);
        self.write(key, record.into_bytes());
        Ok(())
    }

    /// Up to `limit` of `identity`'s manifests in key order, strictly after `after`.
    pub(crate) fn manifests_after(
        &mut self,
        identity: &str,
        after: Option<(&str, &str, &str)>,
        bytes: usize,
    ) -> Result<Vec<MergeFieldManifest>, StorageError> {
        let prefix = self.scoped(Table::MergeManifest, identity)?;
        let after = after
            .map(|place| self.place_after(prefix.clone(), place).map(Key::into_bytes))
            .transpose()?;
        let keys = &*self;
        let mut out = Vec::new();
        let mut held = 0usize;
        self.range(
            &prefix,
            after.as_deref(),
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, value| {
                let (table, row, field) = keys.place_of(&mut fields)?;
                held = held.saturating_add(table.len() + row.len() + field.len() + value.len());
                out.push(manifest_decode(table, row, field, value)?);
                Ok(held < bytes)
            },
        )?;
        Ok(out)
    }

    /// Writes `head` as the checkpoint at `place`. The image it names is no longer staged; the
    /// image of the checkpoint it replaces, if another, goes.
    pub(crate) fn checkpoint_head_write(
        &mut self,
        place: Place<'_>,
        owner: &[u8; 16],
        head: &CheckpointHead,
    ) -> Result<(), StorageError> {
        if let Some(replaced) = self.checkpoint_head_read(place)? {
            if replaced.image != head.image {
                self.image_clear(place.identity, &replaced.image)?;
            }
        }
        let key = self.place(Table::MergeCheckpoint, place)?.into_bytes();
        self.write(key, head.encode());
        self.staging_unmark(place.identity, owner, &head.image)
    }

    pub(crate) fn checkpoint_head_read(
        &mut self,
        place: Place<'_>,
    ) -> Result<Option<CheckpointHead>, StorageError> {
        let key = self.place(Table::MergeCheckpoint, place)?;
        let mut head = None;
        self.read_with(key.as_bytes(), &mut |bytes| {
            head = Some(CheckpointHead::decode(bytes));
        })?;
        head.transpose()
    }

    fn image_key(&self, identity: &str, image: &[u8; 16]) -> Result<Key, StorageError> {
        Ok(self.scoped(Table::MergeImageChunks, identity)?.fixed(image))
    }

    pub(crate) fn image_chunk_write(
        &mut self,
        identity: &str,
        image: &[u8; 16],
        ordinal: usize,
        bytes: &[u8],
    ) -> Result<(), StorageError> {
        let key = self
            .image_key(identity, image)?
            .ordinal(ordinal as u64)
            .into_bytes();
        self.write(key, bytes.to_vec());
        Ok(())
    }

    /// Hands the chunks of `image` from ordinal `from` to `visit`, in order, borrowed where the
    /// engine keeps them, while `visit` answers `true`. An image is read once and in order, so
    /// the engine's cache passes its chunks by.
    pub(crate) fn image_chunks_from(
        &mut self,
        identity: &str,
        image: &[u8; 16],
        from: u64,
        visit: &mut dyn FnMut(&[u8]) -> Result<bool, StorageError>,
    ) -> Result<(), StorageError> {
        let prefix = self.image_key(identity, image)?;
        let after = (from > 0).then(|| prefix.clone().ordinal(from - 1).into_bytes());
        self.range_as(
            &prefix,
            after.as_deref(),
            lsm::Order::Asc,
            usize::MAX,
            lsm::Admit::Pass,
            &mut |_, value| visit(value),
        )
    }

    /// Hands each chunk of `image` to `visit`, in order, borrowed where the engine keeps it, until
    /// `visit` fails.
    pub(crate) fn image_chunks(
        &mut self,
        identity: &str,
        image: &[u8; 16],
        visit: &mut dyn FnMut(&[u8]) -> Result<(), StorageError>,
    ) -> Result<(), StorageError> {
        let prefix = self.image_key(identity, image)?;
        self.range_as(
            &prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            lsm::Admit::Pass,
            &mut |_, value| {
                visit(value)?;
                Ok(true)
            },
        )
    }

    pub(crate) fn image_clear(
        &mut self,
        identity: &str,
        image: &[u8; 16],
    ) -> Result<(), StorageError> {
        let prefix = self.image_key(identity, image)?;
        self.clear(&prefix);
        Ok(())
    }

    fn staging_key(&self, identity: &str, owner: &[u8; 16]) -> Result<Key, StorageError> {
        Ok(self
            .scoped(Table::MergeImageStaging, identity)?
            .fixed(owner))
    }

    /// Marks `image` as staged by `owner`, and drops every image staged by any other owner: a
    /// store instance that ended left them, and no checkpoint names them.
    pub(crate) fn staging_mark(
        &mut self,
        identity: &str,
        owner: &[u8; 16],
        image: &[u8; 16],
    ) -> Result<(), StorageError> {
        let all = self.scoped(Table::MergeImageStaging, identity)?;
        let own = self.staging_key(identity, owner)?;
        let skip = all.as_bytes().len();
        let mut left = Vec::new();
        for (lower, upper) in [
            (all.as_bytes().to_vec(), own.as_bytes().to_vec()),
            (own.end(), all.end()),
        ] {
            self.visit(
                std::ops::Bound::Included(lower.as_slice()),
                std::ops::Bound::Excluded(upper.as_slice()),
                lsm::Order::Asc,
                usize::MAX,
                &mut |key, _| left.push(key.get(skip..).unwrap_or_default().to_vec()),
            )?;
            self.delete_range(lower, upper);
        }
        for marker in left {
            if let Some(Ok(image)) = marker.get(16..32).map(<[u8; 16]>::try_from) {
                self.image_clear(identity, &image)?;
            }
        }
        let key = self.staging_key(identity, owner)?.fixed(image).into_bytes();
        self.write(key, Vec::new());
        Ok(())
    }

    pub(crate) fn staging_unmark(
        &mut self,
        identity: &str,
        owner: &[u8; 16],
        image: &[u8; 16],
    ) -> Result<(), StorageError> {
        let key = self.staging_key(identity, owner)?.fixed(image).into_bytes();
        self.delete(key);
        Ok(())
    }

    pub(crate) fn learned_read(
        &mut self,
        place: Place<'_>,
    ) -> Result<Option<Vec<u8>>, StorageError> {
        let key = self.place(Table::MergeLearned, place)?;
        self.read(key.as_bytes())
    }

    /// Keeps `learned` beside the field's checkpoint, or drops what was kept when it is `None`.
    pub(crate) fn learned_write(
        &mut self,
        place: Place<'_>,
        learned: Option<&[u8]>,
    ) -> Result<(), StorageError> {
        let key = self.place(Table::MergeLearned, place)?.into_bytes();
        match learned {
            Some(learned) => self.write(key, learned.to_vec()),
            None => self.delete(key),
        }
        Ok(())
    }

    /// Up to `limit` of `identity`'s checkpoint heads in key order, strictly after `after`, each
    /// with its place.
    pub(crate) fn checkpoints_after(
        &mut self,
        identity: &str,
        after: (&str, &str, &str),
        limit: usize,
    ) -> Result<Vec<(FieldPlace, CheckpointHead)>, StorageError> {
        let prefix = self.scoped(Table::MergeCheckpoint, identity)?;
        let after = self.place_after(prefix.clone(), after)?.into_bytes();
        let keys = &*self;
        let mut out = Vec::new();
        self.range(
            &prefix,
            Some(&after),
            lsm::Order::Asc,
            limit,
            &mut |mut fields, value| {
                let place = keys.place_of(&mut fields)?;
                out.push((place, CheckpointHead::decode(value)?));
                Ok(true)
            },
        )?;
        Ok(out)
    }

    fn effect_id_key(&self, place: Place<'_>, effect_id: &EffectId) -> Result<Key, StorageError> {
        Ok(self.place(Table::MergeEffectsById, place)?.fixed(effect_id))
    }

    fn effect_key(
        &self,
        place: Place<'_>,
        created_time: i64,
        effect_id: &EffectId,
    ) -> Result<Key, StorageError> {
        Ok(self
            .place(Table::MergeEffects, place)?
            .int(created_time)
            .fixed(effect_id))
    }

    fn effect_unplaced_key(
        &self,
        place: Place<'_>,
        created_time: i64,
        effect_id: &EffectId,
    ) -> Result<Key, StorageError> {
        Ok(self
            .place(Table::MergeEffectsUnplaced, place)?
            .int(created_time)
            .fixed(effect_id))
    }

    fn effect_applied_key(
        &self,
        place: Place<'_>,
        cursor: i64,
        created_time: i64,
        effect_id: &EffectId,
    ) -> Result<Key, StorageError> {
        Ok(self
            .place(Table::MergeEffectsApplied, place)?
            .int(cursor)
            .int(created_time)
            .fixed(effect_id))
    }

    /// Files `effect` under the index its status names, or takes it out of it.
    fn effect_index(
        &mut self,
        place: Place<'_>,
        effect: &MergeEffectRecord,
        held: bool,
    ) -> Result<(), StorageError> {
        let key = if unplaced(effect.status) {
            self.effect_unplaced_key(place, effect.created_time, &effect.effect_id)?
        } else if let (MergeEffectStatus::Applied, Some(cursor)) =
            (effect.status, effect.append_cursor)
        {
            self.effect_applied_key(place, cursor, effect.created_time, &effect.effect_id)?
        } else {
            return Ok(());
        };
        if held {
            self.write(key.into_bytes(), Vec::new());
        } else {
            self.delete(key.into_bytes());
        }
        Ok(())
    }

    fn effect_time(
        &mut self,
        place: Place<'_>,
        effect_id: &EffectId,
    ) -> Result<Option<i64>, StorageError> {
        let key = self.effect_id_key(place, effect_id)?;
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
        let by_id = self.effect_id_key(place, &effect.effect_id)?.into_bytes();
        self.write(
            by_id,
            Record::default().int(effect.created_time).into_bytes(),
        );
        let key = self
            .effect_key(place, effect.created_time, &effect.effect_id)?
            .into_bytes();
        self.write(key, effect_encode(effect));
        self.effect_index(place, effect, true)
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
            self.effect_index(place, &effect, false)?;
        }
        effect.status = status;
        if let Some(cursor) = cursor {
            effect.append_cursor = Some(cursor);
        }
        let key = self
            .effect_key(place, effect.created_time, effect_id)?
            .into_bytes();
        self.write(key, effect_encode(&effect));
        if !both {
            self.effect_index(place, &effect, true)?;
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
        let key = self.effect_key(place, created_time, effect_id)?;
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
        let index = self.place(Table::MergeEffectsUnplaced, place)?;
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
        let applied = self.place(Table::MergeEffectsApplied, place)?;
        let start = after.map(|cursor| applied.clone().int(cursor).into_bytes());
        self.effects_indexed(
            place,
            &applied,
            start,
            &mut |fields| Ok(after != Some(fields.int()?)),
            &mut |_, _, payload| visit(payload).map(|()| true),
        )?;
        let unplaced = self.place(Table::MergeEffectsUnplaced, place)?;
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
        let effects = self.place(Table::MergeEffects, place)?;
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

    /// `identity`'s effects in (table, row, field, id) order, strictly after `after`, until
    /// their keys reach `bytes` (at least one).
    pub(crate) fn effects_after(
        &mut self,
        identity: &str,
        after: (&str, &str, &str, &[u8]),
        bytes: usize,
    ) -> Result<Vec<MergeEffectRecord>, StorageError> {
        let prefix = self.scoped(Table::MergeEffectsById, identity)?;
        let after = self
            .place_after(prefix.clone(), (after.0, after.1, after.2))?
            .fixed(after.3)
            .into_bytes();
        let keys = &*self;
        let mut found = Vec::new();
        let mut held = 0usize;
        self.range(
            &prefix,
            Some(&after),
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, value| {
                let place = keys.place_of(&mut fields)?;
                let effect_id = effect_id(&mut fields)?;
                held = held.saturating_add(place.0.len() + place.1.len() + place.2.len() + 40);
                found.push((place, effect_id, Values::new(value).int()?));
                Ok(held < bytes)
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
            let key = self.effect_key(place, created_time, &effect_id)?;
            let bytes = self
                .read(key.as_bytes())?
                .ok_or_else(|| invalid("merge effect by id"))?;
            out.push(effect_decode(place, created_time, effect_id, &bytes)?);
        }
        Ok(out)
    }
}
