//! The device's key (docs/spec/sync/keys.yaml, Slot): the Ed25519 seed of the deployment the store
//! was started against and the partition it stands in, kept in the host's secret slot for that
//! deployment's principal. The core asks for it whenever the store stands in a deployment and
//! partition whose slot it has not read, draws a seed from the sealing stream only when the slot
//! answers empty, and has it written once. A slot that fails is not asked again until the store
//! stands in another deployment or partition, or opens again.
//!
//! Beside it, the recovery code's slot of kind `recovery` (docs/spec/sync/keys.yaml, Recovery):
//! read while the keys owe the account's root or a reset, and once an open on the device that
//! added the account's current recovery member, its 32 bytes the code and the first 16 of the
//! root it was minted for; emptied when it names another root, then filled with a fresh code
//! where one is owed, and emptied when the shown code is typed back or the device leaves its
//! account. Both share the one `op` their answers name.

use binding::{CoreEffect, HostFailure, Writer};
use seal::{CODE, Code, Entropy, Seed};
use storage::EmbeddedStore;
use value::{Digest, Domain, Hasher, Hex};
use zeroize::Zeroize as _;

use crate::outbox::Outbox;

/// Whose slot a state is: the deployment's origin, the partition's key, and the store's name
/// relative to its container.
struct Owner {
    deployment: String,
    key: String,
    store: String,
}

impl Owner {
    /// The device slot's name: a digest of its kind, the deployment, the partition's key and the
    /// store's name, so a principal two deployments share holds a key in each and two stores never
    /// share one, and every host can file it under any name it stores.
    fn device(&self) -> String {
        let mut name = Hasher::new(Domain::SEAL_SLOT);
        name.bytes(b"device")
            .bytes(self.deployment.as_bytes())
            .bytes(self.key.as_bytes())
            .bytes(self.store.as_bytes());
        Hex::encode(&name.finish())
    }

    /// The recovery slot's name, of no store, so the user's other devices find it where their
    /// host syncs it (docs/spec/sync/keys.yaml, Slot).
    fn recovery(&self) -> String {
        let mut name = Hasher::new(Domain::SEAL_SLOT);
        name.bytes(b"recovery")
            .bytes(self.deployment.as_bytes())
            .bytes(self.key.as_bytes());
        Hex::encode(&name.finish())
    }
}

#[derive(Default)]
enum State {
    #[default]
    Unread,
    /// The slot of `owner` was asked for under `op`.
    Asked {
        op: u32,
        owner: Owner,
        count: u32,
    },
    /// That slot was empty: `seed`, drawn for it, is written to the slot `name` under `op`, its
    /// `fill` still to be released while `owed`.
    Filled {
        op: u32,
        owner: Owner,
        name: String,
        seed: Seed,
        count: u32,
        owed: bool,
    },
    /// The seed of `owner`, which signs under `public`, and its directory proof for the
    /// partition (docs/spec/sync/peers.yaml, Members).
    Held {
        owner: Owner,
        seed: Seed,
        public: [u8; 32],
        proof: Box<[u8; 64]>,
    },
    Failed {
        owner: Owner,
    },
    /// The device left its account: the slot of `owner` is emptied under `op`, and the next read
    /// finds it absent and fills a fresh device's seed (docs/spec/sync/keys.yaml, Leave).
    Left {
        op: u32,
        owner: Owner,
        failed: Option<String>,
    },
}

/// The recovery code's slot, for the account root `root`.
#[derive(Default)]
enum Recovery {
    #[default]
    Unread,
    /// Asked under `op`; with `mint`, an empty slot is filled with a fresh code.
    Asked {
        op: u32,
        root: Digest,
        name: String,
        mint: bool,
    },
    /// It held a code of another root, or the code a reset replaces, emptied before `mint`.
    Cleared {
        op: u32,
        root: Digest,
        name: String,
        mint: bool,
    },
    /// A fresh `code` written to it, its `fill` still to be released while `owed`.
    Filled {
        op: u32,
        root: Digest,
        name: String,
        code: Code,
        owed: bool,
    },
    Held {
        root: Digest,
        code: Code,
    },
    Absent {
        root: Digest,
    },
    Failed {
        root: Digest,
    },
    /// Emptied with the device's slot as the device leaves its account.
    Left {
        op: u32,
        failed: Option<String>,
    },
}

