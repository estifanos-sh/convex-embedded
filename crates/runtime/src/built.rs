//! docs/spec/runtime/engine.yaml, Built

use std::ffi::c_int;
use std::hash::BuildHasher;

use hashbrown::HashTable;
use rustc_hash::FxBuildHasher;

use ::value::{Limits, Minted, Reader, Refusal, Tag, Writer};

use crate::value::{Context, Held, Shape, Spare, Stack, Thrown};

#[derive(Default)]
pub(crate) struct Builder {
    values: Spare,
    names: Vec<(usize, usize)>,
    text: String,
    /// docs/spec/runtime/engine.yaml, Built
    templates: HashTable<(usize, usize, Shape<'static>)>,
    keys: Vec<u8>,
    key: Vec<u8>,
}

impl Builder {
    /// docs/spec/runtime/engine.yaml, Built
    pub(crate) fn build<'c>(
        &mut self,
        ctx: &'c Context,
        bytes: &[u8],
        placeholder: &Held<'_>,
    ) -> Result<Held<'c>, Refusal> {
        #[cfg(feature = "tally")]
        crate::tally::built(bytes.len());
        self.names.clear();
        let values = Stack::new(ctx, std::mem::take(&mut self.values));
        let mut frame = Build {
            ctx,
            input: Reader::new(bytes),
            bytes,
            placeholder,
            values,
            builder: self,
        };
        let built = frame
            .value(0)
            .and_then(|built| frame.input.finish().map(|()| built));
        self.values = frame.values.spare();
        self.templates.clear();
        self.keys.clear();
        built
    }
}

/// docs/spec/runtime/engine.yaml, Built
struct Build<'b, 'c> {
    ctx: &'c Context,
    input: Reader<'b>,
    bytes: &'b [u8],
    placeholder: &'b Held<'b>,
    values: Stack<'c>,
    builder: &'b mut Builder,
}

impl<'c> Build<'_, 'c> {
    fn value(&mut self, depth: usize) -> Result<Held<'c>, Refusal> {
        let at = self.input.at();
        let built = match self.input.byte()? {
            Tag::NULL => Ok(self.ctx.null()),
            Tag::FALSE => Ok(self.ctx.boolean(false)),
            Tag::TRUE => Ok(self.ctx.boolean(true)),
            Tag::FLOAT64 => Ok(self.ctx.number(self.input.f64()?)),
            Tag::INT64 => self.ctx.bigint(self.input.i64()?),
            Tag::STRING => self.ctx.string(self.input.text()?),
            Tag::ID => {
                let id = Minted::read(&mut self.input)?;
                self.builder.text.clear();
                id.push(&mut self.builder.text);
                self.ctx.string(&self.builder.text)
            }
            Tag::BYTES => self.ctx.buffer(self.input.slice()?),
            Tag::COMMIT_TS if self.placeholder.is_object() => Ok(self.ctx.dup(self.placeholder)),
            Tag::ARRAY | Tag::OBJECT if depth >= Limits::VALUE_NESTING => {
                return Err(self
                    .input
                    .refusal_at(at, "a value nested within the depth limit"));
            }
            Tag::ARRAY => self.array(depth)?,
            Tag::OBJECT => Ok(self.object(depth)?),
            _ => return Err(self.input.refusal_at(at, "a value's tag")),
        };
        built.map_err(|Thrown| self.input.refusal_at(at, "a value QuickJS could allocate"))
    }

    fn array(&mut self, depth: usize) -> Result<Result<Held<'c>, Thrown>, Refusal> {
        let at = self.input.at();
        let count = self.input.count()?;
        let base = self.values.len();
        for _ in 0..count {
            let item = self.value(depth + 1)?;
            self.values.push(item);
        }
        if c_int::try_from(count).is_err() {
            return Err(self.input.refusal_at(at, "an array QuickJS can hold"));
        }
        Ok(self.values.array(base))
    }

    /// docs/spec/runtime/engine.yaml, Built
    fn object(&mut self, depth: usize) -> Result<Held<'c>, Refusal> {
        let at = self.input.at();
        let count = self.input.count()?;
        let base = self.values.len();
        let first = self.builder.names.len();
        for _ in 0..count {
            let length = self.input.text()?.len();
            let end = self.input.at();
            let value = self.value(depth + 1)?;
            self.builder.names.push((end - length, end));
            self.values.push(value);
        }
        let Builder {
            names,
            templates,
            keys,
            key,
            ..
        } = &mut *self.builder;
        key.clear();
        for &(start, end) in &names[first..] {
            Writer::varint(key, (end - start) as u64);
            key.extend_from_slice(&self.bytes[start..end]);
        }
        let template = templates.find(
            FxBuildHasher.hash_one(key.as_slice()),
            |&(start, end, _)| keys[start..end] == key[..],
        );
        let object = if let Some((_, _, shape)) = template {
            self.values.object(shape, base)
        } else {
            self.define(base, first)
        };
        self.builder.names.truncate(first);
        object.map_err(|Thrown| {
            self.input
                .refusal_at(at, "an object QuickJS could allocate")
        })
    }

    /// docs/spec/runtime/engine.yaml, Built
    fn define(&mut self, base: usize, first: usize) -> Result<Held<'c>, Thrown> {
        let object = self.ctx.object()?;
        let names = &self.builder.names[first..];
        let mut values = self.values.drain(base);
        let defined = names
            .iter()
            .zip(values.by_ref())
            .try_for_each(|(&(start, end), value)| {
                let name = std::str::from_utf8(&self.bytes[start..end]).map_err(|_| Thrown)?;
                object.set_atom(&self.ctx.atom(name).ok_or(Thrown)?, value)
            });
        values.for_each(drop);
        defined?;
        let Ok(count) = c_int::try_from(names.len()) else {
            return Ok(object);
        };
        let Some(shape) = object.shape(count) else {
            return Ok(object);
        };
        let Builder {
            templates,
            keys,
            key,
            ..
        } = &mut *self.builder;
        let start = keys.len();
        keys.extend_from_slice(key);
        templates.insert_unique(
            FxBuildHasher.hash_one(key.as_slice()),
            (start, keys.len(), shape.keep()),
            |&(start, end, _)| FxBuildHasher.hash_one(&keys[start..end]),
        );
        Ok(object)
    }
}
