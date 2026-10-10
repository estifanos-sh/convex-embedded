//! The row-sync pull lane: the pages a replica holds for the scope's replicated queries, its one
//! inbox subscription, and the re-runs that bring its dirty pages current. Every page write goes
//! through the pull lane's write queue, one batch at a time.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::future::Future;
use std::ops::Bound;
use std::pin::Pin;

use super::{
    backlog::Backlog,
    dispatch::PushLane,
    history::{PreparedMerge, Query},
    scope::Scope,
    session::{function_result_error, Session},
    subscription::{HeldWrite, PendingRemoteWrite, PullLane, RemoteWrite, WriteQueue},
    RemoteSubscription,
};
use crate::{
    codec::{self, Object},
    fields::Fields,
    page::{Answered, Inbox, PageAnswer, PageRead, PageRequest, Watch, Watched, PAGE_BATCH},
    protocol, pull,
    push::ReplicaId,
    sync::{FunctionResult, QueryId, SubscriberId, Timestamp, Value},
    QueryRefusal, RemoteError, RemoteResult, RemoteTick,
};

const PAGE_ENDPOINT: &str = "embedded:page";

/// A lane step's future, boxed where it leaves the lane so no caller's state machine inlines it.
pub(crate) type Step<'a, T> = Pin<Box<dyn Future<Output = RemoteResult<T>> + Send + 'a>>;
/// The page answers held pages' watches gave, and the stamp of the result each came from, by
/// page.
type Answers = (Vec<(PageAnswer, HeldPage)>, Vec<(String, u64)>);
/// The merge history a request's answers need, or the answer whose history failed and why.
type Merges<'a> = Pin<
    Box<dyn Future<Output = Result<Vec<Vec<PreparedMerge>>, (usize, RemoteError)>> + Send + 'a>,
>;
const PAGE_KEY: &str = "page:";
/// The replay fence a page write lost to a crash holds, keyed apart from every page.
pub(crate) const FENCE: &str = PAGE_KEY;
/// The write that clears an orphaned entry's retained result, keyed apart from every page.
const ORPHAN_KEY: &str = "orphan:";
/// One segment of a page's position among its entry's pages.
const SEGMENT: usize = 4;
const FIRST: &str = "0000";
/// Retired replicas one store read takes up.
const RETIRED_BATCH: usize = 8;

/// A held page's watch subscription, and the answer the lane last took up from it.
struct PageWatch {
    subscriber_id: SubscriberId,
    /// The stamp of the answer taken up.
    taken: Option<u64>,
}

/// The query a held page runs, as the replica opened it, and what the lane keeps of its own
/// retained result: whether it has one and where a later page continues it. The result itself
/// is the page's record in the store, and is held here only while a write carrying a newer one
/// has yet to land.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct HeldPage {
    pub function: String,
    pub args: Value,
    /// The scope entry it was opened for.
    pub scope: String,
    /// Where it sits among the entry's pages, in byte order: segments of four hex digits, empty
    /// for the page the entry opened. A split's pieces extend the position of the page they split
    /// from, so they sort after it and before whatever followed it.
    pub position: String,
    /// The retained result the page's query answers into.
    pub result_key: String,
    /// Whether the page holds a result of its own; the entry's result is every page's, in
    /// position order.
    answered: bool,
    end: Option<End>,
    /// The page's newest result while the store's record of the page is older.
    fresh: Option<Fresh>,
}

/// Where a later page can continue a held one: its continue cursor while it is not done, and the
/// row its last item is.
#[derive(Debug, Clone, PartialEq, Eq)]
struct End {
    cursor: String,
    last: Option<String>,
}

impl End {
    fn of(result: &pull::PullResult) -> Option<Self> {
        if result.skeleton.get("isDone") != Some(&Value::Boolean(false)) {
            return None;
        }
        let cursor = result.skeleton.get("continueCursor")?.as_str()?.to_owned();
        let last = result
            .rows
            .iter()
            .filter_map(|row| match RowsLane::item(&row.path)? {
                (index, "") => Some((index, row.row_id.as_str())),
                _ => None,
            })
            .max_by_key(|(index, _)| *index)
            .map(|(_, row)| row.to_owned());
        Some(Self { cursor, last })
    }
}

/// A page's result the store's record does not hold yet, and the generation of the write that
/// carries it once one is staged: that write landing makes the record hold it.
#[derive(Debug, Clone, PartialEq)]
struct Fresh {
    result: Option<pull::PullResult>,
    generation: Option<u64>,
}

impl HeldPage {
    /// Whether the scope entry opened it, rather than a split of the page it opened.
    #[must_use]
    pub(crate) fn primary(&self) -> bool {
        self.position.is_empty()
    }

    /// The page as its query asks it, without the answer it holds: what a new answer replaces.
    fn asked(&self) -> Self {
        Self {
            function: self.function.clone(),
            args: self.args.clone(),
            scope: self.scope.clone(),
            position: self.position.clone(),
            result_key: self.result_key.clone(),
            answered: false,
            end: None,
            fresh: None,
        }
    }

    /// The page as an answer leaves it, `result` its own until its write lands.
    fn answer(&mut self, result: Option<pull::PullResult>) {
        self.answered = result.is_some();
        self.end = result.as_ref().and_then(End::of);
        self.fresh = Some(Fresh {
            result,
            generation: None,
        });
    }

    /// The page as the store's record of it holds `result`.
    fn recorded(&mut self, result: Option<&pull::PullResult>) {
        self.answered = result.is_some();
        self.end = result.and_then(End::of);
        self.fresh = None;
    }

    /// Where a later page can continue this one: its continue cursor while it is not done, and
    /// the row its last item is.
    fn end(&self) -> Option<(&str, Option<&str>)> {
        self.end
            .as_ref()
            .map(|end| (end.cursor.as_str(), end.last.as_deref()))
    }

    /// Whether `args` asks this page's query, whatever page of it.
    fn asks(&self, function: &str, args: &Value) -> bool {
        const PAGINATION: &str = "paginationOpts";
        self.function == function
            && match (&self.args, args) {
                (Value::Object(held), Value::Object(asked)) => {
                    held.len() == asked.len()
                        && held
                            .iter()
                            .all(|(key, value)| key == PAGINATION || asked.get(key) == Some(value))
                }
                _ => self.args == *args,
            }
    }
}

/// Where a scope entry's first page opens: at its query's start, after the held page its cursor
/// continues (with the hosted cursor in its arguments), alone from its hosted cursor or its local
/// cursor's boundary row when no held page ends there, or never, when its cursor names neither.
/// A lone start names the endpoint whose holding would let it open after a page instead.
enum Start {
    First,
    After {
        page_id: String,
        args: Value,
    },
    Lone {
        args: Value,
        boundary: Option<Value>,
        wants: Endpoint,
    },
    Orphan,
}

/// Where a later page continues a held one, as `ends` and `lasts` file it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Endpoint {
    End(String),
    Last(String),
}

/// The replica's one inbox subscription.
#[derive(Debug, Default)]
pub(crate) enum InboxState {
    #[default]
    Closed,
    Open {
        subscriber_id: SubscriberId,
        /// The stamp of the inbox result whose pages this lane last took up, forgotten by each
        /// page mutation: Convex sends no result that equals the last, so a page dirtied again
        /// after its re-run read it is listed by a result equal to this one.
        observed: Option<u64>,
        /// The newest commit this lane's own page mutations answered at. An inbox result from
        /// before it may still list the pages they cleaned, so none is acted on until the results
        /// reach it.
        fence: Option<Timestamp>,
    },
}

/// Where a scope entry stands, for the counts a tick reports.
#[derive(Debug, Clone, Copy, Default)]
struct Standing {
    /// Its first page's rows are in the store.
    landed: bool,
    /// Why it is held back, when it is.
    back: Option<Mark>,
}

impl Standing {
    fn waiting(self) -> bool {
        self.back.is_none() && !self.landed
    }

    /// Whether its query is refused on its own watch.
    fn refuses(self) -> bool {
        self.back.is_some()
    }

    /// Whether it may open a page.
    fn opens(self) -> bool {
        !matches!(self.back, Some(Mark::Invalid | Mark::Failed))
    }
}

/// What falls due: a refused page read again, or a failed entry opened again.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Retry {
    Page(String),
    Entry(String),
}

/// The first wait before asking again, and the longest: each retry waits twice the last.
const RETRY_FIRST_MS: u64 = 250;
const RETRY_LONGEST_MS: u64 = 30_000;

