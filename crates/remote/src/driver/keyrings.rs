//! docs/spec/sync/keys.yaml, Held

use std::collections::{BTreeMap, BTreeSet};

use crate::RemoteResult;
use crate::config::RemoteFunction;
use crate::sync::{FunctionResult, QueryId, SubscriberId, Value};
use ::value::RingId;

use super::link::Session;
use super::ops::{OpId, Waiter};

/// docs/spec/sync/sealer.yaml, Asked
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum KeyringRead {
    Entries(RingId),
    Escrow(String),
    Find,
    /// docs/spec/sync/keys.yaml, Rooted
    Row {
        table: String,
        row: String,
    },
    Link(RingId),
    Page {
        ring: RingId,
        from: u64,
    },
    Past {
        ring: RingId,
        session: u64,
        asked: u64,
    },
    Published([u8; 32]),
    Recipients {
        ring: RingId,
        key: [u8; 16],
        cursor: KeyringCursor,
    },
    Rescue(RingId),
    Ring {
        table: String,
        row: String,
    },
    Senders {
        ring: RingId,
        key: [u8; 16],
        handle: [u8; 8],
    },
    User(String),
    Wrap(RingId),
}

/// docs/spec/sync/keys.yaml, Staged
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum KeyringCursor {
    Whole,
    After(Option<[u8; 32]>),
}

impl KeyringRead {
    /// docs/spec/sync/remote.yaml, Keyrings
    const fn kind(&self) -> &'static str {
        match self {
            Self::Find | Self::User(_) | Self::Row { .. } => "find",
            Self::Ring { .. } => "ring",
            Self::Entries(_) | Self::Page { .. } | Self::Past { .. } => "entries",
            Self::Wrap(_) | Self::Link(_) | Self::Rescue(_) => "wrap",
            Self::Published(_) => "published",
            Self::Recipients { .. } => "recipients",
            Self::Senders { .. } => "senders",
            Self::Escrow(_) => "escrow",
        }
    }
}

/// docs/spec/sync/sealer.yaml, Asked
pub type KeyringAsks = BTreeMap<KeyringRead, ::value::Object>;

/// docs/spec/sync/sealer.yaml, Asked
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum KeyringSource {
    Account([u8; 32]),
    Audience(String, String),
    User(String),
    Own,
}

/// docs/spec/sync/sealer.yaml, Asked
type Sourced = BTreeMap<KeyringSource, KeyringAsks>;

/// docs/spec/sync/remote.yaml, Keyrings
#[derive(Clone, Debug, PartialEq)]
pub enum KeyringReads {
    Moved(Sourced),
    Whole(Sourced),
}

impl Default for KeyringReads {
    fn default() -> Self {
        Self::Moved(Sourced::new())
    }
}

/// docs/spec/sync/keys.yaml, Module
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyringWrite {
    Append,
    Join,
}

impl KeyringWrite {
    #[must_use]
    pub const fn path(self) -> &'static str {
        match self {
            Self::Append => "_embedded/keyrings:append",
            Self::Join => "_embedded/keyrings:join",
        }
    }
}

/// docs/spec/sync/keys.yaml, Invited
#[derive(Clone, Debug, PartialEq)]
pub struct KeyringAppend {
    pub id: u64,
    pub write: KeyringWrite,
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
        read: KeyringRead,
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
    /// docs/spec/sync/keys.yaml, Declined
    pub sender_refused: bool,
    /// docs/spec/sync/reset.md, Refused
    pub reset: bool,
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
            sender_refused: false,
            reset: false,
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
                sender_refused: data.get("sender").and_then(Value::as_str) == Some("refused"),
                reset: crate::protocol::reset_refusal(data),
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

    /// docs/spec/sync/keys.yaml, Withheld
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
#[derive(Default)]
struct Held {
    /// docs/spec/sync/sealer.yaml, Asked
    named: BTreeMap<KeyringSource, ::value::Object>,
    batch: Place,
    handed: Option<Result<Value, KeyringRefusal>>,
}

impl Held {
    /// docs/spec/sync/sealer.yaml, Asked
    fn args(&self) -> Option<&::value::Object> {
        self.named.values().next_back()
    }
}

/// docs/spec/sync/remote.yaml, Keyrings
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Place {
    #[default]
    Unasked,
    Alone,
    In(u64),
}

/// docs/spec/sync/remote.yaml, Keyrings
#[derive(Default)]
struct Batch {
    keys: BTreeSet<KeyringRead>,
    asked: Option<Asked>,
}

/// docs/spec/sync/remote.yaml, Keyrings
struct Asked {
    id: SubscriberId,
    keys: BTreeSet<KeyringRead>,
}

#[derive(Default)]
pub(crate) struct Keyrings {
    reads: BTreeMap<KeyringRead, Held>,
    sources: BTreeMap<KeyringSource, BTreeSet<KeyringRead>>,
    batches: BTreeMap<u64, Batch>,
    /// docs/spec/sync/remote.yaml, Keyrings
    unasked: BTreeSet<KeyringRead>,
    moved: BTreeSet<u64>,
    /// docs/spec/sync/link.yaml, Results
    queries: BTreeMap<QueryId, u64>,
    seen: u64,
    /// docs/spec/sync/remote.yaml, Keyrings
    again: BTreeSet<u64>,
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
pub const KEYRING_READS: &str = "_embedded/keyrings:reads";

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
fn answer(item: &Value) -> Option<(usize, Result<Value, KeyringRefusal>)> {
    let key = item.get("key")?.as_str()?.parse().ok()?;
    if let Some(value) = item.get("value") {
        return Some((key, Ok(value.clone())));
    }
    Some((key, Err(KeyringRefusal::decode(item.get("refused")?)?)))
}

impl Keyrings {
    /// docs/spec/sync/remote.yaml, Keyrings
    pub(crate) fn want(
        &mut self,
        reads: KeyringReads,
        appends: Vec<KeyringAppend>,
        reloaded: bool,
    ) -> bool {
        if reloaded {
            for held in self.reads.values_mut() {
                held.handed = None;
            }
            self.again.extend(self.batches.keys());
        }
        let moved = self.hold(reads) || reloaded || !appends.is_empty();
        self.appends.extend(appends);
        moved
    }

