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
    /// docs/spec/mutations/admission.yaml, Unbound
    Unbound,
    /// docs/spec/sync/reclaim.yaml, Taken
    Taken,
    /// docs/spec/fields/log.yaml, Hold
    Held,
}

/// docs/spec/mutations/settlement.yaml, Outcomes
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    Rejected,
    LimitExceeded,
}

impl Refusal {
    #[must_use]
    pub const fn code(self) -> RejectionCode {
        match self {
            Self::Rejected => RejectionCode::Rejected,
            Self::LimitExceeded => LIMIT,
        }
    }
}

/// docs/spec/sync/remote.yaml, Stepped
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Receipt {
    Applied(Verdict),
    Rejected,
    LimitExceeded,
}

/// docs/spec/mutations/admission.yaml, Bound, Counter, Clock, Resend; docs/spec/sync/reclaim.yaml, Settled, Taken, Sealed
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Admit {
    /// docs/spec/sync/remote.yaml, Stepped
    Unbound,
    /// docs/spec/sync/remote.yaml, Stepped
    After,
    /// docs/spec/sync/remote.yaml, Stepped
    Retired,
    /// docs/spec/sync/remote.yaml, Stepped
    Other,
    /// docs/spec/sync/remote.yaml, Stepped
    Taken,
    Receipted(Receipt),
    /// docs/spec/sync/remote.yaml, Stepped
    Past,
    /// docs/spec/sync/remote.yaml, Stepped
    Behind,
    /// docs/spec/sync/remote.yaml, Stepped
    Sealed,
    Next,
}

/// docs/spec/mutations/settlement.yaml, Oversized
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ran {
    Wrote(Verdict),
    Threw,
    Oversized,
    Limit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// docs/spec/sync/remote.yaml, Stepped
    Send,
    /// docs/spec/mutations/admission.yaml, Asked
    Ask,
    /// docs/spec/sync/push.yaml, Stub
    Past,
    Admit(Admit),
    Ran(Ran),
    /// docs/spec/fields/log.yaml, Hold
    Hold,
    /// docs/spec/fields/log.yaml, Owed
    Pass,
    /// docs/spec/sync/remote.yaml, Stepped
    Deliver {
        gap: bool,
    },
    Lose,
    Fail {
        alone: bool,
    },
    /// docs/spec/sync/push.yaml, Refused
    Refused(Refusal),
    Close {
        alone: bool,
    },
    Replay,
    Rotate,
}

