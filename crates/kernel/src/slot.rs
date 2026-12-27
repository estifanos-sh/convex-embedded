//! docs/spec/runtime/kernel.yaml, Slotted; docs/spec/sync/keys.yaml, Slot, Recovery

use std::convert::Infallible;

use binding::{CoreEffect, Failure, HostFailure, Writer};
use seal::{CODE, Code, Device, Entropy, Seed};
use storage::{EmbeddedStore, Owed};
use value::{Digest, Domain, Hasher, Hex};
use zeroize::Zeroize as _;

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
    /// docs/spec/storage/durability.md, Marker
    count: u32,
}

/// docs/spec/runtime/kernel.yaml, Slotted
struct Slotted {
    owner: Owner,
    /// docs/spec/sync/keys.yaml, Slot; docs/spec/storage/durability.md, Marker
    marked: bool,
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

/// docs/spec/runtime/kernel.yaml, Slotted
trait Kind {
    type Asked;
    type Cleared;
    type Named;
    type Written;
    type Held;
    /// docs/spec/sync/sealer.yaml, Stood
    type Why;
    /// docs/spec/sync/keys.yaml, Leave
    type Left;
}

/// docs/spec/runtime/kernel.yaml, Slotted
#[derive(Default)]
enum Secret<K: Kind> {
    #[default]
    Unread,
    Asked {
        op: u32,
        of: K::Asked,
    },
    Cleared {
        op: u32,
        of: K::Cleared,
    },
    Owed {
        op: u32,
        of: K::Named,
        value: K::Written,
    },
    Filled {
        op: u32,
        of: K::Named,
        value: K::Written,
    },
    Held {
        of: K::Named,
        value: K::Held,
    },
    /// docs/spec/sync/reclaim.yaml, Fresh
    Absent {
        of: K::Named,
    },
    /// docs/spec/sync/keys.yaml, Resealed; docs/spec/errors/codes.yaml, Invariant
    Failed {
        of: K::Named,
        why: K::Why,
    },
    /// docs/spec/sync/keys.yaml, Leave
    Left {
        op: u32,
        of: K::Left,
        failed: Option<String>,
    },
}

impl<K: Kind> Secret<K> {
    /// docs/spec/runtime/kernel.yaml, Slotted
    fn fill(
        &mut self,
        out: &mut Writer<'_>,
        synced: bool,
        secret: impl FnOnce(&K::Named, &K::Written) -> (String, Vec<u8>, Option<u32>),
    ) -> bool {
        match std::mem::take(self) {
            Self::Owed { op, of, value } => {
                let (name, secret, count) = secret(&of, &value);
                let mut fill = CoreEffect::Fill {
                    op,
                    name,
                    secret,
                    synced,
                    count,
                };
                fill.encode(out);
                if let CoreEffect::Fill { secret, .. } = &mut fill {
                    secret.zeroize();
                }
                *self = Self::Filled { op, of, value };
                true
            }
            other => {
                *self = other;
                false
            }
        }
    }

    fn filled(&mut self, op: u32) -> Option<(K::Named, K::Written)> {
        match std::mem::take(self) {
            Self::Filled {
                op: asked,
                of,
                value,
            } if asked == op => Some((of, value)),
            other => {
                *self = other;
                None
            }
        }
    }

    #[expect(clippy::option_option, reason = "docs/spec/sync/keys.yaml, Leave")]
    fn gone(&mut self, op: u32) -> Option<Option<String>> {
        match std::mem::take(self) {
            Self::Left {
                op: asked, failed, ..
            } if asked == op => Some(failed),
            other => {
                *self = other;
                None
            }
        }
    }

