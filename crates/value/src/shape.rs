use std::sync::Arc;

use crate::{Entries, Object, Reader, Refusal, Value, Writer};

/// docs/spec/runtime/value.yaml, Shaped
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shape {
    names: Vec<Arc<str>>,
}

impl Shape {
    /// docs/spec/runtime/value.yaml, Shaped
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

    /// docs/spec/runtime/value.yaml, Shaped
    pub fn write_encoded(
        &self,
        document: &[u8],
        skip: &[Arc<str>],
        out: &mut Writer,
    ) -> Result<(), Refusal> {
        self.write_from(&Entries::new(document)?, skip, out);
        Ok(())
    }

    /// docs/spec/runtime/value.yaml, Shaped
    pub fn decode(&self, bytes: &[u8]) -> Result<Object, Refusal> {
        let mut input = Reader::new(bytes);
        let fields = self.read(&mut input)?;
        input.finish()?;
        Ok(fields)
    }

    /// docs/spec/runtime/value.yaml, Shaped
    fn write_from(&self, source: &Entries<'_>, skip: &[Arc<str>], out: &mut Writer) {
        let mut extras = 0usize;
        let mut byte = 0u8;
        let mut held = Self::kept(source, skip).peekable();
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
        let mut held = Self::kept(source, skip).peekable();
        for name in &self.names {
            while held.next_if(|(field, _)| *field < &**name).is_some() {}
            if let Some((_, value)) = held.next_if(|(field, _)| *field == &**name) {
                out.raw(value);
            }
        }
        out.count(extras);
        let mut names = self.names.iter().peekable();
        for (name, value) in Self::kept(source, skip) {
            while names.next_if(|held| &***held < name).is_some() {}
            if names.peek().is_some_and(|held| &***held == name) {
                continue;
            }
            out.str(name);
            out.raw(value);
        }
    }

    /// docs/spec/runtime/value.yaml, Shaped
    fn kept<'a>(
        entries: &Entries<'a>,
        skip: &'a [Arc<str>],
    ) -> impl Iterator<Item = (&'a str, &'a [u8])> + use<'a> {
        let mut skipped = Cursor::new(skip);
        entries
            .clone()
            .filter(move |(name, _)| !skipped.holds(name))
    }

    /// docs/spec/runtime/value.yaml, Shaped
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

    /// docs/spec/runtime/value.yaml, Shaped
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
        let mut fields: Vec<(Arc<str>, Value)> = input.reserve(present.len() + count);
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

/// docs/spec/runtime/value.yaml, Shaped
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

/// docs/spec/runtime/value.yaml, Shaped
#[derive(Clone)]
pub struct Fields<'a> {
    names: &'a [Arc<str>],
    bitmap: &'a [u8],
    input: Reader<'a>,
    /// docs/spec/runtime/value.yaml, Shaped
    at: usize,
    /// docs/spec/runtime/value.yaml, Shaped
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
