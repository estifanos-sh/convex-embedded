//! docs/spec/sync/keys.yaml, Held

use std::collections::{BTreeMap, BTreeSet};

use crate::RemoteResult;
use crate::config::RemoteFunction;
use crate::sync::{FunctionResult, SubscriberId, Value};

use super::ops::{OpId, Waiter};
use super::session::Session;

/// docs/spec/sync/remote.yaml, Keyrings
#[derive(Clone, Debug, PartialEq)]
pub struct KeyringRead {
    pub path: String,
    pub args: ::value::Object,
}

/// docs/spec/sync/keys.yaml, Invited
#[derive(Clone, Debug, PartialEq)]
pub struct KeyringAppend {
    pub id: u64,
    pub path: &'static str,
    pub args: ::value::Object,
    /// docs/spec/sync/keys.yaml, Borne
    pub carried: Option<Ridden>,
}

/// docs/spec/sync/keys.yaml, Borne
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ridden {
    pub table: String,
    pub row: String,
    pub root: [u8; 32],
}

/// docs/spec/sync/remote.yaml, Keyrings
#[derive(Clone, Debug, PartialEq)]
pub enum KeyringAnswer {
    Read {
        key: String,
        result: Result<Value, KeyringRefusal>,
    },
    Appended {
        id: u64,
        result: Result<Value, KeyringRefusal>,
    },
    /// docs/spec/sync/remote.yaml, Ended
    Unanswered { id: u64 },
    /// docs/spec/sync/remote.yaml, Keyrings; docs/spec/sync/sealer.yaml, Needed
    Restarted,
}

/// docs/spec/sync/keys.yaml, Unlocked, Appended
#[derive(Clone, Debug, PartialEq)]
pub struct KeyringRefusal {
    pub code: String,
    pub refusal: Option<String>,
    pub message: String,
    pub removed: Option<Value>,
}

impl KeyringRefusal {
    /// docs/spec/sync/remote.yaml, Keyrings
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    #[must_use]
    pub fn plain(message: String) -> Self {
        Self {
            code: "EMBEDDED_REPLICATION".to_owned(),
            refusal: None,
            message,
            removed: None,
        }
    }

    /// docs/spec/sync/remote.yaml, Keyrings
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    #[must_use]
    pub fn decode(refused: &Value) -> Option<Self> {
        let message = refused.get("message")?.as_str()?;
        Some(match refused.get("data") {
            Some(data) => Self::thrown(message, data),
            None => Self::plain(message.to_owned()),
        })
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn thrown(message: &str, data: &Value) -> Self {
        let text = |name: &str| data.get(name).and_then(Value::as_str).map(str::to_owned);
        let message = text("message").unwrap_or_else(|| message.to_owned());
        match text("code").filter(|code| code.starts_with("EMBEDDED_")) {
            Some(code) => Self {
                code,
                refusal: text("refusal"),
                message,
                removed: data.get("removed").cloned(),
            },
            None => Self::plain(message),
        }
    }
}

/// docs/spec/sync/keys.yaml, Borne
#[derive(Default)]
pub(crate) struct Borne {
    parked: BTreeMap<u64, KeyringAppend>,
    flying: BTreeSet<u64>,
}

impl Borne {
    pub(crate) fn park(&mut self, append: KeyringAppend) {
        self.parked.insert(append.id, append);
    }

    pub(crate) fn carried(
        &self,
        inserts: &[crate::push::InsertRef],
    ) -> Vec<(u64, ::value::Object)> {
        self.parked
            .values()
            .filter(|append| Self::rides(append, inserts))
            .map(|append| (append.id, append.args.clone()))
            .collect()
    }

    /// docs/spec/sync/keys.yaml, Ordered
    pub(crate) fn roots(&self, inserts: &[crate::push::InsertRef]) -> Vec<[u8; 32]> {
        self.parked
            .values()
            .filter(|append| Self::rides(append, inserts))
            .filter_map(|append| append.carried.as_ref().map(|ridden| ridden.root))
            .collect()
    }

    fn rides(append: &KeyringAppend, inserts: &[crate::push::InsertRef]) -> bool {
        append.carried.as_ref().is_some_and(|ridden| {
            inserts
                .iter()
                .any(|insert| insert.table == ridden.table && insert.local_id == ridden.row)
        })
    }

