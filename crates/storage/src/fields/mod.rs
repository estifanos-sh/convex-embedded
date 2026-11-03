//! The device's field store (docs/spec/storage/fields/checkpoints.md, Lineage): per collaborative
//! field, its canonical version and its pending records, all in the store's own transactions;
//! the overlay (canonical(S) and the pending records, by the rank law,
//! docs/spec/fields/conflicts.yaml, Gap) is what a mutation's handler reads. Every field is held on
//! the v2 engine: a plain text as `shared`, any other kind as a field of containers, `composite`. A
//! record is authored against the overlay, held unsent until the replica sends its batch, and
//! resolved by the feed (merged) or by its push's answer (archived). `crates/sequence` is the
//! engine; this module only keeps its state.

mod composite;
mod held;
mod kinds;
mod meta;
mod paged;
mod prefix;
mod records;
mod renames;
#[cfg(feature = "bench")]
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
#[cfg(feature = "bench")]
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
        sequence::Error::Mismatch(what) | sequence::Error::Missing(what) => {
            StorageError::Invariant(what)
        }
        sequence::Error::Store(source) => match source.downcast::<StorageError>() {
            Ok(error) => *error,
            Err(other) => StorageError::Invariant(other.to_string()),
        },
        unreached @ sequence::Error::Unreached(..) => {
            StorageError::Invariant(unreached.to_string())
        }
    }
}

/// Whether an overlay step the fold could not take (`Mismatch`) means the pending records fold
/// again, any other failure passing through as itself (docs/spec/storage/fields/overlay.md, Refold).
pub(crate) fn refold<T>(step: Result<T, sequence::Error>) -> Result<bool, sequence::Error> {
    match step {
        Ok(_) => Ok(false),
        Err(sequence::Error::Mismatch(_)) => Ok(true),
        Err(error) => Err(error),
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
    /// (a copy of this store restored) only the answer tells. Nothing was written; the page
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
        /// docs/spec/sync/pages.yaml, Moved
        reprinted: Vec<crate::types::Reprint>,
    },
    /// The page does not continue the seq the device holds: it installs a snapshot.
    Gap { holds: u64, answer: u64 },
    /// An op's expected id, or the root after the page, is not what the device holds: it
    /// installs a snapshot. Nothing of the page was written.
    Mismatch(String),
}

impl Fed {
    fn applied(seq: u64, own: Vec<u64>, moved: bool) -> Self {
        Self::Applied {
            seq,
            own,
            archived: crate::types::AuthoritativeApplyResult::default(),
            moved,
            reprinted: Vec::new(),
        }
    }
}

/// Whether a field's overlay stands as its records fold, waits to be read from the pages the
/// store keeps it in with the records past them folded on, or waits to be folded again, for the
/// writer named, by the next operation that reads it.
#[derive(Clone, Copy)]
enum Folding {
    Folded,
    Kept(Writer),
    Due(Option<Writer>),
}

/// The overlay as an operation opened it, `stored` when from the pages the store keeps it in,
/// and as a fold of every pending record gives it again, each with its root: the bench's check
/// that the two are one.
#[cfg(feature = "bench")]
#[derive(Clone, Debug)]
pub struct Parity {
    pub stored: bool,
    /// The version of the canonical checkpoint the field stands on.
    pub checkpoint: u64,
    pub kept: (value::Value, [u8; 32]),
    pub folded: (value::Value, [u8; 32]),
}

/// How the overlay stands beside the one the store holds (`Meta::overlay`): the same; that one
/// with the records this operation authored on it, whose pages `finish` writes; that one with the
/// entries an answer applied to it, a version on, which `finish` writes again; or apart from it,
/// which `finish` clears and, once the overlay is folded again, writes anew.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Standing {
    Stored,
    Edited,
    Moved,
    Apart,
}

/// docs/spec/fields/disclosure.yaml, Shown
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Shown {
    pub name: String,
    pub table: String,
    pub row: String,
    pub field: String,
}

#[derive(Clone, Debug)]
pub struct Disclosed {
    pub table: String,
    pub row: String,
    pub field: String,
    pub name: Vec<u8>,
    pub kind: Kind,
    pub seq: u64,
    pub mark: Option<[u8; 16]>,
    pub due: u64,
    pub cap: Option<[u8; 16]>,
    /// Whether it reads at `seq`: one the device created holds its log from its start.
    pub ready: bool,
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
    /// field's records pending when it was authored (docs/spec/fields/pins.yaml, `RecordFloor`).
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
