//! docs/spec/sync/keys.yaml, Ordered

use std::collections::BTreeMap;

use remote::{KeyringAnswer, KeyringAppend};
use storage::{KeyringUnsent, KeyringsHeld, StorageError};
use value::{Hex, Object, Value};

/// docs/spec/sync/sealer.yaml, Turn
const APART: u64 = 1 << 63;

const APPEND: &str = "_embedded/keyrings:append";

/// docs/spec/sync/keys.yaml, Ordered
pub(crate) struct Unsent {
    partition: String,
    sending: BTreeMap<u64, (KeyringUnsent, Vec<u8>)>,
    again: Vec<(KeyringUnsent, Vec<u8>)>,
    appends: Vec<KeyringAppend>,
    next: u64,
    /// docs/spec/sync/keys.yaml, Ordered; docs/spec/storage/end.md, Failed
    unkept: Vec<KeyringUnsent>,
    /// docs/spec/sync/sealer.yaml, Turn; docs/spec/storage/end.md, Failed
    untold: bool,
}

impl Unsent {
    /// docs/spec/sync/keys.yaml, Ordered
    pub(crate) fn open(store: &storage::Step<'_>, partition: &str) -> Result<Self, StorageError> {
        let held = store.keyrings().held(partition)?;
        let bytes: BTreeMap<([u8; 32], [u8; 16], String), Vec<u8>> = held
            .senders
            .into_iter()
            .map(|sender| ((sender.root, sender.key, sender.sender), sender.bytes))
            .collect();
        let mut unsent = Self {
            partition: partition.to_owned(),
            sending: BTreeMap::new(),
            again: Vec::new(),
            appends: Vec::new(),
            next: 0,
            unkept: Vec::new(),
            untold: false,
        };
        let mut gone = Vec::new();
        for record in held.unsent {
            match bytes.get(&(record.root, record.key, record.sender.clone())) {
                Some(bytes) => unsent.send(record, bytes.clone()),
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

    fn send(&mut self, record: KeyringUnsent, bytes: Vec<u8>) {
        self.next += 1;
        let id = APART | self.next;
        let mut entry = Object::with_capacity(3);
        entry.insert("key", Value::String(Hex::encode(&record.key)));
        entry.insert("sender", Value::String(record.sender.clone()));
        entry.insert("bytes", Value::Bytes(bytes.clone()));
        let mut call = Object::with_capacity(4);
        call.insert("root", Value::String(Hex::encode(&record.root)));
        call.insert("entries", Value::Array(Vec::new()));
        call.insert("wraps", Value::Array(Vec::new()));
        call.insert("senders", Value::Array(vec![Value::Object(entry)]));
        self.appends.push(KeyringAppend {
            id,
            path: APPEND,
            args: call,
            carried: None,
        });
        self.sending.insert(id, (record, bytes));
    }

    #[must_use]
    pub(crate) fn partition(&self) -> &str {
        &self.partition
    }

    /// docs/spec/sync/keys.yaml, Ordered
    #[must_use]
    pub(crate) fn holds(&self) -> bool {
        !self.sending.is_empty() || !self.again.is_empty()
    }

    /// docs/spec/sync/keys.yaml, Ordered
    pub(crate) fn appends(&mut self) -> Vec<KeyringAppend> {
        for (record, bytes) in std::mem::take(&mut self.again) {
            self.send(record, bytes);
        }
        std::mem::take(&mut self.appends)
    }

    /// docs/spec/sync/keys.yaml, Ordered
    pub(crate) fn answered(
        &mut self,
        store: &storage::Step<'_>,
        answers: &[KeyringAnswer],
    ) -> Result<bool, StorageError> {
        let held = self.holds();
        for answer in answers {
            let (id, kept) = match answer {
                KeyringAnswer::Appended { id, result } => (id, result.is_ok()),
                KeyringAnswer::Unanswered { id } => (id, false),
                KeyringAnswer::Read { .. } | KeyringAnswer::Restarted => continue,
            };
            if let Some((record, bytes)) = self.sending.remove(id) {
                if kept {
                    self.unkept.push(record);
                } else {
                    self.again.push((record, bytes));
                }
            }
        }
        self.untold |= held && !self.holds();
        if !self.unkept.is_empty() {
            let kept = KeyringsHeld {
                sent: std::mem::take(&mut self.unkept),
                ..KeyringsHeld::default()
            };
            if let Err(error) = store.keyrings().keep(&self.partition, &kept) {
                self.unkept = kept.sent;
                return Err(error);
            }
        }
        Ok(std::mem::take(&mut self.untold))
    }
}

/// docs/spec/sync/keys.yaml, Ordered
#[cfg(feature = "counters")]
pub struct Resent(Unsent);

#[cfg(feature = "counters")]
impl Resent {
    /// docs/spec/sync/keys.yaml, Ordered
    pub fn open(store: &storage::EmbeddedStore, partition: &str) -> Result<Self, StorageError> {
        crate::broken::stepped(store, |step| Unsent::open(step, partition)).map(Self)
    }

    #[must_use]
    pub fn holds(&self) -> bool {
        self.0.holds()
    }

    pub fn appends(&mut self) -> Vec<KeyringAppend> {
        self.0.appends()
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
