//! docs/spec/storage/layout.md, Contents

use std::borrow::Cow;
use std::ops::ControlFlow;

use super::Keys;
use super::codec::{Field, Record as Stored, space};
use super::fronts::Queue;
use super::key::{Fields, Key};
use super::names::Kind;
use super::record::{Record, Values};
use super::table::Table;
use crate::arena::Runs;
use crate::error::StorageError;

pub(crate) const NEXT_CONTENT_KEY: &str = "next_content";
pub(crate) const ARENAS_KEY: &str = "arenas";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Content {
    pub(crate) id: u64,
    pub(crate) size: u64,
    pub(crate) holders: u64,
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn invalid(what: &'static str) -> StorageError {
    StorageError::corrupt(what, "an invalid stored value".to_owned())
}

/// docs/spec/storage/layout.md, Contents
#[derive(Clone, Copy)]
pub(crate) struct Sha([u8; 32]);

/// docs/spec/storage/layout.md, Contents
#[derive(Clone, Copy)]
pub(crate) struct Serial(u64);

impl Field<'_> for Sha {
    fn put(&self, key: Key) -> Key {
        key.fixed(&self.0)
    }

    fn take(fields: &mut Fields<'_>) -> Option<Self> {
        fields.fixed(32).ok()?.try_into().ok().map(Self)
    }
}

impl Field<'_> for Serial {
    fn put(&self, key: Key) -> Key {
        key.fixed(&self.0.to_be_bytes())
    }

    fn take(fields: &mut Fields<'_>) -> Option<Self> {
        let bytes = fields.fixed(8).ok()?.try_into().ok()?;
        Some(Self(u64::from_be_bytes(bytes)))
    }
}

impl Stored for Sha {
    fn encode(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.0);
    }

    fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        bytes
            .try_into()
            .map(Self)
            .map_err(|_| invalid("a file hold"))
    }
}