/// The wait before asking again what failed `attempts` times in a row.
pub(crate) fn retry_wait(attempts: u32) -> u64 {
    RETRY_FIRST_MS
        .saturating_mul(1 << attempts.min(16))
        .min(RETRY_LONGEST_MS)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mark {
    Landed,
    /// It asks a page no query can: a page size that is not a whole number of at least 1.
    /// Permanent while the entry stays in the scope.
    Invalid,
    /// The handler refused its first page.
    Refused,
    /// Its pages' merge history could not be prepared: reported once, and not opened again while
    /// it stays in the scope.
    Failed,
    /// A later page whose cursor continues no held page.
    Orphaned,
}

#[derive(Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent lifecycle facts: restored, scoped, and what a turn owes"
)]
pub(crate) struct RowsLane {
    pub pages: BTreeMap<String, HeldPage>,
    /// Each entry's pages by `scope \0 position`, so an entry's pages are one ordered range.
    entries: BTreeMap<String, String>,
    pub inbox: InboxState,
    pub epoch: i64,
    restored: bool,
    /// The pages whose rows the store holds: restored, or written since.
    landed: BTreeSet<String>,
    /// Where each scope entry stands, by key: exactly the scope's keys.
    standings: BTreeMap<String, Standing>,
    /// The entries of `standings` waiting on their first page, and those held back.
    waiting: usize,
    refused: usize,
    /// Scope entries that hold no page and are to open one: none failed, orphaned or invalid.
    opening: BTreeSet<String>,
    /// Later pages whose cursor continues no held page, and those waiting on a pending page of
    /// their query: opened again once a page a later page can open after is held.
    orphans: BTreeSet<String>,
    /// Held pages still pending their first answer, by `function` and page id: a later page of
    /// the same query waits on one rather than being orphaned.
    pendings: BTreeSet<(String, String)>,
    /// Whether the scope was ever written.
    scoped: bool,
    /// While the lane opens the scope, the entries waiting on an endpoint no held page offers
    /// yet, by that endpoint, and those a page held since offers it to: holding a page wakes its
    /// dependents alone, so opening a chain never rescans every waiting entry.
    blocked: BTreeMap<Endpoint, Vec<String>>,
    unblocked: Vec<String>,
    /// The entries a scope written this session named. Only such an entry's leaving closes its
    /// pages: a page restored at open stays held, its rows kept, until the app subscribes to its
    /// query and drops it again.
    subscribed: BTreeSet<String>,
    /// Refusals begun (with why) or ended (`None`) since the turn last reported them, by entry.
    refusals: BTreeMap<String, Option<String>>,
    /// Each held page a later page can open after, by `function \0 continue cursor`.
    ends: BTreeSet<(String, String)>,
    /// The same pages by `function \0 row id` of their last item, for a later page named by the
    /// row its local cursor stands after.
    lasts: BTreeSet<(String, String)>,
    /// Held pages whose newest result the store's record does not hold yet.
    fresh: BTreeSet<String>,
    /// The manifest each entry's page last went stale on: a restart that meets it again moved
    /// nothing, so the entry is held instead.
    stale: BTreeMap<String, Vec<pull::PullMerge>>,
    /// Entries whose page the store refused, read whole again since and not yet landed.
    rereading: BTreeSet<String>,
    /// Each refused page's retries so far and when it is read again, by page; and each entry
    /// held back after a failure, by entry. A refusal is never a resting state: what is refused
    /// is asked again, ever less often, until it lands.
    retries: BTreeMap<String, (u32, u64)>,
    reopens: BTreeMap<String, (u32, u64)>,
    /// The same, in the order they fall due.
    due: BTreeSet<(u64, Retry)>,
    /// The deployment time each held page's landed answer was read at, by page, and the same
    /// pages ordered by it: the earliest is the time every held page has answered at or after.
    answered: BTreeMap<String, u64>,
    answered_order: BTreeSet<(u64, String)>,
    /// Whether history that went stale dropped pages the turn must open again.
    reopening: bool,
    /// Pages the observed inbox listed, or whose watch split, that no re-run has taken up yet.
    backlog: Backlog,
    /// Held pages a rebased replay is waiting on a re-read of, issued after its verdict.
    rereads: BTreeSet<String>,
    /// Each held page's watch while the replica watches its pages, by page, and the page each
    /// watch's query answers for.
    watches: BTreeMap<String, PageWatch>,
    watching: BTreeMap<QueryId, String>,
    /// Held pages not yet watched, and watched pages no longer held: what the next subscribe
    /// changes, so it costs the pages that came and went, never every page held.
    unwatched: BTreeSet<String>,
    unheld: BTreeSet<String>,
    /// Watched pages whose latest answer may not be taken up yet: those whose result is newer
    /// than `seen`, the newest result stamp the lane has looked through, and those whose answer a
    /// turn has yet to record as taken.
    untaken: BTreeSet<String>,
    seen: u64,
    /// Pages to release on the deployment: listed by the inbox but unknown here, dropped because
    /// the store could not hold what they answered, or whose entry left the scope.
    closing: BTreeSet<String>,
    /// The store subscriptions of pages held at an epoch the deployment has left, or dropped for
    /// history that went stale. Their rows stay until every scope entry holds a page again, so
    /// neither a rebase nor a restart empties a query.
    superseded: Vec<String>,
    /// The replica whose store this lane last took up retired replicas for.
    retiring: Option<String>,
    /// Whether a rebase superseded the pages since the turn last opened what the scope holds.
    rebased: bool,
    /// The pin each entry's pages were opened at, by entry, as `pin` renders it. An entry restored
    /// from the store is absent until its pages are checked against its pin.
    pins: BTreeMap<String, String>,
    /// Entries whose pin moved, or whose restored pages are not yet checked against it.
    repinning: BTreeSet<String>,
}

impl RowsLane {
    /// The store subscription a page's rows are held under.
    #[must_use]
    pub(crate) fn key(page_id: &str) -> String {
        format!("{PAGE_KEY}{page_id}")
    }

    /// The page a store subscription holds, when it holds one.
    #[must_use]
    pub(crate) fn page_id(key: &str) -> Option<&str> {
        key.strip_prefix(PAGE_KEY)
    }

    fn entry(scope: &str, position: &str) -> String {
        format!("{scope}\u{0}{position}")
    }

    fn hold(&mut self, page_id: &str, page: HeldPage) {
        if let Some(held) = self.pages.remove(page_id) {
            self.unmark(page_id, &held);
        }
        self.opening.remove(&page.scope);
        self.orphans.remove(&page.scope);
        self.mark(&page.scope, Mark::Orphaned, false);
        if page.primary() {
            let landed = self.landed.contains(page_id);
            self.mark(&page.scope, Mark::Landed, landed);
        }
        self.entries
            .insert(Self::entry(&page.scope, &page.position), page_id.to_owned());
        if page.fresh.is_some() {
            self.fresh.insert(page_id.to_owned());
        }
        if !page.answered {
            self.pendings
                .insert((page.function.clone(), page_id.to_owned()));
        }
        if let Some((cursor, last)) = page.end() {
            if !self.orphans.is_empty() {
                self.opening.extend(std::mem::take(&mut self.orphans));
                self.reopening = true;
            }
            let end = format!("{}\0{cursor}", page.function);
            let last = last.map(|last| format!("{}\0{last}", page.function));
            self.wake(&Endpoint::End(end.clone()));
            self.ends.insert((end, page_id.to_owned()));
            if let Some(last) = last {
                self.wake(&Endpoint::Last(last.clone()));
                self.lasts.insert((last, page_id.to_owned()));
            }
        }
        if !self.watches.contains_key(page_id) {
            self.unwatched.insert(page_id.to_owned());
        }
        self.unheld.remove(page_id);
        self.pages.insert(page_id.to_owned(), page);
    }

    /// Readies the entries waiting on `endpoint`.
    fn wake(&mut self, endpoint: &Endpoint) {
        if let Some(keys) = self.blocked.remove(endpoint) {
            self.unblocked.extend(keys);
        }
    }

    /// Drops a held page; an entry in the scope left with no page opens one again.
    fn forget(&mut self, page_id: &str) -> bool {
        self.landed.remove(page_id);
        self.retried(Retry::Page(page_id.to_owned()));
        if let Some(at) = self.answered.remove(page_id) {
            self.answered_order.remove(&(at, page_id.to_owned()));
        }
        let Some(held) = self.pages.remove(page_id) else {
            return false;
        };
        self.unwatched.remove(page_id);
        if self.watches.contains_key(page_id) {
            self.unheld.insert(page_id.to_owned());
        }
        self.unmark(page_id, &held);
        if held.primary() {
            self.mark(&held.scope, Mark::Landed, false);
        }
        if self.entry_pages(&held.scope).next().is_none()
            && self
                .standings
                .get(&held.scope)
                .is_some_and(|standing| standing.opens())
        {
            self.opening.insert(held.scope);
        }
        true
    }

    /// Sets one of an entry's marks, keeping the counts; whether it changed.
    fn mark(&mut self, key: &str, mark: Mark, on: bool) -> bool {
        let Some(standing) = self.standings.get_mut(key) else {
            return false;
        };
        let before = *standing;
        if mark == Mark::Landed {
            standing.landed = on;
        } else if on && standing.back != Some(Mark::Invalid) {
            standing.back = Some(mark);
        } else if !on && standing.back == Some(mark) {
            standing.back = None;
        }
        let after = *standing;
        let changed = before.landed != after.landed || before.back != after.back;
        self.count(Some(before), Some(after));
        if before.refuses() && !after.refuses() {
            self.refusals.insert(key.to_owned(), None);
        }
        if matches!(mark, Mark::Failed) && on {
            self.opening.remove(key);
        }
        changed
    }

    fn count(&mut self, before: Option<Standing>, after: Option<Standing>) {
        for (standing, add) in [(before, false), (after, true)] {
            let Some(standing) = standing else {
                continue;
            };
            for (count, holds) in [
                (&mut self.waiting, standing.waiting()),
                (&mut self.refused, standing.back.is_some()),
            ] {
                if holds {
                    *count = if add { *count + 1 } else { *count - 1 };
                }
            }
        }
    }

    /// Takes up a scope write: entries it released close their pages, and entries it held open
    /// theirs or reopen them at a moved pin. An entry no scope of this session named, restored at
    /// open, is not one that left. Costs the entries the write names, never the scope held.
    pub(crate) fn rescope(
        &mut self,
        released: &BTreeSet<String>,
        held: &BTreeSet<String>,
        scope: &Scope,
    ) {
        self.scoped = true;
        for key in released {
            let standing = self.standings.remove(key);
            self.count(standing, None);
            self.opening.remove(key);
            self.orphans.remove(key);
            self.stale.remove(key);
            self.rereading.remove(key);
            self.retried(Retry::Entry(key.clone()));
            self.pins.remove(key);
            self.repinning.remove(key);
            // The key stays named: pages of it that restore finds later close there.
            if self.subscribed.contains(key) {
                let pages = self
                    .entry_pages(key)
                    .map(|(_, page_id)| page_id.clone())
                    .collect::<Vec<_>>();
                self.closing.extend(pages);
            }
        }
        for key in held {
            let Some(subscription) = scope.get(key) else {
                continue;
            };
            self.subscribed.insert(key.clone());
            if self.pins.get(key) != Some(&Self::pin(subscription)) {
                self.repinning.insert(key.clone());
            }
            if self.standings.contains_key(key) {
                continue;
            }
            let standing = Standing {
                landed: self
                    .entries
                    .get(&Self::entry(key, ""))
                    .is_some_and(|page_id| self.landed.contains(page_id)),
                back: (!subscription.paged()).then_some(Mark::Invalid),
            };
            self.count(None, Some(standing));
            self.standings.insert(key.clone(), standing);
            if !standing.opens() {
                self.refusals.insert(
                    key.clone(),
                    Some(
                        RemoteError::InvalidConfig(
                            "a replicated query's page size is not a whole number of at least 1"
                                .to_owned(),
                        )
                        .describe(),
                    ),
                );
            } else if self.entry_pages(key).next().is_none() {
                self.opening.insert(key.clone());
            }
        }
    }

