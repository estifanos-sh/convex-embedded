//! docs/spec/runtime/engine.yaml, Built

use std::ffi::c_int;
use std::hash::BuildHasher;

use hashbrown::HashTable;
use rustc_hash::FxBuildHasher;

use value::{Limits, Minted, Reader, Refusal, Tag, Writer};

use crate::sys::{self, JSContext, JSValue};

#[derive(Default)]
pub(crate) struct Builder {
    values: Vec<JSValue>,
    names: Vec<(usize, usize)>,
    text: String,
    /// docs/spec/runtime/engine.yaml, Built
    templates: HashTable<(usize, usize, *mut sys::JSShape)>,
    keys: Vec<u8>,
    key: Vec<u8>,
}

impl Builder {
    /// docs/spec/runtime/engine.yaml, Built
    pub(crate) fn build(
        &mut self,
        ctx: *mut JSContext,
        bytes: &[u8],
        placeholder: JSValue,
    ) -> Result<JSValue, Refusal> {
        #[cfg(feature = "tally")]
        crate::tally::built(bytes.len());
        let mut input = Reader::new(bytes);
        let mut names = std::mem::take(&mut self.names);
        names.clear();
        let built = self.value(ctx, &mut input, bytes, placeholder, 0, &mut names);
        self.names = names;
        for (_, _, shape) in self.templates.drain() {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe { sys::JS_FreeShapeRef(ctx, shape) };
        }
        self.keys.clear();
        let built = built?;
        if let Err(refusal) = input.finish() {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe { sys::JS_FreeValue(ctx, built) };
            return Err(refusal);
        }
        Ok(built)
    }

    fn value(
        &mut self,
        ctx: *mut JSContext,
        input: &mut Reader<'_>,
        bytes: &[u8],
        placeholder: JSValue,
        depth: usize,
        names: &mut Vec<(usize, usize)>,
    ) -> Result<JSValue, Refusal> {
        let at = input.at();
        let built = match input.byte()? {
            Tag::NULL => JSValue::NULL,
            Tag::FALSE => JSValue::FALSE,
            Tag::TRUE => JSValue::TRUE,
            Tag::FLOAT64 => JSValue::number(input.f64()?),
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            Tag::INT64 => unsafe { sys::JS_NewBigInt64(ctx, input.i64()?) },
            Tag::STRING => string(ctx, input.text()?),
            Tag::ID => {
                let id = Minted::read(input)?;
                self.text.clear();
                id.push(&mut self.text);
                string(ctx, &self.text)
            }
            Tag::BYTES => {
                let bytes = input.slice()?;
                // SAFETY: docs/spec/runtime/engine.yaml, Freed
                unsafe { sys::JS_NewArrayBufferCopy(ctx, bytes.as_ptr(), bytes.len()) }
            }
            Tag::COMMIT_TS if placeholder.is_object() => {
                // SAFETY: docs/spec/runtime/engine.yaml, Freed
                unsafe { sys::JS_DupValue(ctx, placeholder) }
            }
            Tag::ARRAY | Tag::OBJECT if depth >= Limits::VALUE_NESTING => {
                return Err(input.refusal_at(at, "a value nested within the depth limit"));
            }
            Tag::ARRAY => self.array(ctx, input, bytes, placeholder, depth, names)?,
            Tag::OBJECT => self.object(ctx, input, bytes, placeholder, depth, names)?,
            _ => return Err(input.refusal_at(at, "a value's tag")),
        };
        if built.is_exception() {
            return Err(input.refusal_at(at, "a value QuickJS could allocate"));
        }
        Ok(built)
    }

    fn array(
        &mut self,
        ctx: *mut JSContext,
        input: &mut Reader<'_>,
        bytes: &[u8],
        placeholder: JSValue,
        depth: usize,
        names: &mut Vec<(usize, usize)>,
    ) -> Result<JSValue, Refusal> {
        let at = input.at();
        let count = input.count()?;
        let base = self.values.len();
        for _ in 0..count {
            match self.value(ctx, input, bytes, placeholder, depth + 1, names) {
                Ok(item) => self.values.push(item),
                Err(refusal) => {
                    self.unwind(ctx, base);
                    return Err(refusal);
                }
            }
        }
        let Ok(count) = c_int::try_from(count) else {
            self.unwind(ctx, base);
            return Err(input.refusal_at(at, "an array QuickJS can hold"));
        };
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let array = unsafe { sys::JS_NewArrayFrom(ctx, count, self.values[base..].as_ptr()) };
        self.values.truncate(base);
        Ok(array)
    }

