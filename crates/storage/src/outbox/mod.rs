//! docs/spec/storage/outbox.md, Frozen, Key, Batch, Version
//! docs/spec/sync/upgrade.yaml, Carried
#![cfg_attr(
    not(feature = "counters"),
    expect(
        unreachable_pub,
        reason = "the bench's probes reach these through `counters` (bench/store/src/probe.rs)"
    )
)]
#![cfg_attr(
    feature = "counters",
    expect(
        clippy::must_use_candidate,
        clippy::should_implement_trait,
        reason = "the probes' hooks, public only with `counters`"
    )
)]

mod anatomy;
mod append;
mod base;
mod calls;
mod compact;
mod file;
mod frame;
mod index;
mod item;
mod items;
mod kept;
mod open;
mod read;
mod record;
mod rejoin;
mod rename;
mod scan;
mod sync;

pub use crate::types::Claim;
pub use crate::types::SealEntry;
pub use crate::types::Seals;
pub use crate::types::Secret;
#[cfg(feature = "counters")]
pub use anatomy::Anatomy;
#[cfg(feature = "counters")]
pub use anatomy::Changed;
#[cfg(feature = "counters")]
use anatomy::Journal;
#[cfg(feature = "counters")]
pub use anatomy::Queued;
#[cfg(feature = "counters")]
pub use base::NAMING;
pub use calls::LAID;
pub use calls::marks;
pub use calls::names;
pub use calls::typed;
pub(crate) use compact::Compaction;
#[cfg(feature = "counters")]
pub use file::AROUND;
pub use file::COPY;
#[cfg(feature = "counters")]
pub use file::HEAD;
#[cfg(feature = "counters")]
pub use file::HEADER;
#[cfg(feature = "counters")]
pub use file::Headed;
#[cfg(feature = "counters")]
pub use file::Header;
#[cfg(feature = "counters")]
pub use file::Held;
#[cfg(feature = "counters")]
pub use file::Laid;
use file::Piece;
#[cfg(feature = "counters")]
pub use file::Place;
pub use file::RESERVE;
#[cfg(feature = "counters")]
pub use file::Reader;
#[cfg(feature = "counters")]
pub use file::SEALED_HEADER;
use file::SHUT_HEADER;
#[cfg(feature = "counters")]
pub use file::Seal;
use file::Shut;
use file::Taken;
pub use frame::Allocated;
pub use frame::Carried;
pub use frame::Forward;
pub use frame::Frame;
pub use frame::Outcome;
pub use frame::Patch;
pub use frame::Sealed;
pub(crate) use frame::signed_in;
pub use index::Index;
pub(crate) use index::Latest;
pub use index::Rows;
pub use item::Filed;
pub(crate) use item::ItemRecord;
pub use item::Keep;
pub(crate) use item::PUSHES;
pub(crate) use item::framed_of;
pub(crate) use item::kept_record;
pub(crate) use item::kept_rooms;
pub(crate) use items::At;
pub use items::Items;
pub use kept::Restored;
pub use record::Kept;
pub use record::Receipt;
pub use record::Run;
use rejoin::Rejoin;

use crate::error::StorageError;
use lsm::Cipher;
use std::sync::Arc;
use std::sync::Weak;

/// docs/spec/storage/outbox.md, Version
const VERSION: u8 = 30;
pub(crate) const MAGIC: &[u8; 8] = b"CEOUTBOX";
/// docs/spec/storage/outbox.md, Version
#[cfg_attr(
    not(feature = "counters"),
    expect(unreachable_pub, reason = "the bench alone reads it")
)]
pub const FRAMES: usize = COPY + SHUT_HEADER;

#[cold]
#[optimize(size)]
#[inline(never)]
pub fn unreadable(detail: &str) -> StorageError {
    StorageError::Outbox(format!(
        "the outbox cannot be read: {detail}; it was preserved"
    ))
}

#[cold]
#[optimize(size)]
#[inline(never)]
pub(crate) fn oversized() -> StorageError {
    StorageError::Outbox("a frame is past the 4 GiB a frame's length holds".to_owned())
}

#[cold]
#[optimize(size)]
#[inline(never)]
pub fn io(error: lsm::Error) -> StorageError {
    StorageError::Engine(match error {
        lsm::Error::Corrupt { what, detail } => lsm::Error::Io {
            file: what.to_owned(),
            detail,
        },
        other => other,
    })
}

