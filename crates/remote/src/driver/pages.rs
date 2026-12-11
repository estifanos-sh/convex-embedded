//! docs/spec/sync/remote.yaml, Stepped

/// docs/spec/sync/pages.yaml, Watch, Owed, Known
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Read {
    /// docs/spec/sync/remote.yaml, Stepped
    Pieces,
    Refused,
    /// docs/spec/sync/remote.yaml, Stepped
    Owed,
    /// docs/spec/sync/remote.yaml, Stepped
    Moved,
    /// docs/spec/sync/remote.yaml, Stepped
    Same,
    /// docs/spec/sync/remote.yaml, Stepped
    Rows,
    /// docs/spec/sync/remote.yaml, Stepped
    Whole,
}

/// docs/spec/sync/remote.yaml, Stepped
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Stands,
    Whole,
}

/// docs/spec/sync/pages.yaml, Watch
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Split,
    Refused,
    Holds,
    Rows(Part),
}

/// docs/spec/sync/pages.yaml, Watch, Applied
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seen {
    /// docs/spec/sync/remote.yaml, Stepped
    Off,
    /// docs/spec/sync/remote.yaml, Stepped
    Drifted,
    /// docs/spec/sync/remote.yaml, Stepped
    Taken,
    /// docs/spec/sync/remote.yaml, Stepped
    Fenced,
    /// docs/spec/sync/remote.yaml, Stepped
    Opened,
    /// docs/spec/sync/remote.yaml, Stepped
    Drifts,
    Names,
}

/// docs/spec/sync/remote.yaml, Stepped
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rel {
    Drifts,
    Names,
}

/// docs/spec/queries/watches.yaml, `StoreRefused`; docs/spec/sync/pages.yaml, Owed, Watch
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Names {
    /// docs/spec/sync/remote.yaml, Stepped
    Refused,
    /// docs/spec/sync/remote.yaml, Stepped
    Refusal,
    /// docs/spec/sync/remote.yaml, Stepped
    Held,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Read(Read),
    See(Seen),
    Take(Answer, Names),
    /// docs/spec/sync/remote.yaml, Stepped
    Desync,
    /// docs/spec/sync/remote.yaml, Stepped
    Reach,
    /// docs/spec/sync/remote.yaml, Stepped
    Watch,
    /// docs/spec/sync/remote.yaml, Stepped
    Lands,
    Ran,
    Land,
    /// docs/spec/sync/pages.yaml, Untaken
    Untake,
    /// docs/spec/sync/remote.yaml, Stepped
    Discard,
    /// docs/spec/queries/watches.yaml, `StoreRefused`
    Refuse,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Watched,
    Answered,
    Fetched(Rel),
    Fenced,
    Rewatch,
    Reopened,
    Rerun,
    Desynced,
    /// docs/spec/sync/pages.yaml, Untaken
    Staged,
}

/// docs/spec/sync/remote.yaml, Stepped
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kept {
    Stood,
    Asked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    /// docs/spec/sync/remote.yaml, Stepped
    Answer(Answer),
    Rewatch,
    /// docs/spec/sync/pages.yaml, Applied
    Fence,
    Reopen,
    /// docs/spec/sync/remote.yaml, Stepped
    Unrefuse,
    /// docs/spec/fields/feeds.yaml, Tail
    Unfollow,
    Took,
    /// docs/spec/queries/pagination.yaml, Complete
    Lapse,
    Rerun,
    Desync,
    /// docs/spec/sync/remote.yaml, Stepped
    Held,
    /// docs/spec/sync/remote.yaml, Stepped
    Stands,
    /// docs/spec/sync/pages.yaml, Owed
    Report,
    /// docs/spec/sync/remote.yaml, Stepped
    Drift,
    Settle,
    Take(Kept),
    Watch,
    Stage,
    Stood,
    Rehold,
    Discard,
    Refusal,
}

/// docs/spec/sync/remote.yaml, Stepped
const CAP: usize = 5;

/// docs/spec/sync/remote.yaml, Stepped
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Effects([Option<Effect>; CAP]);

impl Effects {
    fn of<const N: usize>(effects: [Effect; N]) -> Self {
        const { assert!(N <= CAP, "a step's effects fit its array") };
        Self::filled(&effects, &[])
    }

    fn joined<const N: usize, const M: usize>(first: [Effect; N], rest: [Effect; M]) -> Self {
        const { assert!(N + M <= CAP, "a step's effects fit its array") };
        Self::filled(&first, &rest)
    }

    #[inline(never)]
    fn filled(first: &[Effect], rest: &[Effect]) -> Self {
        let mut out = [None; CAP];
        for (slot, effect) in out.iter_mut().zip(first.iter().chain(rest)) {
            *slot = Some(*effect);
        }
        Self(out)
    }

    pub fn iter(&self) -> impl Iterator<Item = Effect> + '_ {
        self.0.iter().flatten().copied()
    }
}

impl Read {
    /// docs/spec/sync/pages.yaml, Watch, Owed, Known
    #[must_use]
    pub const fn answer(self) -> Answer {
        match self {
            Self::Pieces | Self::Owed | Self::Moved => Answer::Split,
            Self::Refused => Answer::Refused,
            Self::Same => Answer::Holds,
            Self::Rows => Answer::Rows(Part::Stands),
            Self::Whole => Answer::Rows(Part::Whole),
        }
    }
}

