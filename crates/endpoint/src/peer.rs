//! A peer link's life, from its dial or accept until it ends: one state union and one total step,
//! the port of `lean/Embedded/Peer.lean`, whose theorems prove it.
//!
//! The endpoint holds a link's state through its handshake (docs/spec/sync/peers.yaml, Gated,
//! Dialed) and gives its open and its end; the core's session holds it from the open, taking the
//! link (Members), the far end's `hello` (Chain), what the link machine refuses of the stream
//! (Signed), the account log's removals, a second link to the member and its own close. Each
//! holder performs the effects that are its own and decides nothing the step decided. An event a
//! state does not take changes nothing and does nothing.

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
    /// A resumed dial's early bytes discarded.
    Discarded,
    /// A resumed dial's early stream discarded with nothing written to it, the key proven.
    Rewound(Key),
    Proven(Key),
}

/// What the core's session makes of an opened link, in the order it decides
/// (docs/spec/sync/peers.yaml, Members).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Admit {
    /// No session stands for it, or another link to its member stands that this one yields to.
    Spare,
    /// Its key is no member's.
    Stranger,
    /// Its member is one the account log removed.
    Exiled,
    Member,
}

/// What a far end's `hello` names against this end (docs/spec/sync/peers.yaml, Chain).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hello {
    /// An author's chain this end holds otherwise.
    Forked,
    Held,
}

/// What the link machine refuses of a stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// docs/spec/sync/peers.yaml, Signed
    Forged,
    /// A message past the bound, or a frame stamped past 2^53 - 1 (docs/spec/sync/peers.yaml,
    /// Bounded).
    Oversize,
    /// Bytes that do not decode under the wire contract the handshake offered
    /// (docs/spec/sync/peers.yaml, Bounded).
    Garbled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Connected(Connected),
    /// The dialer's handshake is confirmed.
    Confirmed,
    Admit(Admit),
    Hello(Hello),
    Fault(Fault),
    /// The account log removed the link's device.
    Removed,
    /// Another link to its member opened, and this one yields to it.
    Supersede,
    /// The session closes.
    Shut,
    /// The link ended, and the endpoint gave its end.
    Ended(Ended),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Handshake(Side),
    /// A dialer on the short offer, refused once its handshake is confirmed.
    Withheld,
    /// The endpoint opened it; the core's session has not taken it.
    Opened(Side),
    /// This end closed or refused it before the session counted it, or no longer counts it.
    Refused,
    /// A member's, counted, its `hello` sent.
    Linked,
    /// The far end's `hello` held.
    Greeted,
    /// Counted, and this end refused or closed it.
    Departed,
    /// Its session closed.
    Orphan,
    /// Its end given.
    Ended,
    /// An acceptor's link refused before it opened, which gives no end.
    Dropped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    /// The link closes under the refusal's code.
    Refuse(Refusal),
    /// The link closes lost.
    Lose,
    /// The dialer's early stream is opened again.
    Rewind,
    /// The endpoint gives the link's open, with the key its handshake proved.
    Open(Key),
    /// The endpoint gives the link's end.
    Ended(Ended),
    /// The session reports the refusal's reason until a link opens.
    Report(Refusal),
    Close,
    /// The session counts the link among its member links, which clears its reported refusal.
    Count,
    Uncount,
    /// The link machine takes the link: `hello` and what follows it.
    Hello,
    /// The far end's `hello` is held: the verdicts and undecided records go to it.
    Replay,
    /// The link machine lets go of the link: its waiting frames keep waiting, the records handed
    /// over it come back, and its close is noted (docs/spec/sync/peers.yaml, Link, Carried).
    Part,
    /// The session's dial of the link's key is over: its key may be dialed again.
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

impl Fault {
    const fn effect(self) -> Effect {
        match self {
            Self::Forged => Effect::Refuse(Refusal::Identity),
            Self::Oversize => Effect::Refuse(Refusal::Limit),
            Self::Garbled => Effect::Refuse(Refusal::Contract),
        }
    }
}

