//! A record's outcome, from the moment it is sent until it is applied, refused typed and kept, or
//! replayed: one state union and one total step, the device's port of `lean/Embedded/Outcome.lean`
//! (the deployment's is `packages/embedded/src/component/outcome.ts`), held to it by
//! `node packages/embedded/bench/run.ts --race trace --domain outcome`.
//!
//! The device takes the answer (`Deliver`), the entry a record goes as (`Send`) and its call's
//! untyped failure (`Fail`); the deployment's admission and run (`Admit`, `Ran`) and the store's
//! replay and rotation are the model's, held here so the trace replays the whole machine. An
//! event a state does not take changes nothing and does nothing.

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
}

/// What a receipt holds as a settled record's outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Receipt {
    Applied(Verdict),
    Rejected,
    LimitExceeded,
}

/// Where a record's counter stands against its replica's admission row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Position {
    Retired,
    Other,
    Receipted(Receipt),
    Next,
    Past,
}

/// What the deployment admits a record on: whether its push is under its replica's identity, it
/// follows a record of its call answered past it, it mints below its replica's clock, or its frames
/// went at or below its row's low (docs/spec/fields/conflicts.yaml, Front).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "the model's admission facts, each independent of the others"
)]
pub struct Admit {
    pub bound: bool,
    pub after: bool,
    pub position: Position,
    pub behind: bool,
    pub stale: bool,
}

/// What the deployment's run of an admitted record did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ran {
    Wrote(Verdict),
    Threw { fits: bool },
    Limit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Send {
        over: bool,
    },
    Admit(Admit),
    Ran(Ran),
    /// `gap`: the record stands at its call's front and the answer's `readyThrough` is more than
    /// one below its counter; `asked`: the call asked its answer.
    Deliver {
        gap: bool,
        asked: bool,
    },
    Lose,
    Fail {
        alone: bool,
    },
    Close {
        alone: bool,
    },
    Replay,
    Rotate,
}

/// What a record goes as (docs/spec/sync/push.yaml, Stub, Untyped).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Entry {
    #[default]
    Pushed,
    Stub,
    Oversize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wire {
    Sent,
    Running,
    Answered(Answer),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Queued,
    Stub,
    Wire(Entry, Wire),
    Applied(Verdict),
    Refused(RejectionCode),
    Forgotten,
    Ended,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    Admitted,
    Receipt,
    Apply(Verdict),
    /// Kept as a `rejected` revision with its code (docs/spec/mutations/revisions.yaml, Archive).
    Archive(RejectionCode),
    /// docs/spec/fields/conflicts.yaml, Front
    Register,
    /// The replica is reclaimed through the answer's `readyThrough` (docs/spec/sync/reclaim.yaml,
    /// Settled).
    Reclaim,
    Reclock,
    Resend,
    Unbind,
    /// docs/spec/mutations/admission.yaml, Asked
    Unask,
    /// docs/spec/sync/reset.md, Forgotten
    Forget,
    Stubbed,
    Oversize,
    Push,
    Halve,
    End,
    Replayed,
    Renamed,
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

    #[must_use]
    pub fn contains(&self, effect: Effect) -> bool {
        self.0.contains(&Some(effect))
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
            Self::Threw { fits: true } => Answer::Refused(RejectionCode::Rejected),
            Self::Threw { fits: false } | Self::Limit => Answer::Refused(LIMIT),
        }
    }
}

const LIMIT: RejectionCode = RejectionCode::Inadmissible(storage::Refusal::LimitExceeded);

impl State {
    /// What a record standing as `self` goes as, `over` when it passes its call's room: as itself
    /// from a state that sends none.
    #[must_use]
    pub fn sends(self, over: bool) -> Entry {
        match self.step(Event::Send { over }).0 {
            Self::Wire(entry, _) => entry,
            Self::Queued
            | Self::Stub
            | Self::Applied(_)
            | Self::Refused(_)
            | Self::Forgotten
            | Self::Ended => Entry::Pushed,
        }
    }

