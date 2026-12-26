//! docs/spec/storage/layout.md, `OriginLog`

use super::Keys;
use super::key::{Fields, Key};
use super::names::Kind;
use super::record::{Record, Values};
use super::table::Table;
use crate::error::StorageError;
use crate::types::{OriginKind, OriginRecord, Residue};

fn record_decode(
    identity_key: String,
    kind: i64,
    record_key: Vec<u8>,
    bytes: &[u8],
) -> Result<OriginRecord, StorageError> {
    Ok(OriginRecord {
        identity_key,
        kind,
        record_key,
        payload: Values::new(bytes).bytes()?.to_vec(),
    })
}

const RECORD_BYTES: u8 = 0xFF;

/// docs/spec/storage/layout.md, `OriginLog`
const PUSHED: u64 = 0;

/// docs/spec/storage/layout.md, `OriginLog`
pub(crate) type Kinds<'v> = dyn FnMut(i64, &[u8]) -> Result<(), StorageError> + 'v;

/// docs/spec/storage/layout.md, `OriginLog`
pub(crate) type Frames<'v> = dyn FnMut(Vec<u8>, &[u8]) -> Result<(), StorageError> + 'v;

fn record_key(fields: &mut Fields<'_>) -> Result<Vec<u8>, StorageError> {
    if fields.rest().first() == Some(&RECORD_BYTES) {
        fields.tag()?;
        return fields.bytes();
    }
    Ok(fields.packed()?.into_bytes())
}

/// docs/spec/storage/layout.md, `OriginLog`
fn record_spelled(key: Key, record_key: &[u8]) -> Key {
    match std::str::from_utf8(record_key) {
        Ok(text) => key.packed(text),
        Err(_) => key.tag(RECORD_BYTES).bytes(record_key),
    }
}

/// docs/spec/storage/layout.md, `OriginLog`
pub(crate) fn framed_key(room: &str, mutation_id: &[u8]) -> Vec<u8> {
    let mut key = Vec::with_capacity(room.len() + 1 + mutation_id.len());
    key.extend_from_slice(room.as_bytes());
    key.push(0);
    key.extend_from_slice(mutation_id);
    key
}

/// docs/spec/storage/layout.md, `OriginLog`
fn framed_split(record_key: &[u8]) -> Result<(&str, &[u8]), StorageError> {
    let at = record_key
        .iter()
        .position(|byte| *byte == 0)
        .ok_or_else(unroomed)?;
    let room = record_key
        .get(..at)
        .and_then(|room| std::str::from_utf8(room).ok())
        .ok_or_else(unroomed)?;
    Ok((room, record_key.get(at + 1..).unwrap_or_default()))
}

/// docs/spec/storage/layout.md, `OriginLog`
fn kind_and_key(fields: &mut Fields<'_>) -> Result<(i64, Vec<u8>), StorageError> {
    let lead = fields.ordinal()?;
    if lead == PUSHED {
        let record_key = record_key(fields)?;
        return Ok((fields.ordinal()?.cast_signed(), record_key));
    }
    let kind = lead.cast_signed();
    if OriginKind::decode(kind).is_ok_and(OriginKind::roomed) {
        let room = fields.packed()?;
        return Ok((kind, framed_key(&room, &record_key(fields)?)));
    }
    Ok((kind, record_key(fields)?))
}

/// docs/spec/storage/layout.md, `OriginLog`
#[cold]
#[optimize(size)]
#[inline(never)]
fn unroomed() -> StorageError {
    StorageError::Invariant("a push's frames record names no room".to_owned())
}

/// docs/spec/storage/layout.md, `OriginLog`
#[cold]
#[optimize(size)]
#[inline(never)]
fn grouped() -> StorageError {
    StorageError::Invariant("a push's Origin kind is no range of its own".to_owned())
}

