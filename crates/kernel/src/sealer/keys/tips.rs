//! Key records over a link (docs/spec/sync/peers.yaml, Keyrings): the keyrings this device holds,
//! told as tips; the records a peer's tips show it lacks; and a peer's records read as the
//! deployment's answers of them, so one verifier extends, splits or refuses a log whoever
//! carried it.

use std::collections::BTreeMap;

use remote::KeyringAnswer;
use remote::link::senders::{Range, Senders};
use remote::link::wire::{Records, Tip};
use seal::layout::{Entry, Name, Op};
use storage::{EmbeddedStore, KeyringWrap, KeyringsHeld, StorageError};
use value::{Hex, Object, Reader, Value};

use super::{HANDLE, Keys, kind_name, kind_of};

/// One log as the store holds it: its entries decoded, and whether it is an audience's.
struct Held<'h> {
    entries: &'h [storage::KeyringEntry],
    audience: bool,
    tip: Tip,
}

fn decoded(bytes: &[u8]) -> Option<Entry> {
    let mut input = Reader::new(bytes);
    let entry = Entry::decode(&mut input).ok()?;
    input.finish().ok()?;
    Some(entry)
}

fn logs(held: &KeyringsHeld) -> BTreeMap<[u8; 32], Held<'_>> {
    let mut logs = BTreeMap::new();
    for (root, entries) in &held.logs {
        let Some(last) = entries.last().and_then(|last| decoded(&last.bytes)) else {
            continue;
        };
        let Ok(tip) = last.digest() else {
            continue;
        };
        let audience = entries
            .first()
            .and_then(|first| decoded(&first.bytes))
            .is_some_and(|first| {
                matches!(
                    first.body.op,
                    Op::Root {
                        name: Name::Audience { .. },
                        ..
                    }
                )
            });
        logs.insert(
            *root,
            Held {
                entries,
                audience,
                tip: Tip {
                    root: *root,
                    length: entries.len() as u64,
                    tip,
                    senders: Senders::new(&held.senders, root).whole(),
                },
            },
        );
    }
    logs
}

/// The wrap of an audience log's newest generation the store holds, the principal's account's.
fn newest(held: &KeyringsHeld, root: &[u8; 32], log: &Held<'_>) -> Option<KeyringWrap> {
    let id = log
        .entries
        .iter()
        .rev()
        .filter_map(|entry| decoded(&entry.bytes))
        .find_map(|entry| match entry.body.op {
            Op::Key { id, .. } => Some(id),
            _ => None,
        })?;
    held.wraps
        .iter()
        .rev()
        .find(|wrap| wrap.root == *root && wrap.key == id)
        .cloned()
}

fn answer(key: String, value: Value) -> KeyringAnswer {
    KeyringAnswer::Read {
        key,
        result: Ok(value),
    }
}

fn object(fields: Vec<(&str, Value)>) -> Value {
    let mut object = Object::with_capacity(fields.len());
    for (name, value) in fields {
        object.insert(name, value);
    }
    Value::Object(object)
}

impl Keys {
    /// What this device holds of each keyring.
    pub(crate) fn tips(&self, store: &EmbeddedStore) -> Result<Vec<Tip>, StorageError> {
        let held = store.keyrings().held(&self.partition)?;
        Ok(logs(&held).into_values().map(|log| log.tip).collect())
    }

    /// The records each keyring both ends hold, as `far` tells it, lacks of this device's: the
    /// log from the far end's tip's place where this device's tip is another and its log no
    /// shorter, with the newest wrap of an audience, and where the two sender ranges differ, what
    /// this device's answers them with ([`Senders::answer`]); and whether the far end's log holds
    /// what this device's log lacks.
    pub(crate) fn lacks(
        &self,
        store: &EmbeddedStore,
        far: &[Tip],
    ) -> Result<(Vec<Records>, bool), StorageError> {
        let held = store.keyrings().held(&self.partition)?;
        let logs = logs(&held);
        let mut records = Vec::new();
        let mut more = false;
        for theirs in far {
            let Some(mine) = logs.get(&theirs.root) else {
                continue;
            };
            let differs = mine.tip.tip != theirs.tip || mine.tip.length != theirs.length;
            more |=
                mine.tip.length < theirs.length || (differs && mine.tip.length == theirs.length);
            let from = theirs.length.saturating_sub(1);
            let entries = if differs && mine.tip.length >= theirs.length {
                usize::try_from(from)
                    .ok()
                    .and_then(|from| mine.entries.get(from..))
                    .map_or_default(<[_]>::to_vec)
            } else {
                Vec::new()
            };
            let wrap = (!entries.is_empty() && mine.audience)
                .then(|| newest(&held, &theirs.root, mine))
                .flatten();
            let (senders, ranges) = Senders::new(&held.senders, &theirs.root)
                .answer(std::slice::from_ref(&theirs.senders));
            if entries.is_empty() && senders.is_empty() && ranges.is_empty() {
                continue;
            }
            records.push(Records {
                root: theirs.root,
                from,
                entries,
                wrap,
                senders,
                ranges,
            });
        }
        Ok((records, more))
    }

