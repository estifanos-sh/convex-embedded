//! docs/spec/fields/log.yaml, Spent

use storage::Asked;
use value::Limits;

use crate::sync::{FunctionResult, SubscriberId, Value};
use crate::tick::RemoteTick;
use crate::{RemoteResult, fields::Spans};

use super::session::Session;

/// The rows one watch names: Convex's index ranges a query reads, less one, over the two a row
/// costs `embedded:pull` `unlogged` (its log row by dot, its writer's replica).
const NAMED: usize = (Limits::INDEX_RANGES - 1) / 2;

/// The watch on the deployment's log for the rows of rejected records a member holds pending.
#[derive(Default)]
pub(crate) struct Unlogged {
    watch: Option<Watch>,
}

struct Watch {
    id: SubscriberId,
    rows: Vec<Asked>,
    taken: Option<u64>,
}

impl Unlogged {
    /// The turn's tick, and the held records the frames its answer woke placed
    /// (docs/spec/sync/peers.yaml, Released).
    pub(crate) fn turn(
        &mut self,
        session: &mut Session,
    ) -> RemoteResult<(RemoteTick, Vec<storage::PlacedHeld>)> {
        let mut tick = RemoteTick::default();
        let mut placed = Vec::new();
        if let Some(watch) = &mut self.watch {
            let stamp = session.base.latest_results().stamp(&watch.id);
            if stamp.is_some() && stamp != watch.taken {
                watch.taken = stamp;
                let mut answer = Self::answer(session, watch.id).unwrap_or_default();
                answer.sort_by(f64::total_cmp);
                let mut answer = answer.into_iter().peekable();
                let mut spent = Vec::new();
                for (at, row) in (0u32..).zip(&watch.rows) {
                    let at = f64::from(at);
                    while answer
                        .next_if(|spent| spent.total_cmp(&at).is_lt())
                        .is_some()
                    {}
                    if answer
                        .next_if(|spent| spent.total_cmp(&at).is_eq())
                        .is_some()
                    {
                        spent.push(row.clone());
                    }
                }
                if !spent.is_empty() {
                    let (committed, kept, woken) = session
                        .store
                        .write(|store| Ok(store.fields().unlogged(&spent)?))?;
                    for commit in &committed {
                        tick.committed(commit);
                    }
                    tick.revisions(kept);
                    placed = woken;
                }
            }
        }
        let rows = session
            .store
            .read(|store| Ok(store.fields().asking(NAMED)?))?;
        if self.watch.as_ref().is_some_and(|watch| watch.rows == rows) {
            return Ok((tick, placed));
        }
        if let Some(watch) = self.watch.take() {
            session.base.unsubscribe(watch.id);
        }
        if rows.is_empty() {
            return Ok((tick, placed));
        }
        let id = session.pull(crate::protocol::unlogged_args(&rows)?)?;
        self.watch = Some(Watch {
            id,
            rows,
            taken: None,
        });
        session.need()?;
        Ok((tick, placed))
    }

    /// The indices of the named rows the answer holds spent, or none when it is no answer.
    fn answer(session: &Session, watch: SubscriberId) -> Option<Vec<f64>> {
        let Some(FunctionResult::Value(answer)) = session.base.latest_results().get(&watch) else {
            return None;
        };
        Spans::open(answer.bytes(), "unlogged answer")
            .ok()?
            .array("unlogged")
            .ok()?
            .map(|at| match Value::decode(at) {
                Ok(Value::Float64(at)) => Some(at),
                _ => None,
            })
            .collect()
    }
}