impl Keys<'_> {
    fn origin_generation(&self, generation: i64) -> Key {
        self.table(Table::Origin)
            .ordinal(generation.cast_unsigned())
    }

    fn origin_identity(&self, generation: i64, identity: &str) -> Result<Key, StorageError> {
        Ok(self
            .origin_generation(generation)
            .ordinal(self.ordinal(Kind::Identity, identity)?))
    }

    /// docs/spec/storage/layout.md, `OriginLog`
    pub(crate) fn origin_key(
        &self,
        generation: i64,
        identity: &str,
        kind: i64,
        record_key: &[u8],
    ) -> Result<Key, StorageError> {
        let identity = self.origin_identity(generation, identity)?;
        Ok(if OriginKind::pushes(kind) {
            record_spelled(identity.ordinal(PUSHED), record_key).ordinal(kind.cast_unsigned())
        } else if OriginKind::decode(kind).is_ok_and(OriginKind::roomed) {
            let (room, mutation_id) = framed_split(record_key)?;
            record_spelled(
                identity.ordinal(kind.cast_unsigned()).packed(room),
                mutation_id,
            )
        } else {
            record_spelled(identity.ordinal(kind.cast_unsigned()), record_key)
        })
    }

    /// docs/spec/storage/layout.md, `OriginLog`
    fn origin_kind(&self, generation: i64, identity: &str, kind: i64) -> Result<Key, StorageError> {
        if OriginKind::pushes(kind) {
            return Err(grouped());
        }
        Ok(self
            .origin_identity(generation, identity)?
            .ordinal(kind.cast_unsigned()))
    }

    /// docs/spec/storage/layout.md, `OriginLog`
    fn origin_pushed(&self, generation: i64, identity: &str) -> Result<Key, StorageError> {
        Ok(self.origin_identity(generation, identity)?.ordinal(PUSHED))
    }

    /// docs/spec/storage/layout.md, `OriginLog`
    pub(super) fn origin_rows(
        &self,
        identity: &str,
        mutation_id: &str,
    ) -> Result<Key, StorageError> {
        let pushed = self.origin_pushed(self.generation, identity)?;
        Ok(record_spelled(pushed, mutation_id.as_bytes()))
    }

    /// docs/spec/storage/layout.md, `OriginLog`
    pub(crate) fn origin_pushes(
        &self,
        generation: i64,
        identity: &str,
    ) -> Result<super::table::Entries, StorageError> {
        self.entries_under(&self.origin_pushed(generation, identity)?)
    }

    /// docs/spec/storage/layout.md, `OriginLog`
    pub(crate) fn origin_push(
        &mut self,
        generation: i64,
        identity: &str,
        mutation_id: &str,
        visit: &mut Kinds<'_>,
    ) -> Result<(), StorageError> {
        #[cfg(feature = "counters")]
        crate::Walked::read();
        let prefix = record_spelled(
            self.origin_pushed(generation, identity)?,
            mutation_id.as_bytes(),
        );
        self.range(
            prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, value| {
                let kind = fields.ordinal()?.cast_signed();
                visit(kind, Values::new(value).bytes()?)?;
                Ok(true)
            },
        )
    }

    pub(crate) fn origin_write(
        &mut self,
        generation: i64,
        record: &OriginRecord,
    ) -> Result<(), StorageError> {
        self.origin_put(
            generation,
            (&record.identity_key, record.kind, &record.record_key),
            &|value| value.bytes(&record.payload),
        )
    }

    pub(crate) fn origin_put(
        &mut self,
        generation: i64,
        (identity, kind, record_key): (&str, i64, &[u8]),
        value: &dyn Fn(Record) -> Record,
    ) -> Result<(), StorageError> {
        let key = self.origin_key(generation, identity, kind, record_key)?;
        self.write_record(key, value);
        Ok(())
    }

    pub(crate) fn origin_delete(
        &mut self,
        generation: i64,
        identity: &str,
        kind: i64,
        record_key: &[u8],
    ) -> Result<(), StorageError> {
        let key = self
            .origin_key(generation, identity, kind, record_key)?
            .into_bytes();
        self.delete(key);
        Ok(())
    }

    pub(crate) fn origin_entries(
        &self,
        generation: i64,
        identity: &str,
        kind: i64,
    ) -> Result<super::table::Entries, StorageError> {
        self.entries_under(&self.origin_kind(generation, identity, kind)?)
    }

    pub(crate) fn origin_clear(
        &mut self,
        generation: i64,
        identity: &str,
        kind: i64,
    ) -> Result<(), StorageError> {
        let prefix = self.origin_kind(generation, identity, kind)?;
        let cleared = self.clear_held(&prefix);
        self.done(prefix.into());
        cleared
    }

    pub(crate) fn origin_read(
        &mut self,
        generation: i64,
        identity: &str,
        kind: i64,
        record_key: &[u8],
    ) -> Result<Option<OriginRecord>, StorageError> {
        #[cfg(feature = "counters")]
        crate::Walked::read();
        let key = self.origin_key(generation, identity, kind, record_key)?;
        self.decoded(key, |bytes| {
            record_decode(identity.to_owned(), kind, record_key.to_vec(), bytes)
        })
    }

    /// docs/spec/sync/peers.yaml, Switched
    pub(crate) fn origin_standing(
        &mut self,
        identity: &str,
        record_key: &[u8],
    ) -> Result<Option<Residue>, StorageError> {
        #[cfg(feature = "counters")]
        crate::Walked::read();
        let kind = OriginKind::RemoteProjection as i64;
        let key = self.origin_key(self.generation, identity, kind, record_key)?;
        self.decoded(key, |record| Residue::leading(Values::new(record).bytes()?))
    }

    /// docs/spec/storage/lsm.yaml, Point
    pub(crate) fn origin_read_many(
        &mut self,
        (generation, identity, kind): (i64, &str, i64),
        record_keys: &[Vec<u8>],
        visit: &mut dyn FnMut(usize, OriginRecord) -> Result<(), StorageError>,
    ) -> Result<(), StorageError> {
        let mut keys = record_keys
            .iter()
            .enumerate()
            .map(|(at, record_key)| {
                self.origin_key(generation, identity, kind, record_key)
                    .map(|key| (key, at))
            })
            .collect::<Result<Vec<_>, _>>()?;
        keys.sort_unstable_by(|(left, _), (right, _)| left.as_bytes().cmp(right.as_bytes()));
        let spelled: Vec<&[u8]> = keys.iter().map(|(key, _)| key.as_bytes()).collect();
        let mut failed = None;
        self.read_many(&spelled, &mut |sorted, bytes| {
            if failed.is_some() {
                return;
            }
            let Some((at, record_key)) = keys
                .get(sorted)
                .and_then(|&(_, at)| Some((at, record_keys.get(at)?)))
            else {
                return;
            };
            let read = record_decode(identity.to_owned(), kind, record_key.clone(), bytes)
                .and_then(|record| visit(at, record));
            if let Err(error) = read {
                failed = Some(error);
            }
        })?;
        drop(spelled);
        for (key, _) in keys {
            self.done(key.into());
        }
        failed.map_or(Ok(()), Err)
    }

    /// docs/spec/storage/outbox.md, Base
    pub(crate) fn origin_held<T>(
        &mut self,
        generation: i64,
        (identity, kind, record_key): (&str, i64, &[u8]),
        decode: &mut dyn FnMut(&[u8]) -> Result<T, StorageError>,
    ) -> Result<Option<T>, StorageError> {
        #[cfg(feature = "counters")]
        crate::Walked::read();
        let key = self.origin_key(generation, identity, kind, record_key)?;
        let mut decoded = None;
        self.recorded(super::recorded::Slot::Origin, key, &mut |bytes| {
            decoded = Some(decode(Values::new(bytes).bytes()?)?);
            Ok(())
        })?;
        Ok(decoded)
    }

    pub(crate) fn origin_bytes_read(
        &mut self,
        identity: &str,
        kind: i64,
        record_key: &[u8],
    ) -> Result<Option<Vec<u8>>, StorageError> {
        let mut payload = None;
        self.origin_payload(identity, kind, record_key, &mut |bytes| {
            payload = Some(bytes.to_vec());
            Ok(())
        })?;
        Ok(payload)
    }

    pub(crate) fn origin_payload(
        &mut self,
        identity: &str,
        kind: i64,
        record_key: &[u8],
        visit: &mut dyn FnMut(&[u8]) -> Result<(), StorageError>,
    ) -> Result<bool, StorageError> {
        #[cfg(feature = "counters")]
        crate::Walked::read();
        let key = self.origin_key(self.generation, identity, kind, record_key);
        let mut visited = Ok(false);
        self.read_with(key?, &mut |bytes| {
            visited = Values::new(bytes)
                .bytes()
                .and_then(|payload| Values::new(payload).bytes())
                .and_then(|payload| visit(payload).map(|()| true));
        })?;
        visited
    }

    /// docs/spec/storage/layout.md, `OriginLog`; docs/spec/sync/peers.yaml, Superseded
    pub(crate) fn origin_room(
        &self,
        generation: i64,
        identity: &str,
        room: &str,
        visit: &mut Frames<'_>,
    ) -> Result<(), StorageError> {
        let prefix = self
            .origin_kind(generation, identity, OriginKind::PushFrames as i64)?
            .packed(room);
        self.range(
            prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, value| {
                #[cfg(feature = "counters")]
                crate::FRAMED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let mutation_id = record_key(&mut fields)?;
                visit(mutation_id, Values::new(value).bytes()?)?;
                Ok(true)
            },
        )
    }

    pub(crate) fn origin_page(
        &mut self,
        generation: i64,
        after: (&str, i64, &[u8]),
        limit: usize,
        bytes: usize,
    ) -> Result<Vec<OriginRecord>, StorageError> {
        let prefix = self.origin_generation(generation);
        let after = self
            .origin_key(generation, after.0, after.1, after.2)?
            .into_bytes();
        let keys = &*self;
        let mut out = Vec::new();
        let mut held = 0usize;
        self.range(
            prefix,
            Some(&after),
            lsm::Order::Asc,
            limit,
            &mut |mut fields, value| {
                let identity = keys.identity_of(&mut fields)?;
                let (kind, record_key) = kind_and_key(&mut fields)?;
                out.push(record_decode(identity, kind, record_key, value)?);
                held = held.saturating_add(value.len());
                Ok(held < bytes)
            },
        )?;
        Ok(out)
    }

    pub(crate) fn origin_delete_page(
        &mut self,
        generation: i64,
        kind: Option<i64>,
        bytes: usize,
    ) -> Result<usize, StorageError> {
        let mut doomed = Vec::new();
        let mut held = 0usize;
        match kind {
            None => {
                let queue = Self::queue_at(self.origin_generation(generation), generation);
                let keys = &*self;
                self.queue_range(
                    &queue,
                    None,
                    lsm::Order::Asc,
                    usize::MAX,
                    &mut |mut fields, _| {
                        let identity = keys.identity_of(&mut fields)?;
                        let (kind, record_key) = kind_and_key(&mut fields)?;
                        let record = (identity, kind, record_key);
                        held = held.saturating_add(record.0.len() + record.2.len() + 8);
                        doomed.push(record);
                        Ok(held < bytes)
                    },
                )?;
            }
            Some(kind) => {
                for identity in self.origin_identities(generation)? {
                    let prefix = self.origin_kind(generation, &identity, kind)?;
                    self.range(
                        prefix,
                        None,
                        lsm::Order::Asc,
                        usize::MAX,
                        &mut |mut fields, _| {
                            let record_key = record_key(&mut fields)?;
                            held = held.saturating_add(identity.len() + record_key.len() + 8);
                            doomed.push((identity.clone(), kind, record_key));
                            Ok(held < bytes)
                        },
                    )?;
                    if held >= bytes {
                        break;
                    }
                }
            }
        }
        for (identity, held, record_key) in &doomed {
            self.origin_delete(generation, identity, *held, record_key)?;
        }
        if let (None, Some((identity, held, record_key))) = (kind, doomed.last()) {
            let last = self.origin_key(generation, identity, *held, record_key)?;
            let queue = Self::queue_at(self.origin_generation(generation), generation);
            self.queue_past(&queue, last.as_bytes());
        }
        Ok(doomed.len())
    }

    /// docs/spec/storage/layout.md, `OriginLog`; docs/spec/storage/migration.md, Policy
    pub(crate) fn origin_cuts(&mut self, generation: i64) -> Result<Vec<Vec<u8>>, StorageError> {
        let mut cut = Vec::new();
        for identity in self.origin_identities(generation)? {
            let prefix = self.origin_pushed(generation, &identity)?;
            self.range(
                prefix,
                None,
                lsm::Order::Asc,
                usize::MAX,
                &mut |mut fields, _| {
                    let mutation_id = record_key(&mut fields)?;
                    if fields.ordinal()?.cast_signed() == OriginKind::PushCut as i64 {
                        cut.push(mutation_id);
                    }
                    Ok(true)
                },
            )?;
        }
        Ok(cut)
    }

    pub(crate) fn origin_kind_has(
        &mut self,
        generation: i64,
        kind: i64,
    ) -> Result<bool, StorageError> {
        for identity in self.origin_identities(generation)? {
            let prefix = self.origin_kind(generation, &identity, kind)?;
            if self.held(&prefix)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn origin_identities(&mut self, generation: i64) -> Result<Vec<String>, StorageError> {
        let scope = self.origin_generation(generation);
        let mut from = scope.as_bytes().to_vec();
        let mut identities = Vec::new();
        loop {
            let mut found = None;
            self.range_from(
                &scope,
                &from,
                None,
                lsm::Order::Asc,
                1,
                lsm::Admit::Cache,
                &mut |mut fields, _| {
                    found = Some(fields.ordinal()?);
                    Ok(false)
                },
            )?;
            let Some(ordinal) = found else {
                return Ok(identities);
            };
            from = scope.clone().ordinal(ordinal).end();
            identities.push(self.named(Kind::Identity, ordinal)?);
        }
    }

    pub(crate) fn origin_identity_clear(&mut self, identity: &str) -> Result<(), StorageError> {
        let table = self.table(Table::Origin);
        let mut from = table.as_bytes().to_vec();
        loop {
            let mut generation = None;
            self.range_from(
                &table,
                &from,
                None,
                lsm::Order::Asc,
                1,
                lsm::Admit::Cache,
                &mut |mut fields, _| {
                    generation = Some(fields.ordinal()?.cast_signed());
                    Ok(false)
                },
            )?;
            let Some(generation) = generation else {
                return Ok(());
            };
            let scope = self.origin_generation(generation);
            let scope_identity = self.origin_identity(generation, identity)?;
            self.clear(&scope_identity);
            from = scope.end();
        }
    }
}