    /// The far end's sender ranges of the keyring `root`, answered with the records it lacks and
    /// this device's ranges ([`Senders::answer`]); none of a keyring this device holds no log of.
    pub(crate) fn ranged(
        &self,
        store: &EmbeddedStore,
        root: &[u8; 32],
        far: &[Range],
    ) -> Result<Option<Records>, StorageError> {
        let held = store.keyrings().held(&self.partition)?;
        if !held.logs.iter().any(|(kept, _)| kept == root) {
            return Ok(None);
        }
        let (senders, ranges) = Senders::new(&held.senders, root).answer(far);
        Ok(
            (!senders.is_empty() || !ranges.is_empty()).then_some(Records {
                root: *root,
                from: 0,
                entries: Vec::new(),
                wrap: None,
                senders,
                ranges,
            }),
        )
    }

    /// A link's key records, read as the deployment's answers of the same reads: each log's
    /// entries, then its `Key`s' recipients, so the log is verified before its generation's wrap
    /// and sender records name it.
    pub(crate) fn linked(
        &mut self,
        store: &EmbeddedStore,
        records: Vec<Records>,
    ) -> Result<bool, StorageError> {
        let mut logs = Vec::new();
        let mut filed = Vec::new();
        let mut keyed = Vec::new();
        for records in records {
            let root = Hex::encode(&records.root);
            if !records.entries.is_empty() {
                let mut entries = Vec::with_capacity(records.entries.len());
                for (at, entry) in (records.from..).zip(&records.entries) {
                    entries.push(object(vec![
                        ("at", Value::Int64(at.cast_signed())),
                        ("bytes", Value::Bytes(entry.bytes.clone())),
                    ]));
                    let id = decoded(&entry.bytes).and_then(|decoded| match decoded.body.op {
                        Op::Key { id, .. } => Some(id),
                        _ => None,
                    });
                    let Some(id) = id.filter(|_| !entry.recipients.is_empty()) else {
                        continue;
                    };
                    let recipients = entry
                        .recipients
                        .iter()
                        .filter_map(|each| {
                            Some(object(vec![
                                (
                                    "kind",
                                    Value::String(kind_name(kind_of(each.kind)?).to_owned()),
                                ),
                                ("member", Value::String(Hex::encode(&each.member))),
                                ("recipient", Value::Bytes(each.recipient.to_vec())),
                            ]))
                        })
                        .collect();
                    filed.push(answer(
                        format!("recipients:{root}:{}", Hex::encode(&id)),
                        object(vec![
                            ("recipients", Value::Array(recipients)),
                            ("done", Value::Boolean(true)),
                        ]),
                    ));
                }
                logs.push(answer(
                    format!("entries:{root}"),
                    object(vec![("entries", Value::Array(entries))]),
                ));
            }
            if let Some(wrap) = records.wrap {
                keyed.push(answer(
                    format!("wrap:{root}"),
                    object(vec![
                        ("key", Value::String(Hex::encode(&wrap.key))),
                        ("recipient", Value::Bytes(wrap.recipient.to_vec())),
                        ("bytes", Value::Bytes(wrap.bytes)),
                    ]),
                ));
            }
            for sender in records.senders {
                let Some(handle) =
                    Hex::decode(&sender.sender).and_then(|id| id.get(..HANDLE).map(Hex::encode))
                else {
                    continue;
                };
                keyed.push(answer(
                    format!("senders:{root}:{}:{handle}", Hex::encode(&sender.key)),
                    Value::Array(vec![object(vec![
                        ("sender", Value::String(sender.sender)),
                        ("bytes", Value::Bytes(sender.bytes)),
                    ])]),
                ));
            }
        }
        let logged = self.answered(store, logs)?;
        let filed = self.answered(store, filed)?;
        let keyed = self.answered(store, keyed)?;
        Ok(logged || filed || keyed)
    }
}
