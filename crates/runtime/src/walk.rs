//! docs/spec/runtime/engine.yaml, Built, Encoded

use std::ffi::c_int;
use std::hash::BuildHasher;

use hashbrown::HashTable;
use rustc_hash::{FxBuildHasher, FxHashMap};

use value::{Limits, Minted, Reader, Refusal, Tag, Writer};

use crate::sys::{self, JSAtom, JSContext, JSValue};

/// docs/spec/runtime/engine.yaml, Encoded
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unencodable {
    /// docs/spec/runtime/engine.yaml, Encoded
    Kind(&'static str),
    /// docs/spec/runtime/engine.yaml, Encoded
    Depth,
    /// docs/spec/runtime/engine.yaml, Encoded
    Thrown,
}

impl Unencodable {
    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::Kind(kind) => kind,
            Self::Depth => "a value nested deeper than Convex admits",
            Self::Thrown => "reading the value threw",
        }
    }
}

/// docs/spec/runtime/engine.yaml, Built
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

/// docs/spec/runtime/engine.yaml, Encoded
struct Layout {
    shape: *mut sys::JSShape,
    table: *mut sys::JSPropertyEnum,
    count: u32,
    names: Vec<u8>,
    keys: Vec<(usize, usize, usize)>,
}

/// docs/spec/runtime/engine.yaml, Encoded
type Spare = (Vec<u8>, Vec<(usize, usize, usize)>);

impl Layout {
    /// docs/spec/runtime/engine.yaml, Encoded
    fn entries(&self) -> &[sys::JSPropertyEnum] {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { std::slice::from_raw_parts(self.table, self.count as usize) }
    }

    fn free(self, ctx: *mut JSContext, spare: &mut Vec<Spare>) {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe {
            sys::JS_FreePropertyEnum(ctx, self.table, self.count);
            if !self.shape.is_null() {
                sys::JS_FreeShapeRef(ctx, self.shape);
            }
        }
        let (mut names, mut keys) = (self.names, self.keys);
        names.clear();
        keys.clear();
        spare.push((names, keys));
    }
}

/// docs/spec/runtime/engine.yaml, Encoded
#[derive(Default)]
pub(crate) struct Encoder {
    pub(crate) out: Vec<u8>,
    /// docs/spec/runtime/engine.yaml, Encoded
    layouts: FxHashMap<*const sys::JSShape, Layout>,
    spare: Vec<Spare>,
    /// docs/spec/runtime/engine.yaml, Encoded
    answers: Vec<JSValue>,
    /// docs/spec/runtime/engine.yaml, Encoded
    held: Vec<JSValue>,
}

/// docs/spec/runtime/engine.yaml, Encoded
#[derive(Clone, Copy)]
pub(crate) struct Realm {
    pub(crate) ctx: *mut JSContext,
    pub(crate) placeholder: JSValue,
    pub(crate) object_prototype: JSValue,
    pub(crate) array_map: JSValue,
    pub(crate) array: JSValue,
    pub(crate) species: JSAtom,
    pub(crate) array_species: JSValue,
    pub(crate) pass: Pass,
}

/// docs/spec/runtime/engine.yaml, Encoded
#[derive(Clone, Copy)]
pub(crate) enum Pass {
    /// A value as the handler handed it, which convex-js converts.
    Handed,
    /// A value already taken in Convex's order: the joined whole, or a port call's
    /// (docs/spec/mutations/nested.yaml, Serial).
    Captured,
}

/// docs/spec/runtime/engine.yaml, Encoded
#[derive(Clone, Copy)]
enum Place<'a> {
    Root(JSValue),
    Field(&'a Place<'a>, JSAtom),
    Item(&'a Place<'a>, u32),
}

impl Place<'_> {
    /// docs/spec/runtime/engine.yaml, Encoded
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn steps(self, ctx: *mut JSContext) -> (JSValue, JSValue) {
        let mut steps = Vec::new();
        let mut at = self;
        let root = loop {
            at = match at {
                Self::Root(root) => break root,
                Self::Field(under, name) => {
                    // SAFETY: docs/spec/runtime/engine.yaml, Freed
                    steps.push(unsafe { sys::JS_AtomToString(ctx, name) });
                    *under
                }
                Self::Item(under, index) => {
                    steps.push(JSValue::number(f64::from(index)));
                    *under
                }
            };
        };
        let count = c_int::try_from(steps.len()).unwrap_or(0);
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let steps = unsafe { sys::JS_NewArrayFrom(ctx, count, steps.as_ptr()) };
        (root, steps)
    }
}

