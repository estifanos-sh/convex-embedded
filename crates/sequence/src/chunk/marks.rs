//! A chunk's mark section (wmarkspike.md, build3.md §9): positional stretches over the chunk's own
//! char order, so a re-key, which keeps char order, never touches it.
//!
//! ```text
//! marks   = uv(entries)                    -- 0: no marks, and nothing follows
//!           entry*   = lp(mark key) value  -- the product value codec; a cleared mark is absent
//!           uv(stretches)
//!           stretch* = uv(start − previous start) uv(length) uv(entry)
//! ```
//!
//! The bytes are canonical, so both ports write one spelling of one state: a stretch is a maximal
//! run of chars holding one entry; the table is in order of first appearance in char order, then
//! by mark key bytes within a char; stretches sort by (start, entry). Two stretches of one mark key
//! never overlap.

use rustc_hash::FxHashMap;
use value::{Reader, Refusal, Value, Writer as Bytes};

use crate::error::Error;

/// Chars `start` to `start + len` of a chunk hold `value` under mark `key`.
#[derive(Clone, Debug, PartialEq)]
pub struct Stretch {
    pub start: u32,
    pub len: u32,
    pub key: String,
    pub value: Value,
}

impl Stretch {
    const fn end(&self) -> u32 {
        self.start.saturating_add(self.len)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Marks {
    pub stretches: Vec<Stretch>,
}

struct Entry<'a> {
    key: &'a str,
    value: Vec<u8>,
}

fn spelled(value: &Value) -> Vec<u8> {
    let mut out = Bytes::new();
    value.write(&mut out);
    out.finish()
}

impl Marks {
    #[must_use]
    pub const fn new(stretches: Vec<Stretch>) -> Self {
        Self { stretches }
    }

    /// The section of a chunk of `chars` chars, in the canonical spelling, whatever order and
    /// splitting its stretches stand in.
    pub fn write(&self, out: &mut Bytes, chars: usize) -> Result<(), Error> {
        let mut sorted: Vec<(&Stretch, Vec<u8>)> = self
            .stretches
            .iter()
            .filter(|stretch| stretch.len > 0)
            .map(|stretch| (stretch, spelled(&stretch.value)))
            .collect();
        if sorted.is_empty() {
            out.count(0);
            return Ok(());
        }
        sorted.sort_by(|(a, x), (b, y)| {
            a.key
                .as_bytes()
                .cmp(b.key.as_bytes())
                .then(a.start.cmp(&b.start))
                .then_with(|| x.cmp(y))
        });
        let mut merged: Vec<(Stretch, Vec<u8>)> = Vec::with_capacity(sorted.len());
        for (stretch, value) in sorted {
            if usize::try_from(stretch.end()).unwrap_or(usize::MAX) > chars {
                return Err(Error::invalid("a mark past its chunk's chars"));
            }
            if let Some((last, spelled)) = merged.last_mut() {
                if last.key == stretch.key && stretch.start < last.end() {
                    return Err(Error::invalid("two stretches of one mark key overlap"));
                }
                if last.key == stretch.key && stretch.start == last.end() && *spelled == value {
                    last.len += stretch.len;
                    continue;
                }
            }
            merged.push((stretch.clone(), value));
        }
        merged.sort_by(|(a, _), (b, _)| {
            a.start
                .cmp(&b.start)
                .then_with(|| a.key.as_bytes().cmp(b.key.as_bytes()))
        });
        let mut table: Vec<Entry<'_>> = Vec::new();
        let mut slots: FxHashMap<(&str, &[u8]), usize> = FxHashMap::default();
        let mut entries: Vec<usize> = Vec::with_capacity(merged.len());
        for (stretch, value) in &merged {
            let slot = *slots
                .entry((stretch.key.as_str(), value.as_slice()))
                .or_insert_with(|| {
                    table.push(Entry {
                        key: &stretch.key,
                        value: value.clone(),
                    });
                    table.len() - 1
                });
            entries.push(slot);
        }
        let mut order: Vec<(usize, &Stretch)> = entries
            .iter()
            .copied()
            .zip(merged.iter().map(|(stretch, _)| stretch))
            .collect();
        order.sort_by(|(x, a), (y, b)| a.start.cmp(&b.start).then(x.cmp(y)));
        out.count(table.len());
        for entry in &table {
            out.str(entry.key);
            out.raw(&entry.value);
        }
        out.count(order.len());
        let mut start = 0;
        for (entry, stretch) in order {
            out.u32(stretch.start - start);
            out.u32(stretch.len);
            out.count(entry);
            start = stretch.start;
        }
        Ok(())
    }

    pub fn read(reader: &mut Reader<'_>, chars: usize) -> Result<Self, Refusal> {
        let n = reader.count()?;
        if n == 0 {
            return Ok(Self::default());
        }
        let mut table = Vec::with_capacity(n);
        for _ in 0..n {
            let key = reader.str()?;
            table.push((key, Value::read(reader)?));
        }
        let count = reader.count()?;
        let mut stretches: Vec<Stretch> = Vec::with_capacity(count);
        let mut start = 0u32;
        for _ in 0..count {
            let at = reader.at();
            start = start.saturating_add(reader.u32()?);
            let len = reader.u32()?;
            let entry = reader.count()?;
            let Some((key, value)) = table.get(entry) else {
                return Err(reader.refusal_at(at, "a mark entry the section names"));
            };
            let end = usize::try_from(start.saturating_add(len)).unwrap_or(usize::MAX);
            if len == 0 || end > chars {
                return Err(reader.refusal_at(at, "a stretch within its chunk"));
            }
            stretches.push(Stretch {
                start,
                len,
                key: key.clone(),
                value: value.clone(),
            });
        }
        Ok(Self { stretches })
    }
}
