//! docs/spec/sync/keys.yaml, Ordered, Borne

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use remote::{KeyringAnswer, KeyringAppend};
use seal::layout::{Entry, Name, Op};
use storage::{KeyringProposed, KeyringUnsent, KeyringsHeld, StorageError};
use value::{Digest, Hex, Object, Value};

use super::keys::{kept_calls, unfiled_row};
use super::queue::Queue;

/// docs/spec/sync/sealer.yaml, Turn
const APART: u64 = 1 << 63;

const APPEND: &str = "_embedded/keyrings:append";

type Carrier = (String, String);

/// docs/spec/sync/keys.yaml, Borne
struct Root {
    carrier: Carrier,
    calls: Vec<Object>,
}

/// docs/spec/sync/keys.yaml, Borne
enum Carried {
    Rides(Carrier),
    Alone,
    Waits,
    Refused,
}

/// docs/spec/sync/keys.yaml, Borne
#[derive(Default)]
struct Held {
    outboxed: Option<BTreeSet<Carrier>>,
}

/// docs/spec/sync/keys.yaml, Ordered
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sent {
    Taken,
    Refused,
    Unanswered,
}

/// docs/spec/sync/keys.yaml, Ordered
pub(crate) struct Unsent {
    partition: String,
    sending: BTreeMap<u64, (KeyringUnsent, Vec<u8>, Option<Carrier>)>,
    again: VecDeque<(KeyringUnsent, Vec<u8>)>,
    /// docs/spec/sync/keys.yaml, Ordered
    refused: Vec<(KeyringUnsent, Vec<u8>)>,
    appends: Vec<KeyringAppend>,
    next: u64,
    /// docs/spec/sync/keys.yaml, Borne
    roots: BTreeMap<Digest, Root>,
    /// docs/spec/sync/keys.yaml, Borne
    flying: BTreeMap<u64, Digest>,
    /// docs/spec/sync/keys.yaml, Borne
    flown: BTreeSet<Digest>,
    /// docs/spec/sync/keys.yaml, Borne
    owed: BTreeSet<Digest>,
    /// docs/spec/sync/keys.yaml, Ordered; docs/spec/storage/end.md, Failed
    unkept: Vec<KeyringUnsent>,
    /// docs/spec/sync/sealer.yaml, Turn; docs/spec/storage/end.md, Failed
    untold: bool,
}

impl Unsent {
    /// docs/spec/sync/keys.yaml, Ordered, Borne
    pub(crate) fn open(store: &storage::Step<'_>, partition: &str) -> Result<Self, StorageError> {
        let held = store.keyrings().held(partition)?;
        let bytes: BTreeMap<([u8; 32], [u8; 16], String), Vec<u8>> = held
            .senders
            .into_iter()
            .map(|sender| ((sender.root, sender.key, sender.sender), sender.bytes))
            .collect();
        let user = super::principal(store)?;
        let mut roots = BTreeMap::new();
        for proposed in held.proposed.into_values() {
            if let Some((root, carried)) = Self::borne(store, user.as_deref(), proposed)? {
                roots.insert(root, carried);
            }
        }
        let mut unsent = Self {
            partition: partition.to_owned(),
            sending: BTreeMap::new(),
            again: VecDeque::new(),
            refused: Vec::new(),
            appends: Vec::new(),
            next: 0,
            owed: roots.keys().copied().collect(),
            roots,
            flying: BTreeMap::new(),
            flown: BTreeSet::new(),
            unkept: Vec::new(),
            untold: false,
        };
        let mut gone = Vec::new();
        for record in held.unsent {
            match bytes.get(&(record.root, record.key, record.sender.clone())) {
                Some(bytes) => unsent.again.push_back((record, bytes.clone())),
                None => gone.push(record),
            }
        }
        if !gone.is_empty() {
            store.keyrings().keep(
                partition,
                &KeyringsHeld {
                    sent: gone,
                    ..KeyringsHeld::default()
                },
            )?;
        }
        Ok(unsent)
    }

