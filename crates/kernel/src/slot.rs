//! The device's key (docs/spec/sync/keys.yaml, Slot): the Ed25519 seed of the partition the store
//! stands in, kept in the host's secret slot for that partition's principal. The core asks for it
//! whenever the store stands in a partition whose slot it has not read, draws a seed from the
//! sealing stream only when the slot answers empty, and has it written once. A slot that fails is
//! not asked again until the store stands in another partition or opens again.

use binding::{CoreEffect, HostFailure, Writer};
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
    /// That slot was empty: `seed`, drawn for it, is written to the slot `name` under `op`, its
    /// `fill` still to be released while `owed`.
    Filling {
        op: u32,
        key: String,
        name: String,
        seed: Seed,
        owed: bool,
    },
    /// The partition `key`'s seed, which signs under `public`.
    Held {
        key: String,
        seed: Seed,
        public: [u8; 32],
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
    /// The public key the host was last told the store holds, none until it was told one.
    told: Option<[u8; 32]>,
    /// Whether the reply of the turn under way holds the seed of a `fill`, which every edge that
    /// carries it wipes once it read it; cleared as each turn begins.
    pub(crate) sealed: bool,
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
    /// read, and tells the host the key the store holds there whenever that differs from what it
    /// was last told. A seed being written is let finish first, so no slot is ever filled twice.
    /// Run at the end of every turn, after everything that can move the store.
    pub(crate) fn stand(&mut self, store: &EmbeddedStore, outbox: &mut Outbox) {
        if !matches!(self.state, State::Filling { .. })
            && !self.key().is_some_and(|key| store.identity().named(key))
        {
            let key = store.identity().key();
            self.op = self.op.wrapping_add(1);
            outbox.effect(&CoreEffect::Slot {
                op: self.op,
                name: name(&key),
            });
            self.state = State::Reading { op: self.op, key };
        }
        let held = match &self.state {
            State::Held { key, public, .. } if store.identity().named(key) => Some(*public),
            _ => None,
        };
        if held != self.told {
            outbox.effect(&CoreEffect::Keyed {
                key: held.map(|public| public.to_vec()),
            });
            self.told = held;
        }
    }

    /// The slot asked under `op` answered `secret`, or failed; an answer to a read since let go of
    /// is dropped, its secret wiped.
    pub(crate) fn slotted(
        &mut self,
        op: u32,
        secret: Option<Vec<u8>>,
        failure: Option<HostFailure>,
        sealing: &mut Entropy,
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
                Some(seed) => self.hold(key, seed),
                None => self.fail(key, "the slot holds no 32-byte seed".to_owned(), outbox),
            },
            (None, None) => {
                self.op = self.op.wrapping_add(1);
                self.state = State::Filling {
                    op: self.op,
                    name: name(&key),
                    key,
                    seed: Seed::fresh(sealing),
                    owed: true,
                };
            }
        }
    }

    /// The fill asked under `op` was written, or failed: a seed whose write failed is wiped, never
    /// used, so no key this device signs with is one its slot lost.
    pub(crate) fn filled(&mut self, op: u32, failure: Option<HostFailure>, outbox: &mut Outbox) {
        match std::mem::take(&mut self.state) {
            State::Filling {
                op: asked,
                key,
                seed,
                owed: false,
                ..
            } if asked == op => match failure {
                None => self.hold(key, seed),
                Some(failure) => {
                    drop(seed);
                    self.fail(key, failure.message, outbox);
                }
            },
            state => self.state = state,
        }
    }

    /// The room the `fill` still owed takes in a reply, 0 when none is.
    pub(crate) fn owed(&self) -> usize {
        match &self.state {
            State::Filling {
                name, owed: true, ..
            } => 16 + name.len() + 32,
            _ => 0,
        }
    }

    /// Writes the `fill` still owed into `out`, last in its reply, which keeps [`Self::owed`] bytes
    /// of room for it: the seed's one copy outside the core is that reply, which no later write
    /// moves.
    pub(crate) fn release(&mut self, out: &mut Writer<'_>) {
        let State::Filling {
            op,
            name,
            seed,
            owed,
            ..
        } = &mut self.state
        else {
            return;
        };
        if !*owed {
            return;
        }
        *owed = false;
        self.sealed = true;
        let mut fill = CoreEffect::Fill {
            op: *op,
            name: std::mem::take(name),
            secret: seed.bytes().to_vec(),
        };
        fill.encode(out);
        if let CoreEffect::Fill { secret, .. } = &mut fill {
            secret.zeroize();
        }
    }

    /// The seed of the partition the store stands in, once its slot answered it.
    pub(crate) fn seed(&self, store: &EmbeddedStore) -> Option<&Seed> {
        match &self.state {
            State::Held { key, seed, .. } if store.identity().named(key) => Some(seed),
            _ => None,
        }
    }

    fn hold(&mut self, key: String, seed: Seed) {
        let public = seed.key();
        self.state = State::Held { key, seed, public };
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
