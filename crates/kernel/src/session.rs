//! The session the store stands in while any of its handles is open (docs/spec/sync/peers.yaml,
//! Members, Link, Return): the link machine over the store's session, the endpoint's links it
//! runs over, the dials in flight, and this member's records the machine holds back from the
//! deployment until it releases them. Every move is an input's: a link's event, a queuing commit,
//! the deployment's verdict, the lane rising or falling.

use std::collections::{BTreeMap, BTreeSet};

use binding::{CoreEffect, PeersFrames, PeersLink, PeersRoute};
use endpoint::peer::{self, Admit, Event, Side, State};
use endpoint::{Ended, Key};
use remote::link::wire::{Records, Tip};
use remote::link::{Effect, Links};
use remote::{CarriedAnswer, Carry};
use storage::{EmbeddedStore, Member, StorageError, Turn};

use crate::outbox::Outbox;

pub(crate) struct Session {
    links: Links,
    key: [u8; 32],
    me: u32,
    /// Each link the endpoint dialed or opened, until it ends.
    lives: BTreeMap<u32, State<()>>,
    /// The peers of the counted links, so a dial asks whether one is linked at its key's cost.
    peers: BTreeSet<[u8; 32]>,
    /// The keys a dial is in flight for.
    dialing: BTreeSet<[u8; 32]>,
    /// This member's records the machine holds and has not released to the deployment.
    held: BTreeSet<Turn>,
    /// The counter of each of this member's records the machine took, by mutation id, until the
    /// deployment decides it.
    ids: BTreeMap<String, Turn>,
    /// The last queued push the machine was offered, by commit sequence and mutation id.
    cursor: Option<(i64, String)>,
    lane: bool,
    /// The rows placement or a verdict wrote since the core last took them.
    placed: Vec<(String, String)>,
    /// docs/spec/sync/pages.yaml, Echo: the rows of other members a link's verdict named the
    /// hosted ids of, `(table, minted)`, for the driver to ask the deployment.
    resolving: Vec<(String, String)>,
    /// Other members' records the machine released to push, for the driver's carried lane.
    carrying: Vec<Carry>,
    /// Those the driver holds and has not answered.
    pushing: BTreeSet<(u32, Turn)>,
    /// The held records placement filed since the driver last took them.
    pending: Vec<storage::PlacedHeld>,
    /// The reason of the latest link refused, cleared when a link opens.
    pub(crate) refused: Option<&'static str>,
    /// docs/spec/sync/peers.yaml, Keyrings: the sealer's keeps this session last told its links
    /// the tips of, each link's tips still to answer, and the key records links brought.
    told: Option<u64>,
    asked: Vec<(u32, Vec<Tip>, bool)>,
    keys: Vec<(u32, Records)>,
}

impl Session {
    /// The link machine of the member whose seed is `seed`, whose author index the directory
    /// assigned is `me`, over the store's session, which frames under `me` already.
    #[inline(never)]
    pub(crate) fn open(
        store: &EmbeddedStore,
        seed: seal::Seed,
        me: u32,
        lane: bool,
    ) -> Result<Self, StorageError> {
        let key = seed.key();
        let mut links = Links::open(store, me, seed, lane)?;
        links.carries();
        Ok(Self {
            links,
            key,
            me,
            lives: BTreeMap::new(),
            peers: BTreeSet::new(),
            dialing: BTreeSet::new(),
            held: BTreeSet::new(),
            ids: BTreeMap::new(),
            cursor: None,
            lane,
            placed: Vec::new(),
            resolving: Vec::new(),
            carrying: Vec::new(),
            pushing: BTreeSet::new(),
            pending: Vec::new(),
            refused: None,
            told: None,
            asked: Vec::new(),
            keys: Vec::new(),
        })
    }

    /// The member this session opened as: its key and author index.
    pub(crate) const fn member(&self) -> ([u8; 32], u32) {
        (self.key, self.me)
    }

    /// The session closes, and the endpoint's links with it.
    #[inline(never)]
    pub(crate) fn close(mut self, outbox: &mut Outbox) {
        let links: Vec<u32> = self.lives.keys().copied().collect();
        for link in links {
            self.lived(link, Event::Shut, outbox);
        }
    }

    /// The member links whose handshake completed.
    pub(crate) fn links(&self) -> u32 {
        let counted = self.lives.values().filter(|state| state.counted());
        u32::try_from(counted.count()).unwrap_or(u32::MAX)
    }

