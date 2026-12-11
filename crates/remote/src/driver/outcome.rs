//! A record's outcome, from the moment it is sent until it is applied, refused typed and kept, or
//! replayed: one state union and one total step, the device's port of `lean/Embedded/Outcome.lean`
//! (the deployment's is `packages/embedded/src/component/outcome.ts`), held to it by
//! `node packages/embedded/bench/run.ts --race trace --domain outcome`.
//!
//! The device takes the entry a record goes as (`Send`, `Ask`, `Past`), the answer (`Deliver`), and
//! its call's failure or close (`Fail`, `Refused`, `Close`); the deployment's admission and run
//! (`Admit`, `Ran`) and the store's replay and rotation are the model's, held here so the trace
//! replays the whole machine. A caller performs the effects a step returns and decides nothing
//! the step decided. An event a state does not take changes nothing and does nothing.

use crate::push::RejectionCode;

/// How an applied record's run wrote its collaborative fields (docs/spec/fields/merge.yaml, Head).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Merge,
    Head,
    None,
}

/// How the deployment answered one record (docs/spec/mutations/admission.yaml, Verdict).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Applied(Verdict),
    Refused(RejectionCode),
    /// A counter the device acknowledged, whose receipt the deployment has retired.
    Acked,
    /// A counter past the next the deployment admits: the device sends again from
    /// `ready_through + 1`.
    OutOfOrder,
    /// A record minting below its replica's clock: authored again from `clock`.
    Clock,
    /// docs/spec/mutations/admission.yaml, Unbound
    Unbound,
    /// Its counter holds another record, of another seed (docs/spec/sync/reclaim.yaml, Taken).
    Taken,
    /// Its row's backlog does not fold in a fresh call: it waits unsent, and every record after
    /// it, until the row's settle passes the answer's bound (docs/spec/fields/log.yaml, Hold).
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

/// What a receipt holds as a settled record's outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Receipt {
    Applied(Verdict),
    Rejected,
    LimitExceeded,
}

/// What the deployment admits a record on, one variant for each case its facts decide, in their
/// order (docs/spec/mutations/admission.yaml, Bound, Counter, Clock, Resend;
/// docs/spec/sync/reclaim.yaml, Settled, Taken, Sealed).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Admit {
    /// Its push is under another identity than its replica's.
    Unbound,
    /// A record of its call before it was answered past it.
    After,
    /// Its counter is at or below the replica's `acked`, its receipt retired.
    Retired,
    /// Its receipt holds another claim of its seed.
    Other,
    /// Its receipt holds another record's seed.
    Taken,
    Receipted(Receipt),
    /// Past the next counter.
    Past,
    /// At the next counter, minting below its replica's clock.
    Behind,
    /// At the next counter or past it, its writer sealed.
    Sealed,
    Next,
}

/// What the deployment's run of an admitted record did: wrote, threw with data that fits its
/// receipt, threw with data that does not (docs/spec/mutations/settlement.yaml, Oversized), or
/// crossed a limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ran {
    Wrote(Verdict),
    Threw,
    Oversized,
    Limit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// The push lane takes the record into a call whole, or as its stub.
    Send,
    /// docs/spec/mutations/admission.yaml, Asked
    Ask,
    /// The record alone passes its call's argument bound (docs/spec/sync/push.yaml, Stub).
    Past,
    Admit(Admit),
    Ran(Ran),
    /// The deployment's trial of its rows' hold did not hold them, refused none of its own, and
    /// their backlog is smaller than its last `held` answer's: answered unrun, its counter
    /// unspent (docs/spec/fields/log.yaml, Hold).
    Hold,
    /// Its row's owed key is answered (docs/spec/fields/log.yaml, Owed).
    Pass,
    /// `gap`: the record stands at its call's front and the answer's `readyThrough` is more than
    /// one below its counter.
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

/// What a record goes as (docs/spec/sync/push.yaml, Stub, Untyped, Refused;
/// docs/spec/mutations/admission.yaml, Asked).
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
    /// Held unsent, and every record after it, on its row's owed key.
    Parked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    /// The deployment answers it unrun.
    Answer(Answer),
    /// The deployment answers it from its receipt (docs/spec/sync/push.yaml, Lost).
    Receipted,
    /// The deployment answers it `clock`, with its replica's clock.
    Clocked,
    Admitted,
    /// The deployment refuses it unrun, spending its counter and writing its receipt.
    Refuse(RejectionCode),
    Receipt,
    Apply(Verdict),
    /// Kept as a `rejected` revision with its code (docs/spec/mutations/revisions.yaml, Archive).
    Archive(RejectionCode),
    /// The replica is reclaimed through the answer's `readyThrough` (docs/spec/sync/reclaim.yaml,
    /// Settled).
    Reclaim,
    /// The replica rotates, fenced, before the record goes again, it and every later one moved to
    /// the fresh writer (docs/spec/sync/reclaim.yaml, Taken).
    Remint,
    Reclock,
    /// It goes again, and every record after it in its call.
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
    /// It and every record after it wait unsent, its row's key added to the owed watch.
    Owe,
}

/// A step's effects: at most two, in order.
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
    /// What a record on the wire went as.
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

/// docs/spec/mutations/admission.yaml, Bound, Counter, Clock, Resend, Asked;
/// docs/spec/sync/reclaim.yaml, Settled, Sealed; docs/spec/sync/push.yaml, Stub, Untyped, Refused: an ask runs nothing and is answered past the counters
/// admitted; a stub is refused unrun with its code, spending its counter.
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

/// docs/spec/sync/push.yaml, Settles; docs/spec/mutations/admission.yaml, Unbound, Asked;
/// docs/spec/sync/reset.md, Forgotten; docs/spec/sync/reclaim.yaml, Reclaimed, Taken: an asked
/// record registers nothing, an answer that does not admit it pushes it whole from then on, and a
/// record the deployment did not settle goes again with every later one (`Resend`), under a fresh
/// writer where its counter holds another record (`Remint`).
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
