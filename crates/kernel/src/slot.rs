//! docs/spec/runtime/kernel.yaml, Slotted; docs/spec/sync/keys.yaml, Slot, Recovery

use binding::{CoreEffect, Failure, HostFailure, Writer};
use seal::{CODE, Code, Device, Entropy, Seed};
use storage::{EmbeddedStore, Owed};
use value::{Digest, Domain, Hasher, Hex};
use zeroize::Zeroize as _;

use crate::broken::Broken;
use crate::outbox::Outbox;

/// docs/spec/runtime/kernel.yaml, Slotted
const SLOT: &str = "EMBEDDED_STORAGE";

/// docs/spec/sync/peers.yaml, Members; docs/spec/sync/seal.yaml, Published
pub(crate) type Listed<'a> = (&'a str, &'a [u8; 32], &'a [u8; 64], &'a [u8]);

/// docs/spec/runtime/kernel.yaml, Slotted
struct Owner {
    deployment: String,
    key: String,
    store: String,
}

impl Owner {
    /// docs/spec/runtime/kernel.yaml, Slotted
    fn device(&self) -> String {
        let mut name = Hasher::new(Domain::SEAL_SLOT);
        name.bytes(b"device")
            .bytes(self.deployment.as_bytes())
            .bytes(self.key.as_bytes())
            .bytes(self.store.as_bytes());
        Hex::encode(&name.finish())
    }

    /// docs/spec/runtime/kernel.yaml, Slotted; docs/spec/sync/keys.yaml, Slot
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
    /// docs/spec/runtime/kernel.yaml, Slotted
    Asked {
        op: u32,
        owner: Owner,
        count: u32,
    },
    /// docs/spec/runtime/kernel.yaml, Slotted
    Owed {
        op: u32,
        owner: Owner,
        seed: Seed,
        count: u32,
        /// docs/spec/sync/keys.yaml, Slot; docs/spec/storage/durability.md, Marker
        marked: bool,
    },
    /// docs/spec/runtime/kernel.yaml, Slotted
    Filled {
        op: u32,
        owner: Owner,
        seed: Seed,
        count: u32,
        /// docs/spec/sync/keys.yaml, Slot; docs/spec/storage/durability.md, Marker
        marked: bool,
    },
    /// docs/spec/runtime/kernel.yaml, Slotted; docs/spec/sync/peers.yaml, Members
    Held {
        owner: Owner,
        seed: Seed,
        public: [u8; 32],
        proof: Box<[u8; 64]>,
        /// docs/spec/sync/seal.yaml, Published
        published: Box<[u8]>,
        /// docs/spec/storage/durability.md, Marker
        unmarked: Option<u32>,
        /// docs/spec/sync/keys.yaml, Slot; docs/spec/storage/durability.md, Marker
        marked: bool,
    },
    Failed {
        owner: Owner,
    },
    /// docs/spec/sync/keys.yaml, Resealed; docs/spec/errors/codes.yaml, Invariant
    Seedless {
        owner: Owner,
        failure: Failure,
    },
    /// docs/spec/runtime/kernel.yaml, Slotted; docs/spec/sync/reclaim.yaml, Fresh
    Empty {
        owner: Owner,
        count: u32,
        /// docs/spec/sync/keys.yaml, Slot; docs/spec/storage/durability.md, Marker
        marked: bool,
    },
    /// docs/spec/runtime/kernel.yaml, Slotted; docs/spec/sync/keys.yaml, Leave
    Left {
        op: u32,
        owner: Owner,
        failed: Option<String>,
    },
}

