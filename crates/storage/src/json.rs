//! docs/spec/storage/layout.md, Json; docs/engineering/size.yaml, Serialization

use std::collections::BTreeMap;
use std::fmt::{NumBuffer, Write as _};
use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use rustc_hash::FxHashSet;
use serde::de::{self, DeserializeSeed, Deserializer, MapAccess, SeqAccess, Visitor};
pub use serde_json::Value as Json;
pub use serde_json::value::RawValue as Raw;
use value::{Object, Value};

use crate::StorageError;

#[cold]
#[optimize(size)]
#[inline(never)]
fn invalid(what: &str) -> StorageError {
    StorageError::Decode {
        expected: "Convex JSON",
        index: 0,
        got: what.to_owned(),
    }
}

/// docs/spec/runtime/engine.yaml, Encoded
pub const NESTED: &str = "a value nests past the depth limit";

pub fn read(text: &str) -> Result<Json, StorageError> {
    serde_json::from_str(text).map_err(|_| invalid("not JSON"))
}

pub fn object(text: &str) -> Result<BTreeMap<String, &Raw>, StorageError> {
    serde_json::from_str(text).map_err(|_| invalid("not a JSON object"))
}

/// docs/spec/storage/layout.md, Json
pub fn fields<'t>(
    text: &'t str,
    found: &mut dyn FnMut(&str, &'t Raw) -> bool,
) -> Result<(), StorageError> {
    let mut reader = serde_json::Deserializer::from_str(text);
    reader
        .deserialize_map(Visited(found))
        .map_err(|_| invalid("not a JSON object"))?;
    reader.end().map_err(|_| invalid("JSON past the value"))
}

/// docs/spec/storage/layout.md, Json
pub fn items<'t>(
    text: &'t str,
    found: &mut dyn FnMut(&'t Raw) -> bool,
) -> Result<(), StorageError> {
    let mut reader = serde_json::Deserializer::from_str(text);
    reader
        .deserialize_seq(Listed(found))
        .map_err(|_| invalid("not a JSON array"))?;
    reader.end().map_err(|_| invalid("JSON past the value"))
}

struct Visited<'f, 't>(&'f mut dyn FnMut(&str, &'t Raw) -> bool);

impl<'t> Visitor<'t> for Visited<'_, 't> {
    type Value = ();

    fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        formatter.write_str("a JSON object")
    }

    fn visit_map<A: MapAccess<'t>>(self, mut entries: A) -> Result<(), A::Error> {
        while let Some(name) = entries.next_key_seed(Spelt)? {
            if !(self.0)(&name, entries.next_value()?) {
                return Err(de::Error::custom("a field the reader accepts"));
            }
        }
        Ok(())
    }
}

struct Listed<'f, 't>(&'f mut dyn FnMut(&'t Raw) -> bool);

impl<'t> Visitor<'t> for Listed<'_, 't> {
    type Value = ();

    fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        formatter.write_str("a JSON array")
    }

    fn visit_seq<A: SeqAccess<'t>>(self, mut items: A) -> Result<(), A::Error> {
        while let Some(item) = items.next_element()? {
            if !(self.0)(item) {
                return Err(de::Error::custom("an item the reader accepts"));
            }
        }
        Ok(())
    }
}

struct Spelt;

impl<'t> DeserializeSeed<'t> for Spelt {
    type Value = std::borrow::Cow<'t, str>;

    fn deserialize<D: Deserializer<'t>>(self, reader: D) -> Result<Self::Value, D::Error> {
        reader.deserialize_str(self)
    }
}

impl<'t> Visitor<'t> for Spelt {
    type Value = std::borrow::Cow<'t, str>;

    fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        formatter.write_str("a field name")
    }

    fn visit_borrowed_str<E: de::Error>(self, name: &'t str) -> Result<Self::Value, E> {
        Ok(std::borrow::Cow::Borrowed(name))
    }

    fn visit_str<E: de::Error>(self, name: &str) -> Result<Self::Value, E> {
        Ok(std::borrow::Cow::Owned(name.to_owned()))
    }
}

pub fn array(text: &str) -> Result<Vec<&Raw>, StorageError> {
    serde_json::from_str(text).map_err(|_| invalid("not a JSON array"))
}

