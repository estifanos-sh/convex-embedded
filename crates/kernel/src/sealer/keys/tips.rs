//! docs/spec/sync/peers.yaml, Keyrings

use std::collections::BTreeMap;

use remote::link::senders::{Range, Senders};
use remote::link::wire::{Records, Tip};
use remote::{KeyringAnswer, KeyringCursor, KeyringRead};
use seal::layout::{Entry, Name, Op};
use storage::{KeyringWrap, KeyringsHeld, StorageError};
use value::{Hex, Object, RingId, Value};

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
                    wrapless: false,
                },
            },
        );
    }
    logs
}

/// docs/spec/sync/peers.yaml, Keyrings
fn newest(log: &Held<'_>) -> Option<[u8; 16]> {
    log.entries
        .iter()
        .rev()
        .filter_map(|entry| decoded(&entry.bytes))
        .find_map(|entry| match entry.body.op {
            Op::Key { id, .. } => Some(id),
            _ => None,
        })
}

fn answer(read: KeyringRead, value: Value) -> KeyringAnswer {
    KeyringAnswer::Read {
        read,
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
    pub(crate) fn tip(
        &self,
        store: &storage::Step<'_>,
        root: &[u8; 32],
    ) -> Result<Option<Tip>, StorageError> {
        let held = store.keyrings().rooted(&self.partition, root)?;
        Ok(logs(&held).remove(root).map(|log| Tip {
            wrapless: log.audience && self.wrapless(root),
            ..log.tip
        }))
    }

    /// docs/spec/sync/peers.yaml, Keyrings
    pub(crate) fn lacks(
        &self,
        store: &storage::Step<'_>,
        far: &[Tip],
    ) -> Result<(Vec<Records>, bool), StorageError> {
        let current = self
            .account
            .as_ref()
            .and_then(|account| self.holdings.accounts.get(&account.root))
            .and_then(|log| log.key())
            .map(|(_, recipient)| *recipient);
        let mut records = Vec::new();
        let mut more = false;
        for theirs in far {
            let held = store.keyrings().rooted(&self.partition, &theirs.root)?;
            let logs = logs(&held);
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
            let key = ((!entries.is_empty() || (theirs.wrapless && !differs)) && mine.audience)
                .then(|| newest(mine))
                .flatten();
            let wrap = match key {
                Some(key) => {
                    tipped(1);
                    store
                        .keyrings()
                        .wrapped(&self.partition, (&theirs.root, &key))?
                }
                None => None,
            }
            .filter(|wrap| Some(wrap.recipient) == current);
            let (senders, ranges) =
                senders(&held, &theirs.root).answer(std::slice::from_ref(&theirs.senders));
            if entries.is_empty() && wrap.is_none() && senders.is_empty() && ranges.is_empty() {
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
        let held = store.keyrings().rooted(&self.partition, root)?;
        if held.logs.is_empty() {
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
        let mut wraps = Vec::new();
        for records in records {
            let ring = RingId::from_digest(records.root);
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
                                ("length", Value::Float64(f64::from(each.length))),
                                ("tip", Value::Bytes(each.tip.to_vec())),
                            ]))
                        })
                        .collect();
                    filed.push(answer(
                        KeyringRead::Recipients {
                            ring,
                            key: id,
                            cursor: KeyringCursor::Whole,
                        },
                        object(vec![
                            ("recipients", Value::Array(recipients)),
                            ("done", Value::Boolean(true)),
                        ]),
                    ));
                }
                logs.push(answer(
                    KeyringRead::Entries(ring),
                    object(vec![("entries", Value::Array(entries))]),
                ));
            }
            wraps.extend(records.wrap.map(|wrap| KeyringWrap {
                root: records.root,
                ..wrap
            }));
            for sender in records.senders {
                let Some(handle) = Hex::decode(&sender.sender)
                    .and_then(|id| id.get(..HANDLE).and_then(|handle| handle.try_into().ok()))
                else {
                    continue;
                };
                keyed.push(answer(
                    KeyringRead::Senders {
                        ring,
                        key: sender.key,
                        handle,
                    },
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
        let mut wrapped = false;
        for wrap in wraps {
            wrapped |= self.brought(wrap);
        }
        let moved = logged || filed || keyed || wrapped;
        self.untold |= moved;
        self.keep(store)?;
        Ok(moved)
    }
}

impl Keys {
    /// docs/spec/sync/peers.yaml, Room
    fn wrapless(&self, root: &[u8; 32]) -> bool {
        let Some(account) = self.account.as_ref().map(|account| account.root) else {
            return false;
        };
        self.roots
            .get(root)
            .and_then(|name| self.audiences.get(name))
            .and_then(|held| {
                held.links()
                    .inspect(|_| tipped(1))
                    .find(|each| each.root() == Some(*root))
            })
            .is_some_and(|held| held.wrapless(&account))
    }

    /// docs/spec/sync/peers.yaml, Room, Keyrings; docs/spec/sync/keys.yaml, Held
    pub(super) fn brought(&mut self, wrap: KeyringWrap) -> bool {
        if self.account.as_ref().map(|account| account.root) != Some(wrap.member) {
            return false;
        }
        let Some(name) = self.roots.get(&wrap.root).cloned() else {
            return false;
        };
        let root = wrap.root;
        let Some(audience) = self
            .audiences
            .get_mut(&name)
            .and_then(|audience| audience.chained(&root))
        else {
            return false;
        };
        if audience.wrap.keyed(&wrap.key).is_some() {
            return false;
        }
        let held = std::mem::replace(&mut audience.wrap, super::Wrapped::Unanswered);
        let mut stored = match &held {
            super::Wrapped::Stored(stored) => stored.clone(),
            super::Wrapped::Answered(Some(answered)) => vec![answered.clone()],
            super::Wrapped::Unanswered | super::Wrapped::Answered(None) => Vec::new(),
        };
        let key = wrap.key;
        stored.push(wrap);
        audience.wrap = super::Wrapped::Stored(stored);
        let waits = self.verify_audience(&name);
        let opened = self.open_audience(&name, waits);
        let kept = opened
            .iter()
            .any(|each| each.root == root && each.key == key);
        self.unkept.wraps.extend(opened);
        if !kept {
            if let Some(audience) = self
                .audiences
                .get_mut(&name)
                .and_then(|audience| audience.chained(&root))
            {
                audience.wrap = held;
            }
            return false;
        }
        self.touched.insert(root);
        true
    }
}
