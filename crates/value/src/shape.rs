use std::sync::Arc;

use crate::{Entries, Object, Reader, Refusal, Value, Writer};

/// The field names a table's schema supplies, so a row under it carries its values without them.
///
/// A shape belongs to one store generation: a row is read under the shape of the generation that
/// wrote it, and a schema change is a new generation, which migration fills by reading each row
/// under the old shape and writing it under the new one. So no shape ever changes under a stored
/// row, and a row's value never depends on the shape it was written under.
///
/// A row is a presence bitmap over the names, a byte per eight, its unused high bits clear; then
/// each present field's value in name order; then the fields the shape lacks, as an object's
/// fields are written (a count, then name and value in ascending order), never a name the shape
/// holds. Each value keeps its own tag, so a field of any type needs nothing from the schema, and
/// a row under one shape has exactly one encoding.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shape {
    names: Vec<Arc<str>>,
}

impl Shape {
    /// The shape of these names, put in ascending UTF-8 order, each once.
    #[must_use]
    pub fn new<N: Into<Arc<str>>>(names: impl IntoIterator<Item = N>) -> Self {
        let mut names: Vec<Arc<str>> = names.into_iter().map(Into::into).collect();
        names.sort_unstable();
        names.dedup();
        Self { names }
    }

    #[must_use]
    pub fn names(&self) -> &[Arc<str>] {
        &self.names
    }

    #[must_use]
    pub fn encode(&self, fields: &Object) -> Vec<u8> {
        self.encode_without(fields, &[])
    }

    /// The row `fields` encode under this shape with every field `skip` names left out, as if
    /// the row lacked it: a row's durable copy drops its collaborative fields without a copy of
    /// the row. `skip` is in ascending order, and each walk over the fields steps through it
    /// beside them.
    #[must_use]
    pub fn encode_without(&self, fields: &Object, skip: &[Arc<str>]) -> Vec<u8> {
        let mut skipped = Cursor::new(skip);
        let held = fields
            .iter()
            .filter(|(name, _)| !skipped.holds(name))
            .map(|(name, value)| name.len() + 1 + value.size())
            .sum::<usize>();
        let mut out = Writer::with_capacity(self.names.len().div_ceil(8) + held);
        self.write_from(&Source::Object(fields), skip, &mut out);
        out.finish()
    }

    /// Writes the row the object `document` encodes under this shape, every field `skip` names
    /// left out, the bytes [`Self::encode_without`] writes from its decoded fields: a document
    /// crosses into the store without being built.
    pub fn write_encoded(
        &self,
        document: &[u8],
        skip: &[Arc<str>],
        out: &mut Writer,
    ) -> Result<(), Refusal> {
        self.write_from(&Source::Encoded(Entries::new(document)?), skip, out);
        Ok(())
    }

    /// The row `bytes` encode under this shape, or where they stop being its canonical encoding.
    pub fn decode(&self, bytes: &[u8]) -> Result<Object, Refusal> {
        let mut input = Reader::new(bytes);
        let fields = self.read(&mut input)?;
        input.finish()?;
        Ok(fields)
    }

    /// The [`Object::size`] of the row `bytes` encode under this shape, read off the bytes
    /// without building the row.
    pub fn measure(&self, bytes: &[u8]) -> Result<usize, Refusal> {
        let width = self.names.len().div_ceil(8);
        let mut input = Reader::new(bytes);
        for _ in 0..width {
            input.byte()?;
        }
        let mut size = 2;
        for (index, name) in self.names.iter().enumerate() {
            if bytes[index / 8] & (1 << (index % 8)) != 0 {
                size += name.len() + 1 + Value::measure(&mut input)?;
            }
        }
        for _ in 0..input.count()? {
            size += input.slice()?.len() + 1 + Value::measure(&mut input)?;
        }
        input.finish()?;
        Ok(size)
    }

    pub fn write(&self, fields: &Object, out: &mut Writer) {
        self.write_from(&Source::Object(fields), &[], out);
    }

    /// Writes the row in three walks over the shape's names and the source's fields side by
    /// side, both in ascending order, so it holds nothing but the bitmap byte it is filling: the
    /// bitmap, the present fields' values, then the fields the shape lacks.
    fn write_from(&self, source: &Source<'_>, skip: &[Arc<str>], out: &mut Writer) {
        let mut extras = 0usize;
        let mut byte = 0u8;
        let mut held = source.fields(skip).peekable();
        for (index, name) in self.names.iter().enumerate() {
            while held.next_if(|(field, _)| *field < &**name).is_some() {
                extras += 1;
            }
            if held.next_if(|(field, _)| *field == &**name).is_some() {
                byte |= 1 << (index % 8);
            }
            if index % 8 == 7 {
                out.byte(byte);
                byte = 0;
            }
        }
        if !self.names.len().is_multiple_of(8) {
            out.byte(byte);
        }
        extras += held.count();
        let mut held = source.fields(skip).peekable();
        for name in &self.names {
            while held.next_if(|(field, _)| *field < &**name).is_some() {}
            if let Some((_, value)) = held.next_if(|(field, _)| *field == &**name) {
                value.write(out);
            }
        }
        out.count(extras);
        let mut names = self.names.iter().peekable();
        for (name, value) in source.fields(skip) {
            while names.next_if(|held| &***held < name).is_some() {}
            if names.peek().is_some_and(|held| &***held == name) {
                continue;
            }
            out.str(name);
            value.write(out);
        }
    }

