//! The device's P2P (docs/spec/sync/peers.yaml, Scope, Room, Book): the rooms the verified logs
//! seat it in, its account scope among them while any handle of the session is open, and the
//! endpoint the core asks the host to hold open while one is. It hands the replication driver what
//! its directory row says while the endpoint is open, and browses for the keys the seated scopes'
//! members name, less itself, derived again only on an event: the endpoint opening or closing,
//! the rooms' members moving, or the key or partition changing.

use std::collections::BTreeSet;
use std::net::IpAddr;
use std::num::NonZeroU32;
use std::sync::Arc;

use binding::{CoreAnswer, CoreEffect, CoreInput, PeersMember, PeersReport};
use remote::Card;
use storage::{EmbeddedStore, StorageError};

use crate::outbox::Outbox;
use crate::rooms::{Approval, Reach, Rooms};
use crate::slot::Slot;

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

/// docs/spec/sync/peers.yaml, Scope: the session's handles, the account scope seated while any is
/// open.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Shared {
    #[default]
    Closed,
    Open {
        handles: NonZeroU32,
    },
}

/// docs/spec/sync/peers.yaml, Observed: where the session stood when the core last told the host.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Told {
    open: bool,
    links: u32,
    refused: Option<&'static str>,
}

#[derive(Default)]
pub(crate) struct Peers {
    endpoint: Endpoint,
    /// What the device's directory row says, none while the endpoint is closed or the key unheld.
    listing: Option<Card>,
    /// The endpoint opened since the last browse, which browses every key again.
    opened: bool,
    /// The listing moved since the last browse.
    stale: bool,
    shared: Shared,
    /// The session calls the core took, answered at the end of the turn.
    owed: Vec<u32>,
    /// Where the core last asked the host to hold its endpoint: closed, or open at its relay.
    listening: Endpoint,
    told: Option<Told>,
    heard: Relay,
    /// docs/spec/sync/peers.yaml, Room: the device's rooms, and the device key, keyring moves and
    /// session they were last seated at.
    pub(crate) rooms: Rooms,
    seated: Option<([u8; 32], u64, bool)>,
    /// docs/spec/sync/peers.yaml, Book: the keys the host's browse holds.
    browsing: BTreeSet<[u8; 32]>,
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

    /// Whether the book holds addresses for `key`: a seated scope's member's.
    pub(crate) fn wants(&self, key: &[u8; 32]) -> bool {
        self.rooms.seats(key)
    }

    /// The book found `key`, which a dial may now reach.
    pub(crate) fn found(&mut self, key: &[u8; 32]) {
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
        self.owed.push(call);
    }

    /// docs/spec/sync/peers.yaml, Scope
    pub(crate) fn answer(&mut self, outbox: &mut Outbox) {
        for call in self.owed.drain(..) {
            outbox.settle(call, CoreAnswer::Done);
        }
    }