pub fn value(text: &str) -> Result<Value, StorageError> {
    let mut reader = serde_json::Deserializer::from_str(text);
    let mut reading = Decoder::default();
    let value = Seed::new(&mut reading)
        .deserialize(&mut reader)
        .map_err(|error| invalid(&error.to_string()))?;
    reader.end().map_err(|_| invalid("JSON past the value"))?;
    Ok(value)
}

pub fn encode(text: &str) -> Result<Vec<u8>, StorageError> {
    let mut out = Vec::new();
    encode_into(text, &mut out)?;
    Ok(out)
}

/// docs/spec/runtime/engine.yaml, Encoded
pub fn encode_into(text: &str, out: &mut Vec<u8>) -> Result<(), StorageError> {
    let (plan, size) = Plan::read(text)?;
    out.clear();
    out.resize(size, 0);
    plan.fill(out, size)
}

pub fn shared(text: &str) -> Result<value::Shared, StorageError> {
    let (plan, size) = Plan::read(text)?;
    value::Shared::filled(size, |out| plan.fill(out, size))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tagged {
    Integer,
    Float,
    Bytes,
    CommitTs,
}

impl Tagged {
    fn decode(key: &str) -> Option<Self> {
        match key {
            "$integer" => Some(Self::Integer),
            "$float" => Some(Self::Float),
            "$bytes" => Some(Self::Bytes),
            "$commitTs" => Some(Self::CommitTs),
            _ => None,
        }
    }
}

#[derive(Clone, Copy)]
enum Planned {
    Array { count: u32 },
    Object { size: u32, count: u32, fields: u32 },
    Tagged { size: u32 },
}

struct Plan<'t> {
    text: &'t str,
    containers: Vec<Planned>,
    places: Vec<u32>,
    open: Vec<(Spelled, usize)>,
    names: String,
}

#[derive(Clone, Copy)]
struct Spelled {
    from: usize,
    len: usize,
    held: bool,
}

struct Measured {
    size: usize,
    tagged: Option<Result<usize, &'static str>>,
}

const fn measured(size: usize) -> Measured {
    Measured { size, tagged: None }
}

fn small<E: de::Error>(at: usize) -> Result<u32, E> {
    u32::try_from(at).map_err(|_| E::custom("a value past 4 GiB"))
}

fn width(len: usize) -> usize {
    value::Writer::width(u64::try_from(len).unwrap_or(u64::MAX))
}

fn string_size(text: &str) -> usize {
    1 + match value::Minted::decode(text) {
        Some(id) => width(id.table.len()) + id.table.len() + 16,
        None => width(text.len()) + text.len(),
    }
}

fn eight(text: &str) -> Result<[u8; 8], &'static str> {
    let mut out = [0_u8; 9];
    match STANDARD.decode_slice(text, &mut out) {
        Ok(8) => out
            .first_chunk::<8>()
            .copied()
            .ok_or("a tagged number is not eight base64 bytes"),
        _ => Err("a tagged number is not eight base64 bytes"),
    }
}

impl<'t> Plan<'t> {
    fn read(text: &'t str) -> Result<(Self, usize), StorageError> {
        let (containers, fields) = Self::counted(text);
        let mut plan = Self {
            text,
            containers: Vec::with_capacity(containers),
            places: Vec::with_capacity(fields),
            open: Vec::new(),
            names: String::new(),
        };
        let mut reader = serde_json::Deserializer::from_str(text);
        let planned = Planner {
            depth: 0,
            tag: None,
            plan: &mut plan,
        }
        .deserialize(&mut reader)
        .map_err(|error| invalid(&error.to_string()))?;
        reader.end().map_err(|_| invalid("JSON past the value"))?;
        Ok((plan, planned.size))
    }

    fn counted(text: &str) -> (usize, usize) {
        let (mut containers, mut fields) = (0, 0);
        let (mut quoted, mut escaped) = (false, false);
        for byte in text.bytes() {
            match (quoted, escaped, byte) {
                (true, true, _) => escaped = false,
                (true, false, b'\\') => escaped = true,
                (_, false, b'"') => quoted = !quoted,
                (false, _, b'{' | b'[') => containers += 1,
                (false, _, b':') => fields += 1,
                _ => {}
            }
        }
        (containers, fields)
    }

    fn fill(&self, out: &mut [u8], size: usize) -> Result<(), StorageError> {
        let mut fill = Fill {
            plan: self,
            out,
            next: 0,
        };
        let mut reader = serde_json::Deserializer::from_str(self.text);
        let end = Filler {
            at: 0,
            tag: None,
            fill: &mut fill,
        }
        .deserialize(&mut reader)
        .map_err(|error| invalid(&error.to_string()))?;
        if end != size || fill.next != self.containers.len() {
            return Err(invalid("a value read twice read otherwise"));
        }
        Ok(())
    }

