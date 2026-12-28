use super::super::codec::Chunk;
use super::super::key::{El, Inc, resolve};
use super::super::op::Op;
use super::super::text::Span;
use super::super::values::Entry;
use crate::error::Error;
use value::Value;

use super::{Applied, Content, Doc, Fold, Seen, inc_of};

impl Fold<'_> {
    /// docs/spec/runtime/limits/fields.yaml, Depth
    pub fn view(&mut self) -> Result<Seen<'_>, Error> {
        for entry in self.router.entries() {
            let inc = entry.inc;
            self.held
                .peek(inc, &mut self.reads, &mut || self.reader.read(inc))?;
        }
        let indexed = matches!(self.content, Content::List | Content::Tree);
        let shelves = indexed.then_some(self.index.shelves());
        for shelf in shelves.iter().flat_map(|shelves| shelves.iter()) {
            let number = shelf.number;
            self.ids
                .peek(number, &mut self.reads, &mut || self.reader.ids(number))?;
        }
        let filed = (self.content == Content::Keyed).then_some(self.directory.shelves());
        for shelf in filed.iter().flat_map(|filed| filed.iter()) {
            let number = shelf.number;
            self.slots
                .peek(number, &mut self.reads, &mut || self.reader.slots(number))?;
        }
        let valued = (self.content == Content::Marks).then_some(&self.valued.shelves);
        for shelf in valued.iter().flat_map(|valued| valued.iter()) {
            let number = shelf.number;
            self.values
                .peek(number, &mut self.reads, &mut || self.reader.values(number))?;
        }
        let unseen = || Error::mismatch("a chunk the fold's view read");
        Ok(Seen {
            router: &self.router,
            maps: self.maps,
            chunks: self
                .router
                .entries()
                .iter()
                .map(|entry| self.held.known(entry.inc).ok_or_else(unseen))
                .collect::<Result<_, _>>()?,
            ids: shelves
                .iter()
                .flat_map(|shelves| shelves.iter())
                .map(|shelf| self.ids.known(shelf.number).ok_or_else(unseen))
                .collect::<Result<_, _>>()?,
            slots: filed
                .iter()
                .flat_map(|filed| filed.iter())
                .map(|shelf| self.slots.known(shelf.number).ok_or_else(unseen))
                .collect::<Result<_, _>>()?,
            values: valued
                .iter()
                .flat_map(|valued| valued.iter())
                .map(|shelf| self.values.known(shelf.number).ok_or_else(unseen))
                .collect::<Result<_, _>>()?,
        })
    }

    pub fn chunk(&mut self, inc: Inc) -> Result<&mut Chunk, Error> {
        self.load(inc)?;
        self.held
            .get_mut(inc)
            .ok_or_else(|| Error::mismatch("a chunk the fold read"))
    }

    /// docs/spec/fields/log.yaml, Valued
    pub(super) fn painted(
        &mut self,
        key: &str,
        value: &Value,
        pieces: &[Span],
    ) -> Result<u32, Error> {
        for piece in pieces {
            self.held(&piece.run)?;
            let chunk = self
                .held
                .get(inc_of(&piece.run)?)
                .ok_or_else(|| Error::mismatch("a chunk the fold read"))?;
            for id in chunk.touching(&self.router, piece, key)? {
                if self.named(id)?.same(value) {
                    return Ok(id);
                }
            }
        }
        self.give(value)
    }

    fn named(&mut self, id: u32) -> Result<&Value, Error> {
        let number = self
            .valued
            .find(id)
            .ok_or_else(|| Error::mismatch("a rich text's value chunk"))?;
        self.values
            .peek(number, &mut self.reads, &mut || self.reader.values(number))?
            .get(id)
            .ok_or_else(|| Error::mismatch("a mark's value the field's values hold"))
    }

    /// docs/spec/fields/log.yaml, Valued
    fn give(&mut self, value: &Value) -> Result<u32, Error> {
        let number = self
            .valued
            .shelves
            .last()
            .map(|shelf| shelf.number)
            .ok_or_else(|| Error::mismatch("a rich text's value chunk"))?;
        let values = self
            .values
            .take(number, &mut self.reads, &mut || self.reader.values(number))?;
        let id = self.valued.give(values.last());
        values.entries.push(Entry {
            id,
            refs: 0,
            value: value.clone(),
        });
        self.counts.given.insert(id);
        self.counts.counts.entry(id).or_default();
        Ok(id)
    }

    pub(super) fn load(&mut self, inc: Inc) -> Result<(), Error> {
        self.trace(Doc::Chunk(inc));
        if !self.held.holds(inc) {
            self.router.rank(inc)?;
            let chunk = self
                .held
                .take(inc, &mut self.reads, &mut || self.reader.read(inc))?;
            if self.content == Content::Marks && !self.resumed.contains(&inc) {
                self.counts.count(chunk, -1);
            }
        }
        Ok(())
    }

    pub(super) fn held(&mut self, run: &[El]) -> Result<&mut Chunk, Error> {
        let inc = inc_of(run)?;
        self.load(inc)?;
        self.held
            .get_mut(inc)
            .ok_or_else(|| Error::mismatch("a chunk the fold read"))
    }

    pub fn current(
        &mut self,
        span: &Span,
        names: &[u32],
        out: &mut Vec<Span>,
    ) -> Result<(), Error> {
        let span = Span {
            run: resolve(&span.run, names)?,
            off: span.off,
            len: span.len,
        };
        self.maps
            .current_into(&span, u32::MAX, &mut self.translated, out)
    }

    pub fn record(&mut self, ops: &[Op], names: &[u32]) -> Result<Option<Error>, Error> {
        self.owned.clear();
        if let Some(applied) = &mut self.applied {
            applied.ops.clear();
            applied.whole = true;
            applied.floored = false;
            applied.under.clear();
        }
        self.every(&mut ops.iter().enumerate(), &mut |fold, (at, op)| {
            fold.op = u32::try_from(at).unwrap_or(u32::MAX);
            fold.step(op, names)
        })?;
        Ok(None)
    }

    /// docs/spec/principles.yaml, Cost
    pub(super) fn every<T>(
        &mut self,
        each: &mut dyn Iterator<Item = T>,
        work: &mut dyn FnMut(&mut Self, T) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let mut lacking = Ok(());
        for item in each {
            match work(self, item) {
                Err(error @ Error::Absent(_)) => lacking = lacking.and(Err(error)),
                ran => ran?,
            }
        }
        lacking
    }

    /// docs/spec/fields/log.yaml, Keeps
    pub(super) fn ran(&mut self, op: &Op, whole: bool) {
        if let Some(applied) = &mut self.applied {
            applied.ops.push(op.clone());
            applied.whole &= whole;
        }
    }

    /// docs/spec/fields/conflicts.yaml, Framed; docs/spec/fields/log.yaml, Keeps
    pub(super) fn floors(&mut self, floored: bool) {
        if let Some(applied) = &mut self.applied {
            applied.floored |= floored;
        }
    }

    /// docs/spec/fields/log.yaml, Keeps
    #[must_use]
    pub const fn applied(&self) -> Option<&Applied> {
        self.applied.as_ref()
    }
}
