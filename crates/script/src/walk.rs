//! Convex values between the value encoding (`crates/value`) and QuickJS: [`Builder`] builds a
//! JavaScript value from a value's bytes, [`Encoder`] writes a JavaScript value's bytes. Neither
//! builds a `value::Value` between them.

use std::ffi::{c_char, c_int};

use value::{Limits, Minted, Reader, Refusal, Tag, Writer};

use crate::sys::{self, JSAtom, JSContext, JSValue};

/// A JavaScript value as Convex values are typed, and how one that is not refuses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unencodable {
    /// A value of a type Convex does not store: a function, a symbol, `undefined` in an array, a
    /// class instance, a `BigInt` past 64 bits.
    Kind(&'static str),
    /// Nested deeper than Convex admits.
    Depth,
    /// QuickJS threw while it was read (a getter, a proxy).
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

/// The buffers a build keeps between values: one stack of the values every open array holds,
/// innermost last, which `JS_NewArrayFrom` takes whole.
#[derive(Default)]
pub(crate) struct Builder {
    values: Vec<JSValue>,
    text: String,
}

impl Builder {
    /// The JavaScript value `bytes` encode. On a refusal every value built so far is freed.
    pub(crate) fn build(
        &mut self,
        ctx: *mut JSContext,
        bytes: &[u8],
        placeholder: JSValue,
    ) -> Result<JSValue, Refusal> {
        let mut input = Reader::new(bytes);
        let built = self.value(ctx, &mut input, placeholder, 0)?;
        if let Err(refusal) = input.finish() {
            // SAFETY: `built` is a value this build created and owns.
            unsafe { sys::JS_FreeValue(ctx, built) };
            return Err(refusal);
        }
        Ok(built)
    }

    fn value(
        &mut self,
        ctx: *mut JSContext,
        input: &mut Reader<'_>,
        placeholder: JSValue,
        depth: usize,
    ) -> Result<JSValue, Refusal> {
        let at = input.at();
        let built = match input.byte()? {
            Tag::NULL => JSValue::NULL,
            Tag::FALSE => JSValue::FALSE,
            Tag::TRUE => JSValue::TRUE,
            Tag::FLOAT64 => JSValue::number(input.f64()?),
            // SAFETY: `ctx` is the engine's live context; the result is checked below.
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
                // SAFETY: `bytes` is a live slice of `len` bytes, which QuickJS copies.
                unsafe { sys::JS_NewArrayBufferCopy(ctx, bytes.as_ptr(), bytes.len()) }
            }
            Tag::COMMIT_TS if placeholder.is_object() => {
                // SAFETY: the placeholder is an object the engine holds a reference to.
                unsafe { sys::JS_DupValue(ctx, placeholder) }
            }
            Tag::ARRAY | Tag::OBJECT if depth >= Limits::VALUE_NESTING => {
                return Err(input.refusal_at(at, "a value nested within the depth limit"));
            }
            Tag::ARRAY => self.array(ctx, input, placeholder, depth)?,
            Tag::OBJECT => self.object(ctx, input, placeholder, depth)?,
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
        placeholder: JSValue,
        depth: usize,
    ) -> Result<JSValue, Refusal> {
        let at = input.at();
        let count = input.count()?;
        let base = self.values.len();
        for _ in 0..count {
            match self.value(ctx, input, placeholder, depth + 1) {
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
        // SAFETY: the values from `base` are `count` values this build owns, which
        // `JS_NewArrayFrom` takes ownership of whether it succeeds or not.
        let array = unsafe { sys::JS_NewArrayFrom(ctx, count, self.values[base..].as_ptr()) };
        self.values.truncate(base);
        Ok(array)
    }

    /// An object, each field defined on it as it is built: a define adds an own property, as
    /// `JSON.parse` does, where a set would reach a setter on `Object.prototype` (`__proto__`).
    fn object(
        &mut self,
        ctx: *mut JSContext,
        input: &mut Reader<'_>,
        placeholder: JSValue,
        depth: usize,
    ) -> Result<JSValue, Refusal> {
        let count = input.count()?;
        // SAFETY: `ctx` is the engine's live context; the result is checked by the caller.
        let object = unsafe { sys::JS_NewObject(ctx) };
        if object.is_exception() {
            return Ok(object);
        }
        for _ in 0..count {
            if let Err(refusal) = self.field(ctx, input, placeholder, depth, object) {
                // SAFETY: the object this build created, with the fields defined on it so far.
                unsafe { sys::JS_FreeValue(ctx, object) };
                return Err(refusal);
            }
        }
        Ok(object)
    }

    fn field(
        &mut self,
        ctx: *mut JSContext,
        input: &mut Reader<'_>,
        placeholder: JSValue,
        depth: usize,
        object: JSValue,
    ) -> Result<(), Refusal> {
        let at = input.at();
        let name = input.text()?;
        // SAFETY: `name` is live UTF-8 text of `len` bytes, which QuickJS interns.
        let key = unsafe { sys::JS_NewAtomLen(ctx, name.as_ptr().cast(), name.len()) };
        if key == 0 {
            return Err(input.refusal_at(at, "a key QuickJS could allocate"));
        }
        let defined = self.value(ctx, input, placeholder, depth + 1).map(|value| {
            // SAFETY: `object` is a live object this build created; the define takes `value`
            // whether it succeeds or not.
            unsafe {
                sys::JS_DefinePropertyValue(
                    ctx,
                    object,
                    key,
                    value,
                    sys::JS_PROP_CONFIGURABLE_WRITABLE_ENUMERABLE,
                )
            }
        });
        // SAFETY: the atom this field created.
        unsafe { sys::JS_FreeAtom(ctx, key) };
        if defined? < 0 {
            return Err(input.refusal_at(at, "a field QuickJS could define"));
        }
        Ok(())
    }

    /// Frees what a refused array had built above its base.
    #[cold]
    #[inline(never)]
    fn unwind(&mut self, ctx: *mut JSContext, values: usize) {
        for value in self.values.drain(values..) {
            // SAFETY: each is a value this build created and still owns.
            unsafe { sys::JS_FreeValue(ctx, value) };
        }
    }
}

fn string(ctx: *mut JSContext, text: &str) -> JSValue {
    // SAFETY: `text` is live UTF-8 of `len` bytes, which QuickJS copies.
    unsafe { sys::JS_NewStringLen(ctx, text.as_ptr().cast(), text.len()) }
}

/// A property of an object being encoded: its name's UTF-8, borrowed from QuickJS until freed.
struct Key {
    name: *const c_char,
    len: usize,
    atom: JSAtom,
}

impl Key {
    fn bytes(&self) -> &[u8] {
        // SAFETY: `name` is the live C string `JS_AtomToCStringLen` answered, `len` bytes long.
        unsafe { std::slice::from_raw_parts(self.name.cast(), self.len) }
    }
}

/// Writes JavaScript values as the value encoding, into one buffer it keeps between values.
#[derive(Default)]
pub(crate) struct Encoder {
    pub(crate) out: Vec<u8>,
    keys: Vec<Key>,
}

/// What an encode reads beside the value: the context and the two objects a value is compared
/// with.
#[derive(Clone, Copy)]
pub(crate) struct Realm {
    pub(crate) ctx: *mut JSContext,
    pub(crate) placeholder: JSValue,
    pub(crate) object_prototype: JSValue,
}

impl Encoder {
    /// Clears the buffer and writes `value` into it; `undefined` alone is written as `null`, as
    /// Convex answers a handler that returns nothing.
    pub(crate) fn encode(&mut self, realm: Realm, value: JSValue) -> Result<(), Unencodable> {
        self.out.clear();
        if value.is_undefined() {
            self.out.push(Tag::NULL);
            return Ok(());
        }
        self.value(realm, value, 0)
    }

    fn value(&mut self, realm: Realm, value: JSValue, depth: usize) -> Result<(), Unencodable> {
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
            sys::JS_TAG_OBJECT => self.object(realm, value, depth)?,
            sys::JS_TAG_UNDEFINED => {
                return Err(Unencodable::Kind("undefined is not a Convex value"))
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
        // SAFETY: `value` is a live bigint of the context.
        if unsafe { sys::JS_ToBigInt64(ctx, &raw mut int, value) } < 0 {
            return Err(Unencodable::Thrown);
        }
        // SAFETY: as above; the round trip is the 64-bit range check `JS_ToBigInt64` skips.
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
        // SAFETY: `value` is a live string of the context; the C string is freed below.
        let text = unsafe { sys::JS_ToCStringLen2(ctx, &raw mut len, value, false) };
        if text.is_null() {
            return Err(Unencodable::Thrown);
        }
        // SAFETY: QuickJS answered `len` bytes of UTF-8 at `text`, live until freed.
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
        // SAFETY: `text` came from `JS_ToCStringLen2` and is freed once.
        unsafe { sys::JS_FreeCString(ctx, text) };
        Ok(())
    }

    fn text(&mut self, bytes: &[u8]) {
        Writer::varint(&mut self.out, bytes.len() as u64);
        self.out.extend_from_slice(bytes);
    }

    fn object(&mut self, realm: Realm, value: JSValue, depth: usize) -> Result<(), Unencodable> {
        let ctx = realm.ctx;
        if depth >= Limits::VALUE_NESTING {
            return Err(Unencodable::Depth);
        }
        if value.ptr() == realm.placeholder.ptr() && realm.placeholder.is_object() {
            self.out.push(Tag::COMMIT_TS);
            return Ok(());
        }
        // SAFETY: `value` is a live object of the context.
        if unsafe { sys::JS_IsArray(value) } {
            return self.array(realm, value, depth);
        }
        // SAFETY: as above.
        if unsafe { sys::JS_IsArrayBuffer(value) } {
            let mut size = 0;
            // SAFETY: as above; the bytes stay live while nothing runs.
            let bytes = unsafe { sys::JS_GetArrayBuffer(ctx, &raw mut size, value) };
            if bytes.is_null() {
                return Err(Unencodable::Kind(
                    "a detached ArrayBuffer is not a Convex value",
                ));
            }
            // SAFETY: QuickJS answered `size` bytes at `bytes`.
            let bytes = unsafe { std::slice::from_raw_parts(bytes, size) };
            self.out.push(Tag::BYTES);
            self.text(bytes);
            return Ok(());
        }
        // SAFETY: as above.
        let prototype = unsafe { sys::JS_GetPrototype(ctx, value) };
        let plain =
            prototype.tag() == sys::JS_TAG_NULL || prototype.ptr() == realm.object_prototype.ptr();
        // SAFETY: `JS_GetPrototype` answered a new reference.
        unsafe { sys::JS_FreeValue(ctx, prototype) };
        // SAFETY: as above.
        if !plain || unsafe { sys::JS_IsFunction(ctx, value) } {
            return Err(Unencodable::Kind(
                "only plain objects, arrays and ArrayBuffers are Convex values",
            ));
        }
        self.fields(realm, value, depth)
    }

    fn array(&mut self, realm: Realm, value: JSValue, depth: usize) -> Result<(), Unencodable> {
        let mut len = 0;
        // SAFETY: `value` is a live array of the context.
        if unsafe { sys::JS_GetLength(realm.ctx, value, &raw mut len) } < 0 {
            return Err(Unencodable::Thrown);
        }
        let len = u32::try_from(len).map_err(|_| Unencodable::Kind("an array too long"))?;
        self.out.push(Tag::ARRAY);
        Writer::varint(&mut self.out, u64::from(len));
        for index in 0..len {
            // SAFETY: as above; the item is freed below.
            let item = unsafe { sys::JS_GetPropertyUint32(realm.ctx, value, index) };
            if item.is_exception() {
                return Err(Unencodable::Thrown);
            }
            let written = self.value(realm, item, depth + 1);
            // SAFETY: `item` is the reference `JS_GetPropertyUint32` answered.
            unsafe { sys::JS_FreeValue(realm.ctx, item) };
            written?;
        }
        Ok(())
    }

    /// An object's own enumerable string-keyed fields, `undefined` ones left out, in ascending
    /// UTF-8 order of their names.
    fn fields(&mut self, realm: Realm, value: JSValue, depth: usize) -> Result<(), Unencodable> {
        let ctx = realm.ctx;
        let mut table = std::ptr::null_mut();
        let mut count = 0;
        let flags = sys::JS_GPN_STRING_MASK | sys::JS_GPN_ENUM_ONLY;
        // SAFETY: `value` is a live object; the table is freed below.
        if unsafe { sys::JS_GetOwnPropertyNames(ctx, &raw mut table, &raw mut count, value, flags) }
            < 0
        {
            return Err(Unencodable::Thrown);
        }
        // SAFETY: QuickJS answered `count` entries at `table`, live until freed.
        let names = unsafe { std::slice::from_raw_parts(table, count as usize) };
        let base = self.keys.len();
        for name in names {
            let mut len = 0;
            // SAFETY: the atom is one of the table's; its C string is freed below.
            let text = unsafe { sys::JS_AtomToCStringLen(ctx, &raw mut len, name.atom) };
            if !text.is_null() {
                self.keys.push(Key {
                    name: text,
                    len,
                    atom: name.atom,
                });
            }
        }
        self.keys[base..].sort_unstable_by(|a, b| a.bytes().cmp(b.bytes()));
        let written = self.write_fields(realm, value, base, depth);
        for key in self.keys.drain(base..) {
            // SAFETY: each name is a C string `JS_AtomToCStringLen` answered, freed once.
            unsafe { sys::JS_FreeCString(ctx, key.name) };
        }
        // SAFETY: the table `JS_GetOwnPropertyNames` answered, with its atoms, freed once.
        unsafe { sys::JS_FreePropertyEnum(ctx, table, count) };
        written
    }

    fn write_fields(
        &mut self,
        realm: Realm,
        value: JSValue,
        base: usize,
        depth: usize,
    ) -> Result<(), Unencodable> {
        let ctx = realm.ctx;
        self.out.push(Tag::OBJECT);
        let count_at = self.out.len();
        Writer::varint(&mut self.out, (self.keys.len() - base) as u64);
        let mut kept = 0u64;
        for at in base..self.keys.len() {
            let atom = self.keys[at].atom;
            // SAFETY: `value` is a live object and `atom` one of its property names.
            let field = unsafe { sys::JS_GetProperty(ctx, value, atom) };
            if field.is_exception() {
                return Err(Unencodable::Thrown);
            }
            if field.is_undefined() {
                continue;
            }
            let name_at = self.out.len();
            let name = self.keys[at].bytes();
            Writer::varint(&mut self.out, name.len() as u64);
            self.out.extend_from_slice(name);
            let written = self.value(realm, field, depth + 1);
            // SAFETY: `field` is the reference `JS_GetProperty` answered.
            unsafe { sys::JS_FreeValue(ctx, field) };
            if let Err(error) = written {
                self.out.truncate(name_at);
                return Err(error);
            }
            kept += 1;
        }
        let total = (self.keys.len() - base) as u64;
        if kept != total {
            recount(&mut self.out, count_at, total, kept);
        }
        Ok(())
    }
}

/// Rewrites the field count at `at` from `old` to `new`, which an `undefined` field left out
/// lowered; the varint can only shrink.
#[cold]
#[inline(never)]
fn recount(out: &mut Vec<u8>, at: usize, old: u64, new: u64) {
    let mut spelled = Vec::with_capacity(10);
    Writer::varint(&mut spelled, new);
    let width = Writer::width(old);
    out.splice(at..at + width, spelled);
}
