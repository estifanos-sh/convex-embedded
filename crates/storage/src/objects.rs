//! The documents a read hands to a handler, as the value encoding writes them: the form the
//! handler's answer carries them in, so a row goes from the bytes its table stores to that answer
//! without a document being built between them.

use std::borrow::Cow;
use std::sync::Arc;

use value::{Minted, Object, Reader, Refusal, Tag, Value, Writer};

/// The `_creationTime` and `_id` every document holds, in the ascending order of the names the
/// encoding writes an object's fields in.
const CREATION_TIME: &str = "_creationTime";
const ID: &str = "_id";

/// Documents one after another, each an object of the value encoding holding `_id` and
/// `_creationTime` among its fields; with where each one's id stands in it, and which of them the
/// open run staged rather than the store holds.
#[derive(Debug, Default, Clone)]
pub struct Objects {
    bytes: Vec<u8>,
    /// Where each document ends in `bytes`.
    ends: Vec<usize>,
    /// Where each document's `_id` value starts in `bytes`.
    ids: Vec<usize>,
    /// The place of each document the open run staged, in order.
    staged: Vec<usize>,
}

/// One document of [`Objects`].
#[derive(Clone, Copy)]
pub struct Document<'a> {
    pub bytes: &'a [u8],
    /// Where its `_id` value starts in `bytes`.
    id: usize,
    pub stored: bool,
}

impl<'a> Document<'a> {
    /// The document's id: a hosted id read in place, a minted one spelled out.
    pub fn id(&self) -> Result<Cow<'a, str>, Refusal> {
        let at = self.id;
        let mut input = Reader::new(self.bytes.get(at..).unwrap_or_default());
        match input.byte()? {
            Tag::ID => Ok(Cow::Owned(Minted::read(&mut input)?.text())),
            Tag::STRING => {
                let id = input.text()?;
                if Minted::decode(id).is_some() {
                    return Err(input.refusal_at(at, "a minted id behind its own tag"));
                }
                Ok(Cow::Borrowed(id))
            }
            _ => Err(input.refusal_at(at, "a document's id")),
        }
    }
}

/// Where [`Objects`] ends, which [`Objects::truncate`] cuts back to.
#[derive(Clone, Copy)]
pub(crate) struct Mark(usize, usize);

impl Objects {
    #[must_use]
    pub fn len(&self) -> usize {
        self.ends.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.ends.is_empty()
    }

    /// Every document, in order.
    pub fn iter(&self) -> impl ExactSizeIterator<Item = Document<'_>> + '_ {
        let mut staged = self.staged.iter().peekable();
        self.ends
            .iter()
            .zip(&self.ids)
            .enumerate()
            .map(move |(place, (&end, &id))| {
                let start = place
                    .checked_sub(1)
                    .map_or_default(|before| self.ends[before]);
                Document {
                    bytes: self.bytes.get(start..end).unwrap_or_default(),
                    id: id - start,
                    stored: staged.next_if(|held| **held == place).is_none(),
                }
            })
    }

