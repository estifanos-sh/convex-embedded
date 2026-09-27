//! The row-sync pull lane: the pages a replica holds, its one inbox subscription, and the
//! re-runs that bring its dirty pages current.

use std::collections::BTreeMap;

use serde_json::Value as JsonValue;

use super::{
    dispatch::PushLane,
    session::{function_result_error, Session},
    subscription::{PullLane, RemoteWrite},
    RemoteSubscription,
};
use crate::{
    page::{Inbox, PageAnswer, PageRequest, PAGE_BATCH},
    protocol,
    sync::{FunctionResult, SubscriberId, Timestamp, Value},
    RemoteError, RemoteResult, RemoteTick,
};

const PAGE_ENDPOINT: &str = "embedded:page";

/// The query a held page runs, as the replica opened it.
#[derive(Debug, Clone, PartialEq)]
pub struct HeldPage {
    pub function: String,
    pub args: JsonValue,
}

/// The replica's one inbox subscription.
#[derive(Debug, Default)]
pub enum InboxState {
    #[default]
    Closed,
    Open {
        subscriber_id: SubscriberId,
        /// The inbox result whose pages this lane last re-ran.
        observed: Option<FunctionResult>,
        /// The newest commit this lane's own re-runs answered at. An inbox result from before it
        /// may still list the pages they cleaned, so none is acted on until the results reach it.
        fence: Option<Timestamp>,
    },
}

/// A page an open answered, and the cursor the page after it opens from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opened {
    pub page_id: String,
    pub continue_cursor: Option<String>,
}

#[derive(Default)]
pub struct RowsLane {
    pub pages: BTreeMap<String, HeldPage>,
    pub inbox: InboxState,
    pub epoch: i64,
}

impl RowsLane {
    /// The store subscription a page's rows are held under.
    #[must_use]
    pub fn key(page_id: &str) -> String {
        format!("page:{page_id}")
    }

    /// Opens the replica's inbox subscription, once.
    pub async fn subscribe(&mut self, session: &mut Session) -> RemoteResult<usize> {
        if matches!(self.inbox, InboxState::Open { .. }) {
            return Ok(0);
        }
        let replica = session.replica()?;
        let args = Inbox::args(&session.config.runtime, replica.as_str(), self.epoch)?;
        let mut sent = session.ensure_connected().await?;
        let subscriber_id = session
            .base
            .subscribe(protocol::pull_function()?.into_udf_path(), args);
        self.inbox = InboxState::Open {
            subscriber_id,
            observed: None,
            fence: None,
        };
        sent += session.flush_outbound().await?;
        Ok(sent)
    }

    /// Opens one page of `function(args)`, after the page it continues, and holds its rows.
    pub async fn open(
        &mut self,
        session: &mut Session,
        pushes: &mut PushLane,
        pulls: &mut PullLane,
        function: &str,
        args: JsonValue,
        after: Option<String>,
    ) -> RemoteResult<(Vec<Opened>, RemoteTick)> {
        let held = HeldPage {
            function: function.to_owned(),
            args: args.clone(),
        };
        let request = PageRequest::Open {
            function: function.to_owned(),
            args,
            after,
        };
        let (answers, mut tick) = self.request(session, pushes, &request).await?;
        let opened = answers
            .iter()
            .map(|answer| Opened {
                page_id: answer.page_id().to_owned(),
                continue_cursor: match answer {
                    PageAnswer::Rows {
                        continue_cursor, ..
                    } => continue_cursor.clone(),
                    _ => None,
                },
            })
            .collect();
        let owned = answers.into_iter().map(|answer| (answer, held.clone()));
        tick.merge(self.apply(session, pushes, pulls, owned.collect()).await?);
        Ok((opened, tick))
    }

    /// Releases a page the app dropped: the deployment forgets it and its rows leave the store
    /// unless another page holds them.
    pub async fn close(
        &mut self,
        session: &mut Session,
        pushes: &mut PushLane,
        page_id: &str,
    ) -> RemoteResult<RemoteTick> {
        let request = PageRequest::Close {
            page_id: page_id.to_owned(),
        };
        let (_, mut tick) = self.request(session, pushes, &request).await?;
        tick.merge(Self::release(session, page_id)?);
        self.pages.remove(page_id);
        Ok(tick)
    }

