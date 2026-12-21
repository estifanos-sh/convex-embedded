//! docs/spec/sync/keys.yaml, Held

use std::collections::BTreeMap;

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
    pub carried: Option<(String, String)>,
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
    flying: Vec<u64>,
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
            .filter(|append| {
                append.carried.as_ref().is_some_and(|(table, row)| {
                    inserts
                        .iter()
                        .any(|insert| insert.table == *table && insert.local_id == *row)
                })
            })
            .map(|append| (append.id, append.args.clone()))
            .collect()
    }

    pub(crate) fn fly(&mut self, ids: impl IntoIterator<Item = u64>) {
        self.flying.extend(ids);
    }

    /// docs/spec/sync/keys.yaml, Borne
    pub(crate) fn landed(&mut self) -> Vec<u64> {
        let flying = std::mem::take(&mut self.flying);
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

struct Held {
    read: KeyringRead,
    id: Option<SubscriberId>,
    taken: Option<u64>,
}

#[derive(Default)]
pub(crate) struct Keyrings {
    reads: BTreeMap<String, Held>,
    gone: Vec<SubscriberId>,
    appends: Vec<KeyringAppend>,
    answers: Vec<KeyringAnswer>,
    socket: Option<OpId>,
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
                held.taken = None;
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
        for (key, mut kept) in held {
            match reads.get(&key) {
                Some(read) if *read == kept.read => {
                    self.reads.insert(key, kept);
                }
                _ => self.gone.extend(kept.id.take()),
            }
        }
        for (key, read) in reads {
            self.reads.entry(key).or_insert(Held {
                read,
                id: None,
                taken: None,
            });
        }
        self.appends.extend(appends);
        true
    }

    /// docs/spec/sync/remote.yaml, Keyrings; docs/spec/sync/sealer.yaml, Needed
    pub(crate) fn closed(&mut self, sockets: Vec<OpId>) {
        if sockets
            .into_iter()
            .any(|socket| self.socket == Some(socket))
        {
            self.restarted();
        }
    }

    /// docs/spec/sync/remote.yaml, Keyrings; docs/spec/sync/sealer.yaml, Needed
    pub(crate) fn restarted(&mut self) {
        if self.socket.take().is_none() {
            return;
        }
        for held in self.reads.values_mut() {
            self.gone.extend(held.id.take());
            held.taken = None;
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
        for (key, held) in &mut self.reads {
            let Some(id) = &held.id else {
                let path = RemoteFunction::parse(&held.read.path)?.into_udf_path();
                held.id = Some(session.base.subscribe(path, held.read.args.clone()));
                needed = true;
                continue;
            };
            let stamp = session.base.latest_results().stamp(id);
            if stamp.is_none() || stamp == held.taken {
                continue;
            }
            held.taken = stamp;
            self.socket = session.socket();
            if let Some(answered) = session.base.latest_results().get(id) {
                self.answers.push(KeyringAnswer::Read {
                    key: key.clone(),
                    result: result(answered),
                });
            }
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
