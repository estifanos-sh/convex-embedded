//! docs/spec/storage/lsm.yaml, Engine

use std::collections::BTreeMap;
use std::ops::Bound;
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

/// docs/spec/storage/lifecycle.yaml, Maintained
pub(crate) enum Life {
    Open(Box<Opened>),
    Fenced {
        target: (u64, u64),
        running: Box<Opened>,
    },
    Closed {
        target: (u64, u64),
    },
    Ended,
}

impl Life {
    pub(crate) fn running(&mut self) -> Result<Option<(Phase, &mut Opened)>, Error> {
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

pub(crate) enum Published {
    Reads(Rc<Version>),
    Closed,
    Ended,
}

pub(crate) struct Opened {
    pub(crate) live: Mem,
    pub(crate) log: Log,
    pub(crate) fold: Fold,
    pub(crate) merges: Vec<Job>,
    pub(crate) clear: Clear,
    pub(crate) files: Files,
    pub(crate) marked: Ranges,
    pub(crate) wasted: u64,
    pub(crate) stamp: u64,
    pub(crate) commits: u64,
    pub(crate) debt: u64,
    pub(crate) asked: Asked,
    pub(crate) hide: Hide,
}

impl Opened {
    /// docs/spec/storage/lsm.yaml, Opened
    pub(crate) fn forsake(&mut self) {
        let fold = match &mut self.fold {
            Fold::Planned(_, job) => Some(&mut **job),
            Fold::Rest | Fold::Frozen(_) => None,
        };
        for job in self.merges.iter_mut().chain(fold) {
            job.file.0 = Claim::Kept;
        }
    }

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

pub(crate) struct Files {
    pub(crate) slots: Slots,
    pub(crate) manifest: Manifest,
    pub(crate) segments: Rc<[Rc<Segment>]>,
    pub(crate) retired: Vec<Rc<Segment>>,
    pub(crate) next: u64,
}

pub(crate) enum Fold {
    Rest,
    Frozen(Frozen),
    Planned(Frozen, Box<Job>),
}

impl Fold {
    pub(crate) fn frozen(&self) -> Option<&Frozen> {
        match self {
            Self::Rest => None,
            Self::Frozen(frozen) | Self::Planned(frozen, _) => Some(frozen),
        }
    }

    pub(crate) fn generation(&self) -> Option<u64> {
        self.frozen().map(|frozen| frozen.generation)
    }

    pub(crate) fn taken(&self) -> usize {
        match self {
            Self::Planned(_, job) => job.members.len(),
            Self::Rest | Self::Frozen(_) => 0,
        }
    }

    pub(crate) fn write(&mut self, job: Box<Job>) {
        *self = match std::mem::replace(self, Self::Rest) {
            Self::Frozen(frozen) | Self::Planned(frozen, _) => Self::Planned(frozen, job),
            Self::Rest => Self::Rest,
        };
    }

    pub(crate) fn unwrite(&mut self) -> Option<Box<Job>> {
        match std::mem::replace(self, Self::Rest) {
            Self::Planned(frozen, job) => {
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

pub(crate) enum Journaled {
    Rotated(Log),
    Live,
}

impl Journaled {
    pub(crate) fn size(&self) -> u64 {
        match self {
            Self::Rotated(log) => log.size(),
            Self::Live => 0,
        }
    }
}

pub(crate) struct Job {
    pub(crate) purpose: Purpose,
    pub(crate) members: Vec<Rc<Segment>>,
    pub(crate) readers: Vec<Lane>,
    pub(crate) ranges: Ranges,
    pub(crate) builder: Builder,
    pub(crate) file: Unnamed,
    pub(crate) resume: Resume,
    pub(crate) total: u64,
    pub(crate) read: u64,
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
    Fold(Mem),
    Merge,
    Spans(Ranges),
}

pub(crate) enum Resume {
    From(Bound<Vec<u8>>),
    Drained(Ranges),
}

pub(crate) struct Unnamed(pub(crate) Claim);

pub(crate) enum Claim {
    Written {
        io: Arc<dyn Io>,
        cache: Rc<Cache>,
        file: String,
        id: u64,
    },
    Kept,
}

impl Drop for Unnamed {
    #[expect(clippy::unused_result_ok, reason = "docs/spec/storage/lsm.yaml, Filed")]
    fn drop(&mut self) {
        if let Claim::Written {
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
    Frozen(Target),
    Called(Target),
    Merged(u64, Target),
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Target {
    Whole,
    Spans(Ranges, u64),
}

/// docs/spec/storage/lifecycle.yaml, Asked
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Asked {
    Rest,
    Handed,
    Failed,
    HandedFailed,
}

impl Asked {
    pub(crate) const fn handed(self) -> bool {
        matches!(self, Self::Handed | Self::HandedFailed)
    }

    pub(crate) const fn failed(self) -> bool {
        matches!(self, Self::Failed | Self::HandedFailed)
    }

    pub(crate) const fn hand(self) -> Self {
        if self.failed() {
            Self::HandedFailed
        } else {
            Self::Handed
        }
    }

    pub(crate) const fn fail(self) -> Self {
        if self.handed() {
            Self::HandedFailed
        } else {
            Self::Failed
        }
    }

    pub(crate) const fn stepped(self) -> Self {
        if self.failed() {
            Self::Failed
        } else {
            Self::Rest
        }
    }

    pub(crate) const fn wrote(self) -> Self {
        if self.handed() {
            Self::Handed
        } else {
            Self::Rest
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Hide {
    Unasked,
    Asked,
}

#[derive(Clone, Copy)]
pub(crate) enum Pay {
    Share(usize),
    Whole(usize),
}
