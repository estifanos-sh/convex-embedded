//! The session the store stands in while any of its handles is open (docs/spec/sync/peers.yaml,
//! Members, Link, Return): the link machine over the store's session, the endpoint's links it
//! runs over, the dials in flight, and this member's records the machine holds back from the
//! deployment until it releases them. Every move is an input's: a link's event, a queuing commit,
//! the deployment's verdict, the lane rising or falling.

use std::collections::{BTreeMap, BTreeSet};

use binding::CoreEffect;
use remote::link::{Effect, Links, Refusal};
use storage::{EmbeddedStore, Member, StorageError};

use crate::outbox::Outbox;

pub(crate) struct Session {
    links: Links,
    key: [u8; 32],
    me: u32,
    /// Each link the endpoint holds open, its peer's key and whether this end dialed it.
    linked: BTreeMap<u32, ([u8; 32], bool)>,
    /// The peers of `linked`, so a dial asks whether one is linked at its key's cost.
    peers: BTreeSet<[u8; 32]>,
    /// The keys a dial is in flight for.
    dialing: BTreeSet<[u8; 32]>,
    /// This member's records the machine holds and has not released to the deployment.
    held: BTreeSet<u64>,
    /// The counter of each of this member's records the machine took, by mutation id, until the
    /// deployment decides it.
    ids: BTreeMap<String, u64>,
    /// The last queued push the machine was offered, by commit sequence and mutation id.
    cursor: Option<(i64, String)>,
    lane: bool,
    /// The rows placement or a verdict wrote since the core last took them.
    placed: Vec<(String, String)>,
    /// Another member's records the machine asked this end to push, which it does not carry.
    pub(crate) uncarried: u64,
    /// The reason of the latest link refused, cleared when a link opens.
    pub(crate) refused: Option<&'static str>,
}

impl Session {
    /// The link machine of the member `key`, whose author index the directory assigned is `me`,
    /// over the store's session, which frames under `me` already.
    pub(crate) fn open(
        store: &EmbeddedStore,
        key: [u8; 32],
        me: u32,
        lane: bool,
    ) -> Result<Self, StorageError> {
        Ok(Self {
            links: Links::open(store, me, key, lane)?,
            key,
            me,
            linked: BTreeMap::new(),
            peers: BTreeSet::new(),
            dialing: BTreeSet::new(),
            held: BTreeSet::new(),
            ids: BTreeMap::new(),
            cursor: None,
            lane,
            placed: Vec::new(),
            uncarried: 0,
            refused: None,
        })
    }

    /// The member this session opened as: its key and author index.
    pub(crate) const fn member(&self) -> ([u8; 32], u32) {
        (self.key, self.me)
    }

    /// The endpoint's links close.
    pub(crate) fn close(self, outbox: &mut Outbox) {
        for link in self.linked.keys() {
            outbox.effect(&CoreEffect::Unlink {
                link: *link,
                refusal: None,
            });
        }
    }

    /// The member links whose handshake completed.
    pub(crate) fn links(&self) -> u32 {
        u32::try_from(self.linked.len()).unwrap_or(u32::MAX)
    }

    /// The record counter no record of this member's at or past may be pushed: the record of the
    /// oldest frame the machine holds unreleased, one below the frame's counter.
    pub(crate) fn below(&self) -> Option<u64> {
        self.held.first().map(|first| first.saturating_sub(1))
    }

    /// The rows placement wrote since this was last asked, which the watches reading them run
    /// again over (docs/spec/sync/peers.yaml, Held), the machine's effects since its last input
    /// drained first.
    pub(crate) fn placed(&mut self, outbox: &mut Outbox) -> Vec<(String, String)> {
        self.drain(outbox);
        std::mem::take(&mut self.placed)
    }

    /// docs/spec/sync/peers.yaml, Dialed: dials each of `wanted` this end holds no link and no
    /// dial to, at its book addresses, and through the relay when its home relay is this
    /// endpoint's.
    pub(crate) fn dial(
        &mut self,
        store: &EmbeddedStore,
        wanted: &BTreeMap<[u8; 32], Member>,
        relay: Option<&str>,
        outbox: &mut Outbox,
    ) -> Result<(), StorageError> {
        for (key, Member { relay: home, .. }) in wanted {
            if self.dialing.contains(key) || self.peers.contains(key) {
                continue;
            }
            let addresses = store.book().read(key)?;
            let relayed = relay.is_some() && home.as_deref() == relay;
            if addresses.is_empty() && !relayed {
                continue;
            }
            self.dialing.insert(*key);
            outbox.effect(&CoreEffect::Dial {
                key: key.to_vec(),
                addresses: storage::Addresses::encode(&addresses),
                relay: relayed,
            });
        }
        Ok(())
    }

    /// A dial of `key` ended: it made a link, whose handshake `linked` reports, or none.
    pub(crate) fn dialed(&mut self, key: &[u8; 32], link: Option<u32>) {
        if link.is_none() {
            self.dialing.remove(key);
        }
    }

