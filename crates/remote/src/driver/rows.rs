//! The row-sync pull lane: the pages a replica holds for the scope's replicated queries, the
//! spans that keep them current, and the re-runs that tile or read them whole again. Every page
//! write goes through the pull lane's write queue, one batch at a time.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::num::NonZeroU64;
use std::ops::Bound;
use std::sync::Arc;

use super::{
    RemoteSubscription,
    backlog::Backlog,
    front::Front,
    ops::Waiter,
    pages::{self, Effect, Event, Kept, Names, Seen},
    scope::{Key, ResultKey, Scope},
    session::{Session, contract_failure, failure_parts},
    subscription::{PendingRemoteWrite, PullLane, RemoteWrite, Settle, WriteQueue},
};

use crate::{
    QueryRefusal, RemoteError, RemoteMutationCause, RemoteResult, RemoteTick,
    page::{Open, PageAnswer, PageRead, PageRequest, Span, Spanned},
    protocol, pull,
    sync::{FunctionResult, QueryId, SubscriberId, SyncClient, Timestamp, Value},
};

/// The page answers held pages' `rows` subscriptions gave, and the subscription and stamp of the
/// result each came from, by page; a replaced read's answer has no stamp.
type Answers = (
    Vec<(PageAnswer, HeldPage)>,
    Vec<(Arc<str>, SubscriberId, Option<u64>)>,
);
const PAGE_KEY: &str = "page:";
/// The write queue's key for forgetting a superseded page's record, apart from its page's own.
const SUPERSEDE_KEY: &str = "supersede:";
/// The replay fence a page write lost to a crash holds, keyed apart from every page.
pub(crate) const FENCE: &str = PAGE_KEY;
/// The write that clears an orphaned entry's retained result, keyed apart from every page.
const ORPHAN_KEY: &str = "orphan:";
/// One segment of a page's position among its entry's pages.
const SEGMENT: usize = 4;
const FIRST: &str = "0000";

/// Why an entry's query is refused: its text, and the Embedded code and refusal the deployment
/// typed the refusal with, or the `ConvexError` data the application threw, when it did, and the
/// deployment time it was taken up at (docs/spec/queries/watches.yaml, Refused).
#[derive(Clone)]
struct Refused {
    message: String,
    code: Option<String>,
    refusal: Option<String>,
    data: Option<Value>,
    at: Option<Timestamp>,
}

impl Refused {
    /// A page's refusal as the deployment answered it: typed, an application's `ConvexError`, or
    /// else a protocol failure naming its text.
    fn answered(
        refused: &str,
        (code, refusal, data): (Option<String>, Option<String>, Option<Value>),
        at: Option<Timestamp>,
    ) -> Self {
        if code.is_none() && data.is_none() {
            let endpoint = storage::WIRE_ENDPOINT_PULL;
            let cause: Self = RemoteError::Protocol(format!("{endpoint} refused: {refused}"))
                .cause()
                .into();
            return Self { at, ..cause };
        }
        Self {
            message: crate::tick::bounded_cause(refused),
            code,
            refusal,
            data,
            at,
        }
    }

    fn same(&self, other: &Self) -> bool {
        (&self.message, &self.code, &self.refusal, &self.data)
            == (&other.message, &other.code, &other.refusal, &other.data)
    }
}

impl From<RemoteMutationCause> for Refused {
    fn from(cause: RemoteMutationCause) -> Self {
        Self {
            message: cause.message,
            code: cause.code,
            refusal: None,
            data: None,
            at: None,
        }
    }
}

/// docs/spec/sync/pages.yaml, Watch
struct PageWatch {
    subscriber_id: SubscriberId,
    open: bool,
    /// The digest of the span and held state its read names ([`Self::span`]): the page holds
    /// them, so the watch keeps no copy of its own.
    span: value::Digest,
    prints: Arc<[storage::RemotePrint]>,
    /// The stamp of the answer last taken up; a result's stamp is never 0.
    taken: Option<NonZeroU64>,
    /// The console output its answers last printed.
    printed: Option<Box<[String]>>,
    first: First,
}

/// docs/spec/sync/hosted.yaml, Printed
#[derive(Clone, Copy, PartialEq, Eq)]
enum First {
    Taken,
    Run,
    Change,
}

impl PageWatch {
    /// Whether it names what `held` holds, so its answers name their rows against it.
    fn names(&self, held: &HeldPage) -> bool {
        self.spans(held)
            && (Arc::ptr_eq(&self.prints, &held.prints)
                || self
                    .prints
                    .iter()
                    .map(|print| print.print)
                    .eq(held.prints.iter().map(|print| print.print)))
    }

    fn spans(&self, held: &HeldPage) -> bool {
        self.span == Self::span(held, held.again.as_ref().map(|again| again.since))
    }

    /// The page's seam, whether it is owed, its part and the time its re-read reads since.
    fn span(held: &HeldPage, since: Option<i64>) -> value::Digest {
        let mut hash = value::Hasher::new(value::Domain::VALUE);
        match &held.seam {
            Some(seam) => hash.fixed(&[1]).value(seam),
            None => hash.fixed(&[0]),
        };
        hash.fixed(&[u8::from(held.owed)]);
        match &held.part {
            Some(part) => hash.fixed(&[1]).bytes(part.as_bytes()),
            None => hash.fixed(&[0]),
        };
        match since {
            Some(since) => hash.fixed(&[1]).fixed(&since.to_be_bytes()),
            None => hash.fixed(&[0]),
        };
        hash.finish()
    }
}

const PAGINATION: &str = "paginationOpts";

/// The query a held page runs, as the replica opened it, and what the lane keeps of its own
/// retained result: whether it has one and where a later page continues it. The result itself
/// is the page's record in the store, and is held here only while a write carrying a newer one
/// has yet to land.
#[derive(Debug, Clone)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent facts of one page: owed, its tail read rows, its part live"
)]
pub(crate) struct HeldPage {
    /// The subscription the page runs the function of and files its result under, shared with
    /// the scope's entry; a page restored from the store holds one built from its record.
    query: Arc<RemoteSubscription>,
    /// The page's arguments where they are not its subscription's: a page opened after another
    /// carries that page's cursor.
    own_args: Option<Box<Value>>,
    /// The scope entry it was opened for.
    pub scope: Key,
    /// Where it sits among the entry's pages, in byte order: segments of four hex digits, empty
    /// for the page the entry opened. A split's pieces extend the position of the page they split
    /// from, so they sort after it and before whatever followed it.
    pub position: Box<str>,
    end: Option<Box<End>>,
    /// docs/spec/sync/pages.yaml, Fingerprint: each row the store holds of the page, or will once
    /// the writes staged for it land, by fingerprint; and the digest of its part.
    prints: Arc<[storage::RemotePrint]>,
    part: Option<Box<str>>,
    /// docs/spec/sync/pages.yaml, Owed
    owed: bool,
    again: Option<Box<Again>>,
    stage: Staged,
    /// docs/spec/fields/feeds.yaml, Tail: its answer's tail read rows.
    retail: bool,
    /// docs/spec/queries/pagination.yaml, Complete: its part was confirmed live, by its result
    /// key and position. Kept by the page the lane holds, whatever page `hold` is handed.
    lived: bool,
    /// docs/spec/fields/feeds.yaml, Tail: its watch has named the fields it follows, none or
    /// some. Kept by the page the lane holds, whatever page `hold` is handed.
    followed: bool,
    /// Its rows are in the store: restored, or written since. Kept by the page the lane holds,
    /// whatever page `hold` is handed.
    landed: bool,
    /// Kept by the page the lane holds, whatever page `hold` is handed.
    currency: Currency,
    seam: Option<Value>,
}

/// docs/spec/fields/log.yaml, Reread
#[derive(Debug, Clone, PartialEq, Eq)]
struct Again {
    since: i64,
    rows: Vec<(String, String)>,
}

impl Again {
    fn names(&self, print: &storage::RemotePrint) -> bool {
        self.rows
            .iter()
            .any(|(table, id)| **table == *print.table && **id == *print.id)
    }
}

/// Where a later page can continue a held one: its continue cursor while it is not done, and the
/// row the page ends at.
#[derive(Debug, Clone, PartialEq, Eq)]
struct End {
    cursor: String,
    last: Option<String>,
}

impl End {
    fn of(result: &pull::PullResult) -> Option<Self> {
        Self::skeleton(Some(&result.skeleton))
    }

    fn skeleton(skeleton: Option<&Value>) -> Option<Self> {
        let skeleton = skeleton?;
        if skeleton.get("isDone") != Some(&Value::Boolean(false)) {
            return None;
        }
        let body = storage::json::object(skeleton.get("continueCursor")?.as_str()?).ok()?;
        let Value::String(cursor) = storage::json::value(body.get("e")?.get()).ok()? else {
            return None;
        };
        let last = body.get("k").and_then(|key| Self::row(key.get()));
        Some(Self { cursor, last })
    }

    /// The row the deployment's cursor stands at (docs/spec/sync/pages.yaml, Stand): the last
    /// field of the index key `key` spells, which is the row's `_id`. The cursor, not the items,
    /// says where the page ends: an item that wraps its row, or names several, holds it under a
    /// path of its own, and the device pins the row its own cursor names alike.
    fn row(key: &str) -> Option<String> {
        let key = storage::json::array(key).ok()?;
        let field = storage::json::array(key.last()?.get()).ok()?;
        match storage::json::value(field.first()?.get()).ok()? {
            Value::String(row) => Some(row),
            _ => None,
        }
    }
}

/// Whether a page holds a result of its own; the entry's result is every page's, in position
/// order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Answer {
    #[default]
    Asked,
    Answered,
}

/// docs/spec/sync/pages.yaml, Applied: whether a held page's watch's latest answer is the one the
/// store holds, and the deployment time its landed answer was read at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Currency {
    /// Not read at a deployment time since it was opened or restored, nor current.
    Unread,
    /// Read at a deployment time, and its watch has answered since without the store holding it.
    Behind(Timestamp),
    /// Its watch's latest answer is the one the store holds: read at a deployment time, once one
    /// answered.
    Current(Option<Timestamp>),
}

impl Currency {
    const fn read(self) -> Option<Timestamp> {
        match self {
            Self::Unread => None,
            Self::Behind(at) => Some(at),
            Self::Current(at) => at,
        }
    }

    const fn current(self) -> bool {
        matches!(self, Self::Current(_))
    }

    /// Its landed answer was read at `at`.
    const fn read_at(self, at: Timestamp) -> Self {
        match self {
            Self::Unread | Self::Behind(_) => Self::Behind(at),
            Self::Current(_) => Self::Current(Some(at)),
        }
    }

    /// Its watch answered what the store holds.
    const fn applied(self) -> Self {
        match self {
            Self::Unread => Self::Current(None),
            Self::Behind(at) => Self::Current(Some(at)),
            Self::Current(at) => Self::Current(at),
        }
    }

    /// Its watch is let go of, or its answer is no longer the store's.
    const fn unapplied(self) -> Self {
        match self {
            Self::Unread | Self::Current(None) => Self::Unread,
            Self::Behind(at) | Self::Current(Some(at)) => Self::Behind(at),
        }
    }
}

/// docs/spec/sync/pages.yaml, Untaken
#[derive(Debug, Clone, Default)]
enum Staged {
    #[default]
    Asked,
    Settled,
    Answered {
        answer: Answer,
        before: Option<Box<HeldPage>>,
    },
    Queued {
        answer: Answer,
        generation: u64,
        before: Option<Box<HeldPage>>,
    },
}

impl Staged {
    const fn settled(answer: Answer) -> Self {
        match answer {
            Answer::Asked => Self::Asked,
            Answer::Answered => Self::Settled,
        }
    }

    const fn answer(&self) -> Answer {
        match self {
            Self::Asked => Answer::Asked,
            Self::Settled => Answer::Answered,
            Self::Answered { answer, .. } | Self::Queued { answer, .. } => *answer,
        }
    }

    const fn answered(&self) -> bool {
        matches!(self.answer(), Answer::Answered)
    }

    const fn waits(&self) -> bool {
        !matches!(self, Self::Asked | Self::Settled)
    }

    fn before(&self) -> Option<&HeldPage> {
        match self {
            Self::Asked | Self::Settled => None,
            Self::Answered { before, .. } | Self::Queued { before, .. } => before.as_deref(),
        }
    }

    /// The page holds a result of its own, whatever is staged for it.
    fn hold(&mut self) {
        *self = match std::mem::take(self) {
            Self::Asked | Self::Settled => Self::Settled,
            Self::Answered { before, .. } => Self::Answered {
                answer: Answer::Answered,
                before,
            },
            Self::Queued {
                generation, before, ..
            } => Self::Queued {
                answer: Answer::Answered,
                generation,
                before,
            },
        };
    }

    /// The page's answer staged afresh, as `answer` leaves it.
    fn stage(&mut self, answer: Answer) {
        *self = Self::Answered {
            answer,
            before: None,
        };
    }

    fn end(&mut self, generation: u64) -> Option<Self> {
        let settled = Self::settled(self.answer());
        match std::mem::replace(self, settled) {
            ended @ Self::Queued {
                generation: queued, ..
            } if queued == generation => Some(ended),
            stage => {
                *self = stage;
                None
            }
        }
    }

    fn into_before(self) -> Option<Box<HeldPage>> {
        match self {
            Self::Asked | Self::Settled => None,
            Self::Answered { before, .. } | Self::Queued { before, .. } => before,
        }
    }

    fn queue(&mut self, generation: u64) {
        *self = match std::mem::take(self) {
            stage @ (Self::Asked | Self::Settled) => stage,
            Self::Answered { answer, before } | Self::Queued { answer, before, .. } => {
                Self::Queued {
                    answer,
                    generation,
                    before,
                }
            }
        };
    }
}

/// What an answer leaves of its page's part; a part of `None` holds no page.
enum Answered {
    Stands,
    Part(Option<pull::PullResult>),
}

struct Stash {
    page_id: String,
    scope: Key,
    page: pull::PullPage,
    kept: bool,
    part: Answered,
}

impl HeldPage {
    /// The page the store's record `page` holds.
    fn stored(page: storage::RemoteHeldPage, scope: Key) -> Self {
        Self {
            query: Arc::new(RemoteSubscription {
                pull_fn: page.function.into_boxed_str(),
                pull_args: page.args,
                result_cache_key: page.result_key.into_boxed_str(),
                cursor: None,
                end: None,
            }),
            own_args: None,
            scope,
            position: page.position.into_boxed_str(),
            end: page.cursor.map(|cursor| {
                Box::new(End {
                    cursor,
                    last: page.last,
                })
            }),
            prints: page.prints,
            part: page.part.map(String::into_boxed_str),
            owed: page.owed,
            again: None,
            stage: if page.answered {
                Staged::Settled
            } else {
                Staged::Asked
            },
            retail: false,
            lived: false,
            followed: false,
            landed: false,
            currency: Currency::Unread,
            seam: page.seam,
        }
    }

    /// Whether the scope entry opened it, rather than a split of the page it opened.
    #[must_use]
    pub(crate) fn primary(&self) -> bool {
        self.position.is_empty()
    }

    fn function(&self) -> &str {
        &self.query.pull_fn
    }

    fn args(&self) -> &Value {
        self.own_args.as_deref().unwrap_or(&self.query.pull_args)
    }

    /// The retained result the page's query answers into.
    fn result_key(&self) -> &str {
        &self.query.result_cache_key
    }

    /// The page run as `query` asks, its own arguments kept.
    fn rekey(&mut self, query: &Arc<RemoteSubscription>) {
        if Arc::ptr_eq(&self.query, query) {
            return;
        }
        if self.own_args.is_none() && self.query.pull_args != query.pull_args {
            self.own_args = Some(Box::new(self.query.pull_args.clone()));
        }
        self.query = Arc::clone(query);
    }

    /// The page as its query asks it, without the answer it holds: what a new answer replaces.
    fn asked(&self) -> Self {
        Self {
            query: Arc::clone(&self.query),
            own_args: self.own_args.clone(),
            scope: self.scope.clone(),
            position: self.position.clone(),
            end: None,
            prints: Arc::clone(&self.prints),
            part: self.part.clone(),
            owed: false,
            again: None,
            stage: Staged::Asked,
            retail: false,
            lived: false,
            followed: false,
            landed: false,
            currency: Currency::Unread,
            seam: self.seam.clone(),
        }
    }

    /// The page as a `rows` answer that leaves its part standing finds it: its part, and what
    /// it says, as they are.
    fn standing(&self) -> Self {
        Self {
            stage: Staged::settled(self.stage.answer()),
            retail: false,
            lived: false,
            ..self.clone()
        }
    }

    fn answer(&mut self, result: Option<&pull::PullResult>) {
        self.stage.stage(if result.is_some() {
            Answer::Answered
        } else {
            Answer::Asked
        });
        self.end = result.and_then(End::of).map(Box::new);
        self.part = result
            .and_then(|result| result.hash.as_deref())
            .map(Box::from);
    }

    /// The page as the rows of `page` leave it, its part taken out of `page`: each row's
    /// fingerprint the answer carried, or the one the page held it at.
    fn take(&mut self, page: &mut pull::PullPage) -> Answered {
        if let Some(seam) = page.seam.take() {
            self.seam = Some(seam);
        }
        let mut prints: Arc<[storage::RemotePrint]> = if let Some(prints) = &page.prints {
            prints
                .as_chunks::<8>()
                .0
                .iter()
                .zip(&page.members)
                .map(|(print, member)| storage::RemotePrint {
                    print: *print,
                    table: Arc::clone(&member.table),
                    id: Arc::clone(&member.id),
                })
                .collect()
        } else {
            let held = self
                .prints
                .iter()
                .map(|print| ((&*print.table, &*print.id), print.print))
                .collect::<BTreeMap<_, _>>();
            let carried = page
                .changes
                .iter()
                .map(|change| {
                    (
                        (change.row.table.as_str(), change.row.id.as_str()),
                        change.fingerprint.print,
                    )
                })
                .collect::<BTreeMap<_, _>>();
            page.members
                .iter()
                .filter_map(|member| {
                    let row = (&*member.table, &*member.id);
                    Some(storage::RemotePrint {
                        print: *carried.get(&row).or_else(|| held.get(&row))?,
                        table: Arc::clone(&member.table),
                        id: Arc::clone(&member.id),
                    })
                })
                .collect()
        };
        if let Some(held) = Arc::get_mut(&mut prints) {
            held.sort_unstable_by_key(|print| print.print);
        }
        if prints
            .windows(2)
            .any(|pair| matches!(pair, [before, after] if before.print == after.print))
        {
            let mut unique = prints.to_vec();
            unique.dedup_by_key(|print| print.print);
            prints = unique.into();
        }
        self.prints = prints;
        self.owed = false;
        self.again = None;
        match page.result.take() {
            Some(pull::PullPart::Stands) => {
                self.stage.stage(self.stage.answer());
                Answered::Stands
            }
            Some(pull::PullPart::Whole(result)) => {
                self.answer(Some(&result));
                Answered::Part(Some(result))
            }
            None => {
                self.answer(None);
                Answered::Part(None)
            }
        }
    }

