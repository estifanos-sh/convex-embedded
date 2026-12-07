//! docs/spec/sync/keys.yaml, Held: the keyring reads the core wants held and the appends it signed,
//! carried to `_embedded/keyrings` and answered back as the deployment sent them. The core decides
//! what to read and verifies every answer; the lane only moves them, each read a subscription the
//! deployment answers again whenever it changes, each append one mutation, and each wait ends on
//! that answer.

use std::collections::BTreeMap;

use crate::RemoteResult;
use crate::config::RemoteFunction;
use crate::sync::{FunctionResult, SubscriberId, Value};

use super::ops::Waiter;
use super::session::Session;

/// One read the core wants held: a `_embedded/keyrings` query and its arguments.
#[derive(Clone, Debug, PartialEq)]
pub struct KeyringRead {
    pub path: String,
    pub args: ::value::Object,
}

/// One append the core signed, by the number it answers under: a `_embedded/keyrings` mutation,
/// `append` or the `join` an invite's link files (docs/spec/sync/keys.yaml, Invited).
#[derive(Clone, Debug, PartialEq)]
pub struct KeyringAppend {
    pub id: u64,
    pub path: &'static str,
    pub args: ::value::Object,
}

/// What the deployment answered: a held read, by the key the core names it with, or an append.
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
}

/// A keyring read or append the deployment refused: the code and refusal its `ConvexError` data
/// names, and its words, so the keys answer it typed (docs/spec/sync/keys.yaml, Unlocked); an
/// error that names no Embedded code is the deployment's own, `EMBEDDED_REPLICATION`, as a hosted
/// query's refusal with no code is. A read of an audience whose log ordered a `Remove` of the
/// caller's account carries that log through it, as a read answers it (`removed`), which the keys
/// verify as the event of the removal (docs/spec/sync/keys.yaml, Appended).
#[derive(Clone, Debug, PartialEq)]
pub struct KeyringRefusal {
    pub code: String,
    pub refusal: Option<String>,
    pub message: String,
    pub removed: Option<Value>,
}

impl KeyringRefusal {
    /// A refusal that names no code.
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
    /// The reads the core wants held now, by key: a read it no longer names is dropped, a new
    /// one subscribed at the next turn, and one whose arguments moved subscribed afresh. Keys
    /// `reloaded` since they last asked were handed none of the answers taken before them, so
    /// every read kept is answered again at the next turn. Answers whether anything moved, so the
    /// driver turns only then.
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

    /// Every answer since the core last took them.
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

    /// The append `id` was answered.
    pub(crate) fn answered(&mut self, id: u64, answered: &FunctionResult) {
        self.answers.push(KeyringAnswer::Appended {
            id,
            result: result(answered),
        });
    }
}