    /// docs/spec/sync/remote.yaml, Keyrings; docs/spec/sync/sealer.yaml, Asked
    fn hold(&mut self, reads: KeyringReads) -> bool {
        let sourced = match reads {
            KeyringReads::Moved(sourced) => sourced,
            KeyringReads::Whole(mut sourced) => {
                for source in self.sources.keys() {
                    if !sourced.contains_key(source) {
                        sourced.insert(source.clone(), BTreeMap::new());
                    }
                }
                sourced
            }
        };
        let mut before = BTreeMap::new();
        for (source, reads) in sourced {
            let named = reads.keys().cloned().collect();
            let held = if reads.is_empty() {
                self.sources.remove(&source)
            } else {
                self.sources.insert(source.clone(), named)
            };
            let gone = held.into_iter().flatten();
            let gone: Vec<_> = gone.filter(|key| !reads.contains_key(key)).collect();
            for key in gone {
                if let Some(held) = self.reads.get_mut(&key) {
                    let read = held.args().cloned();
                    before.entry(key).or_insert(read);
                    held.named.remove(&source);
                }
            }
            for (key, read) in reads {
                let held = self.reads.entry(key.clone()).or_default();
                before.entry(key).or_insert_with(|| held.args().cloned());
                held.named.insert(source.clone(), read);
            }
        }
        let mut moved = false;
        for (key, before) in before {
            if self.reads.get(&key).and_then(Held::args) == before.as_ref() {
                continue;
            }
            moved = true;
            let Some(held) = self.unhold(&key) else {
                continue;
            };
            if !held.named.is_empty() {
                self.unasked.insert(key.clone());
                let named = held.named;
                self.reads.insert(
                    key,
                    Held {
                        named,
                        ..Held::default()
                    },
                );
            }
        }
        moved
    }

    /// docs/spec/sync/remote.yaml, Keyrings
    fn unhold(&mut self, key: &KeyringRead) -> Option<Held> {
        let held = self.reads.remove(key)?;
        self.unasked.remove(key);
        if let Place::In(at) = held.batch {
            self.leave(at, key);
        }
        Some(held)
    }

    /// docs/spec/sync/remote.yaml, Keyrings
    fn leave(&mut self, at: u64, key: &KeyringRead) {
        if let Some(batch) = self.batches.get_mut(&at) {
            batch.keys.remove(key);
            self.moved.insert(at);
        }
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
        for (at, batch) in &mut self.batches {
            self.gone.extend(batch.asked.take().map(|asked| asked.id));
            self.moved.insert(*at);
        }
        self.queries.clear();
        for held in self.reads.values_mut() {
            held.handed = None;
        }
        self.answers.push(KeyringAnswer::Restarted);
    }

    /// docs/spec/sync/remote.yaml, Keyrings; docs/spec/sync/sealer.yaml, Asked
    pub(crate) const fn answers(&mut self) -> &mut Vec<KeyringAnswer> {
        &mut self.answers
    }