impl Part {
    const fn kept(self) -> Kept {
        match self {
            Self::Stands => Kept::Stood,
            Self::Whole => Kept::Asked,
        }
    }
}

impl State {
    #[must_use]
    pub fn step(self, event: Event) -> (Self, Effects) {
        match (self, event) {
            (Self::Watched, Event::Read(read)) => {
                (Self::Answered, Effects::of([Effect::Answer(read.answer())]))
            }
            (Self::Answered, Event::See(seen)) => seen_as(seen),
            (Self::Fetched(rel), Event::Take(answer, names)) => taken(rel, answer, names),
            (Self::Fetched(Rel::Drifts), Event::Desync) => {
                (Self::Rewatch, Effects::of([Effect::Rewatch]))
            }
            (Self::Fetched(Rel::Names), Event::Desync) => (
                Self::Desynced,
                Effects::of([
                    Effect::Unfollow,
                    Effect::Took,
                    Effect::Lapse,
                    Effect::Desync,
                ]),
            ),
            (Self::Fenced, Event::Reach) => (Self::Answered, Effects::default()),
            (Self::Rewatch | Self::Reopened, Event::Watch) => {
                (Self::Watched, Effects::of([Effect::Watch]))
            }
            (Self::Reopened, Event::Lands) | (Self::Rerun, Event::Ran) => {
                (Self::Staged, Effects::of([Effect::Stage]))
            }
            (Self::Staged, Event::Land) => (Self::Watched, Effects::of([Effect::Stood])),
            (Self::Staged, Event::Untake) => (
                Self::Rerun,
                Effects::of([Effect::Rehold, Effect::Lapse, Effect::Rerun]),
            ),
            (Self::Staged | Self::Desynced, Event::Discard) => {
                (Self::Rerun, Effects::of([Effect::Discard]))
            }
            (Self::Staged | Self::Desynced, Event::Refuse) => {
                (Self::Watched, Effects::of([Effect::Refusal]))
            }
            (
                Self::Watched
                | Self::Answered
                | Self::Fetched(_)
                | Self::Fenced
                | Self::Rewatch
                | Self::Reopened
                | Self::Rerun
                | Self::Desynced
                | Self::Staged,
                Event::Read(_)
                | Event::See(_)
                | Event::Take(..)
                | Event::Desync
                | Event::Reach
                | Event::Watch
                | Event::Lands
                | Event::Ran
                | Event::Land
                | Event::Untake
                | Event::Discard
                | Event::Refuse,
            ) => (self, Effects::default()),
        }
    }
}

/// docs/spec/sync/pages.yaml, Watch, Applied
fn seen_as(seen: Seen) -> (State, Effects) {
    match seen {
        Seen::Off | Seen::Drifted => (State::Rewatch, Effects::of([Effect::Rewatch])),
        Seen::Taken => (State::Watched, Effects::default()),
        Seen::Fenced => (State::Fenced, Effects::of([Effect::Fence])),
        Seen::Opened => (State::Reopened, Effects::of([Effect::Reopen])),
        Seen::Drifts => (State::Fetched(Rel::Drifts), Effects::default()),
        Seen::Names => (State::Fetched(Rel::Names), Effects::default()),
    }
}

/// docs/spec/sync/pages.yaml, Watch, Owed; docs/spec/queries/watches.yaml, `StoreRefused`
fn taken(rel: Rel, answer: Answer, names: Names) -> (State, Effects) {
    fn held<const N: usize>(rel: Rel, first: [Effect; N]) -> (State, Effects) {
        let effects = match rel {
            Rel::Drifts => Effects::joined(first, [Effect::Drift, Effect::Settle]),
            Rel::Names => Effects::joined(first, [Effect::Settle]),
        };
        (State::Watched, effects)
    }
    match (rel, answer, names) {
        (_, Answer::Split, _) => (
            State::Rerun,
            Effects::of([Effect::Unfollow, Effect::Took, Effect::Lapse, Effect::Rerun]),
        ),
        (Rel::Drifts, Answer::Holds, _) => (State::Rewatch, Effects::of([Effect::Rewatch])),
        (Rel::Names, Answer::Holds, _) => (
            State::Watched,
            Effects::of([Effect::Unrefuse, Effect::Held, Effect::Settle]),
        ),
        (_, Answer::Refused, Names::Held) => {
            held(rel, [Effect::Unrefuse, Effect::Report, Effect::Held])
        }
        (_, Answer::Refused, Names::Refused | Names::Refusal | Names::Other) => (
            State::Staged,
            Effects::of([Effect::Unrefuse, Effect::Take(Kept::Asked)]),
        ),
        (_, Answer::Rows(_), Names::Refused) => (
            State::Watched,
            Effects::of([Effect::Took, Effect::Stands, Effect::Settle]),
        ),
        (_, Answer::Rows(_), Names::Refusal) => (
            State::Rerun,
            Effects::of([
                Effect::Unrefuse,
                Effect::Unfollow,
                Effect::Lapse,
                Effect::Rerun,
                Effect::Settle,
            ]),
        ),
        (_, Answer::Rows(_), Names::Held) => held(rel, [Effect::Held]),
        (_, Answer::Rows(part), Names::Other) => {
            (State::Staged, Effects::of([Effect::Take(part.kept())]))
        }
    }
}