/// What an `emptied` answer ended for the keys.
pub(crate) enum Emptied {
    Nothing,
    /// Both slots of a device that left its account, or the failure of one.
    Left(Result<(), String>),
}

impl Recovery {
    fn root(&self) -> Option<&Digest> {
        match self {
            Self::Unread | Self::Left { .. } => None,
            Self::Asked { root, .. }
            | Self::Cleared { root, .. }
            | Self::Filled { root, .. }
            | Self::Held { root, .. }
            | Self::Absent { root }
            | Self::Failed { root } => Some(root),
        }
    }
}

#[derive(Default)]
pub(crate) struct Slot {
    state: State,
    recovery: Recovery,
    /// The op of the last `slot` or `fill` asked, which its answer names.
    op: u32,
    /// The public key the host was last told the store holds, none until it was told one.
    told: Option<[u8; 32]>,
    /// The origin of the deployment the host's `start` named last, none before one did: no slot is
    /// asked for before it.
    deployment: Option<String>,
    /// Whether the reply of the turn under way holds the seed of a `fill`, which every edge that
    /// carries it wipes once it read it; cleared as each turn begins.
    pub(crate) sealed: bool,
    /// The store's name relative to its container: the last component of the path it was opened
    /// at, which an update or a reinstall that moves the container keeps.
    store: String,
}

impl Slot {
    /// The slots of the store opened at `path`.
    pub(crate) fn new(path: &str) -> Self {
        Self {
            store: path.rsplit('/').next().unwrap_or(path).to_owned(),
            ..Self::default()
        }
    }

    /// The store was started against the deployment at `origin`, whose slots it stands in from
    /// the end of this turn.
    pub(crate) fn deploy(&mut self, origin: String) {
        self.deployment = Some(origin);
    }

    fn owner(&self) -> Option<&Owner> {
        match &self.state {
            State::Unread => None,
            State::Asked { owner, .. }
            | State::Filled { owner, .. }
            | State::Held { owner, .. }
            | State::Left { owner, .. }
            | State::Failed { owner } => Some(owner),
        }
    }

    /// Whether `owner` is the deployment and partition the store stands in.
    fn stands(&self, owner: &Owner, store: &EmbeddedStore) -> bool {
        self.deployment.as_deref() == Some(owner.deployment.as_str())
            && store.identity().named(&owner.key)
    }