    /// docs/spec/sync/pages.yaml, Fingerprint: the rows the store holds of the page, sorted.
    fn printed(&self) -> Vec<u8> {
        self.prints
            .iter()
            .filter(|print| !self.again.as_ref().is_some_and(|again| again.names(print)))
            .flat_map(|print| print.print)
            .collect()
    }

    /// Whether `answer` carries nothing and names the rows the page holds, its part standing. An
    /// answer carrying room units carries something: a mark moves where the rows do not
    /// (docs/spec/sync/peers.yaml, Ranked).
    fn holds(&self, answer: &PageAnswer) -> bool {
        matches!(answer, PageAnswer::Rows { page, .. }
        if answer.stands()
            && page.changes.is_empty()
            && page.tails.is_empty()
            && page.roomed.is_none()
            && page.prints.as_deref().is_some_and(|prints| {
                prints.len() == self.prints.len() * 8
                    && prints.as_chunks::<8>().0.iter().all(|print| {
                        self.prints
                            .binary_search_by(|held| held.print.cmp(print))
                            .is_ok()
                    })
            }))
    }

    /// docs/spec/sync/pages.yaml, Order: what a later page opened after this one names of it.
    fn after(&self) -> Option<Value> {
        let Some(Value::Object(seam)) = &self.seam else {
            return None;
        };
        let after: ::value::Object = ["edge", "order"]
            .into_iter()
            .filter_map(|name| Some((name.to_owned(), seam.get(name)?.clone())))
            .collect();
        (!after.is_empty()).then_some(Value::Object(after))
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
        self.function() == function
            && match (self.args(), args) {
                (Value::Object(held), Value::Object(asked)) => {
                    held.len() == asked.len()
                        && held
                            .iter()
                            .all(|(key, value)| key == PAGINATION || asked.get(key) == Some(value))
                }
                _ => self.args() == args,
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
        seam: Option<Value>,
        args: Value,
    },
    Lone {
        args: Value,
        boundary: Option<Value>,
        wants: Endpoint,
    },
    Orphan,
}

struct Ask {
    then: Then,
    subscriber: Option<SubscriberId>,
}

/// What a page request's answer continues.
enum Then {
    Open {
        open: Box<HeldPage>,
        own: bool,
    },
    /// A re-run of `page_id`, read by `embedded:pull`.
    Rerun {
        page_id: Arc<str>,
    },
}

/// Where the lane's pass stands; each stage holds what it has yet to do.
#[derive(Default)]
enum Pass {
    #[default]
    Idle,
    Reconcile(Stage),
    /// A take outside a reconcile, and the work it has yet to put on the wire.
    Advance(Option<Work>),
}

impl Pass {
    /// The re-run the pass holds and has yet to put on the wire.
    fn owed(&self) -> usize {
        match self {
            Self::Reconcile(Stage::Take(work)) | Self::Advance(Some(work)) => {
                usize::from(work.rerun.is_some())
            }
            Self::Idle | Self::Reconcile(Stage::Begin | Stage::Open(_)) | Self::Advance(None) => 0,
        }
    }
}

/// A reconcile's stages, in order: the pass taken up, entries without a page opened, and the
/// watches taken up, until nothing reopened.
enum Stage {
    Begin,
    Open(Opener),
    Take(Work),
}

/// An open pass: the entries ready to open, those waiting on a page no held page offers yet, and,
/// once none is ready, the later pages it opens alone or leaves orphaned.
struct Opener {
    ready: VecDeque<Key>,
    waiting: Vec<Key>,
    late: Option<VecDeque<Key>>,
}

/// A page an open reads: the page it holds once answered, the open as the request names it, and
/// the pin its entry is opened at.
type Opened = (HeldPage, ::value::Object, Pin);

/// Where an entry pins its page end: the digest of its `end`, `None` for no end.
type Pin = Option<Box<value::Digest>>;

/// docs/spec/sync/pages.yaml, Subscribed
struct Lapse {
    subscriber: SubscriberId,
    stamp: u64,
    held: HeldPage,
}

/// What a take puts on the wire: the page it re-runs.
struct Work {
    rerun: Option<Arc<str>>,
}

/// Where a later page continues a held one, as `ends` and `lasts` file it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Endpoint {
    End(String),
    Last(String),
}

/// Where a scope entry stands, for the counts a tick reports.
#[derive(Debug, Clone, Copy, Default)]
struct Stance {
    /// Its first page's rows are in the store.
    landed: bool,
    /// Its pages the deployment has not answered yet.
    pending: u32,
    /// Why it is held back, when it is.
    back: Option<Mark>,
}

impl Stance {
    /// Whether it has yet to land: its first page, and every page after it, answered and in the
    /// store.
    fn waiting(self) -> bool {
        self.back.is_none() && !(self.landed && self.pending == 0)
    }

    /// Whether its query is refused on its own watch.
    fn refuses(self) -> bool {
        self.back.is_some()
    }

    /// Whether it may open a page.
    fn opens(self) -> bool {
        !matches!(
            self.back,
            Some(Mark::Invalid | Mark::Failed | Mark::Withheld)
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mark {
    Landed,
    /// It asks a page no query can: a page size that is not a whole number of at least 1.
    /// Permanent while the entry stays in the scope.
    Invalid,
    /// The handler refused its first page.
    Refused,
    /// The store refused its page's answer even after a whole re-read: reported once, and read
    /// whole again only on the page's next changed answer or a reconnect.
    Failed,
    /// A later page whose cursor continues no held page.
    Orphaned,
    /// docs/spec/sync/pages.yaml, Withheld: its open's read refused it typed, reported once, and
    /// opened again only on a reconnect.
    Withheld,
    /// Withheld, and asked for again by a reconnect: its refusal stands until a page is held, and
    /// a read refused again is reported once more, as a new session's first.
    Reasked,
}

#[derive(Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent lifecycle facts: restored, scoped, and what a turn owes"
)]
pub(crate) struct RowsLane {
    /// Boxed: a page is several times the size of its key, and a map node holds eleven slots
    /// whether or not they are filled.
    pub pages: BTreeMap<Arc<str>, Box<HeldPage>>,
    /// docs/spec/sync/peers.yaml, Ranked: the room units each answer carried since they were last
    /// taken, in the order the answers landed.
    roomed: Vec<Vec<u8>>,
    /// docs/spec/fields/feeds.yaml, Tail
    pub tails: super::tails::Tails,
    /// docs/spec/fields/feeds.yaml, Tail: held pages whose follows moved while their watch was on
    /// the wire unanswered, watched again once that watch's answer is taken up or it is let go of.
    refollow: BTreeSet<Arc<str>>,
    /// docs/spec/sync/status.yaml, Scope: held pages holding other rows than their watch names,
    /// that watch on the wire unanswered, until its answer is taken up.
    stale: BTreeSet<Arc<str>>,
    /// docs/spec/sync/pages.yaml, Closed: each lingering page's fields still unanswered or owed,
    /// by reference.
    lingering: BTreeMap<Arc<str>, BTreeSet<String>>,
    /// docs/spec/sync/pages.yaml, Closed: the lingering pages to read whole: new, or naming other
    /// fields.
    unsettled: BTreeSet<Arc<str>>,
    tailing: BTreeMap<String, Vec<storage::PageTail>>,
    /// Each entry's pages by `scope \0 position`, so an entry's pages are one ordered range.
    entries: BTreeMap<(Key, Box<str>), Arc<str>>,
    restored: bool,
    /// How many held pages are `landed`, moved by `tally` alone.
    landed: usize,
    /// Where each scope entry stands, by key: exactly the scope's keys.
    standings: BTreeMap<Key, Stance>,
    /// The entries of `standings` waiting on their first page, and those held back.
    waiting: usize,
    refused: usize,
    /// Scope entries that hold no page and are to open one: none failed, orphaned or invalid.
    opening: BTreeSet<Key>,
    /// Later pages whose cursor continues no held page, and those waiting on a pending page of
    /// their query: opened again once a page a later page can open after is held.
    orphans: BTreeSet<Key>,
    /// Held pages still pending their first answer, by `function` and page id: a later page of
    /// the same query waits on one rather than being orphaned.
    pendings: BTreeSet<(String, Arc<str>)>,
    /// Whether the scope was ever written.
    scoped: bool,
    /// While the lane opens the scope, the entries waiting on an endpoint no held page offers
    /// yet, by that endpoint, and those a page held since offers it to: holding a page wakes its
    /// dependents alone, so opening a chain never rescans every waiting entry.
    blocked: BTreeMap<Endpoint, Vec<Key>>,
    unblocked: Vec<Key>,
    /// The entries a scope written this session named. Only such an entry's leaving closes its
    /// pages: a page restored at open stays held, its rows kept, until the app subscribes to its
    /// query and drops it again.
    subscribed: BTreeSet<Key>,
    /// docs/spec/sync/pages.yaml, `CatchUp`
    dormant: BTreeSet<Arc<str>>,
    /// docs/spec/sync/pages.yaml, Held: the lingering pages of dropped queries, let go rather than
    /// put to sleep once answered.
    dropping: BTreeSet<Arc<str>>,
    /// docs/spec/sync/pages.yaml, `CatchUp`: restored dormant pages whose prints only the store
    /// holds.
    unprinted: BTreeSet<Arc<str>>,
    /// Refusals begun (with why) or ended (`None`) since the turn last reported them, by entry.
    refusals: BTreeMap<Key, Option<Refused>>,
    /// docs/spec/sync/pages.yaml, Owed: the reason each entry last reported of its handler.
    said: BTreeMap<Key, Refused>,
    /// docs/spec/sync/pages.yaml, Subscribed
    failing: BTreeMap<Key, Lapse>,
    /// Entries whose first page landed since the turn last reported them: a host holding an entry
    /// anew learns its retained result is the deployment's copy again, changed or not.
    stood: BTreeSet<Key>,
    /// Each held page a later page can open after, by `function \0 continue cursor`.
    ends: BTreeSet<(String, Arc<str>)>,
    /// The same pages by `function \0 row id` of their last item, for a later page named by the
    /// row its local cursor stands after.
    lasts: BTreeSet<(String, Arc<str>)>,
    /// Each page the store refused, by entry and position, read whole again since and not yet
    /// landed.
    rereading: BTreeSet<(Key, String)>,
    /// How many held pages file their result under each key, and the keys a page or a scope
    /// entry left or went from since a sweep: a retained result nothing reads is deleted (`sweep`).
    filed: BTreeMap<ResultKey, u32>,
    unread: BTreeSet<String>,
    /// The lane's own page request on the wire, and the pass it belongs to; a
    /// reconcile asked for while one is under way runs once it ends.
    asking: Option<Ask>,
    ahead: BTreeMap<u64, Ask>,
    fronts: u64,
    asked: BTreeSet<Key>,
    owning: usize,
    standing: Vec<Arc<str>>,
    pass: Pass,
    owed: bool,
    /// Each held page whose answer the store refused even after a whole re-read, with the
    /// fingerprints and part digest it refused (docs/spec/queries/watches.yaml, `StoreRefused`).
    refusing: BTreeMap<Arc<str>, (Vec<u8>, Option<String>)>,
    /// docs/spec/queries/watches.yaml, `StoreRefused`: `rows` answers naming a row the device
    /// does not hold.
    desynced: Vec<(Arc<str>, RemoteError)>,
    /// How many held pages' `currency` was read at a deployment time, and the `Behind` pages
    /// ordered by it, both moved by `recount` alone: the earliest is the time every held page has
    /// answered at or after. A `Current` page stands at every transition since, however long ago
    /// it last changed, since Convex sends a query's result only when it changes.
    answered: usize,
    answered_order: BTreeSet<(Timestamp, Arc<str>)>,
    /// Whether history that went stale dropped pages the turn must open again.
    reopening: bool,
    /// The commit of the newest push the deployment answered, which an open's or re-run's read
    /// waits on (docs/spec/queries/watches.yaml, Settled) and a held watch answer's page is
    /// fenced by (docs/spec/sync/pages.yaml, Watch).
    pushed: Option<Timestamp>,
    /// Pages whose span split, or that are pending, that no re-run has taken up yet.
    backlog: Backlog,
    /// docs/spec/queries/watches.yaml, Behind
    behind: bool,
    /// Each held page's `rows` subscription while the replica watches its pages, by page, and the
    /// pages each one's query answers for: pages naming one span and held state share it.
    watches: BTreeMap<Arc<str>, Box<PageWatch>>,
    watching: BTreeSet<(QueryId, Arc<str>)>,
    /// docs/spec/sync/pages.yaml, Watch
    handing: BTreeMap<QueryId, (Arc<str>, Box<PageWatch>)>,
    opened: BTreeMap<QueryId, (String, String)>,
    /// docs/spec/sync/hosted.yaml, Printed
    rereads: BTreeMap<QueryId, Arc<str>>,
    reprinted: BTreeMap<Arc<str>, Vec<String>>,
    /// docs/spec/sync/hosted.yaml, Printed
    printed: BTreeSet<Arc<str>>,
    /// Held pages not yet watched, and watched pages no longer held: what the next subscribe
    /// changes, so it costs the pages that came and went, never every page held.
    unwatched: BTreeSet<Arc<str>>,
    unheld: BTreeSet<Arc<str>>,
    /// docs/spec/sync/status.yaml, Scope
    owed_reset: BTreeSet<Arc<str>>,
    /// Watched pages whose latest answer may not be taken up yet: those whose result is newer
    /// than `seen`, the newest result stamp the lane has looked through, and those whose answer a
    /// turn has yet to record as taken.
    untaken: BTreeSet<Arc<str>>,
    /// The watched pages in `untaken`'s place whose answer is fenced by the newest push answered
    /// when it was held, woken once the results reach it. A turn never looks at them again before.
    fenced: BTreeSet<(Timestamp, Arc<str>)>,
    seen: u64,
    /// The store subscriptions of pages held by a replica the store left, dropped for history
    /// that went stale, or closed. Their rows stay until every scope entry holds a page
    /// again, whose writes are staged ahead of the release, so neither a restart nor a query
    /// swapped for another in one scope write takes a row out from under the page that
    /// discloses it next.
    superseded: Vec<String>,
    /// Superseded pages whose records still stand: each is forgotten (`RemoteWrite::Supersede`)
    /// before any page write staged after it, so a restart restores only the live pages.
    superseding: Vec<String>,
    /// Whether a reconcile has begun, which the entries an application waits on open behind.
    begun: bool,
    /// The pin each entry's pages were opened at, by entry, as `pin` renders it. An entry restored
    /// from the store is absent until its pages are checked against its pin.
    pins: BTreeMap<Key, Pin>,
    /// Entries whose pin moved, or whose restored pages are not yet checked against it.
    repinning: BTreeSet<Key>,
    /// The entries whose page an application waits on, opened ahead of the lane's own reads.
    front: Front,
    /// docs/spec/queries/pagination.yaml, Complete: how many held pages are `lived`.
    lived: usize,
    stalled: BTreeSet<Arc<str>>,
    entering: BTreeSet<Arc<str>>,
    parted: Vec<((String, String), i64)>,
    valid: Option<Timestamp>,
    confirmed: Option<Timestamp>,
}

impl RowsLane {
    /// The page the sync query `query` watches, its application function and retained result.
    pub(crate) fn watched_page(&self, query: QueryId) -> Option<(Arc<str>, (String, String))> {
        let page_id = Self::queried(&self.watching, query).next()?;
        Some((Arc::clone(page_id), self.page_of(page_id)?))
    }

    /// Whether the latest answer of `page_id`'s watch prints `lines`
    /// (docs/spec/sync/hosted.yaml, Printed).
    pub(crate) fn prints(&mut self, page_id: &str, base: &SyncClient, lines: &[String]) -> bool {
        #[cfg(feature = "counters")]
        let _prints = storage::Phase::enter("rows: prints");
        let held = self.pages.get(page_id);
        let Some(watch) = self.watches.get_mut(page_id) else {
            return true;
        };
        if watch.open {
            watch.printed = Some(lines.into());
            return true;
        }
        let first = std::mem::replace(&mut watch.first, First::Taken);
        if first == First::Change && watch.taken.is_none() {
            return false;
        }
        if let Some(lines) = self.reprinted.remove(page_id) {
            watch.printed = Some(lines.into_boxed_slice());
        }
        let stands = match (base.latest_results().get(&watch.subscriber_id), held) {
            (Some(FunctionResult::Value(value)), Some(held)) if watch.names(held) => {
                match Span::fetched(value.shared(), page_id, &held.prints) {
                    Ok(Spanned::Rows(answer)) => held.holds(&answer),
                    Ok(Spanned::Holds) => true,
                    Ok(Spanned::Refused(_)) => held.owed,
                    _ => false,
                }
            }
            _ => false,
        };
        let same = watch.printed.as_deref() == Some(lines);
        if !same {
            watch.printed = Some(lines.into());
        }
        let opened = first == First::Run && watch.taken.is_none();
        !(stands && (same || opened))
    }

    pub(crate) fn opens_of(&self, query: QueryId) -> Option<(String, String)> {
        self.opened.get(&query).cloned()
    }

    /// The read `query` was answered and let go of.
    pub(crate) fn released(&mut self, query: QueryId) {
        self.opened.remove(&query);
        self.rereads.remove(&query);
    }

    /// docs/spec/sync/hosted.yaml, Printed
    pub(crate) fn reread(&mut self, query: QueryId, lines: &[String]) {
        if let Some(page_id) = self.rereads.get(&query) {
            self.reprinted.insert(Arc::clone(page_id), lines.to_vec());
        }
    }

    /// The application function and retained result of the held page `page_id`.
    pub(crate) fn page_of(&self, page_id: &str) -> Option<(String, String)> {
        self.pages
            .get(page_id)
            .map(|page| (page.function().to_owned(), page.result_key().to_owned()))
    }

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

    /// The lane's own id of the held page `page_id`, which every set of pages shares; a page not
    /// held yet takes a new one.
    fn page_key(&self, page_id: &str) -> Arc<str> {
        self.pages
            .get_key_value(page_id)
            .map_or_else(|| Arc::from(page_id), |(page_id, _)| Arc::clone(page_id))
    }

