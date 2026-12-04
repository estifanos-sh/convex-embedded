//! docs/spec/mutations/online.yaml, Barrier; docs/spec/fields/log.yaml, Owed

use storage::Unshown;
use value::Limits;

use crate::push::Wait;
use crate::sync::{FunctionResult, SubscriberId, Value};
use crate::tick::Wedged;
use crate::{RemoteResult, fields::Spans};

use super::session::{Session, failure_parts};

/// The rows one watch names: Convex's index ranges a query reads, less one, over the four a row
/// costs `embedded:pull` `owed` (its log row, the field's live mark, a shown mark, a flagged row);
/// the deployment's `Meter.OWED` reserves five a row, a control among them, short of Convex's
/// warning line, and answers owed the rows it leaves unread (docs/spec/fields/log.yaml, Owed).
const NAMED: usize = (Limits::INDEX_RANGES - 1) / 4;

#[derive(Default)]
pub(crate) struct Owed {
    watch: Option<Watch>,
    /// The rows the store held unshown at its count of changes, read while a barrier holds.
    read: Option<(u64, Vec<Unshown>)>,
    /// docs/spec/fields/log.yaml, Holding: the watch of a `held` record's row key.
    row: Option<(SubscriberId, Wait)>,
}

struct Watch {
    id: SubscriberId,
    rows: Vec<Unshown>,
    /// The stamp of the answer last taken up.
    taken: Option<u64>,
}

impl Owed {
    /// `reached`: the results reach every push the deployment answered, so an answer is read
    /// past the commit of each row it names.
    pub(crate) fn turn(&mut self, session: &mut Session, reached: bool) -> RemoteResult<()> {
        if let (true, Some(watch)) = (reached, &mut self.watch) {
            let stamp = session.base.latest_results().stamp(&watch.id);
            if stamp.is_some() && stamp != watch.taken {
                watch.taken = stamp;
                if let Some(mut owed) = Self::answer(session, watch.id) {
                    owed.sort_by(f64::total_cmp);
                    let mut owed = owed.into_iter().peekable();
                    let mut shown = Vec::new();
                    for (at, row) in (0u32..).zip(&watch.rows) {
                        let at = f64::from(at);
                        while owed.next_if(|owed| owed.total_cmp(&at).is_lt()).is_some() {}
                        if owed.next_if(|owed| owed.total_cmp(&at).is_eq()).is_none() {
                            shown.push(row.clone());
                        }
                    }
                    if !shown.is_empty() {
                        session
                            .store
                            .write(|store| Ok(store.fields().confirmed(&shown)?))?;
                    }
                }
            }
        }
        self.refresh(session)?;
        let rows = self.read.as_ref().map_or(&[][..], |(_, rows)| &rows[..]);
        let held = self.watch.as_ref().map_or(&[][..], |watch| &watch.rows[..]);
        if held == rows {
            return Ok(());
        }
        let rows = rows.to_vec();
        if let Some(watch) = self.watch.take() {
            session.base.unsubscribe(watch.id);
        }
        if rows.is_empty() {
            return Ok(());
        }
        let id = session.pull(crate::protocol::owed_args(&rows)?)?;
        self.watch = Some(Watch {
            id,
            rows,
            taken: None,
        });
        session.need()
    }

    fn refresh(&mut self, session: &Session) -> RemoteResult<()> {
        let seen = self.read.as_ref().map(|(seen, _)| *seen);
        let read = session.store.read(|store| {
            if store.remote().envelope().barrier().is_none() {
                return Ok(None);
            }
            let changes = store.fields().owed_changes()?;
            if seen == Some(changes) {
                return Ok(Some(None));
            }
            Ok(Some(Some((changes, store.fields().unshown(NAMED)?))))
        })?;
        match read {
            None => self.read = None,
            Some(Some(read)) => self.read = Some(read),
            Some(None) => {}
        }
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Owed, Holding: whether the row key `wait` names is answered,
    /// its row's settle past the bound, the row gone or wedged; the watch follows the key the
    /// push lane waits on, and ends with it.
    pub(crate) fn passed(
        &mut self,
        session: &mut Session,
        wait: Option<&Wait>,
    ) -> RemoteResult<bool> {
        if self.row.as_ref().map(|(_, held)| held) != wait {
            if let Some((id, _)) = self.row.take() {
                session.base.unsubscribe(id);
            }
            let Some(wait) = wait else {
                return Ok(false);
            };
            let id = session.pull(crate::protocol::owed_row_args(wait))?;
            self.row = Some((id, wait.clone()));
            session.need()?;
        }
        let Some((id, _)) = &self.row else {
            return Ok(false);
        };
        let Some(FunctionResult::Value(answer)) = session.base.latest_results().get(id) else {
            return Ok(false);
        };
        let passed = Spans::open(answer.bytes(), "owed answer")?
            .present("row")
            .is_some();
        if passed && let Some((id, _)) = self.row.take() {
            session.base.unsubscribe(id);
        }
        Ok(passed)
    }

    /// Reported only while a barrier holds, so a deferred write or a tail with no call waiting
    /// moves no pending count.
    pub(crate) fn owes(&self, session: &Session) -> RemoteResult<bool> {
        session.store.read(|store| {
            if store.remote().envelope().barrier().is_none() {
                return Ok(false);
            }
            if let Some((seen, rows)) = &self.read
                && *seen == store.fields().owed_changes()?
            {
                return Ok(!rows.is_empty());
            }
            Ok(!store.fields().unshown(1)?.is_empty())
        })
    }

    /// docs/spec/fields/log.yaml, Wedged: a failed watch refuses the call waiting on it with the
    /// code its failure carries.
    pub(crate) fn wedged(&self, session: &Session) -> Option<Box<Wedged>> {
        let watch = self.watch.as_ref()?;
        let invariant = |message: String| {
            Box::new(Wedged {
                code: "EMBEDDED_INVARIANT".to_owned(),
                refusal: None,
                message,
            })
        };
        match session.base.latest_results().get(&watch.id)? {
            FunctionResult::Value(answer) => match Spans::open(answer.bytes(), "owed answer") {
                Ok(answer) => match answer.present("wedged").map(Value::decode) {
                    Some(Ok(Value::String(message))) => Some(invariant(message)),
                    _ if Self::answer(session, watch.id).is_none() => Some(invariant(
                        "embedded:pull owed answered no row list".to_owned(),
                    )),
                    _ => None,
                },
                _ => Some(invariant(
                    "embedded:pull owed answered no object".to_owned(),
                )),
            },
            failed => {
                let (message, code, refusal, _) = failure_parts(failed);
                Some(Box::new(Wedged {
                    code: code.unwrap_or_else(|| "EMBEDDED_INVARIANT".to_owned()),
                    refusal,
                    message,
                }))
            }
        }
    }

    /// The indices of the named rows the answer holds owed, or none when it is no answer.
    fn answer(session: &Session, watch: SubscriberId) -> Option<Vec<f64>> {
        let Some(FunctionResult::Value(answer)) = session.base.latest_results().get(&watch) else {
            return None;
        };
        Spans::open(answer.bytes(), "owed answer")
            .ok()?
            .array("owed")
            .ok()?
            .map(|at| match Value::decode(at) {
                Ok(Value::Float64(at)) => Some(at),
                _ => None,
            })
            .collect()
    }
}
