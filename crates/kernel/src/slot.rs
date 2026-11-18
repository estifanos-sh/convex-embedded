//! The device's key (docs/spec/sync/keys.yaml, Slot): the Ed25519 seed of the partition the store
//! stands in, kept in the host's secret slot for that partition's principal. The core asks for it
//! whenever the store stands in a partition whose slot it has not read, draws a seed from the
//! sealing stream only when the slot answers empty, and has it written once. A slot that fails is
//! not asked again until the store stands in another partition or opens again.

use binding::{CoreEffect, HostFailure};
use seal::{Entropy, Seed};
use storage::EmbeddedStore;
use value::{Domain, Hex};
use zeroize::Zeroize as _;

use crate::outbox::Outbox;

#[derive(Default)]
enum State {
    #[default]
    Unread,
    /// The slot of the partition `key` was asked for under `op`.
    Reading {
        op: u32,
        key: String,
    },
    /// That slot was empty: `seed`, drawn for it, is being written under `op`.
    Filling {
        op: u32,
        key: String,
        seed: Seed,
    },
    Held {
        key: String,
        seed: Seed,
    },
    Failed {
        key: String,
    },
}

#[derive(Default)]
pub(crate) struct Slot {
    state: State,
    /// The op of the last `slot` or `fill` asked, which its answer names.
    op: u32,
}

impl Slot {
    fn key(&self) -> Option<&str> {
        match &self.state {
            State::Unread => None,
            State::Reading { key, .. }
            | State::Filling { key, .. }
            | State::Held { key, .. }
            | State::Failed { key } => Some(key),
        }
    }

    /// Asks for the slot of the partition the store stands in, unless it is the one read or being
    /// read. A seed being written is let finish first, so no slot is ever filled twice.
    pub(crate) fn stand(&mut self, store: &EmbeddedStore, outbox: &mut Outbox) {
        if matches!(self.state, State::Filling { .. })
            || self.key().is_some_and(|key| store.identity().named(key))
        {
            return;
        }
        let key = store.identity().key();
        self.op = self.op.wrapping_add(1);
        outbox.effect(&CoreEffect::Slot {
            op: self.op,
            name: name(&key),
        });
        self.state = State::Reading { op: self.op, key };
    }

    /// The slot asked under `op` answered `secret`, or failed; an answer to a read since let go of
    /// is dropped.
    pub(crate) fn slotted(
        &mut self,
        op: u32,
        secret: Option<Vec<u8>>,
        failure: Option<HostFailure>,
        sealing: &mut Entropy,
        store: &EmbeddedStore,
        outbox: &mut Outbox,
    ) {
        let key = match std::mem::take(&mut self.state) {
            State::Reading { op: asked, key } if asked == op => key,
            state => {
                self.state = state;
                drop(secret.and_then(Seed::take));
                return;
            }
        };
        match (secret, failure) {
            (secret, Some(failure)) => {
                drop(secret.and_then(Seed::take));
                self.fail(key, failure.message, outbox);
            }
            (Some(secret), None) => match Seed::take(secret) {
                Some(seed) => self.hold(key, seed, store, outbox),
                None => self.fail(key, "the slot holds no 32-byte seed".to_owned(), outbox),
            },
            (None, None) => {
                let seed = Seed::fresh(sealing);
                self.op = self.op.wrapping_add(1);
                let mut fill = CoreEffect::Fill {
                    op: self.op,
                    name: name(&key),
                    secret: seed.bytes().to_vec(),
                };
                outbox.effect(&fill);
                if let CoreEffect::Fill { secret, .. } = &mut fill {
                    secret.zeroize();
                }
                self.state = State::Filling {
                    op: self.op,
                    key,
                    seed,
                };
            }
        }
    }

    /// The fill asked under `op` was written, or failed: a seed whose write failed is wiped, never
    /// used, so no key this device signs with is one its slot lost.
    pub(crate) fn filled(
        &mut self,
        op: u32,
        failure: Option<HostFailure>,
        store: &EmbeddedStore,
        outbox: &mut Outbox,
    ) {
        match std::mem::take(&mut self.state) {
            State::Filling {
                op: asked,
                key,
                seed,
            } if asked == op => match failure {
                None => self.hold(key, seed, store, outbox),
                Some(failure) => {
                    drop(seed);
                    self.fail(key, failure.message, outbox);
                }
            },
            state => self.state = state,
        }
    }

    /// The seed of the partition the store stands in, once its slot answered it.
    pub(crate) fn seed(&self, store: &EmbeddedStore) -> Option<&Seed> {
        match &self.state {
            State::Held { key, seed } if store.identity().named(key) => Some(seed),
            _ => None,
        }
    }

    /// Holds `seed` for the partition `key`, named to the host only while the store still stands
    /// in it: a partition left while its slot answered is read again by the next stand.
    fn hold(&mut self, key: String, seed: Seed, store: &EmbeddedStore, outbox: &mut Outbox) {
        if store.identity().named(&key) {
            outbox.effect(&CoreEffect::Keyed {
                key: seed.key().to_vec(),
            });
        }
        self.state = State::Held { key, seed };
    }

    fn fail(&mut self, key: String, error: String, outbox: &mut Outbox) {
        outbox.effect(&CoreEffect::Trace {
            span: "slot".to_owned(),
            error,
        });
        self.state = State::Failed { key };
    }
}

/// The slot's name: a digest of the partition's key, so every host can file it under any name it
/// stores.
fn name(key: &str) -> String {
    Hex::encode(&Domain::SEAL_SLOT.hash(key.as_bytes()))
}
