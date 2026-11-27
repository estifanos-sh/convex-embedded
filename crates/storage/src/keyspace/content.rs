//! What names a file's bytes, which lie in the arenas ([`crate::arena`]), in frozen tables
//! outside every generation:
//!
//! - contents: `[FileContents][sha256]` → the content id its bytes lie under, their size, and
//!   how many holds name it;
//! - bodies: `[FileBodies][content]` → the arena its records lie in, its size, and the runs of
//!   records it spans;
//! - holds: `[FileHolds][generation][identity][storage id]` → the sha256 of the bytes a file of
//!   that generation and partition keeps;
//! - the bootstrap key `next_content` → the next content id, never reused;
//! - the bootstrap key `arenas` → the active arena and the live bytes each arena's bodies span.
//!
//! A content entry's holder count is exactly the holds naming it, a body exists exactly while
//! its content entry does, and an arena's live bytes are exactly what its bodies span.

use super::Keys;
use super::fronts::Queue;
use super::names::Kind;
use super::record::{Record, Values};
use super::table::Table;
use crate::arena::Runs;
use crate::error::StorageError;

pub(crate) const NEXT_CONTENT_KEY: &str = "next_content";
pub(crate) const ARENAS_KEY: &str = "arenas";

/// What one content entry holds.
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
    StorageError::Decode {
        expected: what,
        index: 0,
        got: "an invalid stored value".to_owned(),
    }
}

impl Content {
    fn encode(self) -> Vec<u8> {
        Record::default()
            .int(self.id.cast_signed())
            .int(self.size.cast_signed())
            .int(self.holders.cast_signed())
            .into_bytes()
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

/// Where one content's records lie.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Body {
    pub(crate) arena: u8,
    pub(crate) size: u64,
    pub(crate) runs: Runs,
}

impl Body {
    fn encode(&self) -> Vec<u8> {
        let runs = self.runs.runs();
        let mut packed = Vec::with_capacity(runs.len() * 12);
        for (at, count) in runs {
            packed.extend_from_slice(&at.to_be_bytes());
            packed.extend_from_slice(&count.to_be_bytes());
        }
        Record::default()
            .int(i64::from(self.arena))
            .int(self.size.cast_signed())
            .bytes(&packed)
            .into_bytes()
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
        Ok(Self {
            arena,
            size,
            runs: Runs::new(runs),
        })
    }
}

/// The active arena, and the live bytes each arena's bodies span.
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

    /// The tally's bytes, as the bootstrap table holds them.
    #[cfg(feature = "counters")]
    pub(crate) fn bytes(self) -> Vec<u8> {
        self.encode()
    }
}

impl Keys<'_> {
    fn content_key(&self, sha256: &[u8; 32]) -> Vec<u8> {
        self.table(Table::FileContents).fixed(sha256).into_bytes()
    }

    fn body_key(&self, content: u64) -> Vec<u8> {
        self.table(Table::FileBodies)
            .fixed(&content.to_be_bytes())
            .into_bytes()
    }

    fn hold_key(
        &self,
        generation: i64,
        identity: &str,
        storage_id: &str,
    ) -> Result<Vec<u8>, StorageError> {
        Ok(self
            .table(Table::FileHolds)
            .int(generation)
            .ordinal(self.ordinal(Kind::Identity, identity)?)
            .text(storage_id)
            .into_bytes())
    }

    pub(crate) fn content_read(
        &mut self,
        sha256: &[u8; 32],
    ) -> Result<Option<Content>, StorageError> {
        let key = self.content_key(sha256);
        let mut content = None;
        self.read_with(&key, &mut |bytes| content = Some(Content::decode(bytes)))?;
        content.transpose()
    }

    pub(crate) fn content_write(&mut self, sha256: &[u8; 32], content: Content) {
        let key = self.content_key(sha256);
        self.write(key, content.encode());
    }

    pub(crate) fn content_delete(&mut self, sha256: &[u8; 32]) {
        let key = self.content_key(sha256);
        self.delete(key);
    }

    /// Mints the next content id.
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
        let key = self.body_key(content);
        let mut body = None;
        self.read_with(&key, &mut |bytes| body = Some(Body::decode(bytes)))?;
        body.transpose()
    }

    pub(crate) fn body_write(&mut self, content: u64, body: &Body) {
        let key = self.body_key(content);
        self.write(key, body.encode());
    }

    pub(crate) fn body_delete(&mut self, content: u64) {
        let key = self.body_key(content);
        self.delete(key);
    }

    /// The first content past `after` whose body lies in `arena`, reading bodies until about
    /// `bytes` of them; answers it, or the last content read when none was found, and whether
    /// any body past it remains.
    pub(crate) fn body_next(
        &mut self,
        arena: u8,
        after: u64,
        bytes: usize,
    ) -> Result<(u64, Option<Body>, bool), StorageError> {
        let table = self.table(Table::FileBodies);
        let from = table.clone().fixed(&after.to_be_bytes()).into_bytes();
        let mut last = after;
        let mut found = None;
        let mut read = 0usize;
        let mut more = false;
        self.range(
            table,
            Some(&from),
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, value| {
                if read >= bytes {
                    more = true;
                    return Ok(false);
                }
                let id =
                    <[u8; 8]>::try_from(fields.fixed(8)?).map_err(|_| invalid("a content id"))?;
                last = u64::from_be_bytes(id);
                read = read.saturating_add(value.len() + 8);
                let body = Body::decode(value)?;
                if body.arena == arena {
                    found = Some(body);
                    more = true;
                    return Ok(false);
                }
                Ok(true)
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
        let key = self.hold_key(generation, identity, storage_id);
        let mut held = None;
        self.read_with(&key?, &mut |bytes| held = Some(<[u8; 32]>::try_from(bytes)))?;
        held.transpose().map_err(|_| invalid("a file hold"))
    }

    pub(crate) fn hold_write(
        &mut self,
        generation: i64,
        identity: &str,
        storage_id: &str,
        sha256: &[u8; 32],
    ) -> Result<(), StorageError> {
        let key = self.hold_key(generation, identity, storage_id);
        self.write(key?, sha256.to_vec());
        Ok(())
    }

    pub(crate) fn hold_delete(
        &mut self,
        generation: i64,
        identity: &str,
        storage_id: &str,
    ) -> Result<(), StorageError> {
        let key = self.hold_key(generation, identity, storage_id);
        self.delete(key?);
        Ok(())
    }

    /// The holds of a generation being dropped, which nothing holds a file under again: its
    /// release drains them in key order.
    fn holds_dropped(&self, generation: i64) -> Queue {
        Self::queue_at(self.table(Table::FileHolds).int(generation), generation)
    }

    /// The first holds under `generation` past the hold `after` (an identity and storage id), and
    /// under `identity` when it names one, up to `bytes` worth of them and at least one when any
    /// remains, each as its identity and storage id. Under no identity, the generation is being
    /// dropped and they start past the last its release took ([`Self::holds_past`]).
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
            .map(|(identity, storage_id)| self.hold_key(generation, identity, storage_id))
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

    /// Moves the release of dropped `generation`'s holds past the hold of `identity` and
    /// `storage_id`, which it released with every hold before it.
    pub(crate) fn holds_past(
        &mut self,
        generation: i64,
        identity: &str,
        storage_id: &str,
    ) -> Result<(), StorageError> {
        let key = self.hold_key(generation, identity, storage_id)?;
        let queue = self.holds_dropped(generation);
        self.queue_past(&queue, &key);
        Ok(())
    }

    /// Every generation some hold is under.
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