impl Encoder {
    /// docs/spec/runtime/engine.yaml, Encoded
    pub(crate) fn encode(&mut self, realm: Realm, value: JSValue) -> Result<(), Unencodable> {
        self.out.clear();
        if value.is_undefined() {
            self.out.push(Tag::NULL);
            return Ok(());
        }
        let mut written = self.value(realm, value, 0, Place::Root(value));
        if !self.answers.is_empty() {
            written = self.joined(realm, written);
        }
        for (_, layout) in self.layouts.drain() {
            layout.free(realm.ctx, &mut self.spare);
        }
        #[cfg(feature = "tally")]
        crate::tally::encoded(self.out.len());
        written
    }

    fn value(
        &mut self,
        realm: Realm,
        value: JSValue,
        depth: usize,
        place: Place<'_>,
    ) -> Result<(), Unencodable> {
        match value.tag() {
            sys::JS_TAG_NULL => self.out.push(Tag::NULL),
            sys::JS_TAG_BOOL => self.out.push(if value.int32() == 0 {
                Tag::FALSE
            } else {
                Tag::TRUE
            }),
            sys::JS_TAG_INT => self.float(f64::from(value.int32())),
            sys::JS_TAG_FLOAT64 => self.float(value.float64()),
            sys::JS_TAG_BIG_INT | sys::JS_TAG_SHORT_BIG_INT => self.bigint(realm.ctx, value)?,
            sys::JS_TAG_STRING | sys::JS_TAG_STRING_ROPE => self.string(realm.ctx, value)?,
            sys::JS_TAG_OBJECT => self.object(realm, value, depth, place)?,
            sys::JS_TAG_UNDEFINED => {
                return Err(Unencodable::Kind("undefined is not a Convex value"));
            }
            _ => return Err(Unencodable::Kind("a symbol is not a Convex value")),
        }
        Ok(())
    }

    fn float(&mut self, value: f64) {
        self.out.push(Tag::FLOAT64);
        let value = if value.is_nan() {
            f64::from_bits(Tag::NAN)
        } else {
            value
        };
        self.out.extend_from_slice(&value.to_le_bytes());
    }

    fn bigint(&mut self, ctx: *mut JSContext, value: JSValue) -> Result<(), Unencodable> {
        let mut int = 0;
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        if unsafe { sys::JS_ToBigInt64(ctx, &raw mut int, value) } < 0 {
            return Err(Unencodable::Thrown);
        }
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let exact = unsafe {
            let back = sys::JS_NewBigInt64(ctx, int);
            let same = sys::JS_IsStrictEqual(ctx, back, value);
            sys::JS_FreeValue(ctx, back);
            same
        };
        if !exact {
            return Err(Unencodable::Kind(
                "a BigInt past 64 bits is not a Convex value",
            ));
        }
        self.out.push(Tag::INT64);
        Writer::varint(&mut self.out, Writer::zigzag(int));
        Ok(())
    }

