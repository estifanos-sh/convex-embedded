//! docs/spec/sync/peers.yaml, Gated, Dialed

use crate::{Ended, Key, Refusal};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Dialed,
    Accepted,
}

/// docs/spec/sync/peers.yaml, Gated, Dialed
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Connected {
    Unproven,
    Short,
    Proven(Key),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Connected(Connected),
    Confirmed,
    Ended(Ended),
}

// docs/spec/sync/peers.yaml, Connection
#[derive(Debug, PartialEq, Eq)]
pub enum State<L> {
    Handshake { dialed: Option<Key>, kept: L },
    Withheld { dialed: Key, kept: L },
    Opened { side: Side, peer: Key, kept: L },
    Ended,
    Dropped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    Refuse(Refusal),
    Open(Key),
    Ended(Ended),
    Report(Refusal),
    Undial,
}

const CAP: usize = 4;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Effects([Option<Effect>; CAP]);

impl Effects {
    fn of<const N: usize>(effects: [Effect; N]) -> Self {
        const { assert!(N <= CAP, "a step's effects fit its array") };
        Self::filled(&effects, None, &[])
    }

    fn ended<const N: usize>(ended: Ended, rest: [Effect; N]) -> Self {
        const { assert!(N + 2 <= CAP, "a step's effects fit its array") };
        let report = match ended {
            Ended::Refused(refusal) => Some(Effect::Report(refusal)),
            Ended::Closed | Ended::Idle | Ended::Lost => None,
        };
        Self::filled(&[Effect::Ended(ended)], report, &rest)
    }

    #[inline(never)]
    fn filled(first: &[Effect], middle: Option<Effect>, rest: &[Effect]) -> Self {
        let mut out = [None; CAP];
        let all = first
            .iter()
            .copied()
            .chain(middle)
            .chain(rest.iter().copied());
        for (slot, effect) in out.iter_mut().zip(all) {
            *slot = Some(effect);
        }
        Self(out)
    }

    pub fn iter(&self) -> impl Iterator<Item = Effect> + '_ {
        self.0.iter().flatten().copied()
    }
}

impl<L> State<L> {
    #[must_use]
    pub fn step(self, event: Event) -> (Self, Effects) {
        match (self, event) {
            (Self::Handshake { dialed, kept, .. }, Event::Connected(connected)) => {
                handshake(dialed, kept, connected)
            }
            (Self::Handshake { dialed, .. }, Event::Ended(ended)) => gone(dialed.is_some(), ended),
            (Self::Withheld { .. }, Event::Confirmed) => (
                Self::Ended,
                Effects::of([
                    Effect::Refuse(Refusal::Schema),
                    Effect::Ended(Ended::Refused(Refusal::Schema)),
                    Effect::Report(Refusal::Schema),
                    Effect::Undial,
                ]),
            ),
            (Self::Withheld { .. }, Event::Ended(ended)) => gone(true, ended),
            (Self::Opened { .. }, Event::Ended(ended)) => (Self::Ended, Effects::ended(ended, [])),
            (
                state @ (Self::Handshake { .. }
                | Self::Withheld { .. }
                | Self::Opened { .. }
                | Self::Ended
                | Self::Dropped),
                Event::Connected(_) | Event::Confirmed | Event::Ended(_),
            ) => (state, Effects::default()),
        }
    }
}

/// docs/spec/sync/peers.yaml, Gated, Dialed
fn gone<L>(dialed: bool, ended: Ended) -> (State<L>, Effects) {
    if dialed {
        (State::Ended, Effects::ended(ended, [Effect::Undial]))
    } else {
        (State::Dropped, Effects::default())
    }
}

/// docs/spec/sync/peers.yaml, Gated, Dialed
fn handshake<L>(dialed: Option<Key>, kept: L, connected: Connected) -> (State<L>, Effects) {
    let side = if dialed.is_some() {
        Side::Dialed
    } else {
        Side::Accepted
    };
    match (dialed, connected) {
        (Some(_), Connected::Unproven) => (
            State::Ended,
            Effects::of([
                Effect::Refuse(Refusal::Identity),
                Effect::Ended(Ended::Refused(Refusal::Identity)),
                Effect::Report(Refusal::Identity),
                Effect::Undial,
            ]),
        ),
        (None, Connected::Unproven) => (
            State::Dropped,
            Effects::of([Effect::Refuse(Refusal::Identity)]),
        ),
        (Some(dialed), Connected::Short) => (State::Withheld { dialed, kept }, Effects::default()),
        (None, Connected::Short) => (
            State::Dropped,
            Effects::of([Effect::Refuse(Refusal::Schema)]),
        ),
        (_, Connected::Proven(peer)) => (
            State::Opened { side, peer, kept },
            Effects::of([Effect::Open(peer)]),
        ),
    }
}