    /// Re-runs the pages the inbox lists, a batch of [`PAGE_BATCH`] at a time, until it reads
    /// empty.
    pub async fn drain(
        &mut self,
        session: &mut Session,
        pushes: &mut PushLane,
        pulls: &mut PullLane,
    ) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        let deadline = session.operation_deadline();
        loop {
            let InboxState::Open {
                subscriber_id,
                observed,
                fence,
            } = &self.inbox
            else {
                return Err(RemoteError::protocol("the row inbox is not subscribed"));
            };
            let current = fence.is_none_or(|fence| session.base.version().ts >= fence);
            let latest = session
                .base
                .latest_results()
                .get(subscriber_id)
                .filter(|_| current)
                .cloned();
            let settled = observed.as_ref().is_some_and(|observed| {
                Self::listed(observed).is_some_and(|ids| ids.is_empty())
            });
            let Some(latest) = latest.filter(|latest| Some(latest) != observed.as_ref()) else {
                if settled {
                    return Ok(tick);
                }
                tick.merge(session.wait_once_for_query(pushes, deadline).await?);
                continue;
            };
            let FunctionResult::Value(value) = &latest else {
                return Err(function_result_error(
                    storage::WIRE_ENDPOINT_PULL,
                    &latest,
                ));
            };
            let inbox = Inbox::decode(value.clone())?;
            if let InboxState::Open { observed, .. } = &mut self.inbox {
                *observed = Some(latest);
            }
            for batch in inbox.page_ids.chunks(PAGE_BATCH) {
                tick.merge(self.rerun(session, pushes, pulls, batch).await?);
            }
        }
    }

    async fn rerun(
        &mut self,
        session: &mut Session,
        pushes: &mut PushLane,
        pulls: &mut PullLane,
        batch: &[String],
    ) -> RemoteResult<RemoteTick> {
        let request = PageRequest::Rerun {
            page_ids: batch.to_vec(),
        };
        let (answers, mut tick) = self.request(session, pushes, &request).await?;
        let mut held = None;
        let mut owned = Vec::with_capacity(answers.len());
        for answer in answers {
            if batch.iter().any(|id| id == answer.page_id()) {
                held = self.pages.get(answer.page_id()).cloned();
            }
            let Some(page) = held.clone() else {
                return Err(RemoteError::protocol(
                    "embedded:page answered a page the replica does not hold",
                ));
            };
            owned.push((answer, page));
        }
        tick.merge(self.apply(session, pushes, pulls, owned).await?);
        Ok(tick)
    }

    async fn request(
        &mut self,
        session: &mut Session,
        pushes: &mut PushLane,
        request: &PageRequest,
    ) -> RemoteResult<(Vec<PageAnswer>, RemoteTick)> {
        let replica = session.replica()?;
        let args = request.args(&session.config.runtime, replica.as_str(), self.epoch)?;
        let (result, tick) = session
            .mutation(pushes, protocol::page_function()?, args)
            .await?;
        if let InboxState::Open { fence, .. } = &mut self.inbox {
            *fence = session.base.max_observed_timestamp();
        }
        let FunctionResult::Value(value) = result else {
            return Err(function_result_error(PAGE_ENDPOINT, &result));
        };
        Ok((PageAnswer::decode(value)?, tick))
    }

    /// Writes each answered page to the store. A split's later pieces are written before the page
    /// it split from, since a piece names the rows it took over without their documents.
    async fn apply(
        &mut self,
        session: &mut Session,
        pushes: &mut PushLane,
        pulls: &mut PullLane,
        answers: Vec<(PageAnswer, HeldPage)>,
    ) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        for (answer, held) in answers.into_iter().rev() {
            match answer {
                PageAnswer::Rows { page_id, page, .. } => {
                    tick.merge(Self::write(session, pushes, pulls, &page_id, &held, page).await?);
                    self.pages.insert(page_id, held);
                }
                PageAnswer::Refused { page_id, .. } => {
                    let empty = crate::pull::PullPage {
                        members: Vec::new(),
                        changes: Vec::new(),
                        merge: Vec::new(),
                        result: None,
                    };
                    tick.merge(Self::write(session, pushes, pulls, &page_id, &held, empty).await?);
                    self.pages.insert(page_id, held);
                }
                PageAnswer::Pending { page_id } => {
                    self.pages.insert(page_id, held);
                }
                PageAnswer::Closed { page_id } => {
                    tick.merge(Self::release(session, &page_id)?);
                    self.pages.remove(&page_id);
                }
            }
        }
        Ok(tick)
    }

    async fn write(
        session: &mut Session,
        pushes: &mut PushLane,
        pulls: &mut PullLane,
        page_id: &str,
        held: &HeldPage,
        mut page: crate::pull::PullPage,
    ) -> RemoteResult<RemoteTick> {
        let key = Self::key(page_id);
        page.result = None;
        let merge = if page.merge.is_empty() {
            Vec::new()
        } else {
            let descriptor = RemoteSubscription {
                pull_fn: held.function.clone(),
                pull_args: held.args.clone(),
                result_cache_key: key.clone(),
                cursor: None,
            };
            pulls
                .history
                .prepare_page(session, pushes, &descriptor, &page.merge, &mut [])
                .await?
        };
        let prepared =
            pulls.prepare_write(session, page, merge, FunctionResult::Value(Value::Null), &key)?;
        let RemoteWrite::Page(write, _) = prepared.write else {
            return Err(RemoteError::protocol("a page answer prepares a page write"));
        };
        let applied = session
            .store
            .write(move |store| Ok(store.remote().page().write(&write)?))?;
        Ok(Self::tick(prepared.pull_changes, &applied))
    }

    fn release(session: &Session, page_id: &str) -> RemoteResult<RemoteTick> {
        let key = Self::key(page_id);
        let now_ms = session.clock.now_ms()?;
        let applied = session
            .store
            .write(move |store| Ok(store.remote().subscription().delete(&key, now_ms)?))?;
        Ok(Self::tick(0, &applied))
    }

    fn tick(pull_changes: usize, applied: &storage::RemotePageWriteResult) -> RemoteTick {
        let mut tick = RemoteTick {
            pull_snapshots: 1,
            pull_changes_applied: pull_changes,
            rows_applied: applied.projection.committed.len(),
            ..RemoteTick::default()
        };
        for commit in &applied.projection.committed {
            for table in &commit.changed_tables {
                if !tick.changed_tables.contains(table) {
                    tick.changed_tables.push(table.clone());
                }
            }
        }
        tick
    }

    /// The page ids an inbox result lists, when it is one.
    fn listed(result: &FunctionResult) -> Option<Vec<String>> {
        match result {
            FunctionResult::Value(value) => Inbox::decode(value.clone())
                .ok()
                .map(|inbox| inbox.page_ids),
            _ => None,
        }
    }
}
