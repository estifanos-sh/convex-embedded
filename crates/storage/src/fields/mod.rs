//! The device's field store under the sequenced protocol (`arch/protocol.md` v27 §4.1): per
//! collaborative field, its canonical version and its pending records, all in the store's own
//! transactions; the overlay (canonical(S) and the pending records, by the rank law, §2.8) is what
//! a mutation's handler reads. Every field is held on the v2 engine (`arch/architecture-v2.md`
//! §6): a plain text as `shared`, any other kind as a field of containers, `composite`. A record
//! is authored against the overlay, held unsent
//! until the replica sends its batch (author on send, §4.4), and resolved by the feed (merged) or
//! by its push's answer (archived). `crates/sequence` is the engine; this module only keeps its
//! state.

mod composite;
mod held;
mod kinds;
mod meta;
mod paged;
mod prefix;
mod records;
mod renames;
mod samples;
mod shared;
mod steps;
mod writes;

use sequence::{Kind, Record, Writer};

use crate::store::FieldAt;

pub(crate) use held::Held;
pub use kinds::Kinds;
pub use meta::Pinned;
pub(crate) use meta::{Kept, Meta, Replica as Stored, Status, Unsent};
pub(crate) use prefix::Prefix;
pub(crate) use renames::Renames;
pub(crate) use samples::Samples;
pub(crate) use writes::Writes;

/// The engine's failure as the store answers it: a write the API refuses, a bound crossed, or a
/// state that does not hold what the engine expected.
#[cold]
#[inline(never)]
pub(crate) fn engine(error: sequence::Error) -> crate::error::StorageError {
    use crate::error::StorageError;
    match error {
        sequence::Error::Invalid(what) => StorageError::InvalidArgument(what),
        sequence::Error::Limit(bound) => {
            StorageError::Inadmissible(crate::types::Refusal::LimitExceeded, bound)
        }
        sequence::Error::Decode(refusal) => StorageError::Invariant(refusal.to_string()),
        sequence::Error::Mismatch(what) | sequence::Error::Store(what) => {
            StorageError::Invariant(what)
        }
    }
}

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
#[derive(Clone, Debug, PartialEq)]
pub enum Fed {
    /// The page holds an entry of this replica's writer for record `counter`, which its push has
    /// not answered: whether the entry is that record or another store's under the same writer
    /// (a copy of this store restored, §P6) only the answer tells. Nothing was written; the page
    /// applies once the record is answered.
    Wait(u64),
    /// Applied through `seq`; `own` are this replica's records the page made canonical,
    /// `archived` what archiving the records it settled as Head after merged receipts wrote, and
    /// `moved` whether what the field renders changed: a page of this replica's own records
    /// placed as its overlay showed them changes nothing a read sees.
    Applied {
        seq: u64,
        own: Vec<u64>,
        archived: crate::types::AuthoritativeApplyResult,
        moved: bool,
    },
    /// The page does not continue the seq the device holds: it installs a snapshot.
    Gap { holds: u64, answer: u64 },
    /// An op's expected id, or the root after the page, is not what the device holds: it
    /// installs a snapshot. Nothing of the page was written.
    Mismatch(String),
}

/// Whether a field's overlay stands as its records fold, or waits to be folded again, for the
/// writer named, by the next operation that reads it.
#[derive(Clone, Copy)]
enum Folding {
    Folded,
    Due(Option<Writer>),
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
    /// Each field the record writes, the seq the replica's pin holds it at while the record is
    /// unresolved: its floor (`Pending.pin`), the lowest of its base and the floors of the
    /// field's records pending when it was authored (architecture v2 §3.5).
    pub floors: Vec<u64>,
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
