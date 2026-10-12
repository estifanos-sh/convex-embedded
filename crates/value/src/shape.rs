use std::sync::Arc;

use crate::{Object, Reader, Refusal, Value, Writer};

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
        self.write_without(fields, skip, &mut out);
        out.finish()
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
        self.write_without(fields, &[], out);
    }

    /// Writes the row in three walks over the shape's names and the row's fields side by side,
    /// both in ascending order, so it holds nothing but the bitmap byte it is filling: the
    /// bitmap, the present fields' values, then the fields the shape lacks.
    fn write_without(&self, fields: &Object, skip: &[Arc<str>], out: &mut Writer) {
        let mut extras = 0usize;
        let mut byte = 0u8;
        let mut skipped = Cursor::new(skip);
        let mut held = fields
            .iter()
            .filter(|(name, _)| !skipped.holds(name))
            .peekable();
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
        let mut skipped = Cursor::new(skip);
        let mut held = fields
            .iter()
            .filter(|(name, _)| !skipped.holds(name))
            .peekable();
        for name in &self.names {
            while held.next_if(|(field, _)| *field < &**name).is_some() {}
            if let Some((_, value)) = held.next_if(|(field, _)| *field == &**name) {
                value.write(out);
            }
        }
        out.count(extras);
        let mut names = self.names.iter().peekable();
        let mut skipped = Cursor::new(skip);
        for (name, value) in fields.iter().filter(|(name, _)| !skipped.holds(name)) {
            while names.next_if(|held| &***held < name).is_some() {}
            if names.peek().is_some_and(|held| &***held == name) {
                continue;
            }
            out.str(name);
            value.write(out);
        }
    }

    /// The fields `wanted` names, in ascending order, of the row `bytes` encode under this shape,
    /// every other field read past without being built: a row's index keys read its indexed
    /// columns alone. The shape's names and the row's extra fields are each stepped through
    /// beside `wanted`.
    pub fn select(&self, bytes: &[u8], wanted: &[Arc<str>]) -> Result<Object, Refusal> {
        let mut input = Reader::new(bytes);
        let width = self.names.len().div_ceil(8);
        let mut bitmap = Vec::with_capacity(width);
        for _ in 0..width {
            bitmap.push(input.byte()?);
        }
        let mut present: Vec<(Arc<str>, Value)> = Vec::new();
        let mut chosen = Cursor::new(wanted);
        for (index, name) in self.names.iter().enumerate() {
            if bitmap[index / 8] & (1 << (index % 8)) == 0 {
                continue;
            }
            if chosen.holds(name) {
                present.push((Arc::clone(name), Value::read(&mut input)?));
            } else {
                Value::skip(&mut input)?;
            }
        }
        let mut fields: Vec<(Arc<str>, Value)> = Vec::new();
        let mut present = present.into_iter().peekable();
        let mut chosen = Cursor::new(wanted);
        for _ in 0..input.count()? {
            let name = input.text()?;
            if chosen.holds(name) {
                while let Some(field) = present.next_if(|(held, _)| **held < *name) {
                    fields.push(field);
                }
                fields.push((Arc::from(name), Value::read(&mut input)?));
            } else {
                Value::skip(&mut input)?;
            }
        }
        fields.extend(present);
        Ok(Object::sorted(fields))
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
