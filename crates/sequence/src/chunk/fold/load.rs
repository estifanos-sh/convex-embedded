//! Loading a fold's chunks and views.

use super::super::codec::Chunk;
use super::super::key::{El, Inc, resolve};
use super::super::op::Op;
use super::super::text::Span;
use crate::error::Error;

use super::{Content, Doc, Fold, Seen, inc_of, oversized};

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
        let shelves = indexed.then_some(self.index.shelves());
        for shelf in shelves.iter().flat_map(|shelves| shelves.iter()) {
            if !self.ids.contains_key(&shelf.number) && !self.seen_ids.contains_key(&shelf.number) {
                self.reads += 1;
                self.seen_ids
                    .insert(shelf.number, self.reader.ids(shelf.number)?);
            }
        }
        let filed = (self.content == Content::Keyed).then_some(self.directory.shelves());
        for shelf in filed.iter().flat_map(|filed| filed.iter()) {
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
                .flat_map(|shelves| shelves.iter())
                .map(|shelf| {
                    self.ids
                        .get(&shelf.number)
                        .or_else(|| self.seen_ids.get(&shelf.number))
                        .ok_or_else(unseen)
                })
                .collect::<Result<_, _>>()?,
            slots: filed
                .iter()
                .flat_map(|filed| filed.iter())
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
        self.owned.clear();
        for (at, op) in ops.iter().enumerate() {
            self.op = u32::try_from(at).unwrap_or(u32::MAX);
            self.step(op, names)?;
        }
        Ok(None)
    }
}
