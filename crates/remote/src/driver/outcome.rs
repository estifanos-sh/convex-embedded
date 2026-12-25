//! docs/spec/sync/remote.yaml, Stepped

use crate::push::RejectionCode;

/// docs/spec/fields/merge.yaml, Head
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Merge,
    Head,
    None,
}

/// docs/spec/mutations/admission.yaml, Verdict
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Applied(Verdict),
    Refused(RejectionCode),
    /// docs/spec/sync/remote.yaml, Stepped
    Acked,
    /// docs/spec/sync/remote.yaml, Stepped
    OutOfOrder,
    /// docs/spec/sync/remote.yaml, Stepped
    Clock,
    /// docs/spec/sync/push.yaml, Refused
    Failed(Refusal),
    /// docs/spec/mutations/admission.yaml, Unbound
    Unbound,
    /// docs/spec/sync/reclaim.yaml, Taken
    Taken,
    /// docs/spec/fields/log.yaml, Prepared
    Stale,
    /// docs/spec/sync/keys.yaml, Resealed
    Reseal,
    /// docs/spec/sync/push.yaml, Refused
    Filed,
}

/// docs/spec/mutations/settlement.yaml, Outcomes
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    Rejected,
    LimitExceeded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// docs/spec/sync/remote.yaml, Stepped
    Send,
    /// docs/spec/mutations/admission.yaml, Asked
    Ask,
    /// docs/spec/sync/push.yaml, Refused
    Past,
    /// docs/spec/sync/remote.yaml, Stepped
    Deliver { gap: bool },
    /// docs/spec/sync/push.yaml, Untyped
    Fail,
    /// docs/spec/storage/outbox.md, Reconcile
    Replay,
    /// docs/spec/sync/reclaim.yaml, Rotate
    Rotate,
    /// docs/spec/sync/keys.yaml, Resealed
    Resealed,
}

/// docs/spec/sync/push.yaml, Refused, Untyped; docs/spec/mutations/admission.yaml, Asked
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Entry {
    #[default]
    Pushed,
    Asked,
    Stub(Refusal),
    Unfiled(Refusal),
    Oversize,
    /// docs/spec/fields/log.yaml, Hold
    Prepared,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wire {
    Sent,
    Answered(Answer),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Queued,
    Stub(Refusal),
    /// docs/spec/sync/push.yaml, Refused
    Unfiled(Refusal),
    Wire(Entry, Wire),
    Applied(Verdict),
    Refused(RejectionCode),
    Forgotten,
    Ended,
    /// docs/spec/sync/push.yaml, Resent
    Prepared,
    /// docs/spec/sync/keys.yaml, Resealed
    Unloaded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    Apply(Verdict),
    /// docs/spec/mutations/revisions.yaml, Archive
    Archive(RejectionCode),
    /// docs/spec/sync/reclaim.yaml, Settled
    Reclaim,
    /// docs/spec/sync/reclaim.yaml, Taken
    Remint,
    Reclock,
    /// docs/spec/sync/remote.yaml, Stepped
    Resend,
    Unbind,
    /// docs/spec/mutations/admission.yaml, Asked
    Unask,
    /// docs/spec/sync/reset.md, Forgotten
    Forget,
    Stubbed,
    File,
    Asks,
    Oversize,
    /// docs/spec/sync/push.yaml, Resent
    Prepare,
    /// docs/spec/fields/log.yaml, Hold
    Prepares,
    /// docs/spec/sync/push.yaml, Refused
    Reask,
    Push,
    End,
    Replayed,
    Renamed,
    /// docs/spec/sync/keys.yaml, Resealed
    Reseal,
}

/// docs/spec/sync/remote.yaml, Stepped
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Effects([Option<Effect>; 2]);

impl Effects {
    const fn one(effect: Effect) -> Self {
        Self([Some(effect), None])
    }

    const fn two(first: Effect, second: Effect) -> Self {
        Self([Some(first), Some(second)])
    }

    pub fn iter(&self) -> impl Iterator<Item = Effect> + '_ {
        self.0.iter().flatten().copied()
    }
}

impl State {
    /// docs/spec/sync/remote.yaml, Stepped
    #[must_use]
    pub const fn entry(self) -> Option<Entry> {
        match self {
            Self::Wire(entry, _) => Some(entry),
            Self::Queued
            | Self::Stub(_)
            | Self::Unfiled(_)
            | Self::Applied(_)
            | Self::Refused(_)
            | Self::Forgotten
            | Self::Ended
            | Self::Prepared
            | Self::Unloaded => None,
        }
    }