    fn name(&mut self, name: &str) -> Spelled {
        let at = name.as_ptr().addr().wrapping_sub(self.text.as_ptr().addr());
        if at <= self.text.len() && name.len() <= self.text.len() - at {
            return Spelled {
                from: at,
                len: name.len(),
                held: false,
            };
        }
        let from = self.names.len();
        self.names.push_str(name);
        Spelled {
            from,
            len: name.len(),
            held: true,
        }
    }

    fn spelled<'a>(text: &'a str, names: &'a str, name: Spelled) -> &'a [u8] {
        let spelled = if name.held { names } else { text };
        spelled
            .as_bytes()
            .get(name.from..name.from + name.len)
            .unwrap_or_default()
    }

    fn close<E: de::Error>(
        &mut self,
        at: usize,
        mark: usize,
        tagged: Option<Result<usize, &'static str>>,
    ) -> Result<usize, E> {
        let count = self.open.len() - mark;
        if count == 1
            && let Some(tagged) = tagged
        {
            let size = tagged.map_err(E::custom)?;
            self.open.truncate(mark);
            if let Some(planned) = self.containers.get_mut(at) {
                *planned = Planned::Tagged { size: small(size)? };
            }
            return Ok(size);
        }
        let text = self.text;
        let Self {
            places,
            open,
            names,
            containers,
            ..
        } = self;
        let names = names.as_str();
        let fields = open.get_mut(mark..).unwrap_or_default();
        let name = |field: u32| {
            usize::try_from(field)
                .ok()
                .and_then(|field| fields.get(field))
                .map_or(&[][..], |(name, _)| Self::spelled(text, names, *name))
        };
        let first = places.len();
        places.extend(0..small::<E>(count)?);
        let order = places.get_mut(first..).unwrap_or_default();
        if !order.is_sorted_by(|left, right| name(*left) < name(*right)) {
            order.sort_unstable_by(|left, right| name(*left).cmp(name(*right)));
            if order
                .array_windows()
                .any(|[left, right]| name(*left) == name(*right))
            {
                return Err(E::custom("an object names a field twice"));
            }
        }
        let mut size = 1 + width(count);
        for field in order.iter() {
            if let Some((_, held)) = usize::try_from(*field)
                .ok()
                .and_then(|field| fields.get_mut(field))
            {
                let field_size = *held;
                *held = size;
                size += field_size;
            }
        }
        for (place, (_, at)) in order.iter_mut().zip(fields.iter()) {
            *place = small(*at)?;
        }
        open.truncate(mark);
        if let Some(planned) = containers.get_mut(at) {
            *planned = Planned::Object {
                size: small(size)?,
                count: small(count)?,
                fields: small(first)?,
            };
        }
        Ok(size)
    }
}

struct Planner<'a, 't> {
    depth: usize,
    tag: Option<Tagged>,
    plan: &'a mut Plan<'t>,
}

impl<'de> DeserializeSeed<'de> for Planner<'_, '_> {
    type Value = Measured;

    fn deserialize<D: Deserializer<'de>>(self, reader: D) -> Result<Measured, D::Error> {
        reader.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Planner<'_, '_> {
    type Value = Measured;

    fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        formatter.write_str("Convex JSON")
    }

    fn visit_unit<E: de::Error>(self) -> Result<Measured, E> {
        Ok(Measured {
            size: 1,
            tagged: (self.tag == Some(Tagged::CommitTs))
                .then_some(Err("a settled value holds a pending commit timestamp")),
        })
    }

    fn visit_bool<E: de::Error>(self, _: bool) -> Result<Measured, E> {
        Ok(measured(1))
    }

    fn visit_i64<E: de::Error>(self, _: i64) -> Result<Measured, E> {
        Ok(measured(9))
    }

    fn visit_u64<E: de::Error>(self, _: u64) -> Result<Measured, E> {
        Ok(measured(9))
    }

    fn visit_f64<E: de::Error>(self, _: f64) -> Result<Measured, E> {
        Ok(measured(9))
    }

