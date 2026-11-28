//! Convex values between the value encoding (`crates/value`) and QuickJS: [`Builder`] builds a
//! JavaScript value from a value's bytes, [`Encoder`] writes a JavaScript value's bytes. Neither
//! builds a `value::Value` between them.

use std::ffi::c_int;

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

/// The shape the last object built at one depth took, and its field names: the next object of
/// those names at that depth takes the shape whole, so none of its fields is looked up or added.
/// A template holding no shape holds nothing; its buffers wait for the next build's.
struct Template {
    names: Vec<u8>,
    ends: Vec<usize>,
    shape: *mut sys::JSShape,
}

impl Template {
    const fn new() -> Self {
        Self {
            names: Vec::new(),
            ends: Vec::new(),
            shape: std::ptr::null_mut(),
        }
    }

    /// Whether it holds a shape whose names are `names`, each a span of `bytes`.
    fn holds(&self, bytes: &[u8], names: &[(usize, usize)]) -> bool {
        !self.shape.is_null()
            && self.ends.len() == names.len()
            && names.iter().enumerate().all(|(at, &(start, end))| {
                let held = at.checked_sub(1).map_or_default(|before| self.ends[before]);
                self.names.get(held..self.ends[at]) == bytes.get(start..end)
            })
    }
}

/// The buffers a build keeps between values: one stack of the values every open array or object
/// holds, innermost last, which `JS_NewArrayFrom` and `JS_NewObjectFromShapeRef` take whole, one
/// of the spans of the names every open object read, and the templates of the build under way,
/// by depth.
#[derive(Default)]
pub(crate) struct Builder {
    values: Vec<JSValue>,
    names: Vec<(usize, usize)>,
    text: String,
    templates: Vec<Template>,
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
        let mut names = std::mem::take(&mut self.names);
        names.clear();
        let built = self.value(ctx, &mut input, bytes, placeholder, 0, &mut names);
        self.names = names;
        for template in &mut self.templates {
            if !template.shape.is_null() {
                // SAFETY: the shape reference this build's template held, freed once.
                unsafe { sys::JS_FreeShapeRef(ctx, template.shape) };
                template.shape = std::ptr::null_mut();
            }
        }
        let built = built?;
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
        // SAFETY: the values from `base` are `count` values this build owns, which
        // `JS_NewArrayFrom` takes ownership of whether it succeeds or not.
        let array = unsafe { sys::JS_NewArrayFrom(ctx, count, self.values[base..].as_ptr()) };
        self.values.truncate(base);
        Ok(array)
    }

    /// An object: its fields' values built first, then the object, from the template of its
    /// depth when that holds its names, else with each field defined on it, as `JSON.parse`
    /// does: a define adds an own property where a set would reach a setter on
    /// `Object.prototype` (`__proto__`). The object then makes its depth's template.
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
        let template = self
            .templates
            .get(depth)
            .filter(|template| template.holds(bytes, fields));
        let object = if let Some(template) = template {
            // SAFETY: the template's shape holds one property per value from `base`, which
            // `JS_NewObjectFromShapeRef` takes whether it succeeds or not.
            unsafe {
                sys::JS_NewObjectFromShapeRef(ctx, template.shape, self.values[base..].as_mut_ptr())
            }
        } else {
            self.define(ctx, base, bytes, fields, depth)
        };
        self.values.truncate(base);
        names.truncate(first);
        if object.is_exception() {
            return Err(input.refusal_at(at, "an object QuickJS could allocate"));
        }
        Ok(object)
    }

    /// A new object with each of `names`, spans of `bytes`, defined on it holding its value from
    /// `base`, which it takes; its shape then makes the template of `depth`.
    fn define(
        &mut self,
        ctx: *mut JSContext,
        base: usize,
        bytes: &[u8],
        names: &[(usize, usize)],
        depth: usize,
    ) -> JSValue {
        // SAFETY: `ctx` is the engine's live context; the result is checked below.
        let object = unsafe { sys::JS_NewObject(ctx) };
        let mut values = self.values.drain(base..);
        if object.is_exception() {
            for value in values {
                // SAFETY: each is a value this build created and still owns.
                unsafe { sys::JS_FreeValue(ctx, value) };
            }
            return object;
        }
        let mut defined = true;
        for (&(start, end), value) in names.iter().zip(values.by_ref()) {
            let name = &bytes[start..end];
            // SAFETY: `name` is live UTF-8 text of `len` bytes, which QuickJS interns; `object`
            // is a live object this build created, and the define takes `value` whether it
            // succeeds or not; the atom is freed once.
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
            // SAFETY: each is a value this build created and still owns.
            unsafe { sys::JS_FreeValue(ctx, value) };
        }
        if !defined {
            // SAFETY: the object this build created, with the fields defined on it so far.
            unsafe { sys::JS_FreeValue(ctx, object) };
            return JSValue::EXCEPTION;
        }
        let Ok(count) = c_int::try_from(names.len()) else {
            return object;
        };
        // SAFETY: `object` is a live object; the reference answered is the template's to free.
        let shape = unsafe { sys::JS_GetShapeRef(ctx, object, count) };
        if shape.is_null() {
            return object;
        }
        if self.templates.len() <= depth {
            self.templates.resize_with(depth + 1, Template::new);
        }
        let template = &mut self.templates[depth];
        if !template.shape.is_null() {
            // SAFETY: the shape reference the replaced template held, freed once.
            unsafe { sys::JS_FreeShapeRef(ctx, template.shape) };
        }
        template.shape = shape;
        template.names.clear();
        template.ends.clear();
        for &(start, end) in names {
            template.names.extend_from_slice(&bytes[start..end]);
            template.ends.push(template.names.len());
        }
        object
    }

    /// Frees what a refused array had built above its base.
    #[cold]
    #[optimize(size)]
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