    pub(crate) fn turn(&mut self, session: &mut Session) -> RemoteResult<()> {
        for id in self.gone.drain(..) {
            session.base.unsubscribe(id);
        }
        let results = session.base.latest_results();
        let mut taken = std::mem::take(&mut self.again);
        taken.extend(
            results
                .since(self.seen)
                .filter_map(|query| self.queries.get(&query)),
        );
        self.seen = results.latest();
        for at in taken {
            let Some(id) = self.subscribed(at) else {
                continue;
            };
            if session.base.latest_results().stamp(&id).is_some() {
                self.socket = session.socket();
            }
            if let Some(answered) = session.base.latest_results().get(&id) {
                self.take(at, answered);
            }
        }
        let mut rings: BTreeMap<String, BTreeSet<KeyringRead>> = BTreeMap::new();
        let mut alone = Vec::new();
        for key in std::mem::take(&mut self.unasked) {
            let Some(held) = self.reads.get(&key) else {
                continue;
            };
            match (held.batch, held.args().and_then(|args| args.get(RING))) {
                (Place::Unasked, Some(Value::String(ring))) => {
                    rings.entry(ring.clone()).or_default().insert(key);
                }
                (Place::Unasked | Place::Alone, _) => alone.push(BTreeSet::from([key])),
                (Place::In(_), _) => {}
            }
        }
        for keys in alone.into_iter().chain(rings.into_values()) {
            self.batches.insert(self.next, Batch { keys, asked: None });
            self.moved.insert(self.next);
            self.next += 1;
        }
        let mut needed = false;
        for at in std::mem::take(&mut self.moved) {
            let Some(mut batch) = self.batches.remove(&at) else {
                continue;
            };
            if batch
                .asked
                .as_ref()
                .is_some_and(|asked| asked.keys == batch.keys)
            {
                self.batches.insert(at, batch);
                continue;
            }
            if let Some(asked) = batch.asked.take() {
                self.queries.remove(&asked.id.query());
                self.gone.push(asked.id);
            }
            if batch.keys.is_empty() {
                continue;
            }
            let id = self.ask(session, at, &batch.keys)?;
            self.queries.insert(id.query(), at);
            if session.base.latest_results().stamp(&id).is_some() {
                self.again.insert(at);
            }
            batch.asked = Some(Asked {
                id,
                keys: batch.keys.clone(),
            });
            self.batches.insert(at, batch);
            needed = true;
        }
        for id in self.gone.drain(..) {
            session.base.unsubscribe(id);
        }
        for append in self.appends.drain(..) {
            session.mutation(
                Waiter::Keyring { id: append.id },
                RemoteFunction::parse(append.write.path())?,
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
        keys: &BTreeSet<KeyringRead>,
    ) -> RemoteResult<SubscriberId> {
        let mut items = Vec::with_capacity(keys.len());
        for (index, key) in keys.iter().enumerate() {
            let Some(held) = self.reads.get_mut(key) else {
                continue;
            };
            held.batch = Place::In(at);
            let Some(args) = held.args() else {
                continue;
            };
            let mut read = ::value::Object::with_capacity(2);
            read.insert("kind", Value::String(key.kind().to_owned()));
            read.insert("args", Value::Object(args.clone()));
            let mut item = ::value::Object::with_capacity(2);
            item.insert("key", Value::String(index.to_string()));
            item.insert("read", Value::Object(read));
            items.push(Value::Object(item));
        }
        if items.is_empty() {
            return Err(crate::RemoteError::protocol(
                "a keyring batch names no read",
            ));
        }
        let path = RemoteFunction::parse(KEYRING_READS)?.into_udf_path();
        let mut args = ::value::Object::with_capacity(1);
        args.insert("reads", Value::Array(items));
        Ok(session.base.subscribe(path, args))
    }

    /// docs/spec/sync/remote.yaml, Keyrings
    fn take(&mut self, at: u64, answered: &FunctionResult) {
        let items = match result(answered) {
            Ok(Value::Array(items)) => Ok(items),
            failed => {
                if self.split(at) {
                    return;
                }
                Err(failed.err().unwrap_or_else(unlisted))
            }
        };
        let asked: Vec<KeyringRead> = self.asked(at).into_iter().collect();
        let results: Vec<(KeyringRead, Result<Value, KeyringRefusal>)> = match items {
            Ok(items) => items
                .iter()
                .filter_map(answer)
                .filter_map(|(index, result)| Some((asked.get(index)?.clone(), result)))
                .collect(),
            Err(refusal) => asked
                .iter()
                .map(|key| (key.clone(), Err(refusal.clone())))
                .collect(),
        };
        let mut answered = BTreeSet::new();
        for (key, result) in results {
            let Some(held) = self
                .reads
                .get_mut(&key)
                .filter(|held| held.batch == Place::In(at))
            else {
                continue;
            };
            answered.insert(key.clone());
            // docs/spec/sync/reset.md, Refused
            if matches!(&result, Err(refusal) if refusal.reset) {
                continue;
            }
            if held.handed.as_ref() == Some(&result) {
                continue;
            }
            held.handed = Some(result.clone());
            self.answers.push(KeyringAnswer::Read { read: key, result });
        }
        for key in asked {
            if answered.contains(&key) {
                continue;
            }
            if let Some(held) = self
                .reads
                .get_mut(&key)
                .filter(|held| held.batch == Place::In(at))
            {
                held.batch = Place::Unasked;
                self.leave(at, &key);
                self.unasked.insert(key);
            }
        }
    }

    /// docs/spec/sync/remote.yaml, Keyrings
    fn subscribed(&self, at: u64) -> Option<SubscriberId> {
        Some(self.batches.get(&at)?.asked.as_ref()?.id)
    }

    /// docs/spec/sync/remote.yaml, Keyrings
    fn asked(&mut self, at: u64) -> BTreeSet<KeyringRead> {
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
                self.leave(at, key);
                self.unasked.insert(key.clone());
            }
        }
        true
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
