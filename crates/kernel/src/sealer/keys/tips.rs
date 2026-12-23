//! docs/spec/sync/peers.yaml, Keyrings

use std::collections::BTreeMap;

use remote::KeyringAnswer;
use remote::link::senders::{Range, Senders};
use remote::link::wire::{Records, Tip};
use seal::layout::{Entry, Name, Op};
use storage::{KeyringWrap, KeyringsHeld, StorageError};
use value::{Hex, Object, Value};

use super::{HANDLE, Keys, kind_name, kind_of};

/// docs/spec/sync/peers.yaml, Keyrings; docs/spec/sync/sealer.yaml, Counted
#[cfg(feature = "counters")]
pub(super) static TIPPED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// docs/spec/sync/sealer.yaml, Counted
#[cfg(feature = "counters")]
fn tipped(visited: usize) {
    TIPPED.fetch_add(visited as u64, std::sync::atomic::Ordering::Relaxed);
}

#[cfg(not(feature = "counters"))]
const fn tipped(_: usize) {}

/// docs/spec/sync/peers.yaml, Keyrings
struct Held<'h> {
    entries: &'h [storage::KeyringEntry],
    audience: bool,
    tip: Tip,
}

fn decoded(bytes: &[u8]) -> Option<Entry> {
    seal::read(bytes, Entry::decode).ok()
}

/// docs/spec/sync/peers.yaml, Keyrings
fn rooted<'h, T>(held: &'h [T], root: &[u8; 32], of: fn(&T) -> &[u8; 32]) -> &'h [T] {
    let start = held.partition_point(|each| of(each) < root);
    let end = held.partition_point(|each| of(each) <= root);
    held.get(start..end).unwrap_or_default()
}

fn senders<'h>(held: &'h KeyringsHeld, root: &[u8; 32]) -> Senders<'h> {
    let rooted = rooted(&held.senders, root, |sender| &sender.root);
    tipped(rooted.len());
    Senders::new(rooted, root)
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
                        name: Name::Row { .. },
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
                    senders: senders(held, root).whole(),
                },
            },
        );
    }
    logs
}

/// docs/spec/sync/peers.yaml, Keyrings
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
    rooted(&held.wraps, root, |wrap| &wrap.root)
        .iter()
        .rev()
        .inspect(|_| tipped(1))
        .find(|wrap| wrap.key == id)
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
    /// docs/spec/sync/peers.yaml, Keyrings
    pub(crate) fn tips(&self, store: &storage::Step<'_>) -> Result<Vec<Tip>, StorageError> {
        let held = store.keyrings().held(&self.partition)?;
        Ok(logs(&held).into_values().map(|log| log.tip).collect())
    }

    /// docs/spec/sync/peers.yaml, Keyrings
    pub(crate) fn lacks(
        &self,
        store: &storage::Step<'_>,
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
            let (senders, ranges) =
                senders(&held, &theirs.root).answer(std::slice::from_ref(&theirs.senders));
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

    /// docs/spec/sync/peers.yaml, Keyrings
    pub(crate) fn ranged(
        &self,
        store: &storage::Step<'_>,
        root: &[u8; 32],
        far: &[Range],
    ) -> Result<Option<Records>, StorageError> {
        let held = store.keyrings().held(&self.partition)?;
        if rooted(&held.logs, root, |(kept, _)| kept).is_empty() {
            return Ok(None);
        }
        let (senders, ranges) = senders(&held, root).answer(far);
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

    /// docs/spec/sync/peers.yaml, Keyrings
    pub(crate) fn linked(
        &mut self,
        store: &storage::Step<'_>,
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
        let replayed = std::collections::BTreeSet::new();
        let logged = self.took(logs, &replayed);
        let filed = self.took(filed, &replayed);
        let keyed = self.took(keyed, &replayed);
        let moved = logged || filed || keyed;
        self.untold |= moved;
        self.keep(store)?;
        Ok(moved)
    }
}
