//! docs/spec/storage/outbox.md, Order

use value::{DocId, Version};

use super::{Changed, Rejection, Released, RetainedRevision, ScheduledJob, SealedImage, Seals};
use crate::store::outbox::{Quotes, Waited, Witness};

#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    /// docs/spec/storage/layout.md, `OriginLog`
    pub push: super::push::Push,
    pub author: Option<String>,
    pub docs: Vec<DocId>,
    /// docs/spec/fields/log.yaml, Reads
    pub reads: Vec<DocId>,
    /// docs/spec/sync/peers.yaml, Waited
    pub shown: Vec<DocId>,
    /// docs/spec/fields/sealed.yaml, Image
    pub sealed: Vec<SealedImage>,
    /// docs/spec/storage/outbox.md, Seals
    pub seals: Seals,
    /// docs/spec/mutations/scheduler.yaml, Allocated
    pub allocated: Vec<ScheduledJob>,
    /// docs/spec/storage/outbox.md, Rejected
    pub replayed: Option<Quotes>,
}

/// docs/spec/sync/push.yaml, Refused
#[derive(Debug, Clone, PartialEq)]
pub struct Failure {
    pub rejection: Rejection,
    pub reason: Option<String>,
    pub data: Option<value::Value>,
}

/// docs/spec/sync/pages.yaml, Applied, Rejected
#[derive(Debug, Clone, PartialEq)]
pub enum Unreleased {
    Queued(Box<Record>),
    /// docs/spec/sync/push.yaml, Resent
    Refused {
        record: Box<Record>,
        failure: Failure,
    },
    Applied {
        at: Version,
        docs: Box<[DocId]>,
    },
    /// docs/spec/storage/migration.md, Policy
    Cut {
        envelope: Box<[u8]>,
    },
}

/// docs/spec/mutations/admission.yaml, Resend
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Receipt {
    pub ids: Vec<Option<String>>,
    pub schedules: Vec<(u32, String)>,
    pub uploads: Vec<(u32, String)>,
    pub revisions: Vec<(u32, String)>,
    pub stamp: Option<u64>,
    pub reminted: Vec<Reminted>,
    /// docs/spec/mutations/revisions.yaml, Unwritten
    pub gone: Vec<(String, String)>,
}

/// docs/spec/mutations/admission.yaml, Reminted
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reminted {
    pub field: String,
    pub rows: Vec<(Vec<String>, Vec<u8>)>,
}

/// docs/spec/mutations/settlement.yaml, Outcomes
#[derive(Debug, Clone, PartialEq)]
pub enum WriteOutcome {
    Applied { at: Version, receipt: Receipt },
    Heard(Failure),
    Refused(Failure),
}

/// docs/spec/sync/push.yaml, Sent
#[derive(Debug, Default)]
pub struct Facts {
    pub reads: Vec<(String, String)>,
    pub shown: Vec<(String, String)>,
    pub frames: Vec<crate::room::Pushed>,
}

/// docs/spec/mutations/settlement.yaml, Atomic
#[derive(Debug, Default)]
pub struct Settled {
    pub changed: Changed,
    pub released: Released,
    /// docs/spec/sync/link.yaml, Ticked
    pub landed: Vec<(String, String)>,
    pub revision: Option<String>,
    /// docs/spec/mutations/revisions.yaml, Archive
    pub kept: Vec<RetainedRevision>,
    /// docs/spec/sync/peers.yaml, Released
    pub framed: Vec<(String, Vec<u32>)>,
    /// docs/spec/fields/log.yaml, Flipped
    pub flipped: Vec<RetainedRevision>,
    /// docs/spec/fields/merge.yaml, Assigned
    pub refused: Vec<Rejection>,
    /// docs/spec/fields/merge.yaml, Assigned
    pub unkeyed: Vec<(String, i64)>,
}

/// docs/spec/storage/layout.md, `PendingKeys`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Uncommitted {
    /// docs/spec/storage/outbox.md, Parked
    Parked { laid: Waited },
    /// docs/spec/mutations/online.yaml, Offline
    Forwarded { barrier: i64, witness: Witness },
}