    /// docs/spec/sync/keys.yaml, Borne
    pub(crate) fn reload(&mut self) {
        let flying = &self.flying;
        self.parked.retain(|id, _| flying.contains(id));
    }

    pub(crate) fn fly(&mut self, ids: impl IntoIterator<Item = u64>) {
        self.flying.extend(ids);
    }

    /// docs/spec/sync/keys.yaml, Borne
    pub(crate) fn landed(&mut self) -> Vec<u64> {
        let flying: Vec<u64> = std::mem::take(&mut self.flying).into_iter().collect();
        for id in &flying {
            self.parked.remove(id);
        }
        flying
    }

    /// docs/spec/sync/remote.yaml, Ended
    pub(crate) fn ended(&mut self) -> Vec<u64> {
        self.flying.clear();
        std::mem::take(&mut self.parked).into_keys().collect()
    }
}

/// docs/spec/sync/remote.yaml, Keyrings
struct Held {
    read: KeyringRead,
    batch: Place,
    handed: Option<Result<Value, KeyringRefusal>>,
}

/// docs/spec/sync/remote.yaml, Keyrings
#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    Unasked,
    Alone,
    In(u64),
}

/// docs/spec/sync/remote.yaml, Keyrings
#[derive(Default)]
struct Batch {
    asked: Option<Asked>,
}

/// docs/spec/sync/remote.yaml, Keyrings
struct Asked {
    id: SubscriberId,
    keys: Vec<String>,
    taken: Option<u64>,
}

#[derive(Default)]
pub(crate) struct Keyrings {
    reads: BTreeMap<String, Held>,
    batches: BTreeMap<u64, Batch>,
    next: u64,
    gone: Vec<SubscriberId>,
    appends: Vec<KeyringAppend>,
    answers: Vec<KeyringAnswer>,
    socket: Option<OpId>,
    /// docs/spec/sync/remote.yaml, Counted
    #[cfg(feature = "counters")]
    visited: usize,
}

fn result(result: &FunctionResult) -> Result<Value, KeyringRefusal> {
    match result {
        FunctionResult::Value(value) => value
            .value()
            .map_err(|error| KeyringRefusal::plain(error.to_string())),
        FunctionResult::ErrorMessage(message) => Err(KeyringRefusal::plain(message.clone())),
        FunctionResult::ConvexError(error) => {
            Err(KeyringRefusal::thrown(&error.message, &error.data))
        }
    }
}

/// docs/spec/sync/remote.yaml, Keyrings
const READS: &str = ":reads";

/// docs/spec/sync/remote.yaml, Keyrings
const RING: &str = "root";

/// docs/spec/sync/remote.yaml, Keyrings
#[cold]
#[optimize(size)]
#[inline(never)]
fn unlisted() -> KeyringRefusal {
    KeyringRefusal::plain("a keyring batch answered no list".to_owned())
}

/// docs/spec/sync/remote.yaml, Keyrings
fn answer(item: &Value) -> Option<(String, Result<Value, KeyringRefusal>)> {
    let key = item.get("key")?.as_str()?.to_owned();
    if let Some(value) = item.get("value") {
        return Some((key, Ok(value.clone())));
    }
    Some((key, Err(KeyringRefusal::decode(item.get("refused")?)?)))
}

impl Keyrings {
    /// docs/spec/sync/remote.yaml, Keyrings
    pub(crate) fn want(
        &mut self,
        reads: BTreeMap<String, KeyringRead>,
        appends: Vec<KeyringAppend>,
        reloaded: bool,
    ) -> bool {
        if reloaded {
            for held in self.reads.values_mut() {
                held.handed = None;
            }
            for asked in self
                .batches
                .values_mut()
                .filter_map(|batch| batch.asked.as_mut())
            {
                asked.taken = None;
            }
        }
        let unmoved = !reloaded
            && appends.is_empty()
            && reads.len() == self.reads.len()
            && reads
                .iter()
                .all(|(key, read)| self.reads.get(key).is_some_and(|held| held.read == *read));
        if unmoved {
            return false;
        }
        let held = std::mem::take(&mut self.reads);
        for (key, kept) in held {
            match reads.get(&key) {
                Some(read) if *read == kept.read => {
                    self.reads.insert(key, kept);
                }
                _ => {}
            }
        }
        for (key, read) in reads {
            self.reads.entry(key).or_insert(Held {
                read,
                batch: Place::Unasked,
                handed: None,
            });
        }
        self.appends.extend(appends);
        true
    }

