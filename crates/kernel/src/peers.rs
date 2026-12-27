//! docs/spec/runtime/kernel.yaml, Listened; docs/spec/sync/peers.yaml, Scope, Room, Book

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use binding::{CoreEffect, CoreInput, HostFailure, PeersHead, PeersMember, PeersReport};
use remote::Card;
use remote::link::room::{Author, Moved, Principal};
use storage::{EmbeddedStore, Owed, StorageError};
use value::{Backoff, Mono, Time};

use crate::broken::{Broken, Took};
use crate::client::Client;
use crate::outbox::Outbox;
use crate::replication::Replication;
use crate::rooms::{Reach, Rooms, Seats};
use crate::sealer::{Sealer, Seen};
use crate::slot::Slot;

/// docs/spec/runtime/kernel.yaml, Listened
#[derive(Default)]
enum Endpoint {
    #[default]
    Closed,
    Asked {
        home: Option<String>,
    },
    Open {
        home: Option<String>,
        relay: Option<String>,
        heard: Relay,
    },
    Fenced {
        relay: Option<String>,
        heard: Relay,
    },
    Rehomed {
        relay: Option<String>,
        home: Option<String>,
        heard: Relay,
    },
    /// docs/spec/runtime/kernel.yaml, Listened
    Failed {
        home: Option<String>,
        at: Mono,
    },
}

impl Endpoint {
    /// docs/spec/runtime/kernel.yaml, Listened
    fn reach(&self) -> Reach<'_> {
        match self {
            Self::Open { relay, .. } | Self::Fenced { relay, .. } | Self::Rehomed { relay, .. } => {
                Reach::Open(relay.as_deref())
            }
            Self::Closed | Self::Asked { .. } | Self::Failed { .. } => Reach::Closed,
        }
    }

    /// docs/spec/runtime/kernel.yaml, Listened
    const fn heard(&self) -> Option<&Relay> {
        match self {
            Self::Open { heard, .. } | Self::Fenced { heard, .. } | Self::Rehomed { heard, .. } => {
                Some(heard)
            }
            Self::Closed | Self::Asked { .. } | Self::Failed { .. } => None,
        }
    }
}

/// docs/spec/sync/peers.yaml, Observed
#[derive(Default)]
enum Relay {
    #[default]
    Unheard,
    Up,
    Down(String),
}

/// docs/spec/runtime/kernel.yaml, Listened
#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
enum Derived {
    #[default]
    Current,
    Stale,
    Opened,
}

#[derive(Default)]
pub(crate) struct Peers {
    endpoint: Endpoint,
    /// docs/spec/runtime/kernel.yaml, Listened
    listing: Option<Card>,
    derived: Derived,
    /// docs/spec/runtime/kernel.yaml, Listened
    listens: Backoff,
    /// docs/spec/sync/peers.yaml, Room
    pub(crate) rooms: Rooms,
    seated: Option<([u8; 32], Option<Seen>)>,
    /// docs/spec/sync/peers.yaml, Room; docs/spec/storage/ids.md, Decoded
    unplaced: BTreeSet<(String, String)>,
    /// docs/spec/sync/peers.yaml, Book
    browsing: BTreeSet<[u8; 32]>,
    /// docs/spec/sync/peers.yaml, Book
    unwritten: Unwritten,
    /// docs/spec/sync/peers.yaml, Committed
    unrendered: Moved,
    /// docs/spec/storage/end.md, Failed
    work: VecDeque<(String, Owed<RoomWork>)>,
}

enum RoomWork {
    Down,
    Land(storage::room::LandedUnits),
    Landed {
        rows: Vec<(String, String)>,
        /// docs/spec/sync/peers.yaml, Frame
        released: bool,
    },
    Settled {
        principal: Principal,
        mutation: String,
        rejected: bool,
        framed: Vec<(String, Vec<u32>)>,
    },
    Refused(Principal),
    /// docs/spec/sync/peers.yaml, Unseated
    Unseated(Vec<(String, String)>),
    /// docs/spec/sync/peers.yaml, Unseated
    UnseatedAll,
}