    fn visit_str<E: de::Error>(self, text: &str) -> Result<Measured, E> {
        let tagged = match self.tag {
            Some(Tagged::Integer) => Some(eight(text).map(|bytes| {
                1 + value::Writer::width(value::Writer::zigzag(i64::from_le_bytes(bytes)))
            })),
            Some(Tagged::Float) => Some(eight(text).map(|_| 9)),
            Some(Tagged::Bytes) => Some(
                STANDARD
                    .decode(text)
                    .map(|bytes| 1 + width(bytes.len()) + bytes.len())
                    .map_err(|_| "bytes are not base64"),
            ),
            Some(Tagged::CommitTs) | None => None,
        };
        Ok(Measured {
            size: string_size(text),
            tagged,
        })
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut items: A) -> Result<Measured, A::Error> {
        let depth = nested::<A::Error>(self.depth)?;
        let plan = self.plan;
        let at = plan.containers.len();
        plan.containers.push(Planned::Array { count: 0 });
        let (mut count, mut size) = (0, 0);
        while let Some(item) = items.next_element_seed(Planner {
            depth,
            tag: None,
            plan: &mut *plan,
        })? {
            count += 1;
            size += item.size;
        }
        if let Some(planned) = plan.containers.get_mut(at) {
            *planned = Planned::Array {
                count: small(count)?,
            };
        }
        Ok(measured(1 + width(count) + size))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut entries: A) -> Result<Measured, A::Error> {
        let depth = nested::<A::Error>(self.depth)?;
        let plan = self.plan;
        let at = plan.containers.len();
        plan.containers.push(Planned::Tagged { size: 0 });
        let mark = plan.open.len();
        let mut tagged = None;
        while let Some((name, tag)) = entries.next_key_seed(Named(&mut *plan))? {
            let value = entries.next_value_seed(Planner {
                depth,
                tag,
                plan: &mut *plan,
            })?;
            tagged = value.tagged;
            plan.open
                .push((name, width(name.len) + name.len + value.size));
        }
        plan.close(at, mark, tagged).map(measured)
    }
}

fn nested<E: de::Error>(depth: usize) -> Result<usize, E> {
    if depth >= value::Limits::VALUE_NESTING {
        return Err(E::custom(NESTED));
    }
    Ok(depth + 1)
}

struct Named<'a, 't>(&'a mut Plan<'t>);

impl<'de> DeserializeSeed<'de> for Named<'_, '_> {
    type Value = (Spelled, Option<Tagged>);

    fn deserialize<D: Deserializer<'de>>(self, reader: D) -> Result<Self::Value, D::Error> {
        reader.deserialize_str(self)
    }
}

impl Visitor<'_> for Named<'_, '_> {
    type Value = (Spelled, Option<Tagged>);

    fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        formatter.write_str("a field name")
    }

    fn visit_str<E: de::Error>(self, name: &str) -> Result<Self::Value, E> {
        Ok((self.0.name(name), Tagged::decode(name)))
    }
}

struct Fill<'a, 'p> {
    plan: &'a Plan<'p>,
    out: &'a mut [u8],
    next: usize,
}

impl Fill<'_, '_> {
    fn put<E: de::Error>(
        &mut self,
        at: usize,
        write: &mut dyn FnMut(&mut value::Writer),
    ) -> Result<usize, E> {
        let mut out = value::Writer::filling(self.out.get_mut(at..).unwrap_or_default());
        write(&mut out);
        out.filled()
            .map(|len| at + len)
            .map_err(|_| E::custom("a value read twice read otherwise"))
    }

    fn container<E: de::Error>(&mut self) -> Result<Planned, E> {
        let planned = self
            .plan
            .containers
            .get(self.next)
            .copied()
            .ok_or_else(|| E::custom("a value read twice read otherwise"))?;
        self.next += 1;
        Ok(planned)
    }
}

struct Filler<'a, 'b, 'p> {
    at: usize,
    tag: Option<Tagged>,
    fill: &'a mut Fill<'b, 'p>,
}

