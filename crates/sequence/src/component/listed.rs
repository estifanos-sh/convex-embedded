//! docs/spec/fields/log.yaml, Named; docs/spec/sync/pages.yaml, Abreast

use std::collections::BTreeSet;
use std::rc::Rc;

use value::{Reader, Writer as Bytes};

use super::state::Work;
use super::wire::{
    Effect, Handed, Header, address, list, unknown, write_address, write_doc, write_each,
};
use crate::chunk::key::Inc;
use crate::doc::{Address, Doc, DocId};
use crate::error::Error;
use crate::fold::Fold;

pub(super) struct Ask {
    header: Header,
    since: i64,
    which: Which,
    work: Work,
}

/// docs/spec/fields/kinds.yaml, Composed
pub(crate) enum Which {
    Every,
    These(BTreeSet<Address>),
}

pub(crate) struct Listed {
    pub(crate) address: Address,
    pub(crate) state: Vec<(DocId, Doc)>,
    pub(crate) docs: Vec<(DocId, Rc<Doc>)>,
    pub(crate) routed: Vec<Inc>,
}

impl Listed {
    fn write(out: &mut Bytes, listed: Vec<Self>) -> Result<(), Error> {
        out.count(listed.len());
        for each in listed {
            write_address(out, &each.address);
            out.count(each.state.len());
            for (id, doc) in &each.state {
                write_doc(out, *id, doc)?;
            }
            out.count(each.docs.len());
            for (id, doc) in &each.docs {
                write_doc(out, *id, doc)?;
            }
            write_each(out, &each.routed, |out, inc| out.u32(*inc));
        }
        Ok(())
    }
}

impl Ask {
    pub(super) fn read(reader: &mut Reader<'_>) -> Result<Self, Error> {
        let header = Header::read(reader)?;
        let since = reader.i64()?;
        let which = match reader.byte()? {
            0 => Which::Every,
            1 => Which::These(list(reader, address)?.into_iter().collect()),
            _ => return Err(unknown()),
        };
        Ok(Self {
            header,
            since,
            which,
            work: Work::read(reader)?,
        })
    }

    pub(super) fn answer(self, handed: Handed<'_>, out: &mut Bytes) -> Result<(), Error> {
        let mut docs = handed.of(&self.header.kind);
        let mut fold = Fold::new(self.header.field(self.work), &mut docs);
        let step = fold.listed(&self.which, self.since);
        Effect::of(step.map(Effect::Moved))?.write(out, Listed::write)
    }
}
