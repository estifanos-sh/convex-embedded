//! docs/spec/storage/outbox.md, Named

use crate::store::Access::Partition;
use storage::Admitted;
use value::Limits;

use crate::sync::{FunctionResult, SubscriberId, Value};
use crate::{RemoteError, RemoteResult, fields::Spans};

use super::session::{Session, function_result_error};

/// docs/spec/storage/outbox.md, Named
const ADMITTED: &str = "embedded:pull admitted";

/// docs/spec/storage/outbox.md, Named
type Answer = Vec<([u8; 16], Admitted)>;

/// docs/spec/sync/remote.yaml, Metered
const ASKED: usize = Limits::INDEX_RANGES - 1;

/// docs/spec/storage/outbox.md, Named
#[derive(Default)]
pub(crate) struct Names {
    asked: Vec<[u8; 16]>,
    watch: Option<(SubscriberId, Vec<[u8; 16]>)>,
}

impl Names {
    /// docs/spec/storage/outbox.md, Named
    pub(crate) fn ask(&mut self, replicas: Vec<[u8; 16]>) -> bool {
        let moved = self.asked != replicas;
        self.asked = replicas;
        moved
    }

    /// docs/spec/storage/outbox.md, Named
    pub(crate) fn turn(&mut self, session: &mut Session) -> RemoteResult<()> {
        if let Some((id, asked)) = &self.watch
            && let Some(answer) = Self::answer(session, *id, asked)?
        {
            session
                .store
                .step(Partition, |store| Ok(store.replica().admitted(&answer)?))?;
            self.asked.retain(|replica| !asked.contains(replica));
        }
        let asking: Vec<[u8; 16]> = self.asked.iter().take(ASKED).copied().collect();
        if self
            .watch
            .as_ref()
            .is_some_and(|(_, asked)| *asked == asking)
        {
            return Ok(());
        }
        if let Some((id, _)) = self.watch.take() {
            session.base.unsubscribe(id);
        }
        if asking.is_empty() {
            return Ok(());
        }
        let id = session.pull(crate::protocol::admitted_args(&asking))?;
        self.watch = Some((id, asking));
        session.need()
    }

    /// docs/spec/storage/outbox.md, Named
    fn answer(
        session: &Session,
        watch: SubscriberId,
        asked: &[[u8; 16]],
    ) -> RemoteResult<Option<Answer>> {
        let Some(result) = session.base.latest_results().get(&watch) else {
            return Ok(None);
        };
        let FunctionResult::Value(answer) = result else {
            return Err(function_result_error(ADMITTED, result));
        };
        let named: Option<Vec<Option<Admitted>>> = Spans::open(answer.bytes(), "admitted answer")
            .ok()
            .and_then(|spans| spans.array("admitted").ok())
            .and_then(|each| {
                each.map(|each| match Value::decode(each).ok()? {
                    Value::Null => Some(Some(Admitted::Never)),
                    Value::Object(admitted) if admitted.get("other").is_some() => Some(None),
                    Value::Object(admitted) => match admitted.get("key")? {
                        Value::Null => Some(Some(Admitted::Under(None))),
                        Value::String(key) => value::Hex::decode(key)
                            .and_then(|key| <[u8; 32]>::try_from(key).ok())
                            .map(|key| Some(Admitted::Under(Some(key)))),
                        _ => None,
                    },
                    _ => None,
                })
                .collect()
            });
        match named {
            Some(named) if named.len() == asked.len() => {
                let named: Option<Vec<Admitted>> = named.into_iter().collect();
                named
                    .map(|named| Some(asked.iter().copied().zip(named).collect()))
                    .ok_or_else(|| {
                        RemoteError::protocol(
                            "an admitted answer names a replica another identity was admitted under",
                        )
                    })
            }
            _ => Err(RemoteError::protocol(
                "an admitted answer names no admission for each replica it was asked",
            )),
        }
    }
}