impl<'de> DeserializeSeed<'de> for Filler<'_, '_, '_> {
    type Value = usize;

    fn deserialize<D: Deserializer<'de>>(self, reader: D) -> Result<usize, D::Error> {
        reader.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Filler<'_, '_, '_> {
    type Value = usize;

    fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        formatter.write_str("Convex JSON")
    }

    fn visit_unit<E: de::Error>(self) -> Result<usize, E> {
        self.fill
            .put(self.at, &mut |out| out.byte(value::Tag::NULL))
    }

    fn visit_bool<E: de::Error>(self, value: bool) -> Result<usize, E> {
        let tag = if value {
            value::Tag::TRUE
        } else {
            value::Tag::FALSE
        };
        self.fill.put(self.at, &mut |out| out.byte(tag))
    }

    #[expect(
        clippy::cast_precision_loss,
        reason = "a JSON number is a double, as Number::as_f64 reads it"
    )]
    fn visit_i64<E: de::Error>(self, value: i64) -> Result<usize, E> {
        self.visit_f64(value as f64)
    }

    #[expect(
        clippy::cast_precision_loss,
        reason = "a JSON number is a double, as Number::as_f64 reads it"
    )]
    fn visit_u64<E: de::Error>(self, value: u64) -> Result<usize, E> {
        self.visit_f64(value as f64)
    }

    fn visit_f64<E: de::Error>(self, value: f64) -> Result<usize, E> {
        let value = if value.is_nan() {
            f64::from_bits(value::Tag::NAN)
        } else {
            value
        };
        self.fill.put(self.at, &mut |out| {
            out.byte(value::Tag::FLOAT64);
            out.f64(value);
        })
    }

    fn visit_str<E: de::Error>(self, text: &str) -> Result<usize, E> {
        match self.tag {
            Some(Tagged::Integer) => {
                let value = i64::from_le_bytes(eight(text).map_err(E::custom)?);
                self.fill.put(self.at, &mut |out| {
                    out.byte(value::Tag::INT64);
                    out.i64(value);
                })
            }
            Some(Tagged::Float) => {
                let value = f64::from_le_bytes(eight(text).map_err(E::custom)?);
                Filler { tag: None, ..self }.visit_f64(value)
            }
            Some(Tagged::Bytes) => {
                let bytes = STANDARD
                    .decode(text)
                    .map_err(|_| E::custom("bytes are not base64"))?;
                self.fill.put(self.at, &mut |out| {
                    out.byte(value::Tag::BYTES);
                    out.bytes(&bytes);
                })
            }
            Some(Tagged::CommitTs) | None => self.fill.put(self.at, &mut |out| {
                if let Some(id) = value::Minted::decode(text) {
                    id.write(out);
                } else {
                    out.byte(value::Tag::STRING);
                    out.str(text);
                }
            }),
        }
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut items: A) -> Result<usize, A::Error> {
        let fill = self.fill;
        let Planned::Array { count } = fill.container()? else {
            return Err(de::Error::custom("a value read twice read otherwise"));
        };
        let mut at = fill.put(self.at, &mut |out| {
            out.byte(value::Tag::ARRAY);
            out.u32(count);
        })?;
        while let Some(end) = items.next_element_seed(Filler {
            at,
            tag: None,
            fill: &mut *fill,
        })? {
            at = end;
        }
        Ok(at)
    }

    fn visit_map<A: MapAccess<'de>>(self, mut entries: A) -> Result<usize, A::Error> {
        let fill = self.fill;
        match fill.container()? {
            Planned::Tagged { size } => {
                while let Some(tag) = entries.next_key_seed(Tag)? {
                    entries.next_value_seed(Filler {
                        at: self.at,
                        tag,
                        fill: &mut *fill,
                    })?;
                }
                Ok(self.at + size as usize)
            }
            Planned::Object {
                size,
                count,
                fields,
            } => {
                fill.put(self.at, &mut |out| {
                    out.byte(value::Tag::OBJECT);
                    out.u32(count);
                })?;
                let mut field = fields as usize;
                while let Some(at) = entries.next_key_seed(Keyed {
                    at: self.at + fill.plan.places.get(field).copied().unwrap_or(size) as usize,
                    fill: &mut *fill,
                })? {
                    entries.next_value_seed(Filler {
                        at,
                        tag: None,
                        fill: &mut *fill,
                    })?;
                    field += 1;
                }
                Ok(self.at + size as usize)
            }
            Planned::Array { .. } => Err(de::Error::custom("a value read twice read otherwise")),
        }
    }
}

struct Tag;

impl<'de> DeserializeSeed<'de> for Tag {
    type Value = Option<Tagged>;

    fn deserialize<D: Deserializer<'de>>(self, reader: D) -> Result<Self::Value, D::Error> {
        reader.deserialize_str(self)
    }
}

impl Visitor<'_> for Tag {
    type Value = Option<Tagged>;

    fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        formatter.write_str("a field name")
    }

    fn visit_str<E: de::Error>(self, name: &str) -> Result<Self::Value, E> {
        Ok(Tagged::decode(name))
    }
}