    /// docs/spec/sync/peers.yaml, Observed: each link the endpoint dialed or opened, until it ends.
    pub(crate) fn lives(&self) -> impl Iterator<Item = PeersLink> + '_ {
        self.lives.iter().map(|(link, state)| PeersLink {
            link: *link,
            key: state.peer().map_or_default(|key| key.0.to_vec()),
            dialed: state.dialed(),
            state: stated(state).to_owned(),
        })
    }

    /// docs/spec/sync/peers.yaml, Observed: the link each author's frames come over, from the tree.
    pub(crate) fn routes(&self) -> Vec<PeersRoute> {
        self.links
            .routes()
            .map(|route| PeersRoute {
                author: route.author,
                link: route.link,
                leaving: route.leaving,
                held: i64::try_from(route.held).unwrap_or(i64::MAX),
                heard: i64::try_from(route.held).unwrap_or(i64::MAX),
                room: None,
                member: None,
            })
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Observed: what the link machine counted, the frames waiting on
    /// a barrier, and this member's records held back from the deployment.
    pub(crate) fn frames(&self) -> PeersFrames {
        let counts = &self.links.counts;
        let count = |count: u64| i64::try_from(count).unwrap_or(i64::MAX);
        PeersFrames {
            frames: count(counts.frames),
            frame_bytes: count(counts.frame_bytes),
            duplicates: count(counts.duplicates),
            coalesced: count(counts.coalesced),
            carried: count(counts.carried),
            carried_bytes: count(counts.carried_bytes),
            verdicts: count(counts.verdicts),
            unheld: count(counts.unheld),
            pending: count(counts.pending),
            refused: count(counts.refused),
            forged: count(counts.forged),
            exiled: count(counts.exiled),
            strangers: count(counts.strangers),
            tips: count(counts.tips),
            keys: count(counts.keys),
            waiting: u32::try_from(self.links.waiting()).unwrap_or(u32::MAX),
            held: u32::try_from(self.held.len()).unwrap_or(u32::MAX),
        }
    }

    /// Steps `link`'s life and performs the session's effects: the link closed or refused, counted
    /// or not, its refusal reported; answers its peer and the step's effects, whose link machine
    /// effects the caller performs where the machine has not.
    fn lived(
        &mut self,
        link: u32,
        event: Event,
        outbox: &mut Outbox,
    ) -> Option<([u8; 32], peer::Effects)> {
        let Key(peer) = self.lives.get(&link)?.peer()?;
        let (state, effects) = self.lives.remove(&link)?.step(event);
        if !matches!(state, State::Ended | State::Dropped) {
            self.lives.insert(link, state);
        }
        for effect in effects.iter() {
            match effect {
                peer::Effect::Refuse(refusal) => outbox.effect(&CoreEffect::Unlink {
                    link,
                    refusal: Some(refusal.name().to_owned()),
                }),
                peer::Effect::Close => outbox.effect(&CoreEffect::Unlink {
                    link,
                    refusal: None,
                }),
                peer::Effect::Count => {
                    self.peers.insert(peer);
                    self.refused = None;
                }
                peer::Effect::Uncount => {
                    self.peers.remove(&peer);
                }
                peer::Effect::Report(refusal) => self.refused = Some(refusal.name()),
                peer::Effect::Undial => {
                    self.dialing.remove(&peer);
                }
                peer::Effect::Hello
                | peer::Effect::Replay
                | peer::Effect::Part
                | peer::Effect::Lose
                | peer::Effect::Rewind
                | peer::Effect::Open(_)
                | peer::Effect::Ended(_) => {}
            }
        }
        Some((peer, effects))
    }

    /// Steps `link`'s life, performing the session's effects and the link machine's: it takes
    /// a member's link, and lets go of one that ended or yields.
    fn live(
        &mut self,
        store: &EmbeddedStore,
        link: u32,
        event: Event,
        outbox: &mut Outbox,
    ) -> Result<(), StorageError> {
        let Some((peer, effects)) = self.lived(link, event, outbox) else {
            return Ok(());
        };
        for effect in effects.iter() {
            match effect {
                peer::Effect::Hello => {
                    self.tell(outbox)?;
                    self.links.opened(store, link, peer)?;
                }
                peer::Effect::Part => self.links.ended(store, link)?,
                peer::Effect::Refuse(_)
                | peer::Effect::Close
                | peer::Effect::Count
                | peer::Effect::Uncount
                | peer::Effect::Report(_)
                | peer::Effect::Replay
                | peer::Effect::Lose
                | peer::Effect::Rewind
                | peer::Effect::Open(_)
                | peer::Effect::Undial
                | peer::Effect::Ended(_) => {}
            }
        }
        Ok(())
    }

    /// The record counter no record of this member's at or past may be pushed: the record of the
    /// oldest frame the machine holds unreleased, its frame less the frames the store's earlier
    /// writers took and one (docs/spec/sync/peers.yaml, Stamp).
    pub(crate) fn below(&self, store: &EmbeddedStore) -> Result<Option<u64>, StorageError> {
        let Some(first) = self.held.first() else {
            return Ok(None);
        };
        let start = store.session().first()?;
        Ok(Some(if first.draw == start.draw {
            first.counter.saturating_sub(start.counter)
        } else {
            0
        }))
    }

    /// docs/spec/mutations/admission.yaml, Asked: the record counter below which a neighbour's
    /// push admitted this member's records, whose answers its own push asks from their receipts:
    /// the frame it admitted through, less the frames the store's earlier writers took
    /// (docs/spec/sync/peers.yaml, Stamp).
    pub(crate) fn asked(&self, store: &EmbeddedStore) -> Result<Option<u64>, StorageError> {
        let through = self.links.through(self.me);
        let start = store.session().first()?;
        if through.draw != start.draw {
            return Ok(None);
        }
        let asked = through.counter.saturating_sub(start.counter - 1);
        Ok((asked > 0).then_some(asked))
    }

    /// The rows placement wrote since this was last asked, which the watches reading them run
    /// again over (docs/spec/sync/peers.yaml, Held), the machine's effects since its last input
    /// drained first.
    pub(crate) fn placed(&mut self, outbox: &mut Outbox) -> Vec<(String, String)> {
        self.drain(outbox);
        std::mem::take(&mut self.placed)
    }

    /// docs/spec/sync/pages.yaml, Echo: the rows a link's verdict named since this was last asked.
    pub(crate) fn resolving(&mut self, outbox: &mut Outbox) -> Vec<(String, String)> {
        self.drain(outbox);
        std::mem::take(&mut self.resolving)
    }

    /// docs/spec/sync/peers.yaml, Released: the held records placement filed since this was last
    /// asked, which the driver holds pending on their authors' pushes.
    pub(crate) fn pending(&mut self, outbox: &mut Outbox) -> Vec<storage::PlacedHeld> {
        self.drain(outbox);
        std::mem::take(&mut self.pending)
    }

    /// docs/spec/sync/peers.yaml, Signed: the directory's members, whose keys sign their frames.
    pub(crate) fn listed(&mut self, wanted: &BTreeMap<[u8; 32], Member>) {
        self.links.listed(
            wanted
                .iter()
                .map(|(key, member)| (member.index, *key))
                .collect(),
        );
    }

    /// docs/spec/sync/peers.yaml, Dialed: dials each of `wanted` this end holds no link and no
    /// dial to, at its book addresses, and through the relay when its home relay is this
    /// endpoint's.
    #[inline(never)]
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
        match link {
            Some(link) => {
                self.lives.insert(
                    link,
                    State::Handshake {
                        dialed: Some(Key(*key)),
                        early: false,
                        kept: (),
                    },
                );
            }
            None => {
                self.dialing.remove(key);
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Members: a link to `peer` opened with its key proven; `member`
    /// is whether the session wants it. Of two links to one member, the one the greater key
    /// dialed closes, which both ends compute alike; of two one end dialed, the older closes: an
    /// end dials only a member it holds no link to, so its second dial says the first ended there,
    /// though QUIC's idle deadline may not yet have passed at this end.
    pub(crate) fn linked(
        &mut self,
        store: &EmbeddedStore,
        link: u32,
        peer: [u8; 32],
        dialed: bool,
        member: bool,
        outbox: &mut Outbox,
    ) -> Result<(), StorageError> {
        if dialed {
            self.dialing.remove(&peer);
        }
        let greater = |dialed: bool| {
            if dialed {
                self.key > peer
            } else {
                peer > self.key
            }
        };
        let twin = self
            .lives
            .iter()
            .find(|(_, state)| state.peer() == Some(Key(peer)) && state.counted())
            .map(|(other, state)| (*other, dialed != state.dialed() && greater(dialed)));
        let side = if dialed { Side::Dialed } else { Side::Accepted };
        self.lives.insert(
            link,
            State::Opened {
                side,
                peer: Key(peer),
                kept: (),
            },
        );
        let admit = match (twin, member, self.links.exiles(&peer)) {
            (Some((_, true)), _, _) => Admit::Spare,
            (Some((other, false)), ..) => {
                self.live(store, other, Event::Supersede, outbox)?;
                admitted(member, self.links.exiles(&peer))
            }
            (None, member, exiled) => admitted(member, exiled),
        };
        self.live(store, link, Event::Admit(admit), outbox)?;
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
        let ended = Ended::decode(ended).unwrap_or(Ended::Lost);
        self.live(store, link, Event::Ended(ended), outbox)?;
        self.drain(outbox);
        Ok(())
    }

    /// The lane to the deployment rose or fell.
    pub(crate) fn lane(
        &mut self,
        store: &EmbeddedStore,
        up: bool,
        outbox: &mut Outbox,
    ) -> Result<(), StorageError> {
        if up != self.lane {
            self.lane = up;
            self.links.lane(store, up)?;
            self.drain(outbox);
        }
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Stamp: offers the machine each push queued since it was last
    /// offered one, stopping at one whose frame waits on its gate, offered again at the next turn;
    /// a push queued before the session opened carries no frame, and the machine takes none of
    /// it.
    pub(crate) fn queued(
        &mut self,
        store: &EmbeddedStore,
        outbox: &mut Outbox,
    ) -> Result<(), StorageError> {
        let queue = store.remote().envelope();
        // A record leaves the queue once the deployment decided it, so every frame below the
        // front's is decided: the machine's own floor, which a record framed after earlier ones
        // the session never framed needs to be next.
        if let Some(front) = queue.after(None)? {
            let front = store
                .session()
                .framed(front.push.commit_seq, front.push.counter)?;
            let floor = Turn::new(front.draw, front.counter - 1);
            self.links.admitted(self.me, floor);
        }
        while let Some(queued) =
            queue.after(self.cursor.as_ref().map(|(seq, id)| (*seq, id.as_str())))?
        {
            let push = queued.push;
            let cursor = (push.commit_seq, push.mutation_id.clone());
            let counter = store.session().framed(push.commit_seq, push.counter)?;
            let id = push.mutation_id.clone();
            if !self.links.queued(store, counter, push)? {
                break;
            }
            self.cursor = Some(cursor);
            if self.links.held(self.me, counter).is_some() {
                self.held.insert(counter);
                self.ids.insert(id, counter);
            }
        }
        self.links.answered(store)?;
        self.drain(outbox);
        Ok(())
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

    /// docs/spec/sync/peers.yaml, Carried: the other members' records released to push since
    /// this was last asked, the machine's effects drained first.
    pub(crate) fn carrying(&mut self, outbox: &mut Outbox) -> Vec<Carry> {
        self.drain(outbox);
        std::mem::take(&mut self.carrying)
    }

    /// docs/spec/sync/peers.yaml, Released, Carried: of `answers`, the records the deployment
    /// admitted and rejected, each by the replica it pushes under and its counter, while this end
    /// still holds it.
    pub(crate) fn refusals(&self, answers: &[CarriedAnswer]) -> Vec<([u8; 16], u64)> {
        answers
            .iter()
            .filter(|answer| {
                answer.rejected
                    && answer
                        .through
                        .is_some_and(|through| through >= answer.counter)
            })
            .filter_map(|answer| {
                let (push, replica) = self.links.carried_record(answer.author, answer.counter)?;
                Some((replica.id, push.counter))
            })
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Return: the deployment answered carried records, each admitted
    /// through its replica's `readyThrough`, a rejected one's verdict going to the session as its
    /// author's would; one admitted through nothing at or past it goes back, its author pushing
    /// it.
    pub(crate) fn carried(
        &mut self,
        store: &EmbeddedStore,
        answers: Vec<CarriedAnswer>,
        outbox: &mut Outbox,
    ) -> Result<(), StorageError> {
        for answer in answers {
            self.pushing.remove(&(answer.author, answer.counter));
            match answer.through {
                Some(through) if through >= answer.counter => {
                    self.links.admitted(answer.author, through);
                    if answer.rejected {
                        self.links.rejected(store, answer.author, answer.counter)?;
                    }
                }
                _ => self.links.returned(answer.author, answer.counter),
            }
        }
        self.drain(outbox);
        Ok(())
    }

    /// The driver that held the carried records unanswered ended: each goes back to its author.
    pub(crate) fn dropped(&mut self, outbox: &mut Outbox) {
        if self.pushing.is_empty() && self.carrying.is_empty() {
            return;
        }
        let carrying = std::mem::take(&mut self.carrying);
        for (author, counter) in std::mem::take(&mut self.pushing)
            .into_iter()
            .chain(carrying.iter().map(|carry| (carry.author, carry.frame)))
        {
            self.links.returned(author, counter);
        }
        self.drain(outbox);
    }

    /// docs/spec/sync/peers.yaml, Keyrings: tells every link the keyrings this device holds when a
    /// keep moved one since it last told them.
    fn tell(&mut self, outbox: &Outbox) -> Result<(), StorageError> {
        let moves = outbox.sealer.moves();
        if self.told == Some(moves) {
            return Ok(());
        }
        self.told = Some(moves);
        self.links.keyrings(outbox.sealer.tips()?);
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Keyrings: the key records links brought taken as the
    /// deployment's answers are, each link's tips and sender ranges answered with the records it
    /// lacks (and with this device's tips where its log holds what this device lacks and its tips
    /// asked no reply), and the links told again of the keyrings that moved; whether a key moved.
    pub(crate) fn keyrings(
        &mut self,
        entropy: &mut seal::Entropy,
        outbox: &mut Outbox,
    ) -> Result<bool, StorageError> {
        self.drain(outbox);
        let mut keys = Vec::new();
        let mut asks = Vec::new();
        for (link, mut records) in std::mem::take(&mut self.keys) {
            let ranges = std::mem::take(&mut records.ranges);
            if !ranges.is_empty() {
                asks.push((link, records.root, ranges));
            }
            keys.push(records);
        }
        let moved = outbox.sealer.linked(entropy, keys)?;
        self.tell(outbox)?;
        for (link, tips, reply) in std::mem::take(&mut self.asked) {
            let (records, more) = outbox.sealer.lacks(&tips)?;
            self.links.keys(link, records);
            if more && !reply {
                self.links.tips(link, true);
            }
        }
        for (link, root, ranges) in asks {
            if let Some(records) = outbox.sealer.ranged(&root, &ranges)? {
                self.links.keys(link, vec![records]);
            }
        }
        self.drain(outbox);
        Ok(moved)
    }

    /// The machine's effects, in order: bytes and closes for the endpoint, this member's records
    /// released to the deployment, other members' released to push as carried, and the rows
    /// placement wrote. This member's records the deployment admitted, as a neighbour's push
    /// told it, are held back no more: its own push asks their answers
    /// (docs/spec/mutations/admission.yaml, Asked).
    fn drain(&mut self, outbox: &mut Outbox) {
        let effects: Vec<Effect> = self.links.effects().collect();
        for effect in effects {
            match effect {
                Effect::Send { link, bytes } => {
                    outbox.effect(&CoreEffect::Transmit {
                        link,
                        channel: 0,
                        bytes,
                    });
                }
                Effect::Link { link, event } => {
                    self.lived(link, event, outbox);
                }
                Effect::Push { author, counter } if author == self.me => {
                    self.held.remove(&counter);
                }
                Effect::Push { author, counter } => {
                    if let Some((push, replica)) = self.links.carried_record(author, counter) {
                        self.pushing.insert((author, counter));
                        self.carrying.push(Carry {
                            author,
                            frame: counter,
                            replica,
                            push: push.clone(),
                            frames: Vec::new(),
                        });
                    }
                }
                Effect::Held { rows } => self.placed.extend(rows),
                Effect::Resolve { inserts } => self.resolving.extend(inserts),
                Effect::Filed { held } => self.pending.extend(held),
                Effect::Tips { link, tips, reply } => self.asked.push((link, tips, reply)),
                Effect::Keys { link, records } => {
                    self.keys
                        .extend(records.into_iter().map(|records| (link, records)));
                }
            }
        }
        let through = self.links.through(self.me);
        if self.held.first().is_some_and(|first| *first <= through) {
            self.held = self.held.split_off(&through.after());
        }
    }
}

/// What the session makes of an opened link no other link to its member stands before
/// (docs/spec/sync/peers.yaml, Members).
const fn admitted(member: bool, exiled: bool) -> Admit {
    match (member, exiled) {
        (false, _) => Admit::Stranger,
        (true, true) => Admit::Exiled,
        (true, false) => Admit::Member,
    }
}

/// A link's life as the `peers` report names it.
const fn stated(state: &State<()>) -> &'static str {
    match state {
        State::Handshake { .. } => "handshake",
        State::Withheld { .. } => "withheld",
        State::Opened { .. } => "opened",
        State::Refused { .. } => "refused",
        State::Linked { .. } => "linked",
        State::Greeted { .. } => "greeted",
        State::Departed { .. } => "departed",
        State::Orphan { .. } => "orphan",
        State::Ended => "ended",
        State::Dropped => "dropped",
    }
}
