//! The device's session members (docs/spec/sync/peers.yaml, Members, Book): while any of the
//! session's handles is open the store's session frames this device's writes, the core asks the
//! host to hold its endpoint open, and the link machine runs once the directory names this
//! device's author index. It hands the replication driver what its directory row says while the
//! endpoint is open, and derives the wanted set from the book's members of the partition the store
//! stands in, less itself. The set is derived again only on an event: the endpoint opening or
//! closing, a directory answer that moved the book, or the key or partition changing.

use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;
use std::sync::Arc;

use binding::{CoreAnswer, CoreEffect, CoreInput, PeersLink, PeersMember, PeersReport};
use remote::Card;
use storage::{EmbeddedStore, Member, Rank, StorageError};

use value::Time;

use crate::client::Client;
use crate::hold::Hold;
use crate::outbox::Outbox;
use crate::rooms::{Reach, Rooms};
use crate::session::Session;
use crate::slot::Slot;
use crate::watches::Watches;

/// The host's endpoint, or where the core asked it held, open at its home relay when it has one.
#[derive(Default)]
enum Endpoint {
    #[default]
    Closed,
    Open {
        relay: Option<String>,
    },
}

/// docs/spec/sync/peers.yaml, Observed
#[derive(Default)]
enum Relay {
    #[default]
    Unheard,
    Up,
    Down(String),
}

#[derive(Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is a separate event's mark, which the next turn answers and clears"
)]
pub(crate) struct Peers {
    endpoint: Endpoint,
    /// What the device's directory row says, none while the endpoint is closed or the key unheld.
    listing: Option<Card>,
    /// The peers this device wants to dial, each with its home relay and author index: the only
    /// keys the book holds addresses for.
    wanted: BTreeMap<[u8; 32], Member>,
    /// This device's key and the author index the directory last named for it, kept while the
    /// endpoint is closed: only a directory answer, read while it is open, moves it.
    index: Option<([u8; 32], u32)>,
    /// The endpoint opened since the last derive, which browses again whatever the set.
    opened: bool,
    /// Something the set derives from moved since the last derive.
    stale: bool,
    /// The session's handles open.
    handles: u32,
    /// The session calls the core took, answered at the end of the turn.
    owed: Vec<u32>,
    /// Where the core last asked the host to hold its endpoint: closed, or open at its relay.
    listening: Endpoint,
    /// The key and author index the store's session frames under, the index
    /// [`Rank::UNASSIGNED`] until the directory names this device's.
    framing: Option<([u8; 32], u32)>,
    session: Option<Session>,
    /// This device's records held back while no session's link machine runs.
    hold: Hold,
    /// The lane to the deployment is up.
    lane: bool,
    /// A wanted member may now be dialed: it joined the set or its directory row moved its home
    /// relay, the book found it, the endpoint opened, the session opened or a link ended
    /// (docs/spec/sync/peers.yaml, Dialed), never a frame this end queued.
    redial: bool,
    /// The store's session closed, so every watch reads its rows again.
    pub(crate) closed: bool,
    /// Where the session stood when the core last told the host.
    shared: Option<(bool, u32, Option<&'static str>)>,
    heard: Relay,
    /// docs/spec/sync/peers.yaml, Room: the device's rooms, and the device key and keyring moves
    /// they were last seated at.
    pub(crate) rooms: Rooms,
    seated: Option<([u8; 32], u64)>,
    /// The keys the host's browse holds: the session's members and the rooms', less this device
    /// (docs/spec/sync/peers.yaml, Book); and the endpoint opened since they were last browsed,
    /// which browses every one again.
    browsing: BTreeSet<[u8; 32]>,
    rebrowse: bool,
}

impl Peers {
    /// The host's endpoint opened at `relay`, or closed.
    pub(crate) fn endpoint(&mut self, open: bool, relay: Option<String>) {
        self.opened |= open;
        if open {
            self.rooms.reach();
        }
        self.heard = Relay::Unheard;
        self.endpoint = if open {
            Endpoint::Open { relay }
        } else {
            Endpoint::Closed
        };
        self.stale = true;
    }