    fn unmark(&mut self, page_id: &str, held: &HeldPage) {
        self.entries
            .remove(&Self::entry(&held.scope, &held.position));
        self.fresh.remove(page_id);
        if !held.answered {
            self.pendings
                .remove(&(held.function.clone(), page_id.to_owned()));
        }
        if let Some((cursor, last)) = held.end() {
            self.ends
                .remove(&(format!("{}\0{cursor}", held.function), page_id.to_owned()));
            if let Some(last) = last {
                self.lasts
                    .remove(&(format!("{}\0{last}", held.function), page_id.to_owned()));
            }
        }
    }

    /// The held pages `index` names under `key`.
    fn marked<'a>(
        index: &'a BTreeSet<(String, String)>,
        key: &'a str,
    ) -> impl Iterator<Item = &'a String> + 'a {
        index
            .range((key.to_owned(), String::new())..)
            .take_while(move |(marked, _)| marked == key)
            .map(|(_, page_id)| page_id)
    }

    /// Where `subscription`'s first page opens.
    fn start(&self, subscription: &RemoteSubscription) -> Start {
        let function = &subscription.pull_fn;
        let asked = |page_id: &String| {
            self.pages
                .get(page_id)
                .filter(|page| page.asks(function, &subscription.pull_args))
                .and_then(|page| Some((page_id.clone(), page.end()?.0)))
        };
        if let Some(cursor) = &subscription.cursor {
            let Some(row) = cursor.boundary.get("rowId").and_then(Value::as_str) else {
                return Start::Orphan;
            };
            let key = format!("{function}\0{row}");
            let Some((page_id, hosted)) = Self::marked(&self.lasts, &key).find_map(asked) else {
                return Start::Lone {
                    args: subscription.pull_args.clone(),
                    boundary: Some(cursor.boundary.clone()),
                    wants: Endpoint::Last(key),
                };
            };
            let mut args = subscription.pull_args.clone();
            let Some(slot) = args.pointer_mut(&cursor.path) else {
                return Start::Orphan;
            };
            *slot = Value::String(hosted.to_owned());
            return Start::After { page_id, args };
        }
        let Some(hosted) = subscription
            .pull_args
            .pointer("/paginationOpts/cursor")
            .and_then(Value::as_str)
        else {
            return Start::First;
        };
        let key = format!("{function}\0{hosted}");
        let found = Self::marked(&self.ends, &key).find_map(asked);
        match found {
            Some((page_id, _)) => Start::After {
                page_id,
                args: subscription.pull_args.clone(),
            },
            None => Start::Lone {
                args: subscription.pull_args.clone(),
                boundary: None,
                wants: Endpoint::End(key),
            },
        }
    }

    /// Whether a held page of `subscription`'s query is still pending, so a page it continues may
    /// yet be held.
    fn awaits(&self, subscription: &RemoteSubscription) -> bool {
        Self::marked(&self.pendings, &subscription.pull_fn).any(|page_id| {
            self.pages
                .get(page_id)
                .is_some_and(|page| page.asks(&subscription.pull_fn, &subscription.pull_args))
        })
    }

    /// The pages of `scope`, in position order.
    fn entry_pages(&self, scope: &str) -> impl Iterator<Item = (&String, &String)> {
        let prefix = Self::entry(scope, "");
        self.entries
            .range::<str, _>((Bound::Included(prefix.as_str()), Bound::Unbounded))
            .take_while(move |(entry, _)| entry.starts_with(&prefix))
    }

    /// The position a split's `index`th piece of the page at `position` takes: after it, and
    /// before the next page of its entry, which may be a piece of an earlier split of it. The
    /// entry's last page places its pieces beside it, so a chain of pending pages, each the last
    /// piece of the one before, keeps positions of one length.
    fn piece(&self, scope: &str, position: &str, index: usize) -> String {
        let after = Self::entry(scope, position);
        let following = self
            .entries
            .range::<str, _>((Bound::Excluded(after.as_str()), Bound::Unbounded))
            .next()
            .map(|(entry, _)| entry.as_str())
            .filter(|entry| entry.starts_with(&Self::entry(scope, "")));
        if following.is_none() && position.len() >= SEGMENT {
            let (stem, last) = position.split_at(position.len() - SEGMENT);
            let beside = usize::from_str_radix(last, 16)
                .ok()
                .map(|last| last + index)
                .filter(|beside| *beside <= 0xffff);
            if let Some(beside) = beside {
                return format!("{stem}{beside:04x}");
            }
        }
        let next = following.and_then(|entry| entry.strip_prefix(after.as_str()));
        let zeros = next.map_or(0, |rest| {
            rest.as_bytes()
                .chunks(SEGMENT)
                .take_while(|segment| *segment == FIRST.as_bytes())
                .count()
                + 1
        });
        format!("{position}{}{index:04x}", FIRST.repeat(zeros))
    }

    /// Takes up the pages the store holds, once, and deletes the rows of any subscription that
    /// is no page it knows: a write that landed without its record.
    pub(crate) fn restore(&mut self, session: &Session, pulls: &mut PullLane) -> RemoteResult<()> {
        if self.restored {
            return Ok(());
        }
        let (held, keys) = session.store.read(|store| {
            let remote = store.remote();
            Ok((remote.held().list()?, remote.subscription().list()?))
        })?;
        if let Some(first) = held.first() {
            self.epoch = first.epoch;
        }
        for page in held {
            let Some(page_id) = Self::page_id(&page.subscription) else {
                continue;
            };
            if page.epoch != self.epoch {
                self.superseded.push(page.subscription);
                continue;
            }
            let result = page.result.map(Self::decode).transpose()?;
            let page_id = page_id.to_owned();
            if !self.standings.contains_key(&page.scope) && self.subscribed.contains(&page.scope) {
                self.closing.insert(page_id.clone());
            }
            self.landed.insert(page_id.clone());
            let mut held = HeldPage {
                function: page.function,
                args: page.args,
                scope: page.scope,
                position: page.position,
                result_key: page.result_key,
                answered: false,
                end: None,
                fresh: None,
            };
            held.recorded(result.as_ref());
            self.hold(&page_id, held);
        }
        let superseded = self
            .superseded
            .iter()
            .map(String::as_str)
            .collect::<BTreeSet<_>>();
        for key in keys {
            if Self::page_id(&key).is_none_or(|page_id| !self.pages.contains_key(page_id))
                && !superseded.contains(key.as_str())
            {
                Self::release(session, pulls, key)?;
            }
        }
        self.restored = true;
        Ok(())
    }

    /// A page's retained result as the store holds it: `{ skeleton, rows }`.
    fn encode(result: &pull::PullResult) -> Value {
        let rows = result
            .rows
            .iter()
            .map(|row| {
                Object::default()
                    .text("path", &row.path)
                    .text("table", &row.table)
                    .text("rowId", &row.row_id)
                    .finish()
            })
            .collect();
        Object::default()
            .value("skeleton", result.skeleton.clone())
            .value("rows", Value::Array(rows))
            .finish()
    }

    fn decode(value: Value) -> RemoteResult<pull::PullResult> {
        let mut fields = Fields::exact(value, "held result", &["skeleton", "rows"])?;
        Ok(pull::PullResult {
            skeleton: fields.required("skeleton")?,
            rows: pull::PullResultRow::decode_all(fields.required("rows")?)?,
        })
    }

    /// Drops a page whose rows the store may not hold as the deployment believes it does: its
    /// rows leave, the deployment forgets it, and its scope entry opens a fresh one.
    pub(crate) fn discard(
        &mut self,
        session: &Session,
        pulls: &mut PullLane,
        page_id: &str,
    ) -> RemoteResult<()> {
        self.forget(page_id);
        self.closing.insert(page_id.to_owned());
        Self::release(session, pulls, Self::key(page_id))
    }

    /// The store refused a page's rows. The deployment believes this replica holds what it
    /// answered, so the page is dropped and its entry reads its pages whole again, every row
    /// carried; an entry whose page the store refuses again after that read is held back, its
    /// refusal reported once, and opened again later, ever less often, until it lands.
    pub(crate) fn refuse(
        &mut self,
        session: &Session,
        pulls: &mut PullLane,
        page_id: &str,
        error: &RemoteError,
    ) -> RemoteResult<()> {
        let scope = self.pages.get(page_id).map(|page| page.scope.clone());
        self.discard(session, pulls, page_id)?;
        let Some(scope) = scope else {
            return Ok(());
        };
        if self.rereading.insert(scope.clone()) {
            return Ok(());
        }
        let pages = self
            .entry_pages(&scope)
            .map(|(_, page_id)| page_id.clone())
            .collect::<Vec<_>>();
        for page_id in pages {
            self.discard(session, pulls, &page_id)?;
        }
        if self.mark(&scope, Mark::Failed, true) {
            self.refusals.insert(scope.clone(), Some(error.describe()));
        }
        self.retry(Retry::Entry(scope), session.clock.monotonic_ms());
        Ok(())
    }

    /// Schedules `retry` its next attempt from `now`, each wait twice the last.
    fn retry(&mut self, retry: Retry, now: u64) {
        let held = match &retry {
            Retry::Page(page_id) => self.retries.get(page_id),
            Retry::Entry(scope) => self.reopens.get(scope),
        };
        let (attempts, before) = held.copied().unwrap_or((0, 0));
        if attempts > 0 {
            self.due.remove(&(before, retry.clone()));
        }
        let at = now.saturating_add(retry_wait(attempts));
        match &retry {
            Retry::Page(page_id) => self.retries.insert(page_id.clone(), (attempts + 1, at)),
            Retry::Entry(scope) => self.reopens.insert(scope.clone(), (attempts + 1, at)),
        };
        self.due.insert((at, retry));
    }

    /// Forgets `retry`: what it asked again landed, or left.
    fn retried(&mut self, retry: Retry) {
        let held = match &retry {
            Retry::Page(page_id) => self.retries.remove(page_id),
            Retry::Entry(scope) => self.reopens.remove(scope),
        };
        if let Some((_, at)) = held {
            self.due.remove(&(at, retry));
        }
    }

    /// When the next refused page or failed entry is asked again, if any is.
    #[must_use]
    pub(crate) fn next_retry(&self) -> Option<u64> {
        self.due.first().map(|(at, _)| *at)
    }

    /// Asks again what fell due by `now`: a refused page is read again, a failed entry opened.
    fn due_retries(&mut self, now: u64) {
        while let Some((at, retry)) = self.due.first().cloned() {
            if at > now {
                break;
            }
            self.due.remove(&(at, retry.clone()));
            match retry {
                Retry::Page(page_id) => {
                    if self.pages.contains_key(&page_id) {
                        self.backlog.push_back(page_id);
                    }
                }
                Retry::Entry(scope) => {
                    self.mark(&scope, Mark::Failed, false);
                    if self
                        .standings
                        .get(&scope)
                        .is_some_and(|standing| standing.opens())
                        && self.entry_pages(&scope).next().is_none()
                    {
                        self.opening.insert(scope);
                    }
                }
            }
        }
    }

    /// A page write committed: the write staged as `generation`.
    pub(crate) fn landed(&mut self, key: &str, read_at: Option<f64>, generation: u64) {
        let Some(page_id) = Self::page_id(key) else {
            return;
        };
        let Some(page) = self.pages.get_mut(page_id) else {
            return;
        };
        if page
            .fresh
            .as_ref()
            .is_some_and(|fresh| fresh.generation == Some(generation))
        {
            page.fresh = None;
            self.fresh.remove(page_id);
        }
        let Some(page) = self.pages.get(page_id) else {
            return;
        };
        if let Some(at) = read_at.filter(|at| at.is_finite()) {
            let at = at.max(0.0).to_bits();
            if let Some(before) = self.answered.insert(page_id.to_owned(), at) {
                self.answered_order.remove(&(before, page_id.to_owned()));
            }
            self.answered_order.insert((at, page_id.to_owned()));
        }
        self.rereading.remove(&page.scope);
        let entry = page.scope.clone();
        let scope = page.primary().then(|| page.scope.clone());
        self.retried(Retry::Entry(entry));
        self.landed.insert(page_id.to_owned());
        if let Some(scope) = scope {
            self.mark(&scope, Mark::Landed, true);
        }
    }

    /// A page write the store took nothing of: its answer was read before a delete this replica
    /// has settled since, so the page is read again.
    pub(crate) fn stale(&mut self, key: &str) {
        let Some(page_id) = Self::page_id(key) else {
            return;
        };
        if self.pages.contains_key(page_id) {
            self.backlog.push_back(page_id.to_owned());
        }
    }

    /// Scope entries still waiting on their first page, and those held back.
    #[must_use]
    pub(crate) fn pending(&self) -> (usize, usize) {
        (self.waiting, self.refused)
    }

    /// Whether the inbox or a watch holds a result, or a listed page, this lane has not taken up.
    #[must_use]
    pub(crate) fn unobserved(&self, session: &Session) -> bool {
        let InboxState::Open {
            subscriber_id,
            observed,
            fence,
        } = &self.inbox
        else {
            return false;
        };
        // An inbox result behind its fence is one `take` will not take up until a later
        // transition, which a quiet deployment never sends.
        let current = fence.is_none_or(|fence| session.base.version().ts >= fence);
        let results = session.base.latest_results();
        !self.backlog.is_empty()
            || !self.rereads.is_empty()
            || results
                .stamp(subscriber_id)
                .is_some_and(|latest| current && Some(latest) != *observed)
            || results
                .since(self.seen)
                .any(|query| self.watching.contains_key(&query))
            || self.untaken.iter().any(|page_id| {
                self.watches.get(page_id).is_some_and(|watch| {
                    results
                        .stamp(&watch.subscriber_id)
                        .is_some_and(|latest| Some(latest) != watch.taken)
                })
            })
    }

    pub(crate) fn clear(&mut self, session: &mut Session) {
        if let InboxState::Open { subscriber_id, .. } = std::mem::take(&mut self.inbox) {
            session.base.unsubscribe(subscriber_id);
        }
        for watch in std::mem::take(&mut self.watches).into_values() {
            session.base.unsubscribe(watch.subscriber_id);
        }
        self.watching.clear();
        self.unheld.clear();
        self.untaken.clear();
        self.unwatched = self.pages.keys().cloned().collect();
        self.backlog.clear();
        self.rereads.clear();
    }

    /// Re-reads, after a rebase verdict, each held page holding one of `rows`: its watch may not
    /// have answered the effect that moved the field yet, and a re-read issued now does. A page
    /// holds a row its landed write made it a member of, or one its newest result names while
    /// that result has yet to land; the store answers the first, so the lane keeps no index of
    /// every row it holds.
    pub(crate) fn reread(
        &mut self,
        session: &Session,
        rows: &[(String, String)],
    ) -> RemoteResult<()> {
        let asked = rows.to_vec();
        let holders = session.store.read(move |store| {
            let mut holders = BTreeSet::new();
            for (table, id) in &asked {
                holders.extend(store.remote().subscription().holding(table, id)?);
            }
            Ok(holders)
        })?;
        let mut pages = holders
            .iter()
            .filter_map(|key| Self::page_id(key))
            .filter(|page_id| self.pages.contains_key(*page_id))
            .map(str::to_owned)
            .collect::<BTreeSet<_>>();
        let rows = rows
            .iter()
            .map(|(table, id)| (table.as_str(), id.as_str()))
            .collect::<BTreeSet<_>>();
        for page_id in &self.fresh {
            let names = self
                .pages
                .get(page_id)
                .and_then(|page| page.fresh.as_ref()?.result.as_ref())
                .is_some_and(|result| {
                    result
                        .rows
                        .iter()
                        .any(|row| rows.contains(&(row.table.as_str(), row.row_id.as_str())))
                });
            if names {
                pages.insert(page_id.clone());
            }
        }
        for page_id in pages {
            self.backlog.push_front(page_id.clone());
            self.rereads.insert(page_id);
        }
        Ok(())
    }

    /// The deployment time every held page has answered at or after, or `None` while one has not
    /// answered since it was opened or restored: `latest` when no page is held.
    #[must_use]
    pub(crate) fn answered_through(&self, latest: f64) -> Option<f64> {
        if self.pages.is_empty() {
            return Some(latest);
        }
        if self.answered.len() != self.pages.len() {
            return None;
        }
        self.answered_order
            .first()
            .map(|(at, _)| f64::from_bits(*at).min(latest))
    }

    /// Whether every page the scope holds has landed the latest answer the deployment gave it,
    /// with nothing opening, closing, pending or to be read again: what the device holds is then
    /// every held query's answer at the latest results.
    #[must_use]
    pub(crate) fn quiet(&self, session: &Session) -> bool {
        self.scoped
            && self.waiting == 0
            && self.opening.is_empty()
            && self.orphans.is_empty()
            && self.pendings.is_empty()
            && self.closing.is_empty()
            && !self.reopening
            && !self.rebased
            && self.repinning.is_empty()
            && self.landed.len() == self.pages.len()
            && !self.unobserved(session)
    }

    /// Whether a re-read a rebased replay waits on has yet to land.
    #[must_use]
    pub(crate) fn rereading(&self) -> bool {
        !self.rereads.is_empty()
    }

    /// The deployment holds pages at `epoch`, and none of this replica's: every page held is
    /// superseded, the inbox is taken up again there, and each scope entry opens a page again.
    fn rebase(&mut self, session: &mut Session, epoch: i64) {
        self.epoch = epoch;
        let pages = std::mem::take(&mut self.pages);
        self.superseded
            .extend(pages.into_keys().map(|page_id| Self::key(&page_id)));
        self.entries.clear();
        self.ends.clear();
        self.lasts.clear();
        self.fresh.clear();
        self.pendings.clear();
        self.landed.clear();
        self.orphans.clear();
        self.stale.clear();
        self.rereading.clear();
        self.retries.clear();
        self.reopens.clear();
        self.due.clear();
        self.closing.clear();
        self.opening.clear();
        self.rereads.clear();
        self.waiting = 0;
        self.refused = 0;
        for (key, standing) in &mut self.standings {
            let before = *standing;
            *standing = Standing {
                landed: false,
                back: standing.back.filter(|back| *back == Mark::Invalid),
            };
            if before.refuses() && !standing.refuses() {
                self.refusals.insert(key.clone(), None);
            }
            if standing.opens() {
                self.waiting += 1;
                self.opening.insert(key.clone());
            } else {
                self.refused += 1;
            }
        }
        self.rebased = true;
        self.clear(session);
    }

    /// Releases the superseded pages once every scope entry a page serves holds one again.
    fn settle(&mut self, session: &Session, pulls: &mut PullLane) -> RemoteResult<()> {
        if self.superseded.is_empty() || !self.opening.is_empty() {
            return Ok(());
        }
        for key in std::mem::take(&mut self.superseded) {
            Self::release(session, pulls, key)?;
        }
        Ok(())
    }

    /// Asks the deployment to remove the pages of every replica this store left, once for each
    /// replica the store takes on.
    fn retire<'a>(
        &'a mut self,
        session: &'a mut Session,
        pushes: &'a mut PushLane,
    ) -> Step<'a, RemoteTick> {
        Box::pin(async move {
            let mut tick = RemoteTick::default();
            let replica = session.replica()?;
            if self.retiring.as_deref() == Some(replica.as_str()) {
                return Ok(tick);
            }
            loop {
                let left = session
                    .store
                    .read(|store| Ok(store.remote().retired().list(RETIRED_BATCH)?))?;
                if left.is_empty() {
                    break;
                }
                for bytes in left {
                    if let Some(left) = <[u8; 16]>::try_from(bytes.as_slice())
                        .ok()
                        .and_then(ReplicaId::decode)
                    {
                        let request = PageRequest::Remove {
                            replica_id: left.as_str().to_owned(),
                        };
                        tick.merge(self.request(session, pushes, request).await?.1);
                    }
                    session
                        .store
                        .write(move |store| Ok(store.remote().retired().delete(&bytes)?))?;
                }
            }
            self.retiring = Some(replica.as_str().to_owned());
            Ok(tick)
        })
    }

    /// Brings the held pages in line with the scope: pages whose entry left are closed, entries
    /// without a page open one, and the inbox is taken up.
    pub(crate) fn sync<'a>(
        &'a mut self,
        session: &'a mut Session,
        pushes: &'a mut PushLane,
        pulls: &'a mut PullLane,
    ) -> Step<'a, RemoteTick> {
        Box::pin(async move {
            let mut tick = self.reconcile(session, pushes, pulls).await?;
            tick.refusals.extend(self.reported(pulls));
            Ok(tick)
        })
    }

    /// The refusals begun or ended since last reported, by the retained result their query answers.
    fn reported(&mut self, pulls: &PullLane) -> Vec<QueryRefusal> {
        std::mem::take(&mut self.refusals)
            .into_iter()
            .filter_map(|(key, message)| {
                Some(QueryRefusal {
                    result_cache_key: pulls.scope.get(&key)?.result_cache_key.clone(),
                    message,
                })
            })
            .collect()
    }

    async fn reconcile(
        &mut self,
        session: &mut Session,
        pushes: &mut PushLane,
        pulls: &mut PullLane,
    ) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        self.restore(session, pulls)?;
        self.repin(pulls);
        self.reopening = false;
        tick.merge(self.retire(session, pushes).await?);
        let leaving = self.plan();
        tick.merge(self.close_all(session, pushes, pulls, leaving).await?);
        if self.pages.is_empty() && pulls.scope.is_empty() {
            self.settle(session, pulls)?;
            return Ok(tick);
        }
        loop {
            tick.sent += self.subscribe(session).await?;
            tick.merge(self.open_all(session, pushes, pulls).await?);
            let taken: Step<'_, RemoteTick> = Box::pin(self.take(session, pushes, pulls));
            tick.merge(taken.await?);
            let rebased = std::mem::take(&mut self.rebased);
            if !rebased && !std::mem::take(&mut self.reopening) {
                break;
            }
            let leaving = self.plan();
            tick.merge(self.close_all(session, pushes, pulls, leaving).await?);
        }
        // A page this turn opened or re-ran is written without holders, so only its watch keeps it
        // current, and no wake may follow to start one.
        tick.sent += self.subscribe(session).await?;
        self.settle(session, pulls)?;
        Ok(tick)
    }

    /// Opens again, pinned where the device now pins them, the pages of every entry whose pin
    /// moved from the one they were opened with. A restored entry, whose pin is not known, keeps
    /// pages that already end there. The pages it leaves stay in the store until the new ones
    /// land, as a rebase's do, so no row leaves the device while its query reopens.
    fn repin(&mut self, pulls: &PullLane) {
        for key in std::mem::take(&mut self.repinning) {
            let Some(subscription) = pulls.scope.get(&key) else {
                continue;
            };
            let pages = self
                .entry_pages(&key)
                .map(|(_, page_id)| page_id.clone())
                .collect::<Vec<_>>();
            if pages.is_empty() {
                continue;
            }
            let wanted = Self::pin(subscription);
            let held = match self.pins.get(&key) {
                Some(pin) => *pin == wanted,
                None => self.ends_at(&key, subscription.end.as_ref()),
            };
            if held {
                self.pins.insert(key, wanted);
                continue;
            }
            for page_id in pages {
                self.forget(&page_id);
                self.superseded.push(Self::key(&page_id));
                self.closing.insert(page_id);
            }
        }
    }

    /// The pin `subscription` carries, as the hex of its binary encoding: empty for none. Kept
    /// as text so the lane's map of pins is one the lane already compiles.
    fn pin(subscription: &RemoteSubscription) -> String {
        subscription
            .end
            .as_ref()
            .map_or_else(String::new, |end| codec::hex(&end.encode()))
    }

    /// Whether the entry's pages end where `pin` puts its end: past the pin's row while not done,
    /// or at the end of the range once done. Any end holds for no pin.
    fn ends_at(&self, key: &str, pin: Option<&Value>) -> bool {
        let Some(pin) = pin else {
            return true;
        };
        let Some(last) = self
            .entry_pages(key)
            .filter_map(|(_, page_id)| self.pages.get(page_id))
            .last()
        else {
            return false;
        };
        match (
            last.end(),
            pin.get("boundary")
                .and_then(|boundary| boundary.get("rowId"))
                .and_then(Value::as_str),
        ) {
            (None, None) => last.answered,
            (Some((_, Some(row))), Some(pinned)) => row == pinned,
            _ => false,
        }
    }

    /// The pages to release.
    fn plan(&mut self) -> Vec<String> {
        std::mem::take(&mut self.closing).into_iter().collect()
    }

    /// Releases each of `pages`; what a lost socket leaves unreleased is released later.
    fn close_all<'a>(
        &'a mut self,
        session: &'a mut Session,
        pushes: &'a mut PushLane,
        pulls: &'a mut PullLane,
        pages: Vec<String>,
    ) -> Step<'a, RemoteTick> {
        Box::pin(async move {
            let mut tick = RemoteTick::default();
            let mut pages = pages.into_iter();
            while let Some(page_id) = pages.next() {
                match self.close(session, pushes, pulls, &page_id).await {
                    Ok(closed) => tick.merge(closed),
                    Err(error) => {
                        self.closing.insert(page_id);
                        self.closing.extend(pages);
                        return Err(error);
                    }
                }
            }
            Ok(tick)
        })
    }

    /// Opens the replica's inbox subscription, once.
    fn subscribe<'a>(&'a mut self, session: &'a mut Session) -> Step<'a, usize> {
        Box::pin(self.subscribed(session))
    }

    async fn subscribed(&mut self, session: &mut Session) -> RemoteResult<usize> {
        let changed = self.watched(session)?;
        let mut sent = 0;
        if !matches!(self.inbox, InboxState::Open { .. }) {
            let replica = session.replica()?;
            let args = Inbox::args(&session.config.runtime, replica.as_str(), self.epoch)?;
            sent += session.ensure_connected().await?;
            let subscriber_id = session
                .base
                .subscribe(protocol::pull_function()?.into_udf_path(), args);
            self.inbox = InboxState::Open {
                subscriber_id,
                observed: None,
                fence: None,
            };
        } else if !changed {
            return Ok(0);
        }
        sent += session.flush_outbound().await?;
        Ok(sent)
    }

    /// Watches each page held since and stops watching each page no longer held; whether any
    /// changed. It costs the pages that came and went, never every page held.
    fn watched(&mut self, session: &mut Session) -> RemoteResult<bool> {
        if !session.config.watch {
            return Ok(false);
        }
        let mut changed = false;
        for page_id in std::mem::take(&mut self.unheld) {
            if let Some(watch) = self.watches.remove(&page_id) {
                session.base.unsubscribe(watch.subscriber_id);
                self.watching.remove(&watch.subscriber_id.query());
                self.untaken.remove(&page_id);
                changed = true;
            }
        }
        if self.unwatched.is_empty() {
            return Ok(changed);
        }
        let replica = session.replica()?;
        while let Some(page_id) = self.unwatched.first() {
            let args = Watch::args(
                &session.config.runtime,
                replica.as_str(),
                self.epoch,
                page_id,
            )?;
            let subscriber_id = session
                .base
                .subscribe(protocol::pull_function()?.into_udf_path(), args);
            let Some(page_id) = self.unwatched.pop_first() else {
                break;
            };
            self.watching.insert(subscriber_id.query(), page_id.clone());
            self.watches.insert(
                page_id,
                PageWatch {
                    subscriber_id,
                    taken: None,
                },
            );
        }
        Ok(true)
    }

    /// The answers held pages' watches gave since this lane last took them up: a page to re-run
    /// when its watch split, and a rebase when the deployment left the epoch. A page's answer is
    /// returned with the result it came from, and counts as taken up only once `took` records it:
    /// a turn whose history read the socket lost leaves it to the next. It looks through the
    /// results newer than the last it looked through, and the answers not yet taken up, never
    /// every watch.
    fn watch_answers(&mut self, session: &mut Session) -> RemoteResult<Answers> {
        let results = session.base.latest_results();
        for query in results.since(self.seen) {
            if let Some(page_id) = self.watching.get(&query) {
                self.untaken.insert(page_id.clone());
            }
        }
        self.seen = results.latest();
        let mut answers = (Vec::new(), Vec::new());
        let mut rebase = None;
        let mut settled = Vec::new();
        let mut pending = std::mem::take(&mut self.untaken).into_iter();
        while let Some(page_id) = pending.next() {
            // A take-up holds one batch of answers and the history they need; the rest wait,
            // untaken, for the turns after it.
            if answers.0.len() == PAGE_BATCH {
                self.untaken.insert(page_id);
                self.untaken.extend(pending);
                break;
            }
            match self.watch_answer(session, &page_id, &mut answers, &mut rebase, &mut settled) {
                Ok(false) => {}
                Ok(true) => {
                    self.untaken.insert(page_id);
                }
                Err(error) => {
                    self.untaken.insert(page_id);
                    self.untaken.extend(pending);
                    return Err(error);
                }
            }
        }
        for subscriber_id in settled {
            session.base.settle(subscriber_id);
        }
        if let Some(epoch) = rebase {
            self.rebase(session, epoch);
            return Ok((Vec::new(), Vec::new()));
        }
        Ok(answers)
    }

    /// Takes up the latest answer of `page_id`'s watch into `answers` or `rebase`; whether it
    /// stays to be recorded as taken. A watch whose answer is taken here joins `settled`.
    fn watch_answer(
        &mut self,
        session: &Session,
        page_id: &str,
        answers: &mut Answers,
        rebase: &mut Option<i64>,
        settled: &mut Vec<SubscriberId>,
    ) -> RemoteResult<bool> {
        let Some(watch) = self.watches.get_mut(page_id) else {
            return Ok(false);
        };
        let results = session.base.latest_results();
        let Some(latest) = results
            .stamp(&watch.subscriber_id)
            .filter(|latest| Some(*latest) != watch.taken)
        else {
            return Ok(false);
        };
        let value = match results.get(&watch.subscriber_id) {
            Some(FunctionResult::Value(value)) => value,
            Some(result) => return Err(function_result_error(storage::WIRE_ENDPOINT_PULL, result)),
            None => return Ok(false),
        };
        match Watch::decode(value)? {
            Watched::Rebase(epoch) => *rebase = Some(epoch),
            Watched::Split => self.backlog.push_back(page_id.to_owned()),
            Watched::Page(answer) => {
                if answer.page_id() != page_id {
                    return Err(RemoteError::protocol(
                        "embedded:pull watch answered another page",
                    ));
                }
                if let Some(held) = self.pages.get(page_id) {
                    // A watch answers as of the newest transition, which nothing has moved
                    // since: the merge history read before staging may move it.
                    answers
                        .0
                        .push((answer.at(session.results_ts), held.asked()));
                    answers.1.push((page_id.to_owned(), latest));
                    return Ok(true);
                }
            }
        }
        watch.taken = Some(latest);
        settled.push(watch.subscriber_id);
        Ok(false)
    }

    /// Records each watch result as taken up, by its page, and lets go of the value: the store
    /// holds what it answered, and only a new result is read again.
    fn took(&mut self, session: &mut Session, results: Vec<(String, u64)>) {
        for (page_id, result) in results {
            if let Some(watch) = self.watches.get_mut(&page_id) {
                watch.taken = Some(result);
                if session.base.latest_results().stamp(&watch.subscriber_id) == Some(result) {
                    session.base.settle(watch.subscriber_id);
                }
            }
            self.untaken.remove(&page_id);
        }
    }

    /// Opens each entry that holds no page, a later page once the page it continues is held: an
    /// entry waiting on a page is opened when holding that page wakes it. Once none is ready, a
    /// later page whose cursor still continues no held page opens alone from its cursor, unless a
    /// pending page of its query may yet hold the page it continues; one whose cursor names
    /// nothing it could start from stays orphaned, refused on its own query once.
    fn open_all<'a>(
        &'a mut self,
        session: &'a mut Session,
        pushes: &'a mut PushLane,
        pulls: &'a mut PullLane,
    ) -> Step<'a, RemoteTick> {
        Box::pin(async move {
            let mut tick = RemoteTick::default();
            let mut ready = std::mem::take(&mut self.opening)
                .into_iter()
                .collect::<VecDeque<_>>();
            let mut waiting = Vec::new();
            while let Some(key) = ready.pop_front() {
                let Some(subscription) = self.openable(pulls, &key) else {
                    continue;
                };
                let start = match self.start(&subscription) {
                    Start::Lone { wants, .. } => {
                        self.blocked.entry(wants).or_default().push(key);
                        continue;
                    }
                    Start::Orphan => {
                        waiting.push(key);
                        continue;
                    }
                    start => start,
                };
                let begun = self
                    .begin(session, pushes, pulls, &mut tick, &key, subscription, start)
                    .await;
                ready.extend(self.unblocked.drain(..));
                if let Err(error) = begun {
                    self.opening.insert(key);
                    self.opening.extend(ready);
                    self.opening.extend(waiting);
                    self.opening
                        .extend(std::mem::take(&mut self.blocked).into_values().flatten());
                    return Err(error);
                }
            }
            waiting.extend(std::mem::take(&mut self.blocked).into_values().flatten());
            let mut keys = waiting.into_iter();
            while let Some(key) = keys.next() {
                let Some(subscription) = self.openable(pulls, &key) else {
                    continue;
                };
                if self.awaits(&subscription) {
                    self.orphans.insert(key);
                    continue;
                }
                let start = self.start(&subscription);
                let begun = if matches!(start, Start::Orphan) {
                    self.abandoned(session, pulls, &key)
                } else {
                    self.begin(session, pushes, pulls, &mut tick, &key, subscription, start)
                        .await
                };
                if let Err(error) = begun {
                    self.opening.insert(key);
                    self.opening.extend(keys);
                    return Err(error);
                }
            }
            Ok(tick)
        })
    }

    /// The scope entry `key` names, when it holds no page. Only an entry that may open one is
    /// ever listed to open: marking an entry failed takes it off the list, and nothing lists an
    /// invalid one.
    fn openable(&self, pulls: &PullLane, key: &str) -> Option<RemoteSubscription> {
        let subscription = pulls.scope.get(key)?;
        self.entry_pages(key)
            .next()
            .is_none()
            .then(|| subscription.clone())
    }

    /// Opens `key`'s first page where `start` puts it.
    #[expect(clippy::too_many_arguments, reason = "one open's parts, each owned")]
    async fn begin(
        &mut self,
        session: &mut Session,
        pushes: &mut PushLane,
        pulls: &mut PullLane,
        tick: &mut RemoteTick,
        key: &str,
        subscription: RemoteSubscription,
        start: Start,
    ) -> RemoteResult<()> {
        self.pins.insert(key.to_owned(), Self::pin(&subscription));
        let (after, args, boundary) = match start {
            Start::First | Start::Orphan => (None, subscription.pull_args, None),
            Start::After { page_id, args } => (Some(page_id), args, None),
            Start::Lone { args, boundary, .. } => (None, args, boundary),
        };
        let held = HeldPage {
            function: subscription.pull_fn,
            args,
            scope: key.to_owned(),
            position: String::new(),
            result_key: subscription.result_cache_key,
            answered: false,
            end: None,
            fresh: None,
        };
        tick.merge(
            self.open(
                session,
                pushes,
                pulls,
                held,
                after,
                boundary,
                subscription.end,
            )
            .await?,
        );
        Ok(())
    }

    /// Marks a later page whose cursor names nothing it could start from as orphaned, refused on
    /// its own query the first time, and releases the rows its retained result alone named.
    fn abandoned(
        &mut self,
        session: &Session,
        pulls: &mut PullLane,
        key: &str,
    ) -> RemoteResult<()> {
        if self.mark(key, Mark::Orphaned, true) {
            if let Err(error) = Self::orphan(session, pulls, key) {
                self.mark(key, Mark::Orphaned, false);
                return Err(error);
            }
            self.refusals.insert(
                key.to_owned(),
                Some(
                    RemoteError::Protocol(
                        "a later page's cursor names no row or page it continues".to_owned(),
                    )
                    .describe(),
                ),
            );
        }
        self.orphans.insert(key.to_owned());
        Ok(())
    }

    /// Clears an orphaned entry's retained result as a refused page's answer does, so the rows it
    /// alone named leave the store: no held page returns them.
    fn orphan(session: &Session, pulls: &mut PullLane, scope: &str) -> RemoteResult<()> {
        let Some(descriptor) = pulls.scope.get(scope) else {
            return Ok(());
        };
        let page = pull::PullPage {
            result: Some(pull::PullResult {
                skeleton: Value::Null,
                rows: Vec::new(),
            }),
            ..Self::empty()
        };
        let key = format!("{ORPHAN_KEY}{scope}");
        let (write, _, images) =
            PullLane::prepare_page(session, page, Vec::new(), &key, Some(descriptor))?;
        pulls.writes.stage_last(PendingRemoteWrite {
            pull_changes: 0,
            read_at: None,
            subscription: key,
            write: RemoteWrite::Result(Box::new(write)),
            images,
        });
        Ok(())
    }

    /// Opens the first page of a scope entry, after the page it continues or past its boundary,
    /// and stages its rows.
    #[expect(clippy::too_many_arguments, reason = "one open's parts, each owned")]
    fn open<'a>(
        &'a mut self,
        session: &'a mut Session,
        pushes: &'a mut PushLane,
        pulls: &'a mut PullLane,
        held: HeldPage,
        after: Option<String>,
        boundary: Option<Value>,
        end: Option<Value>,
    ) -> Step<'a, RemoteTick> {
        Box::pin(self.opened(session, pushes, pulls, held, after, boundary, end))
    }

    #[expect(clippy::too_many_arguments, reason = "one open's parts, each owned")]
    async fn opened(
        &mut self,
        session: &mut Session,
        pushes: &mut PushLane,
        pulls: &mut PullLane,
        held: HeldPage,
        after: Option<String>,
        boundary: Option<Value>,
        end: Option<Value>,
    ) -> RemoteResult<RemoteTick> {
        let key = held.scope.clone();
        let key = key.as_str();
        let request = PageRequest::Open {
            function: held.function.clone(),
            args: held.args.clone(),
            after,
            boundary,
            end,
        };
        let (answers, mut tick) = self.request(session, pushes, request).await?;
        let mut owned = Vec::with_capacity(answers.len());
        for (index, answer) in answers.into_iter().enumerate() {
            let position = if index == 0 {
                String::new()
            } else {
                self.piece(key, "", index)
            };
            owned.push((
                answer,
                HeldPage {
                    position,
                    ..held.clone()
                },
            ));
        }
        tick.merge(self.take_up(session, pushes, pulls, owned).await?);
        Ok(tick)
    }

    /// Releases a page: the deployment forgets it and its rows leave the store unless another
    /// page holds them.
    fn close<'a>(
        &'a mut self,
        session: &'a mut Session,
        pushes: &'a mut PushLane,
        pulls: &'a mut PullLane,
        page_id: &'a str,
    ) -> Step<'a, RemoteTick> {
        Box::pin(async move {
            let request = PageRequest::Close {
                page_id: page_id.to_owned(),
            };
            let (_, tick) = self.request(session, pushes, request).await?;
            // A query that left the scope, even while no driver ran (a crash before its host's
            // scope write), takes its retained result with its last page: the result's rows
            // would otherwise stay held by a result nothing reads.
            let left = self
                .pages
                .get(page_id)
                .filter(|held| !self.standings.contains_key(&held.scope))
                .map(|held| (held.scope.clone(), held.result_key.clone()));
            if self.forget(page_id) {
                Self::release(session, pulls, Self::key(page_id))?;
            }
            if let Some((scope, key)) = left {
                if !key.is_empty()
                    && !pulls.scope.reads(&key)
                    && self.entry_pages(&scope).next().is_none()
                {
                    session
                        .store
                        .write(move |store| Ok(store.result().delete(&key)?))?;
                }
            }
            Ok(tick)
        })
    }

    /// Takes up the next batch the inbox lists, one at a time: a batch is re-run only once every
    /// page write the lane staged has landed, so no answer is ever written over one still queued.
    /// A rebase it meets opens the scope's pages again in the same turn.
    pub(crate) fn advance<'a>(
        &'a mut self,
        session: &'a mut Session,
        pushes: &'a mut PushLane,
        pulls: &'a mut PullLane,
    ) -> Step<'a, RemoteTick> {
        Box::pin(async move {
            let mut tick = self.take(session, pushes, pulls).await?;
            if self.rebased || self.reopening {
                tick.merge(self.sync(session, pushes, pulls).await?);
            }
            tick.refusals.extend(self.reported(pulls));
            Ok(tick)
        })
    }

    async fn take(
        &mut self,
        session: &mut Session,
        pushes: &mut PushLane,
        pulls: &mut PullLane,
    ) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        if pulls.writes.holds(PAGE_KEY) {
            return Ok(tick);
        }
        self.due_retries(session.clock.monotonic_ms());
        let (watched, results) = self.watch_answers(session)?;
        if !watched.is_empty() {
            tick.merge(self.take_up(session, pushes, pulls, watched).await?);
            self.took(session, results);
            return Ok(tick);
        }
        if self.backlog.is_empty() {
            let InboxState::Open {
                subscriber_id,
                observed,
                fence,
            } = &mut self.inbox
            else {
                return Ok(tick);
            };
            let current = fence.is_none_or(|fence| session.base.version().ts >= fence);
            let results = session.base.latest_results();
            let Some(latest) = results
                .stamp(subscriber_id)
                .filter(|latest| current && Some(*latest) != *observed)
            else {
                return Ok(tick);
            };
            let value = match results.get(subscriber_id) {
                Some(FunctionResult::Value(value)) => value,
                Some(result) => {
                    return Err(function_result_error(storage::WIRE_ENDPOINT_PULL, result))
                }
                None => return Ok(tick),
            };
            let inbox = Inbox::decode(value.clone())?;
            *observed = Some(latest);
            match inbox {
                Answered::Pages(inbox) => {
                    for page_id in inbox.page_ids {
                        self.backlog.push_back(page_id);
                    }
                }
                Answered::Rebase(epoch) => {
                    self.rebase(session, epoch);
                    return Ok(tick);
                }
            }
        }
        let mut batch = Vec::with_capacity(PAGE_BATCH);
        while batch.len() < PAGE_BATCH {
            let Some(page_id) = self.backlog.pop_front() else {
                break;
            };
            if self.pages.contains_key(&page_id) {
                batch.push(page_id);
            } else {
                self.rereads.remove(&page_id);
                self.closing.insert(page_id);
            }
        }
        let closing = std::mem::take(&mut self.closing).into_iter().collect();
        tick.merge(self.close_all(session, pushes, pulls, closing).await?);
        if batch.is_empty() {
            return Ok(tick);
        }
        match self.rerun(session, pushes, pulls, &batch).await {
            Ok(rerun) => {
                for page_id in &batch {
                    self.rereads.remove(page_id);
                }
                tick.merge(rerun);
            }
            Err(error) => {
                for page_id in batch.into_iter().rev() {
                    self.backlog.push_front(page_id);
                }
                return Err(error);
            }
        }
        Ok(tick)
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
        let (answers, mut tick) = self.request(session, pushes, request).await?;
        let mut held: Option<HeldPage> = None;
        let mut parent = String::new();
        let mut pieces = 0;
        let mut owned = Vec::with_capacity(answers.len());
        for answer in answers {
            if batch.iter().any(|id| id == answer.page_id()) {
                held = self.pages.get(answer.page_id()).map(HeldPage::asked);
                parent = held
                    .as_ref()
                    .map_or_else(String::new, |page| page.position.clone());
                pieces = 0;
            } else if let Some(page) = &mut held {
                pieces += 1;
                page.position = self.piece(&page.scope, &parent, pieces);
            }
            let Some(page) = held.clone() else {
                return Err(RemoteError::protocol(
                    "embedded:page answered a page the replica does not hold",
                ));
            };
            owned.push((answer, page));
        }
        tick.merge(self.take_up(session, pushes, pulls, owned).await?);
        Ok(tick)
    }

    fn request<'a>(
        &'a mut self,
        session: &'a mut Session,
        pushes: &'a mut PushLane,
        request: PageRequest,
    ) -> Step<'a, (Vec<PageAnswer>, RemoteTick)> {
        Box::pin(async move {
            let replica = session.replica()?;
            let watch = session.config.watch;
            let args =
                request.request(&session.config.runtime, replica.as_str(), self.epoch, watch)?;
            let mut tick = RemoteTick::default();
            let mut snapshot = None;
            let (read, args) = if watch && request.reads() {
                let (result, read_tick) = session
                    .query(pushes, protocol::pull_function()?, args)
                    .await?;
                // A query answers as of the newest transition, which nothing has moved since.
                snapshot = session.results_ts;
                tick.merge(read_tick);
                let FunctionResult::Value(value) = result else {
                    return Err(function_result_error(storage::WIRE_ENDPOINT_PULL, &result));
                };
                match PageRead::decode(value)? {
                    Answered::Pages(read) => {
                        let hold =
                            read.hold(&session.config.runtime, replica.as_str(), self.epoch)?;
                        (Some(read), hold)
                    }
                    Answered::Rebase(epoch) => {
                        self.rebase(session, epoch);
                        return Ok((Vec::new(), tick));
                    }
                }
            } else {
                (None, args)
            };
            let (result, held_tick, committed) = session
                .mutation_at(pushes, protocol::page_function()?, args)
                .await?;
            tick.merge(held_tick);
            if read.is_none() {
                snapshot = committed;
            }
            if let InboxState::Open {
                observed, fence, ..
            } = &mut self.inbox
            {
                *fence = session.base.max_observed_timestamp();
                *observed = None;
            }
            let FunctionResult::Value(value) = result else {
                return Err(function_result_error(PAGE_ENDPOINT, &result));
            };
            let answered = match read {
                Some(read) => read.answers(value)?,
                None => PageAnswer::decode(value)?,
            };
            match answered {
                Answered::Pages(answers) => Ok((
                    answers
                        .into_iter()
                        .map(|answer| answer.at(snapshot))
                        .collect(),
                    tick,
                )),
                Answered::Rebase(epoch) => {
                    self.rebase(session, epoch);
                    Ok((Vec::new(), tick))
                }
            }
        })
    }

    /// Stages each answered page once the merge history its fields need is prepared; a failure
    /// that is not transient abandons the pages it answered.
    fn take_up<'a>(
        &'a mut self,
        session: &'a mut Session,
        pushes: &'a mut PushLane,
        pulls: &'a mut PullLane,
        answers: Vec<(PageAnswer, HeldPage)>,
    ) -> Step<'a, RemoteTick> {
        Box::pin(async move {
            let replica = session.replica()?;
            let held_by = (replica.as_str().to_owned(), self.epoch);
            let taken = match Self::merges(session, pushes, pulls, &held_by, &answers).await {
                Ok(merges) => self.apply(session, pulls, answers, merges),
                Err((_, error)) if error.is_transient() => Err(error),
                Err((index, error)) => self.abandon(session, pulls, &answers, index, error),
            };
            // Whatever the take-up let go of, failed or not, is discarded by a store job now, so
            // pulls that keep failing never pile staged images up.
            session.discards.run(session)?;
            taken
        })
    }

    /// The merge history each answered page's fields need, fetched before any page is staged, or
    /// the answer whose history failed and why.
    fn merges<'a>(
        session: &'a mut Session,
        pushes: &'a mut PushLane,
        pulls: &'a mut PullLane,
        (replica, epoch): &'a (String, i64),
        answers: &'a [(PageAnswer, HeldPage)],
    ) -> Merges<'a> {
        Box::pin(async move {
            let mut merges = Vec::with_capacity(answers.len());
            for (index, (answer, _)) in answers.iter().enumerate() {
                let PageAnswer::Rows { page, page_id, .. } = answer else {
                    merges.push(Vec::new());
                    continue;
                };
                if page.merge.is_empty() {
                    merges.push(Vec::new());
                    continue;
                }
                let query = Query {
                    replica_id: replica,
                    epoch: *epoch,
                    page_id,
                };
                let prepared: Step<'_, Vec<PreparedMerge>> = Box::pin(pulls.history.prepare_page(
                    session,
                    pushes,
                    query,
                    &page.merge,
                ));
                // On failure the answers prepared before it drop here, their images' owners with
                // them.
                merges.push(prepared.await.map_err(|error| (index, error))?);
            }
            Ok(merges)
        })
    }

    /// Drops every page a request answered, and every page of the entries it answered for, when
    /// one answer's merge history could not be prepared: the deployment believes this replica
    /// holds what it answered, and none of it was staged. History that went stale is a restart
    /// signal, so those entries open again in the same turn and their rows stay until they do;
    /// any other failure, or a restart that meets the same stale manifest again, holds the entry
    /// back, its refusal reported once, and opens it again later, ever less
    /// often, until it lands.
    #[cold]
    #[inline(never)]
    fn abandon(
        &mut self,
        session: &Session,
        pulls: &mut PullLane,
        answers: &[(PageAnswer, HeldPage)],
        index: usize,
        error: RemoteError,
    ) -> RemoteResult<RemoteTick> {
        let tick = RemoteTick::default();
        let Some((answer, held)) = answers.get(index) else {
            return Err(error);
        };
        let scope = held.scope.clone();
        let merge = match answer {
            PageAnswer::Rows { page, .. } => page.merge.clone(),
            _ => Vec::new(),
        };
        let restart = matches!(error, RemoteError::StaleCheckpoint)
            && self.stale.get(&scope).is_none_or(|last| *last != merge);
        for (answer, _) in answers {
            if !self.pages.contains_key(answer.page_id()) {
                self.closing.insert(answer.page_id().to_owned());
            }
        }
        let scopes = answers
            .iter()
            .map(|(_, held)| held.scope.clone())
            .collect::<BTreeSet<_>>();
        for entry in &scopes {
            let pages = self
                .entry_pages(entry)
                .map(|(_, page_id)| page_id.clone())
                .collect::<Vec<_>>();
            for page_id in pages {
                if restart {
                    self.forget(&page_id);
                    self.closing.insert(page_id.clone());
                    self.superseded.push(Self::key(&page_id));
                } else {
                    self.discard(session, pulls, &page_id)?;
                }
            }
        }
        if restart {
            for entry in scopes {
                if self
                    .standings
                    .get(&entry)
                    .is_some_and(|standing| standing.opens())
                {
                    self.opening.insert(entry);
                }
            }
            self.stale.insert(scope, merge);
            self.reopening = true;
            return Ok(tick);
        }
        self.stale.remove(&scope);
        if self.mark(&scope, Mark::Failed, true) {
            self.refusals.insert(scope.clone(), Some(error.describe()));
        }
        self.retry(Retry::Entry(scope), session.clock.monotonic_ms());
        Ok(tick)
    }

    /// Takes up each answered page, then stages their writes. A split's later pieces are staged
    /// before the page it split from, since a piece names the rows it took over without their
    /// documents; the write staged last for an entry carries the entry's result, composed once
    /// every page it names is held.
    fn apply(
        &mut self,
        session: &Session,
        pulls: &mut PullLane,
        answers: Vec<(PageAnswer, HeldPage)>,
        merges: Vec<Vec<PreparedMerge>>,
    ) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        let mut pages = Vec::with_capacity(answers.len());
        for ((answer, mut held), merge) in answers.into_iter().zip(merges) {
            let page = match answer {
                PageAnswer::Rows {
                    page_id, mut page, ..
                } => {
                    self.retried(Retry::Page(page_id.clone()));
                    if held.primary() {
                        self.mark(&held.scope, Mark::Refused, false);
                        self.stale.remove(&held.scope);
                    }
                    // `stage` writes the entry's composed result in its place.
                    held.answer(page.result.take());
                    Some((page_id, page, merge))
                }
                PageAnswer::Refused {
                    page_id, refused, ..
                } => {
                    self.retry(Retry::Page(page_id.clone()), session.clock.monotonic_ms());
                    if held.primary() && self.mark(&held.scope, Mark::Refused, true) {
                        self.refusals.insert(
                            held.scope.clone(),
                            Some(
                                RemoteError::Protocol(format!(
                                    "{PAGE_ENDPOINT} refused: {refused}"
                                ))
                                .describe(),
                            ),
                        );
                    }
                    held.answer(Some(pull::PullResult {
                        skeleton: Value::Null,
                        rows: Vec::new(),
                    }));
                    Some((page_id, Self::empty(), merge))
                }
                PageAnswer::Pending { page_id } => {
                    held.answer(None);
                    Some((page_id, Self::empty(), merge))
                }
                PageAnswer::Closed { page_id } => {
                    // Its merge, and the owners of the images it staged, drop unwritten.
                    drop(merge);
                    if self.forget(&page_id) {
                        Self::release(session, pulls, Self::key(&page_id))?;
                    }
                    None
                }
            };
            if let Some((page_id, page, merge)) = page {
                let scope = held.scope.clone();
                self.hold(&page_id, held);
                pages.push((page_id, scope, page, merge));
            }
        }
        let mut firsts = BTreeMap::new();
        for (index, (_, scope, _, _)) in pages.iter().enumerate() {
            firsts.entry(scope.clone()).or_insert(index);
        }
        while let Some((page_id, scope, page, merge)) = pages.pop() {
            let result = if firsts.get(&scope) == Some(&pages.len()) {
                self.compose(session, &scope)?
            } else {
                None
            };
            tick.pull_attempted += 1;
            let generation = self.stage(session, pulls, &page_id, page, merge, result)?;
            if let Some(fresh) = self
                .pages
                .get_mut(&page_id)
                .and_then(|page| page.fresh.as_mut())
            {
                fresh.generation = Some(generation);
            }
        }
        Ok(tick)
    }

    fn empty() -> pull::PullPage {
        pull::PullPage {
            members: Vec::new(),
            changes: Vec::new(),
            merge: Vec::new(),
            files: Vec::new(),
            result: None,
            read_at: None,
        }
    }

    /// The entry's retained result: its pages' results in position order. A paginated result's
    /// `page` arrays are joined, each row path renumbered past the pages before it, and its
    /// `isDone` and `continueCursor` are the last page's; any other result is the first page's.
    /// A page's result is read from its record in the store, or from the lane while a newer one
    /// has yet to land, and moved into the entry's rather than copied.
    fn compose(&self, session: &Session, scope: &str) -> RemoteResult<Option<pull::PullResult>> {
        let mut pages = self
            .entry_pages(scope)
            .filter_map(|(_, page_id)| Some((page_id, self.pages.get(page_id)?)));
        let Some((page_id, first)) = pages.next() else {
            return Ok(None);
        };
        let Some(first) = Self::result(session, page_id, first)? else {
            return Ok(None);
        };
        let pull::PullResult { mut skeleton, rows } = first.into_owned();
        let Some(mut items) = skeleton.get_mut("page").and_then(|page| match page {
            Value::Array(items) => Some(std::mem::take(items)),
            _ => None,
        }) else {
            return Ok(Some(pull::PullResult { skeleton, rows }));
        };
        let mut rows = rows;
        let mut last = None;
        for (page_id, page) in pages {
            let Some(result) = Self::result(session, page_id, page)? else {
                continue;
            };
            let (mut more, result) = match result {
                Cow::Borrowed(result) => match result.skeleton.get("page") {
                    Some(Value::Array(more)) => (more.clone(), Cow::Borrowed(result)),
                    _ => continue,
                },
                Cow::Owned(mut result) => match result.skeleton.get_mut("page") {
                    Some(Value::Array(more)) => (std::mem::take(more), Cow::Owned(result)),
                    _ => continue,
                },
            };
            let offset = items.len();
            for row in &result.rows {
                let Some(path) = Self::shift(&row.path, offset) else {
                    continue;
                };
                rows.push(pull::PullResultRow {
                    path,
                    table: row.table.clone(),
                    row_id: row.row_id.clone(),
                });
            }
            items.append(&mut more);
            last = Some(result);
        }
        let Value::Object(fields) = &mut skeleton else {
            return Ok(Some(pull::PullResult { skeleton, rows }));
        };
        if let Some(last) = last {
            for key in ["isDone", "continueCursor"] {
                if let Some(value) = last.skeleton.get(key) {
                    fields.insert(key.to_owned(), value.clone());
                }
            }
        }
        fields.insert("page".to_owned(), Value::Array(items));
        Ok(Some(pull::PullResult { skeleton, rows }))
    }

    /// A held page's own result: the newest the lane holds while its write has yet to land, else
    /// its record's in the store.
    fn result<'a>(
        session: &Session,
        page_id: &str,
        held: &'a HeldPage,
    ) -> RemoteResult<Option<Cow<'a, pull::PullResult>>> {
        if let Some(fresh) = &held.fresh {
            return Ok(fresh.result.as_ref().map(Cow::Borrowed));
        }
        if !held.answered {
            return Ok(None);
        }
        let key = Self::key(page_id);
        let record = session
            .store
            .read(move |store| Ok(store.remote().held().read(&key)?))?;
        let result = record
            .and_then(|record| record.result)
            .ok_or_else(|| RemoteError::protocol("a held page's record holds no result"))?;
        Ok(Some(Cow::Owned(Self::decode(result)?)))
    }

    /// A row path under `/page/<index>` moved `offset` items along; any other path has no place
    /// in a later page.
    fn shift(path: &str, offset: usize) -> Option<String> {
        let (index, tail) = Self::item(path)?;
        Some(format!("/page/{}{tail}", index + offset))
    }

    /// The item a row path under `/page/<index>` lies in, and the rest of the path.
    fn item(path: &str) -> Option<(usize, &str)> {
        let rest = path.strip_prefix("/page/")?;
        let (index, tail) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
        Some((index.parse::<usize>().ok()?, tail))
    }

    fn stage(
        &self,
        session: &Session,
        pulls: &mut PullLane,
        page_id: &str,
        mut page: pull::PullPage,
        merge: Vec<PreparedMerge>,
        result: Option<pull::PullResult>,
    ) -> RemoteResult<u64> {
        let key = Self::key(page_id);
        let held = self
            .pages
            .get(page_id)
            .ok_or_else(|| RemoteError::protocol("a staged page is held"))?;
        // A page restored at open whose query no scope of this session names keeps its retained
        // result current from what the page itself records.
        let restored;
        let descriptor = match pulls.scope.get(&held.scope) {
            _ if result.is_none() => None,
            Some(descriptor) => Some(descriptor),
            None if held.result_key.is_empty() => None,
            None => {
                let first = self
                    .entry_pages(&held.scope)
                    .next()
                    .and_then(|(_, first)| self.pages.get(first))
                    .unwrap_or(held);
                restored = RemoteSubscription {
                    pull_fn: held.function.clone(),
                    pull_args: first.args.clone(),
                    result_cache_key: held.result_key.clone(),
                    cursor: None,
                    end: None,
                };
                Some(&restored)
            }
        };
        page.result = result.filter(|_| descriptor.is_some());
        let fresh = held
            .fresh
            .as_ref()
            .ok_or_else(|| RemoteError::protocol("a staged page holds no answer"))?;
        let record = storage::RemoteHeldPage {
            subscription: key.clone(),
            scope: held.scope.clone(),
            function: held.function.clone(),
            args: held.args.clone(),
            position: held.position.clone(),
            result: fresh.result.as_ref().map(Self::encode),
            epoch: self.epoch,
            result_key: held.result_key.clone(),
        };
        let read_at = page.read_at;
        let (write, pull_changes, images) =
            PullLane::prepare_page(session, page, merge, &key, descriptor)?;
        let receipt = WriteQueue::receipt();
        Ok(pulls.writes.stage_last(PendingRemoteWrite {
            pull_changes,
            read_at,
            subscription: key,
            write: RemoteWrite::Held(Box::new(HeldWrite {
                page: write,
                receipt,
                record,
            })),
            images,
        }))
    }

    fn release(session: &Session, pulls: &mut PullLane, key: String) -> RemoteResult<()> {
        let now_ms = session.clock.now_ms()?;
        pulls.writes.stage_last(PendingRemoteWrite {
            pull_changes: 0,
            read_at: None,
            subscription: key,
            write: RemoteWrite::SubscriptionDelete { now_ms },
            images: Vec::new(),
        });
        Ok(())
    }
}
