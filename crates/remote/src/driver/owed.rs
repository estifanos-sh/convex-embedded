//! docs/spec/mutations/online.yaml, Barrier; docs/spec/fields/log.yaml, Owed

use crate::store::Access::Partition;
use storage::Unshown;
use value::Limits;

use crate::push::Wait;
use crate::sync::{FunctionResult, SubscriberId, Value};
use crate::tick::Wedged;
use crate::{ConvexArgs, RemoteResult, fields::Spans};

use super::session::{Session, failure_parts};

/// docs/spec/fields/log.yaml, Owed
const NAMED: usize = (Limits::INDEX_RANGES - 1) / 4;

#[derive(Default)]
pub(crate) struct Owed {
    watch: Option<Watch<Unshown>>,
    /// docs/spec/sync/remote.yaml, Metered
    read: Option<(u64, Vec<Unshown>)>,
    /// docs/spec/fields/log.yaml, Hold
    row: Option<(SubscriberId, Wait)>,
}

/// docs/spec/sync/remote.yaml, Metered
pub(super) struct Watch<Row> {
    pub(super) id: SubscriberId,
    pub(super) rows: Vec<Row>,
    /// docs/spec/sync/remote.yaml, Metered
    pub(super) taken: Option<u64>,
}

impl<Row: Clone + PartialEq> Watch<Row> {
    /// docs/spec/sync/remote.yaml, Metered
    pub(super) fn over(
        held: &mut Option<Self>,
        session: &mut Session,
        rows: &[Row],
        args: fn(&[Row]) -> RemoteResult<ConvexArgs>,
    ) -> RemoteResult<()> {
        if held.as_ref().map_or(&[][..], |watch| &watch.rows[..]) == rows {
            return Ok(());
        }
        if let Some(watch) = held.take() {
            session.base.unsubscribe(watch.id);
        }
        if rows.is_empty() {
            return Ok(());
        }
        let id = session.pull(args(rows)?)?;
        *held = Some(Self {
            id,
            rows: rows.to_vec(),
            taken: None,
        });
        session.need()
    }
}

impl Owed {
    /// docs/spec/sync/remote.yaml, Metered
    pub(crate) fn turn(&mut self, session: &mut Session, reached: bool) -> RemoteResult<()> {
        if let (true, Some(watch)) = (reached, &mut self.watch) {
            let stamp = session.base.latest_results().stamp(&watch.id);
            if stamp.is_some() && stamp != watch.taken {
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
                            .step(Partition, |store| Ok(store.fields().confirmed(&shown)?))?;
                    }
                }
                watch.taken = stamp;
            }
        }
        self.refresh(session)?;
        let rows = self.read.as_ref().map_or(&[][..], |(_, rows)| &rows[..]);
        Watch::over(&mut self.watch, session, rows, crate::protocol::owed_args)
    }

    fn refresh(&mut self, session: &Session) -> RemoteResult<()> {
        let seen = self.read.as_ref().map(|(seen, _)| *seen);
        let read = session.store.step(Partition, |store| {
            if store.barrier().read().is_none() {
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

    /// docs/spec/fields/log.yaml, Owed, Hold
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

    /// docs/spec/sync/remote.yaml, Metered
    pub(crate) fn owes(&self, session: &Session) -> RemoteResult<bool> {
        session.store.step(Partition, |store| {
            if store.barrier().read().is_none() {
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

    /// docs/spec/fields/log.yaml, Wedged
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

    /// docs/spec/sync/remote.yaml, Metered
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