    const fn leaving(&mut self) -> Option<&mut Option<String>> {
        match self {
            Self::Left { failed, .. } => Some(failed),
            _ => None,
        }
    }
}

/// docs/spec/sync/peers.yaml, Members
struct Seated {
    seed: Seed,
    public: [u8; 32],
    proof: Box<[u8; 64]>,
    /// docs/spec/sync/seal.yaml, Published
    published: Box<[u8]>,
    /// docs/spec/storage/durability.md, Marker
    unmarked: Option<u32>,
}

/// docs/spec/sync/keys.yaml, Recovery
struct Sought {
    root: Digest,
    name: String,
    mint: bool,
}

/// docs/spec/sync/sealer.yaml, Stood
enum Broken {
    Refused,
    Seedless(Failure),
}

/// docs/spec/runtime/kernel.yaml, Slotted
enum DeviceKind {}

impl Kind for DeviceKind {
    type Asked = Owner;
    type Cleared = Infallible;
    type Named = Slotted;
    type Written = Seed;
    type Held = Seated;
    type Why = Broken;
    type Left = Owner;
}

/// docs/spec/sync/keys.yaml, Recovery
enum RecoveryKind {}

impl Kind for RecoveryKind {
    type Asked = Sought;
    type Cleared = Sought;
    type Named = Sought;
    type Written = Code;
    type Held = Code;
    type Why = ();
    type Left = ();
}

type State = Secret<DeviceKind>;
type Recovery = Secret<RecoveryKind>;

impl Recovery {
    fn sought(&self) -> Option<&Sought> {
        match self {
            Self::Unread | Self::Left { .. } => None,
            Self::Asked { of, .. }
            | Self::Cleared { of, .. }
            | Self::Owed { of, .. }
            | Self::Filled { of, .. }
            | Self::Held { of, .. }
            | Self::Absent { of }
            | Self::Failed { of, .. } => Some(of),
        }
    }
}

/// docs/spec/runtime/kernel.yaml, Slotted
pub(crate) enum Emptied {
    Nothing,
    /// docs/spec/runtime/kernel.yaml, Slotted
    Left(Result<(), String>),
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
            State::Asked { of, .. } | State::Left { of, .. } => Some(of),
            State::Cleared { of, .. } => match *of {},
            State::Owed { of, .. }
            | State::Filled { of, .. }
            | State::Held { of, .. }
            | State::Absent { of }
            | State::Failed { of, .. } => Some(&of.owner),
        }
    }

    /// docs/spec/runtime/kernel.yaml, Slotted
    fn stands(&self, owner: &Owner, store: &EmbeddedStore) -> bool {
        self.deployment.as_deref() == Some(owner.deployment.as_str())
            && store.identity().named(&owner.key)
    }

    /// docs/spec/runtime/kernel.yaml, Slotted
    #[inline(never)]
    pub(crate) fn stand(
        &mut self,
        store: &EmbeddedStore,
        (broken, budget): (&mut crate::broken::Broken, &mut Owed<()>),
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
            let Some(count) = broken.read(store, budget, |step| step.identity().sends()) else {
                return;
            };
            let owner = Owner {
                deployment: deployment.clone(),
                key: store.identity().key(),
                store: self.store.clone(),
                count,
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
                of: owner,
            };
        }
        // docs/spec/sync/reclaim.yaml, Fresh, Copies
        if matches!(self.state, State::Absent { .. }) {
            if broken
                .read(store, budget, |step| step.identity().fresh())
                .is_none()
            {
                return;
            }
            if let State::Absent { of } = std::mem::take(&mut self.state) {
                self.op = self.op.wrapping_add(1);
                self.state = State::Owed {
                    op: self.op,
                    of,
                    value: Seed::fresh(sealing),
                };
            }
        }
        // docs/spec/storage/durability.md, Marker
        if let State::Held {
            value: Seated {
                unmarked: Some(count),
                ..
            },
            ..
        } = self.state
        {
            let Some(sends) = broken.read(store, budget, |step| step.identity().sends()) else {
                return;
            };
            if sends > count {
                outbox.marker(self.marker(store));
                outbox.mark(sends, 0);
            }
            if let State::Held { value, .. } = &mut self.state {
                value.unmarked = None;
            }
        }
        let held = match &self.state {
            State::Held { of, value } if self.stands(&of.owner, store) => Some(value.public),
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
        let owner = match std::mem::take(&mut self.state) {
            State::Asked { op: asked, of } if asked == op => of,
            state => {
                self.state = state;
                drop(secret.and_then(Seed::take));
                return;
            }
        };
        let owner = Slotted {
            owner,
            marked: marker,
        };
        match (secret, failure) {
            (secret, Some(failure)) => {
                drop(secret.and_then(Seed::take));
                self.fail(owner, Failure::coded(SLOT, failure.message), outbox);
            }
            (Some(secret), None) => match Seed::take(secret) {
                Some(seed) => self.hold(owner, seed, outbox),
                None => self.barren(
                    owner,
                    Failure::coded("EMBEDDED_INVARIANT", "the slot holds no 32-byte seed"),
                    outbox,
                ),
            },
            // docs/spec/sync/reclaim.yaml, Fresh, Copies
            (None, None) => self.state = State::Absent { of: owner },
        }
    }

    /// docs/spec/runtime/kernel.yaml, Slotted
    pub(crate) fn filled(&mut self, op: u32, failure: Option<HostFailure>, outbox: &mut Outbox) {
        if let Some((of, code)) = self.recovery.filled(op) {
            self.recovery = match failure {
                None => Recovery::Held { of, value: code },
                Some(failure) => {
                    drop(code);
                    trace(Failure::coded(SLOT, failure.message), outbox);
                    Recovery::Failed { of, why: () }
                }
            };
        } else if let Some((owner, seed)) = self.state.filled(op) {
            match failure {
                None => self.hold(owner, seed, outbox),
                Some(failure) => {
                    drop(seed);
                    self.fail(owner, Failure::coded(SLOT, failure.message), outbox);
                }
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Slotted
    pub(crate) fn owed(&self) -> usize {
        let device = match &self.state {
            State::Owed { of, .. } => 22 + of.owner.device().len() + 32,
            _ => 0,
        };
        let recovery = match &self.recovery {
            Recovery::Owed { of, .. } => 18 + of.name.len() + 32,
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
        let State::Held {
            of: Slotted { owner, .. },
            ..
        } = &self.state
        else {
            return None;
        };
        if !self.stands(owner, store) {
            return None;
        }
        if self.recovery.sought().map(|of| &of.root) != Some(root) {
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
                of: Sought {
                    root: *root,
                    name,
                    mint,
                },
            };
        }
        if mint
            && matches!(self.recovery, Recovery::Absent { .. })
            && let Recovery::Absent { of } = std::mem::take(&mut self.recovery)
        {
            self.recovery = self.mint(of, sealing);
        }
        match &self.recovery {
            Recovery::Held { value, .. } => Some(value),
            _ => None,
        }
    }

    /// docs/spec/runtime/kernel.yaml, Slotted
    pub(crate) fn renew(&mut self, root: &Digest, outbox: &mut Outbox) {
        let (State::Held { .. }, Recovery::Held { of, .. }) = (&self.state, &self.recovery) else {
            return;
        };
        if of.root != *root {
            return;
        }
        let name = of.name.clone();
        self.op = self.op.wrapping_add(1);
        outbox.effect(&CoreEffect::Empty {
            op: self.op,
            name: name.clone(),
            synced: true,
        });
        self.recovery = Recovery::Cleared {
            op: self.op,
            of: Sought {
                root: *root,
                name,
                mint: true,
            },
        };
    }

    /// docs/spec/runtime/kernel.yaml, Slotted; docs/spec/sync/keys.yaml, Leave
    pub(crate) fn leave(&mut self, outbox: &mut Outbox) {
        if matches!(self.state, State::Left { .. }) {
            return;
        }
        let owner = match std::mem::take(&mut self.state) {
            State::Held { of, .. } => of.owner,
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
            of: (),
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
            of: owner,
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
        let Recovery::Asked { of, .. } = std::mem::take(&mut self.recovery) else {
            return;
        };
        let mut secret = secret;
        self.recovery = match (secret.as_deref(), failure) {
            (_, Some(failure)) => {
                trace(Failure::coded(SLOT, failure.message), outbox);
                Recovery::Failed { of, why: () }
            }
            (Some(held), None)
                if held.len() == 32 && held.get(CODE..) == of.root.get(..32 - CODE) =>
            {
                let mut bytes = [0; CODE];
                bytes.copy_from_slice(held.get(..CODE).unwrap_or(&[0; CODE]));
                let code = Code::new(bytes);
                bytes.zeroize();
                Recovery::Held { of, value: code }
            }
            (Some(_), None) => {
                self.op = self.op.wrapping_add(1);
                outbox.effect(&CoreEffect::Empty {
                    op: self.op,
                    name: of.name.clone(),
                    synced: true,
                });
                Recovery::Cleared { op: self.op, of }
            }
            (None, None) if of.mint => self.mint(of, sealing),
            (None, None) => Recovery::Absent { of },
        };
        if let Some(secret) = secret.as_mut() {
            secret.zeroize();
        }
    }

    fn mint(&mut self, of: Sought, sealing: &mut Entropy) -> Recovery {
        self.op = self.op.wrapping_add(1);
        Recovery::Owed {
            op: self.op,
            of,
            value: Code::fresh(sealing),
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
        if let Some(held) = self.state.gone(op).or_else(|| self.recovery.gone(op)) {
            return self.left(held, failure, outbox);
        }
        match std::mem::take(&mut self.recovery) {
            Recovery::Cleared { op: asked, of } if asked == op => {
                self.recovery = match failure {
                    None if of.mint => self.mint(of, sealing),
                    None => Recovery::Absent { of },
                    Some(failure) => {
                        trace(Failure::coded(SLOT, failure), outbox);
                        Recovery::Failed { of, why: () }
                    }
                };
            }
            recovery => self.recovery = recovery,
        }
        Emptied::Nothing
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
        if let Some(other) = self.state.leaving().or_else(|| self.recovery.leaving()) {
            *other = other.take().or(failed);
            return Emptied::Nothing;
        }
        Emptied::Left(failed.map_or(Ok(()), Err))
    }

    /// docs/spec/runtime/kernel.yaml, Slotted
    pub(crate) fn release(&mut self, out: &mut Writer<'_>) {
        let recovery = self.recovery.fill(out, true, |of, code| {
            let mut secret = Vec::with_capacity(32);
            secret.extend_from_slice(code.bytes());
            secret.extend_from_slice(of.root.get(..32 - CODE).unwrap_or_default());
            (of.name.clone(), secret, None)
        });
        let device = self.state.fill(out, false, |of, seed| {
            (
                of.owner.device(),
                seed.bytes().to_vec(),
                Some(of.owner.count),
            )
        });
        self.sealed |= recovery || device;
    }

    /// docs/spec/runtime/kernel.yaml, Slotted
    pub(crate) fn seed(&self, store: &EmbeddedStore) -> Option<&Seed> {
        match &self.state {
            State::Held { of, value } if self.stands(&of.owner, store) => Some(&value.seed),
            _ => None,
        }
    }

    /// docs/spec/storage/durability.md, Marker; docs/spec/sync/keys.yaml, Slot
    pub(crate) fn marker(&self, store: &EmbeddedStore) -> Option<String> {
        match &self.state {
            State::Held { of, .. } if of.marked && self.stands(&of.owner, store) => {
                Some(of.owner.device())
            }
            _ => None,
        }
    }

    /// docs/spec/runtime/kernel.yaml, Slotted, Loaded
    pub(crate) fn unanswered(&self, store: &EmbeddedStore) -> bool {
        self.deployment.is_some()
            && match &self.state {
                State::Unread | State::Asked { .. } | State::Absent { .. } => true,
                State::Owed { .. } | State::Filled { .. } | State::Left { .. } => false,
                State::Held { of, .. } | State::Failed { of, .. } => !self.stands(&of.owner, store),
                State::Cleared { of, .. } => match *of {},
            }
    }

    /// docs/spec/runtime/kernel.yaml, Slotted
    pub(crate) fn refused(&self, store: &EmbeddedStore) -> bool {
        matches!(&self.state, State::Failed { of, why: Broken::Refused } if self.stands(&of.owner, store))
    }

    /// docs/spec/sync/peers.yaml, Unseated
    pub(crate) fn unseats(&self, store: &EmbeddedStore) -> bool {
        matches!(&self.state, State::Failed { of, .. } if self.stands(&of.owner, store))
    }

    /// docs/spec/sync/sealer.yaml, Stood
    pub(crate) fn seedless(&self, store: &EmbeddedStore) -> Option<&Failure> {
        match &self.state {
            State::Failed {
                of,
                why: Broken::Seedless(failure),
            } if self.stands(&of.owner, store) => Some(failure),
            _ => None,
        }
    }

    /// docs/spec/runtime/kernel.yaml, Slotted
    pub(crate) fn answering(&self, store: &EmbeddedStore) -> bool {
        self.deployment.is_some()
            && self.seed(store).is_none()
            && !matches!(self.state, State::Failed { .. })
    }

    fn hold(&mut self, owner: Slotted, seed: Seed, outbox: &mut Outbox) {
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
        let proof = Box::new(seed.listed(&owner.owner.key));
        self.state = State::Held {
            value: Seated {
                seed,
                public,
                proof,
                published,
                unmarked: Some(owner.owner.count),
            },
            of: owner,
        };
    }

    /// docs/spec/runtime/kernel.yaml, Slotted
    pub(crate) fn listed(&self) -> Option<Listed<'_>> {
        match &self.state {
            State::Held { of, value } if self.told == Some(value.public) => {
                Some((&of.owner.key, &value.public, &value.proof, &value.published))
            }
            _ => None,
        }
    }

    fn fail(&mut self, owner: Slotted, failure: Failure, outbox: &mut Outbox) {
        trace(failure, outbox);
        self.state = State::Failed {
            of: owner,
            why: Broken::Refused,
        };
    }

    /// docs/spec/sync/sealer.yaml, Stood
    fn barren(&mut self, owner: Slotted, failure: Failure, outbox: &mut Outbox) {
        trace(failure.clone(), outbox);
        self.state = State::Failed {
            of: owner,
            why: Broken::Seedless(failure),
        };
    }
}

fn trace(failure: Failure, outbox: &mut Outbox) {
    outbox.effect(&CoreEffect::Trace {
        span: "slot".to_owned(),
        failure,
    });
}
