//! The row-sync pull lane: the pages a replica holds for the scope's replicated queries, the
//! spans that keep them current, and the re-runs that tile or read them whole again. Every page
//! write goes through the pull lane's write queue, one batch at a time.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::ops::Bound;
use std::sync::Arc;

use super::{
    backlog::Backlog,
    front::Front,
    ops::Waiter,
    scope::{ResultKey, Scope},
    session::{function_result_error, Session},
    subscription::{Disclosure, HeldWrite, PendingRemoteWrite, PullLane, RemoteWrite, WriteQueue},
    RemoteSubscription,
};
use value::Limits;

use crate::{
    page::{Answered, Open, PageAnswer, PageRead, PageRequest, Span, Spanned},
    protocol, pull,
    push::ReplicaId,
    sync::{FunctionResult, QueryId, SubscriberId, SyncClient, Timestamp, Value},
    QueryRefusal, RemoteError, RemoteMutationCause, RemoteResult, RemoteTick,
};

const PAGE_ENDPOINT: &str = "embedded:page";

/// The page answers held pages' spans and `rows` reads gave, and the subscription and stamp of
/// the result each came from, by page.
type Answers = (
    Vec<(PageAnswer, HeldPage)>,
    Vec<(Arc<str>, SubscriberId, u64)>,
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
/// Span and `rows` answers one take-up holds; the rest wait, untaken, for the turns after it.
const TAKE_UP: usize = 6;

/// Why an entry's query is refused: its text, and the Embedded code and refusal the deployment
/// typed the refusal with, or the `ConvexError` data the application threw, when it did.
#[derive(Clone)]
struct Refused {
    message: String,
    code: Option<String>,
    refusal: Option<String>,
    data: Option<Value>,
}

impl Refused {
    /// A page's refusal as the deployment answered it: typed, an application's `ConvexError`, or
    /// else a protocol failure naming its text.
    fn answered(
        refused: &str,
        code: Option<String>,
        refusal: Option<String>,
        data: Option<Value>,
    ) -> Self {
        if code.is_none() && data.is_none() {
            return RemoteError::Protocol(format!("{PAGE_ENDPOINT} refused: {refused}"))
                .cause()
                .into();
        }
        Self {
            message: crate::tick::bounded_cause(refused),
            code,
            refusal,
            data,
        }
    }
}

impl From<RemoteMutationCause> for Refused {
    fn from(cause: RemoteMutationCause) -> Self {
        Self {
            message: cause.message,
            code: cause.code,
            refusal: None,
            data: None,
        }
    }
}

/// A held page's span subscription (docs/spec/sync/pages.yaml, Watch), the span it was made
/// for, the answer the lane last took up from it, and the `rows` read that answer asked.
struct PageWatch {
    subscriber_id: SubscriberId,
    seam: Option<Value>,
    owed: bool,
    /// The stamp of the answer taken up, and its fingerprints and part digest when it named
    /// them.
    taken: Option<u64>,
    spanned: Option<(Vec<u8>, String)>,
    /// The console output the span's answers last printed.
    printed: Option<Vec<String>>,
    /// docs/spec/sync/hosted.yaml, Printed
    opened: bool,
    fetch: Option<Fetch>,
}

/// A `rows` read on the wire, and the rows it names as held: the page's prints and refused
/// rows as the read was asked.
struct Fetch {
    subscriber_id: SubscriberId,
    prints: Arc<[storage::RemotePrint]>,
    stale: Vec<[u8; 8]>,
}

const PAGINATION: &str = "paginationOpts";

/// The query a held page runs, as the replica opened it, and what the lane keeps of its own
/// retained result: whether it has one and where a later page continues it. The result itself
/// is the page's record in the store, and is held here only while a write carrying a newer one
/// has yet to land.
#[derive(Debug, Clone)]
pub(crate) struct HeldPage {
    /// The subscription the page runs the function of and files its result under, shared with
    /// the scope's entry; a page restored from the store holds one built from its record.
    query: Arc<RemoteSubscription>,
    /// The page's arguments where they are not its subscription's: a page opened after another
    /// carries that page's cursor.
    own_args: Option<Value>,
    /// The scope entry it was opened for.
    pub scope: Arc<str>,
    /// Where it sits among the entry's pages, in byte order: segments of four hex digits, empty
    /// for the page the entry opened. A split's pieces extend the position of the page they split
    /// from, so they sort after it and before whatever followed it.
    pub position: String,
    /// Whether the page holds a result of its own; the entry's result is every page's, in
    /// position order.
    answered: bool,
    end: Option<End>,
    /// docs/spec/sync/pages.yaml, Fingerprint: each row the store holds of the page, or will once
    /// the writes staged for it land, by fingerprint; and the digest of its part.
    prints: Arc<[storage::RemotePrint]>,
    part: Option<String>,
    /// docs/spec/sync/pages.yaml, Owed
    owed: bool,
    /// docs/spec/sync/pages.yaml, Watch: rows whose capability the store refused.
    stale: Vec<[u8; 8]>,
    /// The page's newest result while the store's record of the page is older: boxed, since a
    /// page holds one only until its write lands and every held page carries the field.
    fresh: Option<Box<Fresh>>,
    seam: Option<Value>,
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
        let cursor = skeleton.get("continueCursor")?.as_str()?.to_owned();
        let last = Self::row(&cursor);
        Some(Self { cursor, last })
    }

    /// The row the deployment's `cursor` names: the last field of the index key it spells
    /// (`server/position.ts`), which is the row's `_id`. The cursor, not the items, says where
    /// the page ends: an item that wraps its row, or names several, holds it under a path of
    /// its own, and the device pins the row its own cursor names alike.
    fn row(cursor: &str) -> Option<String> {
        let body = storage::json::object(cursor).ok()?;
        let key = storage::json::array(body.get("k")?.get()).ok()?;
        let field = storage::json::array(key.last()?.get()).ok()?;
        match storage::json::value(field.first()?.get()).ok()? {
            Value::String(row) => Some(row),
            _ => None,
        }
    }
}

/// One page's part of its query's result, as the write staged last for the query carries it:
/// its position, its own result (`None` drops its part), and the subscription of the page, when
/// it answered rows, whose membership holds them.
struct Part {
    id: String,
    position: String,
    result: Option<pull::PullResult>,
    page: Option<String>,
}

/// A page's result the store's record does not hold yet, and the generation of the write that
/// carries it once one is staged: that write landing makes the record hold it. A page whose
/// answer left its part standing writes no part.
#[derive(Debug, Clone, PartialEq)]
struct Fresh {
    result: Option<pull::PullResult>,
    stands: bool,
    generation: Option<u64>,
    /// docs/spec/sync/pages.yaml, Untaken
    stored: Option<Stored>,
}

type Stored = (Arc<[storage::RemotePrint]>, Option<String>, Vec<[u8; 8]>);

impl HeldPage {
    /// Whether the scope entry opened it, rather than a split of the page it opened.
    #[must_use]
    pub(crate) fn primary(&self) -> bool {
        self.position.is_empty()
    }

    fn function(&self) -> &str {
        &self.query.pull_fn
    }

    fn args(&self) -> &Value {
        self.own_args.as_ref().unwrap_or(&self.query.pull_args)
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
            self.own_args = Some(self.query.pull_args.clone());
        }
        self.query = Arc::clone(query);
    }

    /// The page as its query asks it, without the answer it holds: what a new answer replaces.
    fn asked(&self) -> Self {
        Self {
            query: Arc::clone(&self.query),
            own_args: self.own_args.clone(),
            scope: Arc::clone(&self.scope),
            position: self.position.clone(),
            answered: false,
            end: None,
            prints: Arc::clone(&self.prints),
            part: self.part.clone(),
            owed: false,
            stale: self.stale.clone(),
            fresh: None,
            seam: self.seam.clone(),
        }
    }

    /// The page as a `rows` answer that leaves its part standing finds it: its part, and what
    /// it says, as they are.
    fn standing(&self) -> Self {
        Self {
            fresh: None,
            ..self.clone()
        }
    }

    /// The page as an answer leaves it, `result` its own until its write lands.
    fn answer(&mut self, result: Option<pull::PullResult>) {
        self.answered = result.is_some();
        self.end = result.as_ref().and_then(End::of);
        self.part = result.as_ref().and_then(|result| result.hash.clone());
        self.fresh = Some(Box::new(Fresh {
            result,
            stands: false,
            generation: None,
            stored: None,
        }));
    }

    /// The page as the rows of `page` leave it, its part taken out of `page`: each row's
    /// fingerprint the answer carried, or the one the page held it at.
    fn take(&mut self, page: &mut pull::PullPage) {
        if let Some(seam) = page.seam.take() {
            self.seam = Some(seam);
        }
        let mut prints: Vec<_> = if let Some(prints) = &page.prints {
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
        prints.sort_unstable_by_key(|print| print.print);
        prints.dedup_by_key(|print| print.print);
        let stored = (
            std::mem::replace(&mut self.prints, prints.into()),
            self.part.clone(),
            std::mem::take(&mut self.stale),
        );
        self.owed = false;
        match page.result.take() {
            Some(pull::PullPart::Stands) => self.stand(),
            Some(pull::PullPart::Whole(result)) => self.answer(Some(result)),
            None => self.answer(None),
        }
        if let Some(fresh) = &mut self.fresh {
            fresh.stored = Some(stored);
        }
    }

    /// docs/spec/sync/pages.yaml, Fingerprint: the rows the store holds of the page, sorted,
    /// but those a capability refused.
    fn known(&self) -> Vec<u8> {
        self.prints
            .iter()
            .filter(|print| !self.stale.contains(&print.print))
            .flat_map(|print| print.print)
            .collect()
    }

    /// The page's fingerprints, sorted.
    fn printed(&self) -> Vec<u8> {
        self.prints.iter().flat_map(|print| print.print).collect()
    }

    /// Whether `prints`, a span's sorted, are the page's.
    fn prints(&self, prints: &[u8]) -> bool {
        prints.len() == self.prints.len() * 8
            && prints
                .as_chunks::<8>()
                .0
                .iter()
                .zip(self.prints.iter())
                .all(|(print, held)| *print == held.print)
    }

    /// Whether `answer` carries nothing and names the rows the page holds, its part standing.
    fn holds(&self, answer: &PageAnswer) -> bool {
        matches!(answer, PageAnswer::Rows { page, .. }
        if answer.stands()
            && page.changes.is_empty()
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
        let after: ::value::Object = ["edge", "order", "built", "returned", "outlined"]
            .into_iter()
            .filter_map(|name| Some((name.to_owned(), seam.get(name)?.clone())))
            .collect();
        (!after.is_empty()).then_some(Value::Object(after))
    }

    /// The page as a `rows` answer that left its part standing leaves it.
    fn stand(&mut self) {
        self.fresh = Some(Box::new(Fresh {
            result: None,
            stands: true,
            generation: None,
            stored: None,
        }));
    }

    /// Where a later page can continue this one: its continue cursor while it is not done, and
    /// the row its last item is.
    fn end(&self) -> Option<(&str, Option<&str>)> {
        self.end
            .as_ref()
            .map(|end| (end.cursor.as_str(), end.last.as_deref()))
    }

    /// The key [`Self::asks`] names alike: `function \0` the arguments but `paginationOpts`.
    fn kin(&self) -> String {
        Self::kin_of(self.function(), self.args())
    }

    fn kin_of(function: &str, args: &Value) -> String {
        let mut key = format!("{function}\0");
        match args {
            Value::Object(fields) => storage::json::write(
                &Value::Object(
                    fields
                        .iter()
                        .filter(|(key, _)| *key != PAGINATION)
                        .map(|(key, value)| (key.to_owned(), value.clone()))
                        .collect(),
                ),
                &mut key,
            ),
            args => storage::json::write(args, &mut key),
        }
        key
    }

    /// docs/spec/sync/pages.yaml, Predicted
    fn predicted(&self) -> Option<Value> {
        let Some(Value::Object(seam)) = &self.seam else {
            return None;
        };
        let predicted: ::value::Object = ["built", "returned", "outlined"]
            .into_iter()
            .filter_map(|name| match seam.get(name)? {
                Value::Array(fields) if fields.is_empty() => None,
                fields => Some((name.to_owned(), fields.clone())),
            })
            .collect();
        (!predicted.is_empty()).then_some(Value::Object(predicted))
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
    First {
        predicted: Option<Value>,
    },
    After {
        seam: Option<Value>,
        args: Value,
    },
    Lone {
        args: Value,
        boundary: Option<Value>,
        wants: Endpoint,
        predicted: Option<Value>,
    },
    Orphan,
}

/// A page request on the wire: the era it went under, and what its answer continues.
struct Asking {
    era: i64,
    then: Then,
}

/// What a page request's answer continues.
enum Then {
    /// A retired replica is removed: its record leaves the store.
    Remove { bytes: Vec<u8> },
    /// Every page one read opens, in the order it named them, and how many answers each of the
    /// read's groups names, one group an open: an open past the last group is one the read had no
    /// room for.
    Open {
        opens: Vec<HeldPage>,
        groups: Vec<usize>,
    },
    /// A re-run of `page_id`, read by `embedded:pull`.
    Rerun { page_id: Arc<str> },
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
            Self::Idle
            | Self::Reconcile(Stage::Retire(_) | Stage::Open(_))
            | Self::Advance(None) => 0,
        }
    }
}

