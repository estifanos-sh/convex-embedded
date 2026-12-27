//! docs/spec/storage/lsm.yaml, Engine
//!
//! The engine's state. Each public call is one input and one transition of [`Life`]; what a
//! transition leaves to do is its return value ([`Pay`]) or a value's drop ([`Unnamed`]).

use std::rc::Rc;
use std::sync::Arc;

use crate::Io;
use crate::cache::Cache;
use crate::log::Log;
use crate::manifest::{Manifest, Slots};
use crate::range::Ranges;
use crate::segment::{Builder, Lane, Segment};
use crate::version::{Mem, Version};

pub(crate) enum Life {
    Open(Box<Running>),
    /// Closing: commits are refused and steps fold what is held, up to `target`.
    Fenced {
        target: (u64, u64),
        running: Box<Running>,
    },
    Closed,
    Ended,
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

/// One segment being written from a memtable and segments, a slice a step.
pub(crate) struct Job {
    pub(crate) purpose: Purpose,
    pub(crate) members: Vec<Rc<Segment>>,
    pub(crate) readers: Vec<Lane>,
    pub(crate) tombs: Tombs,
    pub(crate) builder: Builder,
    pub(crate) file: Unnamed,
    pub(crate) resume: Resume,
    pub(crate) total: u64,
    pub(crate) read: u64,
    /// The cached bytes left to hand each hot block's successors.
    pub(crate) carried: std::collections::BTreeMap<(u64, usize), usize>,
}

pub(crate) enum Purpose {
    /// The frozen memtable with the newest members.
    Fold(Mem),
    /// A run of segments.
    Merge,
    /// The spans alone, of every segment, written newer than all of them.
    Spans(Ranges),
}

/// What a job does with the deletions it reads.
pub(crate) enum Tombs {
    /// Nothing is older than the job's run, so a deletion hides nothing.
    Dropped,
    /// Deletions and these ranges are kept where an older segment holds what they hide.
    Kept(Ranges),
}

pub(crate) enum Resume {
    Start,
    After(Vec<u8>),
    /// Every entry is written and only the seal is left.
    Drained,
}

/// A segment file no manifest names yet: dropped, it is retired and its blocks forgotten.
pub(crate) enum Unnamed {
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
        if let Self::Written {
            io,
            cache,
            file,
            id,
        } = self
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

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Asked {
    Rest,
    /// A step is handed to the host.
    Handed,
    /// Maintenance failed: a commit no longer pays for it.
    Failed,
    HandedFailed,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Hide {
    Unasked,
    Asked,
}

/// What a commit that passed its backlog pays before it returns.
pub(crate) enum Pay {
    Share(usize),
    /// The frozen memtable whole, its room spent.
    Whole(usize),
}