    /// docs/spec/sync/keys.yaml, Borne
    fn borne(
        store: &storage::Step<'_>,
        user: Option<&str>,
        proposed: KeyringProposed,
    ) -> Result<Option<(Digest, Root)>, StorageError> {
        let KeyringProposed {
            root,
            append,
            entries,
            owed,
            staged,
        } = proposed;
        let first = entries
            .first()
            .and_then(|entry| seal::read(&entry.bytes, Entry::decode).ok());
        let Some(Op::Root {
            name: Name::Row { table, row, .. },
            ..
        }) = first.map(|entry| entry.body.op)
        else {
            return Ok(None);
        };
        let calls = kept_calls(&staged, &append);
        let Some(calls) = calls else {
            return Ok(None);
        };
        let carrier = if unfiled_row(store, &table, &row)? {
            Some((table, row))
        } else {
            let mut found = None;
            for each in owed {
                if !each.removed
                    && user == Some(each.user.as_str())
                    && unfiled_row(store, &each.members, &each.member)?
                {
                    found = Some((each.members, each.member));
                    break;
                }
            }
            found
        };
        Ok(carrier.map(|carrier| (root, Root { carrier, calls })))
    }

    /// docs/spec/sync/keys.yaml, Borne, Ordered
    fn carried(
        &self,
        store: &storage::Step<'_>,
        (queue, held): (&Queue, &mut Held),
        root: &Digest,
    ) -> Result<Carried, StorageError> {
        let Some(Root { carrier, .. }) = self.roots.get(root) else {
            return Ok(Carried::Alone);
        };
        if !unfiled_row(store, &carrier.0, &carrier.1)? {
            return Ok(Carried::Alone);
        }
        if queue.holds(carrier) {
            return Ok(Carried::Rides(carrier.clone()));
        }
        let outboxed = match &mut held.outboxed {
            Some(outboxed) => outboxed,
            None => held.outboxed.insert(store.outbox().inserted()?),
        };
        Ok(if outboxed.contains(carrier) {
            Carried::Waits
        } else {
            Carried::Refused
        })
    }

    fn call(&mut self, args: Object, carried: Option<Carrier>) -> u64 {
        self.next += 1;
        let id = APART | self.next;
        self.appends.push(KeyringAppend {
            id,
            path: APPEND,
            args,
            carried,
        });
        id
    }

    fn send(&mut self, record: KeyringUnsent, bytes: Vec<u8>, carried: Option<Carrier>) {
        let mut entry = Object::with_capacity(3);
        entry.insert("key", Value::String(Hex::encode(&record.key)));
        entry.insert("sender", Value::String(record.sender.clone()));
        entry.insert("bytes", Value::Bytes(bytes.clone()));
        let mut call = Object::with_capacity(4);
        call.insert("root", Value::String(Hex::encode(&record.root)));
        call.insert("entries", Value::Array(Vec::new()));
        call.insert("wraps", Value::Array(Vec::new()));
        call.insert("senders", Value::Array(vec![Value::Object(entry)]));
        let id = self.call(call, carried.clone());
        self.sending.insert(id, (record, bytes, carried));
    }

    /// docs/spec/sync/keys.yaml, Borne
    #[must_use]
    pub(crate) fn carriers(&self) -> BTreeSet<(&str, &str)> {
        self.roots
            .values()
            .map(|root| (root.carrier.0.as_str(), root.carrier.1.as_str()))
            .collect()
    }

    #[must_use]
    pub(crate) fn partition(&self) -> &str {
        &self.partition
    }

    /// docs/spec/sync/keys.yaml, Ordered
    #[must_use]
    pub(crate) fn holds(&self) -> bool {
        !self.sending.is_empty() || !self.again.is_empty() || !self.refused.is_empty()
    }

    /// docs/spec/sync/keys.yaml, Ordered, Borne
    #[must_use]
    pub(crate) fn withholds(&self) -> bool {
        !self.again.is_empty()
            || !self.owed.is_empty()
            || self.sending.values().any(|(.., carried)| carried.is_none())
    }