    /// The documents as one array of the value encoding.
    #[must_use]
    pub fn array(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.bytes.len() + 11);
        out.push(Tag::ARRAY);
        Writer::varint(&mut out, self.ends.len() as u64);
        out.extend_from_slice(&self.bytes);
        out
    }

    /// The documents' bytes, one after another, and where each ends in them.
    #[must_use]
    pub fn into_parts(self) -> (Vec<u8>, Vec<usize>) {
        (self.bytes, self.ends)
    }

    pub(crate) fn mark(&self) -> Mark {
        Mark(self.bytes.len(), self.ends.len())
    }

    pub(crate) fn truncate(&mut self, Mark(bytes, ends): Mark) {
        self.bytes.truncate(bytes);
        self.ends.truncate(ends);
        self.ids.truncate(ends);
        let staged = self.staged.partition_point(|place| *place < ends);
        self.staged.truncate(staged);
    }

    /// [`crate::data::Sink::push`], as the document the row holds. The row is read twice: once
    /// to count its fields, which the object writes first, and once to copy them, merged in name
    /// order with the fields the shape lacks and the two every document holds.
    pub(crate) fn object(
        &mut self,
        names: &[Arc<str>],
        id: &str,
        creation_time: f64,
        bytes: &[u8],
        set: &[(&str, &[u8])],
    ) -> Result<usize, Refusal> {
        let mut input = Reader::new(bytes);
        let bitmap = input.take(names.len().div_ceil(8))?;
        let stored = |index: usize| bitmap[index / 8] & (1 << (index % 8)) != 0;
        let mut count = 2;
        let mut given = set.iter().peekable();
        for (index, name) in names.iter().enumerate() {
            let replaced = given.next_if(|(given, _)| *given == &**name).is_some();
            if stored(index) {
                Value::skip(&mut input)?;
            }
            count += usize::from(replaced || stored(index));
        }
        if given.peek().is_some() {
            return Err(input.refusal_at(0, "a shape naming each field rendered into its row"));
        }
        let mut extras = input.clone();
        let mut left = extras.count()?;
        count += left;
        let out = &mut self.bytes;
        out.push(Tag::OBJECT);
        Writer::varint(out, count as u64);
        let mut input = Reader::new(bytes);
        input.take(bitmap.len())?;
        let mut given = set.iter().peekable();
        let mut system = [CREATION_TIME, ID].into_iter().peekable();
        let mut size = 2;
        let mut extra = Self::name(&mut extras, left)?;
        let mut names = names.iter().enumerate().peekable();
        loop {
            let shape = names.peek().map(|(_, name)| &***name);
            let next = [shape, extra, system.peek().copied()]
                .into_iter()
                .flatten()
                .min();
            let Some(next) = next else { break };
            if system.next_if(|name| *name == next).is_some() {
                Self::field(out, next);
                if next == ID {
                    self.ids.push(out.len());
                    if let Some(minted) = Minted::decode(id) {
                        out.push(Tag::ID);
                        Self::field(out, minted.table);
                        out.extend_from_slice(&minted.bits);
                    } else {
                        out.push(Tag::STRING);
                        Self::field(out, id);
                    }
                } else {
                    out.push(Tag::FLOAT64);
                    out.extend_from_slice(&creation_time.to_le_bytes());
                }
            } else if extra == Some(next) {
                let (value, measured) = Value::sized(&mut extras)?;
                Self::field(out, next);
                out.extend_from_slice(value);
                size += next.len() + 1 + measured;
                left -= 1;
                extra = Self::name(&mut extras, left)?;
            } else if let Some((index, name)) = names.next() {
                let held = if stored(index) {
                    Some(Value::sized(&mut input)?)
                } else {
                    None
                };
                let value = match given.next_if(|(given, _)| *given == &**name) {
                    Some((_, value)) => Some(Value::sized(&mut Reader::new(value))?),
                    None => held,
                };
                if let Some((value, measured)) = value {
                    Self::field(out, name);
                    out.extend_from_slice(value);
                    size += name.len() + 1 + measured;
                }
            }
        }
        extras.finish()?;
        self.ends.push(self.bytes.len());
        Ok(size)
    }

    /// Appends the document a row the open run staged holds: its `fields`, with `id` and
    /// `creation_time`.
    pub(crate) fn staged(&mut self, id: &str, creation_time: f64, fields: &Object) {
        let (id_value, time) = (Value::String(id.to_owned()), Value::Float64(creation_time));
        let mut system = [(CREATION_TIME, &time), (ID, &id_value)]
            .into_iter()
            .peekable();
        let start = self.bytes.len();
        let mut at = 0;
        let mut out = Writer::new();
        out.byte(Tag::OBJECT);
        out.count(fields.len() + 2);
        let mut write = |out: &mut Writer, name: &str, value: &Value| {
            out.str(name);
            if name == ID {
                at = out.size();
            }
            value.write(out);
        };
        for (name, value) in fields {
            while let Some((held, value)) = system.next_if(|(held, _)| *held < name) {
                write(&mut out, held, value);
            }
            write(&mut out, name, value);
        }
        for (held, value) in system {
            write(&mut out, held, value);
        }
        self.bytes.extend_from_slice(&out.finish());
        self.staged.push(self.ends.len());
        self.ids.push(start + at);
        self.ends.push(self.bytes.len());
    }

    /// The name of the next of the `left` fields a row holds beside its shape's.
    fn name<'a>(extras: &mut Reader<'a>, left: usize) -> Result<Option<&'a str>, Refusal> {
        if left == 0 {
            return Ok(None);
        }
        extras.text().map(Some)
    }

    /// Writes `text` as the encoding writes a name or a string's text: its length, then it.
    fn field(out: &mut Vec<u8>, text: &str) {
        Writer::varint(out, text.len() as u64);
        out.extend_from_slice(text.as_bytes());
    }
}