    /// The fields of the row `bytes` encode under this shape, each name and its value's own
    /// encoding, nothing built: the shape's fields in name order, then the fields it lacks in
    /// name order. The row is read through once before any field is handed out, so reading them
    /// cannot fail.
    pub fn fields<'a>(&'a self, bytes: &'a [u8]) -> Result<Fields<'a>, Refusal> {
        let mut input = Reader::new(bytes);
        let bitmap = input.take(self.names.len().div_ceil(8))?;
        let fields = Fields {
            names: &self.names,
            bitmap,
            input,
            at: 0,
            extras: None,
        };
        let mut checked = fields.clone();
        while checked.next().is_some() {}
        checked.input.finish()?;
        if checked.extras.is_none() {
            return Err(checked
                .input
                .refusal_at(checked.input.at(), "a row's fields"));
        }
        Ok(fields)
    }

    /// Reads a row: the shape's fields in name order, then the extra fields in name order, merged
    /// into one ascending list with the shape's shared names.
    pub fn read(&self, input: &mut Reader<'_>) -> Result<Object, Refusal> {
        let width = self.names.len().div_ceil(8);
        let mut bitmap = Vec::with_capacity(width);
        for index in 0..width {
            let at = input.at();
            let byte = input.byte()?;
            let used = self.names.len() - index * 8;
            if used < 8 && byte >> used != 0 {
                return Err(input.refusal_at(at, "a presence bitmap within the shape"));
            }
            bitmap.push(byte);
        }
        let mut present: Vec<(Arc<str>, Value)> = Vec::new();
        for (index, name) in self.names.iter().enumerate() {
            if bitmap[index / 8] & (1 << (index % 8)) != 0 {
                present.push((Arc::clone(name), Value::read(input)?));
            }
        }
        let count = input.count()?;
        if count == 0 {
            return Ok(Object::sorted(present));
        }
        let mut fields: Vec<(Arc<str>, Value)> = Vec::with_capacity(present.len() + count);
        let mut present = present.into_iter().peekable();
        let mut last: Option<&str> = None;
        for _ in 0..count {
            let at = input.at();
            let name = input.text()?;
            if last.is_some_and(|last| last >= name) {
                return Err(input.refusal_at(at, "extra fields in ascending order"));
            }
            if self
                .names
                .binary_search_by(|held| (**held).cmp(name))
                .is_ok()
            {
                return Err(input.refusal_at(at, "an extra field the shape does not hold"));
            }
            last = Some(name);
            while let Some(field) = present.next_if(|(held, _)| **held < *name) {
                fields.push(field);
            }
            fields.push((Arc::from(name), Value::read(input)?));
        }
        fields.extend(present);
        Ok(Object::sorted(fields))
    }
}

/// A walk through names in ascending order, asked about names in ascending order: each answer
/// steps past the names below it, so one walk costs the two lists' lengths together.
struct Cursor<'a> {
    names: &'a [Arc<str>],
    at: usize,
}

impl<'a> Cursor<'a> {
    const fn new(names: &'a [Arc<str>]) -> Self {
        Self { names, at: 0 }
    }

    fn holds(&mut self, name: &str) -> bool {
        while self.names.get(self.at).is_some_and(|held| **held < *name) {
            self.at += 1;
        }
        self.names.get(self.at).is_some_and(|held| **held == *name)
    }
}

/// Where a row is written from: an object's decoded fields, or its encoding read field by field.
#[derive(Clone)]
enum Source<'a> {
    Object(&'a Object),
    Encoded(Entries<'a>),
}

/// A field's value as its source holds it.
#[derive(Clone, Copy)]
enum Held<'a> {
    Value(&'a Value),
    Encoded(&'a [u8]),
}

impl Held<'_> {
    fn write(self, out: &mut Writer) {
        match self {
            Self::Value(value) => value.write(out),
            Self::Encoded(bytes) => out.raw(bytes),
        }
    }
}

impl<'a> Source<'a> {
    /// The source's fields in ascending order of name, but those `skip` names.
    fn fields(&self, skip: &'a [Arc<str>]) -> impl Iterator<Item = (&'a str, Held<'a>)> {
        let (object, encoded) = match self {
            Self::Object(object) => (Some(object.iter()), None),
            Self::Encoded(entries) => (None, Some(entries.clone())),
        };
        let mut skipped = Cursor::new(skip);
        object
            .into_iter()
            .flatten()
            .map(|(name, value)| (name, Held::Value(value)))
            .chain(
                encoded
                    .into_iter()
                    .flatten()
                    .map(|(name, bytes)| (name, Held::Encoded(bytes))),
            )
            .filter(move |(name, _)| !skipped.holds(name))
    }
}

/// The fields of a stored row ([`Shape::fields`]).
#[derive(Clone)]
pub struct Fields<'a> {
    names: &'a [Arc<str>],
    bitmap: &'a [u8],
    input: Reader<'a>,
    /// The next of the shape's names to look for in the bitmap.
    at: usize,
    /// How many of the fields the shape lacks are left, once its own are read.
    extras: Option<usize>,
}

impl<'a> Iterator for Fields<'a> {
    type Item = (&'a str, &'a [u8]);

    fn next(&mut self) -> Option<Self::Item> {
        let name = loop {
            let Some(name) = self.names.get(self.at) else {
                if self.extras.is_none() {
                    self.extras = Some(self.input.count().ok()?);
                }
                let left = self.extras.as_mut()?;
                *left = left.checked_sub(1)?;
                break self.input.text().ok()?;
            };
            let index = self.at;
            self.at += 1;
            if self.bitmap.get(index / 8)? & (1 << (index % 8)) != 0 {
                break &**name;
            }
        };
        let start = self.input.at();
        Value::skip(&mut self.input).ok()?;
        Some((name, self.input.since(start)))
    }
}