/// A reconcile's stages, in order: the retired replicas removed, entries without a page opened,
/// and the watches taken up, until nothing rebased or reopened.
enum Stage {
    Retire(ReplicaId),
    Open(Opening),
    Take(Work),
}

/// An open pass: the entries ready to open, those waiting on a page no held page offers yet, and,
/// once none is ready, the later pages it opens alone or leaves orphaned.
struct Opening {
    ready: VecDeque<Arc<str>>,
    waiting: Vec<Arc<str>>,
    late: Option<VecDeque<Arc<str>>>,
}

/// A page an open reads: the page it holds once answered, the open as the request names it, and
/// the pin its entry is opened at.
type Opened = (HeldPage, Value, String);

/// The opens one read gathers, as many as Convex takes as one function's arguments.
struct Batch {
    opens: Vec<HeldPage>,
    values: Vec<Value>,
    pins: Vec<String>,
    used: usize,
    room: usize,
}

impl Batch {
    fn open(session: &Session, era: i64) -> RemoteResult<Self> {
        let replica = session.replica()?;
        let frame = PageRequest::Open { opens: Vec::new() }.args(
            &session.config.runtime,
            replica.as_str(),
            era,
        )?;
        Ok(Self {
            opens: Vec::new(),
            values: Vec::new(),
            pins: Vec::new(),
            used: 0,
            room: Limits::FUNCTION_ARGUMENT_BYTES
                .saturating_sub(Value::Array(vec![Value::Object(frame)]).size()),
        })
    }

    /// Adds `opened`, unless the read is full; the entry it opens when it is.
    fn add(&mut self, (held, value, pin): Opened) -> Result<(), Arc<str>> {
        let used = self.used + value.size();
        if !self.values.is_empty() && (self.values.len() == Limits::ARRAY_ITEMS || used > self.room)
        {
            return Err(held.scope);
        }
        self.used = used;
        self.values.push(value);
        self.pins.push(pin);
        self.opens.push(held);
        Ok(())
    }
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
struct Standing {
    /// Its first page's rows are in the store.
    landed: bool,
    /// Its pages the deployment has not answered yet.
    pending: usize,
    /// Why it is held back, when it is.
    back: Option<Mark>,
}

impl Standing {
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
    /// opened again only on a reconnect or a rebase.
    Withheld,
    /// Withheld, and asked for again by a reconnect: its refusal stands until a page is held, and
    /// a read refused again withholds it with no second report.
    Reasked,
}

#[derive(Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent lifecycle facts: restored, scoped, and what a turn owes"
)]
pub(crate) struct RowsLane {
    pub pages: BTreeMap<Arc<str>, HeldPage>,
    /// Each entry's pages by `scope \0 position`, so an entry's pages are one ordered range.
    entries: BTreeMap<(Arc<str>, String), Arc<str>>,
    pub era: i64,
    restored: bool,
    /// The pages whose rows the store holds: restored, or written since.
    landed: BTreeSet<Arc<str>>,
    /// Where each scope entry stands, by key: exactly the scope's keys.
    standings: BTreeMap<Arc<str>, Standing>,
    /// The entries of `standings` waiting on their first page, and those held back.
    waiting: usize,
    refused: usize,
    /// Scope entries that hold no page and are to open one: none failed, orphaned or invalid.
    opening: BTreeSet<Arc<str>>,
    /// Later pages whose cursor continues no held page, and those waiting on a pending page of
    /// their query: opened again once a page a later page can open after is held.
    orphans: BTreeSet<Arc<str>>,
    /// Held pages still pending their first answer, by `function` and page id: a later page of
    /// the same query waits on one rather than being orphaned.
    pendings: BTreeSet<(String, Arc<str>)>,
    /// Whether the scope was ever written.
    scoped: bool,
    /// While the lane opens the scope, the entries waiting on an endpoint no held page offers
    /// yet, by that endpoint, and those a page held since offers it to: holding a page wakes its
    /// dependents alone, so opening a chain never rescans every waiting entry.
    blocked: BTreeMap<Endpoint, Vec<Arc<str>>>,
    unblocked: Vec<Arc<str>>,
    /// The entries a scope written this session named. Only such an entry's leaving closes its
    /// pages: a page restored at open stays held, its rows kept, until the app subscribes to its
    /// query and drops it again.
    subscribed: BTreeSet<Arc<str>>,
    /// docs/spec/sync/pages.yaml, `CatchUp`
    dormant: BTreeSet<Arc<str>>,
    woken: Vec<String>,
    lulled: Vec<Arc<str>>,
    /// Refusals begun (with why) or ended (`None`) since the turn last reported them, by entry.
    refusals: BTreeMap<Arc<str>, Option<Refused>>,
    /// Entries whose first page landed since the turn last reported them: a host holding an entry
    /// anew learns its retained result is the deployment's copy again, changed or not.
    stood: BTreeSet<Arc<str>>,
    /// Each held page a later page can open after, by `function \0 continue cursor`.
    ends: BTreeSet<(String, Arc<str>)>,
    /// The same pages by `function \0 row id` of their last item, for a later page named by the
    /// row its local cursor stands after.
    lasts: BTreeSet<(String, Arc<str>)>,
    /// Each held page naming the fields its runs read, by [`HeldPage::kin`].
    kin: BTreeSet<(String, Arc<str>)>,
    /// The fields the last page held of each function named, by function.
    last: BTreeMap<String, Value>,
    /// Held pages whose newest result the store's record does not hold yet.
    fresh: BTreeSet<Arc<str>>,
    /// Each page the store refused, by entry and position, read whole again since and not yet
    /// landed.
    rereading: BTreeSet<(Arc<str>, String)>,
    /// How many held pages file their result under each key, and the keys a page or a scope
    /// entry left or went from since a sweep: a retained result nothing reads is deleted (`sweep`).
    filed: BTreeMap<ResultKey, usize>,
    unread: BTreeSet<String>,
    /// The lane's own page request on the wire, and the pass it belongs to; a
    /// reconcile asked for while one is under way runs once it ends.
    asking: Option<Asking>,
    /// The interactive reads on the wire beside it, each with its continuation, by the number each went
    /// under (docs/spec/sync/pages.yaml, Order).
    ahead: BTreeMap<u64, Asking>,
    fronts: u64,
    /// The interactive read a cut left entries behind, which go once it answers
    /// (docs/spec/sync/pages.yaml, Cut).
    cut: Option<u64>,
    /// The reads answered, each numbering the snapshots its disclosures opened.
    reads: u64,
    pass: Pass,
    owed: bool,
    /// Each held page whose answer the store refused even after a whole re-read, with the
    /// fingerprints and part digest it refused (docs/spec/queries/watches.yaml, `StoreRefused`).
    refusing: BTreeMap<Arc<str>, (Vec<u8>, Option<String>)>,
    /// docs/spec/queries/watches.yaml, `StoreRefused`: `rows` answers naming a row the device
    /// does not hold.
    desynced: Vec<(Arc<str>, RemoteError)>,
    /// The deployment time each held page's landed answer was read at, by page, and the same
    /// pages ordered by it: the earliest is the time every held page has answered at or after.
    answered: BTreeMap<Arc<str>, Timestamp>,
    answered_order: BTreeSet<(Timestamp, Arc<str>)>,
    /// Held pages whose span's latest answer the store holds, which `answered_order` leaves out:
    /// each stands at every transition since, however long ago it last changed, since Convex
    /// sends a query's result only when it changes.
    current: BTreeSet<Arc<str>>,
    /// Whether history that went stale dropped pages the turn must open again.
    reopening: bool,
    /// The commit of the newest push the deployment answered. A span's answer from before it
    /// does not hold the writes that push settled on the device, so it is taken up only once the
    /// results reach it, as Convex's client holds a mutation's result until a transition does.
    pushed: Option<Timestamp>,
    /// Pages whose span split, or that are pending, that no re-run has taken up yet.
    backlog: Backlog,
    /// docs/spec/queries/watches.yaml, Behind
    behind: bool,
    /// Each held page's span while the replica watches its pages, by page, and the pages each
    /// span's query, and each `rows` read's, answers for: pages holding one span share it.
    watches: BTreeMap<Arc<str>, PageWatch>,
    watching: BTreeMap<QueryId, BTreeSet<Arc<str>>>,
    fetching: BTreeMap<QueryId, BTreeSet<Arc<str>>>,
    /// The function and retained result of each open a subscribed read names, by its query.
    opened: BTreeMap<QueryId, Vec<(String, String)>>,
    /// docs/spec/sync/hosted.yaml, Printed
    rereads: BTreeMap<QueryId, Arc<str>>,
    reprinted: BTreeMap<Arc<str>, Vec<String>>,
    /// docs/spec/sync/hosted.yaml, Printed
    printed: BTreeSet<Arc<str>>,
    /// Held pages not yet watched, and watched pages no longer held: what the next subscribe
    /// changes, so it costs the pages that came and went, never every page held.
    unwatched: BTreeSet<Arc<str>>,
    unheld: BTreeSet<Arc<str>>,
    /// Watched pages whose latest answer may not be taken up yet: those whose result is newer
    /// than `seen`, the newest result stamp the lane has looked through, and those whose answer a
    /// turn has yet to record as taken.
    untaken: BTreeSet<Arc<str>>,
    /// The watched pages in `untaken`'s place whose answer is fenced by the newest push, woken once
    /// the results reach it. A turn never looks at them again before.
    fenced: BTreeSet<(Timestamp, Arc<str>)>,
    seen: u64,
    /// The store subscriptions of pages held at an era the deployment has left, dropped for
    /// history that went stale, or closed. Their rows stay until every scope entry holds a page
    /// again, whose writes are staged ahead of the release, so neither a rebase, a restart nor a
    /// query swapped for another in one scope write takes a row out from under the page that
    /// discloses it next.
    superseded: Vec<String>,
    /// Superseded pages whose records still stand: each is forgotten (`RemoteWrite::Supersede`)
    /// before any page write staged after it, so a restart restores only the live pages.
    superseding: Vec<String>,
    /// The replica whose store this lane last took up retired replicas for.
    retiring: Option<String>,
    /// Whether a rebase superseded the pages since the turn last opened what the scope holds.
    rebased: bool,
    /// The pin each entry's pages were opened at, by entry, as `pin` renders it. An entry restored
    /// from the store is absent until its pages are checked against its pin.
    pins: BTreeMap<Arc<str>, String>,
    /// Entries whose pin moved, or whose restored pages are not yet checked against it.
    repinning: BTreeSet<Arc<str>>,
    /// The entries whose page an application waits on, opened ahead of the lane's own reads.
    front: Front,
}

impl RowsLane {
    /// The page the sync query `query` answers for, a span's or a `rows` read's, its application
    /// function and retained result.
    pub(crate) fn watched_page(&self, query: QueryId) -> Option<(Arc<str>, (String, String))> {
        let page_id = self
            .watching
            .get(&query)
            .or_else(|| self.fetching.get(&query))?
            .first()?;
        Some((Arc::clone(page_id), self.page_of(page_id)?))
    }

