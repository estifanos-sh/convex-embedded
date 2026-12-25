//! docs/spec/sync/keys.yaml, Unfiled, Withheld, Borne

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use remote::{KeyringAnswer, KeyringAppend};
use seal::layout::{Entry, Name, Op};
use storage::{KeyringProposed, KeyringUnsent, KeyringsHeld, StorageError};
use value::{Digest, Hex, Object, Value};

use super::keys::{Appended, kept_calls, unfiled_row};
use super::queue::Queue;
use super::{Readers, Seatings};

/// docs/spec/sync/sealer.yaml, Turn
const APART: u64 = 1 << 63;

type Carrier = (String, String);

/// docs/spec/sync/keys.yaml, Borne
struct Root {
    carrier: Option<Carrier>,
    calls: Vec<Object>,
}

/// docs/spec/sync/keys.yaml, Borne
enum Carried {
    Rides(Carrier),
    Alone,
    Waits(Carrier),
    Refused,
}

/// docs/spec/sync/keys.yaml, Borne
#[derive(Default)]
struct Held {
    outboxed: Option<BTreeSet<Carrier>>,
}

/// docs/spec/sync/keys.yaml, Unfiled, Declined
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sent {
    Taken,
    Undecided,
    Refused,
    Unanswered,
}

/// docs/spec/sync/keys.yaml, Unfiled, Withheld
pub(crate) struct Unsent {
    partition: String,
    sending: BTreeMap<u64, (KeyringUnsent, Vec<u8>)>,
    again: VecDeque<(KeyringUnsent, Vec<u8>)>,
    /// docs/spec/sync/keys.yaml, Borne
    parked: BTreeMap<Carrier, Vec<(KeyringUnsent, Vec<u8>)>>,
    /// docs/spec/sync/keys.yaml, Borne
    trailing: Vec<KeyringUnsent>,
    /// docs/spec/sync/keys.yaml, Declined
    undecided: Vec<(KeyringUnsent, Vec<u8>)>,
    appends: Vec<KeyringAppend>,
    next: u64,
    /// docs/spec/sync/keys.yaml, Borne
    roots: BTreeMap<Digest, Root>,
    /// docs/spec/sync/keys.yaml, Borne
    flying: BTreeMap<u64, Digest>,
    /// docs/spec/sync/keys.yaml, Borne
    owed: BTreeSet<Digest>,
    /// docs/spec/sync/keys.yaml, Unfiled; docs/spec/storage/end.md, Failed
    unkept: Box<KeyringsHeld>,
    /// docs/spec/sync/sealer.yaml, Turn; docs/spec/storage/end.md, Failed
    untold: bool,
}

impl Unsent {
    /// docs/spec/sync/keys.yaml, Unfiled, Borne
    pub(crate) fn open(
        store: &storage::Step<'_>,
        partition: &str,
        readers: &BTreeMap<String, Readers>,
    ) -> Result<Self, StorageError> {
        let held = store.keyrings().held(partition)?;
        let again = held.unanswered();
        let user = store.identity().principal()?;
        let seated = match &user {
            Some(user) => super::seatings(readers, store, user, !held.proposed.is_empty())?,
            None => Seatings::new(),
        };
        let mut roots = BTreeMap::new();
        for proposed in held.proposed.into_values() {
            if let Some((root, carried)) = Self::borne(store, (user.as_deref(), &seated), proposed)?
            {
                roots.insert(root, carried);
            }
        }
        Ok(Self {
            partition: partition.to_owned(),
            sending: BTreeMap::new(),
            again: again.into(),
            parked: BTreeMap::new(),
            trailing: Vec::new(),
            undecided: Vec::new(),
            appends: Vec::new(),
            next: 0,
            owed: roots
                .iter()
                .filter(|(_, held)| held.carrier.is_some())
                .map(|(root, _)| *root)
                .collect(),
            roots,
            flying: BTreeMap::new(),
            unkept: Box::default(),
            untold: false,
        })
    }