struct Keyed<'a, 'b, 'p> {
    at: usize,
    fill: &'a mut Fill<'b, 'p>,
}

impl<'de> DeserializeSeed<'de> for Keyed<'_, '_, '_> {
    type Value = usize;

    fn deserialize<D: Deserializer<'de>>(self, reader: D) -> Result<usize, D::Error> {
        reader.deserialize_str(self)
    }
}

impl Visitor<'_> for Keyed<'_, '_, '_> {
    type Value = usize;

    fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        formatter.write_str("a field name")
    }

    fn visit_str<E: de::Error>(self, name: &str) -> Result<usize, E> {
        self.fill.put(self.at, &mut |out| out.str(name))
    }
}

#[derive(Default)]
pub struct Decoder {
    names: FxHashSet<Arc<str>>,
    fields: Vec<(Arc<str>, Value)>,
    items: Vec<Value>,
}

pub struct Seed<'r> {
    depth: usize,
    reading: &'r mut Decoder,
}

impl<'r> Seed<'r> {
    #[must_use]
    pub const fn new(reading: &'r mut Decoder) -> Self {
        Self { depth: 0, reading }
    }

    fn nested<E: de::Error>(&self) -> Result<usize, E> {
        if self.depth >= value::Limits::VALUE_NESTING {
            return Err(E::custom("a value nests past the depth limit"));
        }
        Ok(self.depth + 1)
    }

    fn object(fields: ::value::Object) -> Result<Value, &'static str> {
        if fields.len() == 1
            && let Some((key, tagged)) = fields.iter().next()
        {
            match (key, tagged) {
                ("$integer", Value::String(text)) => {
                    return Ok(Value::Int64(i64::from_le_bytes(eight(text)?)));
                }
                ("$float", Value::String(text)) => {
                    return Ok(Value::Float64(f64::from_le_bytes(eight(text)?)));
                }
                ("$bytes", Value::String(text)) => {
                    return STANDARD
                        .decode(text)
                        .map(Value::Bytes)
                        .map_err(|_| "bytes are not base64");
                }
                ("$commitTs", Value::Null) => {
                    return Err("a settled value holds a pending commit timestamp");
                }
                _ => {}
            }
        }
        Ok(Value::Object(fields))
    }
}

impl<'de> DeserializeSeed<'de> for Seed<'_> {
    type Value = Value;

    fn deserialize<D: Deserializer<'de>>(self, reader: D) -> Result<Value, D::Error> {
        reader.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Seed<'_> {
    type Value = Value;

    fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        formatter.write_str("Convex JSON")
    }

    fn visit_unit<E: de::Error>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_bool<E: de::Error>(self, value: bool) -> Result<Value, E> {
        Ok(Value::Boolean(value))
    }

    #[expect(
        clippy::cast_precision_loss,
        reason = "a JSON number is a double, as Number::as_f64 reads it"
    )]
    fn visit_i64<E: de::Error>(self, value: i64) -> Result<Value, E> {
        Ok(Value::Float64(value as f64))
    }

    #[expect(
        clippy::cast_precision_loss,
        reason = "a JSON number is a double, as Number::as_f64 reads it"
    )]
    fn visit_u64<E: de::Error>(self, value: u64) -> Result<Value, E> {
        Ok(Value::Float64(value as f64))
    }

    fn visit_f64<E: de::Error>(self, value: f64) -> Result<Value, E> {
        Ok(Value::Float64(value))
    }

    fn visit_str<E: de::Error>(self, text: &str) -> Result<Value, E> {
        Ok(Value::String(text.to_owned()))
    }

    fn visit_string<E: de::Error>(self, text: String) -> Result<Value, E> {
        Ok(Value::String(text))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut items: A) -> Result<Value, A::Error> {
        let depth = self.nested()?;
        let reading = self.reading;
        let start = reading.items.len();
        while let Some(item) = items.next_element_seed(Seed {
            depth,
            reading: &mut *reading,
        })? {
            reading.items.push(item);
        }
        Ok(Value::Array(reading.items.drain(start..).collect()))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut entries: A) -> Result<Value, A::Error> {
        let depth = self.nested()?;
        let reading = self.reading;
        let start = reading.fields.len();
        while let Some(name) = entries.next_key_seed(Name(&mut reading.names))? {
            let field = entries.next_value_seed(Seed {
                depth,
                reading: &mut *reading,
            })?;
            reading.fields.push((name, field));
        }
        Self::object(reading.fields.drain(start..).collect()).map_err(de::Error::custom)
    }
}

