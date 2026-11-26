//! Loading and journaling a fold's chunks and views.

use super::super::codec::Chunk;
use super::super::items::{ItemId, Kept};
use super::super::key::{El, Inc, resolve};
use super::super::op::Op;
use super::super::text::Span;
use crate::error::Error;
use rustc_hash::FxHashSet;

use super::{Content, Doc, Fold, Journal, Returned, Seen, Standing, inc_of, oversized, unread};

impl Fold<'_> {
    /// A chunk of the container, read once a fold.
    /// The container as the fold holds it now, before [`Fold::finish`]: its router, its chunks in
    /// router order, a tree's index chunks and a keyed container's chunks in directory order, each
    /// the fold's own copy where an op has reached it, a tree's record past Depth put back
    /// (docs/spec/runtime/limits/fields.yaml, Depth). Each chunk is read once a fold.
    pub fn view(&mut self) -> Result<Seen<'_>, Error> {
        for entry in self.router.entries() {
            if !self.held.contains_key(&entry.inc) && !self.seen.contains_key(&entry.inc) {
                self.reads += 1;
                self.seen.insert(entry.inc, self.reader.read(entry.inc)?);
            }
        }
        let indexed = matches!(self.content, Content::List | Content::Tree);
        let shelves = if indexed { self.index.shelves() } else { &[] };
        for shelf in shelves {
            if !self.ids.contains_key(&shelf.number) && !self.seen_ids.contains_key(&shelf.number) {
                self.reads += 1;
                self.seen_ids
                    .insert(shelf.number, self.reader.ids(shelf.number)?);
            }
        }
        let filed = if self.content == Content::Keyed {
            self.directory.shelves()
        } else {
            &[]
        };
        for shelf in filed {
            if !self.slots.contains_key(&shelf.number)
                && !self.seen_slots.contains_key(&shelf.number)
            {
                self.reads += 1;
                self.seen_slots
                    .insert(shelf.number, self.reader.slots(shelf.number)?);
            }
        }
        let unseen = || Error::mismatch("a chunk the fold's view read");
        Ok(Seen {
            router: &self.router,
            chunks: self
                .router
                .entries()
                .iter()
                .map(|entry| {
                    self.held
                        .get(&entry.inc)
                        .or_else(|| self.seen.get(&entry.inc))
                        .ok_or_else(unseen)
                })
                .collect::<Result<_, _>>()?,
            ids: shelves
                .iter()
                .map(|shelf| {
                    self.ids
                        .get(&shelf.number)
                        .or_else(|| self.seen_ids.get(&shelf.number))
                        .ok_or_else(unseen)
                })
                .collect::<Result<_, _>>()?,
            slots: filed
                .iter()
                .map(|shelf| {
                    self.slots
                        .get(&shelf.number)
                        .or_else(|| self.seen_slots.get(&shelf.number))
                        .ok_or_else(unseen)
                })
                .collect::<Result<_, _>>()?,
        })
    }

    pub fn chunk(&mut self, inc: Inc) -> Result<&mut Chunk, Error> {
        self.load(inc)?;
        self.held
            .get_mut(&inc)
            .ok_or_else(|| Error::mismatch("a chunk the fold read"))
    }

    pub(super) fn load(&mut self, inc: Inc) -> Result<(), Error> {
        self.trace(Doc::Chunk(inc));
        if !self.held.contains_key(&inc) {
            self.router.rank(inc)?;
            let chunk = if let Some(chunk) = self.seen.remove(&inc) {
                chunk
            } else {
                self.reads += 1;
                self.reader.read(inc)?
            };
            self.held.insert(inc, chunk);
            self.touched.push(inc);
        }
        Ok(())
    }

    pub(super) fn held(&mut self, run: &[El]) -> Result<&mut Chunk, Error> {
        let inc = inc_of(run)?;
        self.load(inc)?;
        self.held
            .get_mut(&inc)
            .ok_or_else(|| Error::mismatch("a chunk the fold read"))
    }

    /// A span of a record by a call whose table `names` gives each place its index, in the keys of the standing
    /// incarnations.
    pub fn current(&mut self, span: &Span, names: &[u32]) -> Result<Vec<Span>, Error> {
        let span = Span {
            run: resolve(&span.run, names)?,
            off: span.off,
            len: span.len,
        };
        self.maps.current(&span, u32::MAX, &mut self.translated)
    }

    /// One record by a call whose table `names` gives each place its index, in commit order. One
    /// that writes an entry past [`ENTRY`] folds nothing and is answered as its refusal.
    pub fn record(&mut self, ops: &[Op], names: &[u32]) -> Result<Option<Error>, Error> {
        if let Some(over) = oversized(ops) {
            return Ok(Some(over));
        }
        for (at, op) in ops.iter().enumerate() {
            self.op = u32::try_from(at).unwrap_or(u32::MAX);
            self.step(op, names)?;
        }
        Ok(None)
    }

    /// One record of a text or keyed container folded as [`Fold::record`] folds it, answered
    /// beside its refusal with what takes it back over the record: each text chunk the record
    /// changed as it stood before it, each keyed op's replaced or removed entries as they stood.
    pub fn journaled(
        &mut self,
        ops: &[Op],
        names: &[u32],
    ) -> Result<(Option<Error>, Returned), Error> {
        self.journal = Some(Journal::default());
        let refused = self.record(ops, names);
        let journal = self.journal.take().unwrap_or_default();
        Ok((
            refused?,
            Returned {
                chunks: journal.chunks.into_values().collect(),
                steps: journal.stood,
            },
        ))
    }

    /// The text chunk `run` names as it stands, kept once a record while one is journaled.
    pub(super) fn journal_chunk(&mut self, run: &[El]) -> Result<(), Error> {
        let Some(journal) = self.journal.as_mut() else {
            return Ok(());
        };
        let inc = inc_of(run)?;
        if let (std::collections::hash_map::Entry::Vacant(entry), Some(chunk)) =
            (journal.chunks.entry(inc), self.held.get(&inc))
        {
            entry.insert(chunk.clone());
        }
        Ok(())
    }

    /// `id`'s item as the fold holds it now, and what it keeps for the item's put: what takes a
    /// list or a tree back over a record that moved it (docs/spec/sync/peers.yaml, Placed).
    pub fn found(&mut self, id: &ItemId) -> Result<(Option<Standing>, Option<Kept>), Error> {
        let mut docs = FxHashSet::default();
        let ids = self.shelf(id, &mut docs)?;
        let kept = ids.awaits(id).cloned();
        let parent = ids
            .get(id)
            .and_then(|placed| placed.node.as_ref())
            .and_then(|node| node.parent);
        let Some(key) = self.locate(id, &mut docs)? else {
            return Ok((None, kept));
        };
        let chunk = self.held.get_mut(&inc_of(&key.run)?).ok_or_else(unread)?;
        let item = chunk.item(&self.router, &key)?.map(|item| item.clone());
        Ok((item.map(|item| Standing { key, item, parent }), kept))
    }

    /// Whether the fold holds `id`'s item, and what it keeps for the item's put: [`Fold::found`]
    /// without the item's copy.
    pub fn present(&mut self, id: &ItemId) -> Result<(bool, Option<Kept>), Error> {
        let mut docs = FxHashSet::default();
        let kept = self.shelf(id, &mut docs)?.awaits(id).cloned();
        let here = self.locate(id, &mut docs)?.is_some();
        Ok((here, kept))
    }
}