space!(FileContents = Table::FileContents, Sha => Content);
space!(FileBodies = Table::FileBodies, Serial => Body);
space!(FileHolds = Table::FileHolds, (i64, u64, Cow<'k, str>) => Sha);

impl Stored for Content {
    fn encode(&self, out: &mut Vec<u8>) {
        *out = Record::extending(std::mem::take(out))
            .int(self.id.cast_signed())
            .int(self.size.cast_signed())
            .int(self.holders.cast_signed())
            .into_bytes();
    }

    fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(bytes);
        Ok(Self {
            id: values.int()?.cast_unsigned(),
            size: values.int()?.cast_unsigned(),
            holders: values.int()?.cast_unsigned(),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Body {
    pub(crate) arena: u8,
    pub(crate) size: u64,
    pub(crate) runs: Runs,
}

impl Stored for Body {
    fn encode(&self, out: &mut Vec<u8>) {
        let runs = self.runs.runs();
        let mut packed = Vec::with_capacity(runs.len() * 12);
        for (at, count) in runs {
            packed.extend_from_slice(&at.to_be_bytes());
            packed.extend_from_slice(&count.to_be_bytes());
        }
        *out = Record::extending(std::mem::take(out))
            .int(i64::from(self.arena))
            .int(self.size.cast_signed())
            .bytes(&packed)
            .into_bytes();
    }

    fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(bytes);
        let arena = u8::try_from(values.int()?)
            .ok()
            .filter(|arena| *arena < 2)
            .ok_or_else(|| invalid("a file body's arena"))?;
        let size = values.int()?.cast_unsigned();
        let packed = values.bytes()?;
        let runs = packed
            .chunks(12)
            .map(|run| {
                let at = run.get(..8).and_then(|at| <[u8; 8]>::try_from(at).ok());
                let count = run
                    .get(8..)
                    .and_then(|count| <[u8; 4]>::try_from(count).ok());
                at.zip(count)
                    .map(|(at, count)| (u64::from_be_bytes(at), u32::from_be_bytes(count)))
                    .ok_or_else(|| invalid("a file body's runs"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let runs = Runs::new(runs);
        if u64::from(runs.count()) != size.div_ceil(crate::arena::CHUNK as u64) {
            return Err(invalid("a file body's runs"));
        }
        Ok(Self { arena, size, runs })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Tally {
    pub(crate) active: u8,
    pub(crate) live: [u64; 2],
}

impl Tally {
    fn encode(self) -> Vec<u8> {
        Record::default()
            .int(i64::from(self.active))
            .int(self.live[0].cast_signed())
            .int(self.live[1].cast_signed())
            .into_bytes()
    }

    fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(bytes);
        let active = u8::try_from(values.int()?)
            .ok()
            .filter(|arena| *arena < 2)
            .ok_or_else(|| invalid("the active arena"))?;
        Ok(Self {
            active,
            live: [values.int()?.cast_unsigned(), values.int()?.cast_unsigned()],
        })
    }

    #[cfg(feature = "counters")]
    pub(crate) fn bytes(self) -> Vec<u8> {
        self.encode()
    }
}

impl Keys<'_> {
    fn hold_key<'k>(
        &self,
        generation: i64,
        identity: &str,
        storage_id: &'k str,
    ) -> Result<(i64, u64, Cow<'k, str>), StorageError> {
        let identity = self.ordinal(Kind::Identity, identity)?;
        Ok((generation, identity, Cow::Borrowed(storage_id)))
    }

    fn hold_spelled(
        &self,
        generation: i64,
        identity: &str,
        storage_id: &str,
    ) -> Result<Vec<u8>, StorageError> {
        let key = self.hold_key(generation, identity, storage_id)?;
        Ok(key.put(self.table(Table::FileHolds)).into_bytes())
    }

    /// Where a content lies, read through a kept store, which has no driver
    /// (docs/spec/storage/outbox.md, Keep).
    pub(crate) fn content_key(sha256: &[u8; 32]) -> Vec<u8> {
        Sha(*sha256)
            .put(Self::table_at(Table::FileContents, 0))
            .into_bytes()
    }

    /// docs/spec/storage/outbox.md, Keep
    pub(crate) fn body_key(content: u64) -> Vec<u8> {
        Serial(content)
            .put(Self::table_at(Table::FileBodies, 0))
            .into_bytes()
    }

    pub(crate) fn content_read(
        &mut self,
        sha256: &[u8; 32],
    ) -> Result<Option<Content>, StorageError> {
        self.get::<FileContents>(&Sha(*sha256))
    }

    pub(crate) fn content_write(&mut self, sha256: &[u8; 32], content: Content) {
        self.put::<FileContents>(&Sha(*sha256), &content);
    }

    pub(crate) fn content_delete(&mut self, sha256: &[u8; 32]) {
        self.remove::<FileContents>(&Sha(*sha256));
    }

    pub(crate) fn content_mint(&mut self) -> Result<u64, StorageError> {
        let next = self
            .bootstrap_read(NEXT_CONTENT_KEY)?
            .map(|bytes| {
                <[u8; 8]>::try_from(bytes.as_slice())
                    .map(u64::from_be_bytes)
                    .map_err(|_| invalid("next content id"))
            })
            .transpose()?
            .unwrap_or(1);
        self.bootstrap_write(NEXT_CONTENT_KEY, &(next + 1).to_be_bytes());
        Ok(next)
    }

    pub(crate) fn body_read(&mut self, content: u64) -> Result<Option<Body>, StorageError> {
        self.get::<FileBodies>(&Serial(content))
    }

    pub(crate) fn body_write(&mut self, content: u64, body: &Body) {
        self.put::<FileBodies>(&Serial(content), body);
    }

    pub(crate) fn body_delete(&mut self, content: u64) {
        self.remove::<FileBodies>(&Serial(content));
    }

    pub(crate) fn body_next(
        &mut self,
        arena: u8,
        after: u64,
        bytes: usize,
    ) -> Result<(u64, Option<Body>, bool), StorageError> {
        let mut last = after;
        let mut found = None;
        let mut read = 0usize;
        let mut more = false;
        self.each_after::<FileBodies, Serial>(
            &|key| key,
            Some(&Serial(after)),
            &mut |Serial(id), value| {
                if read >= bytes {
                    more = true;
                    return Ok(ControlFlow::Break(()));
                }
                last = id;
                read = read.saturating_add(value.len() + 8);
                let body = Body::decode(value)?;
                if body.arena == arena {
                    found = Some(body);
                    more = true;
                    return Ok(ControlFlow::Break(()));
                }
                Ok(ControlFlow::Continue(()))
            },
        )?;
        Ok((last, found, more))
    }

    pub(crate) fn tally_read(&mut self) -> Result<Tally, StorageError> {
        self.bootstrap_read(ARENAS_KEY)?
            .map_or_else(|| Ok(Tally::default()), |bytes| Tally::decode(&bytes))
    }

    pub(crate) fn tally_write(&mut self, tally: Tally) {
        self.bootstrap_write(ARENAS_KEY, &tally.encode());
    }

    pub(crate) fn hold_read(
        &mut self,
        generation: i64,
        identity: &str,
        storage_id: &str,
    ) -> Result<Option<[u8; 32]>, StorageError> {
        let key = self.hold_key(generation, identity, storage_id)?;
        Ok(self.get::<FileHolds>(&key)?.map(|Sha(sha256)| sha256))
    }

    pub(crate) fn hold_write(
        &mut self,
        generation: i64,
        identity: &str,
        storage_id: &str,
        sha256: &[u8; 32],
    ) -> Result<(), StorageError> {
        let key = self.hold_key(generation, identity, storage_id)?;
        self.put::<FileHolds>(&key, &Sha(*sha256));
        Ok(())
    }

    pub(crate) fn hold_delete(
        &mut self,
        generation: i64,
        identity: &str,
        storage_id: &str,
    ) -> Result<(), StorageError> {
        let key = self.hold_key(generation, identity, storage_id)?;
        self.remove::<FileHolds>(&key);
        Ok(())
    }

    fn holds_dropped(&self, generation: i64) -> Queue {
        Self::queue_at(self.table(Table::FileHolds).int(generation), generation)
    }

    pub(crate) fn holds_page(
        &mut self,
        generation: i64,
        identity: Option<&str>,
        after: Option<(&str, &str)>,
        bytes: usize,
    ) -> Result<Vec<(String, String)>, StorageError> {
        let mut prefix = self.table(Table::FileHolds).int(generation);
        if let Some(identity) = identity {
            prefix = prefix.ordinal(self.ordinal(Kind::Identity, identity)?);
        }
        let after = after
            .map(|(identity, storage_id)| self.hold_spelled(generation, identity, storage_id))
            .transpose()?;
        let floor = match identity {
            Some(_) => prefix.as_bytes().to_vec(),
            None => self.queue_front(&self.holds_dropped(generation))?,
        };
        let named = identity.map(str::to_owned);
        let keys = &*self;
        let mut out = Vec::new();
        let mut held = 0usize;
        self.range_from(
            prefix,
            &floor,
            after.as_deref(),
            lsm::Order::Asc,
            usize::MAX,
            lsm::Admit::Cache,
            &mut |mut fields, value| {
                let identity = match &named {
                    Some(identity) => identity.clone(),
                    None => keys.identity_of(&mut fields)?,
                };
                let storage_id = fields.text()?;
                held = held.saturating_add(identity.len() + storage_id.len() + value.len());
                out.push((identity, storage_id));
                Ok(held < bytes)
            },
        )?;
        Ok(out)
    }

    pub(crate) fn holds_past(
        &mut self,
        generation: i64,
        identity: &str,
        storage_id: &str,
    ) -> Result<(), StorageError> {
        let key = self.hold_spelled(generation, identity, storage_id)?;
        let queue = self.holds_dropped(generation);
        self.queue_past(&queue, &key);
        Ok(())
    }

    pub(crate) fn hold_generations(&mut self) -> Result<Vec<i64>, StorageError> {
        let table = self.table(Table::FileHolds);
        let mut out: Vec<i64> = Vec::new();
        loop {
            let after = out
                .last()
                .map(|generation| table.clone().int(*generation).end());
            let mut next = None;
            self.range(
                &table,
                after.as_deref(),
                lsm::Order::Asc,
                1,
                &mut |mut fields, _| {
                    next = Some(fields.int()?);
                    Ok(false)
                },
            )?;
            match next {
                Some(generation) => out.push(generation),
                None => return Ok(out),
            }
        }
    }
}