    /// Whether the latest answer of `query` prints `lines` for `page_id`
    /// (docs/spec/sync/hosted.yaml, Printed).
    pub(crate) fn prints(
        &mut self,
        query: QueryId,
        page_id: &str,
        base: &SyncClient,
        lines: &[String],
    ) -> bool {
        if self.fetching.contains_key(&query) {
            return false;
        }
        let held = self.pages.get(page_id).map(HeldPage::printed);
        let Some(watch) = self.watches.get_mut(page_id) else {
            return true;
        };
        if let Some(lines) = self.reprinted.remove(page_id) {
            watch.printed = Some(lines);
        }
        let stands = match base.latest_results().get(&watch.subscriber_id) {
            Some(FunctionResult::Value(value)) => matches!(
                Span::decode(value.clone(), page_id),
                Ok(Spanned::Prints { prints, .. }) if Some(&prints) == held.as_ref()
            ),
            _ => false,
        };
        let same = watch.printed.as_deref() == Some(lines);
        if !same {
            watch.printed = Some(lines.to_vec());
        }
        !(stands && (same || (watch.opened && watch.taken.is_none())))
    }

    /// The application function and retained result of each open the read `query` names.
    pub(crate) fn opens_of(&self, query: QueryId) -> Option<&[(String, String)]> {
        self.opened.get(&query).map(Vec::as_slice)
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

    fn hold(&mut self, page_id: Arc<str>, page: HeldPage) {
        if let Some(held) = self.pages.remove(&page_id) {
            self.unmark(&page_id, &held);
            self.unfile(held.result_key());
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
            let landed = self.landed.contains(&page_id);
            self.mark(&page.scope, Mark::Landed, landed);
        }
        self.entries.insert(
            (Arc::clone(&page.scope), page.position.clone()),
            Arc::clone(&page_id),
        );
        if page.fresh.is_some() {
            self.fresh.insert(Arc::clone(&page_id));
        }
        let dormant = !self.subscribed.contains(&page.scope);
        if dormant {
            self.dormant.insert(Arc::clone(&page_id));
        } else if self.dormant.remove(&page_id) {
            self.woken.push(Self::key(&page_id));
        }
        if !page.answered && !dormant {
            self.pendings
                .insert((page.function().to_owned(), Arc::clone(&page_id)));
            self.pend(&page.scope, true);
        }
        if let Some(predicted) = page.predicted() {
            self.kin.insert((page.kin(), Arc::clone(&page_id)));
            self.last.insert(page.function().to_owned(), predicted);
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
        // A pending page is re-run, never spanned (docs/spec/sync/pages.yaml, Watch).
        if !dormant {
            let watch = self.watches.get(&page_id);
            let moved =
                watch.is_some_and(|watch| watch.seam != page.seam || watch.owed != page.owed);
            if moved || (watch.is_some() && !page.answered) {
                self.unheld.insert(Arc::clone(&page_id));
            }
            if !page.answered {
                self.backlog.push_back(Arc::clone(&page_id));
            } else if watch.is_none() || moved {
                self.unwatched.insert(Arc::clone(&page_id));
            }
        }
        self.pages.insert(page_id, page);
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

    /// Drops a held page; an entry in the scope left with no page opens one again.
    fn forget(&mut self, page_id: &str) -> Option<HeldPage> {
        self.dormant.remove(page_id);
        self.landed.remove(page_id);
        if let Some((page_id, at)) = self.answered.remove_entry(page_id) {
            self.answered_order.remove(&(at, page_id));
        }
        self.current.remove(page_id);
        self.printed.remove(page_id);
        let (page_id, held) = self.pages.remove_entry(page_id)?;
        let page_id = &page_id;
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
            self.opening.insert(Arc::clone(&held.scope));
        }
        Some(held)
    }

    /// docs/spec/sync/pages.yaml, Closing
    fn lull(&mut self, key: &str) {
        if !self.subscribed.remove(key) {
            return;
        }
        let pages = self
            .entry_pages(key)
            .map(|(_, page_id)| Arc::clone(page_id))
            .collect::<Vec<_>>();
        for page_id in pages {
            self.sleep(&page_id);
        }
    }

    fn sleep(&mut self, page_id: &Arc<str>) {
        if let Some(page) = self.forget(page_id) {
            let orphans = std::mem::take(&mut self.orphans);
            self.landed.insert(Arc::clone(page_id));
            self.hold(Arc::clone(page_id), page);
            self.orphans = orphans;
            self.lulled.push(Arc::clone(page_id));
        }
    }

    /// The store subscriptions of the pages left since the last call that still sleep.
    pub(crate) fn lulled(&mut self) -> Vec<String> {
        std::mem::take(&mut self.lulled)
            .into_iter()
            .filter(|page_id| self.dormant.contains(page_id))
            .map(|page_id| Self::key(&page_id))
            .collect()
    }

    /// Whether the store subscription `key` holds a page a client of the store watches.
    pub(crate) fn awake(&self, key: &str) -> bool {
        Self::page_id(key).is_some_and(|page_id| {
            self.pages.contains_key(page_id) && !self.dormant.contains(page_id)
        })
    }

    /// The scope's own key for the entry `key`, which every set of entries shares.
    fn entry_key(&self, key: &str) -> Arc<str> {
        self.standings
            .get_key_value(key)
            .map_or_else(|| Arc::from(key), |(key, _)| Arc::clone(key))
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
        if after.landed && !before.landed {
            self.stood.insert(self.entry_key(key));
        }
        self.count(Some(before), Some(after));
        if before.refuses() && !after.refuses() {
            self.refusals.insert(self.entry_key(key), None);
        }
        if matches!(mark, Mark::Failed | Mark::Withheld) && on {
            self.opening.remove(key);
        }
        changed
    }

    /// Counts one more, or one fewer, of an entry's pages pending.
    fn pend(&mut self, key: &str, on: bool) {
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

    /// Takes up a scope write: entries it released let go of their pages, whose store keys it
    /// answers for their records to be marked closing (docs/spec/sync/pages.yaml, Held), and
    /// entries it held open theirs or reopen them at a moved pin. An entry no scope of this session
    /// named, restored at open, is not one that left. Costs the entries the write names, never the
    /// scope held.
    pub(crate) fn rescope(
        &mut self,
        (released, left): (&BTreeSet<Arc<str>>, &BTreeSet<Arc<str>>),
        held: &BTreeSet<Arc<str>>,
        pulls: &mut PullLane,
    ) -> Vec<String> {
        let scope = &mut pulls.scope;
        self.scoped = true;
        self.unread.append(&mut scope.unread());
        let mut dropped = Vec::new();
        for key in released.iter().chain(left) {
            let standing = self.standings.remove(key);
            self.count(standing, None);
            self.opening.remove(key);
            self.front.remove(key);
            self.orphans.remove(key);
            self.unreread(key);
            self.repinning.remove(key);
        }
        for key in left {
            self.lull(key);
        }
        for key in released {
            self.pins.remove(key);
            // The key stays named: pages of it that restore finds later are let go of there.
            if self.subscribed.contains(key) {
                let pages = self
                    .entry_pages(key)
                    .map(|(_, page_id)| Arc::clone(page_id))
                    .collect::<Vec<_>>();
                for page_id in pages {
                    let key = Self::key(&page_id);
                    if self.forget(&page_id).is_some() {
                        self.superseded.push(key.clone());
                    }
                    dropped.push(key);
                }
            }
        }
        for key in held {
            let Some(subscription) = scope.get(key) else {
                continue;
            };
            if self.subscribed.insert(Arc::clone(key)) {
                self.rouse(key);
            }
            if self.pins.get(key) != Some(&Self::pin(subscription)) {
                self.repinning.insert(Arc::clone(key));
            }
            let rekeyed: Vec<Arc<str>> =
                self.entry_pages(key)
                    .filter(|(_, page_id)| {
                        !self.asks(page_id)
                            && self.pages.get(&**page_id).is_some_and(|page| {
                                page.result_key() != subscription.result_cache_key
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
            let standing = Standing {
                landed: self
                    .entries
                    .get(&(Arc::clone(key), String::new()))
                    .is_some_and(|page_id| self.landed.contains(page_id)),
                pending: self
                    .entry_pages(key)
                    .filter(|(_, page_id)| {
                        self.pages
                            .get(&**page_id)
                            .is_some_and(|page| !page.answered)
                    })
                    .count(),
                back: (!subscription.paged()).then_some(Mark::Invalid),
            };
            self.count(None, Some(standing));
            if standing.landed {
                self.stood.insert(Arc::clone(key));
            }
            self.standings.insert(Arc::clone(key), standing);
            if !standing.opens() {
                self.refusals.insert(
                    Arc::clone(key),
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
                self.opening.insert(Arc::clone(key));
                self.front.push(key);
            }
        }
        dropped
    }

    /// docs/spec/sync/pages.yaml, `CatchUp`
    fn rouse(&mut self, key: &str) {
        let dormant = self
            .entry_pages(key)
            .filter(|(_, page_id)| self.dormant.contains(*page_id))
            .map(|(_, page_id)| Arc::clone(page_id))
            .collect::<Vec<_>>();
        for page_id in dormant {
            if let Some(page) = self.pages.get(&page_id).cloned() {
                self.landed.remove(&page_id);
                self.hold(page_id, page);
            }
        }
    }

    pub(crate) fn woken(&mut self) -> Vec<String> {
        std::mem::take(&mut self.woken)
    }

    fn unmark(&mut self, page_id: &Arc<str>, held: &HeldPage) {
        let entry = (Arc::clone(&held.scope), held.position.clone());
        if self
            .entries
            .get(&entry)
            .is_some_and(|holder| holder == page_id)
        {
            self.entries.remove(&entry);
        }
        self.fresh.remove(page_id);
        if !held.answered {
            self.pendings
                .remove(&(held.function().to_owned(), Arc::clone(page_id)));
            self.pend(&held.scope, false);
        }
        self.kin.remove(&(held.kin(), Arc::clone(page_id)));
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
                    predicted: self.predicted(subscription),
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
            return Start::First {
                predicted: self.predicted(subscription),
            };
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
                predicted: self.predicted(subscription),
            },
        }
    }

    /// docs/spec/sync/pages.yaml, Predicted
    fn predicted(&self, subscription: &RemoteSubscription) -> Option<Value> {
        let kin = HeldPage::kin_of(&subscription.pull_fn, &subscription.pull_args);
        let held = Self::marked(&self.kin, &kin)
            .find_map(|page_id| self.pages.get(&**page_id)?.predicted());
        held.or_else(|| self.last.get(&subscription.pull_fn).cloned())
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
    fn failed(&self, entry: &str) -> bool {
        self.standings
            .get(entry)
            .is_some_and(|standing| standing.back == Some(Mark::Failed))
    }

    /// The pages of `scope`, in position order.
    fn entry_pages(&self, scope: &str) -> impl Iterator<Item = (&String, &Arc<str>)> {
        let scope = Arc::<str>::from(scope);
        self.entries
            .range((
                Bound::Included((Arc::clone(&scope), String::new())),
                Bound::Unbounded,
            ))
            .take_while(move |((entry, _), _)| *entry == scope)
            .map(|((_, position), page_id)| (position, page_id))
    }

    /// The position a split's `index`th piece of the page at `position` takes: after it, and
    /// before the next page of its entry, which may be a piece of an earlier split of it. The
    /// entry's last page places its pieces beside it, so a chain of pending pages, each the last
    /// piece of the one before, keeps positions of one length.
    fn piece(&self, scope: &Arc<str>, position: &str, index: usize) -> String {
        let after = (Arc::clone(scope), position.to_owned());
        let following = self
            .entries
            .range((Bound::Excluded(after), Bound::Unbounded))
            .next()
            .filter(|((entry, _), _)| entry == scope)
            .map(|((_, following), _)| following.as_str());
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
            self.era = first.era;
        }
        for page in held {
            let Some(page_id) = Self::page_id(&page.subscription) else {
                continue;
            };
            if page.era != self.era {
                self.superseding.push(page.subscription.clone());
                self.superseded.push(page.subscription);
                continue;
            }
            // docs/spec/sync/pages.yaml, Held
            if page.closing
                || !self.standings.contains_key(page.scope.as_str())
                    && self.subscribed.contains(page.scope.as_str())
            {
                self.superseded.push(page.subscription);
                continue;
            }
            let page_id = Arc::<str>::from(page_id);
            self.landed.insert(Arc::clone(&page_id));
            let held = HeldPage {
                query: Arc::new(RemoteSubscription {
                    pull_fn: page.function,
                    pull_args: page.args,
                    result_cache_key: page.result_key,
                    cursor: None,
                    end: None,
                }),
                own_args: None,
                scope: Arc::from(page.scope),
                position: page.position,
                answered: page.answered,
                end: page.cursor.map(|cursor| End {
                    cursor,
                    last: page.last,
                }),
                prints: page.prints,
                part: page.part,
                owed: page.owed,
                stale: Vec::new(),
                fresh: None,
                seam: page.seam,
            };
            self.hold(page_id, held);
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
                None => Self::release(pulls, key),
            }
        }
        self.superseded.extend(orphaned);
        self.supersede(session, pulls)?;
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
        let page_id = &self.page_key(page_id);
        let Some(held) = self.pages.get(page_id) else {
            return Ok(());
        };
        let scope = Arc::clone(&held.scope);
        if self.entry_pages(&scope).nth(1).is_none() {
            self.forget(page_id);
            Self::release(pulls, Self::key(page_id));
            // A take opens nothing: only a reconcile opens the entry.
            self.reopen(scope);
            return Ok(());
        }
        let mut held = held.asked();
        held.prints = Arc::from([]);
        held.answer(None);
        let part = Part {
            id: page_id.to_string(),
            position: held.position.clone(),
            result: None,
            page: None,
        };
        self.unask(session, page_id);
        self.hold(Arc::clone(page_id), held);
        let generation = self.stage(
            session,
            pulls,
            page_id,
            Self::empty(),
            vec![part],
            (true, None),
        )?;
        if let Some(fresh) = self
            .pages
            .get_mut(page_id)
            .and_then(|page| page.fresh.as_mut())
        {
            fresh.generation = Some(generation);
        }
        Ok(())
    }

    /// docs/spec/queries/watches.yaml, `StoreRefused`
    pub(crate) fn refuse(
        &mut self,
        session: &mut Session,
        pulls: &mut PullLane,
        page_id: &str,
        error: &RemoteError,
    ) -> RemoteResult<()> {
        let page_id = &self.page_key(page_id);
        let Some(held) = self.pages.get(page_id) else {
            return Ok(());
        };
        let scope = Arc::clone(&held.scope);
        if !self.refusing.contains_key(page_id)
            && self
                .rereading
                .insert((Arc::clone(&scope), held.position.clone()))
        {
            return self.discard(session, pulls, page_id);
        }
        self.refusing
            .entry(page_id.to_owned())
            .or_insert_with(|| (held.printed(), held.part.clone()));
        self.unask(session, page_id);
        if self.mark(&scope, Mark::Failed, true) {
            self.refusals.insert(scope, Some(error.cause().into()));
        }
        let Some(mut held) = self.pages.get(page_id).map(HeldPage::asked) else {
            return Ok(());
        };
        let position = held.position.clone();
        held.prints = Arc::from([]);
        held.answer(Some(Self::nothing()));
        let result = held.fresh.as_mut().and_then(|fresh| fresh.result.take());
        self.hold(Arc::clone(page_id), held);
        let part = Part {
            id: page_id.to_string(),
            position,
            result,
            page: None,
        };
        let generation = self.stage(
            session,
            pulls,
            page_id,
            Self::empty(),
            vec![part],
            (true, None),
        )?;
        if let Some(fresh) = self
            .pages
            .get_mut(page_id)
            .and_then(|page| page.fresh.as_mut())
        {
            fresh.generation = Some(generation);
        }
        Ok(())
    }

    /// Holds `scope`'s entry back on a refused open (docs/spec/sync/pages.yaml, Withheld): its
    /// refusal reported once, and nothing asked for it again until the session connects again or
    /// the deployment rebases, never on a clock.
    fn withhold(&mut self, scope: Arc<str>, why: Refused) {
        let reasked = self
            .standings
            .get(&scope)
            .is_some_and(|standing| standing.back == Some(Mark::Reasked));
        if self.mark(&scope, Mark::Withheld, true) && !reasked {
            self.refusals.insert(scope, Some(why));
        }
    }

    /// Lets go of the entry's first refusals: a page opened again at their positions is another.
    fn unreread(&mut self, entry: &Arc<str>) {
        let reread = self
            .rereading
            .range((Arc::clone(entry), String::new())..)
            .take_while(|(held, _)| held == entry)
            .cloned()
            .collect::<Vec<_>>();
        for page in reread {
            self.rereading.remove(&page);
        }
    }

    /// Opens an entry that may open and holds no page again on the turn's pass.
    fn reopen(&mut self, scope: Arc<str>) {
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

    /// docs/spec/sync/pages.yaml, Moved
    pub(crate) fn reprints(&self, key: &str, from: [u8; 8]) -> bool {
        let Some(page_id) = Self::page_id(key) else {
            return false;
        };
        self.pages.get(page_id).is_some_and(|held| {
            held.fresh.is_none()
                && held.stale.is_empty()
                && self.landed.contains(page_id)
                && !self.refusing.contains_key(page_id)
                && self
                    .watches
                    .get(page_id)
                    .is_none_or(|watch| watch.fetch.is_none())
                && held
                    .prints
                    .binary_search_by(|print| print.print.cmp(&from))
                    .is_ok()
        })
    }

    /// docs/spec/sync/pages.yaml, Moved
    pub(crate) fn reprinted(&mut self, reprinted: &[storage::Reprint]) {
        for moved in reprinted {
            let Some(held) =
                Self::page_id(&moved.subscription).and_then(|id| self.pages.get_mut(id))
            else {
                continue;
            };
            let mut prints = held.prints.to_vec();
            if let Ok(at) = prints.binary_search_by(|print| print.print.cmp(&moved.from)) {
                prints[at].print = moved.to;
                prints.sort_unstable_by_key(|print| print.print);
                held.prints = prints.into();
            }
        }
    }

    /// A page write committed: the write staged as `generation`.
    pub(crate) fn landed(&mut self, key: &str, read_at: Option<Timestamp>, generation: u64) {
        let Some(page_id) = Self::page_id(key) else {
            return;
        };
        let page_id = &self.page_key(page_id);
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
        self.stood(page_id, read_at);
    }

    /// `page_id` holds what its span answered at `read_at`: the page has landed, and has
    /// answered at that deployment time.
    fn stood(&mut self, page_id: &str, read_at: Option<Timestamp>) {
        let Some(page) = self.pages.get(page_id) else {
            return;
        };
        if let Some(at) = read_at.filter(|_| !self.dormant.contains(page_id)) {
            let id = self.page_key(page_id);
            if let Some(before) = self.answered.insert(Arc::clone(&id), at) {
                self.answered_order.remove(&(before, Arc::clone(&id)));
            }
            if !self.current.contains(page_id) {
                self.answered_order.insert((at, id));
            }
        }
        let entry = Arc::clone(&page.scope);
        let scope = page.primary().then(|| Arc::clone(&page.scope));
        // A refused page's cleared part landing is not its rows landing.
        if !self.refusing.contains_key(page_id) {
            if page.answered {
                self.rereading
                    .remove(&(Arc::clone(&entry), page.position.clone()));
            }
            if self.failed(&entry)
                && !self
                    .entry_pages(&entry)
                    .any(|(_, page_id)| self.refusing.contains_key(page_id))
            {
                self.mark(&entry, Mark::Failed, false);
            }
        }
        self.landed.insert(self.page_key(page_id));
        if let Some(scope) = scope {
            self.mark(&scope, Mark::Landed, true);
        }
    }

    /// A page write the store took nothing of: its answer was read before a delete this replica
    /// has settled since, so the page is read again (docs/spec/sync/pages.yaml, Untaken).
    pub(crate) fn stale(&mut self, key: &str, generation: u64) {
        let Some(page_id) = Self::page_id(key) else {
            return;
        };
        let page_id = &self.page_key(page_id);
        if let Some(page) = self.pages.get_mut(page_id) {
            if let Some((prints, part, stale)) = page
                .fresh
                .as_mut()
                .filter(|fresh| fresh.generation == Some(generation))
                .and_then(|fresh| fresh.stored.take())
            {
                (page.prints, page.part, page.stale) = (prints, part, stale);
            }
        }
        if self.pages.contains_key(page_id) {
            self.backlog.push_back(page_id.to_owned());
        }
    }

    /// Scope entries still waiting on their first page, and those held back.
    #[must_use]
    pub(crate) fn pending(&self) -> (usize, usize) {
        (self.waiting, self.refused)
    }

    /// The lane's work the deployment has yet to see through: a page request on the wire, each
    /// `rows` read, each page to re-run, queued or held by the pass, and, until the results reach
    /// the newest push's commit, the transition after it, as Convex's client counts a mutation in
    /// flight until a transition reaches its commit. A
    /// scope entry with no page, or with a page the deployment has not answered, counts in
    /// `pending`.
    #[must_use]
    pub(crate) fn owing(&self, session: &Session) -> usize {
        usize::from(self.asking.is_some())
            + self.ahead.len()
            + self.fetching.len()
            + self.backlog.len()
            + self.pass.owed()
            + usize::from(self.pushed > Some(session.base.version().ts))
    }

    /// Whether the store took on `replica` while this session runs and the lane has not taken it
    /// up yet: its pages open again under it, and the one it left is removed, on the next turn.
    #[must_use]
    pub(crate) fn retiring(&self, replica: &str) -> bool {
        self.retiring.as_deref().is_some_and(|held| held != replica)
    }

    /// Whether a span holds a result, a `rows` read is on the wire, or a page waits on a re-run,
    /// that this lane has not taken up.
    #[must_use]
    pub(crate) fn unobserved(&self, session: &Session) -> bool {
        let results = session.base.latest_results();
        !self.backlog.is_empty()
            || !self.fetching.is_empty()
            || results
                .since(self.seen)
                .any(|query| self.watching.contains_key(&query))
            || !self.fenced.is_empty()
            || self.untaken.iter().any(|page_id| {
                self.watches.get(&**page_id).is_some_and(|watch| {
                    results
                        .stamp(&watch.subscriber_id)
                        .is_some_and(|latest| Some(latest) != watch.taken)
                })
            })
    }

    pub(crate) fn clear(&mut self, session: &mut Session) {
        for watch in std::mem::take(&mut self.watches).into_values() {
            session.base.unsubscribe(watch.subscriber_id);
            if let Some(fetch) = watch.fetch {
                session.base.unsubscribe(fetch.subscriber_id);
            }
        }
        for page_id in std::mem::take(&mut self.current) {
            if let Some(at) = self.answered.get(&page_id) {
                self.answered_order.insert((*at, page_id));
            }
        }
        self.watching.clear();
        self.fetching.clear();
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
            if page.answered {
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
            Some(Asking { then: Then::Rerun { page_id: asked, .. }, .. }) if **asked == *page_id
        )
    }

    /// The session connected again, which runs every query again as Convex's client does: each
    /// page the store refused is read whole once more.
    pub(crate) fn reconnected(&mut self, scope: &Scope) {
        for page_id in std::mem::take(&mut self.refusing).into_keys() {
            self.backlog.push_back(page_id);
        }
        let mut rekeying = self
            .pages
            .iter()
            .filter(|(page_id, page)| {
                scope
                    .get(&page.scope)
                    .is_some_and(|entry| entry.result_cache_key != page.result_key())
                    && !self.asks(page_id)
            })
            .map(|(page_id, page)| {
                (
                    Arc::clone(&page.scope),
                    page.position.clone(),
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
            if standing.back == Some(Mark::Withheld) {
                standing.back = Some(Mark::Reasked);
                self.opening.insert(Arc::clone(key));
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
        if self.answered.len() + self.dormant.len() != self.pages.len() {
            return None;
        }
        Some(
            self.answered_order
                .first()
                .map_or(latest, |(at, _)| (*at).min(latest)),
        )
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
            && !self.rebased
            && self.repinning.is_empty()
            && self.landed.len() == self.pages.len()
            && !self.unobserved(session)
    }

    /// The deployment answers at `era` (docs/spec/sync/pages.yaml, Stateless): every page held is
    /// superseded, and each scope entry opens a page again there.
    fn rebase(&mut self, session: &mut Session, era: i64) {
        self.era = era;
        let pages = std::mem::take(&mut self.pages);
        let keys = pages
            .values()
            .map(|page| page.result_key().to_owned())
            .collect::<Vec<_>>();
        for key in keys {
            self.unfile(&key);
        }
        let pages = pages
            .into_keys()
            .map(|page_id| Self::key(&page_id))
            .collect::<Vec<_>>();
        self.superseding.extend(pages.iter().cloned());
        self.superseded.extend(pages);
        self.entries.clear();
        self.ends.clear();
        self.lasts.clear();
        self.kin.clear();
        self.fresh.clear();
        self.pendings.clear();
        self.landed.clear();
        self.dormant.clear();
        self.orphans.clear();
        self.rereading.clear();
        self.opening.clear();
        self.waiting = 0;
        self.refused = 0;
        for (key, standing) in &mut self.standings {
            let before = *standing;
            *standing = Standing {
                landed: false,
                pending: 0,
                back: standing.back.filter(|back| *back == Mark::Invalid),
            };
            if before.refuses() && !standing.refuses() {
                self.refusals.insert(Arc::clone(key), None);
            }
            if standing.opens() {
                self.waiting += 1;
                self.opening.insert(Arc::clone(key));
            } else {
                self.refused += 1;
            }
        }
        self.rebased = true;
        self.clear(session);
    }

    /// docs/spec/sync/pages.yaml, Swap: an entry whose first page is read ahead of the pass is not
    /// among those opening.
    fn settle(&mut self, session: &Session, pulls: &mut PullLane) -> RemoteResult<()> {
        self.supersede(session, pulls)?;
        if self.superseded.is_empty() || !self.opening.is_empty() || !self.ahead.is_empty() {
            return Ok(());
        }
        for key in std::mem::take(&mut self.superseded) {
            // A page the deployment answered again under the id it held before is held anew: its
            // store subscription is the new page's.
            if Self::page_id(&key).is_some_and(|page_id| self.pages.contains_key(page_id)) {
                continue;
            }
            Self::release(pulls, key);
        }
        Ok(())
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
    ) -> RemoteResult<RemoteTick> {
        self.owed = true;
        self.drive(session, pulls)
    }

    /// Takes up the next batch the watches answered, one at a time: a page is re-run only once every
    /// page write the lane staged has landed, so no answer is ever written over one still queued.
    /// A rebase it meets opens the scope's pages again.
    pub(crate) fn advance(
        &mut self,
        session: &mut Session,
        pulls: &mut PullLane,
    ) -> RemoteResult<RemoteTick> {
        if self.idle() && !self.owed {
            self.pass = Pass::Advance(None);
        }
        self.drive(session, pulls)
    }

    /// Runs the lane's pass until a page request goes on the wire or the pass ends, the entries
    /// whose page an application waits on opened beside it.
    fn drive(&mut self, session: &mut Session, pulls: &mut PullLane) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        loop {
            // A pass owed begins first: it takes up the store and the replica the opens go under.
            if !(matches!(self.pass, Pass::Idle) && self.owed) {
                self.front(session, pulls)?;
            }
            if self.asking.is_some() {
                break;
            }
            match std::mem::replace(&mut self.pass, Pass::Idle) {
                Pass::Idle => {
                    if !std::mem::take(&mut self.owed) {
                        break;
                    }
                    self.restore(session, pulls)?;
                    self.repin(pulls);
                    self.supersede(session, pulls)?;
                    self.reopening = false;
                    let replica = session.replica()?;
                    if self.retiring.as_deref() != Some(replica.as_str()) && self.retiring.is_some()
                    {
                        self.rebase(session, self.era);
                    }
                    self.pass = Pass::Reconcile(Stage::Retire(replica));
                }
                Pass::Reconcile(stage) => self.reconcile(session, pulls, &mut tick, stage)?,
                Pass::Advance(work) => {
                    let work = if let Some(work) = work {
                        work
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

    /// A take outside a reconcile ended: a rebase it met opens the scope's pages again, and every
    /// page its re-runs held is watched, as a reconcile's are (docs/spec/sync/pages.yaml, Watch).
    fn advanced(&mut self, session: &mut Session) -> RemoteResult<()> {
        if self.rebased || self.reopening {
            self.owed = true;
        } else {
            self.watched(session)?;
        }
        Ok(())
    }

    /// One step of a reconcile: retired replicas are removed, entries without a page open one, and
    /// the watches are taken up, until nothing rebased or reopened.
    fn reconcile(
        &mut self,
        session: &mut Session,
        pulls: &mut PullLane,
        tick: &mut RemoteTick,
        stage: Stage,
    ) -> RemoteResult<()> {
        match stage {
            Stage::Retire(replica) => {
                if self.retiring.as_deref() != Some(replica.as_str()) {
                    let left = session
                        .store
                        .read(|store| Ok(store.remote().retired().list(1)?))?
                        .pop();
                    if let Some(bytes) = left {
                        let decoded = <[u8; 16]>::try_from(bytes.as_slice())
                            .ok()
                            .and_then(ReplicaId::decode);
                        self.pass = Pass::Reconcile(Stage::Retire(replica));
                        match decoded {
                            Some(left) => {
                                let request = PageRequest::Remove {
                                    replica_id: left.as_str().to_owned(),
                                };
                                self.request(session, &request, Then::Remove { bytes })?;
                            }
                            None => session.store.write(move |store| {
                                Ok(store.remote().retired().delete(&bytes)?)
                            })?,
                        }
                        return Ok(());
                    }
                    self.retiring = Some(replica.as_str().to_owned());
                }
                if self.pages.is_empty() && pulls.scope.is_empty() {
                    self.settle(session, pulls)?;
                    return Ok(());
                }
                self.opens_all(session)?;
            }
            Stage::Open(mut opening) => {
                if !self.open_step(session, pulls, &mut opening)? {
                    self.pass = Pass::Reconcile(Stage::Open(opening));
                    return Ok(());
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
        Ok(())
    }

    /// A reconcile's take ended: one that rebased or reopened opens again, and one that did not
    /// ends with the scope's pages watched and the superseded ones released.
    fn looped(&mut self, session: &mut Session, pulls: &mut PullLane) -> RemoteResult<()> {
        let rebased = std::mem::take(&mut self.rebased);
        if !rebased && !std::mem::take(&mut self.reopening) {
            // Nothing on the deployment reaches a page but its watch, so every page this pass
            // opened or re-ran is watched before the pass settles.
            self.watched(session)?;
            self.settle(session, pulls)?;
            return Ok(());
        }
        self.opens_all(session)
    }

    /// Watches the pages held so far and opens every entry that holds none.
    fn opens_all(&mut self, session: &mut Session) -> RemoteResult<()> {
        self.watched(session)?;
        let ready = std::mem::take(&mut self.opening).into_iter().collect();
        self.pass = Pass::Reconcile(Stage::Open(Opening {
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
        opening: &mut Opening,
    ) -> RemoteResult<bool> {
        if opening.late.is_none() {
            opening.ready.extend(self.unblocked.drain(..));
            let mut batch = Batch::open(session, self.era)?;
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
                let open = Self::begin(&key, &subscription, start);
                if let Err(key) = batch.add(open) {
                    opening.ready.push_front(key);
                    break;
                }
            }
            if !batch.opens.is_empty() {
                self.send(session, batch, None)?;
                return Ok(false);
            }
            let mut waiting = std::mem::take(&mut opening.waiting);
            waiting.extend(std::mem::take(&mut self.blocked).into_values().flatten());
            opening.late = Some(waiting.into());
        }
        // Every late open goes in this request even when it continues another's page, which it
        // re-anchors in place (docs/spec/queries/pagination.yaml, Provisional): holding it back would
        // cost a round trip for each page of a chain.
        let late = opening.late.get_or_insert_with(VecDeque::new);
        let mut batch = Batch::open(session, self.era)?;
        while let Some(key) = late.pop_front() {
            let Some(subscription) = self.openable(pulls, &key) else {
                continue;
            };
            if self.awaits(&subscription) {
                self.orphans.insert(key);
                continue;
            }
            match self.start(&subscription) {
                Start::Orphan => self.abandoned(session, pulls, &key),
                start => {
                    let open = Self::begin(&key, &subscription, start);
                    if let Err(key) = batch.add(open) {
                        late.push_front(key);
                        break;
                    }
                }
            }
        }
        if batch.opens.is_empty() {
            return Ok(true);
        }
        self.send(session, batch, None)?;
        Ok(false)
    }

    /// Opens every entry of the interactive class waiting, in one read beside the lane's own
    /// requests and any such read on the wire. Only once the lane stands on the session's replica,
    /// which a pass's first stage takes up.
    fn front(&mut self, session: &mut Session, pulls: &PullLane) -> RemoteResult<()> {
        if self.cut.is_some_and(|cut| self.ahead.contains_key(&cut))
            || !self.front.waits()
            || self.retiring.as_deref() != Some(session.replica()?.as_str())
        {
            return Ok(());
        }
        let mut batch = Batch::open(session, self.era)?;
        let mut cut = false;
        while let Some(key) = self.front.next() {
            let Some(subscription) = self.openable(pulls, &key) else {
                continue;
            };
            let start = match self.start(&subscription) {
                Start::Orphan => continue,
                Start::Lone { .. } if self.awaits(&subscription) => continue,
                start => start,
            };
            let open = Self::begin(&key, &subscription, start);
            if let Err(key) = batch.add(open) {
                self.front.again(&key);
                cut = true;
                break;
            }
        }
        if batch.opens.is_empty() {
            return Ok(());
        }
        self.fronts += 1;
        self.cut = cut.then_some(self.fronts);
        self.send(session, batch, Some(self.fronts))
    }

    /// Puts the opens `batch` gathered on the wire as one read, `ahead` of the lane's own requests or
    /// as one of them.
    fn send(
        &mut self,
        session: &mut Session,
        batch: Batch,
        front: Option<u64>,
    ) -> RemoteResult<()> {
        for (held, pin) in batch.opens.iter().zip(batch.pins) {
            self.pins.insert(Arc::clone(&held.scope), pin);
        }
        self.ask(
            session,
            &PageRequest::Open {
                opens: batch.values,
            },
            Then::Open {
                opens: batch.opens,
                groups: Vec::new(),
            },
            front,
        )
    }

    /// `key`'s first page, opened where `start` puts it: after the page it continues or past its
    /// boundary.
    fn begin(key: &Arc<str>, subscription: &Arc<RemoteSubscription>, start: Start) -> Opened {
        let pin = Self::pin(subscription);
        let (after, predicted, own_args, boundary) = match start {
            Start::First { predicted } => (None, predicted, None, None),
            Start::Orphan => (None, None, None, None),
            Start::After { seam, args } => (seam, None, Some(args), None),
            Start::Lone {
                args,
                boundary,
                predicted,
                ..
            } => (None, predicted, Some(args), boundary),
        };
        let held = HeldPage {
            query: Arc::clone(subscription),
            own_args,
            scope: Arc::clone(key),
            position: String::new(),
            answered: false,
            end: None,
            prints: Arc::from([]),
            part: None,
            owed: false,
            stale: Vec::new(),
            fresh: None,
            seam: None,
        };
        let open = Open {
            function: held.function().to_owned(),
            args: held.args().to_owned(),
            after,
            predicted,
            boundary,
            end: subscription.end.clone(),
        }
        .value();
        (held, open, pin)
    }

    /// What the spans answered since the lane last looked: their answers are taken up at once,
    /// and the next page to re-run comes back as the work it needs.
    fn take(
        &mut self,
        session: &mut Session,
        pulls: &mut PullLane,
        tick: &mut RemoteTick,
    ) -> RemoteResult<Option<Work>> {
        if pulls.writes.holds(PAGE_KEY) {
            return Ok(None);
        }
        self.sweep(session, pulls)?;
        let ((mut watched, results), fault) = self.watch_answers(session);
        for (page_id, error) in std::mem::take(&mut self.desynced) {
            tick.diagnostic(error.cause());
            self.refuse(session, pulls, &page_id, &error)?;
        }
        if !watched.is_empty() {
            let first = self.reads;
            let mut carried = Ok(());
            for (answer, _) in &mut watched {
                if let PageAnswer::Rows { page, .. } = answer {
                    if carried.is_ok() && !page.opened.is_empty() {
                        self.reads += 1;
                        let opened = std::mem::take(&mut page.opened);
                        carried = pulls.feeds.carried(
                            session,
                            &page.merge,
                            opened,
                            page.read_at,
                            self.reads,
                        );
                    }
                }
            }
            let applied = carried.and_then(|()| self.apply(session, pulls, watched, None));
            // docs/spec/fields/feeds.yaml, Snapshot
            for read in first + 1..=self.reads {
                pulls.feeds.decided(read);
            }
            match applied {
                Ok(applied) => tick.merge(applied),
                Err(error) => {
                    self.untaken
                        .extend(results.into_iter().map(|(page_id, ..)| page_id));
                    return Err(error);
                }
            }
            self.took(session, results);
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
        let Some((Some(Value::Object(span)), known)) = self
            .pages
            .get(&page_id)
            .map(|held| (held.seam.clone(), held.known()))
        else {
            return Err(RemoteError::protocol("a re-run page names no span"));
        };
        let request = PageRequest::Rerun { span, known };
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

    /// Puts `request` on the wire, `ahead` of the lane's own requests or as one of them: a
    /// watching replica's open or re-run reads through `embedded:pull`, and a removal goes
    /// through `embedded:page`.
    fn ask(
        &mut self,
        session: &mut Session,
        request: &PageRequest,
        then: Then,
        front: Option<u64>,
    ) -> RemoteResult<()> {
        let replica = session.replica()?;
        let args = request.args(&session.config.runtime, replica.as_str(), self.era)?;
        let waiter = Self::waiter(front);
        if request.reads() {
            let path = protocol::pull_function()?.into_udf_path();
            let args = SyncClient::serialize(args);
            let subscriber = session.query_args(waiter, path, args)?;
            if let Then::Rerun { page_id } = &then {
                self.rereads.insert(subscriber.query(), Arc::clone(page_id));
            }
            if let Then::Open { opens, .. } = &then {
                self.opened.insert(
                    subscriber.query(),
                    opens
                        .iter()
                        .map(|held| (held.function().to_owned(), held.result_key().to_owned()))
                        .collect(),
                );
            }
        } else {
            session.mutation(waiter, protocol::page_function()?, args)?;
        }
        self.slot(
            front,
            Asking {
                era: self.era,
                then,
            },
        );
        Ok(())
    }

    const fn waiter(front: Option<u64>) -> Waiter {
        match front {
            Some(open) => Waiter::Open { open },
            None => Waiter::Page,
        }
    }

    fn unslot(&mut self, front: Option<u64>) -> Option<Asking> {
        match front {
            Some(open) => self.ahead.remove(&open),
            None => self.asking.take(),
        }
    }

    fn slot(&mut self, front: Option<u64>, asking: Asking) {
        match front {
            Some(open) => {
                self.ahead.insert(open, asking);
            }
            None => self.asking = Some(asking),
        }
    }

    /// Whether a page request on the wire opens `key`.
    fn opens(&self, key: &str) -> bool {
        self.asking.iter().chain(self.ahead.values()).any(|asking| {
            matches!(&asking.then, Then::Open { opens, .. } if opens.iter().any(|held| *held.scope == *key))
        })
    }

    /// The deployment answered the page request on the wire `ahead` of the lane's own requests or
    /// as one of them.
    pub(crate) fn answered(
        &mut self,
        session: &mut Session,
        pulls: &mut PullLane,
        result: FunctionResult,
        front: Option<u64>,
    ) -> RemoteResult<RemoteTick> {
        let ahead = front.is_some();
        let Some(Asking { era, then }) = self.unslot(front) else {
            session.ops.stale = session.ops.stale.saturating_add(1);
            return Ok(RemoteTick::default());
        };
        // An interactive open is watched and settled by the pass it owes.
        if ahead || !self.repinning.is_empty() {
            self.owed = true;
        }
        if let Then::Remove { .. } = then {
            if !matches!(result, FunctionResult::Value(_)) {
                return Err(function_result_error(PAGE_ENDPOINT, &result));
            }
            return self.then(session, pulls, then, Vec::new(), ahead);
        }
        // The other slot's answer moved the lane to another era since this request went: what it
        // answers holds nothing there (docs/spec/sync/pages.yaml, Order).
        if era != self.era {
            self.left(then, ahead);
            return Ok(RemoteTick::default());
        }
        let FunctionResult::Value(value) = result else {
            return Err(function_result_error(storage::WIRE_ENDPOINT_PULL, &result));
        };
        self.read(session, pulls, then, value, ahead)
    }

    /// Takes up what an open or a re-run read, as of the newest transition, which nothing has
    /// moved since, or the era it answered instead: each page it answered lands under an id the
    /// device mints, a re-run's first under the page's own, and beside it opens the snapshot of
    /// each field it discloses that the device holds nothing of (docs/spec/sync/pages.yaml,
    /// Stateless; docs/spec/fields/feeds.yaml, Snapshot).
    fn read(
        &mut self,
        session: &mut Session,
        pulls: &mut PullLane,
        then: Then,
        read: Value,
        ahead: bool,
    ) -> RemoteResult<RemoteTick> {
        let snapshot = session.results_ts;
        let mut read = match PageRead::decode(read)? {
            Answered::Pages(read) => read,
            Answered::Rebase(era) => {
                self.rebase(session, era);
                return self.then(session, pulls, then, Vec::new(), ahead);
            }
        };
        let first = match &then {
            // docs/spec/queries/watches.yaml, Behind
            Then::Rerun { page_id } if !self.reaches(session) => {
                self.behind = true;
                if self
                    .pages
                    .get(&**page_id)
                    .is_some_and(|page| !page.answered)
                {
                    self.backlog.push_front(Arc::clone(page_id));
                } else {
                    self.backlog.push_back(Arc::clone(page_id));
                }
                return Ok(RemoteTick::default());
            }
            Then::Rerun { page_id } => Some(page_id.to_string()),
            Then::Open { .. } | Then::Remove { .. } => None,
        };
        let groups = read.groups()?;
        let merges = read.merges()?;
        let carried = read.opened();
        self.reads += 1;
        pulls
            .feeds
            .ahead(session, &merges, carried, snapshot, self.reads)?;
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
        let tick = match then {
            Then::Open { opens, .. } => {
                let owned = self.opened(opens, &groups, answers, ahead)?;
                self.apply(session, pulls, owned, None)
            }
            then => self.then(session, pulls, then, answers, ahead),
        };
        // docs/spec/fields/feeds.yaml, Snapshot
        pulls.feeds.decided(self.reads);
        tick
    }

    /// A request answered from an era the lane has left: the entries an open named open again,
    /// ahead of the lane's own requests when it went there, and anything else it named left with the
    /// era.
    fn left(&mut self, then: Then, ahead: bool) {
        let Then::Open { opens, .. } = then else {
            return;
        };
        if ahead {
            for held in opens.iter().rev() {
                self.front.again(&held.scope);
            }
        } else {
            for held in opens {
                self.reopen(held.scope);
            }
        }
    }

    /// The pages an open's `answers` hold, each group's under its open: a group the read refused
    /// withholds its entry, and the opens the read had no room for are asked for again.
    fn opened(
        &mut self,
        opens: Vec<HeldPage>,
        groups: &[usize],
        answers: Vec<PageAnswer>,
        ahead: bool,
    ) -> RemoteResult<Vec<(PageAnswer, HeldPage)>> {
        let mut owned = Vec::with_capacity(answers.len());
        let mut answers = answers.into_iter();
        let mut opens = opens.into_iter();
        for &count in groups {
            let Some(held) = opens.next() else {
                return Err(RemoteError::protocol(
                    "embedded:pull answered an open the replica did not ask for",
                ));
            };
            let group = answers.by_ref().take(count).collect::<Vec<_>>();
            if let Some(PageAnswer::Withheld {
                refused,
                code,
                refusal,
                ..
            }) = group.first()
            {
                let why = Refused::answered(refused, Some(code.clone()), refusal.clone(), None);
                self.withhold(held.scope, why);
                continue;
            }
            // docs/spec/sync/pages.yaml, Held
            if !self.standings.contains_key(&held.scope) {
                continue;
            }
            for (index, answer) in group.into_iter().enumerate() {
                let position = if index == 0 {
                    String::new()
                } else {
                    self.piece(&held.scope, "", index)
                };
                owned.push((
                    answer,
                    HeldPage {
                        position,
                        ..held.clone()
                    },
                ));
            }
        }
        // The opens the read had no room for are asked for again: an interactive one at the
        // front, the others on the turn's pass.
        let left = opens.collect::<Vec<_>>();
        if ahead {
            for held in left.iter().rev() {
                self.front.again(&held.scope);
            }
        } else {
            for held in left {
                self.reopen(held.scope);
            }
        }
        Ok(owned)
    }

    /// What a page request's `answers` continue.
    fn then(
        &mut self,
        session: &mut Session,
        pulls: &mut PullLane,
        then: Then,
        answers: Vec<PageAnswer>,
        ahead: bool,
    ) -> RemoteResult<RemoteTick> {
        match then {
            Then::Remove { bytes } => {
                session
                    .store
                    .write(move |store| Ok(store.remote().retired().delete(&bytes)?))?;
                Ok(RemoteTick::default())
            }
            Then::Open { opens, groups } => {
                let owned = self.opened(opens, &groups, answers, ahead)?;
                self.apply(session, pulls, owned, None)
            }
            Then::Rerun { page_id } => self.rerun(session, pulls, &page_id, answers),
        }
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
        let mut held = self.pages.get(page_id).map(HeldPage::asked);
        if let Some(page) = &mut held {
            if let Some(entry) = pulls.scope.get(&page.scope) {
                page.rekey(entry);
            }
        }
        let parent = held
            .as_ref()
            .map_or_else(String::new, |page| page.position.clone());
        let mut pieces = 0;
        let mut owned = Vec::with_capacity(answers.len());
        let mut answers = answers.into_iter().peekable();
        while let Some(answer) = answers.next() {
            if answer.page_id() != page_id {
                if let Some(page) = &mut held {
                    pieces += 1;
                    page.position = self.piece(&page.scope, &parent, pieces);
                }
            }
            let more = answers.peek().is_some_and(|next| next.page_id() != page_id);
            let Some(page) = (if more { held.clone() } else { held.take() }) else {
                return Ok(RemoteTick::default());
            };
            // docs/spec/sync/pages.yaml, Held
            if answer.page_id() != page_id && !self.standings.contains_key(&page.scope) {
                continue;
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
            .filter_map(|key| Some(scope.get(&key)?.result_cache_key.clone()))
            .collect()
    }

    /// The refusals begun or ended since last reported, by the retained result their query answers.
    fn reported(&mut self, pulls: &PullLane) -> Vec<QueryRefusal> {
        std::mem::take(&mut self.refusals)
            .into_iter()
            .filter_map(|(key, why)| {
                let result_cache_key = pulls.scope.get(&key)?.result_cache_key.clone();
                Some(match why {
                    None => QueryRefusal {
                        result_cache_key,
                        message: None,
                        code: None,
                        refusal: None,
                        data: None,
                    },
                    Some(Refused {
                        message,
                        code,
                        refusal,
                        data,
                    }) => QueryRefusal {
                        result_cache_key,
                        message: Some(message),
                        code,
                        refusal,
                        data,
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
    /// are staged, as a rebase's do, so no row or field the reopened pages still hold leaves the
    /// device.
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
            let end = subscription.end.as_ref();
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

    /// The pin `subscription` carries, as the hex of its binary encoding: empty for none. Kept
    /// as text so the lane's map of pins is one the lane already compiles.
    fn pin(subscription: &RemoteSubscription) -> String {
        subscription
            .end
            .as_ref()
            .map_or_else(String::new, |end| value::Hex::encode(&end.encode()))
    }

    /// Whether the entry's pages run to the end of the range, which a first page that pins
    /// nothing yet keeps: one a previous run left not done ended where that run's journal
    /// pinned it, so it opens again unpinned (docs/spec/queries/pagination.yaml, Reloaded).
    fn done(&self, key: &str) -> bool {
        self.entry_pages(key)
            .filter_map(|(_, page_id)| self.pages.get(&**page_id))
            .last()
            .is_none_or(|last| last.end().is_none())
    }

    /// Whether the entry's pages end where `pin` puts its end: past the pin's row while not done,
    /// or at the end of the range once done. Any end holds for no pin.
    fn ends_at(&self, key: &str, pin: Option<&Value>) -> bool {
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

    /// Watches each page held since and stops watching each page no longer held; whether any
    /// changed. It costs the pages that came and went, never every page held.
    fn watched(&mut self, session: &mut Session) -> RemoteResult<bool> {
        let mut changed = false;
        for page_id in std::mem::take(&mut self.unheld) {
            self.reprinted.remove(&page_id);
            if let Some(watch) = self.watches.remove(&page_id) {
                self.unwatch(session, &page_id, watch);
                self.untaken.remove(&page_id);
                if self.current.remove(&page_id) {
                    if let Some(at) = self.answered.get(&page_id) {
                        self.answered_order.insert((*at, Arc::clone(&page_id)));
                    }
                }
                changed = true;
            }
        }
        if self.unwatched.is_empty() {
            return Ok(changed);
        }
        while let Some(page_id) = self.unwatched.pop_first() {
            let Some(page) = self.pages.get(&page_id) else {
                continue;
            };
            let Some(Value::Object(seam)) = &page.seam else {
                continue;
            };
            let args = Span::args(&session.config.runtime, self.era, seam, page.owed);
            let watch = PageWatch {
                subscriber_id: session
                    .base
                    .subscribe(protocol::pull_function()?.into_udf_path(), args),
                seam: page.seam.clone(),
                owed: page.owed,
                taken: None,
                spanned: None,
                printed: None,
                opened: self.printed.remove(&page_id),
                fetch: None,
            };
            self.watching
                .entry(watch.subscriber_id.query())
                .or_default()
                .insert(Arc::clone(&page_id));
            self.untaken.insert(Arc::clone(&page_id));
            self.watches.insert(page_id, watch);
        }
        session.need()?;
        Ok(true)
    }

    /// Lets go of `page_id`'s span and of the `rows` read it asked.
    fn unwatch(&mut self, session: &mut Session, page_id: &str, watch: PageWatch) {
        session.base.unsubscribe(watch.subscriber_id);
        Self::leave(&mut self.watching, watch.subscriber_id.query(), page_id);
        if let Some(fetch) = watch.fetch {
            self.unfetch(session, page_id, &fetch);
        }
    }

    fn unask(&mut self, session: &mut Session, page_id: &str) {
        if let Some(fetch) = self
            .watches
            .get_mut(page_id)
            .and_then(|watch| watch.fetch.take())
        {
            self.unfetch(session, page_id, &fetch);
        }
    }

    fn unfetch(&mut self, session: &mut Session, page_id: &str, fetch: &Fetch) {
        session.base.unsubscribe(fetch.subscriber_id);
        Self::leave(&mut self.fetching, fetch.subscriber_id.query(), page_id);
    }

    fn leave(queries: &mut BTreeMap<QueryId, BTreeSet<Arc<str>>>, query: QueryId, page_id: &str) {
        if let Some(pages) = queries.get_mut(&query) {
            pages.remove(page_id);
            if pages.is_empty() {
                queries.remove(&query);
            }
        }
    }

    /// Asks the `rows` read of `page_id`'s span: every row but those the store holds, and its
    /// part unless it is the one the store holds (docs/spec/sync/pages.yaml, Watch).
    fn fetch(&mut self, session: &mut Session, page_id: &Arc<str>) -> RemoteResult<()> {
        let Some(page) = self.pages.get(&**page_id) else {
            return Ok(());
        };
        let Some(Value::Object(seam)) = &page.seam else {
            return Ok(());
        };
        let args = Span::rows(
            &session.config.runtime,
            self.era,
            seam,
            page.known(),
            page.part.as_deref(),
        );
        let subscriber_id = session
            .base
            .subscribe(protocol::pull_function()?.into_udf_path(), args);
        self.fetching
            .entry(subscriber_id.query())
            .or_default()
            .insert(Arc::clone(page_id));
        let fetch = Fetch {
            subscriber_id,
            prints: Arc::clone(&page.prints),
            stale: page.stale.clone(),
        };
        let before = match self.watches.get_mut(&**page_id) {
            Some(watch) => watch.fetch.replace(fetch),
            None => Some(fetch),
        };
        if let Some(before) = before {
            self.unfetch(session, page_id, &before);
        }
        self.untaken.insert(Arc::clone(page_id));
        session.need()
    }

    /// The answers held pages' spans and `rows` reads gave since this lane last took them up: a
    /// page to re-run when its span split, and a rebase when the deployment left the era. A
    /// page's answer is returned with the subscription and stamp of the result it came from,
    /// whose value is moved into it and which counts as taken up once `took` records it. It looks
    /// through the results newer than the last it looked through, and the answers not yet taken
    /// up, never every span.
    fn watch_answers(&mut self, session: &mut Session) -> (Answers, Option<RemoteError>) {
        let results = session.base.latest_results();
        for query in results.since(self.seen) {
            for pages in [self.watching.get(&query), self.fetching.get(&query)]
                .into_iter()
                .flatten()
            {
                self.untaken.extend(pages.iter().cloned());
            }
        }
        self.seen = results.latest();
        let reached = session.base.version().ts;
        while self.fenced.first().is_some_and(|(at, _)| *at <= reached) {
            if let Some((_, page_id)) = self.fenced.pop_first() {
                self.untaken.insert(page_id);
            }
        }
        let mut answers = (Vec::new(), Vec::new());
        let mut rebase = None;
        let mut settled = Vec::new();
        let mut fault = None;
        while answers.0.len() < TAKE_UP {
            let Some(page_id) = self.untaken.pop_first() else {
                break;
            };
            if let Err(error) =
                self.watch_answer(session, &page_id, &mut answers, &mut rebase, &mut settled)
            {
                self.untaken.insert(page_id);
                fault = Some(error);
                break;
            }
        }
        for subscriber_id in settled {
            session.base.settle(subscriber_id);
        }
        if let Some(era) = rebase {
            self.rebase(session, era);
            return ((Vec::new(), Vec::new()), None);
        }
        (answers, fault)
    }

    /// The deployment answered a push it committed at `at`.
    pub(crate) fn pushed(&mut self, at: Option<Timestamp>) {
        self.pushed = self.pushed.max(at);
    }

    /// Whether the results reach the newest push the deployment answered. A page read from before
    /// it does not hold the writes that push settled on the device: it is taken up only once a
    /// transition reaches the push's commit, as a span's answer is.
    pub(crate) fn reaches(&self, session: &Session) -> bool {
        self.pushed.is_none_or(|at| session.base.version().ts >= at)
    }

    /// Takes up the latest answer of `page_id`'s span, or of the `rows` read it asked, into
    /// `answers` or `rebase` (docs/spec/sync/pages.yaml, Watch). An answer from before the newest
    /// push waits for the results to reach it; a span taken here joins `settled`.
    fn watch_answer(
        &mut self,
        session: &mut Session,
        page_id: &Arc<str>,
        answers: &mut Answers,
        rebase: &mut Option<i64>,
        settled: &mut Vec<SubscriberId>,
    ) -> RemoteResult<()> {
        let Some(watch) = self.watches.get(page_id) else {
            return Ok(());
        };
        let (subscriber_id, taken, fetched) = match &watch.fetch {
            Some(fetch) => (fetch.subscriber_id, None, true),
            None => (watch.subscriber_id, watch.taken, false),
        };
        let results = session.base.latest_results();
        let Some(latest) = results
            .stamp(&subscriber_id)
            .filter(|latest| Some(*latest) != taken)
        else {
            return if fetched {
                Ok(())
            } else {
                self.compare(session, page_id)
            };
        };
        if let Some(at) = self.pushed.filter(|at| session.base.version().ts < *at) {
            self.fenced.insert((at, Arc::clone(page_id)));
            return Ok(());
        }
        match results.get(&subscriber_id) {
            Some(FunctionResult::Value(_)) => {}
            Some(result) => return Err(function_result_error(storage::WIRE_ENDPOINT_PULL, result)),
            None => return Ok(()),
        }
        let Some(FunctionResult::Value(value)) = session.base.lift(subscriber_id) else {
            return Ok(());
        };
        if fetched {
            return self.fetched(
                session,
                page_id,
                (subscriber_id, latest),
                value,
                answers,
                rebase,
            );
        }
        settled.push(subscriber_id);
        let spanned = Span::decode(value, page_id)?;
        if let Some(watch) = self.watches.get_mut(page_id) {
            watch.taken = Some(latest);
            watch.spanned = None;
        }
        match spanned {
            Spanned::Prints { prints, result } => {
                // docs/spec/queries/watches.yaml, StoreRefused
                if let Some((refused, part)) = self.refusing.get(page_id) {
                    if *refused == prints && part.as_ref().is_none_or(|part| *part == result) {
                        self.stands(page_id, session.results_ts);
                    } else {
                        self.refusing.remove(page_id);
                        self.backlog.push_back(Arc::clone(page_id));
                    }
                    return Ok(());
                }
                if let Some(watch) = self.watches.get_mut(page_id) {
                    watch.spanned = Some((prints, result));
                }
                self.compare(session, page_id)
            }
            Spanned::Refused(answer) => {
                self.refusing.remove(page_id);
                if let Some(held) = self.pages.get(&**page_id) {
                    answers
                        .0
                        .push((answer.at(session.results_ts), held.asked()));
                    answers.1.push((Arc::clone(page_id), subscriber_id, latest));
                }
                Ok(())
            }
            Spanned::Split => {
                self.backlog.push_back(Arc::clone(page_id));
                Ok(())
            }
            Spanned::Rebase(era) => {
                *rebase = Some(era);
                Ok(())
            }
            Spanned::Rows(_) => Err(RemoteError::protocol("a span answered rows")),
        }
    }

    /// Whether the span `page_id` last answered names the rows and the part the store holds: the
    /// page then stands (docs/spec/sync/pages.yaml, Unchanged), and otherwise its `rows` read is
    /// asked.
    fn compare(&mut self, session: &mut Session, page_id: &Arc<str>) -> RemoteResult<()> {
        let (Some(watch), Some(held)) = (self.watches.get(&**page_id), self.pages.get(&**page_id))
        else {
            return Ok(());
        };
        let Some((prints, result)) = watch.spanned.as_ref().filter(|_| watch.fetch.is_none())
        else {
            return Ok(());
        };
        if !(held.stale.is_empty() && held.part.as_ref() == Some(result) && held.prints(prints)) {
            return self.fetch(session, page_id);
        }
        if held.fresh.is_none() {
            self.stands(page_id, session.results_ts);
        } else {
            self.applied(page_id);
        }
        Ok(())
    }

    /// Takes up the latest answer of `page_id`'s `rows` read, made against what the store held
    /// when it was asked: asked again when the page holds other rows since, and let go of when
    /// it changes nothing the page holds.
    fn fetched(
        &mut self,
        session: &mut Session,
        page_id: &Arc<str>,
        (subscriber_id, latest): (SubscriberId, u64),
        value: Value,
        answers: &mut Answers,
        rebase: &mut Option<i64>,
    ) -> RemoteResult<()> {
        let Some(held) = self.pages.get(&**page_id) else {
            return Ok(());
        };
        let known = self
            .watches
            .get(&**page_id)
            .and_then(|watch| watch.fetch.as_ref())
            .is_some_and(|fetch| {
                Arc::ptr_eq(&fetch.prints, &held.prints) && fetch.stale == held.stale
            });
        if !known {
            return self.fetch(session, page_id);
        }
        let spanned = match Span::fetched(value, page_id, &held.prints) {
            Ok(spanned) => spanned,
            Err(error @ RemoteError::Storage(storage::StorageError::Desync { .. })) => {
                self.unask(session, page_id);
                self.desynced.push((Arc::clone(page_id), error));
                return Ok(());
            }
            Err(error) => return Err(error),
        };
        let answer = match spanned {
            Spanned::Rows(answer) if held.holds(&answer) => None,
            Spanned::Rows(answer) | Spanned::Refused(answer) => Some(answer),
            Spanned::Split => {
                self.backlog.push_back(Arc::clone(page_id));
                None
            }
            Spanned::Rebase(era) => {
                *rebase = Some(era);
                return Ok(());
            }
            Spanned::Prints { .. } => {
                return Err(RemoteError::protocol("a rows read answered a span"))
            }
        };
        if let Some(answer) = answer {
            if matches!(*answer, PageAnswer::Refused { .. }) {
                self.refusing.remove(page_id);
            }
            let asked = if answer.stands() {
                held.standing()
            } else {
                held.asked()
            };
            answers.0.push((answer.at(session.results_ts), asked));
            answers.1.push((Arc::clone(page_id), subscriber_id, latest));
            return Ok(());
        }
        self.unask(session, page_id);
        self.compare(session, page_id)
    }

    /// A field `reference` the page `key` discloses was refused under the capability the store
    /// holds: the row disclosing it is carried again, with the capability the deployment
    /// discloses now, by the page's `rows` read or its re-run (docs/spec/sync/pages.yaml,
    /// Fingerprint).
    pub(crate) fn refreshed(
        &mut self,
        session: &Session,
        key: &str,
        reference: &str,
    ) -> RemoteResult<()> {
        let Some(page_id) = Self::page_id(key) else {
            return Ok(());
        };
        let page_id = self.page_key(page_id);
        let Some(held) = self.pages.get(&page_id) else {
            return Ok(());
        };
        let members = held
            .prints
            .iter()
            .map(|print| storage::RemoteMember {
                table: print.table.to_string(),
                server_document_id: print.id.to_string(),
            })
            .collect::<Vec<_>>();
        let subscription = Self::key(&page_id);
        let holdings = session.store.read(move |store| {
            let members = members.iter().collect::<Vec<_>>();
            Ok(store.remote().held().took(&subscription, &members)?)
        })?;
        let rows = holdings
            .into_iter()
            .filter(|holding| holding.fields.iter().any(|field| field == reference))
            .map(|holding| (holding.member.table, holding.member.server_document_id))
            .collect::<BTreeSet<_>>();
        let Some(held) = self.pages.get_mut(&page_id) else {
            return Ok(());
        };
        let stale = held
            .prints
            .iter()
            .filter(|print| {
                rows.is_empty() || rows.contains(&(print.table.to_string(), print.id.to_string()))
            })
            .map(|print| print.print)
            .collect::<Vec<_>>();
        held.stale.extend(stale);
        if self.watches.contains_key(&page_id) {
            self.untaken.insert(page_id);
        } else {
            self.backlog.push_back(page_id);
        }
        Ok(())
    }

    /// `page_id`'s span answered what the store holds (docs/spec/sync/pages.yaml, Applied).
    fn stands(&mut self, page_id: &Arc<str>, read_at: Option<Timestamp>) {
        self.applied(page_id);
        self.stood(page_id, read_at);
    }

    /// `page_id`'s span answered what the writes staged for it hold.
    fn applied(&mut self, page_id: &Arc<str>) {
        if self.current.insert(Arc::clone(page_id)) {
            if let Some(at) = self.answered.get(page_id) {
                self.answered_order.remove(&(*at, Arc::clone(page_id)));
            }
        }
    }

    /// Records each answer taken up, by its page and subscription: a span's refusal stands as
    /// taken, and a `rows` read is let go of once its answer is, the page's span looked at again
    /// against what the page now holds.
    fn took(&mut self, session: &mut Session, results: Vec<(Arc<str>, SubscriberId, u64)>) {
        for (page_id, subscriber_id, _) in results {
            self.untaken.remove(&page_id);
            let Some(watch) = self.watches.get_mut(&page_id) else {
                continue;
            };
            if watch.subscriber_id == subscriber_id {
                self.applied(&page_id);
                continue;
            }
            if let Some(fetch) = watch.fetch.take() {
                self.unfetch(session, &page_id, &fetch);
            }
            self.untaken.insert(page_id);
        }
    }

    /// The scope entry `key` names, when it holds no page, no open on the wire names it, and it
    /// may open one. An entry an open pass listed can be withheld before the pass reaches it, by
    /// an interactive open's answer.
    fn openable(&self, pulls: &PullLane, key: &str) -> Option<Arc<RemoteSubscription>> {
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
    fn abandoned(&mut self, session: &Session, pulls: &mut PullLane, key: &str) {
        if self.mark(key, Mark::Orphaned, true) {
            Self::orphan(session, pulls, key);
            self.refusals.insert(
                self.entry_key(key),
                Some(
                    RemoteError::Protocol(
                        "a later page's cursor names no row or page it continues".to_owned(),
                    )
                    .cause()
                    .into(),
                ),
            );
        }
        self.orphans.insert(self.entry_key(key));
    }

    /// Clears an orphaned entry's retained result as a refused page's answer does, so the rows it
    /// alone named leave the store: no held page returns them.
    fn orphan(session: &Session, pulls: &mut PullLane, scope: &str) {
        let Some(descriptor) = pulls.scope.get(scope) else {
            return;
        };
        let page = Self::empty();
        let key = format!("{ORPHAN_KEY}{scope}");
        let part = PullLane::result_part(descriptor, String::new(), Self::nothing(), None);
        let (write, _, fields) = PullLane::prepare_page(session, page, &key, vec![part]);
        pulls.writes.stage_last(PendingRemoteWrite {
            pull_changes: 0,
            read_at: None,
            subscription: key,
            write: RemoteWrite::Result(Box::new(write)),
            fields: Some(fields),
        });
    }

    /// Takes up each answered page, then stages their writes. A split's later pieces are staged
    /// before the page it split from, since a piece names the rows it took over without their
    /// documents; the write staged last for an entry carries each answered page's own result as
    /// its part of the entry's result, which the store joins on read.
    fn apply(
        &mut self,
        session: &mut Session,
        pulls: &mut PullLane,
        answers: Vec<(PageAnswer, HeldPage)>,
        split: Option<&str>,
    ) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        let mut pages = Vec::with_capacity(answers.len());
        for (answer, mut held) in answers {
            let printed = split.is_none() && !matches!(answer, PageAnswer::Pending { .. });
            let page = match answer {
                PageAnswer::Rows {
                    page_id, mut page, ..
                } => {
                    if held.primary() {
                        self.mark(&held.scope, Mark::Refused, false);
                    }
                    held.take(&mut page);
                    Some((page_id, page, false))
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
                    // docs/spec/sync/reset.md, Loading
                    if code.as_deref() == Some("EMBEDDED_PROTOCOL_MISMATCH") {
                        self.hold(self.page_key(&page_id), held);
                        continue;
                    }
                    if held.primary() && self.mark(&held.scope, Mark::Refused, true) {
                        let why = Refused::answered(&refused, code, refusal, data);
                        self.refusals.insert(Arc::clone(&held.scope), Some(why));
                    }
                    // The page stays held, its part holding no page, so its query loads while the
                    // rows, files and fields it held stay in the store. Nothing asks for it again:
                    // its span answers anew when Convex runs it again, once what the run read
                    // changes or the deployment's functions do, as Convex reruns a query.
                    held.prints = Arc::from([]);
                    held.answer(Some(Self::nothing()));
                    held.owed = true;
                    Some((page_id, Self::empty(), true))
                }
                PageAnswer::Withheld { .. } => None,
                PageAnswer::Pending { page_id, seam } => {
                    if let Some(seam) = seam {
                        held.seam = Some(seam);
                    }
                    held.answer(None);
                    Some((page_id, Self::empty(), false))
                }
            };
            if let Some((page_id, page, kept)) = page {
                let scope = Arc::clone(&held.scope);
                let key = self.page_key(&page_id);
                if printed {
                    self.printed.insert(Arc::clone(&key));
                } else {
                    self.printed.remove(&key);
                }
                self.hold(key, held);
                pages.push((page_id, scope, page, kept));
            }
        }
        // Each page's own result is its part of its query's result; the write staged last for a
        // query carries the parts of every page of it this turn answered, so they land together.
        let mut firsts = BTreeMap::new();
        let mut parts = BTreeMap::<Arc<str>, Vec<Part>>::new();
        for (index, (page_id, scope, page, _)) in pages.iter().enumerate() {
            firsts.entry(Arc::clone(scope)).or_insert(index);
            let Some(held) = self.pages.get_mut(page_id.as_str()) else {
                continue;
            };
            if held.fresh.as_ref().is_some_and(|fresh| fresh.stands) {
                continue;
            }
            parts.entry(Arc::clone(scope)).or_default().push(Part {
                id: page_id.clone(),
                position: held.position.clone(),
                result: held.fresh.as_mut().and_then(|fresh| fresh.result.take()),
                page: (!page.members.is_empty()).then(|| Self::key(page_id)),
            });
        }
        self.sweep(session, pulls)?;
        self.supersede(session, pulls)?;
        while let Some((page_id, scope, page, kept)) = pages.pop() {
            let carried = if firsts.get(&scope) == Some(&pages.len()) {
                parts.remove(&scope).unwrap_or_default()
            } else {
                Vec::new()
            };
            tick.pull_attempted += 1;
            let generation = self.stage(session, pulls, &page_id, page, carried, (kept, split))?;
            if let Some(fresh) = self
                .pages
                .get_mut(page_id.as_str())
                .and_then(|page| page.fresh.as_mut())
            {
                fresh.generation = Some(generation);
            }
        }
        Ok(tick)
    }

    /// A result that holds no page: a refused page's part.
    fn nothing() -> pull::PullResult {
        pull::PullResult {
            skeleton: Value::Null,
            rows: Vec::new(),
            fields: Vec::new(),
            hash: None,
        }
    }

    fn empty() -> pull::PullPage {
        pull::PullPage {
            removed: None,
            prints: None,
            members: Vec::new(),
            changes: Vec::new(),
            merge: Vec::new(),
            files: Vec::new(),
            result: None,
            read_at: None,
            seam: None,
            opened: BTreeMap::new(),
        }
    }

    fn stage(
        &self,
        session: &mut Session,
        pulls: &mut PullLane,
        page_id: &str,
        page: pull::PullPage,
        carried: Vec<Part>,
        (kept, split): (bool, Option<&str>),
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
            _ if carried.is_empty() => None,
            Some(descriptor) => Some(descriptor.as_ref()),
            None if held.result_key().is_empty() => None,
            None => {
                let first = self
                    .entry_pages(&held.scope)
                    .next()
                    .and_then(|(_, first)| self.pages.get(&**first))
                    .unwrap_or(held);
                restored = RemoteSubscription {
                    pull_fn: held.function().to_owned(),
                    pull_args: first.args().to_owned(),
                    result_cache_key: held.result_key().to_owned(),
                    cursor: None,
                    end: None,
                };
                Some(&restored)
            }
        };
        let own = carried.iter().any(|part| part.id == page_id);
        let mut results = Vec::new();
        let mut records = Vec::new();
        if let Some(descriptor) = descriptor {
            for Part {
                id,
                position,
                result,
                page,
            } in carried
            {
                if let Some(other) = self.pages.get(id.as_str()).filter(|_| id != page_id) {
                    records.push(self.record(&id, other));
                }
                // A pending page's part holds no page, so its query's result does not join until
                // the deployment answers it.
                let result = result.unwrap_or_else(Self::nothing);
                results.push(PullLane::result_part(descriptor, position, result, page));
            }
        }
        if held.fresh.is_none() {
            return Err(RemoteError::protocol("a staged page holds no answer"));
        }
        let mut record = self.record(page_id, held);
        // A part another page's write lands, staged after this one, holds the part's digest
        // until it lands: a store closed between the two holds none for this page.
        if !own && held.fresh.as_ref().is_some_and(|fresh| !fresh.stands) {
            record.part = None;
        }
        let read_at = page.read_at;
        let (mut write, pull_changes, fields) =
            PullLane::prepare_page(session, page, &key, results);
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
        write.stands = held.fresh.as_ref().is_some_and(|fresh| fresh.stands);
        let receipt = WriteQueue::receipt(&mut session.entropy);
        Ok(pulls.writes.stage_last(PendingRemoteWrite {
            pull_changes,
            read_at,
            subscription: key,
            write: RemoteWrite::Held(Box::new(HeldWrite {
                page: write,
                receipt,
                record,
                carried: records,
            })),
            fields: (!kept).then_some(fields),
        }))
    }

    /// The store's record of the held page `page_id`, as the writes staged for it leave it.
    fn record(&self, page_id: &str, held: &HeldPage) -> storage::RemoteHeldPage {
        storage::RemoteHeldPage {
            subscription: Self::key(page_id),
            scope: held.scope.to_string(),
            function: held.function().to_owned(),
            args: held.args().to_owned(),
            position: held.position.clone(),
            answered: held.answered,
            cursor: held.end.as_ref().map(|end| end.cursor.clone()),
            last: held.end.as_ref().and_then(|end| end.last.clone()),
            era: self.era,
            result_key: held.result_key().to_owned(),
            prints: Arc::clone(&held.prints),
            part: held.part.clone(),
            owed: held.owed,
            seam: held.seam.clone(),
            closing: false,
        }
    }

    /// Stages the forgetting of each superseded page's record, behind the writes already staged
    /// and so ahead of every write of the pages that replace it.
    fn supersede(&mut self, session: &Session, pulls: &mut PullLane) -> RemoteResult<()> {
        if self.superseding.is_empty() {
            return Ok(());
        }
        pulls.feeds.forget(session, &self.superseding)?;
        for key in std::mem::take(&mut self.superseding) {
            pulls.writes.stage_last(PendingRemoteWrite {
                pull_changes: 0,
                read_at: None,
                subscription: format!("{SUPERSEDE_KEY}{key}"),
                write: RemoteWrite::Supersede { subscription: key },
                fields: Some(Disclosure::cleared()),
            });
        }
        Ok(())
    }

    fn release(pulls: &mut PullLane, key: String) {
        pulls.writes.stage_last(PendingRemoteWrite {
            pull_changes: 0,
            read_at: None,
            subscription: key,
            write: RemoteWrite::SubscriptionDelete,
            fields: Some(Disclosure::cleared()),
        });
    }
}
