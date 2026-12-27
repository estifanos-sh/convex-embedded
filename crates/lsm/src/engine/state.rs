//! docs/spec/storage/lsm.yaml, Engine
//!
//! The engine's state. Each public call is one input and one transition of [`Life`]; what a
//! transition leaves to do is its return value ([`Pay`]) or a value's drop ([`Unnamed`]).

use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use crate::cache::Cache;
use crate::log::Log;
use crate::maintenance::Phase;
use crate::manifest::{Manifest, Slots};
use crate::range::Ranges;
use crate::segment::{Builder, Lane, Segment};
use crate::version::{Mem, Version};
use crate::{Error, Io};

pub(crate) enum Life {
    Open(Box<Running>),
    /// Closing: commits are refused and steps fold what is held, up to `target`.
    Fenced {
        target: (u64, u64),
        running: Box<Running>,
    },
    /// What its close reached: the manifest's generation and the log's next sequence.
    Closed {
        target: (u64, u64),
    },
    Ended,
}

impl Life {
    /// The running engine and how its close stands: `None` once closed.
    pub(crate) fn running(&mut self) -> Result<Option<(Phase, &mut Running)>, Error> {
        match self {
            Self::Open(running) => Ok(Some((Phase::Open, running))),
            Self::Fenced { target, running } => {
                Ok(Some((Phase::Fenced { target: *target }, running)))
            }
            Self::Closed { .. } => Ok(None),
            Self::Ended => Err(Error::Ended),
        }
    }

    /// docs/spec/storage/close.md, Target
    pub(crate) fn fence(&mut self, target: (u64, u64)) {
        *self = match std::mem::replace(self, Self::Ended) {
            Self::Open(running) => Self::Fenced { target, running },
            held => held,
        };
    }
}

/// What reads see: [`Life`] as its last transition published it.
pub(crate) enum Published {
    Reads(Rc<Version>),
    Closed,
    Ended,
}

pub(crate) struct Running {
    pub(crate) live: Mem,
    pub(crate) log: Log,
    pub(crate) fold: Folding,
    /// The merges under way, the newest run first.
    pub(crate) merges: Vec<Job>,
    pub(crate) clear: Clear,
    pub(crate) files: Files,
    /// The ranges scans found mostly dead, and the most entries one scan wasted on them.
    pub(crate) marked: Ranges,
    pub(crate) wasted: u64,
    pub(crate) stamp: u64,
    pub(crate) commits: u64,
    pub(crate) debt: u64,
    pub(crate) asked: Asked,
    pub(crate) hide: Hide,
}

impl Running {
    /// docs/spec/storage/lsm.yaml, Versioned
    pub(crate) fn version(&self, filtered: fn(&[u8]) -> bool) -> Version {
        Version {
            filtered,
            live: self.live.clone(),
            frozen: self.fold.frozen().map(|frozen| frozen.mem.clone()),
            segments: Rc::clone(&self.files.segments),
            stamp: self.stamp,
            commits: self.commits,
        }
    }
}

/// The files the manifest names, and those a reader still holds.
pub(crate) struct Files {
    pub(crate) slots: Slots,
    pub(crate) manifest: Manifest,
    pub(crate) segments: Rc<[Rc<Segment>]>,
    pub(crate) retired: Vec<Rc<Segment>>,
    pub(crate) next: u64,
}

pub(crate) enum Folding {
    Rest,
    /// A memtable no commit writes, its segment not begun.
    Frozen(Frozen),
    Writing(Frozen, Box<Job>),
}

impl Folding {
    pub(crate) fn frozen(&self) -> Option<&Frozen> {
        match self {
            Self::Rest => None,
            Self::Frozen(frozen) | Self::Writing(frozen, _) => Some(frozen),
        }
    }

    pub(crate) fn generation(&self) -> Option<u64> {
        self.frozen().map(|frozen| frozen.generation)
    }

    /// The newest segments its job takes in.
    pub(crate) fn taken(&self) -> usize {
        match self {
            Self::Writing(_, job) => job.members.len(),
            Self::Rest | Self::Frozen(_) => 0,
        }
    }

    pub(crate) fn write(&mut self, job: Box<Job>) {
        *self = match std::mem::replace(self, Self::Rest) {
            Self::Frozen(frozen) | Self::Writing(frozen, _) => Self::Writing(frozen, job),
            Self::Rest => Self::Rest,
        };
    }