    #[must_use]
    pub fn step(self, event: Event) -> (Self, Effects) {
        match (self, event) {
            (Self::Queued, Event::Send { over: true }) => (
                Self::Wire(Entry::Oversize, Wire::Sent),
                Effects::one(Effect::Oversize),
            ),
            (Self::Queued, Event::Send { over: false }) => (
                Self::Wire(Entry::Pushed, Wire::Sent),
                Effects::one(Effect::Push),
            ),
            (Self::Stub, Event::Send { .. }) => (
                Self::Wire(Entry::Stub, Wire::Sent),
                Effects::one(Effect::Stubbed),
            ),
            (Self::Wire(entry, Wire::Sent), Event::Admit(admit)) => admitted(entry, admit),
            (Self::Wire(entry, Wire::Running), Event::Ran(ran)) => (
                Self::Wire(entry, Wire::Answered(ran.answer())),
                Effects::one(Effect::Receipt),
            ),
            (Self::Wire(_, Wire::Answered(answer)), Event::Deliver { gap, asked }) => {
                delivered(answer, gap, asked)
            }
            (Self::Wire(entry, Wire::Answered(_)), Event::Lose) => {
                (Self::Wire(entry, Wire::Sent), Effects::default())
            }
            (Self::Wire(Entry::Stub, _), Event::Fail { .. }) => {
                (Self::Ended, Effects::one(Effect::End))
            }
            (Self::Wire(Entry::Pushed | Entry::Oversize, _), Event::Fail { alone: true }) => {
                (Self::Stub, Effects::one(Effect::Stubbed))
            }
            (
                Self::Wire(Entry::Pushed | Entry::Oversize, _),
                Event::Fail { alone: false } | Event::Close { alone: false },
            ) => (Self::Queued, Effects::one(Effect::Halve)),
            (Self::Wire(Entry::Stub, _), Event::Close { .. }) => (Self::Stub, Effects::default()),
            (Self::Wire(Entry::Pushed | Entry::Oversize, _), Event::Close { alone: true }) => {
                (Self::Queued, Effects::default())
            }
            (
                Self::Queued | Self::Stub | Self::Wire(..) | Self::Forgotten | Self::Ended,
                Event::Replay,
            ) => (Self::Queued, Effects::one(Effect::Replayed)),
            (Self::Queued | Self::Stub | Self::Ended, Event::Rotate) => {
                (Self::Queued, Effects::one(Effect::Renamed))
            }
            (
                Self::Queued
                | Self::Stub
                | Self::Wire(..)
                | Self::Applied(_)
                | Self::Refused(_)
                | Self::Forgotten
                | Self::Ended,
                Event::Send { .. }
                | Event::Admit(_)
                | Event::Ran(_)
                | Event::Deliver { .. }
                | Event::Lose
                | Event::Fail { .. }
                | Event::Close { .. }
                | Event::Replay
                | Event::Rotate,
            ) => (self, Effects::default()),
        }
    }
}

/// docs/spec/mutations/admission.yaml, Bound, Counter, Clock, Resend; docs/spec/sync/reclaim.yaml,
/// Settled; docs/spec/fields/conflicts.yaml, Front; docs/spec/sync/push.yaml, Stub, Untyped.
fn admitted(entry: Entry, admit: Admit) -> (State, Effects) {
    let answered = |answer| State::Wire(entry, Wire::Answered(answer));
    let none = Effects::default();
    match (admit.bound, admit.after, admit.position) {
        (false, _, _) => (answered(Answer::Unbound), none),
        (true, true, _) | (true, false, Position::Past) => (answered(Answer::OutOfOrder), none),
        (true, false, Position::Retired) => (answered(Answer::Acked), none),
        (true, false, Position::Other) => {
            (answered(Answer::Refused(RejectionCode::Reclaimed)), none)
        }
        (true, false, Position::Receipted(receipt)) => (answered(receipt.answer()), none),
        (true, false, Position::Next) => match (admit.behind, admit.stale, entry) {
            (true, _, _) => (answered(Answer::Clock), none),
            (false, true, _) => (answered(Answer::Refused(RejectionCode::Reclaimed)), none),
            (false, false, Entry::Pushed) => (
                State::Wire(entry, Wire::Running),
                Effects::one(Effect::Admitted),
            ),
            (false, false, Entry::Stub) => (
                answered(Answer::Refused(RejectionCode::Rejected)),
                Effects::one(Effect::Receipt),
            ),
            (false, false, Entry::Oversize) => (
                answered(Answer::Refused(LIMIT)),
                Effects::one(Effect::Receipt),
            ),
        },
    }
}

/// docs/spec/sync/push.yaml, Settles; docs/spec/mutations/admission.yaml, Unbound, Asked;
/// docs/spec/sync/reset.md, Forgotten; docs/spec/sync/reclaim.yaml, Reclaimed.
fn delivered(answer: Answer, gap: bool, asked: bool) -> (State, Effects) {
    match (answer, asked) {
        (Answer::Applied(verdict), true) => (
            State::Applied(verdict),
            Effects::one(Effect::Apply(verdict)),
        ),
        (Answer::Applied(verdict), false) => (
            State::Applied(verdict),
            Effects::two(Effect::Register, Effect::Apply(verdict)),
        ),
        (Answer::Refused(RejectionCode::Reclaimed) | Answer::Acked, _) => (
            State::Refused(RejectionCode::Reclaimed),
            Effects::two(Effect::Archive(RejectionCode::Reclaimed), Effect::Reclaim),
        ),
        (Answer::Refused(code), true) => {
            (State::Refused(code), Effects::one(Effect::Archive(code)))
        }
        (Answer::Refused(code), false) => (
            State::Refused(code),
            Effects::two(Effect::Register, Effect::Archive(code)),
        ),
        (Answer::OutOfOrder | Answer::Clock | Answer::Unbound, true) => {
            (State::Queued, Effects::one(Effect::Unask))
        }
        (Answer::OutOfOrder, false) if gap => (State::Forgotten, Effects::one(Effect::Forget)),
        (Answer::OutOfOrder, false) => (State::Queued, Effects::one(Effect::Resend)),
        (Answer::Clock, false) => (State::Queued, Effects::one(Effect::Reclock)),
        (Answer::Unbound, false) => (State::Queued, Effects::one(Effect::Unbind)),
    }
}