impl RoomWork {
    fn step(&self, store: &storage::Step<'_>, rooms: &mut Rooms) -> Result<Moved, StorageError> {
        let unseat = |rows: Option<&[(String, String)]>| {
            store.rooms().unseat(rows).map(|(rows, rendered)| Moved {
                rows,
                changed: rendered.changed,
                ..Moved::default()
            })
        };
        match self {
            Self::Down => rooms.down(store),
            Self::Land(units) => rooms.land(store, units),
            Self::Landed { rows, released } => rooms.landed(store, rows, *released),
            Self::Settled {
                principal,
                mutation,
                rejected,
                framed,
            } => rooms.settled(store, *principal, (mutation, *rejected), Some(framed)),
            Self::Refused(principal) => rooms.refused(store, *principal),
            Self::Unseated(rows) => unseat(Some(rows)),
            Self::UnseatedAll => unseat(None),
        }
    }
}

/// docs/spec/sync/peers.yaml, Book
#[derive(Default)]
struct Unwritten {
    started: bool,
    found: BTreeMap<[u8; 32], Vec<SocketAddr>>,
}

impl Peers {
    /// docs/spec/storage/end.md, Reopen; docs/spec/sync/peers.yaml, Connection
    pub(crate) fn follow(&mut self, ended: &mut Self, outbox: &mut Outbox) {
        self.listens = std::mem::take(&mut ended.listens);
        self.endpoint = match std::mem::take(&mut ended.endpoint) {
            Endpoint::Open { relay, heard, .. } => {
                outbox.effect(&CoreEffect::Unlisten);
                Endpoint::Fenced { relay, heard }
            }
            endpoint => endpoint,
        };
    }