    #[must_use]
    pub fn step(self, event: Event) -> (Self, Effects) {
        match (self, event) {
            (Self::Queued, Event::Send) => (
                Self::Wire(Entry::Pushed, Wire::Sent),
                Effects::one(Effect::Push),
            ),
            (Self::Queued, Event::Ask) => (
                Self::Wire(Entry::Asked, Wire::Sent),
                Effects::one(Effect::Asks),
            ),
            (Self::Stub(refusal), Event::Send | Event::Ask) => (
                Self::Wire(Entry::Stub(refusal), Wire::Sent),
                Effects::one(Effect::Stubbed),
            ),
            (Self::Unfiled(refusal), Event::Send | Event::Ask) => (
                Self::Wire(Entry::Unfiled(refusal), Wire::Sent),
                Effects::one(Effect::File),
            ),
            (Self::Prepared, Event::Send | Event::Ask) => (
                Self::Wire(Entry::Prepared, Wire::Sent),
                Effects::one(Effect::Prepares),
            ),
            (Self::Wire(Entry::Pushed, Wire::Sent), Event::Past) => (
                Self::Wire(Entry::Oversize, Wire::Sent),
                Effects::one(Effect::Oversize),
            ),
            (Self::Wire(entry, Wire::Answered(answer)), Event::Deliver { gap }) => {
                delivered(entry, answer, gap)
            }
            (Self::Wire(Entry::Stub(_), _), Event::Fail) => {
                (Self::Ended, Effects::one(Effect::End))
            }
            (Self::Wire(Entry::Unfiled(refusal), _), Event::Fail) => {
                (Self::Stub(refusal), Effects::one(Effect::Stubbed))
            }
            (Self::Wire(_, _), Event::Fail) => {
                (Self::Stub(Refusal::Rejected), Effects::one(Effect::Stubbed))
            }
            (Self::Unloaded, Event::Resealed) => (Self::Queued, Effects::one(Effect::Resend)),
            (
                Self::Queued
                | Self::Stub(_)
                | Self::Unfiled(_)
                | Self::Wire(..)
                | Self::Forgotten
                | Self::Ended
                | Self::Prepared
                | Self::Unloaded,
                Event::Replay,
            ) => (Self::Queued, Effects::one(Effect::Replayed)),
            (
                Self::Queued
                | Self::Stub(_)
                | Self::Unfiled(_)
                | Self::Ended
                | Self::Prepared
                | Self::Unloaded,
                Event::Rotate,
            ) => (Self::Queued, Effects::one(Effect::Renamed)),
            (
                Self::Queued
                | Self::Stub(_)
                | Self::Unfiled(_)
                | Self::Wire(..)
                | Self::Applied(_)
                | Self::Refused(_)
                | Self::Forgotten
                | Self::Ended
                | Self::Prepared
                | Self::Unloaded,
                Event::Send
                | Event::Ask
                | Event::Past
                | Event::Deliver { .. }
                | Event::Fail
                | Event::Replay
                | Event::Rotate
                | Event::Resealed,
            ) => (self, Effects::default()),
        }
    }
}

/// docs/spec/sync/push.yaml, Settles; docs/spec/mutations/admission.yaml, Unbound, Asked; docs/spec/sync/reset.md, Forgotten; docs/spec/sync/reclaim.yaml, Reclaimed, Taken
const fn delivered(entry: Entry, answer: Answer, gap: bool) -> (State, Effects) {
    const RECLAIMED: RejectionCode = RejectionCode::Reclaimed;
    match (entry, answer, gap) {
        (_, Answer::Applied(verdict), _) => (
            State::Applied(verdict),
            Effects::one(Effect::Apply(verdict)),
        ),
        (_, Answer::Refused(RECLAIMED) | Answer::Acked, _) => (
            State::Refused(RECLAIMED),
            Effects::two(Effect::Archive(RECLAIMED), Effect::Reclaim),
        ),
        (_, Answer::Refused(code), _) => {
            (State::Refused(code), Effects::one(Effect::Archive(code)))
        }
        // docs/spec/sync/push.yaml, Refused
        (_, Answer::Failed(refusal), _) => (State::Unfiled(refusal), Effects::one(Effect::File)),
        // docs/spec/sync/push.yaml, Refused
        (_, Answer::Filed, _) => (State::Queued, Effects::two(Effect::Reask, Effect::Resend)),
        (Entry::Asked, Answer::OutOfOrder | Answer::Clock | Answer::Unbound, _) => {
            (State::Queued, Effects::two(Effect::Unask, Effect::Resend))
        }
        (_, Answer::OutOfOrder, true) => (State::Forgotten, Effects::one(Effect::Forget)),
        (_, Answer::OutOfOrder, false) => (State::Queued, Effects::one(Effect::Resend)),
        (_, Answer::Clock, _) => (State::Queued, Effects::two(Effect::Reclock, Effect::Resend)),
        (_, Answer::Unbound, _) => (State::Queued, Effects::two(Effect::Unbind, Effect::Resend)),
        (_, Answer::Taken, _) => (State::Queued, Effects::two(Effect::Remint, Effect::Resend)),
        (_, Answer::Stale, _) => (State::Prepared, Effects::one(Effect::Prepare)),
        (_, Answer::Reseal, _) => (State::Unloaded, Effects::one(Effect::Reseal)),
    }
}