    /// docs/spec/sync/keys.yaml, Borne
    fn borne(
        store: &storage::Step<'_>,
        (user, seated): (Option<&str>, &Seatings),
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
            let name = crate::sealer::named(store, &table, &row)?.unwrap_or_else(|| row.clone());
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
            found.or_else(|| seated.get(&(table, name)).cloned())
        };
        Ok(Some((root, Root { carrier, calls })))
    }

    /// docs/spec/sync/keys.yaml, Borne, Unfiled
    fn carried(
        &self,
        store: &storage::Step<'_>,
        (queue, held): (&Queue, &mut Held),
        root: &Digest,
    ) -> Result<Carried, StorageError> {
        let Some(Root {
            carrier: Some(carrier),
            ..
        }) = self.roots.get(root)
        else {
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
            Carried::Waits(carrier.clone())
        } else {
            Carried::Refused
        })
    }

    /// docs/spec/sync/keys.yaml, Borne
    fn trails(&self, root: &Digest) -> bool {
        self.roots
            .get(root)
            .is_some_and(|root| root.calls.len() > 1)
    }

    fn call(&mut self, args: Object, carried: Option<(Carrier, Digest)>) -> u64 {
        self.next += 1;
        let id = APART | self.next;
        self.appends.push(KeyringAppend {
            id,
            write: remote::KeyringWrite::Append,
            args,
            carried: carried.map(|((table, row), root)| remote::Ridden { table, row, root }),
        });
        id
    }

    fn send(&mut self, record: KeyringUnsent, bytes: Vec<u8>) {
        let mut entry = Object::with_capacity(3);
        entry.insert("key", Value::String(Hex::encode(&record.key)));
        entry.insert("sender", Value::String(record.sender.clone()));
        entry.insert("bytes", Value::Bytes(bytes.clone()));
        let mut call = Object::with_capacity(4);
        call.insert("root", Value::String(Hex::encode(&record.root)));
        call.insert("entries", Value::Array(Vec::new()));
        call.insert("wraps", Value::Array(Vec::new()));
        call.insert("senders", Value::Array(vec![Value::Object(entry)]));
        let id = self.call(call, None);
        self.sending.insert(id, (record, bytes));
    }

    /// docs/spec/sync/keys.yaml, Borne
    #[must_use]
    pub(crate) fn carriers(&self) -> BTreeSet<(&str, &str)> {
        self.roots
            .values()
            .filter_map(|root| root.carrier.as_ref())
            .map(|(table, row)| (table.as_str(), row.as_str()))
            .collect()
    }

    #[must_use]
    pub(crate) fn partition(&self) -> &str {
        &self.partition
    }

    /// docs/spec/sync/keys.yaml, Withheld, Borne
    #[must_use]
    pub(crate) fn sends(&self) -> bool {
        !self.sending.is_empty() || !self.again.is_empty()
    }

    /// docs/spec/sync/keys.yaml, Withheld
    #[must_use]
    pub(crate) fn holds(&self) -> bool {
        !self.sending.is_empty()
            || !self.again.is_empty()
            || !self.parked.is_empty()
            || !self.trailing.is_empty()
            || !self.undecided.is_empty()
    }

    /// docs/spec/sync/keys.yaml, Unfiled, Borne
    pub(crate) fn appends(
        &mut self,
        store: &storage::Step<'_>,
        queue: &Queue,
    ) -> Result<Vec<KeyringAppend>, StorageError> {
        let mut held = Held::default();
        for root in self.owed.clone() {
            let ridden = self.carried(store, (queue, &mut held), &root)?;
            if matches!(ridden, Carried::Waits(_)) {
                continue;
            }
            self.owed.remove(&root);
            let Carried::Rides(carrier) = ridden else {
                continue;
            };
            let call = self
                .roots
                .get(&root)
                .and_then(|held| held.calls.first().cloned());
            if let Some(call) = call {
                let id = self.call(call, Some((carrier, root)));
                self.flying.insert(id, root);
            }
        }
        while let Some((record, _)) = self.again.front() {
            let ridden = self.carried(store, (queue, &mut held), &record.root)?;
            let Some((record, bytes)) = self.again.pop_front() else {
                break;
            };
            match ridden {
                Carried::Alone if self.trails(&record.root) => self.trailing.push(record),
                Carried::Alone => self.send(record, bytes),
                Carried::Rides(carrier) | Carried::Waits(carrier) => {
                    self.parked
                        .entry(carrier)
                        .or_default()
                        .push((record, bytes));
                }
                Carried::Refused => {
                    self.untold = true;
                    self.unkept.refused.push(record);
                }
            }
        }
        self.keep(store)?;
        Ok(std::mem::take(&mut self.appends))
    }

    /// docs/spec/sync/keys.yaml, Borne
    pub(crate) fn settled(&mut self, rows: &[Carrier]) {
        for row in rows {
            if let Some(woken) = self.parked.remove(row) {
                self.again.extend(woken);
            }
        }
    }

    /// docs/spec/sync/keys.yaml, Unfiled, Declined
    pub(crate) fn answered(
        &mut self,
        store: &storage::Step<'_>,
        answers: &[KeyringAnswer],
    ) -> Result<bool, StorageError> {
        let held = self.holds();
        for answer in answers {
            let (id, sent) = match answer {
                KeyringAnswer::Appended {
                    id,
                    result: Ok(value),
                } => (id, self.took(*id, value)),
                KeyringAnswer::Appended {
                    id,
                    result: Err(refusal),
                } if refusal.sender_refused => (id, Sent::Refused),
                KeyringAnswer::Appended { id, result: Err(_) } => (id, Sent::Undecided),
                KeyringAnswer::Unanswered { id } => (id, Sent::Unanswered),
                KeyringAnswer::Read { .. } | KeyringAnswer::Restarted => continue,
            };
            // docs/spec/sync/keys.yaml, Declined
            if sent == Sent::Taken {
                self.again.extend(self.undecided.drain(..));
            }
            // docs/spec/sync/keys.yaml, Borne
            if let Some(root) = self.flying.remove(id) {
                if sent != Sent::Taken {
                    self.owed.insert(root);
                }
                continue;
            }
            if let Some((record, bytes)) = self.sending.remove(id) {
                self.untold |= sent == Sent::Refused;
                match sent {
                    Sent::Taken => self.unkept.sent.push(record),
                    Sent::Unanswered => self.again.push_back((record, bytes)),
                    Sent::Undecided => self.undecided.push((record, bytes)),
                    Sent::Refused => self.unkept.refused.push(record),
                }
            }
        }
        self.untold |= held && !self.holds();
        self.keep(store)?;
        Ok(std::mem::take(&mut self.untold))
    }

    /// docs/spec/sync/keys.yaml, Filed
    fn took(&self, id: u64, value: &Value) -> Sent {
        let filed = Appended::decode(value) == Some(Appended::Filed);
        let sender = self.sending.contains_key(&id);
        if (sender || self.flying.contains_key(&id)) && sender != filed {
            Sent::Undecided
        } else {
            Sent::Taken
        }
    }

    fn keep(&mut self, store: &storage::Step<'_>) -> Result<(), StorageError> {
        if self.unkept.is_empty() {
            return Ok(());
        }
        let kept = std::mem::take(&mut self.unkept);
        if let Err(error) = store.keyrings().keep(&self.partition, &kept) {
            self.unkept = kept;
            return Err(error);
        }
        Ok(())
    }
}

/// docs/spec/sync/keys.yaml, Unfiled
#[cfg(feature = "counters")]
pub struct Resent(Unsent, Queue);

#[cfg(feature = "counters")]
impl Resent {
    /// docs/spec/sync/keys.yaml, Unfiled
    pub fn open(store: &storage::EmbeddedStore, partition: &str) -> Result<Self, StorageError> {
        crate::broken::stepped(store, |step| {
            Unsent::open(step, partition, &BTreeMap::new())
        })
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

    /// docs/spec/sync/keys.yaml, Unfiled, Declined
    pub fn answered(
        &mut self,
        store: &storage::EmbeddedStore,
        answers: &[KeyringAnswer],
    ) -> Result<bool, StorageError> {
        crate::broken::stepped(store, |step| self.0.answered(step, answers))
    }
}
