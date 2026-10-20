//! The deployment's actions the application calls: Convex's `client.action`, run on the
//! replication session's socket (`remote::Command::Action`) and never on the device, which never
//! replays an action. A local id in the arguments is sent as the hosted id it maps to; an id whose
//! pending write may still map it waits for the commit or the settlement that does, and one that
//! never will is refused `EMBEDDED_DEPENDENCY_FAILED`. With no deployment, or none the session
//! reaches, the action is refused `EMBEDDED_OFFLINE` (docs/laws/errors.md).

use binding::{CoreAnswer, Failure};
use remote::{ActionEnd, RemoteError};
use storage::{EmbeddedStore, StorageError};
use value::{Time, Value};

use crate::handlers::ids;
use crate::{ClientState, Core};

/// Convex's own words for an action whose socket went before its answer came (convex-js
/// `browser/sync/request_manager.ts`, `restart`).
const LOST: &str = "Connection lost while action was in flight";

struct Asked {
    call: u32,
    path: String,
    args: Value,
}

/// The actions waiting for their ids to map or for a session to carry them.
#[derive(Default)]
pub(crate) struct Hosted {
    waiting: Vec<Asked>,
    /// Something happened that may let a waiting action go: it arrived, a commit or a
    /// settlement moved the id mappings, or the session it waits for may have started.
    stirred: bool,
}

/// What an action's arguments are once their local ids are swapped for the hosted ids they map to.
enum Mapped {
    Ready(Value),
    Pending,
    Unmapped,
}

impl Hosted {
    pub(crate) fn ask(&mut self, call: u32, path: String, args: Value) {
        self.waiting.push(Asked { call, path, args });
        self.stirred = true;
    }

    pub(crate) fn stir(&mut self) {
        self.stirred = true;
    }

    pub(crate) fn abandon(&mut self, call: u32) {
        self.waiting.retain(|asked| asked.call != call);
    }

    pub(crate) fn quiet(&self) -> bool {
        self.waiting.is_empty()
    }
}

impl Core {
    /// Sends each waiting action whose ids map on the running session, refusing the ones that
    /// cannot run. One waiting for a session about to start waits for its start.
    pub(crate) fn send_hosted(&mut self, now: Time) {
        if !std::mem::take(&mut self.hosted.stirred) {
            return;
        }
        let open = self.is_open();
        let deployed = self.deployed(now);
        for asked in std::mem::take(&mut self.hosted.waiting) {
            if !open {
                self.outbox.settle(asked.call, crate::calls::ended());
                continue;
            }
            let args = match mapped(&self.store, &asked.args) {
                Ok(Mapped::Ready(args)) => args,
                Ok(Mapped::Pending) => {
                    self.hosted.waiting.push(asked);
                    continue;
                }
                Ok(Mapped::Unmapped) => {
                    self.outbox.settle(asked.call, unmapped());
                    continue;
                }
                Err(error) => {
                    self.outbox.settle(
                        asked.call,
                        CoreAnswer::Failed {
                            failure: Failure::from(error),
                        },
                    );
                    continue;
                }
            };
            match (&mut self.client, deployed) {
                (_, Deployed::None) => self.outbox.settle(asked.call, undeployed()),
                (ClientState::Active(client), _) if client.running() => {
                    client.action(asked.call, asked.path, args);
                }
                (_, Deployed::Starting) => {
                    self.hosted.waiting.push(asked);
                    self.hosted.stirred = true;
                }
                (_, Deployed::Unreachable) => self.outbox.settle(asked.call, unreachable()),
            }
        }
    }

    /// Whether a deployment is configured, and whether a session to it runs or starts now.
    fn deployed(&mut self, now: Time) -> Deployed {
        if !self.configured() {
            return Deployed::None;
        }
        let running = matches!(&self.client, ClientState::Active(client) if !client.ended());
        if running || self.startable(now) {
            Deployed::Starting
        } else {
            Deployed::Unreachable
        }
    }
}

#[derive(Clone, Copy)]
enum Deployed {
    None,
    Starting,
    Unreachable,
}

