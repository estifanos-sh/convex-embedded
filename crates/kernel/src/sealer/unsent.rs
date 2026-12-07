//! docs/spec/sync/keys.yaml, Ordered: this device's sender records a store holds unanswered while
//! its keys are not loaded. Each is already signed and kept, so it is appended again from the bytes
//! the store holds, needing no key; the pushes held behind it go once the deployment answers that
//! append, whether or not the keys ever load.

use std::collections::BTreeMap;

use remote::{KeyringAnswer, KeyringAppend};
use storage::{EmbeddedStore, KeyringUnsent, KeyringsHeld, StorageError};
use value::{Hex, Object, Value};

/// The keys number their appends from 1; these stand apart from them.
const APART: u64 = 1 << 63;

const APPEND: &str = "_embedded/keyrings:append";

/// The unanswered sender records of one partition, appended again.
pub(crate) struct Unsent {
    partition: String,
    sending: BTreeMap<u64, (KeyringUnsent, Vec<u8>)>,
    again: Vec<(KeyringUnsent, Vec<u8>)>,
    appends: Vec<KeyringAppend>,
    next: u64,
}

impl Unsent {
    /// The sender records `store` holds unanswered in `partition`, each appended again from its
    /// kept bytes; one whose bytes the store does not hold is let go, as a load of the keys lets it.
    ///
    /// # Errors
    /// What the store refuses.
    pub(crate) fn open(store: &EmbeddedStore, partition: &str) -> Result<Self, StorageError> {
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
        });
        self.sending.insert(id, (record, bytes));
    }

    #[must_use]
    pub(crate) fn partition(&self) -> &str {
        &self.partition
    }

    /// Whether a record is unanswered, which holds every push.
    #[must_use]
    pub(crate) fn holds(&self) -> bool {
        !self.sending.is_empty() || !self.again.is_empty()
    }

    /// The appends to send this turn, a refused one again among them.
    pub(crate) fn appends(&mut self) -> Vec<KeyringAppend> {
        for (record, bytes) in std::mem::take(&mut self.again) {
            self.send(record, bytes);
        }
        std::mem::take(&mut self.appends)
    }

    /// The deployment's answers: a record answered is kept sent, one refused is sent again.
    /// Whether the hold ended.
    ///
    /// # Errors
    /// What the store refuses.
    pub(crate) fn answered(
        &mut self,
        store: &EmbeddedStore,
        answers: &[KeyringAnswer],
    ) -> Result<bool, StorageError> {
        let held = self.holds();
        let mut sent = Vec::new();
        for answer in answers {
            if let KeyringAnswer::Appended { id, result } = answer
                && let Some((record, bytes)) = self.sending.remove(id)
            {
                if result.is_ok() {
                    sent.push(record);
                } else {
                    self.again.push((record, bytes));
                }
            }
        }
        if !sent.is_empty() {
            store.keyrings().keep(
                &self.partition,
                &KeyringsHeld {
                    sent,
                    ..KeyringsHeld::default()
                },
            )?;
        }
        Ok(held && !self.holds())
    }
}

/// [`Unsent`] as the bench drives it: a reopen's unanswered sender records with no keys loaded.
#[cfg(feature = "counters")]
pub struct Resent(Unsent);

#[cfg(feature = "counters")]
impl Resent {
    /// # Errors
    /// What the store refuses.
    pub fn open(store: &EmbeddedStore, partition: &str) -> Result<Self, StorageError> {
        Unsent::open(store, partition).map(Self)
    }

    #[must_use]
    pub fn holds(&self) -> bool {
        self.0.holds()
    }

    pub fn appends(&mut self) -> Vec<KeyringAppend> {
        self.0.appends()
    }

    /// # Errors
    /// What the store refuses.
    pub fn answered(
        &mut self,
        store: &EmbeddedStore,
        answers: &[KeyringAnswer],
    ) -> Result<bool, StorageError> {
        self.0.answered(store, answers)
    }
}
