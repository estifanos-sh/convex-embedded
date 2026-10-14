//! The device's field store under the sequenced protocol (`arch/protocol.md` v27 §4.1): per
//! collaborative field, the canonical branch as field-scoped pages under a generation, the text's
//! copy in chunks of a few kilobytes, the walker's events and the pending records, all in the
//! store's own transactions; the overlay (canonical(S) and the pending records, by the rank law,
//! §2.8) is what a mutation's handler reads. A record is authored against the overlay, held unsent
//! until the replica sends its batch (author on send, §4.4), and resolved by the feed (merged) or
//! by its push's answer (archived). `crates/sequence` is the engine; this module only keeps its
//! state.

mod codec;
mod copy;
mod held;
mod kinds;
mod meta;
mod records;
mod renames;
mod samples;
mod text;
mod whole;
mod writes;

use sequence::{Kind, Record, Writer};
use value::Value;

use crate::store::FieldAt;

pub(crate) use held::Held;
pub use kinds::Kinds;
pub use meta::Pinned;
pub(crate) use meta::{Meta, Replica as Stored, Status, Unsent};
pub(crate) use renames::Renames;
pub(crate) use samples::Samples;
pub(crate) use text::Prefix;
pub(crate) use writes::Writes;

/// One collaborative field as the device addresses it: where the store files it, its name on the
/// wire (a record's and the feed's field), and its declared kind.
#[derive(Clone, Copy, Debug)]
pub struct Field<'a> {
    pub at: FieldAt<'a>,
    pub name: &'a [u8],
    pub kind: &'a Kind,
}

impl<'a> Field<'a> {
    #[must_use]
    pub const fn new(at: FieldAt<'a>, name: &'a [u8], kind: &'a Kind) -> Self {
        Self { at, name, kind }
    }
}

/// What applying one feed answer page did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fed {
    /// The page holds an entry of this replica's writer for record `counter`, which its push has
    /// not answered: whether the entry is that record or another store's under the same writer
    /// (a copy of this store restored, §P6) only the answer tells. Nothing was written; the page
    /// applies once the record is answered.
    Wait(u64),
    /// Applied through `seq`; `own` are this replica's records the page made canonical.
    Applied { seq: u64, own: Vec<u64> },
    /// The page does not continue the seq the device holds: it installs a snapshot.
    Gap { holds: u64, answer: u64 },
    /// An op's expected id, or the root after the page, is not what the device holds: it
    /// installs a snapshot. Nothing of the page was written.
    Mismatch(String),
}

/// The replica's records in flight: sent and not yet resolved (a merged one until the feed
/// brings its entry, any other until its answer settles it), and held for the next batch.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Flight {
    pub sent: Vec<u64>,
    pub unsent: Vec<u64>,
}

/// A field the store holds under a capability a page disclosed: where it is filed, its name on
/// the wire and its kind, the seq it holds, and the capability of `due`, the newest seq a page
/// disclosed, which its feed reads under.
#[derive(Clone, Debug)]
pub struct Disclosed {
    pub table: String,
    pub row: String,
    pub field: String,
    pub name: Vec<u8>,
    pub kind: Kind,
    pub seq: u64,
    pub due: u64,
    pub cap: [u8; 16],
}

/// A record the replica holds unresolved: the mutation it is the record of, the record as it was
/// last sent or authored, and whether its push has answered it (a merged record stays until the
/// feed brings its entries).
#[derive(Clone, Debug, PartialEq)]
pub struct Authored {
    pub mutation: String,
    pub record: Record,
    pub answered: bool,
}

/// The replica as its records name it: its writer, the counter its next record takes, the clock
/// its next insert mints, and `base`, the counter of its writer's first record. A record's counter
/// on the wire, and in what the deployment answers of its writer, is its counter less `base`.
/// `reclaimed` is the counter the deployment settled the replica through once a push of it was
/// answered reclaimed: the store takes a fresh replica once every record through it is answered.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Replica {
    pub writer: Option<Writer>,
    pub next: u64,
    pub clock: u64,
    pub base: u64,
    pub reclaimed: Option<u64>,
}

/// A field as the device holds it, for a check against the deployment: the overlay, the
/// canonical value and root, the seq, the pending records, the repairs its drains made, and the
/// after-images it archived, oldest first.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub overlay: Value,
    pub canonical: Value,
    pub root: [u8; 32],
    pub seq: u64,
    pub pending: usize,
    pub divergences: u64,
    pub archive: Vec<Value>,
}