/// docs/spec/runtime/kernel.yaml, Slotted
#[derive(Default)]
enum Recovery {
    #[default]
    Unread,
    /// docs/spec/runtime/kernel.yaml, Slotted
    Asked {
        op: u32,
        root: Digest,
        name: String,
        mint: bool,
    },
    /// docs/spec/runtime/kernel.yaml, Slotted
    Cleared {
        op: u32,
        root: Digest,
        name: String,
        mint: bool,
    },
    /// docs/spec/runtime/kernel.yaml, Slotted
    Owed {
        op: u32,
        root: Digest,
        name: String,
        code: Code,
    },
    /// docs/spec/runtime/kernel.yaml, Slotted
    Filled {
        op: u32,
        root: Digest,
        code: Code,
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
    /// docs/spec/runtime/kernel.yaml, Slotted
    Left {
        op: u32,
        failed: Option<String>,
    },
}

/// docs/spec/runtime/kernel.yaml, Slotted
pub(crate) enum Emptied {
    Nothing,
    /// docs/spec/runtime/kernel.yaml, Slotted
    Left(Result<(), String>),
}

impl Recovery {
    fn root(&self) -> Option<&Digest> {
        match self {
            Self::Unread | Self::Left { .. } => None,
            Self::Asked { root, .. }
            | Self::Cleared { root, .. }
            | Self::Owed { root, .. }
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
    /// docs/spec/runtime/kernel.yaml, Slotted
    op: u32,
    /// docs/spec/runtime/kernel.yaml, Slotted
    told: Option<[u8; 32]>,
    /// docs/spec/runtime/kernel.yaml, Slotted
    deployment: Option<String>,
    /// docs/spec/runtime/kernel.yaml, Slotted
    pub(crate) sealed: bool,
    /// docs/spec/runtime/kernel.yaml, Slotted
    store: String,
}

impl Slot {
    /// docs/spec/runtime/kernel.yaml, Slotted; docs/spec/runtime/host.yaml, Selected
    pub(crate) fn new(name: &str) -> Self {
        Self {
            store: name.to_owned(),
            ..Self::default()
        }
    }

    /// docs/spec/runtime/kernel.yaml, Slotted
    pub(crate) fn deploy(&mut self, origin: String) {
        self.deployment = Some(origin);
    }

    /// docs/spec/fields/ids.yaml, Owner
    pub(crate) const fn told(&self) -> Option<[u8; 32]> {
        self.told
    }

    fn owner(&self) -> Option<&Owner> {
        match &self.state {
            State::Unread => None,
            State::Asked { owner, .. }
            | State::Empty { owner, .. }
            | State::Owed { owner, .. }
            | State::Filled { owner, .. }
            | State::Held { owner, .. }
            | State::Left { owner, .. }
            | State::Failed { owner }
            | State::Seedless { owner, .. } => Some(owner),
        }
    }

    /// docs/spec/runtime/kernel.yaml, Slotted
    fn stands(&self, owner: &Owner, store: &EmbeddedStore) -> bool {
        self.deployment.as_deref() == Some(owner.deployment.as_str())
            && store.standing().named(&owner.key)
    }

    /// docs/spec/runtime/kernel.yaml, Slotted
    #[inline(never)]
    pub(crate) fn stand(
        &mut self,
        store: &EmbeddedStore,
        (broken, budget): (&mut Broken, &mut Owed<()>),
        sealing: &mut Entropy,
        outbox: &mut Outbox,
    ) {
        if let Some(deployment) = &self.deployment
            && !matches!(
                self.state,
                State::Owed { .. } | State::Filled { .. } | State::Left { .. }
            )
            && !self.owner().is_some_and(|owner| self.stands(owner, store))
        {
            let owner = Owner {
                deployment: deployment.clone(),
                key: store.standing().key(),
                store: self.store.clone(),
            };
            let Some(count) = broken.read(store, budget, |step| step.replica().sends()) else {
                return;
            };
            self.recovery = Recovery::Unread;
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
        // docs/spec/sync/reclaim.yaml, Fresh, Copies
        if matches!(self.state, State::Empty { .. }) {
            if broken
                .read(store, budget, |step| step.replica().fresh())
                .is_none()
            {
                return;
            }
            if let State::Empty {
                owner,
                count,
                marked,
            } = std::mem::take(&mut self.state)
            {
                self.op = self.op.wrapping_add(1);
                self.state = State::Owed {
                    op: self.op,
                    owner,
                    seed: Seed::fresh(sealing),
                    count,
                    marked,
                };
            }
        }
        // docs/spec/storage/durability.md, Marker
        if let State::Held {
            unmarked: Some(count),
            ..
        } = self.state
        {
            let Some(sends) = broken.read(store, budget, |step| step.replica().sends()) else {
                return;
            };
            if sends > count {
                outbox.marker(self.marker(store));
                outbox.mark(sends, 0);
            }
            if let State::Held { unmarked, .. } = &mut self.state {
                *unmarked = None;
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

    /// docs/spec/runtime/kernel.yaml, Slotted
    pub(crate) fn slotted(
        &mut self,
        op: u32,
        (secret, failure, marker): (Option<Vec<u8>>, Option<HostFailure>, bool),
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
                self.fail(owner, Failure::coded(SLOT, failure.message), outbox);
            }
            (Some(secret), None) => match Seed::take(secret) {
                Some(seed) => self.hold((owner, seed, count, marker), outbox),
                None => self.barren(
                    owner,
                    Failure::coded("EMBEDDED_INVARIANT", "the slot holds no 32-byte seed"),
                    outbox,
                ),
            },
            // docs/spec/sync/reclaim.yaml, Fresh, Copies
            (None, None) => {
                self.state = State::Empty {
                    owner,
                    count,
                    marked: marker,
                };
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Slotted
    pub(crate) fn filled(&mut self, op: u32, failure: Option<HostFailure>, outbox: &mut Outbox) {
        if matches!(self.recovery, Recovery::Filled { op: asked, .. } if asked == op) {
            if let Recovery::Filled { root, code, .. } = std::mem::take(&mut self.recovery) {
                self.recovery = match failure {
                    None => Recovery::Held { root, code },
                    Some(failure) => {
                        drop(code);
                        trace(Failure::coded(SLOT, failure.message), outbox);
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
                count,
                marked,
            } if asked == op => match failure {
                None => self.hold((owner, seed, count, marked), outbox),
                Some(failure) => {
                    drop(seed);
                    self.fail(owner, Failure::coded(SLOT, failure.message), outbox);
                }
            },
            state => self.state = state,
        }
    }

    /// docs/spec/runtime/kernel.yaml, Slotted
    pub(crate) fn owed(&self) -> usize {
        let device = match &self.state {
            State::Owed { owner, .. } => 22 + owner.device().len() + 32,
            _ => 0,
        };
        let recovery = match &self.recovery {
            Recovery::Owed { name, .. } => 18 + name.len() + 32,
            _ => 0,
        };
        device + recovery
    }

    /// docs/spec/runtime/kernel.yaml, Slotted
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

    /// docs/spec/runtime/kernel.yaml, Slotted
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

    /// docs/spec/runtime/kernel.yaml, Slotted; docs/spec/sync/keys.yaml, Leave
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
        // docs/spec/runtime/kernel.yaml, Slotted; docs/spec/sync/keys.yaml, Leave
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

    /// docs/spec/runtime/kernel.yaml, Slotted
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
                trace(Failure::coded(SLOT, failure.message), outbox);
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
        Recovery::Owed {
            op: self.op,
            root,
            name,
            code: Code::fresh(sealing),
        }
    }

    /// docs/spec/runtime/kernel.yaml, Slotted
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
                        trace(Failure::coded(SLOT, failure), outbox);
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

    /// docs/spec/runtime/kernel.yaml, Slotted
    fn left(
        &mut self,
        held: Option<String>,
        failure: Option<String>,
        outbox: &mut Outbox,
    ) -> Emptied {
        let failed = match failure {
            Some(failure) => {
                trace(Failure::coded(SLOT, failure.clone()), outbox);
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

    /// docs/spec/runtime/kernel.yaml, Slotted
    pub(crate) fn release(&mut self, out: &mut Writer<'_>) {
        self.release_recovery(out);
        let state = std::mem::take(&mut self.state);
        let State::Owed {
            op,
            owner,
            seed,
            count,
            marked,
        } = state
        else {
            self.state = state;
            return;
        };
        self.sealed = true;
        let mut fill = CoreEffect::Fill {
            op,
            name: owner.device(),
            secret: seed.bytes().to_vec(),
            synced: false,
            count: Some(count),
        };
        fill.encode(out);
        if let CoreEffect::Fill { secret, .. } = &mut fill {
            secret.zeroize();
        }
        self.state = State::Filled {
            op,
            owner,
            seed,
            count,
            marked,
        };
    }

    fn release_recovery(&mut self, out: &mut Writer<'_>) {
        let recovery = std::mem::take(&mut self.recovery);
        let Recovery::Owed {
            op,
            root,
            name,
            code,
        } = recovery
        else {
            self.recovery = recovery;
            return;
        };
        self.sealed = true;
        let mut secret = Vec::with_capacity(32);
        secret.extend_from_slice(code.bytes());
        secret.extend_from_slice(root.get(..32 - CODE).unwrap_or_default());
        let mut fill = CoreEffect::Fill {
            op,
            name,
            secret,
            synced: true,
            count: None,
        };
        fill.encode(out);
        if let CoreEffect::Fill { secret, .. } = &mut fill {
            secret.zeroize();
        }
        self.recovery = Recovery::Filled { op, root, code };
    }

    /// docs/spec/runtime/kernel.yaml, Slotted
    pub(crate) fn seed(&self, store: &EmbeddedStore) -> Option<&Seed> {
        match &self.state {
            State::Held { owner, seed, .. } if self.stands(owner, store) => Some(seed),
            _ => None,
        }
    }

    /// docs/spec/storage/durability.md, Marker; docs/spec/sync/keys.yaml, Slot
    pub(crate) fn marker(&self, store: &EmbeddedStore) -> Option<String> {
        match &self.state {
            State::Held {
                owner,
                marked: true,
                ..
            } if self.stands(owner, store) => Some(owner.device()),
            _ => None,
        }
    }

    /// docs/spec/runtime/kernel.yaml, Slotted, Loaded
    pub(crate) fn unanswered(&self, store: &EmbeddedStore) -> bool {
        self.deployment.is_some()
            && match &self.state {
                State::Unread | State::Asked { .. } | State::Empty { .. } => true,
                State::Owed { .. } | State::Filled { .. } | State::Left { .. } => false,
                State::Held { owner, .. }
                | State::Failed { owner }
                | State::Seedless { owner, .. } => !self.stands(owner, store),
            }
    }

    /// docs/spec/runtime/kernel.yaml, Slotted
    pub(crate) fn refused(&self, store: &EmbeddedStore) -> bool {
        matches!(&self.state, State::Failed { owner } if self.stands(owner, store))
    }

    /// docs/spec/sync/peers.yaml, Unseated
    pub(crate) fn unseats(&self, store: &EmbeddedStore) -> bool {
        matches!(&self.state, State::Failed { owner } | State::Seedless { owner, .. } if self.stands(owner, store))
    }

    /// docs/spec/sync/sealer.yaml, Stood
    pub(crate) fn seedless(&self, store: &EmbeddedStore) -> Option<&Failure> {
        match &self.state {
            State::Seedless { owner, failure } if self.stands(owner, store) => Some(failure),
            _ => None,
        }
    }

    /// docs/spec/runtime/kernel.yaml, Slotted
    pub(crate) fn answering(&self, store: &EmbeddedStore) -> bool {
        self.deployment.is_some()
            && self.seed(store).is_none()
            && !matches!(self.state, State::Failed { .. } | State::Seedless { .. })
    }

    fn hold(
        &mut self,
        (owner, seed, count, marked): (Owner, Seed, u32, bool),
        outbox: &mut Outbox,
    ) {
        let published = match Device::new(seed.bytes()) {
            Ok(device) => {
                let mut out = value::Writer::new();
                device.holder().published().encode(&mut out);
                out.finish().into_boxed_slice()
            }
            Err(error) => {
                return self.barren(
                    owner,
                    Failure::coded("EMBEDDED_INVARIANT", error.to_string()),
                    outbox,
                );
            }
        };
        let public = seed.key();
        let proof = Box::new(seed.listed(&owner.key));
        self.state = State::Held {
            owner,
            seed,
            public,
            proof,
            published,
            unmarked: Some(count),
            marked,
        };
    }

    /// docs/spec/runtime/kernel.yaml, Slotted
    pub(crate) fn listed(&self) -> Option<Listed<'_>> {
        match &self.state {
            State::Held {
                owner,
                public,
                proof,
                published,
                ..
            } if self.told == Some(*public) => Some((&owner.key, public, proof, published)),
            _ => None,
        }
    }

    fn fail(&mut self, owner: Owner, failure: Failure, outbox: &mut Outbox) {
        trace(failure, outbox);
        self.state = State::Failed { owner };
    }

    /// docs/spec/sync/sealer.yaml, Stood
    fn barren(&mut self, owner: Owner, failure: Failure, outbox: &mut Outbox) {
        trace(failure.clone(), outbox);
        self.state = State::Seedless { owner, failure };
    }
}

fn trace(failure: Failure, outbox: &mut Outbox) {
    outbox.effect(&CoreEffect::Trace {
        span: "slot".to_owned(),
        failure,
    });
}
