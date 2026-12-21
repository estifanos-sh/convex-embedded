//! docs/spec/storage/outbox.md, Named

use crate::store::Access::Partition;
use storage::Admitted;
use value::Limits;

use crate::sync::{FunctionResult, SubscriberId, Value};
use crate::{RemoteResult, fields::Spans};

use super::session::Session;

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
            && let Some(answer) = Self::answer(session, *id, asked)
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
    ) -> Option<Vec<([u8; 16], Admitted)>> {
        let Some(FunctionResult::Value(answer)) = session.base.latest_results().get(&watch) else {
            return None;
        };
        let named: Vec<Admitted> = Spans::open(answer.bytes(), "admitted answer")
            .ok()?
            .array("admitted")
            .ok()?
            .map(|each| match Value::decode(each).ok()? {
                Value::Null => Some(Admitted::Never),
                Value::Object(admitted) => match admitted.get("key")? {
                    Value::Null => Some(Admitted::Under(None)),
                    Value::String(key) => value::Hex::decode(key)
                        .and_then(|key| <[u8; 32]>::try_from(key).ok())
                        .map(|key| Admitted::Under(Some(key))),
                    _ => None,
                },
                _ => None,
            })
            .collect::<Option<_>>()?;
        (named.len() == asked.len()).then(|| asked.iter().copied().zip(named).collect())
    }
}