    /// The endpoint's relay came up, or went down for `down`.
    pub(crate) fn relay(&mut self, down: Option<String>) {
        self.heard = down.map_or(Relay::Up, Relay::Down);
    }

    /// Whether the book holds addresses for `key`: a session member's or a room member's.
    pub(crate) fn wants(&self, key: &[u8; 32]) -> bool {
        self.wanted.contains_key(key) || self.rooms.seats(key)
    }

    /// The book found `key`, which a dial may now reach.
    pub(crate) fn found(&mut self, key: &[u8; 32]) {
        self.redial |= self.wanted.contains_key(key);
        if self.rooms.seats(key) {
            self.rooms.reach();
        }
    }

    /// A directory answer moved the book's members.
    pub(crate) fn moved(&mut self, moved: bool) {
        self.stale |= moved;
    }

    /// What the device's directory row says now: the endpoint's relay, and the key and proof of
    /// the slot of the deployment and partition the store stands in.
    pub(crate) fn listing(&self) -> Option<&Card> {
        self.listing.as_ref()
    }

    /// A handle of the session opened, or closed, answered `call` at the end of the turn: never
    /// on a peer, the network or the directory.
    pub(crate) fn share(&mut self, call: u32, open: bool) {
        self.handles = if open {
            self.handles.saturating_add(1)
        } else {
            self.handles.saturating_sub(1)
        };
        self.owed.push(call);
    }