/// docs/spec/sync/push.yaml, Stub, Untyped, Refused; docs/spec/mutations/admission.yaml, Asked
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Entry {
    #[default]
    Pushed,
    Asked,
    Stub(Refusal),
    Oversize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wire {
    Sent,
    Live,
    Answered(Answer),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Queued,
    Stub(Refusal),
    Wire(Entry, Wire),
    Applied(Verdict),
    Refused(RejectionCode),
    Forgotten,
    Ended,
    /// docs/spec/sync/remote.yaml, Stepped
    Parked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    /// docs/spec/sync/remote.yaml, Stepped
    Answer(Answer),
    /// docs/spec/sync/push.yaml, Lost
    Receipted,
    /// docs/spec/sync/remote.yaml, Stepped
    Clocked,
    Admitted,
    /// docs/spec/sync/remote.yaml, Stepped
    Refuse(RejectionCode),
    Receipt,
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
    Asks,
    Oversize,
    Push,
    Halve,
    End,
    Replayed,
    Renamed,
    /// docs/spec/sync/remote.yaml, Stepped
    Owe,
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

impl Receipt {
    const fn answer(self) -> Answer {
        match self {
            Self::Applied(verdict) => Answer::Applied(verdict),
            Self::Rejected => Answer::Refused(RejectionCode::Rejected),
            Self::LimitExceeded => Answer::Refused(LIMIT),
        }
    }
}

impl Ran {
    /// docs/spec/mutations/admission.yaml, Verdict; docs/spec/mutations/settlement.yaml, Oversized
    const fn answer(self) -> Answer {
        match self {
            Self::Wrote(verdict) => Answer::Applied(verdict),
            Self::Threw => Answer::Refused(RejectionCode::Rejected),
            Self::Oversized | Self::Limit => Answer::Refused(LIMIT),
        }
    }
}

const LIMIT: RejectionCode = RejectionCode::Inadmissible(storage::Refusal::LimitExceeded);

impl State {
    /// docs/spec/sync/remote.yaml, Stepped
    #[must_use]
    pub const fn entry(self) -> Option<Entry> {
        match self {
            Self::Wire(entry, _) => Some(entry),
            Self::Queued
            | Self::Stub(_)
            | Self::Applied(_)
            | Self::Refused(_)
            | Self::Forgotten
            | Self::Ended
            | Self::Parked => None,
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
            (Self::Wire(Entry::Pushed, Wire::Sent), Event::Past) => (
                Self::Wire(Entry::Oversize, Wire::Sent),
                Effects::one(Effect::Oversize),
            ),
            (Self::Wire(entry, Wire::Sent), Event::Admit(admit)) => admitted(entry, admit),
            (Self::Wire(entry, Wire::Live), Event::Ran(ran)) => (
                Self::Wire(entry, Wire::Answered(ran.answer())),
                Effects::one(Effect::Receipt),
            ),
            (Self::Wire(entry, Wire::Live), Event::Hold) => (
                Self::Wire(entry, Wire::Answered(Answer::Held)),
                Effects::one(Effect::Answer(Answer::Held)),
            ),
            (Self::Wire(entry, Wire::Answered(answer)), Event::Deliver { gap }) => {
                delivered(entry, answer, gap)
            }
            (Self::Wire(entry, Wire::Answered(_)), Event::Lose) => {
                (Self::Wire(entry, Wire::Sent), Effects::default())
            }
            (Self::Wire(Entry::Stub(_), _), Event::Fail { .. } | Event::Refused(_)) => {
                (Self::Ended, Effects::one(Effect::End))
            }
            (Self::Wire(_, _), Event::Fail { alone: true }) => {
                (Self::Stub(Refusal::Rejected), Effects::one(Effect::Stubbed))
            }
            (Self::Wire(_, _), Event::Refused(refusal)) => {
                (Self::Stub(refusal), Effects::one(Effect::Stubbed))
            }
            (Self::Wire(Entry::Stub(refusal), _), Event::Close { .. }) => {
                (Self::Stub(refusal), Effects::default())
            }
            (Self::Wire(_, _), Event::Fail { alone: false } | Event::Close { alone: false }) => {
                (Self::Queued, Effects::one(Effect::Halve))
            }
            (Self::Wire(_, _), Event::Close { alone: true }) => (Self::Queued, Effects::default()),
            (Self::Parked, Event::Pass) => (Self::Queued, Effects::one(Effect::Resend)),
            (
                Self::Queued
                | Self::Stub(_)
                | Self::Wire(..)
                | Self::Forgotten
                | Self::Ended
                | Self::Parked,
                Event::Replay,
            ) => (Self::Queued, Effects::one(Effect::Replayed)),
            (Self::Queued | Self::Stub(_) | Self::Ended | Self::Parked, Event::Rotate) => {
                (Self::Queued, Effects::one(Effect::Renamed))
            }
            (
                Self::Queued
                | Self::Stub(_)
                | Self::Wire(..)
                | Self::Applied(_)
                | Self::Refused(_)
                | Self::Forgotten
                | Self::Ended
                | Self::Parked,
                Event::Send
                | Event::Ask
                | Event::Past
                | Event::Admit(_)
                | Event::Ran(_)
                | Event::Hold
                | Event::Pass
                | Event::Deliver { .. }
                | Event::Lose
                | Event::Fail { .. }
                | Event::Refused(_)
                | Event::Close { .. }
                | Event::Replay
                | Event::Rotate,
            ) => (self, Effects::default()),
        }
    }
}

/// docs/spec/mutations/admission.yaml, Bound, Counter, Clock, Resend, Asked; docs/spec/sync/reclaim.yaml, Settled, Sealed; docs/spec/sync/push.yaml, Stub, Untyped, Refused
fn admitted(entry: Entry, admit: Admit) -> (State, Effects) {
    let told = |answer| {
        (
            State::Wire(entry, Wire::Answered(answer)),
            Effects::one(Effect::Answer(answer)),
        )
    };
    let refused = |code| {
        (
            State::Wire(entry, Wire::Answered(Answer::Refused(code))),
            Effects::one(Effect::Refuse(code)),
        )
    };
    match (entry, admit) {
        (_, Admit::Unbound) => told(Answer::Unbound),
        (_, Admit::After | Admit::Past)
        | (Entry::Asked, Admit::Behind | Admit::Sealed | Admit::Next) => told(Answer::OutOfOrder),
        (_, Admit::Retired) => told(Answer::Acked),
        (_, Admit::Other | Admit::Sealed) => told(Answer::Refused(RejectionCode::Reclaimed)),
        (_, Admit::Taken) => told(Answer::Taken),
        (_, Admit::Receipted(receipt)) => (
            State::Wire(entry, Wire::Answered(receipt.answer())),
            Effects::one(Effect::Receipted),
        ),
        (_, Admit::Behind) => (
            State::Wire(entry, Wire::Answered(Answer::Clock)),
            Effects::one(Effect::Clocked),
        ),
        (Entry::Pushed, Admit::Next) => (
            State::Wire(entry, Wire::Live),
            Effects::one(Effect::Admitted),
        ),
        (Entry::Stub(refusal), Admit::Next) => refused(refusal.code()),
        (Entry::Oversize, Admit::Next) => refused(LIMIT),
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
        (Entry::Asked, Answer::OutOfOrder | Answer::Clock | Answer::Unbound, _) => {
            (State::Queued, Effects::two(Effect::Unask, Effect::Resend))
        }
        (_, Answer::OutOfOrder, true) => (State::Forgotten, Effects::one(Effect::Forget)),
        (_, Answer::OutOfOrder, false) => (State::Queued, Effects::one(Effect::Resend)),
        (_, Answer::Clock, _) => (State::Queued, Effects::two(Effect::Reclock, Effect::Resend)),
        (_, Answer::Unbound, _) => (State::Queued, Effects::two(Effect::Unbind, Effect::Resend)),
        (_, Answer::Taken, _) => (State::Queued, Effects::two(Effect::Remint, Effect::Resend)),
        (_, Answer::Held, _) => (State::Parked, Effects::one(Effect::Owe)),
    }
}
