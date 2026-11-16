//! Each row's place, `[BASES][the row's hash]` → its names, varints and each base field's name and
//! digest (docs/spec/storage/outbox.md, Placed): a place naming another row is no place of it.

use std::hash::{Hash, Hasher};

use rustc_hash::FxHasher;

use super::Keys;
use super::key::Key;
use crate::error::StorageError;
use crate::outbox::{Placed, Placing, Row};

pub(crate) const BASES: u8 = 0x14;

fn key(row: &Row) -> Vec<u8> {
    let mut hasher = FxHasher::default();
    row.hash(&mut hasher);
    Key::new(BASES)
        .fixed(&hasher.finish().to_be_bytes())
        .into_bytes()
}

fn decode(bytes: &[u8], row: &Row) -> Option<Placed> {
    let mut reader = value::Reader::new(bytes);
    for name in [&row.0, &row.1, &row.2] {
        if reader.text().ok()? != name {
            return None;
        }
    }
    let (epoch, at, length) = (reader.u64().ok()?, reader.u64().ok()?, reader.u64().ok()?);
    let count = reader.count().ok()?;
    let mut fields = Vec::with_capacity(count.min(reader.rest().len()));
    for _ in 0..count {
        fields.push((reader.str().ok()?, reader.array().ok()?));
    }
    reader.finish().ok().map(|()| Placed {
        epoch,
        at,
        length,
        fields,
    })
}

impl Placing for Keys<'_> {
    fn placed(&mut self, row: &Row) -> Result<Option<Placed>, StorageError> {
        Ok(self.read(&key(row))?.and_then(|bytes| decode(&bytes, row)))
    }

    fn place(&mut self, row: &Row, placed: Placed) {
        let mut out = value::Writer::new();
        for name in [&row.0, &row.1, &row.2] {
            out.str(name);
        }
        out.u64(placed.epoch);
        out.u64(placed.at);
        out.u64(placed.length);
        out.count(placed.fields.len());
        for (field, digest) in &placed.fields {
            out.str(field);
            out.raw(digest);
        }
        self.write(key(row), out.finish());
    }

    fn clear(&mut self) -> bool {
        Keys::clear(self, &Key::new(BASES));
        true
    }
}