    fn string(&mut self, ctx: *mut JSContext, value: JSValue) -> Result<(), Unencodable> {
        let mut len = 0;
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let text = unsafe { sys::JS_ToCStringLen2(ctx, &raw mut len, value, false) };
        if text.is_null() {
            return Err(Unencodable::Thrown);
        }
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let bytes = unsafe { std::slice::from_raw_parts(text.cast::<u8>(), len) };
        let id = std::str::from_utf8(bytes).ok().and_then(Minted::decode);
        if let Some(id) = id {
            self.out.push(Tag::ID);
            self.text(id.table.as_bytes());
            self.out.extend_from_slice(&id.bits);
        } else {
            self.out.push(Tag::STRING);
            self.text(bytes);
        }
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_FreeCString(ctx, text) };
        Ok(())
    }

    fn text(&mut self, bytes: &[u8]) {
        Writer::varint(&mut self.out, bytes.len() as u64);
        self.out.extend_from_slice(bytes);
    }

    fn object(
        &mut self,
        realm: Realm,
        value: JSValue,
        depth: usize,
        place: Place<'_>,
    ) -> Result<(), Unencodable> {
        let ctx = realm.ctx;
        if depth >= Limits::VALUE_NESTING {
            return Err(Unencodable::Depth);
        }
        if value.ptr() == realm.placeholder.ptr() && realm.placeholder.is_object() {
            self.out.push(Tag::COMMIT_TS);
            return Ok(());
        }
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        if unsafe { sys::JS_IsProxy(value) } {
            return self.mapped(realm, value, place);
        }
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        if unsafe { sys::JS_IsArray(value) } {
            return match realm.pass {
                Pass::Handed if Self::mapping(realm, value)? => self.mapped(realm, value, place),
                Pass::Handed | Pass::Captured => self.array(realm, value, depth, place),
            };
        }
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        if unsafe { sys::JS_IsArrayBuffer(value) } {
            let mut size = 0;
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            let bytes = unsafe { sys::JS_GetArrayBuffer(ctx, &raw mut size, value) };
            if bytes.is_null() {
                return Err(Unencodable::Kind(
                    "a detached ArrayBuffer is not a Convex value",
                ));
            }
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            let bytes = unsafe { std::slice::from_raw_parts(bytes, size) };
            self.out.push(Tag::BYTES);
            self.text(bytes);
            return Ok(());
        }
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let prototype = unsafe { sys::JS_GetPrototype(ctx, value) };
        if prototype.is_exception() {
            return Err(Unencodable::Thrown);
        }
        let plain =
            prototype.tag() == sys::JS_TAG_NULL || prototype.ptr() == realm.object_prototype.ptr();
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_FreeValue(ctx, prototype) };
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        if !plain || unsafe { sys::JS_IsFunction(ctx, value) } {
            return Err(Unencodable::Kind(
                "only plain objects, arrays and ArrayBuffers are Convex values",
            ));
        }
        self.fields(realm, value, depth, place)
    }

    /// docs/spec/runtime/engine.yaml, Encoded
    fn mapping(realm: Realm, value: JSValue) -> Result<bool, Unencodable> {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let (map, constructor) = unsafe {
            (
                sys::JS_NewAtom(realm.ctx, c"map".as_ptr()),
                sys::JS_NewAtom(realm.ctx, c"constructor".as_ptr()),
            )
        };
        let native = Self::builtin(realm, value, map, realm.array_map, false)
            .and_then(|held| {
                Ok(held && Self::builtin(realm, value, constructor, realm.array, false)?)
            })
            .and_then(|held| {
                Ok(held
                    && Self::builtin(realm, realm.array, realm.species, realm.array_species, true)?)
            });
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe {
            sys::JS_FreeAtom(realm.ctx, map);
            sys::JS_FreeAtom(realm.ctx, constructor);
        }
        Ok(!native?)
    }

    /// docs/spec/runtime/engine.yaml, Encoded
    fn builtin(
        realm: Realm,
        value: JSValue,
        name: JSAtom,
        expected: JSValue,
        accessor: bool,
    ) -> Result<bool, Unencodable> {
        let ctx = realm.ctx;
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let mut at = unsafe { sys::JS_DupValue(ctx, value) };
        let held = loop {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            if at.tag() == sys::JS_TAG_NULL || unsafe { sys::JS_IsProxy(at) } {
                break Ok(false);
            }
            let mut descriptor = std::mem::MaybeUninit::<sys::JSPropertyDescriptor>::uninit();
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            let found = unsafe { sys::JS_GetOwnProperty(ctx, descriptor.as_mut_ptr(), at, name) };
            if found < 0 {
                break Err(Unencodable::Thrown);
            }
            if found > 0 {
                // SAFETY: docs/spec/runtime/engine.yaml, Freed
                break Ok(unsafe {
                    let descriptor = descriptor.assume_init();
                    let kind = descriptor.flags & sys::JS_PROP_GETSET != 0;
                    let held = if accessor {
                        descriptor.getter
                    } else {
                        descriptor.value
                    };
                    let same = kind == accessor && held.is_object() && held.ptr() == expected.ptr();
                    sys::JS_FreeValue(ctx, descriptor.getter);
                    sys::JS_FreeValue(ctx, descriptor.setter);
                    sys::JS_FreeValue(ctx, descriptor.value);
                    same
                });
            }
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            let next = unsafe { sys::JS_GetPrototype(ctx, at) };
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe { sys::JS_FreeValue(ctx, at) };
            at = next;
            if at.is_exception() {
                break Err(Unencodable::Thrown);
            }
        };
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_FreeValue(ctx, at) };
        held
    }

    /// docs/spec/runtime/engine.yaml, Encoded
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn mapped(
        &mut self,
        realm: Realm,
        value: JSValue,
        place: Place<'_>,
    ) -> Result<(), Unencodable> {
        let ctx = realm.ctx;
        let (root, steps) = place.steps(ctx);
        if steps.is_exception() {
            return Err(Unencodable::Thrown);
        }
        let mut handed = [value, root, steps];
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let answer = unsafe {
            let mapped = crate::engine::state(ctx).mapped;
            sys::JS_Call(ctx, mapped, JSValue::UNDEFINED, 3, handed.as_mut_ptr())
        };
        if answer.is_exception() {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe { sys::JS_FreeValue(ctx, steps) };
            return Err(Unencodable::Thrown);
        }
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let placed = unsafe { sys::JS_NewArrayFrom(ctx, 2, [answer, steps].as_ptr()) };
        if placed.is_exception() {
            return Err(Unencodable::Thrown);
        }
        self.answers.push(placed);
        self.out.push(Tag::NULL);
        Ok(())
    }

    /// docs/spec/runtime/engine.yaml, Encoded
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn joined(
        &mut self,
        realm: Realm,
        written: Result<(), Unencodable>,
    ) -> Result<(), Unencodable> {
        let ctx = realm.ctx;
        let answers = std::mem::take(&mut self.answers);
        if written.is_err() {
            for placed in answers {
                // SAFETY: docs/spec/runtime/engine.yaml, Freed
                unsafe { sys::JS_FreeValue(ctx, placed) };
            }
            return written;
        }
        let count = c_int::try_from(answers.len()).unwrap_or(0);
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let whole = unsafe {
            let answers = sys::JS_NewArrayFrom(ctx, count, answers.as_ptr());
            let mut handed = [crate::engine::rebuilt(ctx, &self.out), answers];
            let joined = crate::engine::state(ctx).joined;
            let whole = sys::JS_Call(ctx, joined, JSValue::UNDEFINED, 2, handed.as_mut_ptr());
            for held in handed {
                sys::JS_FreeValue(ctx, held);
            }
            whole
        };
        if whole.is_exception() {
            return Err(Unencodable::Thrown);
        }
        if whole.is_undefined() {
            return Err(Unencodable::Kind(""));
        }
        self.out.clear();
        let realm = Realm {
            pass: Pass::Captured,
            ..realm
        };
        let written = self.value(realm, whole, 0, Place::Root(whole));
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_FreeValue(ctx, whole) };
        written
    }

    fn array(
        &mut self,
        realm: Realm,
        value: JSValue,
        depth: usize,
        place: Place<'_>,
    ) -> Result<(), Unencodable> {
        let mut len = 0;
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        if unsafe { sys::JS_GetLength(realm.ctx, value, &raw mut len) } < 0 {
            return Err(Unencodable::Thrown);
        }
        let len = u32::try_from(len).map_err(|_| Unencodable::Kind("an array too long"))?;
        self.out.push(Tag::ARRAY);
        Writer::varint(&mut self.out, u64::from(len));
        for index in 0..len {
            if Self::hole(realm.ctx, value, index)? {
                if len as usize > Limits::ARRAY_ITEMS {
                    return Err(Unencodable::Kind("Array length is too long"));
                }
                self.out.push(Tag::NULL);
                continue;
            }
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            let item = unsafe { sys::JS_GetPropertyUint32(realm.ctx, value, index) };
            if item.is_exception() {
                return Err(Unencodable::Thrown);
            }
            let written = self.value(realm, item, depth + 1, Place::Item(&place, index));
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe { sys::JS_FreeValue(realm.ctx, item) };
            written?;
        }
        Ok(())
    }

    /// docs/spec/runtime/engine.yaml, Encoded
    fn hole(ctx: *mut JSContext, array: JSValue, index: u32) -> Result<bool, Unencodable> {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let held = unsafe {
            let atom = sys::JS_NewAtomUInt32(ctx, index);
            let held = sys::JS_HasProperty(ctx, array, atom);
            sys::JS_FreeAtom(ctx, atom);
            held
        };
        if held < 0 {
            return Err(Unencodable::Thrown);
        }
        Ok(held == 0)
    }

    /// docs/spec/runtime/engine.yaml, Encoded
    fn fields(
        &mut self,
        realm: Realm,
        value: JSValue,
        depth: usize,
        place: Place<'_>,
    ) -> Result<(), Unencodable> {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let shape = unsafe { sys::JS_GetShapeId(value) };
        let layout = if let Some(layout) = self.layouts.remove(&shape) {
            layout
        } else {
            let spare = self.spare.pop().unwrap_or_default();
            Self::layout(realm.ctx, value, spare)?
        };
        let base = self.held.len();
        let written = self
            .hold(realm.ctx, value, &layout)
            .and_then(|()| self.write_fields(realm, &layout, base, depth, place));
        for held in self.held.drain(base..) {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe { sys::JS_FreeValue(realm.ctx, held) };
        }
        if layout.shape.is_null() {
            layout.free(realm.ctx, &mut self.spare);
        } else if let Some(old) = self.layouts.insert(shape, layout) {
            old.free(realm.ctx, &mut self.spare);
        }
        written
    }

    /// docs/spec/runtime/engine.yaml, Encoded
    fn hold(
        &mut self,
        ctx: *mut JSContext,
        value: JSValue,
        layout: &Layout,
    ) -> Result<(), Unencodable> {
        for entry in layout.entries() {
            let field = if layout.shape.is_null() && !Self::enumerable(ctx, value, entry.atom)? {
                JSValue::UNDEFINED
            } else {
                // SAFETY: docs/spec/runtime/engine.yaml, Freed
                unsafe { sys::JS_GetProperty(ctx, value, entry.atom) }
            };
            if field.is_exception() {
                return Err(Unencodable::Thrown);
            }
            self.held.push(field);
        }
        Ok(())
    }

    /// docs/spec/runtime/engine.yaml, Encoded
    fn enumerable(ctx: *mut JSContext, value: JSValue, name: JSAtom) -> Result<bool, Unencodable> {
        let mut descriptor = std::mem::MaybeUninit::<sys::JSPropertyDescriptor>::uninit();
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let found = unsafe { sys::JS_GetOwnProperty(ctx, descriptor.as_mut_ptr(), value, name) };
        if found < 0 {
            return Err(Unencodable::Thrown);
        }
        if found == 0 {
            return Ok(false);
        }
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe {
            let descriptor = descriptor.assume_init();
            sys::JS_FreeValue(ctx, descriptor.getter);
            sys::JS_FreeValue(ctx, descriptor.setter);
            sys::JS_FreeValue(ctx, descriptor.value);
            Ok(descriptor.flags & sys::JS_PROP_ENUMERABLE != 0)
        }
    }

    /// docs/spec/runtime/engine.yaml, Encoded
    fn layout(ctx: *mut JSContext, value: JSValue, spare: Spare) -> Result<Layout, Unencodable> {
        let mut table = std::ptr::null_mut();
        let mut count = 0;
        let flags = sys::JS_GPN_STRING_MASK;
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        if unsafe { sys::JS_GetOwnPropertyNames(ctx, &raw mut table, &raw mut count, value, flags) }
            < 0
        {
            return Err(Unencodable::Thrown);
        }
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let entries = unsafe { std::slice::from_raw_parts(table, count as usize) };
        let (names, mut keys) = spare;
        keys.reserve(entries.len());
        let mut layout = Layout {
            shape: std::ptr::null_mut(),
            table,
            count,
            names,
            keys,
        };
        for (index, entry) in entries.iter().enumerate() {
            let mut len = 0;
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            let text = unsafe { sys::JS_AtomToCStringLen(ctx, &raw mut len, entry.atom) };
            if text.is_null() {
                continue;
            }
            let start = layout.names.len();
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            layout
                .names
                .extend_from_slice(unsafe { std::slice::from_raw_parts(text.cast(), len) });
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe { sys::JS_FreeCString(ctx, text) };
            layout.keys.push((start, layout.names.len(), index));
        }
        let names = &layout.names;
        layout
            .keys
            .sort_unstable_by(|a, b| names[a.0..a.1].cmp(&names[b.0..b.1]));
        if let Ok(count) = c_int::try_from(count) {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            layout.shape = unsafe { sys::JS_GetShapeRef(ctx, value, count) };
        }
        Ok(layout)
    }

    fn write_fields(
        &mut self,
        realm: Realm,
        layout: &Layout,
        base: usize,
        depth: usize,
        place: Place<'_>,
    ) -> Result<(), Unencodable> {
        self.out.push(Tag::OBJECT);
        let count_at = self.out.len();
        let total = layout.keys.len() as u64;
        Writer::varint(&mut self.out, total);
        let mut kept = 0u64;
        for &(start, end, index) in &layout.keys {
            let field = self.held[base + index];
            if field.is_undefined() {
                continue;
            }
            let atom = layout.entries()[index].atom;
            let name_at = self.out.len();
            let name = &layout.names[start..end];
            Writer::varint(&mut self.out, name.len() as u64);
            self.out.extend_from_slice(name);
            let written = self.value(realm, field, depth + 1, Place::Field(&place, atom));
            if let Err(error) = written {
                self.out.truncate(name_at);
                return Err(error);
            }
            kept += 1;
        }
        if kept != total {
            recount(&mut self.out, count_at, total, kept);
        }
        Ok(())
    }
}

/// docs/spec/runtime/engine.yaml, Encoded
#[cold]
#[optimize(size)]
#[inline(never)]
fn recount(out: &mut Vec<u8>, at: usize, old: u64, new: u64) {
    let mut spelled = Vec::with_capacity(10);
    Writer::varint(&mut spelled, new);
    let width = Writer::width(old);
    out.splice(at..at + width, spelled);
}
