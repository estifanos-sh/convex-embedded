//! A page's answer, from the moment the deployment builds it until the device has taken it up,
//! held it, or read the page again: one state union and one total step, the device's port of
//! `lean/Embedded/Pages.lean` (the deployment's is `packages/embedded/src/server/pages.ts`), held
//! to it by `node packages/embedded/bench/run.ts --race trace --domain pages`.
//!
//! The device sees its watch's latest answer against the page (`See`), takes up what it fetched
//! (`Take`, `Desync`), and the store lands, untakes or refuses the write; the deployment's read
//! (`Read`) is the model's, held here so the trace replays the whole machine. A caller performs the
//! effects a step returns and decides nothing the step decided. An event a state does not take
//! changes nothing and does nothing.

/// What a `rows` read's run found, in the order the deployment's facts decide
/// (docs/spec/sync/pages.yaml, Watch, Owed, Known).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Read {
    /// Its tiling held other than one read piece.
    Pieces,
    Refused,
    /// The read carried an owed count.
    Owed,
    /// Its run ended past another row than the span's end.
    Moved,
    /// It carries nothing the read does not name.
    Same,
    /// It carries rows, its part standing.
    Rows,
    /// Its part moved.
    Whole,
}

/// A rows answer's part: standing, or carried whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Stands,
    Whole,
}

/// What the deployment answers a page's watch (docs/spec/sync/pages.yaml, Watch).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Split,
    Refused,
    Holds,
    Rows(Part),
}

/// How a page's watch stands to the page when its latest answer is seen, in the order the device
/// decides (docs/spec/sync/pages.yaml, Watch, Applied).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seen {
    /// It names another span, part, owed count or bound.
    Off,
    /// It names other rows, and is the open or its answer is one it took.
    Drifted,
    /// It holds no answer it has not taken.
    Taken,
    /// Its answer came before the newest push the session's results reach.
    Fenced,
    /// It is the open, naming the page.
    Opened,
    /// It names other rows.
    Drifts,
    Names,
}

/// Whether the watch an answer was fetched through names the page's rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rel {
    Drifts,
    Names,
}

/// What a fetched answer names against the page, in the order the device compares
/// (docs/spec/queries/watches.yaml, `StoreRefused`; docs/spec/sync/pages.yaml, Owed, Watch).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Names {
    /// The rows and part the store refused of the page.
    Refused,
    /// Other rows than those, the store having refused the page.
    Refusing,
    /// What the page holds; for a refusal, one the page holds owed.
    Held,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Read(Read),
    See(Seen),
    Take(Answer, Names),
    /// The fetched answer names rows its page's fingerprints cannot read.
    Desync,
    /// The session's results reach the push the page waits on.
    Reach,
    /// The page's watch is subscribed again naming what the page holds.
    Watch,
    /// The open's result lands as its pages' answers.
    Lands,
    Ran,
    Land,
    /// docs/spec/sync/pages.yaml, Untaken
    Untake,
    /// The store refuses the page's write the first time: the page is cleared and read again.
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

/// How a taken answer finds its page: standing, its part and what it says kept, or asked, its
/// answer replacing them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kept {
    Standing,
    Asked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    /// The deployment answers the watch.
    Answer(Answer),
    Rewatch,
    /// The page waits on the push fence (docs/spec/sync/pages.yaml, Applied).
    Fence,
    Reopen,
    /// The page's store refusal is let go of.
    Unrefuse,
    /// Its follows' moves are let go of (docs/spec/fields/feeds.yaml, Tail).
    Unfollow,
    Took,
    /// docs/spec/queries/pagination.yaml, Complete
    Lapse,
    Rerun,
    Desync,
    /// The watch answered what the page holds.
    Held,
    /// The watch answered what the store holds of its refused page.
    Stands,
    /// docs/spec/sync/pages.yaml, Owed
    Report,
    /// The page holds other rows than its watch names: watched again.
    Drift,
    Settle,
    Take(Kept),
    Watch,
    Stage,
    Stood,
    Rehold,
    Discard,
    Refusing,
}

/// The most effects a step gives.
const CAP: usize = 5;

/// A step's effects, in order: each step's are an array whose length is checked against the cap
/// as it compiles, so none is dropped.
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
    /// docs/spec/sync/pages.yaml, Watch, Owed, Known: an owed read, a moved end or other than one
    /// read piece is `split`; nothing to carry is `holds`.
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
            Self::Stands => Kept::Standing,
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
                (Self::Watched, Effects::of([Effect::Refusing]))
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

/// docs/spec/sync/pages.yaml, Watch, Owed; docs/spec/queries/watches.yaml, `StoreRefused`: a split
/// reads the page again; an answer that changes nothing the page holds is held, through a watch
/// naming other rows only when it carries the rows (a bare `holds` waits for the read subscribed
/// again); a refused page's answer naming its refused rows stands, any other reads it again.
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
        (_, Answer::Refused, Names::Refused | Names::Refusing | Names::Other) => (
            State::Staged,
            Effects::of([Effect::Unrefuse, Effect::Take(Kept::Asked)]),
        ),
        (_, Answer::Rows(_), Names::Refused) => (
            State::Watched,
            Effects::of([Effect::Took, Effect::Stands, Effect::Settle]),
        ),
        (_, Answer::Rows(_), Names::Refusing) => (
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