    /// Takes the job, leaving its memtable frozen.
    pub(crate) fn unwrite(&mut self) -> Option<Box<Job>> {
        match std::mem::replace(self, Self::Rest) {
            Self::Writing(frozen, job) => {
                *self = Self::Frozen(frozen);
                Some(job)
            }
            fold => {
                *self = fold;
                None
            }
        }
    }
}

pub(crate) struct Frozen {
    pub(crate) mem: Mem,
    pub(crate) generation: u64,
    pub(crate) log: Journaled,
}

/// Where the frozen batches stay journaled until their segment is published.
pub(crate) enum Journaled {
    /// The log a rotation retired.
    Rotated(Log),
    /// The live log: a close freezes without rotating it.
    Live,
}

impl Journaled {
    /// The retired log's bytes, none where the frozen batches are the live log's.
    pub(crate) fn size(&self) -> u64 {
        match self {
            Self::Rotated(log) => log.size(),
            Self::Live => 0,
        }
    }
}

/// One segment being written from a memtable and segments, a slice a step.
pub(crate) struct Job {
    pub(crate) purpose: Purpose,
    pub(crate) members: Vec<Rc<Segment>>,
    pub(crate) readers: Vec<Lane>,
    /// The range deletions read that may hide something in an older segment; none where nothing
    /// is older than the run.
    pub(crate) ranges: Ranges,
    pub(crate) builder: Builder,
    pub(crate) file: Unnamed,
    pub(crate) resume: Resume,
    pub(crate) total: u64,
    pub(crate) read: u64,
    /// The cached bytes left to hand each hot block's successors.
    pub(crate) carried: Carried,
}

/// docs/spec/storage/segments.md, Hot
pub(crate) type Carried = BTreeMap<(u64, usize), usize>;

impl Job {
    /// docs/spec/storage/maintenance.md, Owed
    pub(crate) fn left(&self) -> u64 {
        self.total.saturating_sub(self.read) + self.builder.sealing()
    }
}

pub(crate) enum Purpose {
    /// The frozen memtable with the newest members.
    Fold(Mem),
    /// A run of segments.
    Merge,
    /// The spans alone, of every segment, written newer than all of them.
    Spans(Ranges),
}

pub(crate) enum Resume {
    Start,
    After(Vec<u8>),
    /// Every entry is written and only the seal is left, over these range deletions.
    Drained(Ranges),
}

/// A segment file a job writes: dropped while unnamed, it is retired and its blocks forgotten.
pub(crate) struct Unnamed(pub(crate) Naming);

pub(crate) enum Naming {
    Written {
        io: Arc<dyn Io>,
        cache: Rc<Cache>,
        file: String,
        id: u64,
    },
    /// A manifest names it, or whether one does is unknown: the next open's collection decides.
    Kept,
}

impl Drop for Unnamed {
    #[expect(
        clippy::unused_result_ok,
        reason = "a file left behind is one no manifest names, which the next open's collection \
            deletes"
    )]
    fn drop(&mut self) {
        if let Naming::Written {
            io,
            cache,
            file,
            id,
        } = &self.0
        {
            io.retire(file).ok();
            cache.delete(*id);
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Clear {
    Idle,
    /// Waits for the memtable it must read beneath to freeze.
    Frozen(Target),
    /// Waits for its turn beside the merges.
    Called(Target),
    /// The job writing segment `.0` clears it.
    Merging(u64, Target),
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Target {
    Whole,
    /// The spans and the work they hold.
    Spans(Ranges, u64),
}

/// docs/spec/storage/lifecycle.yaml, Asked: each half moves alone.
#[derive(Clone, Copy)]
pub(crate) struct Asked {
    pub(crate) step: Handed,
    pub(crate) wrote: Wrote,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Handed {
    Rest,
    /// A step is handed to the host.
    Handed,
}

/// How the last maintenance write ended: while one failed, a commit no longer pays.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Wrote {
    Landed,
    Failed,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Hide {
    Unasked,
    Asked,
}

/// What a commit that passed its backlog pays before it returns.
#[derive(Clone, Copy)]
pub(crate) enum Pay {
    Share(usize),
    /// The frozen memtable whole, its room spent.
    Whole(usize),
}