struct Name<'r>(&'r mut FxHashSet<Arc<str>>);

impl<'de> DeserializeSeed<'de> for Name<'_> {
    type Value = Arc<str>;

    fn deserialize<D: Deserializer<'de>>(self, reader: D) -> Result<Arc<str>, D::Error> {
        reader.deserialize_str(self)
    }
}

impl Visitor<'_> for Name<'_> {
    type Value = Arc<str>;

    fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        formatter.write_str("a field name")
    }

    fn visit_str<E: de::Error>(self, name: &str) -> Result<Arc<str>, E> {
        if let Some(held) = self.0.get(name) {
            return Ok(Arc::clone(held));
        }
        let held = Arc::<str>::from(name);
        self.0.insert(Arc::clone(&held));
        Ok(held)
    }
}

#[must_use]
pub fn size(value: &Value) -> usize {
    node_size(value)
        + match value {
            Value::Array(items) => items.iter().map(size).sum(),
            Value::Object(fields) => fields.values().map(size).sum(),
            _ => 0,
        }
}

#[must_use]
pub fn node_size(value: &Value) -> usize {
    match value {
        Value::Null | Value::Boolean(true) => 4,
        Value::Boolean(false) => 5,
        Value::Int64(_) => tagged_size("$integer", 8),
        Value::Float64(value) => float_size(*value),
        Value::String(text) => quoted(text),
        Value::Bytes(bytes) => tagged_size("$bytes", bytes.len()),
        Value::Array(items) => 2 + items.len().saturating_sub(1),
        Value::Object(fields) => {
            2 + fields.len().saturating_sub(1)
                + fields.keys().map(|key| quoted(key) + 1).sum::<usize>()
        }
        Value::CommitTs => 2 + quoted("$commitTs") + 1 + 4,
    }
}

#[must_use]
pub fn text(value: &Value) -> String {
    let mut out = String::new();
    write(value, &mut out);
    out
}

pub fn write(value: &Value, out: &mut String) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Boolean(true) => out.push_str("true"),
        Value::Boolean(false) => out.push_str("false"),
        Value::Int64(value) => tagged(out, "$integer", &value.to_le_bytes()),
        Value::Float64(value) => {
            if number(*value, out).is_none() {
                tagged(out, "$float", &value.to_le_bytes());
            }
        }
        Value::String(text) => string(out, text),
        Value::Bytes(bytes) => tagged(out, "$bytes", bytes),
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write(item, out);
            }
            out.push(']');
        }
        Value::Object(fields) => write_object(fields, out),
        Value::CommitTs => out.push_str(r#"{"$commitTs":null}"#),
    }
}

pub(crate) fn write_object(fields: &Object, out: &mut String) {
    out.push('{');
    for (index, (key, field)) in fields.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        string(out, key);
        out.push(':');
        write(field, out);
    }
    out.push('}');
}

pub fn write_text(text: &str, out: &mut String) {
    string(out, text);
}

#[must_use]
pub fn text_size(text: &str) -> usize {
    quoted(text)
}

fn tagged(out: &mut String, tag: &str, bytes: &[u8]) {
    out.push('{');
    string(out, tag);
    out.push_str(":\"");
    STANDARD.encode_string(bytes, out);
    out.push_str("\"}");
}

fn string(out: &mut String, text: &str) {
    out.push('"');
    escaped(out, text);
    out.push('"');
}

fn escaped(out: &mut String, text: &str) {
    let mut start = 0;
    for (at, byte) in text.bytes().enumerate() {
        let escape = match byte {
            b'"' => "\\\"",
            b'\\' => "\\\\",
            b'\n' => "\\n",
            b'\r' => "\\r",
            b'\t' => "\\t",
            0x08 => "\\b",
            0x0c => "\\f",
            0..0x20 => "",
            _ => continue,
        };
        out.push_str(&text[start..at]);
        if escape.is_empty() {
            out.push_str("\\u00");
            value::Hex::push(out, byte);
        } else {
            out.push_str(escape);
        }
        start = at + 1;
    }
    out.push_str(&text[start..]);
}