    /// Holds `page` as `page_id`; one whose write is yet to be staged keeps the page it replaces.
    fn hold(&mut self, page_id: Arc<str>, mut page: HeldPage) {
        self.owed_reset.remove(&page_id);
        page.lived = false;
        if let Some(held) = self.pages.get(&page_id) {
            if held.result_key() != page.result_key() || held.position != page.position {
                self.lapse(&page_id);
            } else {
                page.lived = held.lived;
            }
        }
        let before = self.pages.remove(&page_id);
        page.followed = before.as_ref().is_some_and(|held| held.followed);
        if let Some(held) = &before {
            page.landed = held.landed;
            page.currency = held.currency;
            self.unmark(&page_id, held);
            self.unfile(held.result_key());
        } else {
            page.currency = Currency::Unread;
            self.tally(false, page.landed);
        }
        *self
            .filed
            .entry(ResultKey(Arc::clone(&page.query)))
            .or_default() += 1;
        self.opening.remove(&page.scope);
        self.orphans.remove(&page.scope);
        self.mark(&page.scope, Mark::Orphaned, false);
        self.mark(&page.scope, Mark::Withheld, false);
        self.mark(&page.scope, Mark::Reasked, false);
        if page.primary() {
            self.mark(&page.scope, Mark::Landed, page.landed);
        }
        self.entries.insert(
            (page.scope.clone(), page.position.clone()),
            Arc::clone(&page_id),
        );
        let dormant =
            !self.subscribed.contains(&page.scope) && !self.lingering.contains_key(&page_id);
        let woke = !dormant && self.dormant.remove(&page_id);
        if dormant {
            self.dormant.insert(Arc::clone(&page_id));
        }
        if woke {
            self.tails.relist(&page_id);
        }
        if !page.stage.answered() && !dormant {
            self.pendings
                .insert((page.function().to_owned(), Arc::clone(&page_id)));
            self.pend(&page.scope, true);
        }
        if let Some((cursor, last)) = page.end() {
            if !self.orphans.is_empty() {
                self.opening.extend(std::mem::take(&mut self.orphans));
                self.reopening = true;
            }
            let end = format!("{}\0{cursor}", page.function());
            let last = last.map(|last| format!("{}\0{last}", page.function()));
            self.wake(&Endpoint::End(end.clone()));
            self.ends.insert((end, Arc::clone(&page_id)));
            if let Some(last) = last {
                self.wake(&Endpoint::Last(last.clone()));
                self.lasts.insert((last, Arc::clone(&page_id)));
            }
        }
        if dormant && self.watches.contains_key(&page_id) {
            self.unheld.insert(Arc::clone(&page_id));
        } else {
            self.unheld.remove(&page_id);
        }
        // docs/spec/sync/pages.yaml, Watch
        if !dormant {
            let watch = self.watches.get(&page_id);
            let moved = watch.is_some_and(|watch| woke || !watch.names(&page));
            let filing = page.retail;
            if !filing && (moved || (watch.is_some() && !page.stage.answered())) {
                self.unheld.insert(Arc::clone(&page_id));
            }
            if !page.stage.answered() {
                self.backlog.push_back(Arc::clone(&page_id));
            } else if !filing && (watch.is_none() || moved) {
                self.unwatched.insert(Arc::clone(&page_id));
            }
        }
        let (mut held, before) = match before {
            Some(mut held) => {
                let before = std::mem::replace(&mut *held, page);
                (held, Some(before))
            }
            None => (Box::new(page), None),
        };
        if let Staged::Answered {
            before: replaced, ..
        } = &mut held.stage
        {
            *replaced = before.map(Box::new);
        }
        self.pages.insert(page_id, held);
    }

    /// A page no longer files its result under `key`; once no page does, nor any scope entry
    /// reads it, the next sweep deletes it.
    fn unfile(&mut self, key: &str) {
        if let Some(count) = self.filed.get_mut(key) {
            *count -= 1;
            if *count == 0 {
                self.filed.remove(key);
                self.unread.insert(key.to_owned());
            }
        }
    }

    /// Deletes each retained result a page or entry left that no page files and no entry reads.
    /// It runs ahead of the writes a turn stages, so a crash between leaves a page recorded under
    /// a key nothing reads, which the next scope write re-runs, and never a result nothing reads.
    fn sweep(&mut self, session: &Session, pulls: &PullLane) -> RemoteResult<()> {
        for key in std::mem::take(&mut self.unread) {
            if !key.is_empty() && !self.filed.contains_key(key.as_str()) && !pulls.scope.reads(&key)
            {
                session
                    .store
                    .write(move |store| Ok(store.result().delete(&key)?))?;
            }
        }
        Ok(())
    }

    /// Readies the entries waiting on `endpoint`.
    fn wake(&mut self, endpoint: &Endpoint) {
        if let Some(keys) = self.blocked.remove(endpoint) {
            self.unblocked.extend(keys);
        }
    }

    /// docs/spec/sync/peers.yaml, Ranked: the room units the answers landed since this was last
    /// asked carried, in order.
    pub(crate) fn rooms(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.roomed)
    }

    /// Drops a held page; an entry in the scope left with no page opens one again.
    fn forget(&mut self, page_id: &str) -> Option<HeldPage> {
        self.dormant.remove(page_id);
        self.stale.remove(page_id);
        self.dropping.remove(page_id);
        self.lingering.remove(page_id);
        self.unsettled.remove(page_id);
        self.unprinted.remove(page_id);
        self.owed_reset.remove(page_id);
        self.lapse(page_id);
        self.printed.remove(page_id);
        let (page_id, mut held) = self.pages.remove_entry(page_id)?;
        let page_id = &page_id;
        self.tally(std::mem::take(&mut held.landed), false);
        self.recount(page_id, held.currency, Currency::Unread);
        held.currency = Currency::Unread;
        self.tails.left(page_id);
        self.unfile(held.result_key());
        self.unwatched.remove(page_id);
        if self.watches.contains_key(page_id) {
            self.unheld.insert(Arc::clone(page_id));
        }
        self.unmark(page_id, &held);
        if held.primary() {
            self.mark(&held.scope, Mark::Landed, false);
        }
        if self.refusing.remove(page_id).is_some()
            && !self
                .entry_pages(&held.scope)
                .any(|(_, page_id)| self.refusing.contains_key(page_id))
        {
            self.mark(&held.scope, Mark::Failed, false);
        }
        if self.entry_pages(&held.scope).next().is_none()
            && self
                .standings
                .get(&held.scope)
                .is_some_and(|standing| standing.opens())
        {
            self.opening.insert(held.scope.clone());
        }
        Some(*held)
    }

    /// docs/spec/sync/pages.yaml, Closed
    fn lull(&mut self, session: &Session, key: &Key) -> RemoteResult<()> {
        if !self.subscribed.remove(key) {
            return Ok(());
        }
        let pages = self
            .entry_pages(key)
            .map(|(_, page_id)| Arc::clone(page_id))
            .collect::<Vec<_>>();
        for page_id in pages {
            if self.answering(session, &page_id)? {
                self.linger(&page_id);
            } else {
                self.sleep(&page_id);
            }
        }
        Ok(())
    }

    /// Marks the page held as `page_id` landed, or not.
    fn land(&mut self, page_id: &str, on: bool) {
        if let Some(page) = self.pages.get_mut(page_id) {
            let before = std::mem::replace(&mut page.landed, on);
            self.tally(before, on);
        }
    }

    /// A held page's `landed` moved from `before` to `after`.
    const fn tally(&mut self, before: bool, after: bool) {
        match (before, after) {
            (false, true) => self.landed += 1,
            (true, false) => self.landed -= 1,
            (false, false) | (true, true) => {}
        }
    }

    fn sleep(&mut self, page_id: &Arc<str>) {
        if let Some(mut page) = self.forget(page_id) {
            let orphans = std::mem::take(&mut self.orphans);
            page.landed = true;
            self.hold(Arc::clone(page_id), page);
            self.orphans = orphans;
            self.tails.relist(page_id);
        }
    }

    fn linger(&mut self, page_id: &Arc<str>) {
        self.lingering.entry(Arc::clone(page_id)).or_default();
        self.unsettled.insert(Arc::clone(page_id));
    }

    pub(crate) fn awake(&self, key: &str) -> bool {
        Self::page_id(key).is_some_and(|page_id| {
            self.pages.contains_key(page_id) && !self.dormant.contains(page_id)
        })
    }

    /// docs/spec/queries/pagination.yaml, Sent: whether the entry `subscription` holds opened its
    /// pages at the end it carries and their open was answered, so its copy ends there.
    pub(crate) fn sent(&self, subscription: &RemoteSubscription) -> bool {
        let key = Key::of(subscription);
        !self.asked.contains(&key) && self.pins.get(&key) == Some(&Self::pin(subscription))
    }

    /// The scope's own key for the entry `key`, which every set of entries shares.
    /// Sets one of an entry's marks, keeping the counts; whether it changed.
    fn mark(&mut self, key: &Key, mark: Mark, on: bool) -> bool {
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
        if after.landed && !before.landed {
            self.stood.insert(key.clone());
        }
        self.count(Some(before), Some(after));
        if before.refuses() && !after.refuses() {
            self.said.remove(key);
            self.refusals.insert(key.clone(), None);
        }
        if matches!(mark, Mark::Failed | Mark::Withheld) && on {
            self.opening.remove(key);
        }
        changed
    }

    /// Counts one more, or one fewer, of an entry's pages pending.
    fn pend(&mut self, key: &Key, on: bool) {
        let Some(standing) = self.standings.get_mut(key) else {
            return;
        };
        let before = *standing;
        standing.pending = if on {
            standing.pending + 1
        } else {
            standing.pending.saturating_sub(1)
        };
        let after = *standing;
        self.count(Some(before), Some(after));
    }

    fn count(&mut self, before: Option<Stance>, after: Option<Stance>) {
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

    /// Takes up a scope write: entries it released let go of their pages, whose store keys it
    /// answers for their records to be marked closing (docs/spec/sync/pages.yaml, Held), and
    /// entries it held open theirs or reopen them at a moved pin. An entry no scope of this session
    /// named, restored at open, is not one that left. Costs the entries the write names, never the
    /// scope held.
    pub(crate) fn rescope(
        &mut self,
        (released, left): (&BTreeSet<Key>, &BTreeSet<Key>),
        held: &BTreeSet<Key>,
        session: &Session,
        pulls: &mut PullLane,
    ) -> RemoteResult<(Vec<String>, Vec<String>)> {
        let scope = &mut pulls.scope;
        self.scoped = true;
        self.unread.append(&mut scope.unread());
        let mut dropped = Vec::new();
        let mut reheld = Vec::new();
        for key in released.iter().chain(left) {
            let standing = self.standings.remove(key);
            self.count(standing, None);
            self.said.remove(key);
            self.opening.remove(key);
            self.front.remove(key);
            self.orphans.remove(key);
            self.unreread(key);
            self.repinning.remove(key);
        }
        for key in left {
            self.lull(session, key)?;
        }
        for key in released {
            self.pins.remove(key);
            // The key stays named: pages of it that restore finds later are let go of there.
            let lingering = self
                .entry_pages(key)
                .any(|(_, page_id)| self.lingering.contains_key(page_id));
            if self.subscribed.contains(key) || lingering {
                self.drop_entry(session, key, &mut dropped)?;
            }
        }
        for key in held {
            let Some(subscription) = scope.get(key) else {
                continue;
            };
            if !self.standings.contains_key(key) {
                self.rehold(key, &mut reheld);
            }
            if self.subscribed.insert(key.clone()) {
                self.rouse(session, key)?;
            }
            if self.pins.get(key) != Some(&Self::pin(subscription)) {
                self.repinning.insert(key.clone());
            }
            let rekeyed: Vec<Arc<str>> = self
                .entry_pages(key)
                .filter(|(_, page_id)| {
                    !self.asks(page_id)
                        && self.pages.get(&**page_id).is_some_and(|page| {
                            page.result_key() != &*subscription.result_cache_key
                        })
                })
                .map(|(_, page_id)| Arc::clone(page_id))
                .collect();
            for page_id in rekeyed {
                self.backlog.push_back(page_id);
            }
            if self.standings.contains_key(key) {
                continue;
            }
            let standing = Stance {
                landed: self
                    .entries
                    .get(&(key.clone(), Box::default()))
                    .and_then(|page_id| self.pages.get(page_id))
                    .is_some_and(|page| page.landed),
                pending: self
                    .entry_pages(key)
                    .filter(|(_, page_id)| {
                        self.pages
                            .get(&**page_id)
                            .is_some_and(|page| !page.stage.answered())
                    })
                    .fold(0, |pending, _| pending + 1),
                back: (!subscription.paged()).then_some(Mark::Invalid),
            };
            self.count(None, Some(standing));
            if standing.landed {
                self.stood.insert(key.clone());
            }
            self.standings.insert(key.clone(), standing);
            if !standing.opens() {
                self.refusals.insert(
                    key.clone(),
                    Some(
                        RemoteError::InvalidConfig(
                            "a replicated query's page size is not a whole number of at least 1"
                                .to_owned(),
                        )
                        .cause()
                        .into(),
                    ),
                );
            } else if self.entry_pages(key).next().is_none() {
                self.opening.insert(key.clone());
                self.front.push(key);
            }
        }
        Ok((dropped, reheld))
    }

    /// docs/spec/sync/pages.yaml, Held: a query the app holds again no longer has its pages
    /// lingering, and the records of those it dropped are no longer closing.
    fn rehold(&mut self, key: &Key, reheld: &mut Vec<String>) {
        let pages = self
            .entry_pages(key)
            .map(|(_, page_id)| Arc::clone(page_id))
            .collect::<Vec<_>>();
        for page_id in pages {
            self.lingering.remove(&page_id);
            self.unsettled.remove(&page_id);
            if self.dropping.remove(&page_id) {
                reheld.push(Self::key(&page_id));
            }
        }
    }

    /// docs/spec/sync/pages.yaml, `CatchUp`
    fn rouse(&mut self, session: &Session, key: &Key) -> RemoteResult<()> {
        let dormant = self
            .entry_pages(key)
            .filter(|(_, page_id)| self.dormant.contains(*page_id))
            .map(|(_, page_id)| Arc::clone(page_id))
            .collect::<Vec<_>>();
        for page_id in dormant {
            let stage = self.pages.get_mut(&page_id).map(|page| {
                let settled = Staged::settled(page.stage.answer());
                std::mem::replace(&mut page.stage, settled)
            });
            if let Some(mut page) = self.pages.get(&page_id).map(|page| HeldPage::clone(page)) {
                if let Some(stage) = stage {
                    page.stage = stage;
                }
                if self.unprinted.contains(&page_id) {
                    page.prints = Self::stored_prints(session, &page_id)?;
                    self.unprinted.remove(&page_id);
                }
                self.land(&page_id, false);
                self.hold(page_id, page);
            }
        }
        Ok(())
    }

    fn stored_prints(
        session: &Session,
        page_id: &str,
    ) -> RemoteResult<Arc<[storage::RemotePrint]>> {
        let key = Self::key(page_id);
        session
            .store
            .read(|store| Ok(store.remote().held().prints(&key)?))
    }

    /// docs/spec/sync/peers.yaml, Scope
    fn projected(
        session: &Session,
        prints: &[storage::RemotePrint],
    ) -> RemoteResult<Vec<storage::RemotePrint>> {
        session
            .store
            .read(|store| Ok(store.rooms().projected(prints)?))
    }

    fn unmark(&mut self, page_id: &Arc<str>, held: &HeldPage) {
        let entry = (held.scope.clone(), held.position.clone());
        if self
            .entries
            .get(&entry)
            .is_some_and(|holder| holder == page_id)
        {
            self.entries.remove(&entry);
        }
        if !held.stage.answered() {
            self.pendings
                .remove(&(held.function().to_owned(), Arc::clone(page_id)));
            self.pend(&held.scope, false);
        }
        if let Some((cursor, last)) = held.end() {
            self.ends.remove(&(
                format!("{}\0{cursor}", held.function()),
                Arc::clone(page_id),
            ));
            if let Some(last) = last {
                self.lasts
                    .remove(&(format!("{}\0{last}", held.function()), Arc::clone(page_id)));
            }
        }
    }

    /// The held pages `index` names under `key`.
    fn marked<'a>(
        index: &'a BTreeSet<(String, Arc<str>)>,
        key: &'a str,
    ) -> impl Iterator<Item = &'a Arc<str>> + 'a {
        index
            .range((key.to_owned(), Arc::<str>::default())..)
            .take_while(move |(marked, _)| marked == key)
            .map(|(_, page_id)| page_id)
    }

    /// Where `subscription`'s first page opens.
    fn start(&self, subscription: &RemoteSubscription) -> Start {
        let function = &subscription.pull_fn;
        let asked = |page_id: &Arc<str>| {
            self.pages
                .get(&**page_id)
                .filter(|page| page.asks(function, &subscription.pull_args))
                .and_then(|page| Some((page.after(), page.end()?.0)))
        };
        if let Some(cursor) = &subscription.cursor {
            let Some(row) = cursor.boundary.get("rowId").and_then(Value::as_str) else {
                return Start::Orphan;
            };
            let key = format!("{function}\0{row}");
            let Some((seam, hosted)) = Self::marked(&self.lasts, &key).find_map(asked) else {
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
            return Start::After { seam, args };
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
            Some((seam, _)) => Start::After {
                seam,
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
                .get(&**page_id)
                .is_some_and(|page| page.asks(&subscription.pull_fn, &subscription.pull_args))
        })
    }

    /// Whether the entry is marked failed, which only a refusing page of it sets: an entry not
    /// marked has no refusing page to look for among its pages.
    fn failed(&self, entry: &Key) -> bool {
        self.standings
            .get(entry)
            .is_some_and(|standing| standing.back == Some(Mark::Failed))
    }

    /// The pages of `scope`, in position order.
    fn entry_pages(&self, scope: &Key) -> impl Iterator<Item = (&str, &Arc<str>)> + use<'_> {
        let scope = scope.clone();
        self.entries
            .range((
                Bound::Included((scope.clone(), Box::default())),
                Bound::Unbounded,
            ))
            .take_while(move |((entry, _), _)| *entry == scope)
            .map(|((_, position), page_id)| (&**position, page_id))
    }