    /// docs/spec/sync/remote.yaml, Keyrings; docs/spec/sync/sealer.yaml, Needed
    pub(crate) fn closed(&mut self, current: Option<OpId>) {
        if self.socket.is_some() && self.socket != current {
            self.restarted();
        }
    }

    /// docs/spec/sync/remote.yaml, Keyrings; docs/spec/sync/sealer.yaml, Needed
    pub(crate) fn restarted(&mut self) {
        if self.socket.take().is_none() {
            return;
        }
        for batch in self.batches.values_mut() {
            self.gone.extend(batch.asked.take().map(|asked| asked.id));
        }
        for held in self.reads.values_mut() {
            held.handed = None;
        }
        self.answers.push(KeyringAnswer::Restarted);
    }

    /// docs/spec/sync/remote.yaml, Keyrings
    pub(crate) fn answers(&mut self) -> Vec<KeyringAnswer> {
        std::mem::take(&mut self.answers)
    }

    pub(crate) fn turn(&mut self, session: &mut Session) -> RemoteResult<()> {
        for id in self.gone.drain(..) {
            session.base.unsubscribe(id);
        }
        let mut needed = false;
        let taken: Vec<(u64, SubscriberId, Option<u64>)> = self
            .batches
            .iter()
            .filter_map(|(at, batch)| {
                let asked = batch.asked.as_ref()?;
                let stamp = session.base.latest_results().stamp(&asked.id);
                (stamp.is_some() && stamp != asked.taken).then_some((*at, asked.id, stamp))
            })
            .collect();
        for (at, id, stamp) in taken {
            if let Some(asked) = self
                .batches
                .get_mut(&at)
                .and_then(|batch| batch.asked.as_mut())
            {
                asked.taken = stamp;
            }
            self.socket = session.socket();
            if let Some(answered) = session.base.latest_results().get(&id) {
                self.take(at, answered);
            }
        }
        let mut owned: BTreeMap<u64, Vec<String>> = BTreeMap::new();
        let mut rings: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut alone = Vec::new();
        for (key, held) in &self.reads {
            match held.batch {
                Place::In(at) if self.batches.contains_key(&at) => {
                    owned.entry(at).or_default().push(key.clone());
                }
                Place::In(_) | Place::Unasked => match held.read.args.get(RING) {
                    Some(Value::String(ring)) => {
                        rings.entry(ring.clone()).or_default().push(key.clone());
                    }
                    _ => alone.push(vec![key.clone()]),
                },
                Place::Alone => alone.push(vec![key.clone()]),
            }
        }
        for keys in alone.into_iter().chain(rings.into_values()) {
            let at = self.next;
            self.next += 1;
            self.batches.insert(at, Batch::default());
            owned.insert(at, keys);
        }
        let batches = std::mem::take(&mut self.batches);
        for (at, mut batch) in batches {
            let Some(keys) = owned.remove(&at) else {
                self.gone.extend(batch.asked.map(|asked| asked.id));
                continue;
            };
            if batch.asked.as_ref().is_none_or(|asked| asked.keys != keys) {
                self.gone.extend(batch.asked.take().map(|asked| asked.id));
                let id = self.ask(session, at, &keys)?;
                batch.asked = Some(Asked {
                    id,
                    keys,
                    taken: None,
                });
                needed = true;
            }
            self.batches.insert(at, batch);
        }
        for id in self.gone.drain(..) {
            session.base.unsubscribe(id);
        }
        for append in self.appends.drain(..) {
            session.mutation(
                Waiter::Keyring { id: append.id },
                RemoteFunction::parse(append.path)?,
                append.args,
            )?;
        }
        if needed {
            session.need()?;
        }
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Keyrings
    fn ask(
        &mut self,
        session: &mut Session,
        at: u64,
        keys: &[String],
    ) -> RemoteResult<SubscriberId> {
        let mut module = None;
        let mut items = Vec::with_capacity(keys.len());
        for key in keys {
            let Some(held) = self.reads.get_mut(key) else {
                continue;
            };
            held.batch = Place::In(at);
            let Some((named, kind)) = held.read.path.rsplit_once(':') else {
                return Err(crate::RemoteError::protocol(
                    "a keyring read names no function",
                ));
            };
            module.get_or_insert_with(|| named.to_owned());
            let mut read = ::value::Object::with_capacity(2);
            read.insert("kind", Value::String(kind.to_owned()));
            read.insert("args", Value::Object(held.read.args.clone()));
            let mut item = ::value::Object::with_capacity(2);
            item.insert("key", Value::String(key.clone()));
            item.insert("read", Value::Object(read));
            items.push(Value::Object(item));
        }
        let Some(module) = module else {
            return Err(crate::RemoteError::protocol(
                "a keyring batch names no read",
            ));
        };
        let path = RemoteFunction::parse(&[module.as_str(), READS].concat())?.into_udf_path();
        let mut args = ::value::Object::with_capacity(1);
        args.insert("reads", Value::Array(items));
        Ok(session.base.subscribe(path, args))
    }

    /// docs/spec/sync/remote.yaml, Keyrings
    fn take(&mut self, at: u64, answered: &FunctionResult) {
        let results: Vec<(String, Result<Value, KeyringRefusal>)> = match result(answered) {
            Ok(Value::Array(items)) => items.iter().filter_map(answer).collect(),
            failed => {
                if self.split(at) {
                    return;
                }
                self.refuse(at, &failed.err().unwrap_or_else(unlisted))
            }
        };
        let mut answered = std::collections::BTreeSet::new();
        for (key, result) in results {
            let Some(held) = self
                .reads
                .get_mut(&key)
                .filter(|held| held.batch == Place::In(at))
            else {
                continue;
            };
            answered.insert(key.clone());
            if held.handed.as_ref() == Some(&result) {
                continue;
            }
            held.handed = Some(result.clone());
            self.answers.push(KeyringAnswer::Read { key, result });
        }
        for key in self.asked(at) {
            if answered.contains(&key) {
                continue;
            }
            if let Some(held) = self
                .reads
                .get_mut(&key)
                .filter(|held| held.batch == Place::In(at))
            {
                held.batch = Place::Unasked;
            }
        }
    }

    /// docs/spec/sync/remote.yaml, Keyrings
    fn asked(&mut self, at: u64) -> Vec<String> {
        let keys = self
            .batches
            .get(&at)
            .and_then(|batch| batch.asked.as_ref())
            .map_or_default(|asked| asked.keys.clone());
        #[cfg(feature = "counters")]
        {
            self.visited += keys.len();
        }
        keys
    }

    /// docs/spec/sync/remote.yaml, Keyrings
    fn split(&mut self, at: u64) -> bool {
        let keys = self.asked(at);
        if keys.len() < 2 {
            return false;
        }
        for key in &keys {
            if let Some(held) = self
                .reads
                .get_mut(key)
                .filter(|held| held.batch == Place::In(at))
            {
                held.batch = Place::Alone;
            }
        }
        if let Some(asked) = self
            .batches
            .get_mut(&at)
            .and_then(|batch| batch.asked.as_mut())
        {
            asked.keys.clear();
        }
        true
    }

    /// docs/spec/sync/remote.yaml, Keyrings
    fn refuse(
        &mut self,
        at: u64,
        refusal: &KeyringRefusal,
    ) -> Vec<(String, Result<Value, KeyringRefusal>)> {
        self.asked(at)
            .into_iter()
            .map(|key| (key, Err(refusal.clone())))
            .collect()
    }

    /// docs/spec/sync/remote.yaml, Counted
    #[cfg(feature = "counters")]
    pub(crate) const fn visited(&self) -> usize {
        self.visited
    }

    /// docs/spec/sync/remote.yaml, Ended
    pub(crate) fn ended(&mut self, sent: Vec<u64>) {
        let unsent = self.appends.drain(..).map(|append| append.id);
        for id in sent.into_iter().chain(unsent) {
            self.answers.push(KeyringAnswer::Unanswered { id });
        }
    }

    /// docs/spec/sync/remote.yaml, Ended
    pub(crate) const fn owed(&self) -> bool {
        !self.answers.is_empty()
    }

    /// docs/spec/sync/keys.yaml, Borne
    pub(crate) fn unanswered(&mut self, ids: Vec<u64>) {
        self.answers
            .extend(ids.into_iter().map(|id| KeyringAnswer::Unanswered { id }));
    }

    /// docs/spec/sync/remote.yaml, Keyrings
    pub(crate) fn answered(&mut self, id: u64, answered: &FunctionResult) {
        self.answers.push(KeyringAnswer::Appended {
            id,
            result: result(answered),
        });
    }
}