    /// docs/spec/sync/keys.yaml, Ordered, Borne
    pub(crate) fn appends(
        &mut self,
        store: &storage::Step<'_>,
        queue: &Queue,
    ) -> Result<Vec<KeyringAppend>, StorageError> {
        let mut held = Held::default();
        for root in self.owed.clone() {
            let ridden = self.carried(store, (queue, &mut held), &root)?;
            if matches!(ridden, Carried::Waits) {
                continue;
            }
            self.owed.remove(&root);
            let calls = self
                .roots
                .get(&root)
                .map_or_default(|held| held.calls.clone());
            let mut calls = calls.into_iter();
            match ridden {
                Carried::Rides(carrier) => {
                    if let Some(call) = calls.next() {
                        let id = self.call(call, Some(carrier));
                        self.flying.insert(id, root);
                        self.flown.insert(root);
                    }
                }
                Carried::Alone if self.flown.remove(&root) => {
                    for call in calls.skip(1) {
                        self.call(call, None);
                    }
                }
                Carried::Alone | Carried::Waits | Carried::Refused => {}
            }
        }
        for _ in 0..self.again.len() {
            let Some((record, _)) = self.again.front() else {
                break;
            };
            let ridden = self.carried(store, (queue, &mut held), &record.root)?;
            let Some((record, bytes)) = self.again.pop_front() else {
                break;
            };
            match ridden {
                Carried::Rides(carrier) => self.send(record, bytes, Some(carrier)),
                Carried::Alone => self.send(record, bytes, None),
                Carried::Waits => self.again.push_back((record, bytes)),
                Carried::Refused => self.unkept.push(record),
            }
        }
        self.keep(store)?;
        Ok(std::mem::take(&mut self.appends))
    }

    /// docs/spec/sync/keys.yaml, Ordered
    pub(crate) fn answered(
        &mut self,
        store: &storage::Step<'_>,
        answers: &[KeyringAnswer],
    ) -> Result<bool, StorageError> {
        let held = self.holds();
        for answer in answers {
            let (id, sent) = match answer {
                KeyringAnswer::Appended { id, result: Ok(_) } => (id, Sent::Taken),
                KeyringAnswer::Appended { id, result: Err(_) } => (id, Sent::Refused),
                KeyringAnswer::Unanswered { id } => (id, Sent::Unanswered),
                KeyringAnswer::Read { .. } | KeyringAnswer::Restarted => continue,
            };
            // docs/spec/sync/keys.yaml, Ordered
            if sent == Sent::Taken {
                self.again.extend(self.refused.drain(..));
            }
            // docs/spec/sync/keys.yaml, Borne
            if let Some(root) = self.flying.remove(id) {
                if sent != Sent::Taken {
                    self.owed.insert(root);
                }
                continue;
            }
            if let Some((record, bytes, carried)) = self.sending.remove(id) {
                match (sent, carried) {
                    (Sent::Taken, _) => self.unkept.push(record),
                    // docs/spec/sync/keys.yaml, Borne
                    (Sent::Refused, Some(_)) | (Sent::Unanswered, _) => {
                        self.again.push_back((record, bytes));
                    }
                    (Sent::Refused, None) => self.refused.push((record, bytes)),
                }
            }
        }
        self.untold |= held && !self.holds();
        self.keep(store)?;
        Ok(std::mem::take(&mut self.untold))
    }

    fn keep(&mut self, store: &storage::Step<'_>) -> Result<(), StorageError> {
        if self.unkept.is_empty() {
            return Ok(());
        }
        let kept = KeyringsHeld {
            sent: std::mem::take(&mut self.unkept),
            ..KeyringsHeld::default()
        };
        if let Err(error) = store.keyrings().keep(&self.partition, &kept) {
            self.unkept = kept.sent;
            return Err(error);
        }
        Ok(())
    }
}

/// docs/spec/sync/keys.yaml, Ordered
#[cfg(feature = "counters")]
pub struct Resent(Unsent, Queue);

#[cfg(feature = "counters")]
impl Resent {
    /// docs/spec/sync/keys.yaml, Ordered
    pub fn open(store: &storage::EmbeddedStore, partition: &str) -> Result<Self, StorageError> {
        crate::broken::stepped(store, |step| Unsent::open(step, partition))
            .map(|unsent| Self(unsent, Queue::default()))
    }

    #[must_use]
    pub fn holds(&self) -> bool {
        self.0.holds()
    }

    pub fn appends(
        &mut self,
        store: &storage::EmbeddedStore,
    ) -> Result<Vec<KeyringAppend>, StorageError> {
        crate::broken::stepped(store, |step| {
            self.1.caught(step, (&|_| false, &|_| false))?;
            self.0.appends(step, &self.1)
        })
    }

    /// docs/spec/sync/keys.yaml, Ordered
    pub fn answered(
        &mut self,
        store: &storage::EmbeddedStore,
        answers: &[KeyringAnswer],
    ) -> Result<bool, StorageError> {
        crate::broken::stepped(store, |step| self.0.answered(step, answers))
    }
}
