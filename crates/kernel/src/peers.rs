//! The device's session members (docs/spec/sync/peers.yaml, Members, Book): the core hands the
//! replication driver what its directory row says while the host's endpoint is open, and derives
//! the wanted set from the book's members of the partition the store stands in, less itself. The
//! set is derived again only on an event: the endpoint opening or closing, a directory answer that
//! moved the book, or the key or partition changing.

use std::collections::BTreeSet;

use binding::CoreEffect;
use remote::Listing;
use storage::{EmbeddedStore, StorageError};

use crate::outbox::Outbox;
use crate::slot::Slot;

/// The host's endpoint, open at its home relay when it has one.
#[derive(Default)]
enum Endpoint {
    #[default]
    Closed,
    Open {
        relay: Option<String>,
    },
}

#[derive(Default)]
pub(crate) struct Peers {
    endpoint: Endpoint,
    /// What the device's directory row says, none while the endpoint is closed or the key unheld.
    listing: Option<Listing>,
    /// The peers this device wants to dial, the only keys the book holds addresses for.
    wanted: BTreeSet<[u8; 32]>,
    /// The endpoint opened since the last derive, which browses again whatever the set.
    opened: bool,
    /// Something the set derives from moved since the last derive.
    stale: bool,
}

impl Peers {
    /// The host's endpoint opened at `relay`, or closed.
    pub(crate) fn endpoint(&mut self, open: bool, relay: Option<String>) {
        self.opened |= open;
        self.endpoint = if open {
            Endpoint::Open { relay }
        } else {
            Endpoint::Closed
        };
        self.stale = true;
    }

    pub(crate) fn wants(&self, key: &[u8; 32]) -> bool {
        self.wanted.contains(key)
    }

    /// A directory answer moved the book's members.
    pub(crate) fn moved(&mut self, moved: bool) {
        self.stale |= moved;
    }

    /// What the device's directory row says now: the endpoint's relay, and the key and proof of
    /// the slot of the deployment and partition the store stands in.
    pub(crate) fn listing(&self) -> Option<&Listing> {
        self.listing.as_ref()
    }

    /// Takes the endpoint's relay and the slot as they stand at the end of the turn; answers
    /// whether the listing moved.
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
            self.listing = listed.map(|(principal, key, proof, relay)| Listing {
                principal: principal.to_owned(),
                key: *key,
                proof: *proof,
                relay: relay.clone(),
            });
            self.stale = true;
        }
        !same
    }

    /// Run at the end of every open turn, after the slot stood: takes the listing, and derives
    /// the wanted set when an event moved what it derives from, a set that moved answered with
    /// `browse` naming the keys it gained and lost, and an endpoint that opened, whose browse holds
    /// nothing yet, with every key gained. Answers whether the listing moved, which the next turn
    /// hands the driver.
    pub(crate) fn turn(
        &mut self,
        store: &EmbeddedStore,
        slot: &Slot,
        outbox: &mut Outbox,
    ) -> Result<bool, StorageError> {
        let moved = self.list(slot);
        if !self.stale && !self.opened {
            return Ok(moved);
        }
        self.stale = false;
        let wanted: BTreeSet<[u8; 32]> = match &self.listing {
            Some(listing) => store
                .book()
                .wanted(&listing.principal)?
                .into_iter()
                .filter(|key| *key != listing.key)
                .collect(),
            None => BTreeSet::new(),
        };
        let opened = std::mem::take(&mut self.opened);
        if wanted == self.wanted && !opened {
            return Ok(moved);
        }
        for left in self.wanted.difference(&wanted) {
            store.book().found(left, &[])?;
        }
        let (add, drop) = if opened {
            (wanted.iter().flatten().copied().collect(), Vec::new())
        } else {
            (
                wanted.difference(&self.wanted).flatten().copied().collect(),
                self.wanted.difference(&wanted).flatten().copied().collect(),
            )
        };
        self.wanted = wanted;
        outbox.effect(&CoreEffect::Browse { add, drop });
        Ok(moved)
    }
}