    /// docs/spec/sync/peers.yaml, Members: a link to `peer` opened with its key proven; `member`
    /// is whether the session wants it. Of two links to one member, the one the greater key
    /// dialed closes, which both ends compute alike.
    pub(crate) fn linked(
        &mut self,
        store: &EmbeddedStore,
        link: u32,
        peer: [u8; 32],
        dialed: bool,
        member: bool,
        outbox: &mut Outbox,
    ) -> Result<(), StorageError> {
        self.dialing.remove(&peer);
        let greater = |dialed: bool| {
            if dialed {
                self.key > peer
            } else {
                peer > self.key
            }
        };
        if let Some((&other, &(_, other_dialed))) =
            self.linked.iter().find(|(_, (held, _))| *held == peer)
        {
            if greater(dialed) || !greater(other_dialed) {
                outbox.effect(&CoreEffect::Unlink {
                    link,
                    refusal: None,
                });
                return Ok(());
            }
            self.linked.remove(&other);
            self.peers.remove(&peer);
            outbox.effect(&CoreEffect::Unlink {
                link: other,
                refusal: None,
            });
            self.links.ended(store, other)?;
        }
        if member {
            self.linked.insert(link, (peer, dialed));
            self.peers.insert(peer);
            self.refused = None;
        }
        self.links.opened(store, link, peer, member)?;
        self.drain(outbox);
        Ok(())
    }

    pub(crate) fn received(
        &mut self,
        store: &EmbeddedStore,
        link: u32,
        bytes: &[u8],
        outbox: &mut Outbox,
    ) -> Result<(), StorageError> {
        self.links.received(store, link, bytes)?;
        self.drain(outbox);
        Ok(())
    }

    pub(crate) fn writable(
        &mut self,
        store: &EmbeddedStore,
        link: u32,
        outbox: &mut Outbox,
    ) -> Result<(), StorageError> {
        self.links.writable(store, link)?;
        self.drain(outbox);
        Ok(())
    }

    /// A link ended, `ended` the endpoint's name for why: a refusal's is its reason.
    pub(crate) fn unlinked(
        &mut self,
        store: &EmbeddedStore,
        link: u32,
        ended: &str,
        outbox: &mut Outbox,
    ) -> Result<(), StorageError> {
        if let Some(reason) = refusal(ended) {
            self.refused = Some(reason);
        }
        if let Some((peer, _)) = self.linked.remove(&link) {
            self.peers.remove(&peer);
            self.links.ended(store, link)?;
        }
        self.drain(outbox);
        Ok(())
    }

    /// The lane to the deployment rose or fell.
    pub(crate) fn lane(&mut self, up: bool, outbox: &mut Outbox) {
        if up != self.lane {
            self.lane = up;
            self.links.lane(up);
            self.drain(outbox);
        }
    }

    /// docs/spec/sync/peers.yaml, Stamp: offers the machine each push queued since it was last
    /// offered one; a push queued before the session opened carries no frame, and the machine
    /// takes none of it. Answers whether it took one, a frame to send.
    pub(crate) fn queued(
        &mut self,
        store: &EmbeddedStore,
        outbox: &mut Outbox,
    ) -> Result<bool, StorageError> {
        let queue = store.remote().envelope();
        // A record leaves the queue once the deployment decided it, so every frame below the
        // front's is decided: the machine's own floor, which a record framed after earlier ones
        // the session never framed needs to be next.
        if let Some(front) = queue.after(None)? {
            self.links.admitted(self.me, front.push.counter);
        }
        let mut took = false;
        while let Some(queued) =
            queue.after(self.cursor.as_ref().map(|(seq, id)| (*seq, id.as_str())))?
        {
            let push = queued.push;
            self.cursor = Some((push.commit_seq, push.mutation_id.clone()));
            let counter = push.counter + 1;
            let id = push.mutation_id.clone();
            self.links.queued(store, counter, push)?;
            if self.links.held(self.me, counter).is_some() {
                self.held.insert(counter);
                self.ids.insert(id, counter);
                took = true;
            }
        }
        self.links.answered(store)?;
        self.drain(outbox);
        Ok(took)
    }

    /// The deployment decided this member's record `mutation_id`: its verdict goes to the
    /// session, with the hosted id its run gave each row it inserted. Its effects wait for
    /// [`Session::placed`], so the verdicts one answer brings tell each link their admissions once.
    pub(crate) fn settled(
        &mut self,
        store: &EmbeddedStore,
        mutation_id: &str,
        rejected: bool,
        inserts: &[(String, String, String)],
    ) -> Result<(), StorageError> {
        let Some(counter) = self.ids.remove(mutation_id) else {
            return Ok(());
        };
        self.held.remove(&counter);
        self.links
            .settled(store, counter, rejected, inserts.to_vec())
    }

    /// The machine's effects, in order: bytes and closes for the endpoint, this member's records
    /// released to the deployment, and the rows placement wrote.
    fn drain(&mut self, outbox: &mut Outbox) {
        for effect in self.links.effects() {
            match effect {
                Effect::Send { link, bytes } => {
                    outbox.effect(&CoreEffect::Transmit { link, bytes });
                }
                Effect::Refuse { link, refusal } => outbox.effect(&CoreEffect::Unlink {
                    link,
                    refusal: Some(reason(refusal).to_owned()),
                }),
                Effect::Close { link } => outbox.effect(&CoreEffect::Unlink {
                    link,
                    refusal: None,
                }),
                Effect::Push { author, counter } if author == self.me => {
                    self.held.remove(&counter);
                }
                Effect::Push { .. } => self.uncarried += 1,
                Effect::Held { rows } => self.placed.extend(rows),
            }
        }
    }
}

const fn reason(refusal: Refusal) -> &'static str {
    match refusal {
        Refusal::Identity => "identity",
        Refusal::Limit => "limit",
    }
}

/// The `EMBEDDED_PEER_REFUSED` reason an endpoint's name for a link's end is, when it is one.
fn refusal(ended: &str) -> Option<&'static str> {
    ["contract", "schema", "identity", "limit"]
        .into_iter()
        .find(|reason| *reason == ended)
}