/// An object's own enumerable string-keyed properties as an encode writes them: their names'
/// UTF-8, in ascending order, each with its atom, and the table of atoms
/// `JS_GetOwnPropertyNames` answered, which keeps them live. With the object's shape held, it is
/// the layout of every object of that shape, which an encode then reads without asking again.
struct Layout {
    shape: *mut sys::JSShape,
    table: *mut sys::JSPropertyEnum,
    count: u32,
    names: Vec<u8>,
    keys: Vec<(usize, usize, JSAtom)>,
}

/// A freed layout's buffers, emptied, for the next layout to fill.
type Spare = (Vec<u8>, Vec<(usize, usize, JSAtom)>);

impl Layout {
    fn free(self, ctx: *mut JSContext, spare: &mut Vec<Spare>) {
        // SAFETY: the table `JS_GetOwnPropertyNames` answered, with its atoms, and the shape
        // reference `JS_GetShapeRef` answered, each freed once.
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

/// Writes JavaScript values as the value encoding, into one buffer it keeps between values, with
/// the layout of the last object it wrote at each depth, and the buffers of the layouts it freed.
#[derive(Default)]
pub(crate) struct Encoder {
    pub(crate) out: Vec<u8>,
    layouts: Vec<Option<Layout>>,
    spare: Vec<Spare>,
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
        let written = self.value(realm, value, 0);
        for layout in self.layouts.drain(..).flatten() {
            layout.free(realm.ctx, &mut self.spare);
        }
        written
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
    /// UTF-8 order of their names: the layout of its depth's last object when it has that one's
    /// shape, else its own, which its depth keeps when its shape holds only data properties.
    fn fields(&mut self, realm: Realm, value: JSValue, depth: usize) -> Result<(), Unencodable> {
        // SAFETY: `value` is a live object of the context.
        let shape = unsafe { sys::JS_GetShapeId(value) };
        let held = self.layouts.get_mut(depth).and_then(Option::take);
        let layout = match held {
            Some(layout) if std::ptr::eq(layout.shape.cast_const(), shape) => layout,
            held => {
                if let Some(old) = held {
                    old.free(realm.ctx, &mut self.spare);
                }
                let spare = self.spare.pop().unwrap_or_default();
                Self::layout(realm.ctx, value, spare)?
            }
        };
        let written = self.write_fields(realm, value, &layout, depth);
        if layout.shape.is_null() {
            layout.free(realm.ctx, &mut self.spare);
        } else {
            if self.layouts.len() <= depth {
                self.layouts.resize_with(depth + 1, || None);
            }
            if let Some(old) = self.layouts[depth].replace(layout) {
                old.free(realm.ctx, &mut self.spare);
            }
        }
        written
    }

    /// The layout of `value`'s own enumerable string-keyed properties, with its shape when the
    /// shape holds those alone, each a data property, written into the buffers `spare`.
    fn layout(ctx: *mut JSContext, value: JSValue, spare: Spare) -> Result<Layout, Unencodable> {
        let mut table = std::ptr::null_mut();
        let mut count = 0;
        let flags = sys::JS_GPN_STRING_MASK | sys::JS_GPN_ENUM_ONLY;
        // SAFETY: `value` is a live object; the table is the layout's to free.
        if unsafe { sys::JS_GetOwnPropertyNames(ctx, &raw mut table, &raw mut count, value, flags) }
            < 0
        {
            return Err(Unencodable::Thrown);
        }
        // SAFETY: QuickJS answered `count` entries at `table`, live until freed.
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
        for entry in entries {
            let mut len = 0;
            // SAFETY: the atom is one of the table's; its C string is freed below.
            let text = unsafe { sys::JS_AtomToCStringLen(ctx, &raw mut len, entry.atom) };
            if text.is_null() {
                continue;
            }
            let start = layout.names.len();
            // SAFETY: `JS_AtomToCStringLen` answered `len` bytes of UTF-8 at `text`.
            layout
                .names
                .extend_from_slice(unsafe { std::slice::from_raw_parts(text.cast(), len) });
            // SAFETY: `text` came from `JS_AtomToCStringLen` and is freed once.
            unsafe { sys::JS_FreeCString(ctx, text) };
            layout.keys.push((start, layout.names.len(), entry.atom));
        }
        let names = &layout.names;
        layout
            .keys
            .sort_unstable_by(|a, b| names[a.0..a.1].cmp(&names[b.0..b.1]));
        if let Ok(count) = c_int::try_from(count) {
            // SAFETY: `value` is a live object; the reference answered is the layout's to free.
            layout.shape = unsafe { sys::JS_GetShapeRef(ctx, value, count) };
        }
        Ok(layout)
    }

    fn write_fields(
        &mut self,
        realm: Realm,
        value: JSValue,
        layout: &Layout,
        depth: usize,
    ) -> Result<(), Unencodable> {
        let ctx = realm.ctx;
        self.out.push(Tag::OBJECT);
        let count_at = self.out.len();
        let total = layout.keys.len() as u64;
        Writer::varint(&mut self.out, total);
        let mut kept = 0u64;
        for &(start, end, atom) in &layout.keys {
            // SAFETY: `value` is a live object and `atom` one of its property names.
            let field = unsafe { sys::JS_GetProperty(ctx, value, atom) };
            if field.is_exception() {
                return Err(Unencodable::Thrown);
            }
            if field.is_undefined() {
                continue;
            }
            let name_at = self.out.len();
            let name = &layout.names[start..end];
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
        if kept != total {
            recount(&mut self.out, count_at, total, kept);
        }
        Ok(())
    }
}

/// Rewrites the field count at `at` from `old` to `new`, which an `undefined` field left out
/// lowered; the varint can only shrink.
#[cold]
#[optimize(size)]
#[inline(never)]
fn recount(out: &mut Vec<u8>, at: usize, old: u64, new: u64) {
    let mut spelled = Vec::with_capacity(10);
    Writer::varint(&mut spelled, new);
    let width = Writer::width(old);
    out.splice(at..at + width, spelled);
}
