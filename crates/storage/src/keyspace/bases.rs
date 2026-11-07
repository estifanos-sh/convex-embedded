//! Each row's place, `[BASES][the row's hash]` → varints (docs/spec/storage/outbox.md, Placed):
//! the frame a place names answers whose base it is, so a hash needs no name.

use std::hash::{Hash, Hasher};

use rustc_hash::FxHasher;

use super::key::Key;
use super::Keys;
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

fn decode(bytes: &[u8]) -> Option<Placed> {
    let mut reader = value::Reader::new(bytes);
    let placed = Placed {
        epoch: reader.u64().ok()?,
        at: reader.u64().ok()?,
        length: reader.u64().ok()?,
    };
    reader.finish().ok().map(|()| placed)
}

impl Placing for Keys<'_> {
    fn placed(&mut self, row: &Row) -> Result<Option<Placed>, StorageError> {
        Ok(self.read(&key(row))?.and_then(|bytes| decode(&bytes)))
    }

    fn place(&mut self, row: &Row, placed: Placed) {
        let mut out = value::Writer::with_capacity(
            value::Writer::width(placed.epoch)
                + value::Writer::width(placed.at)
                + value::Writer::width(placed.length),
        );
        out.u64(placed.epoch);
        out.u64(placed.at);
        out.u64(placed.length);
        self.write(key(row), out.finish());
    }

    fn clear(&mut self) -> bool {
        Keys::clear(self, &Key::new(BASES));
        true
    }
}