/// The answer an action's end is to the call that made it: the deployment's value or error, the
/// error Convex's client gives an action whose socket went, or `EMBEDDED_HOSTED_INDETERMINATE` when
/// the store's close took the socket (docs/laws/errors.md).
pub(crate) fn answer(path: &str, end: Result<ActionEnd, RemoteError>, closing: bool) -> CoreAnswer {
    let threw = |message: String, data: Option<Value>| CoreAnswer::Threw {
        failure: Failure {
            code: None,
            refusal: None,
            message,
            name: None,
            data,
            path: Some(path.to_owned()),
        },
    };
    match end {
        Ok(ActionEnd::Answered(remote::sync::FunctionResult::Value(value))) => {
            CoreAnswer::Returned {
                value: value.encode(),
            }
        }
        Ok(ActionEnd::Answered(remote::sync::FunctionResult::ConvexError(error))) => {
            threw(error.message, Some(error.data))
        }
        Ok(ActionEnd::Answered(remote::sync::FunctionResult::ErrorMessage(message))) => {
            threw(message, None)
        }
        Ok(ActionEnd::Lost) if closing => indeterminate(),
        Ok(ActionEnd::Lost) => threw(LOST.to_owned(), None),
        Err(error) => CoreAnswer::Failed {
            failure: Failure::from(error),
        },
    }
}

/// `args` with every local id swapped for the hosted id it maps to: `Pending` while one has a
/// write pending that may map it, `Unmapped` once one has none, so it never will. Mappings only
/// ever appear, so an id that mapped between the reads is read again at once.
fn mapped(store: &EmbeddedStore, args: &Value) -> Result<Mapped, StorageError> {
    let mut result = Err(StorageError::Ended);
    store.job(&mut |store| result = map(store, args))?;
    result
}

fn map(store: &EmbeddedStore, args: &Value) -> Result<Mapped, StorageError> {
    loop {
        let mut swapped = args.clone();
        let mut blocked = Vec::new();
        swap(store, &mut swapped, &mut blocked)?;
        if blocked.is_empty() {
            return Ok(Mapped::Ready(swapped));
        }
        let mut moved = false;
        for (table, id) in &blocked {
            if store.id().pending(table, id)? {
                continue;
            }
            if store
                .id()
                .read(table, id)?
                .is_none_or(|mapping| mapping.convex_id().is_none())
            {
                return Ok(Mapped::Unmapped);
            }
            moved = true;
        }
        if !moved {
            return Ok(Mapped::Pending);
        }
    }
}

fn swap(
    store: &EmbeddedStore,
    value: &mut Value,
    blocked: &mut Vec<(String, String)>,
) -> Result<(), StorageError> {
    match value {
        Value::String(text) => {
            let Some(table) = ids::owner(text) else {
                return Ok(());
            };
            match store.id().read(table, text)? {
                None => {}
                Some(mapping) => match mapping.convex_id() {
                    Some(hosted) => hosted.clone_into(text),
                    None => blocked.push((table.to_owned(), text.clone())),
                },
            }
        }
        Value::Array(items) => {
            for item in items {
                swap(store, item, blocked)?;
            }
        }
        Value::Object(fields) => {
            for field in fields.values_mut() {
                swap(store, field, blocked)?;
            }
        }
        _ => {}
    }
    Ok(())
}

#[cold]
#[inline(never)]
fn undeployed() -> CoreAnswer {
    crate::failed(&Failure::coded(
        "EMBEDDED_OFFLINE",
        "This Convex function requires a configured hosted deployment.",
    ))
}

#[cold]
#[inline(never)]
fn unreachable() -> CoreAnswer {
    crate::failed(&Failure::coded(
        "EMBEDDED_OFFLINE",
        "The deployment is not reachable, so the action cannot run.",
    ))
}

#[cold]
#[inline(never)]
fn unmapped() -> CoreAnswer {
    crate::failed(&Failure::coded(
        "EMBEDDED_DEPENDENCY_FAILED",
        "A local ID will never map to Convex: no pending insert or upload names it.",
    ))
}

#[cold]
#[inline(never)]
fn indeterminate() -> CoreAnswer {
    crate::failed(&Failure::coded(
        "EMBEDDED_HOSTED_INDETERMINATE",
        "Hosted action did not return a definitive result before the client closed.",
    ))
}