/// docs/spec/storage/outbox.md, Batch
#[cold]
#[optimize(size)]
#[inline(never)]
fn unreplayed() -> StorageError {
    StorageError::Engine(lsm::Error::Io {
        file: "outbox".to_owned(),
        detail: "a read of a file of calls fails where batches the store replays may lie"
            .to_owned(),
    })
}

/// docs/spec/storage/outbox.md, Left
#[cold]
#[optimize(size)]
#[inline(never)]
fn unrenewed() -> StorageError {
    StorageError::Engine(lsm::Error::Io {
        file: "outbox".to_owned(),
        detail: "a read of each file of calls fails, or of one beside a file of another format"
            .to_owned(),
    })
}

/// docs/spec/storage/outbox.md, Left, Restored
#[cold]
#[optimize(size)]
#[inline(never)]
fn uncompacted() -> StorageError {
    StorageError::Engine(lsm::Error::Io {
        file: "outbox".to_owned(),
        detail: "a file of calls a read of which fails is left, so nothing compacts".to_owned(),
    })
}

/// docs/spec/storage/outbox.md, Frozen; docs/spec/storage/layout.md, Emptied
#[cold]
#[optimize(size)]
#[inline(never)]
fn reformatted() -> StorageError {
    StorageError::Layout(
        "the outbox is of another format, emptied with the store before 1.0".to_owned(),
    )
}

