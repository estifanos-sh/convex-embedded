//! docs/spec/runtime/engine.yaml, Encoded

use std::borrow::Cow;

use serde::de::{self, DeserializeSeed, Deserializer, MapAccess, SeqAccess, Visitor};
use value::{Tag, Value, Writer};

use super::stream::Spelt;
use super::tagged::{PENDING, Tagged};
use super::{invalid, nested};
use crate::StorageError;

const REREAD: &str = "a value read twice read otherwise";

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
    open: Vec<(Cow<'t, str>, usize)>,
}

struct Measured {
    size: usize,
    tagged: Option<Result<usize, &'static str>>,
}

const fn measured(size: usize) -> Measured {
    Measured { size, tagged: None }
}

fn sized(write: impl FnOnce(&mut Writer)) -> usize {
    let mut out = Writer::measure();
    write(&mut out);
    out.size()
}

fn small<E: de::Error>(at: usize) -> Result<u32, E> {
    u32::try_from(at).map_err(|_| E::custom("a value past 4 GiB"))
}

fn width(len: usize) -> usize {
    Writer::width(u64::try_from(len).unwrap_or(u64::MAX))
}

impl<'t> Plan<'t> {
    fn read(text: &'t str) -> Result<(Self, usize), StorageError> {
        let (containers, fields) = Self::counted(text);
        let mut plan = Self {
            text,
            containers: Vec::with_capacity(containers),
            places: Vec::with_capacity(fields),
            open: Vec::new(),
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
            return Err(invalid(REREAD));
        }
        Ok(())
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
            self.containers[at] = Planned::Tagged { size: small(size)? };
            return Ok(size);
        }
        let fields = &mut self.open[mark..];
        let first = self.places.len();
        self.places.extend(0..small::<E>(count)?);
        let order = &mut self.places[first..];
        let name = |field: u32| &*fields[field as usize].0;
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
        for &field in &*order {
            let held = &mut fields[field as usize].1;
            let field_size = *held;
            *held = size;
            size += field_size;
        }
        for (place, (_, offset)) in order.iter_mut().zip(&*fields) {
            *place = small(*offset)?;
        }
        self.open.truncate(mark);
        self.containers[at] = Planned::Object {
            size: small(size)?,
            count: small(count)?,
            fields: small(first)?,
        };
        Ok(size)
    }
}

struct Planner<'a, 't> {
    depth: usize,
    tag: Option<Tagged>,
    plan: &'a mut Plan<'t>,
}

impl<'t> DeserializeSeed<'t> for Planner<'_, 't> {
    type Value = Measured;

    fn deserialize<D: Deserializer<'t>>(self, reader: D) -> Result<Measured, D::Error> {
        reader.deserialize_any(self)
    }
}

impl<'t> Visitor<'t> for Planner<'_, 't> {
    type Value = Measured;

    fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        formatter.write_str("Convex JSON")
    }

    fn visit_unit<E: de::Error>(self) -> Result<Measured, E> {
        Ok(Measured {
            size: 1,
            tagged: (self.tag == Some(Tagged::CommitTs)).then_some(Err(PENDING)),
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
        Ok(Measured {
            size: sized(|out| Value::string(out, text)),
            tagged: (self.tag.and_then(|tag| tag.string(text)))
                .map(|value| value.map(|value| sized(|out| value.write(out)))),
        })
    }

    fn visit_seq<A: SeqAccess<'t>>(self, mut items: A) -> Result<Measured, A::Error> {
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
        plan.containers[at] = Planned::Array {
            count: small(count)?,
        };
        Ok(measured(1 + width(count) + size))
    }

    fn visit_map<A: MapAccess<'t>>(self, mut entries: A) -> Result<Measured, A::Error> {
        let depth = nested::<A::Error>(self.depth)?;
        let plan = self.plan;
        let at = plan.containers.len();
        plan.containers.push(Planned::Tagged { size: 0 });
        let mark = plan.open.len();
        let mut tagged = None;
        while let Some(name) = entries.next_key_seed(Spelt)? {
            let value = entries.next_value_seed(Planner {
                depth,
                tag: Tagged::decode(&name),
                plan: &mut *plan,
            })?;
            tagged = value.tagged;
            let size = width(name.len()) + name.len() + value.size;
            plan.open.push((name, size));
        }
        plan.close(at, mark, tagged).map(measured)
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
        write: &mut dyn FnMut(&mut Writer),
    ) -> Result<usize, E> {
        let mut out = Writer::filling(self.out.get_mut(at..).unwrap_or_default());
        write(&mut out);
        out.filled()
            .map(|len| at + len)
            .map_err(|_| E::custom(REREAD))
    }

    fn container<E: de::Error>(&mut self) -> Result<Planned, E> {
        let planned = self
            .plan
            .containers
            .get(self.next)
            .copied()
            .ok_or_else(|| E::custom(REREAD))?;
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
        self.fill.put(self.at, &mut |out| Value::Null.write(out))
    }

    fn visit_bool<E: de::Error>(self, value: bool) -> Result<usize, E> {
        self.fill
            .put(self.at, &mut |out| Value::Boolean(value).write(out))
    }

    #[expect(
        clippy::cast_precision_loss,
        reason = "docs/spec/runtime/value.yaml, Json"
    )]
    fn visit_i64<E: de::Error>(self, value: i64) -> Result<usize, E> {
        self.visit_f64(value as f64)
    }

    #[expect(
        clippy::cast_precision_loss,
        reason = "docs/spec/runtime/value.yaml, Json"
    )]
    fn visit_u64<E: de::Error>(self, value: u64) -> Result<usize, E> {
        self.visit_f64(value as f64)
    }

    fn visit_f64<E: de::Error>(self, value: f64) -> Result<usize, E> {
        self.fill
            .put(self.at, &mut |out| Value::Float64(value).write(out))
    }

    fn visit_str<E: de::Error>(self, text: &str) -> Result<usize, E> {
        let spelled = (self.tag.and_then(|tag| tag.string(text)))
            .transpose()
            .map_err(E::custom)?;
        self.fill.put(self.at, &mut |out| match &spelled {
            Some(value) => value.write(out),
            None => Value::string(out, text),
        })
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut items: A) -> Result<usize, A::Error> {
        let fill = self.fill;
        let Planned::Array { count } = fill.container()? else {
            return Err(de::Error::custom(REREAD));
        };
        let mut at = fill.put(self.at, &mut |out| {
            out.byte(Tag::ARRAY);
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
                while let Some(name) = entries.next_key_seed(Spelt)? {
                    entries.next_value_seed(Filler {
                        at: self.at,
                        tag: Tagged::decode(&name),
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
                    out.byte(Tag::OBJECT);
                    out.u32(count);
                })?;
                let mut field = fields as usize;
                while let Some(name) = entries.next_key_seed(Spelt)? {
                    let offset = fill.plan.places.get(field).copied().unwrap_or(size) as usize;
                    let at = fill.put(self.at + offset, &mut |out| out.str(&name))?;
                    entries.next_value_seed(Filler {
                        at,
                        tag: None,
                        fill: &mut *fill,
                    })?;
                    field += 1;
                }
                Ok(self.at + size as usize)
            }
            Planned::Array { .. } => Err(de::Error::custom(REREAD)),
        }
    }
}
