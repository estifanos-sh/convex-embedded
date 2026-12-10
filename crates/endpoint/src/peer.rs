//! A peer link's handshake, from its dial or accept until it opens or ends: one state union and
//! one total step, the port of `lean/Embedded/Peer.lean`, whose theorems prove it. The endpoint
//! holds a link's state through its handshake (docs/spec/sync/peers.yaml, Gated, Dialed) and gives
//! its open and its end; the scopes take an opened link (Room). An event a state does not take
//! changes nothing and does nothing.

use crate::{Ended, Key, Refusal};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Dialed,
    Accepted,
}

/// What the handshake proved as it completed, in the order the endpoint decides
/// (docs/spec/sync/peers.yaml, Gated, Dialed).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Connected {
    /// No key, or another than the one dialed.
    Unproven,
    /// The short offer: another schema.
    Short,
    Proven(Key),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Connected(Connected),
    /// The dialer's handshake is confirmed.
    Confirmed,
    /// The link ended, and the endpoint gave its end.
    Ended(Ended),
}

// docs/spec/sync/peers.yaml, Connection
#[derive(Debug, PartialEq, Eq)]
pub enum State<L> {
    Handshake {
        dialed: Option<Key>,
        kept: L,
    },
    /// A dialer on the short offer, refused once its handshake is confirmed.
    Withheld {
        dialed: Key,
        kept: L,
    },
    /// The endpoint opened it.
    Opened {
        side: Side,
        peer: Key,
        kept: L,
    },
    /// Its end given.
    Ended,
    /// An acceptor's link refused before it opened, which gives no end.
    Dropped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    /// The link closes under the refusal's code.
    Refuse(Refusal),
    /// The endpoint gives the link's open, with the key its handshake proved.
    Open(Key),
    /// The endpoint gives the link's end.
    Ended(Ended),
    /// The refusal's reason, reported until a link opens.
    Report(Refusal),
    /// The dial of the link's key is over: its key may be dialed again.
    Undial,
}

/// The most effects a step gives.
const CAP: usize = 4;

/// A step's effects, in order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Effects([Option<Effect>; CAP]);

impl Effects {
    fn of<const N: usize>(effects: [Effect; N]) -> Self {
        const { assert!(N <= CAP, "a step's effects fit its array") };
        Self::filled(&effects, None, &[])
    }

    /// A link's end, its refusal reported, then `rest`.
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

/// What a link's end gives: a dialer's end always, and with it the end of its dial, an acceptor's
/// none before it opened (docs/spec/sync/peers.yaml, Gated, Dialed).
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