    /// The position a split's `index`th piece of the page at `position` takes: after it, and
    /// before the next page of its entry, which may be a piece of an earlier split of it. The
    /// entry's last page places its pieces beside it, so a chain of pending pages, each the last
    /// piece of the one before, keeps positions of one length.
    fn piece(&self, scope: &Key, position: &str, index: usize) -> String {
        let after = (scope.clone(), Box::<str>::from(position));
        let following = self
            .entries
            .range((Bound::Excluded(after), Bound::Unbounded))
            .next()
            .filter(|((entry, _), _)| entry == scope)
            .map(|((_, following), _)| &**following);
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
        let next = following.and_then(|following| following.strip_prefix(position));
        let zeros = next.map_or_default(|rest| {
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
        let (held, keys, pending) = session.store.read(|store| {
            let remote = store.remote();
            let fields = store.fields();
            let mut pending = BTreeSet::new();
            for follow in fields.followed()? {
                let place = (follow.table, follow.row, follow.field);
                if fields.pending(&place)? {
                    pending.extend(fields.disclosers(&place.0, &place.1)?);
                }
            }
            Ok((
                remote.held().list()?,
                remote.subscription().list()?,
                pending,
            ))
        })?;
        for mut page in held {
            let Some(page_id) = Self::page_id(&page.subscription) else {
                continue;
            };
            // docs/spec/sync/pages.yaml, Held
            // A record names its entry by the key the lane wrote it with; one naming no key the
            // lane can spell belongs to no entry.
            let Some(scope) = Key::decode(&page.scope) else {
                self.superseded.push(page.subscription);
                continue;
            };
            let page_id = Arc::<str>::from(page_id);
            let subscribed = self.subscribed.contains(&scope);
            let lingers = pending.contains(&page.subscription) && (page.closing || !subscribed);
            let gone = if page.closing {
                !lingers
            } else {
                !self.standings.contains_key(&scope) && subscribed
            };
            if gone {
                self.superseded.push(page.subscription);
                continue;
            }
            self.land(&page_id, true);
            if lingers {
                if page.closing {
                    self.dropping.insert(Arc::clone(&page_id));
                }
                self.linger(&page_id);
            }
            if lingers || subscribed {
                page.prints = Self::stored_prints(session, &page_id)?;
            } else {
                self.unprinted.insert(Arc::clone(&page_id));
            }
            let mut page = HeldPage::stored(page, scope);
            page.landed = true;
            self.hold(page_id, page);
        }
        let superseded = self
            .superseded
            .iter()
            .map(String::as_str)
            .collect::<BTreeSet<_>>();
        let mut orphaned = Vec::new();
        for key in keys {
            if superseded.contains(key.as_str()) {
                continue;
            }
            match Self::page_id(&key) {
                Some(page_id) if self.pages.contains_key(page_id) => {}
                // A page whose record was superseded keeps its rows until every scope entry holds
                // a page again, as it would have had the store not closed.
                Some(_) => orphaned.push(key),
                None => drop(pulls.writes.stage_last(Self::delete(key))),
            }
        }
        self.superseded.extend(orphaned);
        self.supersede(pulls);
        if !self.superseded.is_empty() {
            self.owed = true;
        }
        self.restored = true;
        Ok(())
    }

    /// Reads again whole a page whose rows the store may not hold as its answers say
    /// (docs/spec/queries/watches.yaml, `StoreRefused`).
    pub(crate) fn discard(
        &mut self,
        session: &mut Session,
        pulls: &mut PullLane,
        page_id: &str,
    ) -> RemoteResult<()> {
        let page_id = self.page_key(page_id);
        let unit = self.discarded(pulls, &page_id);
        self.stage(session, pulls, &mut unit.into_iter(), None)
    }

    /// docs/spec/queries/watches.yaml, `StoreRefused`
    fn discarded(&mut self, pulls: &mut PullLane, page_id: &Arc<str>) -> Option<Stash> {
        let held = self.pages.get(page_id)?;
        let scope = held.scope.clone();
        if self.entry_pages(&scope).nth(1).is_none() {
            self.forget(page_id);
            self.release(pulls, Self::key(page_id));
            // A take opens nothing: only a reconcile opens the entry.
            self.reopen(scope);
            return None;
        }
        let mut held = held.asked();
        held.prints = Arc::from([]);
        held.answer(None);
        self.hold(Arc::clone(page_id), held);
        Some(Stash {
            page_id: page_id.to_string(),
            scope,
            page: Self::empty(None),
            kept: true,
            part: Answered::Part(None),
        })
    }

    /// docs/spec/queries/watches.yaml, `StoreRefused`: `at` is the refused page's place in the
    /// write staged as `generation`.
    pub(crate) fn refuse(
        &mut self,
        session: &mut Session,
        pulls: &mut PullLane,
        (pages, at, generation): (&[&str], usize, u64),
        error: &RemoteError,
    ) -> RemoteResult<()> {
        let mut unit = Vec::with_capacity(pages.len());
        for (place, page_id) in pages.iter().enumerate() {
            let page_id = self.page_key(page_id);
            self.lapse(&page_id);
            if place == at {
                unit.extend(self.refused_page(pulls, &page_id, error));
            } else if self.respanned(&page_id) {
                unit.extend(self.discarded(pulls, &page_id));
            } else {
                self.untaken(&page_id, generation);
            }
        }
        self.stage(session, pulls, &mut unit.into_iter(), None)
    }

    /// Whether `page_id`'s queued answer opened it or gave it another span.
    fn respanned(&self, page_id: &str) -> bool {
        self.pages.get(page_id).is_some_and(|page| {
            page.stage
                .before()
                .is_none_or(|before| before.seam != page.seam)
        })
    }

    fn refused_page(
        &mut self,
        pulls: &mut PullLane,
        page_id: &Arc<str>,
        error: &RemoteError,
    ) -> Option<Stash> {
        let held = self.pages.get(page_id)?;
        let scope = held.scope.clone();
        if !self.refusing.contains_key(page_id)
            && self
                .rereading
                .insert((scope.clone(), String::from(&*held.position)))
        {
            return self.discarded(pulls, page_id);
        }
        self.refusing
            .entry(Arc::clone(page_id))
            .or_insert_with(|| (held.printed(), held.part.as_deref().map(str::to_owned)));
        let mut held = held.asked();
        if self.mark(&scope, Mark::Failed, true) {
            self.refusals
                .insert(scope.clone(), Some(error.cause().into()));
        }
        let nothing = Self::nothing();
        held.prints = Arc::from([]);
        held.answer(Some(&nothing));
        self.hold(Arc::clone(page_id), held);
        Some(Stash {
            page_id: page_id.to_string(),
            scope,
            page: Self::empty(None),
            kept: true,
            part: Answered::Part(Some(nothing)),
        })
    }

    /// Holds `scope`'s entry back on a refused open (docs/spec/sync/pages.yaml, Withheld): its
    /// refusal reported once, and nothing asked for it again until the session connects again,
    /// never on a clock.
    fn withhold(&mut self, scope: Key, why: Refused) {
        if self.mark(&scope, Mark::Withheld, true) {
            self.refusals.insert(scope, Some(why));
        }
    }

    /// Lets go of the entry's first refusals: a page opened again at their positions is another.
    fn unreread(&mut self, entry: &Key) {
        let reread = self
            .rereading
            .range((entry.clone(), String::new())..)
            .take_while(|(held, _)| held == entry)
            .cloned()
            .collect::<Vec<_>>();
        for page in reread {
            self.rereading.remove(&page);
        }
    }

    /// Opens an entry that may open and holds no page again on the turn's pass.
    fn reopen(&mut self, scope: Key) {
        if self
            .standings
            .get(&scope)
            .is_some_and(|standing| standing.opens())
            && self.entry_pages(&scope).next().is_none()
        {
            self.opening.insert(scope);
            self.reopening = true;
        }
    }

    /// The write staged as `generation` landed `page_id`; `stood` when a tail it filed waits.
    pub(crate) fn landed(
        &mut self,
        page_id: &Arc<str>,
        read_at: Option<Timestamp>,
        generation: u64,
        stood: bool,
    ) {
        let Some(page) = self.pages.get_mut(page_id) else {
            return;
        };
        let newest = page.stage.end(generation).is_some();
        let retail = newest && std::mem::take(&mut page.retail);
        self.stood(page_id, read_at);
        if newest {
            self.tailed(page_id, retail, stood);
        }
    }

    /// docs/spec/queries/watches.yaml, Rewritten
    pub(crate) fn rewritten(&mut self, page_id: &str) {
        let scope = self.pages.get(page_id).map(|page| page.scope.clone());
        if let Some(scope) = scope {
            self.stood.insert(scope);
        }
    }

    /// `page_id` holds what its watch answered at `read_at`: the page has landed, and has
    /// answered at that deployment time.
    fn stood(&mut self, page_id: &str, read_at: Option<Timestamp>) {
        let Some(page) = self.pages.get(page_id) else {
            return;
        };
        let entry = page.scope.clone();
        let scope = page.primary().then(|| page.scope.clone());
        let answered = page.stage.answered();
        if let Some(at) = read_at.filter(|_| !self.dormant.contains(page_id)) {
            self.answered_at(page_id, at);
        }
        // A refused page's cleared part landing is not its rows landing.
        if !self.refusing.contains_key(page_id) {
            if answered && let Some(page) = self.pages.get(page_id) {
                self.rereading
                    .remove(&(entry.clone(), String::from(&*page.position)));
            }
            if self.failed(&entry)
                && !self
                    .entry_pages(&entry)
                    .any(|(_, page_id)| self.refusing.contains_key(page_id))
            {
                self.mark(&entry, Mark::Failed, false);
            }
        }
        self.land(page_id, true);
        if let Some(scope) = scope {
            self.mark(&scope, Mark::Landed, true);
        }
    }

    /// `page_id` answered at the deployment time `at`.
    fn answered_at(&mut self, page_id: &str, at: Timestamp) {
        self.move_currency(page_id, &|currency| currency.read_at(at));
    }

    /// Moves `page_id`'s currency by `step`.
    fn move_currency(&mut self, page_id: &str, step: &dyn Fn(Currency) -> Currency) {
        let Some(page) = self.pages.get_mut(page_id) else {
            return;
        };
        let before = page.currency;
        page.currency = step(before);
        let after = page.currency;
        let id = self.page_key(page_id);
        self.recount(&id, before, after);
    }

    /// A held page's currency moved from `before` to `after`.
    fn recount(&mut self, page_id: &Arc<str>, before: Currency, after: Currency) {
        if before == after {
            return;
        }
        if let Currency::Behind(at) = before {
            self.answered_order.remove(&(at, Arc::clone(page_id)));
        }
        if let Currency::Behind(at) = after {
            self.answered_order.insert((at, Arc::clone(page_id)));
        }
        match (before.read(), after.read()) {
            (None, Some(_)) => self.answered += 1,
            (Some(_), None) => self.answered -= 1,
            (None, None) | (Some(_), Some(_)) => {}
        }
    }

    /// docs/spec/sync/pages.yaml, Untaken
    pub(crate) fn untaken(&mut self, page_id: &Arc<str>, generation: u64) {
        let Some(before) = self
            .pages
            .get_mut(page_id)
            .and_then(|page| page.stage.end(generation))
        else {
            return;
        };
        match before.into_before() {
            Some(before) => {
                self.hold(Arc::clone(page_id), *before);
                self.untake(page_id);
            }
            None => {
                if let Some(held) = self.forget(page_id) {
                    self.reopen(held.scope);
                }
            }
        }
    }

    fn untake(&mut self, page_id: &Arc<str>) {
        self.lapse(page_id);
        if self.pages.contains_key(page_id) {
            self.backlog.push_back(Arc::clone(page_id));
        }
    }

    /// Scope entries still waiting on their first page, and those held back.
    #[must_use]
    pub(crate) fn pending(&self) -> (usize, usize) {
        (self.waiting, self.refused)
    }

    /// The lane's work the deployment has yet to see through: a page request on the wire, each
    /// page to re-run, queued or held by the pass, each page its unanswered watch names stale,
    /// and, until the results reach the newest push's commit, the transition after it, as Convex's
    /// client counts a mutation in flight until a transition reaches its commit. A scope entry
    /// with no page, or with a page the deployment has not answered, counts in `pending`.
    #[must_use]
    pub(crate) fn owing(&self, session: &Session) -> usize {
        usize::from(self.asking.is_some())
            + self.ahead.len()
            + self.backlog.len()
            + self.pass.owed()
            + self.owed_reset.len()
            + self.stale.len()
            + usize::from(self.pushed > Some(session.base.version().ts))
    }

    /// Whether a watch or a refused open holds a result, or a page waits on a re-run, that this
    /// lane has not taken up.
    #[must_use]
    pub(crate) fn unobserved(&self, session: &Session) -> bool {
        let results = session.base.latest_results();
        !self.backlog.is_empty()
            || results
                .since(self.seen)
                .any(|query| Self::queried(&self.watching, query).next().is_some())
            || !self.fenced.is_empty()
            || self.failing.values().any(|failing| {
                results
                    .stamp(&failing.subscriber)
                    .is_some_and(|stamp| stamp != failing.stamp)
            })
            || self.untaken.iter().any(|page_id| {
                self.watches.get(&**page_id).is_some_and(|watch| {
                    results
                        .stamp(&watch.subscriber_id)
                        .is_some_and(|latest| NonZeroU64::new(latest) != watch.taken)
                })
            })
    }

    pub(crate) fn clear(&mut self, session: &mut Session) {
        for watch in std::mem::take(&mut self.watches).into_values() {
            session.base.unsubscribe(watch.subscriber_id);
        }
        self.handing.clear();
        self.refollow.clear();
        self.stale.clear();
        for failing in std::mem::take(&mut self.failing).into_values() {
            session.base.unsubscribe(failing.subscriber);
        }
        let current = self
            .pages
            .iter()
            .filter(|(_, held)| held.currency.current())
            .map(|(page_id, _)| Arc::clone(page_id))
            .collect::<Vec<_>>();
        for page_id in current {
            self.move_currency(&page_id, &Currency::unapplied);
        }
        let valid = self.valid.map_or(i64::MIN, i64::from);
        if self.lived > 0 {
            for held in self.pages.values_mut().filter(|held| held.lived) {
                held.lived = false;
                self.parted.push((
                    (held.result_key().to_owned(), String::from(&*held.position)),
                    valid,
                ));
            }
            self.lived = 0;
        }
        self.stalled.clear();
        self.entering.clear();
        self.watching.clear();
        self.opened.clear();
        self.rereads.clear();
        self.reprinted.clear();
        self.printed.clear();
        self.unheld.clear();
        self.untaken.clear();
        self.fenced.clear();
        self.refusing.clear();
        self.backlog.clear();
        self.unwatched.clear();
        for (page_id, page) in &self.pages {
            if self.dormant.contains(page_id) {
                continue;
            }
            if page.stage.answered() {
                self.unwatched.insert(Arc::clone(page_id));
            } else {
                self.backlog.push_back(Arc::clone(page_id));
            }
        }
        self.pushed = None;
    }

    /// Whether the request on the wire re-runs `page_id`, which a socket opened again answers.
    fn asks(&self, page_id: &str) -> bool {
        matches!(
            &self.asking,
            Some(Ask { then: Then::Rerun { page_id: asked, .. }, .. }) if **asked == *page_id
        )
    }

    /// The session connected again, which runs every query again as Convex's client does: each
    /// page the store refused is read whole once more.
    pub(crate) fn reconnected(&mut self, scope: &Scope) {
        self.said.clear();
        for page_id in std::mem::take(&mut self.refusing).into_keys() {
            self.backlog.push_back(page_id);
        }
        let mut rekeying = self
            .pages
            .iter()
            .filter(|(page_id, page)| {
                scope
                    .get(&page.scope)
                    .is_some_and(|entry| &*entry.result_cache_key != page.result_key())
                    && !self.asks(page_id)
            })
            .map(|(page_id, page)| {
                (
                    page.scope.clone(),
                    String::from(&*page.position),
                    Arc::clone(page_id),
                )
            })
            .collect::<Vec<_>>();
        rekeying.sort();
        for (_, _, page_id) in rekeying {
            self.backlog.push_back(page_id);
        }
        // Both marks refuse and wait on nothing, so the counts stand.
        for (key, standing) in &mut self.standings {
            if standing.back == Some(Mark::Withheld) && !self.failing.contains_key(key) {
                standing.back = Some(Mark::Reasked);
                self.opening.insert(key.clone());
                self.reopening = true;
                self.owed = true;
            }
        }
    }

    /// The deployment time every held page has answered at or after, or `None` while one has not
    /// answered since it was opened or restored: `latest` when
    /// no page is held, or when every held page's watch has its latest answer taken up
    /// (docs/spec/sync/pages.yaml, Applied).
    #[must_use]
    pub(crate) fn answered_through(&self, latest: Timestamp) -> Option<Timestamp> {
        if self.pages.is_empty() {
            return Some(latest);
        }
        if self.answered + self.dormant.len() != self.pages.len() {
            return None;
        }
        Some(
            self.answered_order
                .first()
                .map_or(latest, |(at, _)| (*at).min(latest)),
        )
    }

    /// Whether the scope was ever written.
    pub(crate) const fn scoped(&self) -> bool {
        self.scoped
    }

    /// Whether every page the scope holds has landed the latest answer the deployment gave it,
    /// with nothing opening, pending or to be read again (docs/spec/sync/pages.yaml, Quiet).
    #[must_use]
    pub(crate) fn quiet(&self, session: &Session) -> bool {
        self.idle()
            && self.ahead.is_empty()
            && !self.owed
            && self.scoped
            && self.waiting == 0
            && self.opening.is_empty()
            && self.orphans.is_empty()
            && self.pendings.is_empty()
            && !self.reopening
            && self.repinning.is_empty()
            && self.landed == self.pages.len()
            && !self.unobserved(session)
    }

    /// docs/spec/sync/pages.yaml, Swap: an entry whose first page is read ahead of the pass is not
    /// among those opening.
    fn settle(&mut self, pulls: &mut PullLane) {
        self.supersede(pulls);
        if self.superseded.is_empty() || !self.opening.is_empty() || !self.ahead.is_empty() {
            return;
        }
        for key in std::mem::take(&mut self.superseded) {
            // A page the deployment answered again under the id it held before is held anew: its
            // store subscription is the new page's.
            if Self::page_id(&key).is_some_and(|page_id| self.pages.contains_key(page_id)) {
                continue;
            }
            self.release(pulls, key);
        }
    }

    /// Whether the lane holds nothing on the wire and no pass under way.
    #[must_use]
    fn idle(&self) -> bool {
        self.asking.is_none() && matches!(self.pass, Pass::Idle)
    }

    /// Asks for a reconcile: the held pages brought in line with the scope. One under way, or a
    /// request on the wire, defers it to the pass's end.
    pub(crate) fn sync(
        &mut self,
        session: &mut Session,
        pulls: &mut PullLane,
        paused: bool,
    ) -> RemoteResult<RemoteTick> {
        self.owed = true;
        self.drive(session, pulls, paused)
    }

    /// Takes up the next batch the watches answered, one at a time: a page is re-run only once
    /// every page write the lane staged has landed, so no answer is ever written over one still
    /// queued.
    pub(crate) fn advance(
        &mut self,
        session: &mut Session,
        pulls: &mut PullLane,
        paused: bool,
    ) -> RemoteResult<RemoteTick> {
        if self.idle() && !self.owed {
            self.pass = Pass::Advance(None);
        }
        self.drive(session, pulls, paused)
    }

    /// Runs the lane's pass until a page request goes on the wire or the pass ends, the entries
    /// whose page an application waits on opened beside it
    /// (docs/spec/sync/auth/switch.yaml, Paused).
    fn drive(
        &mut self,
        session: &mut Session,
        pulls: &mut PullLane,
        paused: bool,
    ) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        if !paused {
            self.recover(session, pulls, &mut tick)?;
        }
        loop {
            // A pass owed begins first: it takes up the store the opens go under.
            if !(matches!(self.pass, Pass::Idle) && self.owed) {
                self.front(session, pulls)?;
            }
            if self.asking.is_some() || self.owning > 0 {
                break;
            }
            match std::mem::replace(&mut self.pass, Pass::Idle) {
                Pass::Idle => {
                    if !std::mem::take(&mut self.owed) {
                        break;
                    }
                    self.restore(session, pulls)?;
                    self.repin(pulls);
                    self.supersede(pulls);
                    self.reopening = false;
                    self.pass = Pass::Reconcile(Stage::Begin);
                }
                Pass::Reconcile(stage) => {
                    if !self.reconcile(session, pulls, &mut tick, stage, paused)? {
                        break;
                    }
                }
                Pass::Advance(work) => {
                    let work = if let Some(work) = work {
                        work
                    } else if paused {
                        self.advanced(session)?;
                        continue;
                    } else if let Some(work) = self.take(session, pulls, &mut tick)? {
                        work
                    } else {
                        self.advanced(session)?;
                        continue;
                    };
                    if let Some(work) = self.work(session, work)? {
                        self.pass = Pass::Advance(Some(work));
                    } else {
                        self.advanced(session)?;
                    }
                }
            }
        }
        tick.refusals(self.reported(pulls));
        Ok(tick)
    }

    /// A take outside a reconcile ended: history that went stale opens the scope's pages again, and
    /// every page its re-runs held is watched, as a reconcile's are
    /// (docs/spec/sync/pages.yaml, Watch).
    fn advanced(&mut self, session: &mut Session) -> RemoteResult<()> {
        if self.reopening {
            self.owed = true;
        } else {
            self.watched(session)?;
        }
        Ok(())
    }

    /// One step of a reconcile: entries without a page open one, and the watches are taken up,
    /// until nothing reopened. Whether the pass goes on.
    fn reconcile(
        &mut self,
        session: &mut Session,
        pulls: &mut PullLane,
        tick: &mut RemoteTick,
        stage: Stage,
        paused: bool,
    ) -> RemoteResult<bool> {
        match stage {
            Stage::Begin => {
                self.begun = true;
                if self.pages.is_empty() && pulls.scope.is_empty() {
                    self.settle(pulls);
                    return Ok(true);
                }
                self.opens_all(session)?;
            }
            Stage::Open(mut opening) => {
                let opened = self.open_step(session, pulls, &mut opening)?;
                if !opened || paused {
                    self.pass = Pass::Reconcile(Stage::Open(opening));
                    return Ok(!opened);
                }
                match self.take(session, pulls, tick)? {
                    Some(work) => self.pass = Pass::Reconcile(Stage::Take(work)),
                    None => self.looped(session, pulls)?,
                }
            }
            Stage::Take(work) => match self.work(session, work)? {
                Some(work) => self.pass = Pass::Reconcile(Stage::Take(work)),
                None => self.looped(session, pulls)?,
            },
        }
        Ok(true)
    }

    /// A reconcile's take ended: one that reopened opens again, and one that did not ends with the
    /// scope's pages watched and the superseded ones released.
    fn looped(&mut self, session: &mut Session, pulls: &mut PullLane) -> RemoteResult<()> {
        if !std::mem::take(&mut self.reopening) {
            // Nothing on the deployment reaches a page but its watch, so every page this pass
            // opened or re-ran is watched before the pass settles.
            self.watched(session)?;
            self.settle(pulls);
            return Ok(());
        }
        self.opens_all(session)
    }

    /// Watches the pages held so far and opens every entry that holds none.
    fn opens_all(&mut self, session: &mut Session) -> RemoteResult<()> {
        self.watched(session)?;
        let ready = std::mem::take(&mut self.opening).into_iter().collect();
        self.pass = Pass::Reconcile(Stage::Open(Opener {
            ready,
            waiting: Vec::new(),
            late: None,
        }));
        Ok(())
    }

    /// One step of an open pass: each entry that holds no page opens one, a later page once the
    /// page it continues is held, so an entry waiting on a page is opened when holding that page
    /// wakes it. Once none is ready, a later page whose cursor still continues no held page opens
    /// alone from its cursor, unless a pending page of its query may yet hold the page it
    /// continues; one whose cursor names nothing it could start from stays orphaned, refused on
    /// its own query once. Whether the pass is done; it is not while an open is on the wire.
    fn open_step(
        &mut self,
        session: &mut Session,
        pulls: &mut PullLane,
        opening: &mut Opener,
    ) -> RemoteResult<bool> {
        if opening.late.is_none() {
            opening.ready.extend(self.unblocked.drain(..));
            let mut sent = false;
            while let Some(key) = opening.ready.pop_front() {
                if self.front.holds(&key) {
                    self.opening.insert(key);
                    continue;
                }
                let Some(subscription) = self.openable(pulls, &key) else {
                    continue;
                };
                let start = match self.start(&subscription) {
                    Start::Lone { wants, .. } => {
                        self.blocked.entry(wants).or_default().push(key);
                        continue;
                    }
                    Start::Orphan => {
                        opening.waiting.push(key);
                        continue;
                    }
                    start => start,
                };
                self.send(session, Self::begin(&key, &subscription, start), true)?;
                sent = true;
            }
            if sent {
                return Ok(false);
            }
            let mut waiting = std::mem::take(&mut opening.waiting);
            waiting.extend(std::mem::take(&mut self.blocked).into_values().flatten());
            opening.late = Some(waiting.into());
        }
        // re-anchors in place (docs/spec/queries/pagination.yaml, Provisional): holding it back
        // would cost a round trip for each page of a chain.
        let late = opening.late.get_or_insert_with(VecDeque::new);
        let mut sent = false;
        while let Some(key) = late.pop_front() {
            let Some(subscription) = self.openable(pulls, &key) else {
                continue;
            };
            if self.awaits(&subscription) {
                self.orphans.insert(key);
                continue;
            }
            match self.start(&subscription) {
                Start::Orphan => self.abandoned(session, pulls, &key)?,
                start => {
                    self.send(session, Self::begin(&key, &subscription, start), true)?;
                    sent = true;
                }
            }
        }
        Ok(!sent)
    }

    fn front(&mut self, session: &mut Session, pulls: &PullLane) -> RemoteResult<()> {
        if !self.front.waits() || !self.begun {
            return Ok(());
        }
        while let Some(key) = self.front.next() {
            let Some(subscription) = self.openable(pulls, &key) else {
                continue;
            };
            let start = match self.start(&subscription) {
                Start::Orphan => continue,
                Start::Lone { .. } if self.awaits(&subscription) => continue,
                start => start,
            };
            self.send(session, Self::begin(&key, &subscription, start), false)?;
        }
        Ok(())
    }

    fn send(
        &mut self,
        session: &mut Session,
        (held, open, pin): Opened,
        own: bool,
    ) -> RemoteResult<()> {
        self.pins.insert(held.scope.clone(), pin);
        self.asked.insert(held.scope.clone());
        self.owning += usize::from(own);
        self.fronts += 1;
        self.ask(
            session,
            &PageRequest::Open { open },
            Then::Open {
                open: Box::new(held),
                own,
            },
            Some(self.fronts),
        )
    }

    /// `key`'s first page, opened where `start` puts it: after the page it continues or past its
    /// boundary.
    fn begin(key: &Key, subscription: &Arc<RemoteSubscription>, start: Start) -> Opened {
        let pin = Self::pin(subscription);
        let (after, own_args, boundary) = match start {
            Start::First | Start::Orphan => (None, None, None),
            Start::After { seam, args } => (seam, Some(args), None),
            Start::Lone { args, boundary, .. } => (None, Some(args), boundary),
        };
        let held = HeldPage {
            query: Arc::clone(subscription),
            own_args: own_args.map(Box::new),
            scope: key.clone(),
            position: Box::default(),
            end: None,
            prints: Arc::from([]),
            part: None,
            owed: false,
            again: None,
            stage: Staged::Asked,
            retail: false,
            lived: false,
            followed: false,
            landed: false,
            currency: Currency::Unread,
            seam: None,
        };
        let open = Open {
            function: held.function().to_owned(),
            args: held.args().to_owned(),
            after,
            boundary,
            end: subscription.end.as_deref().cloned(),
        }
        .fields();
        (held, open, pin)
    }

    /// What the watches answered since the lane last looked: their answers are taken up at once,
    /// and the next page to re-run comes back as the work it needs.
    fn take(
        &mut self,
        session: &mut Session,
        pulls: &mut PullLane,
        tick: &mut RemoteTick,
    ) -> RemoteResult<Option<Work>> {
        // docs/spec/sync/pages.yaml, Untaken
        if pulls.writes.holds(PAGE_KEY) {
            return Ok(None);
        }
        self.sweep(session, pulls)?;
        let ((watched, results), fault) = self.watch_answers(session);
        for (page_id, error) in std::mem::take(&mut self.desynced) {
            tick.diagnostic(error.cause());
            self.refuse(session, pulls, (&[&page_id], 0, 0), &error)?;
        }
        if !watched.is_empty() {
            let applied = self.apply(session, pulls, watched, None);
            match applied {
                Ok(applied) => tick.merge(applied),
                Err(error) => {
                    self.untaken
                        .extend(results.into_iter().map(|(page_id, ..)| page_id));
                    return Err(error);
                }
            }
            self.took(results);
            return fault.map_or(Ok(None), Err);
        }
        if let Some(fault) = fault {
            return Err(fault);
        }
        self.behind &= !self.reaches(session);
        let mut rerun = None;
        while let Some(page_id) = (rerun.is_none() && !self.behind)
            .then(|| self.backlog.pop_front())
            .flatten()
        {
            if self.pages.contains_key(&page_id) && !self.dormant.contains(&page_id) {
                rerun = Some(page_id);
                break;
            }
        }
        Ok(Some(Work { rerun }))
    }

    /// Puts a take's re-run on the wire. The work left, or nothing once it is done.
    fn work(&mut self, session: &mut Session, mut work: Work) -> RemoteResult<Option<Work>> {
        let Some(page_id) = work.rerun.take() else {
            return Ok(None);
        };
        let Some((Some(Value::Object(span)), known, prints)) = self
            .pages
            .get(&page_id)
            .map(|held| (held.seam.clone(), held.printed(), Arc::clone(&held.prints)))
        else {
            return Err(RemoteError::protocol("a re-run page names no span"));
        };
        let scoped = Self::projected(session, &prints)?;
        let request = PageRequest::Rerun {
            span,
            known,
            scoped,
        };
        self.request(session, &request, Then::Rerun { page_id })?;
        Ok(Some(work))
    }

    /// Puts `request` on the wire as the lane's own request, its answer continuing `then`.
    fn request(
        &mut self,
        session: &mut Session,
        request: &PageRequest,
        then: Then,
    ) -> RemoteResult<()> {
        self.ask(session, request, then, None)
    }

    fn ask(
        &mut self,
        session: &mut Session,
        request: &PageRequest,
        then: Then,
        front: Option<u64>,
    ) -> RemoteResult<()> {
        let args = request.args();
        let waiter = Self::waiter(front);
        session.said()?;
        let path = protocol::pull_function()?.into_udf_path();
        let args = SyncClient::serialize(args);
        let subscriber = if let Then::Open { open, .. } = &then {
            let subscriber = session.read_args(waiter, path, args)?;
            self.opened.insert(
                subscriber.query(),
                (open.function().to_owned(), open.result_key().to_owned()),
            );
            subscriber
        } else {
            session.query_args(waiter, path, args)?
        };
        if let Then::Rerun { page_id } = &then {
            self.rereads.insert(subscriber.query(), Arc::clone(page_id));
        }
        let subscriber = Some(subscriber);
        self.slot(front, Ask { then, subscriber });
        Ok(())
    }

    const fn waiter(front: Option<u64>) -> Waiter {
        match front {
            Some(open) => Waiter::Open { open },
            None => Waiter::Page,
        }
    }

    fn unslot(&mut self, front: Option<u64>) -> Option<Ask> {
        match front {
            Some(open) => self.ahead.remove(&open),
            None => self.asking.take(),
        }
    }

    fn slot(&mut self, front: Option<u64>, asking: Ask) {
        match front {
            Some(open) => {
                self.ahead.insert(open, asking);
            }
            None => self.asking = Some(asking),
        }
    }

    /// Whether a page request on the wire opens `key`.
    fn opens(&self, key: &Key) -> bool {
        self.asked.contains(key)
    }

    pub(crate) fn asks_open(&self, open: u64) -> bool {
        self.ahead.contains_key(&open)
    }

    pub(crate) fn answered(
        &mut self,
        session: &mut Session,
        pulls: &mut PullLane,
        result: FunctionResult,
        front: Option<u64>,
    ) -> RemoteResult<RemoteTick> {
        let Some(Ask { then, subscriber }) = self.unslot(front) else {
            session.ops.stale = session.ops.stale.saturating_add(1);
            return Ok(RemoteTick::default());
        };
        self.unask(&then);
        let subscriber = subscriber.filter(|_| matches!(then, Then::Open { .. }));
        let value = match result {
            FunctionResult::Value(value) => value,
            result => {
                let standing = subscriber.map(|subscriber| {
                    let stamp = session.base.latest_results().stamp(&subscriber);
                    (subscriber, stamp.unwrap_or_default())
                });
                return self.read_refused(session, pulls, &result, then, standing);
            }
        };
        let tick = self.read(session, pulls, then, value.shared());
        if let Some(subscriber) = subscriber {
            self.stand(session, subscriber)?;
        }
        tick
    }

    /// An interactive open is watched and settled by the pass it owes.
    fn unask(&mut self, then: &Then) {
        let mut interactive = false;
        if let Then::Open { open, own } = then {
            self.asked.remove(&open.scope);
            self.owning -= usize::from(*own);
            interactive = !*own;
        }
        if interactive || !self.repinning.is_empty() {
            self.owed = true;
        }
    }

    /// docs/spec/sync/pages.yaml, Watch; docs/spec/fields/feeds.yaml, Tail
    fn stand(&mut self, session: &mut Session, subscriber: SubscriberId) -> RemoteResult<()> {
        let stamp = session.base.latest_results().stamp(&subscriber);
        for page_id in std::mem::take(&mut self.standing) {
            let page_id = self.page_key(&page_id);
            let (Some(stamp), Some(page)) = (stamp, self.pages.get(&page_id)) else {
                continue;
            };
            if !self.unwatched.contains(&page_id) || !matches!(page.seam, Some(Value::Object(_))) {
                continue;
            }
            if !self
                .tails
                .follows(session, &page_id, &page.prints)?
                .is_empty()
            {
                continue;
            }
            let Some(subscriber_id) = session.base.share(subscriber) else {
                continue;
            };
            let watch = Box::new(PageWatch {
                subscriber_id,
                open: true,
                span: PageWatch::span(page, None),
                prints: Arc::clone(&page.prints),
                taken: NonZeroU64::new(stamp),
                printed: None,
                first: First::Taken,
            });
            self.unwatched.remove(&page_id);
            self.printed.remove(&page_id);
            self.watching
                .insert((subscriber_id.query(), Arc::clone(&page_id)));
            self.watches.insert(Arc::clone(&page_id), watch);
            self.applied(&page_id);
        }
        session.base.unsubscribe(subscriber);
        Ok(())
    }

    /// docs/spec/sync/replication.yaml, Answers; docs/spec/sync/pages.yaml, Subscribed
    pub(crate) fn read_failed(
        &mut self,
        session: &mut Session,
        pulls: &mut PullLane,
        result: &FunctionResult,
        front: Option<u64>,
        standing: (SubscriberId, u64),
    ) -> RemoteResult<RemoteTick> {
        let Some(Ask { then, .. }) = self.unslot(front) else {
            session.ops.stale = session.ops.stale.saturating_add(1);
            self.unstand(session, Some(standing));
            return Ok(RemoteTick::default());
        };
        self.unask(&then);
        self.read_refused(session, pulls, result, then, Some(standing))
    }

    fn read_refused(
        &mut self,
        session: &mut Session,
        pulls: &mut PullLane,
        result: &FunctionResult,
        then: Then,
        standing: Option<(SubscriberId, u64)>,
    ) -> RemoteResult<RemoteTick> {
        if let Some(error) = contract_failure(storage::WIRE_ENDPOINT_PULL, result) {
            return Err(error);
        }
        let tick = RemoteTick::default();
        let (refused, code, refusal, data) = failure_parts(result);
        match then {
            Then::Rerun { page_id } => {
                self.unstand(session, standing);
                let answer = PageAnswer::Refused {
                    page_id: page_id.to_string(),
                    refused,
                    code,
                    refusal,
                    data,
                    seam: None,
                };
                return self.rerun(session, pulls, &page_id, vec![answer]);
            }
            Then::Open { open, .. } => {
                let why = Refused::answered(&refused, (code, refusal, data), session.results_ts);
                self.withhold(open.scope.clone(), why.clone());
                self.said.insert(open.scope.clone(), why);
                if let Some((subscriber, stamp)) = standing {
                    self.failing.insert(
                        open.scope.clone(),
                        Lapse {
                            subscriber,
                            stamp,
                            held: *open,
                        },
                    );
                }
            }
        }
        Ok(tick)
    }

    fn unstand(&mut self, session: &mut Session, standing: Option<(SubscriberId, u64)>) {
        if let Some((subscriber, _)) = standing {
            self.released(subscriber.query());
            session.base.unsubscribe(subscriber);
        }
    }

    /// docs/spec/sync/pages.yaml, Subscribed
    fn recover(
        &mut self,
        session: &mut Session,
        pulls: &mut PullLane,
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        if self.failing.is_empty() {
            return Ok(());
        }
        let reaches = self.reaches(session);
        let scopes = self.failing.keys().cloned().collect::<Vec<_>>();
        for scope in scopes {
            if !self.standings.contains_key(&scope) {
                let dropped = self.failing.remove(&scope);
                self.unstand(session, dropped.map(|failing| (failing.subscriber, 0)));
                continue;
            }
            let Some(failing) = self.failing.get_mut(&scope) else {
                continue;
            };
            let results = session.base.latest_results();
            let Some(stamp) = results
                .stamp(&failing.subscriber)
                .filter(|stamp| *stamp != failing.stamp)
            else {
                continue;
            };
            match results.get(&failing.subscriber) {
                Some(FunctionResult::Value(_)) if !reaches => {}
                Some(FunctionResult::Value(_)) => {
                    let Some(Lapse {
                        subscriber, held, ..
                    }) = self.failing.remove(&scope)
                    else {
                        continue;
                    };
                    self.mark(&scope, Mark::Withheld, false);
                    self.released(subscriber.query());
                    self.owed = true;
                    if let Some(FunctionResult::Value(value)) = session.base.lift(subscriber) {
                        let then = Then::Open {
                            open: Box::new(held),
                            own: false,
                        };
                        tick.merge(self.read(session, pulls, then, value.shared())?);
                    }
                    self.stand(session, subscriber)?;
                }
                Some(result) => {
                    if let Some(error) = contract_failure(storage::WIRE_ENDPOINT_PULL, result) {
                        return Err(error);
                    }
                    failing.stamp = stamp;
                    let (refused, code, refusal, data) = failure_parts(result);
                    let why =
                        Refused::answered(&refused, (code, refusal, data), session.results_ts);
                    self.report_refused(scope, why);
                }
                None => {}
            }
        }
        Ok(())
    }

    /// Takes up what an open or a re-run read, as of the newest transition, which nothing has
    /// moved since: each page it answered lands under an id the device mints, a re-run's first
    /// under the page's own (docs/spec/sync/pages.yaml, Stateless).
    fn read(
        &mut self,
        session: &mut Session,
        pulls: &mut PullLane,
        then: Then,
        read: &::value::Shared,
    ) -> RemoteResult<RemoteTick> {
        let snapshot = session.results_ts;
        let read = PageRead::decode(read)?;
        let first = match &then {
            // docs/spec/queries/watches.yaml, Behind
            Then::Rerun { page_id } if !self.reaches(session) => {
                self.behind = true;
                if self
                    .pages
                    .get(&**page_id)
                    .is_some_and(|page| !page.stage.answered())
                {
                    self.backlog.push_front(Arc::clone(page_id));
                } else {
                    self.backlog.push_back(Arc::clone(page_id));
                }
                return Ok(RemoteTick::default());
            }
            Then::Rerun { page_id } => Some(page_id.to_string()),
            Then::Open { .. } => None,
        };
        let entropy = &mut session.entropy;
        let mut first = first;
        let answers = read
            .stage(&mut || {
                first
                    .take()
                    .unwrap_or_else(|| value::Hex::encode(&entropy.read()[..16]))
            })?
            .into_iter()
            .map(|answer| answer.at(snapshot))
            .collect::<Vec<_>>();
        match then {
            Then::Open { open, .. } => {
                let owned = self.opened(*open, answers, snapshot);
                self.standing = owned
                    .iter()
                    .map(|(answer, _)| Arc::from(answer.page_id()))
                    .collect();
                self.apply(session, pulls, owned, None)
            }
            Then::Rerun { page_id } => self.rerun(session, pulls, &page_id, answers),
        }
    }

    fn opened(
        &mut self,
        held: HeldPage,
        answers: Vec<PageAnswer>,
        at: Option<Timestamp>,
    ) -> Vec<(PageAnswer, HeldPage)> {
        if let Some(PageAnswer::Withheld {
            refused,
            code,
            refusal,
        }) = answers.first()
        {
            let why = Refused::answered(refused, (Some(code.clone()), refusal.clone(), None), at);
            self.withhold(held.scope, why);
            return Vec::new();
        }
        if !self.standings.contains_key(&held.scope) {
            return Vec::new();
        }
        let mut owned = Vec::with_capacity(answers.len());
        for (index, answer) in answers.into_iter().enumerate() {
            let position = if index == 0 {
                Box::default()
            } else {
                self.piece(&held.scope, "", index).into_boxed_str()
            };
            owned.push((
                answer,
                HeldPage {
                    position,
                    ..held.clone()
                },
            ));
        }
        owned
    }

    /// Takes up a re-run's answers: the page re-run, and each piece its split left, positioned
    /// after it.
    fn rerun(
        &mut self,
        session: &mut Session,
        pulls: &mut PullLane,
        page_id: &str,
        answers: Vec<PageAnswer>,
    ) -> RemoteResult<RemoteTick> {
        let mut held = self.pages.get(page_id).map(|page| page.asked());
        if let Some(page) = &mut held
            && let Some(entry) = pulls.scope.get(&page.scope)
        {
            page.rekey(entry);
        }
        let parent = held
            .as_ref()
            .map_or_else(String::new, |page| String::from(&*page.position));
        let mut pieces = 0;
        let mut owned = Vec::with_capacity(answers.len());
        let mut answers = answers.into_iter().peekable();
        while let Some(answer) = answers.next() {
            if answer.page_id() != page_id
                && let Some(page) = &mut held
            {
                pieces += 1;
                page.position = self.piece(&page.scope, &parent, pieces).into_boxed_str();
            }
            let more = answers.peek().is_some_and(|next| next.page_id() != page_id);
            let Some(page) = (if more { held.clone() } else { held.take() }) else {
                return Ok(RemoteTick::default());
            };
            // docs/spec/sync/pages.yaml, Held
            if answer.page_id() != page_id && !self.standings.contains_key(&page.scope) {
                continue;
            }
            if answer.page_id() != page_id && self.lingering.contains_key(page_id) {
                let piece = Arc::<str>::from(answer.page_id());
                if self.dropping.contains(page_id) {
                    self.dropping.insert(Arc::clone(&piece));
                }
                self.linger(&piece);
            }
            owned.push((answer, page));
        }
        self.apply(session, pulls, owned, Some(page_id))
    }

    /// The retained results of the entries whose first page landed since last reported.
    pub(crate) fn landings(&mut self, scope: &Scope) -> Vec<String> {
        std::mem::take(&mut self.stood)
            .into_iter()
            .filter(|key| {
                self.standings
                    .get(key)
                    .is_some_and(|standing| standing.landed)
            })
            .filter_map(|key| Some(scope.get(&key)?.result_cache_key.clone().into_string()))
            .collect()
    }

    /// The refusals begun or ended since last reported, by the retained result their query answers.
    fn reported(&mut self, pulls: &PullLane) -> Vec<QueryRefusal> {
        std::mem::take(&mut self.refusals)
            .into_iter()
            .filter_map(|(key, why)| {
                let result_cache_key = pulls
                    .scope
                    .get(&key)?
                    .result_cache_key
                    .clone()
                    .into_string();
                Some(match why {
                    None => QueryRefusal {
                        result_cache_key,
                        message: None,
                        code: None,
                        refusal: None,
                        data: None,
                        at: None,
                    },
                    Some(Refused {
                        message,
                        code,
                        refusal,
                        data,
                        at,
                    }) => QueryRefusal {
                        result_cache_key,
                        message: Some(message),
                        code,
                        refusal,
                        data,
                        at: at.map(i64::from),
                    },
                })
            })
            .collect()
    }

    /// Opens again, pinned where the device now pins them, the pages of every entry whose pin
    /// moved from the one they were opened with and that do not already end there. Pages that
    /// end at the pin keep it in place: the deployment holds each page's end as the open tiled it,
    /// a done page's at the end of the range and any other's past its last row, which is where a
    /// first complete answer pins it. The pages it leaves stay in the store until the new ones
    /// are staged, so no row or field the reopened pages still hold leaves the device.
    fn repin(&mut self, pulls: &PullLane) {
        let mut opening = Vec::new();
        for key in std::mem::take(&mut self.repinning) {
            let Some(subscription) = pulls.scope.get(&key) else {
                continue;
            };
            let pages = self
                .entry_pages(&key)
                .map(|(_, page_id)| Arc::clone(page_id))
                .collect::<Vec<_>>();
            if pages.is_empty() {
                // docs/spec/queries/pagination.yaml, Repin
                if self.opens(&key) {
                    opening.push(key);
                }
                continue;
            }
            let wanted = Self::pin(subscription);
            let end = subscription.end.as_deref();
            let held = match self.pins.get(&key) {
                Some(pin) => *pin == wanted || (end.is_some() && self.ends_at(&key, end)),
                None => match end {
                    Some(_) => self.ends_at(&key, end),
                    None => self.done(&key),
                },
            };
            if held {
                self.pins.insert(key, wanted);
                continue;
            }
            self.unreread(&key);
            for page_id in pages {
                self.forget(&page_id);
                self.superseding.push(Self::key(&page_id));
                self.superseded.push(Self::key(&page_id));
            }
        }
        self.repinning.extend(opening);
    }

    /// The pin `subscription` carries.
    fn pin(subscription: &RemoteSubscription) -> Pin {
        subscription.end.as_ref().map(|end| {
            let mut hash = value::Hasher::new(value::Domain::VALUE);
            hash.value(end);
            Box::new(hash.finish())
        })
    }

    /// Whether the entry's pages run to the end of the range, which a first page that pins
    /// nothing yet keeps: one a previous run left not done ended where that run's journal
    /// pinned it, so it opens again unpinned (docs/spec/queries/pagination.yaml, Reloaded).
    fn done(&self, key: &Key) -> bool {
        self.entry_pages(key)
            .filter_map(|(_, page_id)| self.pages.get(&**page_id))
            .last()
            .is_none_or(|last| last.end().is_none())
    }

    /// Whether the entry's pages end where `pin` puts its end: past the pin's row while not done,
    /// or at the end of the range once done. Any end holds for no pin.
    fn ends_at(&self, key: &Key, pin: Option<&Value>) -> bool {
        let Some(pin) = pin else {
            return true;
        };
        let Some(last) = self
            .entry_pages(key)
            .filter_map(|(_, page_id)| self.pages.get(&**page_id))
            .last()
        else {
            return false;
        };
        let boundary = pin.get("boundary");
        let sealed = boundary
            .and_then(|boundary| boundary.get("cursor"))
            .and_then(Value::as_str);
        let row = boundary
            .and_then(|boundary| boundary.get("rowId"))
            .and_then(Value::as_str);
        match (last.end(), sealed, row) {
            (None, None, None) => last.stage.answered(),
            (Some((cursor, _)), Some(pinned), _) => cursor == pinned,
            (Some((_, Some(row))), None, Some(pinned)) => row == pinned,
            _ => false,
        }
    }

    /// Watches each page held since and stops watching each page no longer held; whether any
    /// changed. It costs the pages that came and went, never every page held.
    fn watched(&mut self, session: &mut Session) -> RemoteResult<bool> {
        let mut changed = false;
        let mut replaced = BTreeMap::new();
        for page_id in std::mem::take(&mut self.unheld) {
            let rewatches = self.unwatched.contains(&page_id);
            let hands = rewatches && self.hands(&page_id);
            let unanswered = self.watches.get(&page_id).is_some_and(|watch| {
                session
                    .base
                    .latest_results()
                    .stamp(&watch.subscriber_id)
                    .is_none()
            });
            if unanswered && (hands || (rewatches && self.refollows(&page_id))) {
                if hands {
                    self.stale.insert(Arc::clone(&page_id));
                } else {
                    self.refollow.insert(Arc::clone(&page_id));
                }
                self.unwatched.remove(&page_id);
                continue;
            }
            if let Some(mut watch) = self.unwatch(session, &page_id) {
                let printed = if hands {
                    let printed = std::mem::take(&mut watch.printed);
                    self.handing
                        .insert(watch.subscriber_id.query(), (Arc::clone(&page_id), watch));
                    printed
                } else {
                    watch.printed
                };
                if self.unwatched.contains(&page_id) {
                    replaced.insert(Arc::clone(&page_id), printed);
                }
                changed = true;
            }
            if !replaced.contains_key(&page_id) {
                self.reprinted.remove(&page_id);
            }
        }
        if self.unwatched.is_empty() {
            return Ok(changed);
        }
        while let Some(page_id) = self.unwatched.pop_first() {
            let printed = replaced.remove(&page_id);
            self.watch(session, page_id, printed.is_some(), printed.flatten())?;
        }
        session.need()?;
        Ok(true)
    }

    fn taken(&mut self, page_id: &str, page: &mut pull::PullPage) -> bool {
        if let Some(units) = &page.roomed {
            self.roomed.push(units.clone());
        }
        let (tails, again) = self.tails.taken(std::mem::take(&mut page.tails));
        self.tailing.insert(page_id.to_owned(), tails);
        again
    }

    /// docs/spec/fields/feeds.yaml, Tail
    fn tailed(&mut self, page_id: &Arc<str>, retail: bool, stood: bool) {
        let retailed = retail
            && (!stood
                || self
                    .watches
                    .get(page_id)
                    .zip(self.pages.get(page_id))
                    .is_none_or(|(watch, page)| !watch.names(page)));
        let refollowed = self
            .watches
            .get(page_id)
            .is_some_and(|watch| watch.taken.is_some())
            && self.refollow.remove(page_id);
        if (retailed || refollowed) && !self.dormant.contains(page_id) {
            self.unheld.insert(Arc::clone(page_id));
            self.unwatched.insert(Arc::clone(page_id));
        }
    }

    #[cfg(feature = "counters")]
    pub(crate) fn stall(&self, session: &Session) -> String {
        self.pages
            .iter()
            .map(|(page, held)| {
                let watch = self.watches.get(page);
                format!(
                    concat!(
                        "{} fresh={} live={} part={} dormant={} subscribed={} watched={} ",
                        "answered={} names={} hands={} handing={} lingering={} unwatched={} ",
                        "unheld={} named={:?}"
                    ),
                    page,
                    held.stage.waits(),
                    held.lived,
                    held.part.as_deref().unwrap_or("-"),
                    self.dormant.contains(page),
                    self.subscribed.contains(&held.scope),
                    watch.is_some(),
                    watch.is_some_and(|watch| session
                        .base
                        .latest_results()
                        .stamp(&watch.subscriber_id)
                        .is_some()),
                    watch.is_some_and(|watch| watch.names(held)),
                    self.hands(page),
                    self.handing.values().any(|(id, _)| id == page),
                    self.lingering.contains_key(page),
                    self.unwatched.contains(page),
                    self.unheld.contains(page),
                    self.tails.named(page),
                )
            })
            .chain(std::iter::once(format!("tails: {}", self.tails.seen())))
            .collect::<Vec<_>>()
            .join("; ")
    }

    /// docs/spec/sync/pages.yaml, Held: each page of a dropped entry is let go, or lingers while a
    /// record of a field it names is unanswered.
    fn drop_entry(
        &mut self,
        session: &Session,
        key: &Key,
        dropped: &mut Vec<String>,
    ) -> RemoteResult<()> {
        let pages = self
            .entry_pages(key)
            .map(|(_, page_id)| Arc::clone(page_id))
            .collect::<Vec<_>>();
        for page_id in pages {
            let key = Self::key(&page_id);
            if self.answering(session, &page_id)? {
                self.linger(&page_id);
                self.dropping.insert(page_id);
            } else if self.forget(&page_id).is_some() {
                self.superseded.push(key.clone());
            }
            dropped.push(key);
        }
        Ok(())
    }

    /// docs/spec/sync/pages.yaml, Closed: whether the page keeps its subscription, a device record
    /// of a field of its rows unanswered or the deployment owing the device one.
    fn answering(&self, session: &Session, page_id: &str) -> RemoteResult<bool> {
        match self.pages.get(page_id) {
            Some(page) => Ok(!Self::pending_fields(session, &page.prints)?.is_empty()),
            None => Ok(false),
        }
    }

    fn pending_fields(
        session: &Session,
        prints: &[storage::RemotePrint],
    ) -> RemoteResult<BTreeSet<String>> {
        let rows = prints
            .iter()
            .map(|print| (&*print.table, &*print.id))
            .collect::<Vec<_>>();
        session.store.read(|store| {
            Ok(store
                .fields()
                .follows(&rows)?
                .into_iter()
                .filter(|field| field.pending)
                .map(|field| field.reference)
                .collect())
        })
    }

    /// docs/spec/fields/feeds.yaml, Tail; docs/spec/sync/pages.yaml, Closed
    pub(crate) fn followed(&mut self, session: &mut Session, keys: &[String]) -> RemoteResult<()> {
        let mut any = false;
        for key in keys {
            let Some(page_id) = Self::page_id(key).map(|id| self.page_key(id)) else {
                continue;
            };
            if !self.pages.contains_key(&page_id) {
                continue;
            }
            if self.dormant.contains(&page_id) {
                if !self.answering(session, &page_id)? {
                    continue;
                }
                self.dormant.remove(&page_id);
                self.linger(&page_id);
            } else if !self.watches.contains_key(&page_id) {
                continue;
            }
            self.unheld.insert(Arc::clone(&page_id));
            self.unwatched.insert(page_id);
            any = true;
        }
        if any {
            self.watched(session)?;
        }
        Ok(())
    }

    /// docs/spec/sync/pages.yaml, Closed: reads each unsettled page whole, the pages left with
    /// nothing unanswered or owed ready to be let go.
    fn unkept(&mut self, session: &Session, ready: &mut BTreeSet<Arc<str>>) -> RemoteResult<()> {
        for page_id in std::mem::take(&mut self.unsettled) {
            let Some(page) = self.pages.get(&page_id) else {
                self.lingering.remove(&page_id);
                continue;
            };
            if matches!(page.seam, Some(Value::Object(_))) && !page.followed {
                self.unsettled.insert(page_id);
                continue;
            }
            let pending = Self::pending_fields(session, &page.prints)?;
            if pending.is_empty() {
                ready.insert(page_id);
            } else {
                self.lingering.insert(page_id, pending);
            }
        }
        Ok(())
    }

    /// docs/spec/sync/pages.yaml, Closed
    pub(crate) fn unlinger(
        &mut self,
        session: &mut Session,
        moved: &[(String, String, String)],
    ) -> RemoteResult<()> {
        for page in self.tails.renamed() {
            if self.lingering.contains_key(&page) {
                self.unsettled.insert(page);
            }
        }
        let asked = moved
            .iter()
            .filter(|place| self.tails.naming_place(place).is_some())
            .collect::<Vec<_>>();
        let mut ready = BTreeSet::new();
        if !asked.is_empty() {
            let pending = session.store.read(|store| {
                let fields = store.fields();
                let mut pending = Vec::with_capacity(asked.len());
                for place in &asked {
                    pending.push(fields.pending(place)?);
                }
                Ok(pending)
            })?;
            for (place, owes) in asked.into_iter().zip(pending) {
                let Some((reference, pages)) = self.tails.naming_place(place) else {
                    continue;
                };
                for page in pages {
                    if self.unsettled.contains(page) {
                        continue;
                    }
                    let Some(pending) = self.lingering.get_mut(page) else {
                        continue;
                    };
                    if owes {
                        pending.insert(reference.to_owned());
                    } else if pending.remove(reference) && pending.is_empty() {
                        ready.insert(Arc::clone(page));
                    }
                }
            }
        }
        self.unkept(session, &mut ready)?;
        let mut slept = false;
        for page_id in ready {
            if self.lingering.remove(&page_id).is_none() {
                continue;
            }
            if self.dropping.contains(&page_id) {
                if self.forget(&page_id).is_some() {
                    self.superseded.push(Self::key(&page_id));
                    self.owed = true;
                }
            } else {
                self.sleep(&page_id);
            }
            slept = true;
        }
        if slept {
            self.watched(session)?;
        }
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Reread
    pub(crate) fn owed_field(
        &mut self,
        session: &mut Session,
        place: &(String, String, String),
    ) -> RemoteResult<()> {
        let pages = self.tails.naming(place);
        if pages.is_empty() {
            return Ok(());
        }
        for page_id in pages {
            if self.pages.contains_key(&page_id) && !self.dormant.contains(&page_id) {
                self.unheld.insert(Arc::clone(&page_id));
                self.unwatched.insert(page_id);
            }
        }
        self.watched(session)?;
        Ok(())
    }

    pub(crate) fn unpark(&mut self, session: &mut Session) -> RemoteResult<()> {
        let pages = self.tails.unpark();
        if pages.is_empty() {
            return Ok(());
        }
        for page_id in pages {
            if self.pages.contains_key(&page_id) {
                self.unheld.insert(Arc::clone(&page_id));
                self.unwatched.insert(page_id);
            }
        }
        self.watched(session)?;
        Ok(())
    }

    pub(crate) fn again(
        &mut self,
        session: &mut Session,
        key: &str,
        table: String,
        row: String,
    ) -> RemoteResult<()> {
        let Some(page_id) = Self::page_id(key).and_then(|id| self.pages.get_key_value(id)) else {
            return Ok(());
        };
        let page_id = Arc::clone(page_id.0);
        let Some(page) = self.pages.get_mut(&page_id) else {
            return Ok(());
        };
        let since = session.base.version().ts.nanos();
        let again = page.again.get_or_insert_with(|| {
            Box::new(Again {
                since,
                rows: Vec::new(),
            })
        });
        again.since = since;
        again.rows.push((table, row));
        self.unheld.insert(Arc::clone(&page_id));
        self.unwatched.insert(page_id);
        self.watched(session)?;
        Ok(())
    }

    /// Lets go of `page_id`'s watch, the page no longer current until another answers it.
    fn unwatch(&mut self, session: &mut Session, page_id: &Arc<str>) -> Option<Box<PageWatch>> {
        self.refollow.remove(page_id);
        self.stale.remove(page_id);
        let watch = self.watches.remove(page_id)?;
        session.base.unsubscribe(watch.subscriber_id);
        self.watching
            .remove(&(watch.subscriber_id.query(), Arc::clone(page_id)));
        self.untaken.remove(page_id);
        self.entering.remove(page_id);
        if self.lives(page_id) {
            self.stalled.insert(Arc::clone(page_id));
        }
        self.move_currency(page_id, &Currency::unapplied);
        Some(watch)
    }

    /// docs/spec/sync/pages.yaml, Watch
    fn hands(&self, page_id: &Arc<str>) -> bool {
        let (Some(watch), Some(held)) = (self.watches.get(page_id), self.pages.get(&**page_id))
        else {
            return false;
        };
        !watch.open && held.again.is_none() && watch.spans(held) && !watch.names(held)
    }

    /// docs/spec/fields/feeds.yaml, Tail: whether the watch on the wire names what `page_id`
    /// holds, so only its follows moved.
    fn refollows(&self, page_id: &Arc<str>) -> bool {
        let (Some(watch), Some(held)) = (self.watches.get(page_id), self.pages.get(&**page_id))
        else {
            return false;
        };
        !watch.open && held.again.is_none() && watch.names(held)
    }

    /// Subscribes `page_id`'s `rows` read, naming the rows and part it holds, in place of a watch
    /// that last printed `printed` when it `replaced` one (docs/spec/sync/hosted.yaml, Printed).
    fn watch(
        &mut self,
        session: &mut Session,
        page_id: Arc<str>,
        replaced: bool,
        printed: Option<Box<[String]>>,
    ) -> RemoteResult<()> {
        let Some(page) = self.pages.get_mut(&page_id) else {
            return Ok(());
        };
        if !matches!(page.seam, Some(Value::Object(_))) {
            return Ok(());
        }
        let follows = self.tails.follows(session, &page_id, &page.prints)?;
        page.followed = true;
        let page = &**page;
        let scoped = Self::projected(session, &page.prints)?;
        let Some(Value::Object(seam)) = &page.seam else {
            return Ok(());
        };
        let args = Span::rows(
            seam,
            page.printed(),
            (
                page.part.as_deref(),
                page.owed,
                page.again.as_ref().map(|again| again.since),
            ),
            &follows,
            Span::withholds(&page.prints),
            &scoped,
        );
        let watch = Box::new(PageWatch {
            subscriber_id: session.pull(args)?,
            open: false,
            span: PageWatch::span(page, page.again.as_ref().map(|again| again.since)),
            prints: Arc::clone(&page.prints),
            taken: None,
            first: if self.printed.remove(&page_id) || replaced {
                First::Run
            } else {
                First::Taken
            },
            printed,
        });
        self.watching
            .insert((watch.subscriber_id.query(), Arc::clone(&page_id)));
        self.untaken.insert(Arc::clone(&page_id));
        self.watches.insert(page_id, watch);
        Ok(())
    }

    /// The pages the sync query `query` watches: those whose span and held state name one read.
    fn queried(
        watching: &BTreeSet<(QueryId, Arc<str>)>,
        query: QueryId,
    ) -> impl Iterator<Item = &Arc<str>> {
        watching
            .range((Bound::Included((query, Arc::default())), Bound::Unbounded))
            .take_while(move |(at, _)| *at == query)
            .map(|(_, page_id)| page_id)
    }

    /// The answers held pages' watches gave since this lane last took them up: a page to re-run
    /// when its span split. A page's answer is returned with the subscription and stamp of the
    /// result it came from, whose value is moved into it and which counts as taken up once `took`
    /// records it. It looks through the results newer than the last it looked through, and the
    /// answers not yet taken up, never every watch.
    fn watch_answers(&mut self, session: &mut Session) -> (Answers, Option<RemoteError>) {
        let results = session.base.latest_results();
        for query in results.since(self.seen) {
            self.untaken
                .extend(Self::queried(&self.watching, query).cloned());
        }
        self.seen = results.latest();
        let reached = session.base.version().ts;
        let mut past = BTreeSet::new();
        while self.fenced.first().is_some_and(|(at, _)| *at <= reached) {
            if let Some((_, page_id)) = self.fenced.pop_first() {
                past.insert(Arc::clone(&page_id));
                self.untaken.insert(page_id);
            }
        }
        let mut answers = (Vec::new(), Vec::new());
        let mut settled = Vec::new();
        self.parted(session, &mut answers);
        let mut fault = None;
        while let Some(page_id) = self.untaken.pop_first() {
            let fence = self.pushed.filter(|_| !past.contains(&page_id));
            if let Err(error) =
                self.watch_answer(session, &page_id, fence, &mut answers, &mut settled)
            {
                self.untaken.insert(page_id);
                fault = Some(error);
                break;
            }
        }
        for subscriber_id in settled {
            session.base.settle(subscriber_id);
        }
        (answers, fault)
    }

    /// The deployment answered a push it committed at `at`.
    pub(crate) fn pushed(&mut self, at: Option<Timestamp>) {
        self.pushed = self.pushed.max(at);
    }

    /// Whether the results reach the newest push the deployment answered
    /// (docs/spec/queries/watches.yaml, Settled).
    pub(crate) fn reaches(&self, session: &Session) -> bool {
        self.pushed.is_none_or(|at| session.base.version().ts >= at)
    }

    /// Takes up the latest answer of `page_id`'s watch into `answers`
    /// (docs/spec/sync/pages.yaml, Watch), `fence` the push it waits on. A watch naming other rows
    /// than the page holds is replaced first; one changing nothing the page holds is taken here,
    /// and joins `settled`.
    fn watch_answer(
        &mut self,
        session: &mut Session,
        page_id: &Arc<str>,
        fence: Option<Timestamp>,
        answers: &mut Answers,
        settled: &mut Vec<SubscriberId>,
    ) -> RemoteResult<()> {
        let (Some(watch), Some(held)) = (self.watches.get(page_id), self.pages.get(&**page_id))
        else {
            return Ok(());
        };
        let answered = session.base.latest_results().stamp(&watch.subscriber_id);
        let fresh = answered.filter(|latest| NonZeroU64::new(*latest) != watch.taken);
        let fenced = fence.filter(|at| session.base.version().ts < *at);
        let seen = match (
            watch.spans(held),
            watch.names(held),
            watch.open,
            answered.is_some(),
            fresh.is_some(),
            fenced.is_some(),
        ) {
            (false, ..) => Seen::Off,
            (true, false, true, ..) | (true, false, false, true, false, _) => Seen::Drifted,
            (true, _, _, _, false, _) => Seen::Taken,
            (true, _, _, _, true, true) => Seen::Fenced,
            (true, true, true, _, true, false) => Seen::Opened,
            (true, false, false, _, true, false) => Seen::Drifts,
            (true, true, false, _, true, false) => Seen::Names,
        };
        let subscriber_id = watch.subscriber_id;
        let (state, effects) = pages::State::Answered.step(Event::See(seen));
        for effect in effects.iter() {
            match effect {
                Effect::Rewatch => return self.rewatch(session, page_id),
                Effect::Fence => {
                    self.fenced
                        .extend(fenced.map(|at| (at, Arc::clone(page_id))));
                }
                Effect::Reopen => return self.reopened(session, page_id, &mut answers.0),
                _ => {}
            }
        }
        let (pages::State::Fetched(rel), Some(latest)) = (state, fresh) else {
            return Ok(());
        };
        self.take_up(
            session,
            page_id,
            (rel, subscriber_id, latest),
            answers,
            settled,
        )
    }

    /// Takes up the answer `latest` of `page_id`'s watch `subscriber_id`, fetched through a watch
    /// that names the page's rows or not (docs/spec/sync/pages.yaml, Watch).
    fn take_up(
        &mut self,
        session: &mut Session,
        page_id: &Arc<str>,
        (rel, subscriber_id, latest): (pages::Rel, SubscriberId, u64),
        answers: &mut Answers,
        settled: &mut Vec<SubscriberId>,
    ) -> RemoteResult<()> {
        let Some(fetched) = self.fetched(session, page_id, subscriber_id)? else {
            return Ok(());
        };
        // docs/spec/sync/status.yaml, Scope
        self.stale.remove(&**page_id);
        let mut desync = None;
        let mut answer = None;
        let event = match fetched {
            Ok(Spanned::Holds) => Event::Take(pages::Answer::Holds, Names::Other),
            Ok(Spanned::Split) => Event::Take(pages::Answer::Split, Names::Other),
            Ok(Spanned::Rows(rows)) => {
                let event = self.rows_named(page_id, &rows);
                answer = Some(rows);
                event
            }
            Ok(Spanned::Refused(refused)) => {
                let event = self.refusal_named(page_id, &refused);
                answer = Some(refused);
                event
            }
            Err(error @ RemoteError::Storage(storage::StorageError::Desync { .. })) => {
                desync = Some(error);
                Event::Desync
            }
            Err(error) => return Err(error),
        };
        let (_, effects) = pages::State::Fetched(rel).step(event);
        for effect in effects.iter() {
            match effect {
                Effect::Rewatch => return self.rewatch(session, page_id),
                Effect::Unrefuse => {
                    self.refusing.remove(&**page_id);
                }
                Effect::Unfollow => {
                    self.refollow.remove(&**page_id);
                }
                Effect::Took => self.took_alone(page_id, latest),
                Effect::Lapse => self.lapse(page_id),
                Effect::Rerun => self.backlog.push_back(Arc::clone(page_id)),
                Effect::Desync => self
                    .desynced
                    .extend(desync.take().map(|error| (Arc::clone(page_id), error))),
                Effect::Held => self.held(session, page_id, latest),
                Effect::Stands => self.stands(page_id, session.results_ts),
                Effect::Report => {
                    if let Some(answer) = answer.take() {
                        self.report_again(page_id, *answer, session.results_ts);
                    }
                }
                Effect::Drift => self.drifted(page_id),
                Effect::Settle => settled.push(subscriber_id),
                Effect::Take(kept) => {
                    let (Some(answer), Some(held)) = (answer.take(), self.pages.get(&**page_id))
                    else {
                        return Ok(());
                    };
                    let asked = match kept {
                        Kept::Stood => held.standing(),
                        Kept::Asked => held.asked(),
                    };
                    answers.0.push((answer.at(session.results_ts), asked));
                    answers
                        .1
                        .push((Arc::clone(page_id), subscriber_id, Some(latest)));
                }
                Effect::Answer(_)
                | Effect::Fence
                | Effect::Reopen
                | Effect::Watch
                | Effect::Stage
                | Effect::Stood
                | Effect::Rehold
                | Effect::Discard
                | Effect::Refusal => {}
            }
        }
        Ok(())
    }

    /// What a fetched `rows` answer of `page_id` names against the page
    /// (docs/spec/queries/watches.yaml, `StoreRefused`; docs/spec/sync/pages.yaml, Watch).
    fn rows_named(&self, page_id: &str, answer: &PageAnswer) -> Event {
        let part = if answer.stands() {
            pages::Part::Stands
        } else {
            pages::Part::Whole
        };
        let names = if self.refusing.contains_key(page_id) {
            if self.refused(page_id, answer) {
                Names::Refused
            } else {
                Names::Refusal
            }
        } else if self
            .pages
            .get(page_id)
            .is_some_and(|held| held.holds(answer))
        {
            Names::Held
        } else {
            Names::Other
        };
        Event::Take(pages::Answer::Rows(part), names)
    }

    /// What a fetched refusal of `page_id` names against the page (docs/spec/sync/pages.yaml,
    /// Owed): a refusal it holds owed, or another.
    fn refusal_named(&self, page_id: &str, answer: &PageAnswer) -> Event {
        let again = self
            .pages
            .get(page_id)
            .is_some_and(|held| self.refused_again(held, answer));
        Event::Take(
            pages::Answer::Refused,
            if again { Names::Held } else { Names::Other },
        )
    }

    /// docs/spec/sync/pages.yaml, Watch
    fn drifted(&mut self, page_id: &Arc<str>) {
        self.unheld.insert(Arc::clone(page_id));
        self.unwatched.insert(Arc::clone(page_id));
    }

    /// Subscribes `page_id`'s watch again naming what the page holds, unless a turn already will.
    fn rewatch(&mut self, session: &mut Session, page_id: &Arc<str>) -> RemoteResult<()> {
        if self.unheld.contains(page_id) || self.unwatched.contains(page_id) {
            return Ok(());
        }
        let hands = self.hands(page_id);
        let printed = match self.unwatch(session, page_id) {
            Some(mut watch) if hands => {
                let printed = std::mem::take(&mut watch.printed);
                self.handing
                    .insert(watch.subscriber_id.query(), (Arc::clone(page_id), watch));
                Some(printed)
            }
            watch => watch.map(|watch| watch.printed),
        };
        self.watch(
            session,
            Arc::clone(page_id),
            printed.is_some(),
            printed.flatten(),
        )?;
        session.need()
    }

    /// docs/spec/sync/pages.yaml, Watch
    fn parted(&mut self, session: &mut Session, answers: &mut Answers) {
        let parted = session.base.parted();
        if self.handing.is_empty() {
            return;
        }
        let mut taken = BTreeSet::new();
        for (query, result, ts) in parted.into_iter().rev() {
            let Some((page_id, watch)) = self.handing.remove(&query) else {
                continue;
            };
            if taken.contains(&page_id) {
                continue;
            }
            let FunctionResult::Value(value) = result else {
                continue;
            };
            let (Some(held), Some(current)) =
                (self.pages.get(&*page_id), self.watches.get(&page_id))
            else {
                continue;
            };
            if !watch.spans(held)
                || self.refusing.contains_key(&*page_id)
                || self.pushed.is_some_and(|at| ts < at)
                || held.currency.read().is_some_and(|at| ts <= at)
                || session
                    .base
                    .latest_results()
                    .stamp(&current.subscriber_id)
                    .is_some()
            {
                continue;
            }
            let Ok(Spanned::Rows(answer)) = Span::fetched(value.shared(), &page_id, &held.prints)
            else {
                continue;
            };
            if held.holds(&answer) {
                continue;
            }
            let asked = if answer.stands() {
                held.standing()
            } else {
                held.asked()
            };
            answers.0.push((answer.at(Some(ts)), asked));
            taken.insert(Arc::clone(&page_id));
            answers.1.push((page_id, watch.subscriber_id, None));
        }
        self.handing.retain(|query, _| session.base.parting(query));
    }

    /// docs/spec/sync/pages.yaml, Watch
    fn reopened(
        &mut self,
        session: &mut Session,
        page_id: &Arc<str>,
        answers: &mut Vec<(PageAnswer, HeldPage)>,
    ) -> RemoteResult<()> {
        let Some(subscriber) = self.watches.get(page_id).map(|watch| watch.subscriber_id) else {
            return Ok(());
        };
        let mut pieces = Self::queried(&self.watching, subscriber.query())
            .cloned()
            .collect::<Vec<_>>();
        pieces.sort_by_key(|piece| self.pages.get(piece).map(|held| held.position.clone()));
        let mut printed = Vec::with_capacity(pieces.len());
        for piece in pieces.iter().filter(|piece| *piece != page_id) {
            printed.push((Arc::clone(piece), self.unwatch(session, piece)));
        }
        let result = session.base.take(subscriber);
        printed.push((Arc::clone(page_id), self.unwatch(session, page_id)));
        let landed = match result {
            Some(FunctionResult::Value(value)) => self.lands(session, value.shared(), &pieces)?,
            _ => None,
        };
        if let Some(landed) = landed {
            answers.extend(landed);
            return Ok(());
        }
        for (piece, watch) in printed {
            self.watch(
                session,
                Arc::clone(&piece),
                true,
                watch.and_then(|watch| watch.printed),
            )?;
            if let Some(watch) = self.watches.get_mut(&piece) {
                watch.first = First::Change;
            }
        }
        session.need()
    }

    fn lands(
        &self,
        session: &Session,
        value: &::value::Shared,
        pieces: &[Arc<str>],
    ) -> RemoteResult<Option<Vec<(PageAnswer, HeldPage)>>> {
        let read = PageRead::decode(value)?;
        let mut ids = pieces.iter();
        let answers =
            read.stage(&mut || ids.next().map_or_else(String::new, ToString::to_string))?;
        if answers.len() != pieces.len() {
            return Ok(None);
        }
        let mut landed = Vec::with_capacity(answers.len());
        for (answer, piece) in answers.into_iter().zip(pieces) {
            let (Some(held), PageAnswer::Rows { page_id, mut page }) =
                (self.pages.get(piece), answer)
            else {
                return Ok(None);
            };
            if page.seam != held.seam || held.owed {
                return Ok(None);
            }
            page.against(&held.prints, held.part.as_deref())?;
            let answer = PageAnswer::Rows { page_id, page }.at(session.results_ts);
            let asked = if answer.stands() {
                held.standing()
            } else {
                held.asked()
            };
            landed.push((answer, asked));
        }
        Ok(Some(landed))
    }

    /// docs/spec/sync/pages.yaml, Watch
    pub(crate) fn connecting(&mut self, session: &mut Session) -> RemoteResult<()> {
        let standing = self
            .watches
            .iter()
            .filter(|(_, watch)| watch.open)
            .map(|(page_id, _)| Arc::clone(page_id))
            .collect::<Vec<_>>();
        for page_id in standing {
            let printed = self
                .unwatch(session, &page_id)
                .and_then(|watch| watch.printed);
            self.watch(session, page_id, true, printed)?;
        }
        Ok(())
    }

    /// docs/spec/sync/replication.yaml, Answers
    fn fetched(
        &self,
        session: &mut Session,
        page_id: &str,
        subscriber_id: SubscriberId,
    ) -> RemoteResult<Option<RemoteResult<Spanned>>> {
        #[cfg(feature = "counters")]
        let _fetched = storage::Phase::enter("rows: fetched");
        match session.base.latest_results().get(&subscriber_id) {
            Some(FunctionResult::Value(_)) => {}
            Some(result) => {
                if let Some(error) = contract_failure(storage::WIRE_ENDPOINT_PULL, result) {
                    return Err(error);
                }
                let (refused, code, refusal, data) = failure_parts(result);
                return Ok(Some(Ok(Spanned::Refused(Box::new(PageAnswer::Refused {
                    page_id: page_id.to_owned(),
                    refused,
                    code,
                    refusal,
                    data,
                    seam: None,
                })))));
            }
            None => return Ok(None),
        }
        let Some(FunctionResult::Value(value)) = session.base.lift(subscriber_id) else {
            return Ok(None);
        };
        let Some(held) = self.pages.get(page_id) else {
            return Ok(None);
        };
        Ok(Some(Span::fetched(value.shared(), page_id, &held.prints)))
    }

    /// The watch of `page_id` answered `latest` naming what the page holds.
    fn held(&mut self, session: &Session, page_id: &Arc<str>, latest: u64) {
        let staged = self
            .pages
            .get(&**page_id)
            .is_some_and(|held| held.stage.waits());
        self.took_alone(page_id, latest);
        if staged {
            self.applied(page_id);
        } else {
            self.stands(page_id, session.results_ts);
        }
    }

    /// docs/spec/sync/pages.yaml, Owed
    fn refused_again(&self, held: &HeldPage, answer: &PageAnswer) -> bool {
        matches!(answer, PageAnswer::Refused { code, .. }
            if code.as_deref() != Some("EMBEDDED_PROTOCOL_MISMATCH"))
            && held.owed
            && (!held.primary() || self.back(&held.scope) == Some(Mark::Refused))
    }

    fn back(&self, key: &Key) -> Option<Mark> {
        self.standings.get(key).and_then(|standing| standing.back)
    }

    fn report_again(&mut self, page_id: &str, answer: PageAnswer, at: Option<Timestamp>) {
        let Some(scope) = self
            .pages
            .get(page_id)
            .filter(|held| held.primary())
            .map(|held| held.scope.clone())
        else {
            return;
        };
        if let PageAnswer::Refused {
            refused,
            code,
            refusal,
            data,
            ..
        } = answer
        {
            let why = Refused::answered(&refused, (code, refusal, data), at);
            self.report_refused(scope, why);
        }
    }

    fn refuses(
        &mut self,
        scope: &Key,
        refused: &str,
        typed: (Option<String>, Option<String>, Option<Value>),
        at: Option<Timestamp>,
    ) {
        if self.mark(scope, Mark::Refused, true) {
            self.said.remove(scope);
        }
        if self.back(scope) == Some(Mark::Refused) {
            let why = Refused::answered(refused, typed, at);
            self.report_refused(scope.clone(), why);
        }
    }

    fn report_refused(&mut self, scope: Key, why: Refused) {
        if !self.said.get(&scope).is_some_and(|said| said.same(&why)) {
            self.said.insert(scope.clone(), why.clone());
            self.refusals.insert(scope, Some(why));
        }
    }

    /// Whether a `rows` answer names the rows and part the store refused for `page_id`.
    fn refused(&self, page_id: &str, answer: &PageAnswer) -> bool {
        let (Some((refused, part)), PageAnswer::Rows { page, .. }) =
            (self.refusing.get(page_id), answer)
        else {
            return false;
        };
        let Some(prints) = &page.prints else {
            return false;
        };
        let mut prints = prints.clone();
        prints.as_chunks_mut::<8>().0.sort_unstable();
        let hash = match &page.result {
            Some(pull::PullPart::Whole(result)) => result.hash.as_ref(),
            Some(pull::PullPart::Stands) | None => None,
        };
        *refused == prints && part.as_ref().is_none_or(|part| hash == Some(part))
    }

    /// docs/spec/sync/reset.md, Unanswered
    fn hold_reset(&mut self, page_id: &str, mut held: HeldPage) {
        let key = self.page_key(page_id);
        let owing = self.owed_reset.contains(&key)
            || self
                .pages
                .get(&key)
                .is_none_or(|page| !page.stage.answered());
        let held = match self.pages.get(&key) {
            Some(page) if !owing => HeldPage::clone(page),
            _ => {
                held.stage.hold();
                held.owed = true;
                held
            }
        };
        self.hold(Arc::clone(&key), held);
        if owing {
            self.owed_reset.insert(key);
        }
    }

    /// `page_id`'s watch answered what the store holds (docs/spec/sync/pages.yaml, Applied).
    fn stands(&mut self, page_id: &Arc<str>, read_at: Option<Timestamp>) {
        self.applied(page_id);
        self.stood(page_id, read_at);
    }

    /// `page_id`'s watch answered what the writes staged for it hold.
    fn applied(&mut self, page_id: &Arc<str>) {
        if !self.stalled.remove(page_id) && !self.lives(page_id) {
            self.entering.insert(Arc::clone(page_id));
        }
        self.move_currency(page_id, &Currency::applied);
    }

    /// The watch of `page_id` took up its answer `latest`: a page whose follows moved while it was
    /// unanswered is watched again, or, when the answer's tail read rows, once the next write of
    /// the page lands. An answer that has the page read again drops it first, the read's landing
    /// watching the page as any page whose rows or span moved.
    fn took_alone(&mut self, page_id: &str, latest: u64) {
        let Some(watch) = self.watches.get_mut(page_id) else {
            return;
        };
        watch.taken = NonZeroU64::new(latest);
        let retail = self.pages.get(page_id).is_some_and(|page| page.retail);
        if !retail && self.refollow.remove(page_id) {
            let page_id = self.page_key(page_id);
            self.unheld.insert(Arc::clone(&page_id));
            self.unwatched.insert(page_id);
        }
    }

    fn lapse(&mut self, page_id: &str) {
        self.entering.remove(page_id);
        self.stalled.remove(page_id);
        if let Some(held) = self.pages.get_mut(page_id).filter(|held| held.lived) {
            held.lived = false;
            self.lived -= 1;
            self.parted.push((
                (held.result_key().to_owned(), String::from(&*held.position)),
                self.valid.map_or(i64::MIN, i64::from),
            ));
        }
    }

    fn lives(&self, page_id: &str) -> bool {
        self.pages.get(page_id).is_some_and(|held| held.lived)
    }

    /// docs/spec/queries/pagination.yaml, Complete
    pub(crate) fn confirm(&mut self, session: &Session, through: Timestamp) -> RemoteResult<()> {
        if (self.valid >= Some(through) && self.entering.is_empty() && self.parted.is_empty())
            || !self.stalled.is_empty()
            || self.unobserved(session)
        {
            return Ok(());
        }
        self.valid = Some(through);
        let mut live = BTreeSet::new();
        for page_id in std::mem::take(&mut self.entering) {
            let current = self
                .pages
                .get(&page_id)
                .is_some_and(|held| held.currency.current())
                && !self.dormant.contains(&page_id);
            let Some(held) = self
                .pages
                .get_mut(&page_id)
                .filter(|held| current && !held.result_key().is_empty())
            else {
                continue;
            };
            live.insert((held.result_key().to_owned(), String::from(&*held.position)));
            if !held.lived {
                held.lived = true;
                self.lived += 1;
            }
        }
        if self.confirmed.is_some() && live.is_empty() && self.parted.is_empty() {
            return Ok(());
        }
        self.confirmed_at(session, through, live)
    }

    /// docs/spec/queries/pagination.yaml, Complete
    pub(crate) fn conclude(&mut self, session: &Session) -> RemoteResult<()> {
        match self
            .valid
            .filter(|valid| self.confirmed < Some(*valid) || !self.parted.is_empty())
        {
            Some(valid) => self.confirmed_at(session, valid, BTreeSet::new()),
            None => Ok(()),
        }
    }

    fn confirmed_at(
        &mut self,
        session: &Session,
        through: Timestamp,
        live: BTreeSet<(String, String)>,
    ) -> RemoteResult<()> {
        let mut left = std::mem::take(&mut self.parted);
        left.retain(|(part, _)| !live.contains(part));
        let live = live.into_iter().collect::<Vec<_>>();
        let confirmed = (session.epoch, i64::from(through));
        session
            .store
            .write(|store| Ok(store.result().confirm(confirmed, &live, &left)?))?;
        self.confirmed = Some(through);
        Ok(())
    }

    /// Records each answer taken up, by its page and subscription.
    fn took(&mut self, results: Vec<(Arc<str>, SubscriberId, Option<u64>)>) {
        for (page_id, subscriber_id, latest) in results {
            self.untaken.remove(&page_id);
            let Some(latest) = latest else {
                self.applied(&page_id);
                continue;
            };
            if self
                .watches
                .get(&page_id)
                .is_some_and(|watch| watch.subscriber_id == subscriber_id)
            {
                self.took_alone(&page_id, latest);
                self.applied(&page_id);
            }
        }
    }

    /// The scope entry `key` names, when it holds no page, no open on the wire names it, and it
    /// may open one. An entry an open pass listed can be withheld before the pass reaches it, by
    /// an interactive open's answer.
    fn openable(&self, pulls: &PullLane, key: &Key) -> Option<Arc<RemoteSubscription>> {
        let subscription = pulls.scope.get(key)?;
        (self.entry_pages(key).next().is_none()
            && !self.opens(key)
            && self
                .standings
                .get(key)
                .is_some_and(|standing| standing.opens()))
        .then(|| Arc::clone(subscription))
    }

    /// Marks a later page whose cursor names nothing it could start from as orphaned, refused on
    /// its own query the first time, and releases the rows its retained result alone named.
    fn abandoned(
        &mut self,
        session: &Session,
        pulls: &mut PullLane,
        key: &Key,
    ) -> RemoteResult<()> {
        if self.mark(key, Mark::Orphaned, true) {
            Self::orphan(session, pulls, key)?;
            self.refusals.insert(
                key.clone(),
                Some(
                    RemoteError::Protocol(
                        "a later page's cursor names no row or page it continues".to_owned(),
                    )
                    .cause()
                    .into(),
                ),
            );
        }
        self.orphans.insert(key.clone());
        Ok(())
    }

    /// Clears an orphaned entry's retained result as a refused page's answer does, so the rows it
    /// alone named leave the store: no held page returns them.
    fn orphan(session: &Session, pulls: &mut PullLane, scope: &Key) -> RemoteResult<()> {
        let Some(descriptor) = pulls.scope.get(scope) else {
            return Ok(());
        };
        let page = Self::empty(None);
        let key = format!("{ORPHAN_KEY}{}", scope.hex());
        let part = PullLane::result_part(descriptor, String::new(), Self::nothing(), None);
        let (mut write, _) = PullLane::prepare_page(session, page, &key)?;
        write.results = vec![part];
        pulls.writes.stage_last(PendingRemoteWrite {
            subscription: key,
            write: RemoteWrite::Result(Box::new(write)),
        });
        Ok(())
    }

    /// docs/spec/sync/pages.yaml, Untaken: a split's later pieces are written before the page it
    /// split from, since a piece names the rows it took over without their documents.
    fn apply(
        &mut self,
        session: &mut Session,
        pulls: &mut PullLane,
        answers: Vec<(PageAnswer, HeldPage)>,
        split: Option<&str>,
    ) -> RemoteResult<RemoteTick> {
        #[cfg(feature = "counters")]
        let _apply = storage::Phase::enter("rows: apply");
        let mut tick = RemoteTick::default();
        let mut pages = Vec::with_capacity(answers.len());
        for (answer, mut held) in answers {
            let printed = split.is_none() && !matches!(answer, PageAnswer::Remnant { .. });
            let page = match answer {
                PageAnswer::Rows {
                    page_id, mut page, ..
                } => {
                    if held.primary() {
                        self.mark(&held.scope, Mark::Refused, false);
                    }
                    let part = held.take(&mut page);
                    held.retail = self.taken(&page_id, &mut page);
                    Some((page_id, page, false, part))
                }
                PageAnswer::Refused {
                    page_id,
                    refused,
                    code,
                    refusal,
                    data,
                    seam,
                } => {
                    if let Some(seam) = seam {
                        held.seam = Some(seam);
                    }
                    if code.as_deref() == Some("EMBEDDED_PROTOCOL_MISMATCH") {
                        self.hold_reset(&page_id, held);
                        continue;
                    }
                    self.refuses(
                        &held.scope,
                        &refused,
                        (code, refusal, data),
                        session.results_ts,
                    );
                    // The page stays held, its part holding no page, so its query loads while the
                    // rows, files and fields it held stay in the store. Nothing asks for it again:
                    // its watch answers anew when Convex runs it again, once what the run read
                    // changes or the deployment's functions do, as Convex reruns a query.
                    let nothing = Self::nothing();
                    held.prints = Arc::from([]);
                    held.answer(Some(&nothing));
                    held.owed = true;
                    Some((
                        page_id,
                        Self::empty(session.results_ts),
                        true,
                        Answered::Part(Some(nothing)),
                    ))
                }
                PageAnswer::Withheld { .. } => None,
                PageAnswer::Remnant { page_id, seam } => {
                    if let Some(seam) = seam {
                        held.seam = Some(seam);
                    }
                    held.answer(None);
                    Some((page_id, Self::empty(None), false, Answered::Part(None)))
                }
            };
            if let Some((page_id, page, kept, part)) = page {
                let scope = held.scope.clone();
                let key = self.page_key(&page_id);
                if printed {
                    self.printed.insert(Arc::clone(&key));
                } else {
                    self.printed.remove(&key);
                }
                self.hold(key, held);
                pages.push(Stash {
                    page_id,
                    scope,
                    page,
                    kept,
                    part,
                });
            }
        }
        self.sweep(session, pulls)?;
        self.supersede(pulls);
        tick.pull_attempted += pages.len();
        pages.sort_by(|page, other| page.scope.cmp(&other.scope));
        while let Some(last) = pages.last() {
            let entry = pages.partition_point(|page| page.scope < last.scope);
            self.stage(session, pulls, &mut pages.drain(entry..).rev(), split)?;
        }
        Ok(tick)
    }

    /// A result that holds no page: a refused page's part.
    fn nothing() -> pull::PullResult {
        pull::PullResult {
            skeleton: Value::Null,
            rows: Vec::new(),
            hash: None,
            withheld: false,
        }
    }

    fn empty(read_at: Option<Timestamp>) -> pull::PullPage {
        pull::PullPage {
            removed: None,
            prints: None,
            members: Vec::new(),
            changes: Vec::new(),
            files: Vec::new(),
            result: None,
            read_at,
            seam: None,
            tails: Vec::new(),
            roomed: None,
        }
    }

    /// `held`'s part of its query's result, `listed` the page whose membership holds its rows.
    fn part(
        &self,
        pulls: &PullLane,
        held: &HeldPage,
        result: Option<pull::PullResult>,
        listed: Option<String>,
    ) -> Option<storage::ResultEntry> {
        // A page restored at open whose query no scope of this session names keeps its retained
        // result current from what the page itself records.
        let restored;
        let descriptor = match pulls.scope.get(&held.scope) {
            Some(descriptor) => descriptor.as_ref(),
            None if held.result_key().is_empty() => return None,
            None => {
                let first = self
                    .entry_pages(&held.scope)
                    .next()
                    .and_then(|(_, first)| self.pages.get(&**first))
                    .map_or(held, |first| &**first);
                restored = RemoteSubscription {
                    pull_fn: held.function().into(),
                    pull_args: first.args().to_owned(),
                    result_cache_key: held.result_key().into(),
                    cursor: None,
                    end: None,
                };
                &restored
            }
        };
        // A pending page's part holds no page, so its query's result does not join until the
        // deployment answers it.
        Some(PullLane::result_part(
            descriptor,
            String::from(&*held.position),
            result.unwrap_or_else(Self::nothing),
            listed,
        ))
    }

    /// docs/spec/sync/pages.yaml, Untaken
    fn stage(
        &mut self,
        session: &mut Session,
        pulls: &mut PullLane,
        unit: &mut dyn ExactSizeIterator<Item = Stash>,
        split: Option<&str>,
    ) -> RemoteResult<()> {
        let generation = pulls.writes.upcoming();
        let mut results = Vec::with_capacity(unit.len());
        let mut writes = Vec::with_capacity(unit.len());
        let mut pages = Vec::with_capacity(unit.len());
        let mut subscription = String::new();
        for Stash {
            page_id,
            page,
            kept,
            part,
            ..
        } in unit
        {
            let key = Self::key(&page_id);
            let id = self.page_key(&page_id);
            if let Some(held) = self.pages.get_mut(&id) {
                held.stage.queue(generation);
            }
            let held = self
                .pages
                .get(&id)
                .ok_or_else(|| RemoteError::protocol("a staged page is held"))?;
            let mut record = Self::record(&page_id, held);
            record.closing = self.dropping.contains(&id);
            let stands = matches!(part, Answered::Stands);
            if let Answered::Part(result) = part {
                let listed = (!page.members.is_empty()).then(|| key.clone());
                results.extend(self.part(pulls, held, result, listed));
            }
            let read_at = page.read_at;
            pulls.paged.take(&page.changes)?;
            let (mut write, pull_changes) = PullLane::prepare_page(session, page, &key)?;
            let from = split.filter(|parent| *parent != page_id).map(Self::key);
            if let (Some(from), storage::Membership::Whole(members)) = (from, &write.members) {
                let carried = write
                    .holdings
                    .iter()
                    .map(|holding| &holding.member)
                    .collect::<BTreeSet<_>>();
                let taken = members
                    .iter()
                    .filter(|member| !carried.contains(member))
                    .collect::<Vec<_>>();
                let took = session
                    .store
                    .read(|store| Ok(store.remote().held().took(&from, &taken)?))?;
                write.holdings.extend(took);
            }
            write.kept = kept;
            write.tails = self.tailing.remove(&page_id).unwrap_or_default();
            write.stands = stands;
            writes.push(storage::RemoteHeldWrite {
                page: write,
                receipt: WriteQueue::receipt(&mut session.entropy),
                record,
            });
            pages.push(Settle {
                page_id: id,
                pull_changes,
                read_at,
                kept,
            });
            subscription = key;
        }
        let Some(last) = writes.last_mut() else {
            return Ok(());
        };
        results.reverse();
        last.page.results = results;
        self.queue(
            pulls,
            PendingRemoteWrite {
                subscription,
                write: RemoteWrite::Held { writes, pages },
            },
        );
        Ok(())
    }

    /// The store's record of the held page `page_id`, as the writes staged for it leave it.
    fn record(page_id: &str, held: &HeldPage) -> storage::RemoteHeldPage {
        storage::RemoteHeldPage {
            subscription: Self::key(page_id),
            scope: held.scope.hex(),
            function: held.function().to_owned(),
            args: held.args().to_owned(),
            position: String::from(&*held.position),
            answered: held.stage.answered(),
            cursor: held.end.as_ref().map(|end| end.cursor.clone()),
            last: held.end.as_ref().and_then(|end| end.last.clone()),
            result_key: held.result_key().to_owned(),
            prints: Arc::clone(&held.prints),
            part: held.part.as_deref().map(str::to_owned),
            owed: held.owed,
            seam: held.seam.clone(),
            closing: false,
        }
    }

    /// Stages the forgetting of each superseded page's record, behind the writes already staged
    /// and so ahead of every write of the pages that replace it.
    fn supersede(&mut self, pulls: &mut PullLane) {
        for key in std::mem::take(&mut self.superseding) {
            pulls.writes.stage_last(PendingRemoteWrite {
                subscription: format!("{SUPERSEDE_KEY}{key}"),
                write: RemoteWrite::Supersede { subscription: key },
            });
        }
    }

    fn release(&mut self, pulls: &mut PullLane, key: String) {
        self.queue(pulls, Self::delete(key));
    }

    const fn delete(subscription: String) -> PendingRemoteWrite {
        PendingRemoteWrite {
            subscription,
            write: RemoteWrite::SubscriptionDelete,
        }
    }

    /// docs/spec/sync/pages.yaml, Untaken
    fn queue(&mut self, pulls: &mut PullLane, pending: PendingRemoteWrite) {
        if let Some((
            generation,
            PendingRemoteWrite {
                write: RemoteWrite::Held { pages, .. },
                ..
            },
        )) = pulls.writes.stage_last(pending)
        {
            for page in pages {
                self.untaken(&page.page_id, generation);
            }
        }
    }
}