    /// One of the endpoint's link events, the rooms': a link to a key no seated scope names is
    /// refused `identity` (docs/spec/sync/peers.yaml, Dialed).
    pub(crate) fn link(&mut self, input: CoreInput<'_>, outbox: &mut Outbox) {
        match input {
            CoreInput::Linked { link, key, dialed } => {
                let Ok(key) = <[u8; 32]>::try_from(key.as_slice()) else {
                    outbox.effect(&CoreEffect::Unlink {
                        link,
                        refusal: Some("identity".to_owned()),
                    });
                    return;
                };
                self.rooms.linked(link, key, dialed);
            }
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
                if let Ok(key) = <[u8; 32]>::try_from(key.as_slice())
                    && self.rooms.dials(&key)
                {
                    self.rooms.dialed(&key, link);
                }
            }
            _ => {}
        }
    }

    /// docs/spec/sync/peers.yaml, Keyrings, Room: the key records the rooms' streams brought and
    /// asked; whether a key moved.
    pub(crate) fn keyrings(
        &mut self,
        entropy: &mut seal::Entropy,
        outbox: &mut Outbox,
    ) -> Result<bool, StorageError> {
        self.rooms.keyrings(entropy, outbox)
    }

    /// The rows the rooms' renders moved since this was last asked, the rooms rendering offline
    /// where the lane is down (docs/spec/sync/peers.yaml, Released).
    pub(crate) fn placed(
        &mut self,
        store: &EmbeddedStore,
        online: bool,
    ) -> Result<Vec<(String, String)>, StorageError> {
        self.rooms.show(store, online)
    }

    /// docs/spec/sync/peers.yaml, Released, Ranked: the room records the rooms' renders placed in
    /// held fields and those they saw leave, since this was last asked.
    pub(crate) fn pending(&mut self) -> (Vec<storage::PlacedHeld>, Vec<storage::LeftHeld>) {
        (self.rooms.pending(), self.rooms.left())
    }

    /// docs/spec/sync/peers.yaml, Carried: the deployment's answers to carried records heard, a
    /// refusal applied as its author's own; the records custody handed this device go to the
    /// driver while its lane is up, and its own go to a device of its account while it is down.
    pub(crate) fn carry(
        &mut self,
        now: value::Time,
        store: &EmbeddedStore,
        client: &mut crate::client::Client,
        (outbox, watches): (&mut Outbox, &mut crate::watches::Watches),
    ) -> Result<(), StorageError> {
        for answer in client.carried() {
            if answer.rejected {
                self.rooms.refused(remote::link::room::Principal::replica(
                    &answer.replica,
                    answer.counter,
                ));
            }
        }
        let carrying = self.rooms.custody(store, client.connected())?;
        if !carrying.is_empty() {
            client.carry(now, carrying, outbox, watches);
        }
        Ok(())
    }

    /// The lane is down: the account scope hands this device's records by custody.
    pub(crate) fn offline(&mut self, store: &EmbeddedStore) -> Result<(), StorageError> {
        self.rooms.custody(store, false).map(drop)
    }

    /// docs/spec/sync/peers.yaml, Ranked: the room units the deployment's answers landed since
    /// this was last asked.
    pub(crate) fn land(
        &mut self,
        store: &EmbeddedStore,
        client: &mut crate::client::Client,
    ) -> Result<(), StorageError> {
        for units in client.rooms() {
            self.rooms.land(&units, &|table, row| {
                crate::rooms::stored(store, table, row)
            })?;
        }
        Ok(())
    }

    /// The deployment decided the record `mutation_id`: the rooms hear it.
    pub(crate) fn settled(
        &mut self,
        settlement: &remote::RemoteMutationSettlement,
        rejected: bool,
    ) {
        if let Some(principal) = settlement.framed {
            self.rooms
                .settled(principal, settlement.mutation_id.as_str(), rejected);
        }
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

    /// The host's endpoint held open while a handle is and the key held, once replication names
    /// the runtime its links speak, at the home relay the directory names; closed with the last
    /// handle, and opened again where the home relay moved.
    #[inline(never)]
    fn stand(
        &mut self,
        store: &EmbeddedStore,
        slot: &Slot,
        runtime: Option<(&str, &str)>,
        outbox: &mut Outbox,
    ) -> Result<(), StorageError> {
        let listen = self.shared != Shared::Closed && slot.listed().is_some();
        if let Endpoint::Open { relay: listened } = &self.listening
            && (!listen || *listened != Self::home(store, slot)?)
        {
            outbox.effect(&CoreEffect::Unlisten);
            self.listening = Endpoint::Closed;
        }
        if listen
            && matches!(self.listening, Endpoint::Closed)
            && let Some((contract, schema)) = runtime
        {
            let relay = Self::home(store, slot)?;
            outbox.effect(&CoreEffect::Listen {
                contract: contract.to_owned(),
                schema: schema.to_owned(),
                relay: relay.clone(),
            });
            self.listening = Endpoint::Open { relay };
        }
        Ok(())
    }

    /// Run at the end of every open turn: whether the listing moved, for the next turn's driver.
    /// docs/spec/sync/peers.yaml, Released
    #[inline(never)]
    pub(crate) fn turn(
        &mut self,
        store: &Arc<EmbeddedStore>,
        slot: &Slot,
        runtime: Option<(&str, &str)>,
        outbox: &mut Outbox,
    ) -> Result<(bool, Vec<(String, String)>), StorageError> {
        let moved = self.list(slot);
        let derived = std::mem::take(&mut self.stale) || self.opened;
        if derived {
            self.rooms.principal = self.listing.as_ref().map(|card| card.principal.clone());
            self.rooms.rehome(store)?;
        }
        self.stand(store, slot, runtime, outbox)?;
        let unseated = self.seat(store, slot, outbox)?;
        self.browse(store, derived, outbox)?;
        let endpoint = match &self.endpoint {
            Endpoint::Open { relay } => Reach::Open(relay.as_deref()),
            Endpoint::Closed => Reach::Closed,
        };
        self.rooms.drain(store, endpoint, outbox)?;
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
        Ok((moved, unseated))
    }

    /// docs/spec/sync/auth/partitions.yaml, Clear: the store is about to let go of the partition:
    /// the rooms close without keeping what they hold, answering each one's own last header for
    /// the clear to keep, and the logs seat them again from the emptied store at the next turn.
    pub(crate) fn cleared(&mut self) -> Vec<(String, remote::link::room::Author)> {
        self.seated = None;
        self.rooms.clear()
    }

    /// docs/spec/sync/peers.yaml, Room, Scope: the rooms the verified logs seat the slot's key in,
    /// the account scope among them while a handle of the session is open and the account log
    /// names this device (sync/keys.yaml, Approved), read again only when the key, a keyring or
    /// the handles moved. The last handle's close unseats the account scope (Closed).
    fn seat(
        &mut self,
        store: &Arc<EmbeddedStore>,
        slot: &Slot,
        outbox: &Outbox,
    ) -> Result<Vec<(String, String)>, StorageError> {
        let held = slot
            .listed()
            .map(|(_, key, _)| *key)
            .zip(slot.seed(store).map(|seed| *seed.bytes()));
        let open = self.shared != Shared::Closed;
        let at = held.map(|(key, _)| (key, outbox.sealer.moves(), open));
        if self.seated == at {
            return Ok(Vec::new());
        }
        // docs/spec/sync/peers.yaml, Room: a stand that failed part way is stood again at the
        // next turn, so no room it took out of the held set is lost until the keys move.
        let Some((key, secret)) = held else {
            let moved = self
                .rooms
                .stand(store, Vec::new(), &[0; 32], &[0; 32], None)?;
            self.seated = at;
            return Ok(moved);
        };
        let mut seated = outbox.sealer.seated(store, &key);
        if open && let Some(Approval::Approved(account)) = outbox.sealer.account(&key) {
            seated.push(*account);
        }
        let moved = self
            .rooms
            .stand(store, seated, &key, &secret, slot.marker(store))?;
        self.seated = at;
        Ok(moved)
    }

    /// docs/spec/sync/peers.yaml, Observed: the session, the endpoint and each device of the
    /// account scope as the structures that hold them stand, with the book's addresses counted by
    /// family.
    #[inline(never)]
    pub(crate) fn report(&mut self, store: &EmbeddedStore) -> Result<PeersReport, StorageError> {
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
        Ok(PeersReport {
            open,
            endpoint: matches!(self.endpoint, Endpoint::Open { .. }),
            key: key.map(|key| key.to_vec()),
            relay: match &self.endpoint {
                Endpoint::Open { relay } => relay.clone(),
                Endpoint::Closed => None,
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

    /// docs/spec/sync/peers.yaml, Admitted: the relay the endpoint listens at, the first the
    /// directory names once it lists this device's key and none before, so a relay that admits
    /// by the directory never sees a connect that raced the device's own row.
    fn home(store: &EmbeddedStore, slot: &Slot) -> Result<Option<String>, StorageError> {
        let listed = slot.listed().map_or(Ok(false), |(principal, key, _)| {
            Ok::<bool, StorageError>(store.book().wanted(principal)?.contains_key(key))
        })?;
        if !listed {
            return Ok(None);
        }
        Ok(store.book().relays()?.into_iter().next())
    }

    /// docs/spec/sync/peers.yaml, Book: the keys browsed for are the seated scopes' members less
    /// this device, none while no listing is held; a set that moved is answered with `browse`
    /// naming the keys it gained and lost, and an endpoint that opened, whose browse holds nothing
    /// yet, with every key gained. A key that left keeps no address in the book.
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
                .rooms
                .keys()
                .filter(|key| *key != listing.key)
                .collect(),
            None => BTreeSet::new(),
        };
        let opened = std::mem::take(&mut self.opened);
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