fn float_size(value: f64) -> usize {
    if value == 0.0 && value.is_sign_positive() {
        return 1;
    }
    let Some((_, k, n)) = (value != 0.0).then(|| shortest(value)).flatten() else {
        return tagged_size("$float", 8);
    };
    let digits = if k <= n && n <= 21 {
        n
    } else if 0 < n && n <= 21 {
        k + 1
    } else if -6 < n && n <= 0 {
        2 - n + k
    } else {
        let exponent = (n - 1).unsigned_abs().checked_ilog10().unwrap_or(0) + 1;
        k + i32::from(k > 1) + 2 + exponent.cast_signed()
    };
    usize::from(value < 0.0) + digits.unsigned_abs() as usize
}

struct Digits {
    text: [u8; 32],
    len: usize,
}

impl std::fmt::Write for Digits {
    fn write_str(&mut self, text: &str) -> std::fmt::Result {
        let end = self.len + text.len();
        self.text
            .get_mut(self.len..end)
            .ok_or(std::fmt::Error)?
            .copy_from_slice(text.as_bytes());
        self.len = end;
        Ok(())
    }
}

fn tagged_size(tag: &str, len: usize) -> usize {
    2 + quoted(tag) + 1 + len.div_ceil(3) * 4 + 2
}

fn quoted(text: &str) -> usize {
    text.bytes()
        .map(|byte| match byte {
            b'"' | b'\\' | b'\n' | b'\r' | b'\t' | 0x08 | 0x0c => 2,
            0..0x20 => 6,
            _ => 1,
        })
        .sum::<usize>()
        + 2
}

#[must_use]
pub fn numeral(value: f64) -> String {
    let mut out = String::new();
    if number(value, &mut out).is_none() {
        out.clear();
        out.push_str(if value.is_nan() {
            "NaN"
        } else if value == 0.0 {
            "0"
        } else if value > 0.0 {
            "Infinity"
        } else {
            "-Infinity"
        });
    }
    out
}

fn number(value: f64, out: &mut impl std::fmt::Write) -> Option<()> {
    if value == 0.0 {
        return (!value.is_sign_negative()).then(|| out.write_char('0').ok())?;
    }
    let (digits, k, n) = shortest(value)?;
    let mut digit = digits
        .text
        .iter()
        .take(digits.len)
        .map(|byte| char::from(*byte));
    if value < 0.0 {
        out.write_char('-').ok()?;
    }
    let mut put = |out: &mut dyn std::fmt::Write, count: i32| -> Option<()> {
        (0..count)
            .try_for_each(|_| out.write_char(digit.next().unwrap_or('0')))
            .ok()
    };
    if k <= n && n <= 21 {
        put(out, n)
    } else if 0 < n && n <= 21 {
        put(out, n)?;
        out.write_char('.').ok()?;
        put(out, k - n)
    } else if -6 < n && n <= 0 {
        out.write_str("0.").ok()?;
        (0..-n).try_for_each(|_| out.write_char('0')).ok()?;
        put(out, k)
    } else {
        put(out, 1)?;
        if k > 1 {
            out.write_char('.').ok()?;
            put(out, k - 1)?;
        }
        out.write_str(if n > 0 { "e+" } else { "e-" }).ok()?;
        out.write_str((n - 1).unsigned_abs().format_into(&mut NumBuffer::new()))
            .ok()
    }
}

fn shortest(value: f64) -> Option<(Digits, i32, i32)> {
    let mut digits = Digits {
        text: [0; 32],
        len: 0,
    };
    write!(digits, "{}", serde_json::Number::from_f64(value.abs())?).ok()?;
    let written = std::str::from_utf8(digits.text.get(..digits.len)?).ok()?;
    let (mantissa, exponent) =
        written
            .split_once(['e', 'E'])
            .map_or((written, Some(0)), |(mantissa, exponent)| {
                (
                    mantissa,
                    exponent.trim_start_matches('+').parse::<i32>().ok(),
                )
            });
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let joined = || whole.bytes().chain(fraction.bytes());
    let leading = joined().take_while(|byte| *byte == b'0').count();
    let significant =
        joined().count() - leading - joined().rev().take_while(|byte| *byte == b'0').count();
    let k = i32::try_from(significant).ok()?;
    let n = i32::try_from(whole.len()).ok()? + exponent? - i32::try_from(leading).ok()?;
    let mut kept = Digits {
        text: [0; 32],
        len: significant,
    };
    for (at, byte) in joined().skip(leading).take(significant).enumerate() {
        *kept.text.get_mut(at)? = byte;
    }
    Some((kept, k, n))
}
