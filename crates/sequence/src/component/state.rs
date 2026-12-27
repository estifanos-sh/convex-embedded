//! docs/engineering/shape.yaml, Engines

use std::collections::BTreeSet;
use std::rc::Rc;

use value::Value;

use crate::chunk::fold::kept::Residue;
use crate::chunk::key::Inc;
use crate::doc::{Address, Doc, DocId};

/// docs/spec/fields/log.yaml, Named
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Stand {
    /// docs/spec/fields/log.yaml, Parted
    #[default]
    Stored,
    Unwritten,
    Laid,
}

/// docs/spec/fields/kinds.yaml, Composed
pub(crate) struct Part {
    pub(crate) address: Address,
    pub(crate) stand: Stand,
    pub(crate) residue: Residue,
    /// docs/spec/fields/merge.yaml, Born
    pub(crate) fresh: BTreeSet<DocId>,
}

impl Part {
    pub(crate) fn held(self) -> (Stand, Residue, BTreeSet<DocId>) {
        (self.stand, self.residue, self.fresh)
    }
}

/// docs/spec/fields/kinds.yaml, Composed
#[derive(Default)]
pub(crate) struct Carried {
    pub(crate) reached: BTreeSet<Address>,
    pub(crate) fallen: BTreeSet<Address>,
    pub(crate) puts: BTreeSet<Address>,
}

/// docs/engineering/shape.yaml, Engines
#[derive(Default)]
pub(crate) struct Work {
    pub(crate) parts: Vec<Part>,
    pub(crate) carried: Carried,
}

/// docs/spec/fields/log.yaml, Paged
pub(crate) struct Settled {
    pub(crate) next: Inc,
    pub(crate) held: Vec<(Address, DocId, Rc<Doc>)>,
    pub(crate) put: Vec<(Address, DocId)>,
    pub(crate) out: Vec<(Address, DocId)>,
    pub(crate) listed: Vec<(Address, bool)>,
    pub(crate) gone: Vec<(Address, Vec<DocId>)>,
    pub(crate) first: Option<Inc>,
    pub(crate) entries: Vec<(Inc, u32)>,
    pub(crate) work: Work,
}

/// docs/spec/principles.yaml, Cost
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Want {
    Doc(DocId),
    Born,
    Under,
}

/// docs/spec/fields/merge.yaml, Born
pub(crate) struct Birth {
    pub(crate) adopted: u32,
    pub(crate) version: u32,
    /// docs/spec/fields/merge.yaml, Assigned
    pub(crate) value: Value,
}
