//! docs/spec/storage/layout.md, Objects

use std::sync::Arc;

use value::{Minted, Object, Reader, Refusal, Tag, Value, Writer};

const CREATION_TIME: &str = "_creationTime";
const ID: &str = "_id";

#[derive(Debug, Default, Clone)]
pub struct Objects {
    bytes: Vec<u8>,
    ends: Vec<usize>,
    ids: Vec<usize>,
    staged: Vec<usize>,
}

#[derive(Clone, Copy)]
pub struct Document<'a> {
    pub bytes: &'a [u8],
    id: usize,
    pub stored: bool,
}

impl Document<'_> {
    /// docs/spec/storage/ids.md, Minted
    pub fn id<'b>(&self, out: &'b mut String) -> Result<&'b str, Refusal> {
        let at = self.id;
        let mut input = Reader::new(self.bytes.get(at..).unwrap_or_default());
        out.clear();
        match input.byte()? {
            Tag::ID => Minted::read(&mut input)?.push(out),
            Tag::STRING => {
                let id = input.text()?;
                if Minted::decode(id).is_some() {
                    return Err(input.refusal_at(at, "a minted id behind its own tag"));
                }
                out.push_str(id);
            }
            _ => return Err(input.refusal_at(at, "a document's id")),
        }
        Ok(out)
    }
}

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

    #[must_use]
    pub fn array(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.bytes.len() + 11);
        out.push(Tag::ARRAY);
        Writer::varint(&mut out, self.ends.len() as u64);
        out.extend_from_slice(&self.bytes);
        out
    }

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

    fn name<'a>(extras: &mut Reader<'a>, left: usize) -> Result<Option<&'a str>, Refusal> {
        if left == 0 {
            return Ok(None);
        }
        extras.text().map(Some)
    }

    fn field(out: &mut Vec<u8>, text: &str) {
        Writer::varint(out, text.len() as u64);
        out.extend_from_slice(text.as_bytes());
    }
}