    /// One of the endpoint's link events: a room stream's for the rooms, the principal stream's
    /// for the session's link machine. A link to a key no principal member but a room member
    /// holds is the rooms' alone; any other link no session stands for is closed.
    pub(crate) fn link(
        &mut self,
        store: &EmbeddedStore,
        input: CoreInput<'_>,
        outbox: &mut Outbox,
    ) -> Result<(), StorageError> {
        match &input {
            // docs/spec/sync/peers.yaml, Room: the rooms hold every link, so one to a key a room
            // seats only later, a principal member's among them, carries its streams once it does.
            CoreInput::Linked { link, key, dialed } => {
                if let Ok(key) = <[u8; 32]>::try_from(key.as_slice()) {
                    self.rooms.linked(*link, key, *dialed);
                    if self.rooms.seats(&key) && !self.wanted.contains_key(&key) {
                        return Ok(());
                    }
                }
            }
            CoreInput::Received {
                link,
                channel,
                bytes,
            } if *channel != 0 => {
                self.rooms.received(*link, *channel, bytes);
                return Ok(());
            }
            CoreInput::Writable { channel, .. } if *channel != 0 => return Ok(()),
            CoreInput::Channeled {
                link,
                channel,
                opened,
            } => {
                self.rooms.streamed(*link, *channel, *opened);
                return Ok(());
            }
            CoreInput::Unlinked { link, ended } => self.rooms.unlinked(*link, ended),
            _ => {}
        }
        if let CoreInput::Dialed { key, link } = &input
            && let Ok(key) = <[u8; 32]>::try_from(key.as_slice())
            && self.rooms.dials(&key)
        {
            self.rooms.dialed(&key, *link);
            return Ok(());
        }
        let Some(session) = &mut self.session else {
            if let CoreInput::Linked { link, .. } = input {
                outbox.effect(&CoreEffect::Unlink {
                    link,
                    refusal: None,
                });
            }
            return Ok(());
        };
        match input {
            CoreInput::Dialed { key, link } => {
                if let Ok(key) = <[u8; 32]>::try_from(key.as_slice()) {
                    session.dialed(&key, link);
                }
            }
            CoreInput::Linked { link, key, dialed } => match <[u8; 32]>::try_from(key.as_slice()) {
                Ok(key) => {
                    let member = self.wanted.contains_key(&key);
                    session.linked(store, link, key, dialed, member, outbox)?;
                }
                Err(_) => outbox.effect(&CoreEffect::Unlink {
                    link,
                    refusal: Some("identity".to_owned()),
                }),
            },
            CoreInput::Received { link, bytes, .. } => {
                session.received(store, link, &bytes, outbox)?;
            }
            CoreInput::Writable { link, .. } => session.writable(store, link, outbox)?,
            CoreInput::Unlinked { link, ended } => {
                session.unlinked(store, link, &ended, outbox)?;
                self.redial = true;
            }
            _ => {}
        }
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Keyrings, Room: the key records the session's links and the
    /// rooms' streams brought and asked; whether a key moved.
    pub(crate) fn keyrings(
        &mut self,
        entropy: &mut seal::Entropy,
        outbox: &mut Outbox,
    ) -> Result<bool, StorageError> {
        let session = match &mut self.session {
            Some(session) => session.keyrings(entropy, outbox)?,
            None => false,
        };
        let rooms = self.rooms.keyrings(entropy, outbox)?;
        Ok(session || rooms)
    }

    /// The rows the session's placement wrote since this was last asked.
    /// The rows the session placed and the rooms' renders moved since this was last asked, the
    /// rooms rendering offline where the lane is down (docs/spec/sync/peers.yaml, Released).
    pub(crate) fn placed(
        &mut self,
        store: &EmbeddedStore,
        online: bool,
        outbox: &mut Outbox,
    ) -> Result<Vec<(String, String)>, StorageError> {
        let mut placed = self
            .session
            .as_mut()
            .map_or_default(|session| session.placed(outbox));
        let sealer = &outbox.sealer;
        placed.extend(
            self.rooms
                .show(store, online, &|audience, table, row, value| {
                    sealer.ours(store, audience, table, row, value)
                })?,
        );
        Ok(placed)
    }

    /// docs/spec/sync/pages.yaml, Echo: the rows a link's verdict named since this was last asked.
    pub(crate) fn resolving(&mut self, outbox: &mut Outbox) -> Vec<(String, String)> {
        self.session
            .as_mut()
            .map_or_default(|session| session.resolving(outbox))
    }

    /// docs/spec/sync/peers.yaml, Released, Ranked: the held records placement filed, and the
    /// room records the rooms' renders saw leave, since this was last asked.
    pub(crate) fn pending(
        &mut self,
        outbox: &mut Outbox,
    ) -> (Vec<storage::PlacedHeld>, Vec<storage::LeftHeld>) {
        let mut pending = self
            .session
            .as_mut()
            .map_or_default(|session| session.pending(outbox));
        pending.append(&mut self.rooms.pending());
        (pending, self.rooms.left())
    }

    /// The deployment decided the record `mutation_id`: its session and its rooms hear it.
    pub(crate) fn settled(
        &mut self,
        store: &EmbeddedStore,
        settlement: &remote::RemoteMutationSettlement,
        rejected: bool,
        inserts: &[(String, String, String)],
    ) -> Result<(), StorageError> {
        let mutation_id = settlement.mutation_id.as_str();
        if let Some(principal) = settlement.framed {
            self.rooms.settled(principal, mutation_id, rejected);
        }
        match &mut self.session {
            Some(session) => session.settled(store, mutation_id, rejected, inserts),
            None => Ok(()),
        }
    }

    /// docs/spec/sync/peers.yaml, Return: offers the session the records queued since it was
    /// last offered one, before the driver is told what it may push, so no record the machine
    /// would hold back reaches a push first.
    #[inline(never)]
    pub(crate) fn offer(
        &mut self,
        store: &EmbeddedStore,
        outbox: &mut Outbox,
    ) -> Result<(), StorageError> {
        if let Some(session) = &mut self.session {
            session.queued(store, outbox)?;
        }
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Carried: at a turn's end, the deployment's answers to carried
    /// records go to the session, and the other members' records it released to push since, those
    /// answers' among them, go to the driver.
    #[inline(never)]
    pub(crate) fn carry(
        &mut self,
        now: Time,
        store: &EmbeddedStore,
        client: &mut Client,
        outbox: &mut Outbox,
        watches: &mut Watches,
    ) -> Result<(), StorageError> {
        for units in client.rooms() {
            let sealer = &outbox.sealer;
            self.rooms.land(
                &units,
                &|table, row| crate::rooms::stored(store, table, row),
                &|audience, table, row, value| sealer.ours(store, audience, table, row, value),
            )?;
        }
        let Some(session) = &mut self.session else {
            return Ok(());
        };
        let answers = client.carried();
        if !answers.is_empty() {
            for (replica, counter) in session.refusals(&answers) {
                self.rooms
                    .refused(remote::link::room::Principal::replica(&replica, counter));
            }
            session.carried(store, answers, outbox)?;
        }
        let mut carrying = session.carrying(outbox);
        for carry in &mut carrying {
            carry.frames = self.rooms.carried(&carry.replica.id, carry.push.counter);
        }
        if !carrying.is_empty() {
            client.carry(now, carrying, outbox, watches);
        }
        Ok(())
    }

    /// No driver runs: the carried records it held unanswered go back to their authors.
    pub(crate) fn dropped(&mut self, outbox: &mut Outbox) {
        if let Some(session) = &mut self.session {
            session.dropped(outbox);
        }
    }

    /// The lane to the deployment rose or fell.
    pub(crate) fn lane(
        &mut self,
        store: &EmbeddedStore,
        up: bool,
        outbox: &mut Outbox,
    ) -> Result<(), StorageError> {
        self.lane = up;
        match &mut self.session {
            Some(session) => session.lane(store, up, outbox),
            None => Ok(()),
        }
    }

    /// The record counter the driver pushes none of this device's records at or past
    /// (docs/spec/sync/peers.yaml, Return): the link machine's while it runs, else the hold's.
    pub(crate) fn below(&mut self, store: &EmbeddedStore) -> Result<Option<u64>, StorageError> {
        match &self.session {
            Some(session) => {
                self.hold.restart();
                session.below(store)
            }
            None => self.hold.below(store),
        }
    }

    pub(crate) fn asked(&self, store: &EmbeddedStore) -> Result<Option<u64>, StorageError> {
        self.session
            .as_ref()
            .map_or(Ok(None), |session| session.asked(store))
    }

    /// Takes the endpoint's relay and the slot as they stand at the end of the turn; answers
    /// whether the listing moved.
    #[inline(never)]
    fn list(&mut self, slot: &Slot) -> bool {
        let listed = match (&self.endpoint, slot.listed()) {
            (Endpoint::Open { relay }, Some((principal, key, proof))) => {
                Some((principal, key, proof, relay))
            }
            _ => None,
        };
        let same = match (&self.listing, &listed) {
            (None, None) => true,
            (Some(held), Some((principal, key, proof, relay))) => {
                held.principal == *principal
                    && held.key == **key
                    && held.proof == **proof
                    && held.relay == **relay
            }
            _ => false,
        };
        if !same {
            self.listing = listed.map(|(principal, key, proof, relay)| Card {
                principal: principal.to_owned(),
                key: *key,
                proof: *proof,
                relay: relay.clone(),
            });
            self.stale = true;
        }
        !same
    }

    /// The store's session as the handles and the key say: opened under the key of the partition
    /// the store stands in, framing under the author index the directory assigned it or, until
    /// the directory names one, [`Rank::UNASSIGNED`], whose frames take the index once it does;
    /// closed and opened again when the key or an assigned index moves, closed with the last
    /// handle. The link machine runs once the index is assigned. The calls owed are answered at
    /// once, so a handle's open never waits on the directory or the network; and the host's
    /// endpoint is held open while a handle is and the key held, once replication names the
    /// runtime its links speak.
    #[inline(never)]
    fn stand(
        &mut self,
        store: &EmbeddedStore,
        slot: &Slot,
        runtime: Option<(&str, &str)>,
        outbox: &mut Outbox,
    ) -> Result<(), StorageError> {
        let key = slot.listed().map(|(_, key, _)| *key);
        let wanted = self.handles > 0;
        let framing = key.filter(|_| wanted).map(|key| {
            let index = self.index.filter(|(held, _)| *held == key);
            (key, index.map_or(Rank::UNASSIGNED, |(_, index)| index))
        });
        let member = framing.filter(|(_, index)| *index != Rank::UNASSIGNED);
        if let Some(session) = self.session.take() {
            if Some(session.member()) == member {
                self.session = Some(session);
            } else {
                session.close(outbox);
            }
        }
        if self.framing != framing {
            let assigned = matches!(
                (self.framing, framing),
                (Some((held, Rank::UNASSIGNED)), Some((key, _))) if held == key
            );
            if self.framing.is_some() && !assigned {
                store.session().close()?;
                self.closed = true;
                self.hold.restart();
            }
            if let Some((_, index)) = framing {
                store.session().open(index)?;
            }
            self.framing = framing;
        }
        if self.session.is_none()
            && let Some((key, index)) = member
            && let Some(seed) = slot.seed(store).filter(|seed| seed.key() == key)
            && let Some(seed) = seal::Seed::take(seed.bytes().to_vec())
        {
            let mut session = Session::open(store, seed, index, self.lane)?;
            session.listed(&self.wanted);
            self.session = Some(session);
            self.redial = true;
        }
        for call in self.owed.drain(..) {
            outbox.settle(call, CoreAnswer::Done);
        }
        let listen = wanted && key.is_some();
        if !listen && matches!(std::mem::take(&mut self.listening), Endpoint::Open { .. }) {
            outbox.effect(&CoreEffect::Unlisten);
        }
        if listen
            && matches!(self.listening, Endpoint::Closed)
            && let Some((contract, schema)) = runtime
        {
            let relay = Self::home(store, Self::listed(store, slot)?)?;
            outbox.effect(&CoreEffect::Listen {
                contract: contract.to_owned(),
                schema: schema.to_owned(),
                relay: relay.clone(),
            });
            self.listening = Endpoint::Open { relay };
        }
        Ok(())
    }

    /// Run at the end of every open turn, after the slot stood: takes the listing, derives the
    /// wanted set and this device's index when an event moved what they derive from,
    /// a set that moved answered with `browse` naming the keys it gained and lost, and an
    /// endpoint that opened, whose browse holds nothing yet, with every key gained; stands the
    /// store's session; then offers
    /// the session this device's newly queued records, dials the wanted members it has no link
    /// to when an event made one worth having, and tells the host where the session stands.
    /// Answers whether the listing moved, which the next turn hands the driver.
    #[inline(never)]
    pub(crate) fn turn(
        &mut self,
        store: &Arc<EmbeddedStore>,
        slot: &Slot,
        runtime: Option<(&str, &str)>,
        outbox: &mut Outbox,
    ) -> Result<bool, StorageError> {
        let moved = self.list(slot);
        let derived = self.stale || self.opened;
        if derived {
            self.stale = false;
            self.derive(store, slot, outbox)?;
            self.rooms.rehome(store)?;
            if let Some(session) = &mut self.session {
                session.listed(&self.wanted);
            }
        }
        self.stand(store, slot, runtime, outbox)?;
        self.seat(store, slot, outbox)?;
        self.browse(store, derived, outbox)?;
        let endpoint = match &self.endpoint {
            Endpoint::Open { relay } => Reach::Open(relay.as_deref()),
            Endpoint::Closed => Reach::Closed,
        };
        self.rooms.drain(store, endpoint, &self.wanted, outbox)?;
        outbox
            .sealer
            .convicted(self.rooms.reported().convicted.clone());
        if let Some(session) = &mut self.session {
            session.queued(store, outbox)?;
            if let Endpoint::Open { relay } = &self.endpoint
                && std::mem::take(&mut self.redial)
            {
                session.dial(store, &self.wanted, relay.as_deref(), outbox)?;
            }
        }
        let shared = self
            .session
            .as_ref()
            .map_or((self.handles > 0, 0, None), |session| {
                (true, session.links(), session.refused)
            });
        if self.shared != Some(shared) {
            self.shared = Some(shared);
            let (open, links, refused) = shared;
            outbox.effect(&CoreEffect::Shared {
                open,
                links,
                refused: refused.map(str::to_owned),
            });
        }
        Ok(moved)
    }

    /// docs/spec/sync/auth/partitions.yaml, Clear: the store is about to let go of the partition:
    /// the rooms close without keeping what they hold, answering each one's own last header for
    /// the clear to keep, and the logs seat them again from the emptied store at the next turn.
    pub(crate) fn cleared(&mut self) -> Vec<(String, remote::link::room::Author)> {
        self.seated = None;
        self.rooms.clear()
    }

    /// docs/spec/sync/peers.yaml, Room: the rooms the verified logs seat the slot's key in, read
    /// again only when the key or a keyring moved.
    fn seat(
        &mut self,
        store: &Arc<EmbeddedStore>,
        slot: &Slot,
        outbox: &Outbox,
    ) -> Result<(), StorageError> {
        let held = slot
            .listed()
            .map(|(_, key, _)| *key)
            .zip(slot.seed(store).map(|seed| *seed.bytes()));
        let at = held.map(|(key, _)| (key, outbox.sealer.moves()));
        if self.seated == at {
            return Ok(());
        }
        // docs/spec/sync/peers.yaml, Room: a stand that failed part way is stood again at the
        // next turn, so no room it took out of the held set is lost until the keys move.
        let Some((key, secret)) = held else {
            self.rooms
                .stand(store, Vec::new(), &[0; 32], &[0; 32], None)?;
            self.seated = at;
            return Ok(());
        };
        self.rooms.stand(
            store,
            outbox.sealer.seated(&key),
            &key,
            &secret,
            slot.marker(store),
        )?;
        self.seated = at;
        let sealer = &outbox.sealer;
        self.rooms.replace(
            &|table, row| crate::rooms::stored(store, table, row),
            &|audience, table, row, value| sealer.ours(store, audience, table, row, value),
        )
    }

    /// docs/spec/sync/peers.yaml, Observed: the session, the endpoint and each wanted member as
    /// the structures that hold them stand, with the book's addresses counted by family.
    #[inline(never)]
    pub(crate) fn report(&mut self, store: &EmbeddedStore) -> Result<PeersReport, StorageError> {
        let rooms = self.rooms.reported();
        let (routes, removals, held) = (
            rooms.routes.clone(),
            rooms.removals.clone(),
            rooms.rooms.clone(),
        );
        let key = self.listing.as_ref().map(|listing| listing.key);
        let mut links: BTreeMap<[u8; 32], PeersLink> = BTreeMap::new();
        let mut strangers = Vec::new();
        if let Some(session) = &self.session {
            for link in session.lives() {
                match <[u8; 32]>::try_from(link.key.as_slice()) {
                    Ok(peer) if self.wanted.contains_key(&peer) => {
                        links.insert(peer, link);
                    }
                    _ => strangers.push(link),
                }
            }
        }
        let mut members = Vec::with_capacity(self.wanted.len());
        for (peer, member) in &self.wanted {
            let (mut v4, mut v6) = (0u32, 0u32);
            for address in store.book().read(peer)? {
                match address.ip() {
                    IpAddr::V6(ip) if ip.to_ipv4_mapped().is_none() => v6 = v6.saturating_add(1),
                    _ => v4 = v4.saturating_add(1),
                }
            }
            members.push(PeersMember {
                key: peer.to_vec(),
                index: member.index,
                relay: member.relay.clone(),
                v4,
                v6,
                link: links.remove(peer),
            });
        }
        strangers.extend(links.into_values());
        let relay = match &self.endpoint {
            Endpoint::Open { relay } => relay.clone(),
            Endpoint::Closed => None,
        };
        Ok(PeersReport {
            open: self.handles > 0,
            endpoint: matches!(self.endpoint, Endpoint::Open { .. }),
            key: key.map(|key| key.to_vec()),
            index: self
                .index
                .filter(|(held, _)| Some(*held) == key)
                .map(|(_, index)| index),
            relay,
            relayed: matches!(self.heard, Relay::Up),
            down: match &self.heard {
                Relay::Down(down) => Some(down.clone()),
                Relay::Unheard | Relay::Up => None,
            },
            links: self.session.as_ref().map_or_default(Session::links),
            refused: self
                .session
                .as_ref()
                .and_then(|session| session.refused)
                .map(str::to_owned),
            members,
            strangers,
            routes: self
                .session
                .as_ref()
                .map_or_default(Session::routes)
                .into_iter()
                .chain(routes)
                .collect(),
            frames: self.session.as_ref().map(Session::frames),
            removals,
            rooms: held,
        })
    }

    /// Whether the book lists this device's key among the members of the partition the store
    /// stands in.
    fn listed(store: &EmbeddedStore, slot: &Slot) -> Result<bool, StorageError> {
        slot.listed().map_or(Ok(false), |(principal, key, _)| {
            Ok(store.book().wanted(principal)?.contains_key(key))
        })
    }

    /// docs/spec/sync/peers.yaml, Admitted: the relay the endpoint listens at, the first the
    /// directory names once it lists this device's key and none before, so a relay that admits
    /// by the directory never sees a connect that raced the device's own row.
    fn home(store: &EmbeddedStore, listed: bool) -> Result<Option<String>, StorageError> {
        if !listed {
            return Ok(None);
        }
        Ok(store.book().relays()?.into_iter().next())
    }

    /// docs/spec/sync/peers.yaml, Members: the members of the listed principal less this device,
    /// and this device's own author index; an endpoint open at another relay than its home
    /// ([`Self::home`]) is opened again there.
    #[inline(never)]
    fn derive(
        &mut self,
        store: &EmbeddedStore,
        slot: &Slot,
        outbox: &mut Outbox,
    ) -> Result<(), StorageError> {
        let mut wanted = BTreeMap::new();
        if let Some(listing) = &self.listing {
            wanted = store.book().wanted(&listing.principal)?;
            self.index = wanted
                .remove(&listing.key)
                .map(|member| (listing.key, member.index));
        }
        if let Endpoint::Open { relay: listened } = &self.listening {
            let listed = if self.listing.is_some() {
                self.index.is_some()
            } else {
                Self::listed(store, slot)?
            };
            if *listened != Self::home(store, listed)? {
                outbox.effect(&CoreEffect::Unlisten);
                self.listening = Endpoint::Closed;
            }
        }
        let opened = std::mem::take(&mut self.opened);
        self.rebrowse |= opened;
        self.redial |= opened
            || wanted
                .iter()
                .any(|(key, member)| self.wanted.get(key) != Some(member));
        self.wanted = wanted;
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Book: the keys browsed for are the session's members and the
    /// rooms' less this device, none while no listing is held; a set that moved is answered with
    /// `browse` naming the keys it gained and lost, and an endpoint that opened, whose browse holds
    /// nothing yet, with every key gained. A key that left keeps no address in the book.
    fn browse(
        &mut self,
        store: &EmbeddedStore,
        derived: bool,
        outbox: &mut Outbox,
    ) -> Result<(), StorageError> {
        if !self.rooms.moved() && !derived {
            return Ok(());
        }
        let after: BTreeSet<[u8; 32]> = match &self.listing {
            Some(listing) => self
                .wanted
                .keys()
                .copied()
                .chain(self.rooms.keys().filter(|key| *key != listing.key))
                .collect(),
            None => BTreeSet::new(),
        };
        let opened = std::mem::take(&mut self.rebrowse);
        let before = std::mem::take(&mut self.browsing);
        if before == after && !opened {
            self.browsing = after;
            return Ok(());
        }
        for left in before.difference(&after) {
            store.book().found(left, &[])?;
        }
        let (add, drop) = if opened {
            (after.iter().flatten().copied().collect(), Vec::new())
        } else {
            (
                after.difference(&before).flatten().copied().collect(),
                before.difference(&after).flatten().copied().collect(),
            )
        };
        self.browsing = after;
        outbox.effect(&CoreEffect::Browse { add, drop });
        Ok(())
    }
}