/// docs/spec/storage/end.md, Torn
#[cold]
#[optimize(size)]
#[inline(never)]
fn lost() -> StorageError {
    StorageError::Engine(lsm::Error::Corrupt {
        what: "journal",
        detail: "a frame of the outbox that does not read may hold a batch the store replays"
            .to_owned(),
    })
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn indeterminate() -> StorageError {
    StorageError::CommitIndeterminate(Box::new(StorageError::Engine(lsm::Error::Indeterminate)))
}

/// docs/spec/storage/outbox.md, Key
#[cold]
#[optimize(size)]
#[inline(never)]
fn aborted(error: StorageError) -> StorageError {
    if error.code() == "EMBEDDED_STORAGE" {
        return error;
    }
    StorageError::Engine(lsm::Error::Io {
        file: "outbox".to_owned(),
        detail: format!("its open's rewrite failed: {error}"),
    })
}

/// docs/spec/storage/outbox.md, Files
pub struct Outbox {
    pub files: [Arc<dyn lsm::File>; 2],
    pub shelves: [Arc<dyn lsm::File>; 2],
    pub cipher: Arc<Cipher>,
    /// docs/spec/storage/outbox.md, Version
    id: [u8; 16],
    pub current: usize,
    pub epoch: u64,
    pub end: u64,
    /// docs/spec/storage/lifecycle.yaml, Shut
    shut: Shut,
    /// docs/spec/storage/outbox.md, Reserve
    pub held: u64,
    pub index: Index,
    pub filled: [u64; 2],
    /// docs/spec/storage/outbox.md, Kept
    stash: Stash,
    pub naming: Option<Kept>,
    named: usize,
    /// docs/spec/storage/outbox.md, Compact
    retire: [Shelf; 2],
    /// docs/spec/storage/outbox.md, Compact
    behind: Behind,
    /// docs/spec/storage/outbox.md, Compact
    pub(crate) compaction: Compaction,
    /// docs/spec/storage/outbox.md, Synced
    durability: Durability,
    /// docs/spec/storage/durability.md, Asked
    pub fencing: Handoff,
    /// docs/spec/storage/maintenance.md, Ordered
    started: u64,
    /// docs/spec/storage/outbox.md, Live
    #[cfg(feature = "counters")]
    journal: Journal,
    /// docs/spec/storage/end.md, Sync
    synced: u64,
    /// docs/spec/storage/outbox.md, Compact
    copied: Copied,
    /// docs/spec/storage/outbox.md, Restored
    still: Weak<Still>,
    /// docs/spec/storage/outbox.md, Batch
    carry: Carry,
    /// docs/spec/storage/outbox.md, Key; docs/spec/storage/outbox.md, Left
    other: Other,
    renew: Renew,
    /// docs/spec/storage/outbox.md, Compact
    floor: u64,
    /// docs/spec/storage/outbox.md, Version
    region: (u64, u32),
    packer: lsm::Packer,
    /// docs/spec/storage/outbox.md, Batch
    packed: Vec<u8>,
    piece: Vec<u8>,
    pieces: Vec<(usize, Piece<'static>)>,
    records: Vec<(usize, usize, Taken<'static>)>,
    /// docs/spec/storage/end.md, Sync
    scanned: Reach,
    /// docs/spec/storage/end.md, Sync
    unsure: Option<Unsure>,
    /// docs/spec/storage/end.md, Sync
    #[cfg(feature = "counters")]
    fault: Fault,
    /// docs/spec/storage/outbox.md, Rot
    #[cfg(feature = "counters")]
    sought: std::cell::Cell<u64>,
    /// docs/spec/storage/outbox.md, Compact
    #[cfg(feature = "counters")]
    tally: Tally,
}

/// docs/spec/storage/outbox.md, Compact
#[cfg(feature = "counters")]
#[derive(Clone, Copy, Default)]
pub struct Tally {
    pub begun: u64,
    pub late: u64,
}

/// docs/spec/storage/end.md, Sync
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Unsure {
    epoch: u64,
    from: u64,
    to: u64,
}

/// docs/spec/storage/end.md, Sync
#[derive(Default)]
struct Reach {
    epoch: u64,
    end: u64,
    rots: Vec<(u64, u64)>,
}

/// docs/spec/storage/end.md, Sync
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Survived {
    Whole,
    Lost,
    Mixed,
}

/// docs/spec/storage/end.md, Sync
#[cfg(feature = "counters")]
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Fault {
    #[default]
    Sound,
    Fails,
    Loses,
    Keeps,
    /// docs/spec/storage/outbox.md, Rot
    Rots,
    Met {
        kept: bool,
        lost: bool,
    },
    /// docs/spec/storage/outbox.md, Withdrawn
    Uncut(Tear),
    /// docs/spec/storage/outbox.md, Withdrawn
    Unstaged,
}

/// docs/spec/storage/outbox.md, Withdrawn, Rot
#[cfg(feature = "counters")]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tear {
    Whole,
    Lost,
    Rots,
}

/// docs/spec/storage/outbox.md, Restored
pub struct Pinned(#[expect(dead_code, reason = "held for its count")] Arc<Still>);

/// docs/spec/storage/outbox.md, Restored
struct Still;

/// docs/spec/storage/outbox.md, Left
#[derive(Clone, Copy, PartialEq, Eq)]
enum Renew {
    Nothing,
    /// docs/spec/storage/outbox.md, Left
    Mark,
    /// docs/spec/storage/outbox.md, Left
    Relay,
    /// docs/spec/storage/outbox.md, Left
    Record,
}

/// docs/spec/storage/outbox.md, Batch; docs/spec/storage/outbox.md, Withdrawn
enum Carry {
    Idle,
    Carried(Vec<Frame>),
    Laid {
        frames: Vec<Frame>,
        failure: Option<StorageError>,
    },
    Failed(StorageError),
}

/// docs/spec/storage/lifecycle.yaml, Copied
#[derive(Clone, Copy, PartialEq, Eq)]
enum Copied {
    One { named: Option<usize> },
    Both,
}

impl Copied {
    const fn fenced(kept: &Kept) -> Self {
        Self::One {
            named: if kept.runs.is_empty() {
                None
            } else {
                Some(kept.file)
            },
        }
    }

    const fn laid(self, kept: &Kept) -> Self {
        match (self, Self::fenced(kept)) {
            (Self::One { named: None }, laid) => laid,
            (Self::One { named: Some(file) }, Self::One { named: Some(now) }) if file != now => {
                Self::Both
            }
            (copied, _) => copied,
        }
    }

    const fn names(self, file: usize) -> bool {
        match self {
            Self::One { named } => matches!(named, Some(at) if at == file),
            Self::Both => true,
        }
    }
}

/// docs/spec/storage/outbox.md, Compact
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shelf {
    Live,
    Unnamed,
    Retired,
}

impl Shelf {
    const fn unnamed(self) -> Self {
        match self {
            Self::Live | Self::Unnamed => Self::Unnamed,
            Self::Retired => Self::Retired,
        }
    }
}

/// docs/spec/storage/outbox.md, Compact; docs/spec/storage/outbox.md, Current
#[derive(Clone, Copy, PartialEq, Eq)]
enum Behind {
    Unread,
    Names(Option<usize>),
    Gone,
}

impl Behind {
    const fn opened(epoch: Option<u64>, unread: bool) -> Self {
        if epoch.is_some() || unread {
            Self::Unread
        } else {
            Self::Gone
        }
    }

    const fn replaced(kept: &Kept) -> Self {
        Self::Names(if kept.any() { Some(kept.file) } else { None })
    }

    const fn names(self, file: usize) -> bool {
        match self {
            Self::Unread => true,
            Self::Names(named) => matches!(named, Some(at) if at == file),
            Self::Gone => false,
        }
    }
}

/// docs/spec/storage/outbox.md, Kept
enum Stash {
    Idle,
    Written(Vec<Run>),
    Ended { before: Kept },
}

/// docs/spec/storage/outbox.md, Index
#[derive(Default)]
enum Looked {
    #[default]
    Unread,
    Transient(Rows),
    Held(Rows),
}

impl Looked {
    const fn rows(&self) -> Option<&Rows> {
        match self {
            Self::Unread => None,
            Self::Transient(rows) | Self::Held(rows) => Some(rows),
        }
    }

    const fn rows_mut(&mut self) -> Option<&mut Rows> {
        match self {
            Self::Unread => None,
            Self::Transient(rows) | Self::Held(rows) => Some(rows),
        }
    }

    fn hold(&mut self) {
        *self = match std::mem::take(self) {
            Self::Unread => Self::Unread,
            Self::Transient(rows) | Self::Held(rows) => Self::Held(rows),
        };
    }

    fn shed(&mut self) {
        if let Self::Transient(_) = self {
            *self = Self::Unread;
        }
    }
}

/// docs/spec/storage/outbox.md, Key; docs/spec/storage/outbox.md, Left
enum Other {
    Plain,
    Earlier,
    Left {
        ahead: bool,
        rejoin: Option<Box<Rejoin>>,
    },
}

impl Other {
    const fn left(&self) -> bool {
        matches!(self, Self::Left { .. })
    }

    const fn earlier(&self) -> bool {
        matches!(self, Self::Earlier)
    }
}

/// docs/spec/storage/outbox.md, Synced
#[derive(Clone, Copy, PartialEq, Eq)]
enum Durability {
    /// docs/spec/storage/outbox.md, Order
    Unwritten,
    /// docs/spec/storage/outbox.md, Synced; docs/spec/storage/durability.md, Asked
    Unsynced { epoch: u64 },
    /// docs/spec/storage/durability.md, Barrier
    Ordered { epoch: u64 },
    /// docs/spec/storage/outbox.md, Synced
    Synced,
    /// docs/spec/storage/outbox.md, Order
    Appended,
}

impl Durability {
    /// docs/spec/storage/outbox.md, Append
    const fn laid(self, epoch: u64) -> Self {
        match self {
            Self::Unwritten | Self::Unsynced { .. } | Self::Ordered { .. } => {
                Self::Unsynced { epoch }
            }
            Self::Synced | Self::Appended => Self::Appended,
        }
    }

    /// docs/spec/storage/durability.md, Barrier
    const fn ordered(self) -> Self {
        match self {
            Self::Unsynced { epoch } => Self::Ordered { epoch },
            Self::Appended => Self::Synced,
            unchanged @ (Self::Unwritten | Self::Ordered { .. } | Self::Synced) => unchanged,
        }
    }

    /// docs/spec/storage/durability.md, Asked
    const fn fenced(self, synced: u64) -> Self {
        match self {
            Self::Unsynced { epoch } if epoch == synced => Self::Appended,
            Self::Ordered { epoch } if epoch == synced => Self::Synced,
            unchanged => unchanged,
        }
    }

    /// docs/spec/storage/outbox.md, Order
    const fn owes(self) -> bool {
        matches!(self, Self::Unsynced { .. } | Self::Appended)
    }

    /// docs/spec/storage/outbox.md, Synced
    const fn kept(self) -> bool {
        matches!(self, Self::Synced | Self::Appended)
    }
}

/// docs/spec/storage/durability.md, Asked
pub enum Handoff {
    Idle,
    Asked,
    Handed {
        number: u64,
        epoch: u64,
        /// docs/spec/storage/end.md, Sync
        end: u64,
        done: Arc<std::sync::OnceLock<Result<(), lsm::Error>>>,
        again: bool,
    },
}