    /// docs/spec/runtime/kernel.yaml, Listened
    pub(crate) fn endpoint(
        &mut self,
        open: bool,
        relay: Option<String>,
        failure: Option<&HostFailure>,
        (now, draw): (Time, u64),
        outbox: &mut Outbox,
    ) {
        if open {
            self.listens.served();
            self.rooms.reach();
        } else {
            // docs/spec/sync/peers.yaml, Connection
            self.rooms.closed();
        }
        let mut failed = |home| Endpoint::Failed {
            home,
            #[expect(
                clippy::cast_precision_loss,
                reason = "a wait of at most Clocks::LONGEST_MS milliseconds"
            )]
            at: Mono::new(now.mono_ms() + self.listens.wait(draw).as_millis() as f64),
        };
        self.endpoint = match (std::mem::take(&mut self.endpoint), open) {
            (
                Endpoint::Asked { home }
                | Endpoint::Open { home, .. }
                | Endpoint::Failed { home, .. },
                true,
            ) => Endpoint::Open {
                home,
                relay,
                heard: Relay::Unheard,
            },
            (Endpoint::Closed, true) => Endpoint::Open {
                home: relay.clone(),
                relay,
                heard: Relay::Unheard,
            },
            (Endpoint::Fenced { .. }, true) => Endpoint::Fenced {
                relay,
                heard: Relay::Unheard,
            },
            (Endpoint::Rehomed { home, .. }, true) => Endpoint::Rehomed {
                relay,
                home,
                heard: Relay::Unheard,
            },
            (Endpoint::Rehomed { home, .. }, false) => Endpoint::Asked { home },
            (Endpoint::Asked { home } | Endpoint::Failed { home, .. }, false) => failed(home),
            (Endpoint::Open { home, .. }, false) if failure.is_some() => failed(home),
            (Endpoint::Closed | Endpoint::Open { .. } | Endpoint::Fenced { .. }, false) => {
                Endpoint::Closed
            }
        };
        if let Some(failure) = failure {
            outbox.effect(&CoreEffect::Trace {
                span: "peer.listen".to_owned(),
                failure: binding::Failure::coded("EMBEDDED_OFFLINE", failure.message.clone()),
            });
        }
        self.derived = self.derived.max(if open {
            Derived::Opened
        } else {
            Derived::Stale
        });
    }

    /// docs/spec/runtime/kernel.yaml, Listened
    pub(crate) fn network(&mut self, online: bool) {
        if online && matches!(self.endpoint, Endpoint::Failed { .. }) {
            self.endpoint = Endpoint::Closed;
        }
    }

    /// docs/spec/runtime/kernel.yaml, Listened
    pub(crate) fn wake(&self) -> Option<Mono> {
        match self.endpoint {
            Endpoint::Failed { at, .. } => Some(at),
            Endpoint::Closed
            | Endpoint::Asked { .. }
            | Endpoint::Open { .. }
            | Endpoint::Fenced { .. }
            | Endpoint::Rehomed { .. } => None,
        }
    }

    /// docs/spec/runtime/kernel.yaml, Listened
    pub(crate) fn relay(&mut self, down: Option<String>) {
        if let Endpoint::Open { heard, .. }
        | Endpoint::Fenced { heard, .. }
        | Endpoint::Rehomed { heard, .. } = &mut self.endpoint
        {
            *heard = down.map_or(Relay::Up, Relay::Down);
        }
    }

    /// docs/spec/runtime/kernel.yaml, Listened
    pub(crate) fn wants(&self, key: &[u8; 32]) -> bool {
        self.browsing.contains(key) || self.rooms.seats(key)
    }

    /// docs/spec/runtime/kernel.yaml, Listened
    pub(crate) fn found(&mut self, key: &[u8; 32], addresses: Vec<SocketAddr>) {
        if self.rooms.seats(key) {
            self.rooms.reach();
        }
        self.unwritten.found.insert(*key, addresses);
    }

    /// docs/spec/sync/peers.yaml, Book
    pub(crate) fn browsed(&mut self) {
        self.unwritten.found.clear();
        self.unwritten.started = true;
    }

    /// docs/spec/sync/peers.yaml, Book; docs/spec/storage/end.md, Failed
    pub(crate) fn book(&mut self, store: &storage::Step<'_>) -> Result<(), StorageError> {
        if self.unwritten.started {
            store.rooms().browsed()?;
            self.unwritten.started = false;
        }
        while let Some((key, addresses)) = self.unwritten.found.first_key_value() {
            store.rooms().found(key, addresses)?;
            self.unwritten.found.pop_first();
        }
        Ok(())
    }

    /// docs/spec/runtime/kernel.yaml, Listened
    pub(crate) fn moved(&mut self, moved: bool) {
        if moved {
            self.derived = self.derived.max(Derived::Stale);
        }
    }

    /// docs/spec/runtime/kernel.yaml, Listened
    pub(crate) fn listing(&self) -> Option<&Card> {
        self.listing.as_ref()
    }

    /// docs/spec/sync/peers.yaml, Dialed
    pub(crate) fn link(&mut self, input: CoreInput<'_>, outbox: &mut Outbox) -> Moved {
        match input {
            CoreInput::Linked { link, key, dialed } => match <[u8; 32]>::try_from(key.as_slice()) {
                Ok(key) => self.rooms.linked(link, key, dialed),
                Err(_) => outbox.effect(&CoreEffect::Unlink {
                    link,
                    refusal: Some("identity".to_owned()),
                }),
            },
            CoreInput::Received {
                link,
                channel,
                bytes,
            } => self.rooms.received(link, channel, &bytes),
            CoreInput::Channeled {
                link,
                channel,
                opened,
            } => self.rooms.streamed(link, channel, opened),
            CoreInput::Unlinked { link, ended } => self.rooms.unlinked(link, &ended),
            CoreInput::Dialed { key, link } => {
                if let Ok(key) = <[u8; 32]>::try_from(key.as_slice()) {
                    self.rooms.dialed(&key, link);
                }
            }
            _ => {}
        }
        Moved::default()
    }

    /// docs/spec/sync/peers.yaml, Keyrings, Room
    pub(crate) fn keyrings(
        &mut self,
        store: &storage::Step<'_>,
        entropy: &mut seal::Entropy,
        sealer: &mut Sealer,
    ) -> Result<(bool, Moved), StorageError> {
        self.rooms.keyrings(store, entropy, sealer)
    }

    /// docs/spec/sync/peers.yaml, Replaced
    pub(crate) fn down(&mut self, store: &EmbeddedStore, broken: &mut Broken) -> Moved {
        self.owe(store, RoomWork::Down);
        self.drive(store, None, broken)
    }

    /// docs/spec/sync/peers.yaml, Switched, Unseated
    pub(crate) fn landed(
        &mut self,
        store: &EmbeddedStore,
        (table, row): (&str, &str),
        (released, unseated): (bool, bool),
    ) {
        let row = (table.to_owned(), row.to_owned());
        let key = store.identity().key();
        match self.work.back_mut() {
            Some((
                at,
                Owed::Fresh(RoomWork::Landed {
                    rows,
                    released: as_released,
                }),
            )) if *at == key && *as_released == released && !unseated => {
                rows.push(row);
            }
            Some((at, Owed::Fresh(RoomWork::Unseated(rows)))) if *at == key && unseated => {
                rows.push(row);
            }
            _ => {
                let work = if unseated {
                    RoomWork::Unseated(vec![row])
                } else {
                    RoomWork::Landed {
                        rows: vec![row],
                        released,
                    }
                };
                self.work.push_back((key, Owed::Fresh(work)));
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Unseated
    pub(crate) fn unseated(&mut self, store: &EmbeddedStore) {
        self.owe(store, RoomWork::UnseatedAll);
    }

    fn owe(&mut self, store: &EmbeddedStore, work: RoomWork) {
        self.work
            .push_back((store.identity().key(), Owed::Fresh(work)));
    }

    /// docs/spec/storage/end.md, Failed
    pub(crate) fn drive(
        &mut self,
        store: &EmbeddedStore,
        covers: Option<&dyn storage::room::Covers>,
        broken: &mut Broken,
    ) -> Moved {
        while let Some((key, owed)) = self.work.pop_front() {
            if !store.identity().named(&key) {
                continue;
            }
            match broken.step(store, owed, &mut self.rooms, |work, rooms, step| {
                work.step(step, rooms)
            }) {
                Took::Landed(_, moved) => self.unrendered.join(moved),
                Took::Owed(owed) | Took::Refused { owed, .. } => {
                    self.work.push_front((key, owed));
                    return std::mem::take(&mut self.unrendered);
                }
                Took::Answer(_) | Took::Broke => return std::mem::take(&mut self.unrendered),
            }
        }
        self.rooms.drive(store, covers, broken);
        std::mem::take(&mut self.unrendered)
    }

    /// docs/spec/sync/peers.yaml, Carried
    pub(crate) fn carry(
        &mut self,
        store: &storage::Step<'_>,
        client: &mut Client,
        (replication, deferred): (&Replication, Option<i64>),
    ) -> Result<Vec<remote::Carry>, StorageError> {
        for answer in client.carried() {
            if answer.rejected {
                let principal = Principal::replica(&answer.replica, answer.counter);
                self.owe(store.embedded(), RoomWork::Refused(principal));
            }
        }
        self.rooms
            .custody(store, replication.up(client.connected()), deferred)
    }

    /// docs/spec/runtime/kernel.yaml, Listened
    pub(crate) fn offline(
        &mut self,
        store: &storage::Step<'_>,
        deferred: Option<i64>,
    ) -> Result<(), StorageError> {
        self.rooms.custody(store, false, deferred).map(drop)
    }

    /// docs/spec/sync/peers.yaml, Landed
    pub(crate) fn land(
        &mut self,
        store: &EmbeddedStore,
        client: &mut Client,
        broken: &mut Broken,
    ) -> Moved {
        let units = client.rooms();
        if !units.is_empty() {
            self.owe(store, RoomWork::Land(units));
        }
        self.drive(store, client.paged(), broken)
    }

    /// docs/spec/sync/peers.yaml, Return
    pub(crate) fn settled(
        &mut self,
        store: &EmbeddedStore,
        (principal, mutation_id): (Principal, &str),
        (rejected, rooms): (bool, &[(String, Vec<u32>)]),
    ) {
        let work = RoomWork::Settled {
            principal,
            mutation: mutation_id.to_owned(),
            rejected,
            framed: rooms.to_vec(),
        };
        self.owe(store, work);
    }

    /// docs/spec/runtime/kernel.yaml, Listened; docs/spec/sync/peers.yaml, Admitted
    #[inline(never)]
    fn list(&mut self, slot: &Slot, sealer: &Sealer) -> bool {
        let listed = match (self.endpoint.reach(), slot.listed()) {
            (Reach::Open(_), listed) => listed,
            (Reach::Closed, _) => None,
        };
        let same = match (&self.listing, &listed) {
            (None, None) => true,
            (Some(held), Some((principal, key, proof, published))) => {
                held.principal == *principal
                    && held.key == **key
                    && held.proof == **proof
                    && *held.published == **published
            }
            _ => false,
        };
        if !same {
            self.listing = listed.map(|(principal, key, proof, published)| Card {
                principal: principal.to_owned(),
                key: *key,
                proof: *proof,
                published: published.into(),
                added: None,
            });
            self.derived = self.derived.max(Derived::Stale);
        }
        // docs/spec/sync/peers.yaml, Admitted
        let added = self.listing.as_mut().is_some_and(|listing| {
            let added = sealer.added(&listing.key);
            std::mem::replace(&mut listing.added, added) != added
        });
        !same || added
    }

    /// docs/spec/runtime/kernel.yaml, Listened
    #[inline(never)]
    fn stand(
        &mut self,
        now: Time,
        store: &storage::Step<'_>,
        slot: &Slot,
        runtime: Option<(&str, &str)>,
        outbox: &mut Outbox,
    ) -> Result<(), StorageError> {
        let listen = slot.listed().is_some();
        if matches!(self.endpoint, Endpoint::Failed { at, .. } if at.ms() <= now.mono_ms()) {
            self.endpoint = Endpoint::Closed;
        }
        let stands = match &self.endpoint {
            Endpoint::Open { home, .. } | Endpoint::Failed { home, .. } => {
                listen && *home == Self::home(store, slot)?
            }
            Endpoint::Closed
            | Endpoint::Asked { .. }
            | Endpoint::Fenced { .. }
            | Endpoint::Rehomed { .. } => true,
        };
        if !stands {
            self.endpoint =
                if let Endpoint::Open { relay, heard, .. } = std::mem::take(&mut self.endpoint) {
                    outbox.effect(&CoreEffect::Unlisten);
                    Endpoint::Fenced { relay, heard }
                } else {
                    Endpoint::Closed
                };
        }
        if listen
            && matches!(self.endpoint, Endpoint::Closed | Endpoint::Fenced { .. })
            && let Some((contract, schema)) = runtime
        {
            let home = Self::home(store, slot)?;
            outbox.effect(&CoreEffect::Listen {
                contract: contract.to_owned(),
                schema: schema.to_owned(),
                relay: home.clone(),
            });
            self.endpoint =
                if let Endpoint::Fenced { relay, heard } = std::mem::take(&mut self.endpoint) {
                    Endpoint::Rehomed { relay, home, heard }
                } else {
                    Endpoint::Asked { home }
                };
        }
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Committed
    #[inline(never)]
    pub(crate) fn turn(
        &mut self,
        now: Time,
        (store, step): (&Arc<EmbeddedStore>, &storage::Step<'_>),
        slot: &Slot,
        runtime: Option<(&str, &str)>,
        (outbox, sealer, covers): (&mut Outbox, &mut Sealer, Option<&dyn storage::room::Covers>),
    ) -> Result<bool, StorageError> {
        let listed = self.list(slot, sealer);
        if self.derived != Derived::Current {
            let principal = self.listing.as_ref().map(|card| card.principal.as_str());
            self.rooms.rehome(step, principal)?;
        }
        self.stand(now, step, slot, runtime, outbox)?;
        let seated = self.seat((store, step), slot, (sealer, covers))?;
        self.unrendered.join(seated);
        self.browse(step, outbox)?;
        self.book(step)?;
        Ok(listed)
    }

    /// docs/spec/sync/peers.yaml, Committed
    #[inline(never)]
    pub(crate) fn drain(
        &mut self,
        store: &storage::Step<'_>,
        outbox: &mut Outbox,
        sealer: &mut Sealer,
    ) -> Result<Moved, StorageError> {
        let drained = self
            .rooms
            .drain(store, self.endpoint.reach(), outbox, sealer)?;
        self.unrendered.join(drained);
        sealer.convicted(self.rooms.convicts());
        Ok(std::mem::take(&mut self.unrendered))
    }

    /// docs/spec/sync/auth/partitions.yaml, Clear
    pub(crate) fn cleared(&mut self) -> Vec<(String, Author)> {
        self.seated = None;
        self.work.clear();
        self.unrendered = Moved::default();
        self.rooms.clear()
    }

    /// docs/spec/sync/peers.yaml, Room, Scope; docs/spec/sync/keys.yaml, Approved
    fn seat(
        &mut self,
        (store, step): (&Arc<EmbeddedStore>, &storage::Step<'_>),
        slot: &Slot,
        (sealer, covers): (&mut Sealer, Option<&dyn storage::room::Covers>),
    ) -> Result<Moved, StorageError> {
        let held = slot
            .listed()
            .map(|(_, key, ..)| *key)
            .zip(slot.seed(store).map(|seed| *seed.bytes()));
        let at = held.map(|(key, _)| (key, sealer.seen()));
        let same = |held: &Seen, seen: &Seen| {
            held.load == seen.load && held.keeps == seen.keeps && held.seats == seen.seats
        };
        let stands = match (&self.seated, &at) {
            (Some((held, Some(seated))), Some((key, Some(seen)))) => {
                held == key && same(seated, seen)
            }
            (seated, at) => seated == at,
        };
        if stands {
            return Ok(Moved::default());
        }
        let principal = self.listing.as_ref().map(|card| card.principal.as_str());
        // docs/spec/sync/peers.yaml, Room
        let Some((key, secret)) = held else {
            let moved = self.rooms.stand(
                (store, step),
                Seats::Whole(BTreeMap::new()),
                None,
                (principal, covers),
            )?;
            self.seated = at;
            return Ok(moved);
        };
        let since = match (&self.seated, &at) {
            (Some((held, Some(seated))), Some((key, Some(seen))))
                if held == key && seated.load == seen.load =>
            {
                Some(seated)
            }
            _ => None,
        };
        self.rooms.audiences = sealer.declared();
        let seats = sealer.seated(step, &key, (since, &mut self.unplaced))?;
        let moved = self.rooms.stand(
            (store, step),
            seats,
            Some((&key, &secret)),
            (principal, covers),
        )?;
        self.seated = at;
        Ok(moved)
    }

    /// docs/spec/sync/peers.yaml, Observed
    #[inline(never)]
    pub(crate) fn report(
        &mut self,
        store: &storage::Step<'_>,
        sent: Option<&PeersHead>,
    ) -> Result<Option<PeersReport>, StorageError> {
        let key = self.listing.as_ref().map(|listing| listing.key);
        let mut members = Vec::new();
        for (peer, relay, link) in self.rooms.devices() {
            let (mut v4, mut v6) = (0u32, 0u32);
            for address in store.rooms().addresses(&peer)? {
                match address.ip() {
                    IpAddr::V6(ip) if ip.to_ipv4_mapped().is_none() => v6 = v6.saturating_add(1),
                    IpAddr::V4(_) | IpAddr::V6(_) => v4 = v4.saturating_add(1),
                }
            }
            members.push(PeersMember {
                key: peer.to_vec(),
                relay,
                v4,
                v6,
                link,
            });
        }
        let reach = self.endpoint.reach();
        let head = PeersHead {
            endpoint: matches!(reach, Reach::Open(_)),
            key: key.map(|key| key.to_vec()),
            relay: match reach {
                Reach::Open(relay) => relay.map(str::to_owned),
                Reach::Closed => None,
            },
            relayed: matches!(self.endpoint.heard(), Some(Relay::Up)),
            down: match self.endpoint.heard() {
                Some(Relay::Down(down)) => Some(down.clone()),
                Some(Relay::Unheard | Relay::Up) | None => None,
            },
            links: self.rooms.accounted(),
            refused: self.rooms.refusal().map(str::to_owned),
            members,
            strangers: self.rooms.strangers(),
        };
        let (parts, left) = self.rooms.reported();
        let Some(sent) = sent else {
            return Ok(Some(PeersReport::Whole { head, parts }));
        };
        let head = (*sent != head).then_some(head);
        if head.is_none() && parts.is_empty() && left.is_empty() {
            return Ok(None);
        }
        Ok(Some(PeersReport::Moved { head, parts, left }))
    }

    /// docs/spec/sync/peers.yaml, Admitted
    fn home(store: &storage::Step<'_>, slot: &Slot) -> Result<Option<String>, StorageError> {
        let listed = slot.listed().map_or(Ok(false), |(principal, key, ..)| {
            Ok::<bool, StorageError>(store.rooms().wanted(principal)?.contains_key(key))
        })?;
        if !listed {
            return Ok(None);
        }
        Ok(store.rooms().relays()?.into_iter().next())
    }

    /// docs/spec/sync/peers.yaml, Book
    fn browse(
        &mut self,
        store: &storage::Step<'_>,
        outbox: &mut Outbox,
    ) -> Result<(), StorageError> {
        let moved = self.rooms.moved();
        self.moved(moved);
        if self.derived == Derived::Current {
            return Ok(());
        }
        let after: BTreeSet<[u8; 32]> = match &self.listing {
            // docs/spec/sync/peers.yaml, Members
            Some(listing) => store
                .rooms()
                .wanted(&listing.principal)?
                .into_keys()
                .chain(self.rooms.keys())
                .filter(|key| *key != listing.key)
                .collect(),
            None => BTreeSet::new(),
        };
        let opened = std::mem::take(&mut self.derived) == Derived::Opened;
        let before = std::mem::replace(&mut self.browsing, after);
        let after = &self.browsing;
        if before == *after && !opened {
            return Ok(());
        }
        for left in before.difference(after) {
            self.unwritten.found.insert(*left, Vec::new());
        }
        let (add, drop) = if opened {
            (after.iter().flatten().copied().collect(), Vec::new())
        } else {
            (
                after.difference(&before).flatten().copied().collect(),
                before.difference(after).flatten().copied().collect(),
            )
        };
        outbox.effect(&CoreEffect::Browse { add, drop });
        Ok(())
    }
}
