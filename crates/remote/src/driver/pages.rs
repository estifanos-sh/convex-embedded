//! docs/spec/sync/remote.yaml, Stepped

/// docs/spec/sync/pages.yaml, Watch, Owed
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
    Rows(Part),
}

/// docs/spec/sync/pages.yaml, Watch, Applied
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seen {
    /// docs/spec/sync/remote.yaml, Stepped
    Off,
    /// docs/spec/sync/remote.yaml, Stepped
    Taken,
    /// docs/spec/sync/remote.yaml, Stepped
    Fenced,
    /// docs/spec/sync/remote.yaml, Stepped
    Opened,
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
    Fetched,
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
        Self::filled(&effects)
    }

    #[inline(never)]
    fn filled(effects: &[Effect]) -> Self {
        let mut out = [None; CAP];
        for (slot, effect) in out.iter_mut().zip(effects) {
            *slot = Some(*effect);
        }
        Self(out)
    }

    pub fn iter(&self) -> impl Iterator<Item = Effect> + '_ {
        self.0.iter().flatten().copied()
    }
}

impl Read {
    /// docs/spec/sync/pages.yaml, Watch, Owed
    #[must_use]
    pub const fn answer(self) -> Answer {
        match self {
            Self::Pieces | Self::Owed | Self::Moved => Answer::Split,
            Self::Refused => Answer::Refused,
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
            (Self::Fetched, Event::Take(answer, names)) => taken(answer, names),
            (Self::Fetched, Event::Desync) => (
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
                | Self::Fetched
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
        Seen::Off => (State::Rewatch, Effects::of([Effect::Rewatch])),
        Seen::Taken => (State::Watched, Effects::default()),
        Seen::Fenced => (State::Fenced, Effects::of([Effect::Fence])),
        Seen::Opened => (State::Reopened, Effects::of([Effect::Reopen])),
        Seen::Names => (State::Fetched, Effects::default()),
    }
}

/// docs/spec/sync/pages.yaml, Watch, Owed; docs/spec/queries/watches.yaml, `StoreRefused`
fn taken(answer: Answer, names: Names) -> (State, Effects) {
    match (answer, names) {
        (Answer::Split, _) => (
            State::Rerun,
            Effects::of([Effect::Unfollow, Effect::Took, Effect::Lapse, Effect::Rerun]),
        ),
        (Answer::Refused, Names::Held) => (
            State::Watched,
            Effects::of([
                Effect::Unrefuse,
                Effect::Report,
                Effect::Held,
                Effect::Settle,
            ]),
        ),
        (Answer::Refused, Names::Refused | Names::Refusal | Names::Other) => (
            State::Staged,
            Effects::of([Effect::Unrefuse, Effect::Take(Kept::Asked)]),
        ),
        (Answer::Rows(_), Names::Refused) => (
            State::Watched,
            Effects::of([Effect::Took, Effect::Stands, Effect::Settle]),
        ),
        (Answer::Rows(_), Names::Refusal) => (
            State::Rerun,
            Effects::of([
                Effect::Unrefuse,
                Effect::Unfollow,
                Effect::Lapse,
                Effect::Rerun,
                Effect::Settle,
            ]),
        ),
        (Answer::Rows(_), Names::Held) => {
            (State::Watched, Effects::of([Effect::Held, Effect::Settle]))
        }
        (Answer::Rows(part), Names::Other) => {
            (State::Staged, Effects::of([Effect::Take(part.kept())]))
        }
    }
}