    /// docs/spec/runtime/engine.yaml, Built
    fn object(
        &mut self,
        ctx: *mut JSContext,
        input: &mut Reader<'_>,
        bytes: &[u8],
        placeholder: JSValue,
        depth: usize,
        names: &mut Vec<(usize, usize)>,
    ) -> Result<JSValue, Refusal> {
        let at = input.at();
        let count = input.count()?;
        let base = self.values.len();
        let first = names.len();
        for _ in 0..count {
            let field = input.text().and_then(|name| {
                let end = input.at();
                let name = (end - name.len(), end);
                Ok((
                    name,
                    self.value(ctx, input, bytes, placeholder, depth + 1, names)?,
                ))
            });
            match field {
                Ok((name, value)) => {
                    names.push(name);
                    self.values.push(value);
                }
                Err(refusal) => {
                    self.unwind(ctx, base);
                    names.truncate(first);
                    return Err(refusal);
                }
            }
        }
        let fields = &names[first..];
        self.key.clear();
        for &(start, end) in fields {
            Writer::varint(&mut self.key, (end - start) as u64);
            self.key.extend_from_slice(&bytes[start..end]);
        }
        let template = self.templates.find(
            FxBuildHasher.hash_one(self.key.as_slice()),
            |&(start, end, _)| self.keys[start..end] == self.key[..],
        );
        let object = if let Some(&(_, _, shape)) = template {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe { sys::JS_NewObjectFromShapeRef(ctx, shape, self.values[base..].as_mut_ptr()) }
        } else {
            self.define(ctx, base, bytes, fields)
        };
        self.values.truncate(base);
        names.truncate(first);
        if object.is_exception() {
            return Err(input.refusal_at(at, "an object QuickJS could allocate"));
        }
        Ok(object)
    }

    /// docs/spec/runtime/engine.yaml, Built
    fn define(
        &mut self,
        ctx: *mut JSContext,
        base: usize,
        bytes: &[u8],
        names: &[(usize, usize)],
    ) -> JSValue {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let object = unsafe { sys::JS_NewObject(ctx) };
        let mut values = self.values.drain(base..);
        if object.is_exception() {
            for value in values {
                // SAFETY: docs/spec/runtime/engine.yaml, Freed
                unsafe { sys::JS_FreeValue(ctx, value) };
            }
            return object;
        }
        let mut defined = true;
        for (&(start, end), value) in names.iter().zip(values.by_ref()) {
            let name = &bytes[start..end];
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe {
                let key = sys::JS_NewAtomLen(ctx, name.as_ptr().cast(), name.len());
                if key == 0 {
                    sys::JS_FreeValue(ctx, value);
                    defined = false;
                    break;
                }
                let held = sys::JS_DefinePropertyValue(
                    ctx,
                    object,
                    key,
                    value,
                    sys::JS_PROP_CONFIGURABLE_WRITABLE_ENUMERABLE,
                );
                sys::JS_FreeAtom(ctx, key);
                if held < 0 {
                    defined = false;
                    break;
                }
            }
        }
        for value in values {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe { sys::JS_FreeValue(ctx, value) };
        }
        if !defined {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe { sys::JS_FreeValue(ctx, object) };
            return JSValue::EXCEPTION;
        }
        let Ok(count) = c_int::try_from(names.len()) else {
            return object;
        };
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let shape = unsafe { sys::JS_GetShapeRef(ctx, object, count) };
        if shape.is_null() {
            return object;
        }
        let start = self.keys.len();
        self.keys.extend_from_slice(&self.key);
        let keys = &self.keys;
        self.templates.insert_unique(
            FxBuildHasher.hash_one(self.key.as_slice()),
            (start, keys.len(), shape),
            |&(start, end, _)| FxBuildHasher.hash_one(&keys[start..end]),
        );
        object
    }

    /// docs/spec/runtime/engine.yaml, Built
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn unwind(&mut self, ctx: *mut JSContext, values: usize) {
        for value in self.values.drain(values..) {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe { sys::JS_FreeValue(ctx, value) };
        }
    }
}

fn string(ctx: *mut JSContext, text: &str) -> JSValue {
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    unsafe { sys::JS_NewStringLen(ctx, text.as_ptr().cast(), text.len()) }
}