    /// Asks for the slot of the deployment and partition the store stands in, unless it is the one
    /// read or being read, and tells the host the key the store holds there whenever that differs
    /// from what it was last told. A seed being written is let finish first, so no slot is ever
    /// filled twice. Run at the end of every turn, after everything that can move the store.
    #[inline(never)]
    pub(crate) fn stand(&mut self, store: &EmbeddedStore, outbox: &mut Outbox) {
        if let Some(deployment) = &self.deployment
            && !matches!(self.state, State::Filled { .. } | State::Left { .. })
            && !self.owner().is_some_and(|owner| self.stands(owner, store))
        {
            let owner = Owner {
                deployment: deployment.clone(),
                key: store.identity().key(),
                store: self.store.clone(),
            };
            self.recovery = Recovery::Unread;
            match store.rooms().framed() {
                Ok(count) => {
                    self.op = self.op.wrapping_add(1);
                    outbox.effect(&CoreEffect::Slot {
                        op: self.op,
                        name: owner.device(),
                        synced: false,
                        count: Some(count),
                    });
                    self.state = State::Asked {
                        op: self.op,
                        owner,
                        count,
                    };
                }
                Err(error) => self.fail(owner, error.to_string(), outbox),
            }
        }
        let held = match &self.state {
            State::Held { owner, public, .. } if self.stands(owner, store) => Some(*public),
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
        if matches!(self.recovery, Recovery::Asked { op: asked, .. } if asked == op) {
            self.read(secret, failure, sealing, outbox);
            return;
        }
        let (owner, count) = match std::mem::take(&mut self.state) {
            State::Asked {
                op: asked,
                owner,
                count,
            } if asked == op => (owner, count),
            state => {
                self.state = state;
                drop(secret.and_then(Seed::take));
                return;
            }
        };
        match (secret, failure) {
            (secret, Some(failure)) => {
                drop(secret.and_then(Seed::take));
                self.fail(owner, failure.message, outbox);
            }
            (Some(secret), None) => match Seed::take(secret) {
                Some(seed) => self.hold(owner, seed),
                None => self.fail(owner, "the slot holds no 32-byte seed".to_owned(), outbox),
            },
            (None, None) => {
                self.op = self.op.wrapping_add(1);
                self.state = State::Filled {
                    op: self.op,
                    name: owner.device(),
                    owner,
                    seed: Seed::fresh(sealing),
                    count,
                    owed: true,
                };
            }
        }
    }

    /// The fill asked under `op` was written, or failed: a seed whose write failed is wiped, never
    /// used, so no key this device signs with is one its slot lost.
    pub(crate) fn filled(&mut self, op: u32, failure: Option<HostFailure>, outbox: &mut Outbox) {
        if matches!(self.recovery, Recovery::Filled { op: asked, owed: false, .. } if asked == op) {
            if let Recovery::Filled { root, code, .. } = std::mem::take(&mut self.recovery) {
                self.recovery = match failure {
                    None => Recovery::Held { root, code },
                    Some(failure) => {
                        drop(code);
                        trace(failure.message, outbox);
                        Recovery::Failed { root }
                    }
                };
            }
            return;
        }
        match std::mem::take(&mut self.state) {
            State::Filled {
                op: asked,
                owner,
                seed,
                owed: false,
                ..
            } if asked == op => match failure {
                None => self.hold(owner, seed),
                Some(failure) => {
                    drop(seed);
                    self.fail(owner, failure.message, outbox);
                }
            },
            state => self.state = state,
        }
    }

    /// The room the `fill`s still owed take in a reply, 0 when none is.
    pub(crate) fn owed(&self) -> usize {
        let device = match &self.state {
            State::Filled {
                name, owed: true, ..
            } => 22 + name.len() + 32,
            _ => 0,
        };
        let recovery = match &self.recovery {
            Recovery::Filled {
                name, owed: true, ..
            } => 18 + name.len() + 32,
            _ => 0,
        };
        device + recovery
    }

    /// The recovery slot of the store's partition, wanted for the account root `root`: read once,
    /// and its code answered once it holds one minted for that root; with `mint`, as the keys owe
    /// a root or a reset, an empty slot is filled with a fresh code.
    pub(crate) fn recover(
        &mut self,
        root: &Digest,
        mint: bool,
        store: &EmbeddedStore,
        sealing: &mut Entropy,
        outbox: &mut Outbox,
    ) -> Option<&Code> {
        let State::Held { owner, .. } = &self.state else {
            return None;
        };
        if !self.stands(owner, store) {
            return None;
        }
        if self.recovery.root() != Some(root) {
            let name = owner.recovery();
            self.op = self.op.wrapping_add(1);
            outbox.effect(&CoreEffect::Slot {
                op: self.op,
                name: name.clone(),
                synced: true,
                count: None,
            });
            self.recovery = Recovery::Asked {
                op: self.op,
                root: *root,
                name,
                mint,
            };
        }
        if mint && let Recovery::Absent { root } = self.recovery {
            let name = owner.recovery();
            self.recovery = self.mint(root, name, sealing);
        }
        match &self.recovery {
            Recovery::Held { code, .. } => Some(code),
            _ => None,
        }
    }

    /// The code the recovery slot holds for `root`, the one a reset's typed code derived, emptied
    /// and replaced by a fresh one.
    pub(crate) fn renew(&mut self, root: &Digest, outbox: &mut Outbox) {
        let (State::Held { owner, .. }, Recovery::Held { root: held, .. }) =
            (&self.state, &self.recovery)
        else {
            return;
        };
        if held != root {
            return;
        }
        let name = owner.recovery();
        self.op = self.op.wrapping_add(1);
        outbox.effect(&CoreEffect::Empty {
            op: self.op,
            name: name.clone(),
            synced: true,
        });
        self.recovery = Recovery::Cleared {
            op: self.op,
            root: *root,
            name,
            mint: true,
        };
    }

    /// docs/spec/sync/keys.yaml, Leave: the device's slot and its recovery slot emptied, each
    /// under its own `op`; the device's seed is wiped once its slot answers.
    pub(crate) fn leave(&mut self, outbox: &mut Outbox) {
        if matches!(self.state, State::Left { .. }) {
            return;
        }
        let owner = match std::mem::take(&mut self.state) {
            State::Held { owner, .. } => owner,
            state => {
                self.state = state;
                return;
            }
        };
        self.op = self.op.wrapping_add(1);
        // docs/spec/sync/keys.yaml, Leave: the recovery slot is emptied only where its host syncs
        // none, so a leaving device asks its own slot alone.
        outbox.effect(&CoreEffect::Empty {
            op: self.op,
            name: owner.recovery(),
            synced: false,
        });
        self.recovery = Recovery::Left {
            op: self.op,
            failed: None,
        };
        self.op = self.op.wrapping_add(1);
        outbox.effect(&CoreEffect::Empty {
            op: self.op,
            name: owner.device(),
            synced: false,
        });
        self.state = State::Left {
            op: self.op,
            owner,
            failed: None,
        };
    }

    /// The recovery slot read answered: a code minted for the root wanted is held, one of another
    /// root emptied, and an empty slot filled with a fresh code.
    fn read(
        &mut self,
        secret: Option<Vec<u8>>,
        failure: Option<HostFailure>,
        sealing: &mut Entropy,
        outbox: &mut Outbox,
    ) {
        let Recovery::Asked {
            root, name, mint, ..
        } = std::mem::take(&mut self.recovery)
        else {
            return;
        };
        let mut secret = secret;
        self.recovery = match (secret.as_deref(), failure) {
            (_, Some(failure)) => {
                trace(failure.message, outbox);
                Recovery::Failed { root }
            }
            (Some(held), None) if held.len() == 32 && held.get(CODE..) == root.get(..32 - CODE) => {
                let mut bytes = [0; CODE];
                bytes.copy_from_slice(held.get(..CODE).unwrap_or(&[0; CODE]));
                let code = Code::new(bytes);
                bytes.zeroize();
                Recovery::Held { root, code }
            }
            (Some(_), None) => {
                self.op = self.op.wrapping_add(1);
                outbox.effect(&CoreEffect::Empty {
                    op: self.op,
                    name: name.clone(),
                    synced: true,
                });
                Recovery::Cleared {
                    op: self.op,
                    root,
                    name,
                    mint,
                }
            }
            (None, None) if mint => self.mint(root, name, sealing),
            (None, None) => Recovery::Absent { root },
        };
        if let Some(secret) = secret.as_mut() {
            secret.zeroize();
        }
    }

    fn mint(&mut self, root: Digest, name: String, sealing: &mut Entropy) -> Recovery {
        self.op = self.op.wrapping_add(1);
        Recovery::Filled {
            op: self.op,
            root,
            name,
            code: Code::fresh(sealing),
            owed: true,
        }
    }

    /// The `empty` asked under `op` removed the slot, or failed: a stale recovery slot emptied is
    /// filled with a fresh code where one is owed; a shown code's ends its confirmation; and a
    /// leaving device's two end its leaving once both answered.
    pub(crate) fn emptied(
        &mut self,
        op: u32,
        failure: Option<HostFailure>,
        sealing: &mut Entropy,
        outbox: &mut Outbox,
    ) -> Emptied {
        let failure = failure.map(|failure| failure.message);
        if let State::Left {
            op: asked, failed, ..
        } = &mut self.state
            && *asked == op
        {
            let held = failed.take();
            self.state = State::Unread;
            return self.left(held, failure, outbox);
        }
        match std::mem::take(&mut self.recovery) {
            Recovery::Left { op: asked, failed } if asked == op => {
                self.recovery = Recovery::Unread;
                self.left(failed, failure, outbox)
            }
            Recovery::Cleared {
                op: asked,
                root,
                name,
                mint,
            } if asked == op => {
                self.recovery = match failure {
                    None if mint => self.mint(root, name, sealing),
                    None => Recovery::Absent { root },
                    Some(failure) => {
                        trace(failure, outbox);
                        Recovery::Failed { root }
                    }
                };
                Emptied::Nothing
            }
            recovery => {
                self.recovery = recovery;
                Emptied::Nothing
            }
        }
    }

    /// One of a leaving device's two slots answered: its leaving ends once neither is still
    /// emptying, failed if either failed.
    fn left(
        &mut self,
        held: Option<String>,
        failure: Option<String>,
        outbox: &mut Outbox,
    ) -> Emptied {
        let failed = match failure {
            Some(failure) => {
                trace(failure.clone(), outbox);
                held.or(Some(failure))
            }
            None => held,
        };
        if let (State::Left { failed: other, .. }, _) | (_, Recovery::Left { failed: other, .. }) =
            (&mut self.state, &mut self.recovery)
        {
            if other.is_none() {
                *other = failed;
            }
            return Emptied::Nothing;
        }
        Emptied::Left(failed.map_or(Ok(()), Err))
    }

    /// Writes the `fill` still owed into `out`, last in its reply, which keeps [`Self::owed`] bytes
    /// of room for it: the seed's one copy outside the core is that reply, which no later write
    /// moves.
    pub(crate) fn release(&mut self, out: &mut Writer<'_>) {
        self.release_recovery(out);
        let State::Filled {
            op,
            name,
            seed,
            count,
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
            synced: false,
            count: Some(*count),
        };
        fill.encode(out);
        if let CoreEffect::Fill { secret, .. } = &mut fill {
            secret.zeroize();
        }
    }

    fn release_recovery(&mut self, out: &mut Writer<'_>) {
        let Recovery::Filled {
            op,
            root,
            name,
            code,
            owed: owed @ true,
        } = &mut self.recovery
        else {
            return;
        };
        *owed = false;
        self.sealed = true;
        let mut secret = Vec::with_capacity(32);
        secret.extend_from_slice(code.bytes());
        secret.extend_from_slice(root.get(..32 - CODE).unwrap_or_default());
        let mut fill = CoreEffect::Fill {
            op: *op,
            name: std::mem::take(name),
            secret,
            synced: true,
            count: None,
        };
        fill.encode(out);
        if let CoreEffect::Fill { secret, .. } = &mut fill {
            secret.zeroize();
        }
    }

    /// The seed of the deployment and partition the store stands in, once its slot answered it.
    pub(crate) fn seed(&self, store: &EmbeddedStore) -> Option<&Seed> {
        match &self.state {
            State::Held { owner, seed, .. } if self.stands(owner, store) => Some(seed),
            _ => None,
        }
    }

    /// docs/spec/storage/durability.md, Marker
    pub(crate) fn marker(&self, store: &EmbeddedStore) -> Option<String> {
        match &self.state {
            State::Held { owner, .. } if self.stands(owner, store) => Some(owner.device()),
            _ => None,
        }
    }

    /// Whether the slot of the store's partition is still to answer, so a key sealed under it may
    /// yet load.
    pub(crate) fn answering(&self, store: &EmbeddedStore) -> bool {
        self.deployment.is_some()
            && self.seed(store).is_none()
            && !matches!(self.state, State::Failed { .. })
    }

    fn hold(&mut self, owner: Owner, seed: Seed) {
        let public = seed.key();
        let proof = Box::new(seed.listed(&owner.key));
        self.state = State::Held {
            owner,
            seed,
            public,
            proof,
        };
    }

    /// The partition's key, the device's key and its directory proof, as the turn's last
    /// [`Self::stand`] told the host the store holds the key.
    pub(crate) fn listed(&self) -> Option<(&str, &[u8; 32], &[u8; 64])> {
        match &self.state {
            State::Held {
                owner,
                public,
                proof,
                ..
            } if self.told == Some(*public) => Some((&owner.key, public, proof)),
            _ => None,
        }
    }

    fn fail(&mut self, owner: Owner, error: String, outbox: &mut Outbox) {
        trace(error, outbox);
        self.state = State::Failed { owner };
    }
}

fn trace(error: String, outbox: &mut Outbox) {
    outbox.effect(&CoreEffect::Trace {
        span: "slot".to_owned(),
        error,
    });
}