impl State {
    #[must_use]
    pub fn step(self, event: Event) -> (Self, Effects) {
        match (self, event) {
            (Self::Handshake(side), Event::Connected(connected)) => handshake(side, connected),
            (Self::Handshake(side), Event::Ended(ended)) => gone(side, ended),
            (Self::Withheld, Event::Confirmed) => (
                Self::Ended,
                Effects::of([
                    Effect::Refuse(Refusal::Schema),
                    Effect::Ended(Ended::Refused(Refusal::Schema)),
                    Effect::Report(Refusal::Schema),
                    Effect::Undial,
                ]),
            ),
            (Self::Withheld, Event::Ended(ended)) => gone(Side::Dialed, ended),
            (Self::Opened(_), Event::Admit(admit)) => admitted(admit),
            (Self::Opened(_) | Self::Refused, Event::Ended(ended)) => {
                (Self::Ended, Effects::ended(ended, []))
            }
            (Self::Linked | Self::Greeted, Event::Hello(Hello::Held)) => {
                (Self::Greeted, Effects::of([Effect::Replay]))
            }
            (Self::Linked | Self::Greeted, Event::Hello(Hello::Forked) | Event::Removed) => (
                Self::Departed,
                Effects::of([Effect::Refuse(Refusal::Identity), Effect::Part]),
            ),
            (Self::Linked | Self::Greeted, Event::Fault(fault)) => {
                (Self::Departed, Effects::of([fault.effect(), Effect::Part]))
            }
            (Self::Linked | Self::Greeted, Event::Supersede) => (
                Self::Refused,
                Effects::of([Effect::Uncount, Effect::Close, Effect::Part]),
            ),
            (Self::Departed, Event::Supersede) => {
                (Self::Refused, Effects::of([Effect::Uncount, Effect::Close]))
            }
            (Self::Linked | Self::Greeted | Self::Departed, Event::Shut) => {
                (Self::Orphan, Effects::of([Effect::Close]))
            }
            (Self::Refused, Event::Shut) => (Self::Orphan, Effects::default()),
            (Self::Linked | Self::Greeted, Event::Ended(ended)) => (
                Self::Ended,
                Effects::ended(ended, [Effect::Uncount, Effect::Part]),
            ),
            (Self::Departed, Event::Ended(ended)) => {
                (Self::Ended, Effects::ended(ended, [Effect::Uncount]))
            }
            (Self::Orphan, Event::Ended(ended)) => {
                (Self::Ended, Effects::of([Effect::Ended(ended)]))
            }
            (
                Self::Handshake(_)
                | Self::Withheld
                | Self::Opened(_)
                | Self::Refused
                | Self::Linked
                | Self::Greeted
                | Self::Departed
                | Self::Orphan
                | Self::Ended
                | Self::Dropped,
                Event::Connected(_)
                | Event::Confirmed
                | Event::Admit(_)
                | Event::Hello(_)
                | Event::Fault(_)
                | Event::Removed
                | Event::Supersede
                | Event::Shut
                | Event::Ended(_),
            ) => (self, Effects::default()),
        }
    }

    /// Whether the core's session counts the link among its member links.
    #[must_use]
    pub const fn counted(self) -> bool {
        matches!(self, Self::Linked | Self::Greeted | Self::Departed)
    }
}

/// What a link's end gives: a dialer's end always, and with it the end of its dial, an acceptor's
/// none before it opened (docs/spec/sync/peers.yaml, Gated, Dialed).
fn gone(side: Side, ended: Ended) -> (State, Effects) {
    match side {
        Side::Dialed => (State::Ended, Effects::ended(ended, [Effect::Undial])),
        Side::Accepted => (State::Dropped, Effects::default()),
    }
}

/// docs/spec/sync/peers.yaml, Gated, Dialed
fn handshake(side: Side, connected: Connected) -> (State, Effects) {
    match (side, connected) {
        (Side::Dialed, Connected::Unproven) => (
            State::Ended,
            Effects::of([
                Effect::Refuse(Refusal::Identity),
                Effect::Ended(Ended::Refused(Refusal::Identity)),
                Effect::Report(Refusal::Identity),
                Effect::Undial,
            ]),
        ),
        (Side::Accepted, Connected::Unproven) => (
            State::Dropped,
            Effects::of([Effect::Refuse(Refusal::Identity)]),
        ),
        (Side::Dialed, Connected::Short) => (State::Withheld, Effects::default()),
        (Side::Accepted, Connected::Short) => (
            State::Dropped,
            Effects::of([Effect::Refuse(Refusal::Schema)]),
        ),
        (Side::Dialed, Connected::Discarded) => (
            State::Ended,
            Effects::of([Effect::Lose, Effect::Ended(Ended::Lost), Effect::Undial]),
        ),
        (Side::Accepted, Connected::Discarded) => (State::Dropped, Effects::of([Effect::Lose])),
        (_, Connected::Rewound(key)) => (
            State::Opened(side),
            Effects::of([Effect::Rewind, Effect::Open(key)]),
        ),
        (_, Connected::Proven(key)) => (State::Opened(side), Effects::of([Effect::Open(key)])),
    }
}

/// docs/spec/sync/peers.yaml, Members
fn admitted(admit: Admit) -> (State, Effects) {
    match admit {
        Admit::Spare => (State::Refused, Effects::of([Effect::Close])),
        Admit::Stranger => (
            State::Refused,
            Effects::of([Effect::Refuse(Refusal::Identity)]),
        ),
        Admit::Exiled => (
            State::Departed,
            Effects::of([Effect::Count, Effect::Refuse(Refusal::Identity)]),
        ),
        Admit::Member => (State::Linked, Effects::of([Effect::Count, Effect::Hello])),
    }
}
