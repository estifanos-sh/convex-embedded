//! docs/spec/fields/merge.yaml, Born, Floor

use std::rc::Rc;

use value::{Reader, Value, Writer as Bytes};

use super::wire::{bound, kind, value, write_held};
use crate::chunk::key::Inc;
use crate::doc::{Address, Doc, DocId};
use crate::error::Error;
use crate::fold::Bound;
use crate::schema::Kind;

pub(crate) struct Lay {
    pub(crate) kind: Kind,
    pub(crate) value: Value,
    pub(crate) floor: Inc,
    pub(crate) bound: Bound,
}

pub(crate) struct Laid {
    /// docs/spec/fields/log.yaml, Parted
    pub(crate) held: Vec<(Address, DocId, Rc<Doc>)>,
    pub(crate) next: Inc,
    pub(crate) seeded: Value,
}

impl Lay {
    pub(super) fn read(reader: &mut Reader<'_>) -> Result<Self, Error> {
        Ok(Self {
            kind: kind(reader)?,
            value: value(reader)?,
            floor: reader.u32()?,
            bound: bound(reader)?,
        })
    }

    pub(super) fn answer(self, out: &mut Bytes) -> Result<(), Error> {
        let laid = crate::fold::laid(&self)?;
        write_held(out, &laid.held)?;
        out.u32(laid.next);
        laid.seeded.write(out);
        Ok(())
    }
}
