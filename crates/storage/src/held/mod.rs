//! docs/spec/fields/log.yaml, Viewed

mod align;
mod call;
mod containers;
mod field;
mod fine;
mod flush;
mod owners;
pub(crate) mod paged;
mod readers;
mod record;
mod runs;
mod session;
mod undo;
mod view;

use sequence::chunk::fold::Bound;
use sequence::chunk::key::Tie;

/// docs/spec/sync/peers.yaml, Bounded
pub(crate) fn framed(rows: &[u8], own: Tie) -> Result<(), value::Refusal> {
    session::Rows::default().framed(rows, own).map(drop)
}

pub use call::sized;
pub use containers::{
    Container, Containers, Docs, Draft, Folds, Head, Roomed, Seat, Unkeyed, Written,
};
#[cfg(feature = "counters")]
pub use containers::{Room, Tables};
pub use field::{Basis, Field, Local, Recorded, Rendition, Texts, digest};
pub use flush::{Doc, Flush, Stored, Tip, laid, mapped, relaid, shape, unlaid, unmapped, unshape};
#[cfg(feature = "counters")]
pub use owners::OWNED;
pub use owners::{Owners, Retired};
pub use record::{Answer, Dot, Emptied, Mutation, Pair, Phase, Place, Stage, Version};
pub use runs::Runs;
pub use session::{Member, Members, ROOMED, reindexed};
#[cfg(feature = "counters")]
pub use view::LOOKED;

/// docs/spec/fields/held.yaml, Unborn
pub const SHOWN: u32 = u32::MAX;

/// docs/spec/fields/base.yaml, Restart, Trailed
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shows {
    #[default]
    Head,
    /// docs/spec/fields/held.yaml, Unborn
    Behind(u64),
    /// docs/spec/fields/base.yaml, Trailed
    Ahead {
        since: u64,
        /// docs/spec/fields/held.yaml, Unborn
        fold: Option<u64>,
    },
}

impl Shows {
    /// docs/spec/fields/held.yaml, Unborn
    #[must_use]
    pub const fn at(self) -> Option<u64> {
        match self {
            Self::Head => None,
            Self::Behind(at) => Some(at),
            Self::Ahead { fold, .. } => fold,
        }
    }

    /// docs/spec/fields/base.yaml, Trailed
    #[must_use]
    pub const fn since(self) -> Option<u64> {
        match self {
            Self::Head | Self::Behind(_) => None,
            Self::Ahead { since, .. } => Some(since),
        }
    }

    /// docs/spec/fields/base.yaml, Trailed
    #[must_use]
    pub const fn folded(self) -> Self {
        match self.at() {
            Some(at) => Self::Behind(at),
            None => Self::Head,
        }
    }

    /// docs/spec/fields/held.yaml, Unborn
    #[must_use]
    pub const fn behind(self, at: u64) -> Self {
        match self {
            Self::Head | Self::Behind(_) => Self::Behind(at),
            Self::Ahead { since, .. } => Self::Ahead {
                since,
                fold: Some(at),
            },
        }
    }
}

/// docs/spec/fields/merge.yaml, Born
// docs/spec/fields/log.yaml, Paged
pub const BOUND: Bound = Bound {
    bytes: 4096,
    chars: 4096,
    runs: Bound::RUNS,
};
