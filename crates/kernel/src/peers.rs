//! docs/spec/runtime/kernel.yaml, Listened; docs/spec/sync/peers.yaml, Scope, Room, Book

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::net::{IpAddr, SocketAddr};
use std::num::NonZeroU32;
use std::sync::Arc;

use crate::broken::{Broken, Took};
use binding::{CoreAnswer, CoreEffect, CoreInput, HostFailure, PeersMember, PeersReport};
use remote::Card;
use remote::link::room::Moved;
use storage::{EmbeddedStore, Owed, StorageError};

use crate::client::Client;
use crate::outbox::Outbox;
use crate::replication::Replication;
use crate::rooms::{Approval, Reach, Rooms};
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
    },
    Fenced {
        relay: Option<String>,
    },
    Rehomed {
        relay: Option<String>,
        home: Option<String>,
    },
    Failed {
        home: Option<String>,
    },
}

impl Endpoint {
    /// docs/spec/runtime/kernel.yaml, Listened
    fn reach(&self) -> Reach<'_> {
        match self {
            Self::Open { relay, .. } | Self::Fenced { relay } | Self::Rehomed { relay, .. } => {
                Reach::Open(relay.as_deref())
            }
            Self::Closed | Self::Asked { .. } | Self::Failed { .. } => Reach::Closed,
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

/// docs/spec/sync/peers.yaml, Scope
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Shared {
    #[default]
    Closed,
    Open {
        handles: NonZeroU32,
    },
}

/// docs/spec/sync/peers.yaml, Observed
#[derive(Clone, Copy, PartialEq, Eq)]
struct Told {
    open: bool,
    links: u32,
    refused: Option<&'static str>,
}

#[derive(Default)]
pub(crate) struct Peers {
    endpoint: Endpoint,
    /// docs/spec/runtime/kernel.yaml, Listened
    listing: Option<Card>,
    /// docs/spec/runtime/kernel.yaml, Listened
    opened: bool,
    /// docs/spec/runtime/kernel.yaml, Listened
    stale: bool,
    shared: Shared,
    /// docs/spec/runtime/kernel.yaml, Listened
    owed: Vec<u32>,
    told: Option<Told>,
    heard: Relay,
    /// docs/spec/sync/peers.yaml, Room
    pub(crate) rooms: Rooms,
    seated: Option<([u8; 32], u64, bool)>,
    /// docs/spec/sync/peers.yaml, Book
    browsing: BTreeSet<[u8; 32]>,
    /// docs/spec/sync/peers.yaml, Book
    unwritten: Unwritten,
    /// docs/spec/sync/peers.yaml, Released
    unrendered: Moved,
    /// docs/spec/storage/end.md, Failed; docs/spec/principles.yaml, Explicit
    work: VecDeque<(String, Owed<RoomWork>)>,
}

enum RoomWork {
    Down,
    Land(Vec<u8>),
    Landed(String, String, bool),
    Settled(
        remote::link::room::Principal,
        String,
        bool,
        Vec<remote::link::room::Place>,
        Vec<String>,
    ),
    Refused(remote::link::room::Principal),
}

impl RoomWork {
    fn step(&self, store: &storage::Step<'_>, rooms: &mut Rooms) -> Result<Moved, StorageError> {
        match self {
            Self::Down => rooms.down(store),
            Self::Land(units) => rooms.land(store, units),
            Self::Landed(table, row, online) => rooms.landed(store, table, row, *online),
            Self::Settled(principal, mutation, rejected, mapped, framed) => rooms.settled(
                store,
                *principal,
                (mutation, *rejected),
                mapped,
                Some(framed),
            ),
            Self::Refused(principal) => rooms.refused(store, *principal),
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
    /// docs/spec/runtime/kernel.yaml, Listened
    pub(crate) fn endpoint(
        &mut self,
        open: bool,
        relay: Option<String>,
        failure: Option<&HostFailure>,
        outbox: &mut Outbox,
    ) {
        self.opened |= open;
        if open {
            self.rooms.reach();
        } else {
            // docs/spec/sync/peers.yaml, Connection
            self.rooms.closed();
        }
        self.heard = Relay::Unheard;
        self.endpoint = match (std::mem::take(&mut self.endpoint), open) {
            (
                Endpoint::Asked { home } | Endpoint::Open { home, .. } | Endpoint::Failed { home },
                true,
            ) => Endpoint::Open { home, relay },
            (Endpoint::Closed, true) => Endpoint::Open {
                home: relay.clone(),
                relay,
            },
            (Endpoint::Fenced { .. }, true) => Endpoint::Fenced { relay },
            (Endpoint::Rehomed { home, .. }, true) => Endpoint::Rehomed { relay, home },
            (Endpoint::Rehomed { home, .. }, false) => Endpoint::Asked { home },
            (Endpoint::Asked { home } | Endpoint::Failed { home }, false) => {
                Endpoint::Failed { home }
            }
            (Endpoint::Open { home, .. }, false) if failure.is_some() => Endpoint::Failed { home },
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
        self.stale = true;
    }

    /// docs/spec/runtime/kernel.yaml, Listened
    pub(crate) fn network(&mut self, online: bool) {
        if online {
            self.retry();
        }
    }

    /// docs/spec/runtime/kernel.yaml, Listened
    fn retry(&mut self) {
        if matches!(self.endpoint, Endpoint::Failed { .. }) {
            self.endpoint = Endpoint::Closed;
        }
    }

    /// docs/spec/runtime/kernel.yaml, Listened
    pub(crate) fn relay(&mut self, down: Option<String>) {
        self.heard = down.map_or(Relay::Up, Relay::Down);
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
            store.book().browsed()?;
            self.unwritten.started = false;
        }
        while let Some((key, addresses)) = self.unwritten.found.first_key_value() {
            store.book().found(key, addresses)?;
            self.unwritten.found.pop_first();
        }
        Ok(())
    }

    /// docs/spec/runtime/kernel.yaml, Listened
    pub(crate) fn moved(&mut self, moved: bool) {
        self.stale |= moved;
    }

    /// docs/spec/runtime/kernel.yaml, Listened
    pub(crate) fn listing(&self) -> Option<&Card> {
        self.listing.as_ref()
    }

    /// docs/spec/runtime/kernel.yaml, Listened
    pub(crate) fn share(&mut self, call: u32, open: bool) {
        let handles = match self.shared {
            Shared::Closed => 0,
            Shared::Open { handles } => handles.get(),
        };
        let handles = if open {
            handles.saturating_add(1)
        } else {
            handles.saturating_sub(1)
        };
        self.shared =
            NonZeroU32::new(handles).map_or(Shared::Closed, |handles| Shared::Open { handles });
        if open {
            self.retry();
        }
        self.owed.push(call);
    }

    /// docs/spec/sync/peers.yaml, Scope
    pub(crate) fn answer(
        &mut self,
        (store, broken): (&EmbeddedStore, &mut crate::broken::Broken),
        outbox: &mut Outbox,
    ) {
        for call in self.owed.drain(..) {
            outbox.settle((store, &mut *broken), call, CoreAnswer::Done);
        }
    }

    /// docs/spec/sync/peers.yaml, Dialed
    pub(crate) fn link(&mut self, input: CoreInput<'_>, outbox: &mut Outbox) -> Moved {
        match input {
            CoreInput::Linked { link, key, dialed } => {
                let Ok(key) = <[u8; 32]>::try_from(key.as_slice()) else {
                    outbox.effect(&CoreEffect::Unlink {
                        link,
                        refusal: Some("identity".to_owned()),
                    });
                    return Moved::default();
                };
                self.rooms.linked(link, key, dialed);
            }
            CoreInput::Received {
                link,
                channel,
                bytes,
            } => return self.rooms.received(link, channel, &bytes),
            CoreInput::Channeled {
                link,
                channel,
                opened,
            } => return self.rooms.streamed(link, channel, opened),
            CoreInput::Unlinked { link, ended } => self.rooms.unlinked(link, &ended),
            CoreInput::Dialed { key, link } => {
                if let Ok(key) = <[u8; 32]>::try_from(key.as_slice())
                    && self.rooms.dials(&key)
                {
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
        outbox: &mut Outbox,
    ) -> Result<(bool, Moved), StorageError> {
        self.rooms.keyrings(store, entropy, outbox)
    }

    /// docs/spec/sync/peers.yaml, Released
    pub(crate) fn down(&mut self, store: &EmbeddedStore, broken: &mut Broken) -> Moved {
        self.room_work(store, RoomWork::Down);
        self.drive(store, broken)
    }

    pub(crate) fn landed(
        &mut self,
        store: &EmbeddedStore,
        table: &str,
        row: &str,
        online: bool,
        broken: &mut Broken,
    ) -> Moved {
        self.room_work(
            store,
            RoomWork::Landed(table.to_owned(), row.to_owned(), online),
        );
        self.drive(store, broken)
    }

    fn room_work(&mut self, store: &EmbeddedStore, work: RoomWork) {
        self.work
            .push_back((store.standing().key(), Owed::Fresh(work)));
    }

    pub(crate) fn drive(&mut self, store: &EmbeddedStore, broken: &mut Broken) -> Moved {
        while let Some((key, owed)) = self.work.pop_front() {
            if !store.standing().named(&key) {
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
        self.rooms.drive(store, broken);
        std::mem::take(&mut self.unrendered)
    }

    /// docs/spec/sync/peers.yaml, Carried
    pub(crate) fn carry(
        &mut self,
        store: &storage::Step<'_>,
        client: &mut Client,
        replication: &Replication,
    ) -> Result<Vec<remote::Carry>, StorageError> {
        for answer in client.carried() {
            if answer.rejected {
                self.room_work(
                    store,
                    RoomWork::Refused(remote::link::room::Principal::replica(
                        &answer.replica,
                        answer.counter,
                    )),
                );
            }
        }
        self.rooms
            .custody(store, replication.up(client.connected()))
    }

    /// docs/spec/runtime/kernel.yaml, Listened
    pub(crate) fn offline(&mut self, store: &storage::Step<'_>) -> Result<(), StorageError> {
        self.rooms.custody(store, false).map(drop)
    }

    /// docs/spec/sync/peers.yaml, Ranked
    pub(crate) fn land(
        &mut self,
        store: &EmbeddedStore,
        client: &mut Client,
        broken: &mut Broken,
    ) -> Moved {
        for bytes in client.rooms() {
            self.room_work(store, RoomWork::Land(bytes));
        }
        self.drive(store, broken)
    }

    /// docs/spec/sync/peers.yaml, Return
    pub(crate) fn settled(
        &mut self,
        store: &EmbeddedStore,
        settlement: &remote::RemoteMutationSettlement,
        rejected: bool,
    ) {
        if let Some(principal) = settlement.framed {
            self.room_work(
                store,
                RoomWork::Settled(
                    principal,
                    settlement.mutation_id.clone(),
                    rejected,
                    settlement.mapped.clone(),
                    settlement.rooms.clone(),
                ),
            );
        }
    }

    /// docs/spec/runtime/kernel.yaml, Listened
    #[inline(never)]
    fn list(&mut self, slot: &Slot) -> bool {
        let listed = match (self.endpoint.reach(), slot.listed()) {
            (Reach::Open(relay), Some((principal, key, proof, published))) => {
                Some((principal, key, proof, relay, published))
            }
            _ => None,
        };
        let same = match (&self.listing, &listed) {
            (None, None) => true,
            (Some(held), Some((principal, key, proof, relay, published))) => {
                held.principal == *principal
                    && held.key == **key
                    && held.proof == **proof
                    && held.relay.as_deref() == *relay
                    && *held.published == **published
            }
            _ => false,
        };
        if !same {
            self.listing = listed.map(|(principal, key, proof, relay, published)| Card {
                principal: principal.to_owned(),
                key: *key,
                proof: *proof,
                relay: relay.map(str::to_owned),
                published: published.into(),
            });
            self.stale = true;
        }
        !same
    }

    /// docs/spec/runtime/kernel.yaml, Listened
    #[inline(never)]
    fn stand(
        &mut self,
        store: &storage::Step<'_>,
        slot: &Slot,
        runtime: Option<(&str, &str)>,
        outbox: &mut Outbox,
    ) -> Result<(), StorageError> {
        let listen = self.shared != Shared::Closed && slot.listed().is_some();
        let stands = match &self.endpoint {
            Endpoint::Open { home, .. } | Endpoint::Failed { home } => {
                listen && *home == Self::home(store, slot)?
            }
            Endpoint::Closed
            | Endpoint::Asked { .. }
            | Endpoint::Fenced { .. }
            | Endpoint::Rehomed { .. } => true,
        };
        if !stands {
            self.endpoint = if let Endpoint::Open { relay, .. } = std::mem::take(&mut self.endpoint)
            {
                outbox.effect(&CoreEffect::Unlisten);
                Endpoint::Fenced { relay }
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
            self.endpoint = if let Endpoint::Fenced { relay } = std::mem::take(&mut self.endpoint) {
                Endpoint::Rehomed { relay, home }
            } else {
                Endpoint::Asked { home }
            };
        }
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Released
    #[inline(never)]
    pub(crate) fn turn(
        &mut self,
        (store, step): (&Arc<EmbeddedStore>, &storage::Step<'_>),
        slot: &Slot,
        runtime: Option<(&str, &str)>,
        (outbox, online): (&mut Outbox, bool),
    ) -> Result<bool, StorageError> {
        let moved = self.list(slot);
        let derived = self.stale || self.opened;
        if derived {
            self.rooms.principal = self.listing.as_ref().map(|card| card.principal.clone());
            self.rooms.rehome(step)?;
        }
        self.stand(step, slot, runtime, outbox)?;
        let seated = self.seat((store, step), slot, (outbox, online))?;
        self.unrendered.join(seated);
        self.browse(step, outbox)?;
        self.book(step)?;
        Ok(moved)
    }

    /// docs/spec/sync/peers.yaml, Released
    #[inline(never)]
    pub(crate) fn drain(
        &mut self,
        store: &storage::Step<'_>,
        outbox: &mut Outbox,
    ) -> Result<Moved, StorageError> {
        let drained = self.rooms.drain(store, self.endpoint.reach(), outbox)?;
        self.unrendered.join(drained);
        outbox
            .sealer
            .convicted(self.rooms.reported().convicted.clone());
        let told = match self.shared {
            Shared::Closed => Told {
                open: false,
                links: 0,
                refused: None,
            },
            Shared::Open { .. } => Told {
                open: true,
                links: self.rooms.accounted(),
                refused: self.rooms.refusal,
            },
        };
        if self.told != Some(told) {
            self.told = Some(told);
            outbox.effect(&CoreEffect::Shared {
                open: told.open,
                links: told.links,
                refused: told.refused.map(str::to_owned),
            });
        }
        Ok(std::mem::take(&mut self.unrendered))
    }

    /// docs/spec/sync/auth/partitions.yaml, Clear
    pub(crate) fn cleared(&mut self) -> Vec<(String, remote::link::room::Author)> {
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
        (outbox, online): (&Outbox, bool),
    ) -> Result<Moved, StorageError> {
        let held = slot
            .listed()
            .map(|(_, key, ..)| *key)
            .zip(slot.seed(store).map(|seed| *seed.bytes()));
        let open = self.shared != Shared::Closed;
        let at = held.map(|(key, _)| (key, outbox.sealer.moves(), open));
        if self.seated == at {
            return Ok(Moved::default());
        }
        // docs/spec/sync/peers.yaml, Room
        let Some((key, secret)) = held else {
            let moved = self
                .rooms
                .stand((store, step), Vec::new(), &[0; 32], &[0; 32], online)?;
            self.seated = at;
            return Ok(moved);
        };
        let mut seated = outbox.sealer.seated(step, &key)?;
        if open && let Some(Approval::Approved(account)) = outbox.sealer.account(&key) {
            seated.push(*account);
        }
        let moved = self
            .rooms
            .stand((store, step), seated, &key, &secret, online)?;
        self.seated = at;
        Ok(moved)
    }

    /// docs/spec/sync/peers.yaml, Observed
    #[inline(never)]
    pub(crate) fn report(
        &mut self,
        store: &storage::Step<'_>,
    ) -> Result<PeersReport, StorageError> {
        let key = self.listing.as_ref().map(|listing| listing.key);
        let mut members = Vec::new();
        for (peer, relay, link) in self.rooms.devices() {
            let (mut v4, mut v6) = (0u32, 0u32);
            for address in store.book().read(&peer)? {
                match address.ip() {
                    IpAddr::V6(ip) if ip.to_ipv4_mapped().is_none() => v6 = v6.saturating_add(1),
                    _ => v4 = v4.saturating_add(1),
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
        let rooms = self.rooms.reported();
        let (routes, removals, held) = (
            rooms.routes.clone(),
            rooms.removals.clone(),
            rooms.rooms.clone(),
        );
        let open = self.shared != Shared::Closed;
        let reach = self.endpoint.reach();
        Ok(PeersReport {
            open,
            endpoint: matches!(reach, Reach::Open(_)),
            key: key.map(|key| key.to_vec()),
            relay: match reach {
                Reach::Open(relay) => relay.map(str::to_owned),
                Reach::Closed => None,
            },
            relayed: matches!(self.heard, Relay::Up),
            down: match &self.heard {
                Relay::Down(down) => Some(down.clone()),
                Relay::Unheard | Relay::Up => None,
            },
            links: if open { self.rooms.accounted() } else { 0 },
            refused: self.rooms.refusal.filter(|_| open).map(str::to_owned),
            members,
            strangers: self.rooms.strangers(),
            routes,
            removals,
            rooms: held,
        })
    }

    /// docs/spec/sync/peers.yaml, Admitted
    fn home(store: &storage::Step<'_>, slot: &Slot) -> Result<Option<String>, StorageError> {
        let listed = slot.listed().map_or(Ok(false), |(principal, key, ..)| {
            Ok::<bool, StorageError>(store.book().wanted(principal)?.contains_key(key))
        })?;
        if !listed {
            return Ok(None);
        }
        Ok(store.book().relays()?.into_iter().next())
    }

    /// docs/spec/sync/peers.yaml, Book
    fn browse(
        &mut self,
        store: &storage::Step<'_>,
        outbox: &mut Outbox,
    ) -> Result<(), StorageError> {
        self.stale |= self.rooms.moved();
        if !self.stale && !self.opened {
            return Ok(());
        }
        let after: BTreeSet<[u8; 32]> = match &self.listing {
            // docs/spec/sync/peers.yaml, Members
            Some(listing) => store
                .book()
                .wanted(&listing.principal)?
                .into_keys()
                .chain(self.rooms.keys())
                .filter(|key| *key != listing.key)
                .collect(),
            None => BTreeSet::new(),
        };
        let opened = std::mem::take(&mut self.opened);
        let before = std::mem::take(&mut self.browsing);
        self.stale = false;
        if before == after && !opened {
            self.browsing = after;
            return Ok(());
        }
        for left in before.difference(&after) {
            self.unwritten.found.insert(*left, Vec::new());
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
