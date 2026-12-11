use super::super::codec::Chunk;
use super::super::key::{El, Inc, resolve};
use super::super::marks::spelled;
use super::super::op::Op;
use super::super::text::Span;
use super::super::values::Entry;
use crate::error::Error;
use value::Value;

use super::{Content, Doc, Fold, Seen, inc_of};

impl Fold<'_> {
    /// docs/spec/runtime/limits/fields.yaml, Depth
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
        let valued = (self.content == Content::Marks).then_some(&self.valued.shelves);
        for shelf in valued.iter().flat_map(|valued| valued.iter()) {
            if !self.held_values.contains_key(&shelf.number)
                && !self.seen_values.contains_key(&shelf.number)
            {
                self.reads += 1;
                self.seen_values
                    .insert(shelf.number, self.reader.values(shelf.number)?);
            }
        }
        let unseen = || Error::mismatch("a chunk the fold's view read");
        Ok(Seen {
            router: &self.router,
            maps: self.maps,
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
            values: valued
                .iter()
                .flat_map(|valued| valued.iter())
                .map(|shelf| {
                    self.held_values
                        .get(&shelf.number)
                        .or_else(|| self.seen_values.get(&shelf.number))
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

    /// docs/spec/fields/log.yaml, Valued
    pub(super) fn painted(
        &mut self,
        key: &str,
        value: &Value,
        pieces: &[Span],
    ) -> Result<u32, Error> {
        let wanted = spelled(value);
        for piece in pieces {
            self.held(&piece.run)?;
            let chunk = self
                .held
                .get(&inc_of(&piece.run)?)
                .ok_or_else(|| Error::mismatch("a chunk the fold read"))?;
            for id in chunk.touching(&self.router, piece, key)? {
                if spelled(self.named(id)?) == wanted {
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
        if !self.held_values.contains_key(&number) && !self.seen_values.contains_key(&number) {
            self.reads += 1;
            self.seen_values.insert(number, self.reader.values(number)?);
        }
        self.held_values
            .get(&number)
            .or_else(|| self.seen_values.get(&number))
            .and_then(|values| values.get(id))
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
        if !self.held_values.contains_key(&number) {
            let values = if let Some(values) = self.seen_values.remove(&number) {
                values
            } else {
                self.reads += 1;
                self.reader.values(number)?
            };
            self.held_values.insert(number, values);
        }
        let values = self
            .held_values
            .get_mut(&number)
            .ok_or_else(|| Error::mismatch("a rich text's value chunk"))?;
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
        if !self.held.contains_key(&inc) {
            self.router.rank(inc)?;
            let chunk = if let Some(chunk) = self.seen.remove(&inc) {
                chunk
            } else {
                self.reads += 1;
                self.reader.read(inc)?
            };
            if self.content == Content::Marks {
                self.counts.count(&chunk, -1);
            }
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
        for (at, op) in ops.iter().enumerate() {
            self.op = u32::try_from(at).unwrap_or(u32::MAX);
            self.step(op, names)?;
        }
        Ok(None)
    }
}
