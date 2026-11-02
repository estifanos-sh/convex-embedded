//! The row-sync pull lane: the pages a replica holds for the scope's replicated queries, the
//! watches that keep them current, and the re-runs that tile or read them whole again. Every page
//! write goes through the pull lane's write queue, one batch at a time.

use std::collections::{btree_map::Entry, BTreeMap, BTreeSet, VecDeque};
use std::ops::Bound;
use std::sync::Arc;

use super::{
    backlog::Backlog,
    front::Front,
    ops::Waiter,
    scope::{ResultKey, Scope},
    session::{function_result_error, Session},
    subscription::{Disclosure, HeldWrite, PendingRemoteWrite, PullLane, RemoteWrite, WriteQueue},
    Effect, RemoteSubscription,
};
use value::Limits;

use crate::{
    page::{
        Answered, Named, Open, PageAnswer, PageRead, PageRequest, Taken, Watch, WatchFrame, Watched,
    },
    protocol, pull,
    push::{Pin, ReplicaId},
    sync::{
        ConvexError, FunctionResult, QueryId, QueryResults, SerializedArgs, SubscriberId,
        SyncClient, Timestamp, UdfPath, Value,
    },
    QueryRefusal, RemoteError, RemoteMutationCause, RemoteResult, RemoteTick,
};

const PAGE_ENDPOINT: &str = "embedded:page";

/// The page answers held pages' watches gave, and the stamp of the result each came from, by
/// page.
type Answers = (Vec<(PageAnswer, HeldPage)>, Vec<(Arc<str>, u64)>);
const PAGE_KEY: &str = "page:";
/// The write queue's key for forgetting a superseded page's record, apart from its page's own.
const SUPERSEDE_KEY: &str = "supersede:";
/// The replay fence a page write lost to a crash holds, keyed apart from every page.
pub(crate) const FENCE: &str = PAGE_KEY;
/// The write that clears an orphaned entry's retained result, keyed apart from every page.
const ORPHAN_KEY: &str = "orphan:";
/// The write queue's keys for a staged read's hold, by its token, and for the naming of the pages
/// it staged once the hold answers, apart from every page's.
const HOLD_KEY: &str = "hold:";
const NAME_KEY: &str = "name:";
/// One segment of a page's position among its entry's pages.
const SEGMENT: usize = 4;
const FIRST: &str = "0000";
/// Watch answers one take-up holds; the rest wait, untaken, for the turns after it.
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

    /// An open's group a hold closed: only a retired writer's (docs/spec/fields/pins.yaml,
    /// Retired), which no read registers again.
    #[cold]
    #[inline(never)]
    fn retired() -> Self {
        RemoteError::protocol("embedded:page closed an open read")
            .cause()
            .into()
    }
}

impl Refused {
    /// A hold's refusal as the deployment typed it, or `None` for one it did not type or that
    /// names a contract mismatch, which ends the session.
    fn held(error: &ConvexError) -> Option<Self> {
        let Value::Object(fields) = &error.data else {
            return None;
        };
        let text = |name: &str| match fields.get(name) {
            Some(Value::String(text)) => Some(text.clone()),
            _ => None,
        };
        let code = text("code")
            .filter(|code| code.starts_with("EMBEDDED_") && code != "EMBEDDED_PROTOCOL_MISMATCH")?;
        Some(Self {
            message: crate::tick::bounded_cause(&error.message),
            code: Some(code),
            refusal: text("refusal"),
            data: None,
        })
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

/// docs/spec/sync/pages.yaml, Detected
struct Detector {
    subscriber_id: SubscriberId,
    pages: BTreeSet<Arc<str>>,
    lone: Option<Lone>,
}

/// docs/spec/sync/pages.yaml, Detected
#[derive(Clone)]
struct Lone {
    /// The stamp of the result the page holds; none while its detection has not answered.
    stamp: Option<u64>,
    detection: String,
    /// The digest its subscription's arguments name, once they are its detection's.
    asked: Option<String>,
    open: Value,
}

/// What a lone open's latest result is to the page it stands for.
enum Pushed {
    Held,
    Stands(u64),
    Push,
    Fire,
}

impl Pushed {
    /// docs/spec/sync/pages.yaml, Detected
    fn of(results: &QueryResults, detector: &SubscriberId, lone: &Lone) -> Self {
        let Some(stamp) = results
            .stamp(detector)
            .filter(|stamp| Some(*stamp) != lone.stamp)
        else {
            return Self::Held;
        };
        let Some(FunctionResult::Value(answer)) = results.get(detector) else {
            return Self::Fire;
        };
        match (answer.get("detected"), answer.get("detections")) {
            (Some(Value::Boolean(false)), _) if lone.asked.as_ref() == Some(&lone.detection) => {
                Self::Stands(stamp)
            }
            (Some(_), _) | (None, None) => Self::Fire,
            (None, Some(detections)) => {
                if RowsLane::digest(detections) == Some(lone.detection.as_str()) {
                    Self::Stands(stamp)
                } else {
                    Self::Push
                }
            }
        }
    }
}

struct Kept {
    scope: Arc<str>,
    subscriber_id: SubscriberId,
    lone: Option<Lone>,
}

/// A held page's watch subscription, and the answer the lane last took up from it.
struct PageWatch {
    subscriber_id: SubscriberId,
    /// The stamp of the answer taken up.
    taken: Option<u64>,
    /// The console output the watch's answers last printed.
    printed: Option<Vec<String>>,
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
    /// The base the deployment holds the page's members and part at as the store holds them, or
    /// will once the writes staged for it land and their `ack` is answered: a watch's answer is
    /// taken up only when it was made against this base.
    base: Option<i64>,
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
}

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
            base: None,
            fresh: None,
            seam: self.seam.clone(),
        }
    }

    /// The page as a watch's answer that leaves its part standing finds it: its part, and what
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
        self.base = None;
        self.fresh = Some(Box::new(Fresh {
            result,
            stands: false,
            generation: None,
        }));
    }

    /// The page as the rows of `page` leave it, its part taken out of `page`, at the base the
    /// deployment holds once the store holds them and their `ack` is answered.
    fn take(&mut self, page: &mut pull::PullPage) {
        let base = page.acknowledged();
        if matches!(page.members, pull::PullMembers::Whole(_)) {
            self.seam = page.seam.take();
        }
        match page.result.take() {
            Some(pull::PullPart::Stands) => self.stand(),
            Some(pull::PullPart::Whole(result)) => self.answer(Some(result)),
            None => self.answer(None),
        }
        self.base = Some(base);
    }

    /// The page as a watch's answer that left its part standing leaves it.
    fn stand(&mut self) {
        self.fresh = Some(Box::new(Fresh {
            result: None,
            stands: true,
            generation: None,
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

/// A page request on the wire: the replica and the era it went under, what its answer
/// continues, and which of its round trips is on the wire.
struct Asking {
    replica: ReplicaId,
    era: i64,
    then: Then,
    step: Asked,
}

/// Which of a page request's round trips is on the wire.
enum Asked {
    /// A watching replica's read through `embedded:pull`.
    Read,
    /// The `embedded:page` mutation, holding what `read` answered as of `snapshot` when it read,
    /// the results then at `seen`; the snapshots the read's disclosures opened beside it wait
    /// under `install` for what the hold lands.
    Hold {
        read: Option<PageRead>,
        snapshot: Option<f64>,
        seen: Option<Timestamp>,
        install: Option<u64>,
    },
}

impl Asked {
    /// The number the snapshots its read opened beside the hold wait under.
    const fn install(&self) -> Option<u64> {
        match self {
            Self::Read => None,
            Self::Hold { install, .. } => *install,
        }
    }
}

/// What a page request's answer continues.
enum Then {
    /// A retired replica's pages are removed: its record leaves the store.
    Remove {
        bytes: Vec<u8>,
    },
    Close {
        page_ids: Vec<String>,
    },
    /// Every page one read opens, in the order it named them, and how many answers each of the
    /// groups the read registered names, one group an open: an open past the last group is one
    /// the read had no room for.
    Open {
        opens: Vec<HeldPage>,
        groups: Vec<usize>,
    },
    /// A re-run of `page_id`, read by `embedded:pull` or, when `take`, the answer its lone open
    /// pushed, whose hold carries the first pins `riding` names (docs/spec/sync/pages.yaml,
    /// Detected).
    Rerun {
        page_id: Arc<str>,
        take: bool,
        riding: Option<String>,
    },
    /// The hold of a read whose pages were staged under `token` as it answered: each takes the id
    /// the hold names it by (docs/spec/sync/pages.yaml, Staged).
    Hold {
        token: String,
    },
    /// Watch answers' rows are acknowledged, every page the lane owes in one request: each page
    /// the deployment applied (the first `acknowledged`) has its watch taken up again once the
    /// results reach the acknowledgement's commit, and the rest stay owed.
    Ack {
        pages: Vec<(String, Taken)>,
        acknowledged: usize,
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
    /// The closes and the re-run the pass holds and has yet to put on the wire.
    fn owed(&self) -> usize {
        match self {
            Self::Reconcile(Stage::Close { closing, .. }) => closing.len(),
            Self::Reconcile(Stage::Take(work)) | Self::Advance(Some(work)) => {
                work.closing.len() + usize::from(work.rerun.is_some())
            }
            Self::Idle
            | Self::Reconcile(Stage::Retire(_) | Stage::Open(_))
            | Self::Advance(None) => 0,
        }
    }
}

/// A reconcile's stages, in order: the retired replicas' pages removed, released pages closed,
/// entries without a page opened, and the watches taken up, until nothing rebased or reopened.
enum Stage {
    Retire(ReplicaId),
    /// Closing `closing`; the `first` close ends the reconcile when nothing is held or scoped.
    Close {
        first: bool,
        closing: VecDeque<Arc<str>>,
    },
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
        let frame = PageRequest::Open {
            opens: Vec::new(),
            token: Some(value::Hex::encode(&[0; 16])),
        }
        .args(&session.config.runtime, replica.as_str(), era)?;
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

/// What a take puts on the wire: the pages it closes, then the page it re-runs.
struct Work {
    closing: VecDeque<Arc<str>>,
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
    /// The deployment refused to hold its first page as read: reported once, and opened again
    /// only on a reconnect or a rebase.
    Withheld,
    /// Withheld, and asked for again by a reconnect: its refusal stands until a page is held, and
    /// a hold refused again withholds it with no second report.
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
    /// Entries whose page the store refused, read whole again since and not yet landed.
    rereading: BTreeSet<Arc<str>>,
    /// How many held pages file their result under each key, and the keys a page or a scope
    /// entry left or went from since a sweep: a retained result nothing reads is deleted (`sweep`).
    filed: BTreeMap<ResultKey, usize>,
    unread: BTreeSet<String>,
    /// The page request of the hold's own traffic on the wire, and the pass it belongs to; a
    /// reconcile asked for while one is under way runs once it ends.
    asking: Option<Asking>,
    /// The interactive reads on the wire beside it, each with its hold, by the number each went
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
    /// Each held page whose answer the store refused even after a whole re-read, with the base
    /// the deployment holds it at: its entry stays refused, and the page is read whole again only
    /// on its event, a watch answer that changed what it answers or a reconnect, never on a clock.
    refusing: BTreeMap<Arc<str>, Option<i64>>,
    /// The deployment time each held page's landed answer was read at, by page, and the same
    /// pages ordered by it: the earliest is the time every held page has answered at or after.
    answered: BTreeMap<Arc<str>, u64>,
    answered_order: BTreeSet<(u64, Arc<str>)>,
    /// Held pages whose watch's latest answer is taken up, which `answered_order` leaves out: each
    /// stands at every transition since, however long ago it last changed, since Convex sends a
    /// query's result only when it changes.
    current: BTreeSet<Arc<str>>,
    /// Whether history that went stale dropped pages the turn must open again.
    reopening: bool,
    /// Each page a re-run registered, with the newest commit the lane had observed then: its
    /// watch's answers from before it are stale.
    fences: BTreeMap<Arc<str>, Option<Timestamp>>,
    /// The newest fence a re-run or an `ack` set: until the results reach it, the deployment's
    /// write is not yet one the watches have answered after.
    through: Option<Timestamp>,
    /// The commit of the newest push the deployment answered. A watch's answer from before it
    /// does not hold the writes that push settled on the device, so it is taken up only once the
    /// results reach it, as Convex's client holds a mutation's result until a transition does.
    pushed: Option<Timestamp>,
    /// Pages whose watch split or answered against a base the store does not hold, that no
    /// re-run has taken up yet.
    backlog: Backlog,
    /// Each held page's watch while the replica watches its pages, by page, and the page each
    /// watch's query answers for.
    watches: BTreeMap<Arc<str>, PageWatch>,
    watching: BTreeMap<QueryId, Arc<str>>,
    /// docs/spec/sync/pages.yaml, Detected
    detectors: BTreeMap<QueryId, Detector>,
    detected: BTreeMap<Arc<str>, QueryId>,
    kept: BTreeMap<Option<u64>, Vec<Kept>>,
    /// The pages whose lone open pushed an answer not taken yet (docs/spec/sync/pages.yaml,
    /// Detected).
    pushes: BTreeSet<Arc<str>>,
    /// The console output of the runs a page's lone open pushed, printed once its answer is
    /// taken (docs/spec/sync/hosted.yaml, Printed).
    printing: BTreeMap<Arc<str>, Vec<Effect>>,
    /// The function and retained result of each open a subscribed read names, by its query.
    opened: BTreeMap<QueryId, Vec<(String, String)>>,
    asked: BTreeMap<QueryId, Vec<Value>>,
    /// docs/spec/sync/hosted.yaml, Printed
    rereads: BTreeMap<QueryId, Arc<str>>,
    reprinted: BTreeMap<Arc<str>, Vec<String>>,
    dropped: Vec<SubscriberId>,
    /// docs/spec/fields/feeds.yaml, Parked
    undetected: Vec<QueryId>,
    /// Held pages not yet watched, and watched pages no longer held: what the next subscribe
    /// changes, so it costs the pages that came and went, never every page held.
    unwatched: BTreeSet<Arc<str>>,
    unheld: BTreeSet<Arc<str>>,
    /// Watched pages whose latest answer may not be taken up yet: those whose result is newer
    /// than `seen`, the newest result stamp the lane has looked through, and those whose answer a
    /// turn has yet to record as taken.
    untaken: BTreeSet<Arc<str>>,
    /// The watched pages in `untaken`'s place that wait on an event, each holding a result not
    /// taken up: those with a write staged or rows owed to the deployment, woken when the write
    /// is dropped or the rows are sent, and those fenced, woken once the results reach the fence.
    /// A turn never looks at them again before.
    parked: BTreeSet<Arc<str>>,
    fenced: BTreeSet<(Timestamp, Arc<str>)>,
    seen: u64,
    /// What each watch answer whose write is staged changed, by page and the write's
    /// generation: acknowledged to the deployment only once the store holds it.
    staged: BTreeMap<(String, u64), Taken>,
    /// What the store took up of each watched page that the deployment has not been told. The
    /// page's watch is not taken up while it stands here: an answer made before the deployment
    /// learns of it would leave out a row that changed back.
    acks: BTreeMap<String, Taken>,
    /// Pages to release on the deployment: dropped because the store could not hold what they
    /// answered, or whose entry left the scope.
    closing: BTreeSet<Arc<str>>,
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
    /// The entries whose page an application waits on, opened ahead of the hold's traffic.
    front: Front,
    /// Each staged page its hold has named, by the id it was staged under, until the write that
    /// moves it lands: a write staged for it before lands under that id.
    renamed: BTreeMap<String, String>,
    /// The pages each staged read's naming moves, by the read's token, until that write lands.
    naming: BTreeMap<String, Vec<(String, String)>>,
    /// The holds of staged reads a store reopened before they answered, to be sent again.
    resend: Vec<storage::RemoteHold>,
    /// Staged pages whose write the store took nothing of: a staged page is re-run only once its
    /// hold names it, so each joins the backlog then.
    unlanded: BTreeSet<Arc<str>>,
    /// The arguments the watches share, for the replica and era they were last written under.
    frame: Option<WatchFrame>,
}

impl RowsLane {
    /// The page the sync query `query` watches, its application function and retained result.
    pub(crate) fn watched_page(&self, query: QueryId) -> Option<(Arc<str>, (String, String))> {
        let page_id = self.watching.get(&query)?;
        Some((Arc::clone(page_id), self.page_of(page_id)?))
    }

    /// Whether the latest answer of `page_id`'s watch prints `lines` (docs/spec/sync/hosted.yaml,
    /// Printed).
    pub(crate) fn prints(&mut self, page_id: &str, base: &SyncClient, lines: &[String]) -> bool {
        let owed = (page_id.to_owned(), 0)..=(page_id.to_owned(), u64::MAX);
        let acking = matches!(
            &self.asking,
            Some(Asking { then: Then::Ack { pages, .. }, .. })
                if pages.iter().any(|(acked, _)| acked == page_id)
        );
        let fenced = self
            .fences
            .get(page_id)
            .copied()
            .flatten()
            .is_some_and(|at| base.version().ts < at);
        if self.acks.contains_key(page_id)
            || self.staged.range(owed).next().is_some()
            || acking
            || fenced
        {
            return false;
        }
        let Some(watch) = self.watches.get_mut(page_id) else {
            return true;
        };
        if let Some(lines) = self.reprinted.remove(page_id) {
            watch.printed = Some(lines);
        }
        let stands = matches!(
            base.latest_results().get(&watch.subscriber_id),
            Some(FunctionResult::Value(value)) if Watch::stands(value)
        );
        let same = watch.printed.as_deref() == Some(lines);
        if !same {
            watch.printed = Some(lines.to_vec());
        }
        !(stands && same)
    }

    /// The application function and retained result of each open the read `query` names.
    pub(crate) fn opens_of(&self, query: QueryId) -> Option<&[(String, String)]> {
        self.opened.get(&query).map(Vec::as_slice)
    }

    /// The read `query` was answered and let go of.
    pub(crate) fn released(&mut self, query: QueryId) {
        self.opened.remove(&query);
        self.asked.remove(&query);
        self.rereads.remove(&query);
    }

    /// docs/spec/sync/hosted.yaml, Printed
    pub(crate) fn reread(&mut self, query: QueryId, lines: &[String]) {
        if let Some(page_id) = self.rereads.get(&query) {
            self.reprinted.insert(Arc::clone(page_id), lines.to_vec());
        }
    }

    /// The held page a lone open's latest run answered, whose lines print as that page's
    /// (docs/spec/sync/hosted.yaml, Printed).
    pub(crate) fn printed(
        &self,
        query: QueryId,
        base: &SyncClient,
    ) -> Option<(Arc<str>, (String, String))> {
        let detector = self.detectors.get(&query)?;
        detector.lone.as_ref()?;
        let mut pages = detector.pages.iter();
        let (Some(page_id), None) = (pages.next(), pages.next()) else {
            return None;
        };
        match base.latest_results().get(&detector.subscriber_id) {
            Some(FunctionResult::Value(answer)) if answer.get("detections").is_some() => {
                Some((Arc::clone(page_id), self.page_of(page_id)?))
            }
            _ => None,
        }
    }

    /// Holds a lone open's run's output until its answer is taken (docs/spec/sync/hosted.yaml,
    /// Printed).
    pub(crate) fn defer(&mut self, page_id: &Arc<str>, effect: Effect) {
        self.printing
            .entry(Arc::clone(page_id))
            .or_default()
            .push(effect);
    }

    /// docs/spec/sync/hosted.yaml, Printed
    pub(crate) fn detecting(&self, query: QueryId) -> bool {
        self.detectors.contains_key(&query)
            || self
                .kept
                .values()
                .flatten()
                .any(|kept| kept.subscriber_id.query() == query)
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
        // docs/spec/sync/pages.yaml, Staged
        if !dormant
            && !self.watches.contains_key(&page_id)
            && !PageRead::staged(&page_id)
            && !self.detected.contains_key(&page_id)
        {
            self.unwatched.insert(Arc::clone(&page_id));
        }
        self.unheld.remove(&page_id);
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
    fn forget(&mut self, page_id: &str) -> bool {
        self.undetect(page_id);
        self.dormant.remove(page_id);
        self.untold(page_id);
        self.landed.remove(page_id);
        self.unlanded.remove(page_id);
        if let Some((page_id, Some(at))) = self.fences.remove_entry(page_id) {
            self.fenced.remove(&(at, page_id));
        }
        self.parked.remove(page_id);
        if let Some((page_id, at)) = self.answered.remove_entry(page_id) {
            self.answered_order.remove(&(at, page_id));
        }
        self.current.remove(page_id);
        let Some((page_id, held)) = self.pages.remove_entry(page_id) else {
            return false;
        };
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
            self.opening.insert(held.scope);
        }
        true
    }

    fn undetect(&mut self, page_id: &str) {
        self.pushes.remove(page_id);
        self.printing.remove(page_id);
        let Some((page_id, query)) = self.detected.remove_entry(page_id) else {
            return;
        };
        if let Some(detector) = self.detectors.get_mut(&query) {
            detector.pages.remove(&page_id);
            if detector.pages.is_empty() {
                if let Some(detector) = self.detectors.remove(&query) {
                    self.dropped.push(detector.subscriber_id);
                    self.undetected.push(query);
                }
            }
        }
        self.unstand(&page_id);
        if self.pages.contains_key(&page_id)
            && !PageRead::staged(&page_id)
            && !self.watches.contains_key(&page_id)
        {
            self.unwatched.insert(page_id);
        }
    }

    fn undetect_all(&mut self) {
        self.pushes.clear();
        self.printing.clear();
        for (query, detector) in std::mem::take(&mut self.detectors) {
            self.dropped.push(detector.subscriber_id);
            self.undetected.push(query);
            for page_id in detector.pages {
                self.detected.remove(&page_id);
                self.unstand(&page_id);
                if self.pages.contains_key(&page_id)
                    && !PageRead::staged(&page_id)
                    && !self.watches.contains_key(&page_id)
                {
                    self.unwatched.insert(page_id);
                }
            }
        }
    }

    fn fire(&mut self, query: QueryId) {
        let Some(pages) = self
            .detectors
            .get(&query)
            .map(|detector| detector.pages.clone())
        else {
            return;
        };
        for page_id in pages {
            self.undetect(&page_id);
        }
    }

    fn unsubscribe(&mut self, session: &mut Session) {
        for subscriber_id in std::mem::take(&mut self.dropped) {
            self.opened.remove(&subscriber_id.query());
            self.asked.remove(&subscriber_id.query());
            self.rereads.remove(&subscriber_id.query());
            session.base.unsubscribe(subscriber_id);
        }
    }

    fn stand(&mut self, page_id: &Arc<str>) {
        if self.current.insert(Arc::clone(page_id)) {
            if let Some(at) = self.answered.get(page_id) {
                self.answered_order.remove(&(*at, Arc::clone(page_id)));
            }
        }
    }

    fn unstand(&mut self, page_id: &Arc<str>) {
        if self.current.remove(page_id) {
            if let Some(at) = self.answered.get(page_id) {
                self.answered_order.insert((*at, Arc::clone(page_id)));
            }
        }
    }

    fn detect(&mut self, session: &mut Session) -> RemoteResult<()> {
        let results = session.base.latest_results();
        let mut fired = Vec::new();
        let mut moved = Vec::new();
        let mut pushed = Vec::new();
        for query in results.since(self.seen) {
            let Some(detector) = self.detectors.get(&query) else {
                continue;
            };
            let Some(lone) = &detector.lone else {
                if Self::fired(results, &detector.subscriber_id) {
                    fired.push(query);
                }
                continue;
            };
            match Pushed::of(results, &detector.subscriber_id, lone) {
                Pushed::Held => {}
                Pushed::Stands(stamp) => moved.push((query, stamp)),
                Pushed::Push => pushed.extend(detector.pages.iter().cloned()),
                Pushed::Fire => fired.push(query),
            }
        }
        for (query, stamp) in moved {
            self.restamp(session, query, stamp);
        }
        for page_id in pushed {
            self.unstand(&page_id);
            self.pushes.insert(page_id);
        }
        if fired.is_empty() {
            return Ok(());
        }
        for query in fired {
            self.fire(query);
        }
        self.unsubscribe(session);
        self.watched(session)?;
        Ok(())
    }

    pub(crate) fn undetected(&mut self) -> Vec<QueryId> {
        std::mem::take(&mut self.undetected)
    }

    pub(crate) fn detects(&self, front: Option<u64>) -> bool {
        let asking = match front {
            Some(open) => self.ahead.get(&open),
            None => self.asking.as_ref(),
        };
        matches!(
            asking,
            Some(Asking {
                then: Then::Open { .. },
                step: Asked::Read,
                ..
            })
        )
    }

    /// docs/spec/sync/pages.yaml, Detected
    pub(crate) fn keep(
        &mut self,
        session: &mut Session,
        subscriber_id: SubscriberId,
        front: Option<u64>,
    ) -> RemoteResult<Option<FunctionResult>> {
        let query = subscriber_id.query();
        let opens = self.asked.remove(&query);
        let lone = opens.as_ref().is_some_and(|opens| opens.len() == 1)
            && Self::single(session.base.latest_results().get(&subscriber_id));
        let taken = if lone {
            session.base.lift(subscriber_id)
        } else {
            session.base.take(subscriber_id)
        };
        let Some(result) = taken else {
            return Ok(None);
        };
        let stamp = session.base.latest_results().stamp(&subscriber_id);
        self.opened.remove(&query);
        self.unkeep(front);
        let asking = match front {
            Some(open) => self.ahead.get(&open),
            None => self.asking.as_ref(),
        };
        let (FunctionResult::Value(answer), Some(opens), Some(asking)) = (&result, opens, asking)
        else {
            if lone {
                session.base.unsubscribe(subscriber_id);
            }
            return Ok(Some(result));
        };
        let (
            Some(Value::Array(detections)),
            Some(Value::Array(groups)),
            Then::Open { opens: held, .. },
        ) = (
            answer.get("detections"),
            answer
                .get("registration")
                .and_then(|registration| registration.get("groups")),
            &asking.then,
        )
        else {
            if lone {
                session.base.unsubscribe(subscriber_id);
            }
            return Ok(Some(result));
        };
        let path = protocol::pull_function()?.into_udf_path();
        let carried = answer.get("opened").is_some();
        let mut asked = Vec::with_capacity(groups.len());
        let mut shared = Vec::new();
        let mut standing = None;
        for (((open, held), detection), group) in
            opens.into_iter().zip(held).zip(detections).zip(groups)
        {
            let Value::String(detection) = detection else {
                continue;
            };
            if group.get("refused").is_some() {
                continue;
            }
            let request = PageRequest::Detect {
                open,
                detection: detection.clone(),
                push: lone,
            };
            let args = SyncClient::serialize(request.args(
                &session.config.runtime,
                asking.replica.as_str(),
                asking.era,
            )?);
            if let (true, Some(stamp), PageRequest::Detect { open, .. }) = (lone, stamp, request) {
                let detection = detection.clone();
                let (stamp, asked, args) = if carried {
                    shared.extend(session.base.query_of(&path, &args));
                    (None, Some(detection.clone()), Some(args))
                } else {
                    session.base.restate(query, args);
                    (Some(stamp), None, None)
                };
                standing = Some((
                    Arc::clone(&held.scope),
                    Lone {
                        stamp,
                        detection,
                        asked,
                        open,
                    },
                    args,
                ));
                continue;
            }
            shared.extend(session.base.query_of(&path, &args));
            asked.push((Arc::clone(&held.scope), args));
        }
        self.share(session, shared)?;
        let standing = Self::stance(session, subscriber_id, lone, &path, standing);
        self.keeping(session, front, &path, asked, standing)?;
        Ok(Some(result))
    }

    /// docs/spec/sync/pages.yaml, Detected
    fn stance(
        session: &mut Session,
        subscriber_id: SubscriberId,
        lone: bool,
        path: &UdfPath,
        standing: Option<(Arc<str>, Lone, Option<SerializedArgs>)>,
    ) -> Option<(Arc<str>, SubscriberId, Lone)> {
        match standing {
            Some((scope, lone, Some(args))) => {
                session.base.unsubscribe(subscriber_id);
                Some((
                    scope,
                    session.base.subscribe_serialized(path.clone(), args),
                    lone,
                ))
            }
            Some((scope, lone, None)) => Some((scope, subscriber_id, lone)),
            None => {
                if lone {
                    session.base.unsubscribe(subscriber_id);
                }
                None
            }
        }
    }

    /// Whether a read answered one group of one page, which its lone open's later answers can
    /// be taken as (docs/spec/sync/pages.yaml, Detected).
    fn single(result: Option<&FunctionResult>) -> bool {
        let Some(FunctionResult::Value(answer)) = result else {
            return false;
        };
        match answer
            .get("registration")
            .and_then(|registration| registration.get("groups"))
        {
            Some(Value::Array(groups)) => matches!(
                groups.as_slice(),
                [group] if matches!(group.get("pages"), Some(Value::Array(pages)) if pages.len() == 1)
            ),
            _ => false,
        }
    }

    /// The detections `asked` subscribes in place of a read's opens, and the lone open
    /// `standing` as its own.
    fn keeping(
        &mut self,
        session: &mut Session,
        front: Option<u64>,
        path: &UdfPath,
        asked: Vec<(Arc<str>, SerializedArgs)>,
        standing: Option<(Arc<str>, SubscriberId, Lone)>,
    ) -> RemoteResult<()> {
        let mut kept = asked
            .into_iter()
            .map(|(scope, args)| Kept {
                scope,
                subscriber_id: session.base.subscribe_serialized(path.clone(), args),
                lone: None,
            })
            .collect::<Vec<_>>();
        kept.extend(standing.map(|(scope, subscriber_id, lone)| Kept {
            scope,
            subscriber_id,
            lone: Some(lone),
        }));
        self.kept.insert(front, kept);
        session.need()
    }

    fn share(&mut self, session: &mut Session, shared: Vec<QueryId>) -> RemoteResult<()> {
        let shared = shared
            .into_iter()
            .filter(|query| self.detectors.contains_key(query))
            .collect::<Vec<_>>();
        for query in &shared {
            self.fire(*query);
        }
        if !shared.is_empty() {
            self.watched(session)?;
        }
        self.unsubscribe(session);
        Ok(())
    }

    /// docs/spec/sync/pages.yaml, Detected
    fn fired(results: &QueryResults, detector: &SubscriberId) -> bool {
        match results.get(detector) {
            None => false,
            Some(FunctionResult::Value(answer)) => {
                answer.get("detected") != Some(&Value::Boolean(false))
            }
            Some(_) => true,
        }
    }

    fn digest(detections: &Value) -> Option<&str> {
        match detections {
            Value::Array(detections) => detections.first()?.as_str(),
            _ => None,
        }
    }

    /// A lone open answered again what its page holds: the page stands at its new stamp.
    fn restamp(&mut self, session: &mut Session, query: QueryId, stamp: u64) {
        let Some(detector) = self.detectors.get_mut(&query) else {
            return;
        };
        let Some(lone) = &mut detector.lone else {
            return;
        };
        lone.stamp = Some(stamp);
        session.base.settle(detector.subscriber_id);
        let pages = detector.pages.iter().cloned().collect::<Vec<_>>();
        for page_id in pages {
            self.pushes.remove(&page_id);
            self.printing.remove(&page_id);
            if self.stands(session.base.latest_results(), &page_id) {
                self.stand(&page_id);
            }
        }
    }

    /// Whether `page_id`'s detection stands for what the store holds of it: a lone open's only
    /// once the page holds its latest answer (docs/spec/sync/pages.yaml, Applied).
    fn stands(&self, results: &QueryResults, page_id: &str) -> bool {
        let Some(detector) = self
            .detected
            .get(page_id)
            .and_then(|query| self.detectors.get(query))
            .filter(|_| !PageRead::staged(page_id))
        else {
            return false;
        };
        let Some(lone) = &detector.lone else {
            return true;
        };
        !self.pushes.contains(page_id)
            && !self.takes(page_id)
            && results.stamp(&detector.subscriber_id) == lone.stamp
    }

    /// Whether the request on the wire holds the answer `page_id`'s lone open pushed.
    fn takes(&self, page_id: &str) -> bool {
        matches!(
            &self.asking,
            Some(Asking { then: Then::Rerun { page_id: asked, take: true, .. }, .. }) if **asked == *page_id
        )
    }

    fn unkeep(&mut self, front: Option<u64>) {
        for kept in self.kept.remove(&front).into_iter().flatten() {
            self.dropped.push(kept.subscriber_id);
        }
    }

    /// docs/spec/sync/pages.yaml, Detected
    fn kept(
        &mut self,
        session: &mut Session,
        owned: &[(PageAnswer, HeldPage)],
        front: Option<u64>,
    ) -> BTreeMap<String, QueryId> {
        let mut parking = BTreeMap::new();
        let Some(kept) = self.kept.remove(&front) else {
            return parking;
        };
        let mut answered = BTreeMap::<&str, (BTreeSet<Arc<str>>, Vec<&str>)>::new();
        for (answer, held) in owned {
            if let PageAnswer::Rows { page_id, page } = answer {
                let (pages, fields) = answered.entry(&held.scope).or_default();
                pages.insert(self.page_key(page_id));
                fields.extend(page.merge.iter().map(|merge| merge.reference.as_str()));
            }
        }
        for Kept {
            scope,
            subscriber_id,
            mut lone,
        } in kept
        {
            let Some((pages, fields)) = answered.remove(&*scope) else {
                self.dropped.push(subscriber_id);
                continue;
            };
            let results = session.base.latest_results();
            let fired = match &mut lone {
                None => Self::fired(results, &subscriber_id),
                Some(lone) => match Pushed::of(results, &subscriber_id, lone) {
                    Pushed::Held => false,
                    Pushed::Stands(stamp) => {
                        lone.stamp = Some(stamp);
                        session.base.settle(subscriber_id);
                        false
                    }
                    Pushed::Push | Pushed::Fire => true,
                },
            };
            if fired {
                self.dropped.push(subscriber_id);
                continue;
            }
            let query = subscriber_id.query();
            for page_id in &pages {
                self.detected.insert(Arc::clone(page_id), query);
            }
            parking.extend(fields.into_iter().map(|field| (field.to_owned(), query)));
            match self.detectors.entry(query) {
                Entry::Occupied(mut shared) => {
                    shared.get_mut().pages.extend(pages);
                    self.dropped.push(subscriber_id);
                }
                Entry::Vacant(free) => {
                    free.insert(Detector {
                        subscriber_id,
                        pages,
                        lone,
                    });
                }
            }
        }
        parking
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

    /// Takes up a scope write: entries it released close their pages, and entries it held open
    /// theirs or reopen them at a moved pin. An entry no scope of this session named, restored at
    /// open, is not one that left. Costs the entries the write names, never the scope held.
    pub(crate) fn rescope(
        &mut self,
        released: &BTreeSet<Arc<str>>,
        held: &BTreeSet<Arc<str>>,
        scope: &mut Scope,
    ) {
        self.scoped = true;
        self.unread.append(&mut scope.unread());
        for key in released {
            let standing = self.standings.remove(key);
            self.count(standing, None);
            self.opening.remove(key);
            self.front.remove(key);
            self.orphans.remove(key);
            self.rereading.remove(key);
            self.pins.remove(key);
            self.repinning.remove(key);
            // The key stays named: pages of it that restore finds later close there.
            if self.subscribed.contains(key) {
                let pages = self
                    .entry_pages(key)
                    .map(|(_, page_id)| Arc::clone(page_id))
                    .collect::<Vec<_>>();
                self.closing.extend(pages);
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
                        !PageRead::staged(page_id)
                            && !self.asks(page_id)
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
                .and_then(|page| Some((page.seam.clone(), page.end()?.0)))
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
        let (held, keys, holds) = session.store.read(|store| {
            let remote = store.remote();
            Ok((
                remote.held().list()?,
                remote.subscription().list()?,
                remote.hold().list()?,
            ))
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
            let page_id = Arc::<str>::from(page_id);
            if !self.standings.contains_key(page.scope.as_str())
                && self.subscribed.contains(page.scope.as_str())
            {
                self.closing.insert(Arc::clone(&page_id));
            }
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
                base: page.base,
                fresh: None,
                seam: page.seam,
            };
            self.hold(page_id, held);
        }
        // A hold a store closed before it answered is sent again; a page staged under one the
        // store no longer holds is let go of as a superseded page is (docs/spec/sync/pages.yaml,
        // Staged).
        for hold in holds {
            if hold.era == self.era && self.staged(&hold.token).next().is_some() {
                self.resend.push(hold);
            } else {
                self.unhold(pulls, &hold.token, Vec::new());
            }
        }
        let unheld = self
            .pages
            .keys()
            .filter(|page_id| {
                PageRead::token(page_id)
                    .is_some_and(|token| !self.resend.iter().any(|hold| hold.token == token))
            })
            .cloned()
            .collect::<Vec<_>>();
        for page_id in unheld {
            self.forget(&page_id);
            self.superseding.push(Self::key(&page_id));
            self.superseded.push(Self::key(&page_id));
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
        self.restored = true;
        Ok(())
    }

    /// Drops a page whose rows the store may not hold as the deployment believes it does: its
    /// rows leave, the deployment forgets it, and its scope entry opens a fresh one.
    pub(crate) fn discard(&mut self, pulls: &mut PullLane, page_id: &str) {
        let scope = self.pages.get(page_id).map(|held| Arc::clone(&held.scope));
        self.forget(page_id);
        self.closing.insert(self.page_key(page_id));
        Self::release(pulls, Self::key(page_id));
        // A take closes the page but opens nothing: only a reconcile opens the entry.
        if let Some(scope) = scope {
            self.reopen(scope);
        }
    }

    /// The store refused a page's rows. The deployment believes this replica holds what it
    /// answered, so the page is dropped and its entry reads its pages whole again, every row
    /// carried. A page the store refuses again after that read answers what this store cannot
    /// hold: it stays held, its part cleared as a refused answer's is, its refusal reported once,
    /// and it is read whole again only once its watch answers something else, or the session
    /// reconnects. The write of a refused page that carries no row is the store's own failure.
    pub(crate) fn refuse(
        &mut self,
        session: &mut Session,
        pulls: &mut PullLane,
        page_id: &str,
        generation: u64,
        error: RemoteError,
    ) -> RemoteResult<()> {
        let page_id = &self.current(page_id);
        self.undetect(page_id);
        let Some(held) = self.pages.get(page_id) else {
            return Ok(());
        };
        let scope = Arc::clone(&held.scope);
        if self.refusing.contains_key(page_id)
            && held
                .fresh
                .as_ref()
                .is_some_and(|fresh| fresh.generation == Some(generation))
        {
            return Err(error);
        }
        if !self.refusing.contains_key(page_id) && self.rereading.insert(Arc::clone(&scope)) {
            self.discard(pulls, page_id);
            return Ok(());
        }
        self.refusing.entry(page_id.to_owned()).or_insert(held.base);
        if self.mark(&scope, Mark::Failed, true) {
            self.refusals.insert(scope, Some(error.cause().into()));
        }
        let Some(mut held) = self.pages.get(page_id).map(HeldPage::asked) else {
            return Ok(());
        };
        let position = held.position.clone();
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

    /// The deployment refused the hold of what an open or re-run read. An open's entry is
    /// withheld, the pages it staged let go of; a re-run's pages, which the deployment still holds
    /// at the base the device does, are dropped, so their entries read them whole and hold them
    /// again as an open.
    fn withheld(&mut self, session: &Session, pulls: &mut PullLane, then: Then, why: &Refused) {
        match then {
            Then::Hold { token } => self.unstaged(session, pulls, &token, Some(why)),
            Then::Rerun {
                page_id, riding, ..
            } => {
                self.discard(pulls, &page_id);
                self.rode(pulls, riding.as_deref());
            }
            Then::Open { .. } | Then::Remove { .. } | Then::Close { .. } | Then::Ack { .. } => {}
        }
    }

    /// The pages staged under `token`, by id.
    fn staged(&self, token: &str) -> impl Iterator<Item = &Arc<str>> {
        let prefix = PageRead::slots(token);
        self.pages
            .range::<str, _>((Bound::Included(prefix.as_str()), Bound::Unbounded))
            .map(|(page_id, _)| page_id)
            .take_while(move |page_id| page_id.starts_with(&prefix))
    }

    /// The id a page staged as `page_id` is held under once its hold named it, else `page_id`.
    fn current(&self, page_id: &str) -> Arc<str> {
        self.page_key(self.renamed.get(page_id).map_or(page_id, String::as_str))
    }

    /// Sends again the hold of a read a store closed before it answered, which its group's
    /// redemption answers with the ids it named before, if it did (docs/spec/sync/pages.yaml,
    /// Staged). One read under another replica than `replica`, or at an era the lane has left,
    /// holds nothing it may name: its pages are let go of.
    fn again(
        &mut self,
        session: &mut Session,
        pulls: &mut PullLane,
        hold: storage::RemoteHold,
        replica: &ReplicaId,
    ) -> RemoteResult<()> {
        let storage::RemoteHold {
            token,
            registration,
            era,
        } = hold;
        let read = registration
            .get("scope")
            .and_then(|scope| scope.get("replicaId"))
            .and_then(Value::as_str);
        if era != self.era || read != Some(replica.as_str()) {
            self.unstaged(session, pulls, &token, None);
            return Ok(());
        }
        self.request(
            session,
            &PageRequest::Hold {
                registration,
                pins: Vec::new(),
            },
            Then::Hold { token },
        )
    }

    /// Takes up what the hold of the read staged under `token` answered: each page it named is held
    /// under that id from here on, and moved to it in the store behind the writes staged for it;
    /// a page whose group it refused is let go of and its entry withheld (Withheld); and an id it
    /// names for a page let go of since is closed (docs/spec/sync/pages.yaml, Staged).
    fn named_by(
        &mut self,
        session: &mut Session,
        pulls: &mut PullLane,
        token: &str,
        replica: &ReplicaId,
        value: Value,
    ) -> RemoteResult<()> {
        let slots = match Named::decode(value)? {
            Answered::Pages((slots, pinned)) => {
                pulls.feeds.hold_answered(token, replica, pinned);
                slots
            }
            Answered::Rebase(era) => {
                self.rebase(session, era);
                self.unhold(pulls, token, Vec::new());
                return Ok(());
            }
        };
        let mut named = Vec::new();
        for (index, slot) in slots.into_iter().enumerate() {
            let staged = PageRead::slot(token, index);
            match slot {
                Named::Held(page_id) if self.pages.contains_key(staged.as_str()) => {
                    self.name(session, pulls, &staged, &page_id);
                    named.push((staged, page_id));
                }
                Named::Held(page_id) => {
                    if !page_id.is_empty() {
                        self.closing.insert(Arc::from(page_id));
                    }
                }
                Named::Closed => {
                    let why = self
                        .pages
                        .get(staged.as_str())
                        .is_some_and(HeldPage::primary)
                        .then(Refused::retired);
                    self.unstage(session, pulls, &staged, why.as_ref());
                }
                Named::Withheld {
                    refused,
                    code,
                    refusal,
                } => {
                    let why = Refused::answered(&refused, Some(code), refusal, None);
                    self.unstage(session, pulls, &staged, Some(&why));
                }
            }
        }
        self.owed = true;
        self.unhold(pulls, token, named);
        Ok(())
    }

    /// Holds the page staged as `staged` under the id its hold named, `page_id`, as it stands: its
    /// landing, its answer's time, its refusal, a close owed, and a re-run owed by a write the
    /// store took nothing of or by its entry's moved result key.
    fn name(&mut self, session: &Session, pulls: &PullLane, staged: &str, page_id: &str) {
        let Some((staged_id, page)) = self.pages.remove_entry(staged) else {
            return;
        };
        self.unmark(&staged_id, &page);
        self.unfile(page.result_key());
        let id = self.page_key(page_id);
        if self.landed.remove(staged) {
            self.landed.insert(Arc::clone(&id));
        }
        if let Some((staged, at)) = self.answered.remove_entry(staged) {
            self.answered_order.remove(&(at, staged));
            self.answered.insert(Arc::clone(&id), at);
            self.answered_order.insert((at, Arc::clone(&id)));
        }
        if let Some(base) = self.refusing.remove(staged) {
            self.refusing.insert(Arc::clone(&id), base);
        }
        if self.pushes.remove(staged) {
            self.pushes.insert(Arc::clone(&id));
        }
        if let Some(printing) = self.printing.remove(staged) {
            self.printing.insert(Arc::clone(&id), printing);
        }
        let detected = self.detected.remove(staged);
        if let Some(query) = detected {
            if let Some(detector) = self.detectors.get_mut(&query) {
                detector.pages.remove(staged);
                detector.pages.insert(Arc::clone(&id));
            }
            self.detected.insert(Arc::clone(&id), query);
        }
        let closing = self.closing.remove(staged);
        let rerun = self.unlanded.remove(staged)
            || pulls
                .scope
                .get(&page.scope)
                .is_some_and(|entry| entry.result_cache_key != page.result_key());
        self.hold(Arc::clone(&id), page);
        if self.stands(session.base.latest_results(), &id) {
            self.stand(&id);
        }
        if closing {
            self.closing.insert(Arc::clone(&id));
        }
        if rerun {
            self.backlog.push_back(id);
        }
        self.renamed.insert(staged.to_owned(), page_id.to_owned());
    }

    /// Lets go of the page staged as `staged` that its hold holds nothing of, as a dropped query's
    /// page is: its entry withheld for `why` when the hold refused it, its rows released, and its
    /// retained result cleared once no page of its entry stands.
    fn unstage(
        &mut self,
        session: &Session,
        pulls: &mut PullLane,
        staged: &str,
        why: Option<&Refused>,
    ) {
        let Some(scope) = self.pages.get(staged).map(|page| Arc::clone(&page.scope)) else {
            return;
        };
        if let Some(why) = why {
            self.withhold(Arc::clone(&scope), why.clone());
        }
        if self.forget(staged) {
            self.superseding.push(Self::key(staged));
            self.superseded.push(Self::key(staged));
        }
        if why.is_some() && self.entry_pages(&scope).next().is_none() {
            Self::orphan(session, pulls, &scope);
        }
    }

    /// Lets go of every page staged under `token`, as `unstage` does, and of its hold.
    fn unstaged(
        &mut self,
        session: &Session,
        pulls: &mut PullLane,
        token: &str,
        why: Option<&Refused>,
    ) {
        loop {
            let Some(page_id) = self.staged(token).next().cloned() else {
                break;
            };
            self.unstage(session, pulls, &page_id, why);
        }
        self.unhold(pulls, token, Vec::new());
    }

    /// Stages the store's naming of the pages a read staged under `token`, each moved from the
    /// id it was staged under to its page's, and the forgetting of its hold.
    fn unhold(&mut self, pulls: &mut PullLane, token: &str, named: Vec<(String, String)>) {
        pulls.writes.stage_last(PendingRemoteWrite {
            pull_changes: 0,
            read_at: None,
            subscription: format!("{NAME_KEY}{token}"),
            write: RemoteWrite::Name {
                token: token.to_owned(),
                named: named
                    .iter()
                    .map(|(from, to)| (Self::key(from), Self::key(to)))
                    .collect(),
            },
            fields: None,
        });
        self.naming.insert(token.to_owned(), named);
    }

    /// The pages the naming the write under `key` staged moved, each from the store subscription
    /// it was staged under to its page's, once it landed.
    pub(crate) fn named(key: &str) -> Option<&str> {
        key.strip_prefix(NAME_KEY)
    }

    pub(crate) fn moved(&mut self, key: &str) -> Vec<(String, String)> {
        let Some(named) = key
            .strip_prefix(NAME_KEY)
            .and_then(|token| self.naming.remove(token))
        else {
            return Vec::new();
        };
        named
            .into_iter()
            .map(|(from, to)| {
                self.renamed.remove(&from);
                (Self::key(&from), Self::key(&to))
            })
            .collect()
    }

    /// Holds `scope`'s entry back on a refused hold: its refusal reported once, and nothing asked
    /// for it again until the session connects again or the deployment rebases, never on a clock.
    fn withhold(&mut self, scope: Arc<str>, why: Refused) {
        let reasked = self
            .standings
            .get(&scope)
            .is_some_and(|standing| standing.back == Some(Mark::Reasked));
        if self.mark(&scope, Mark::Withheld, true) && !reasked {
            self.refusals.insert(scope, Some(why));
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

    /// A page write committed: the write staged as `generation`.
    pub(crate) fn landed(
        &mut self,
        key: &str,
        read_at: Option<f64>,
        generation: u64,
        results: &QueryResults,
    ) {
        let Some(page_id) = Self::page_id(key) else {
            return;
        };
        let page_id = &self.current(page_id);
        self.told(page_id, generation);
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
        self.stood(page_id, read_at, Some(results));
    }

    /// `page_id` holds what its watch answered at `read_at`: the page has landed, and has
    /// answered at that deployment time.
    fn stood(&mut self, page_id: &str, read_at: Option<f64>, results: Option<&QueryResults>) {
        let Some(page) = self.pages.get(page_id) else {
            return;
        };
        if let Some(at) = read_at.filter(|at| at.is_finite() && !self.dormant.contains(page_id)) {
            let at = at.max(0.0).to_bits();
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
            self.rereading.remove(&entry);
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
        if results.is_some_and(|results| self.stands(results, page_id)) {
            let id = self.page_key(page_id);
            self.stand(&id);
        }
    }

    /// A page write the store took nothing of: its answer was read before a delete this replica
    /// has settled since, so the page is read again.
    pub(crate) fn stale(&mut self, key: &str) {
        let Some(page_id) = Self::page_id(key) else {
            return;
        };
        let page_id = &self.current(page_id);
        self.untold(page_id);
        if PageRead::staged(page_id) {
            if self.pages.contains_key(page_id) {
                self.unlanded.insert(page_id.to_owned());
            }
        } else if self.pages.contains_key(page_id) {
            self.undetect(page_id);
            self.backlog.push_back(page_id.to_owned());
        }
    }

    /// Scope entries still waiting on their first page, and those held back.
    #[must_use]
    pub(crate) fn pending(&self) -> (usize, usize) {
        (self.waiting, self.refused)
    }

    /// The lane's work the deployment has yet to see through: a page request on the wire, each
    /// `ack` owed, each page to close or re-run, queued or held by the pass, and, until the
    /// results reach the newest fence, the transition after a re-run or an `ack`
    /// (docs/spec/sync/pages.yaml, Await), or after the newest push, as Convex's
    /// client counts a mutation in flight until a transition reaches its commit. A scope entry
    /// with no page, or with a page the deployment has not answered, counts in `pending`.
    #[must_use]
    pub(crate) fn owing(&self, session: &Session) -> usize {
        usize::from(self.asking.is_some())
            + self.ahead.len()
            + self.resend.len()
            + self.acks.len()
            + self.closing.len()
            + self.backlog.len()
            + self.pushes.len()
            + self.pass.owed()
            + usize::from(self.through.max(self.pushed) > Some(session.base.version().ts))
    }

    /// Whether the store took on `replica` while this session runs and the lane has not taken it
    /// up yet: its pages open again under it, and the one it left is removed, on the next turn.
    #[must_use]
    pub(crate) fn retiring(&self, replica: &str) -> bool {
        self.retiring.as_deref().is_some_and(|held| held != replica)
    }

    /// Whether a watch holds a result, or a page waits on a re-run, this lane has not taken up.
    #[must_use]
    pub(crate) fn unobserved(&self, session: &Session) -> bool {
        let results = session.base.latest_results();
        !self.backlog.is_empty()
            || !self.acks.is_empty()
            || !self.pushes.is_empty()
            || results.since(self.seen).any(|query| {
                self.watching.contains_key(&query)
                    || self
                        .detectors
                        .get(&query)
                        .is_some_and(|detector| match &detector.lone {
                            None => Self::fired(results, &detector.subscriber_id),
                            Some(lone) => results.stamp(&detector.subscriber_id) != lone.stamp,
                        })
            })
            || !self.parked.is_empty()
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
        }
        self.undetect_all();
        for kept in std::mem::take(&mut self.kept).into_values().flatten() {
            self.dropped.push(kept.subscriber_id);
        }
        self.unsubscribe(session);
        for page_id in std::mem::take(&mut self.current) {
            if let Some(at) = self.answered.get(&page_id) {
                self.answered_order.insert((*at, page_id));
            }
        }
        self.watching.clear();
        self.opened.clear();
        self.asked.clear();
        self.rereads.clear();
        self.reprinted.clear();
        self.unheld.clear();
        self.untaken.clear();
        self.parked.clear();
        self.fenced.clear();
        self.staged.clear();
        self.acks.clear();
        self.unwatched = self
            .pages
            .keys()
            .filter(|page_id| !PageRead::staged(page_id) && !self.dormant.contains(*page_id))
            .cloned()
            .collect();
        self.refusing.clear();
        self.backlog.clear();
        self.fences.clear();
        self.through = None;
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
        for lone in self
            .detectors
            .values_mut()
            .filter_map(|detector| detector.lone.as_mut())
        {
            lone.asked = Some(lone.detection.clone());
        }
        for page_id in std::mem::take(&mut self.refusing).into_keys() {
            if PageRead::staged(&page_id) {
                self.unlanded.insert(page_id);
            } else {
                self.backlog.push_back(page_id);
            }
        }
        let mut rekeying = self
            .pages
            .iter()
            .filter(|(page_id, page)| {
                scope
                    .get(&page.scope)
                    .is_some_and(|entry| entry.result_cache_key != page.result_key())
                    && !self.asks(page_id)
                    && !PageRead::staged(page_id)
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
    /// answered since it was opened or restored, or waits for its hold to name it: `latest` when
    /// no page is held, or when every held page's watch has its latest answer taken up
    /// (docs/spec/sync/pages.yaml, Applied).
    #[must_use]
    pub(crate) fn answered_through(&self, latest: f64) -> Option<f64> {
        if self.pages.is_empty() {
            return Some(latest);
        }
        // A staged id sorts after every id the deployment mints, so the last key finds one.
        if self.answered.len() + self.dormant.len() != self.pages.len()
            || self
                .pages
                .keys()
                .next_back()
                .is_some_and(|id| PageRead::staged(id))
        {
            return None;
        }
        Some(
            self.answered_order
                .first()
                .map_or(latest, |(at, _)| f64::from_bits(*at).min(latest)),
        )
    }

    /// Whether every page the scope holds has landed the latest answer the deployment gave it,
    /// with nothing opening, closing, pending or to be read again: what the device holds is then
    /// every held query's answer at the latest results.
    #[must_use]
    pub(crate) fn quiet(&self, session: &Session) -> bool {
        self.idle()
            && self.ahead.is_empty()
            && self.resend.is_empty()
            && !self.owed
            && self.scoped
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

    /// The deployment holds pages at `era`, and none of this replica's: every page held is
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
        self.unlanded.clear();
        self.orphans.clear();
        self.rereading.clear();
        self.closing.clear();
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

    /// Releases the superseded pages once every scope entry a page serves holds one again: the
    /// writes of the pages that replace them are staged ahead of the release, so a row or field
    /// an answered page holds never leaves between the two. An entry whose first page is read
    /// ahead of the pass is not among those opening.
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
            self.unsubscribe(session);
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
                    if let Some(work) = self.work(session, pulls, work)? {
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
    /// page its re-runs held is watched, as a reconcile's are (docs/spec/sync/pages.yaml, Staged).
    fn advanced(&mut self, session: &mut Session) -> RemoteResult<()> {
        if self.rebased || self.reopening {
            self.owed = true;
        } else {
            self.watched(session)?;
        }
        Ok(())
    }

    /// One step of a reconcile: pages whose entry left are closed, entries without a page open
    /// one, and the watches are taken up, until nothing rebased or reopened.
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
                if let Some(hold) = self.resend.pop() {
                    self.again(session, pulls, hold, &replica)?;
                    self.pass = Pass::Reconcile(Stage::Retire(replica));
                    return Ok(());
                }
                let closing = self.plan().into();
                self.pass = Pass::Reconcile(Stage::Close {
                    first: true,
                    closing,
                });
            }
            Stage::Close { first, mut closing } => {
                if self.close(session, &mut closing)? {
                    self.pass = Pass::Reconcile(Stage::Close { first, closing });
                    return Ok(());
                }
                if first && self.pages.is_empty() && pulls.scope.is_empty() {
                    self.settle(session, pulls)?;
                    return Ok(());
                }
                self.watched(session)?;
                let ready = std::mem::take(&mut self.opening).into_iter().collect();
                self.pass = Pass::Reconcile(Stage::Open(Opening {
                    ready,
                    waiting: Vec::new(),
                    late: None,
                }));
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
            Stage::Take(work) => match self.work(session, pulls, work)? {
                Some(work) => self.pass = Pass::Reconcile(Stage::Take(work)),
                None => self.looped(session, pulls)?,
            },
        }
        Ok(())
    }

    /// A reconcile's take ended: one that rebased or reopened closes and opens again, and one
    /// that did not ends with the scope's pages watched and the superseded ones released.
    fn looped(&mut self, session: &mut Session, pulls: &mut PullLane) -> RemoteResult<()> {
        let rebased = std::mem::take(&mut self.rebased);
        if !rebased && !std::mem::take(&mut self.reopening) {
            // Nothing on the deployment reaches a page but its watch, so every page this pass
            // opened or re-ran is watched before the pass settles.
            self.watched(session)?;
            self.settle(session, pulls)?;
            return Ok(());
        }
        let closing = self.plan().into();
        self.pass = Pass::Reconcile(Stage::Close {
            first: false,
            closing,
        });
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

    /// Opens every entry of the interactive class waiting, in one read beside the hold's own
    /// traffic and any such read on the wire. Only once the lane stands on the session's replica,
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

    /// Puts the opens `batch` gathered on the wire as one read, `ahead` of the hold's traffic or
    /// as its request.
    fn send(
        &mut self,
        session: &mut Session,
        batch: Batch,
        front: Option<u64>,
    ) -> RemoteResult<()> {
        for (held, pin) in batch.opens.iter().zip(batch.pins) {
            self.pins.insert(Arc::clone(&held.scope), pin);
        }
        let token =
            (batch.values.len() == 1).then(|| value::Hex::encode(&session.entropy.read()[..16]));
        self.ask(
            session,
            &PageRequest::Open {
                opens: batch.values,
                token,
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
            base: None,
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

    /// What the watches answered since the lane last looked: their answers are taken up at once,
    /// and the next page to re-run comes back as the work it needs, the pages to close and the
    /// page to re-run, when it needs the deployment.
    fn take(
        &mut self,
        session: &mut Session,
        pulls: &mut PullLane,
        tick: &mut RemoteTick,
    ) -> RemoteResult<Option<Work>> {
        self.detect(session)?;
        if pulls.writes.holds(PAGE_KEY) {
            return Ok(None);
        }
        self.sweep(session, pulls)?;
        let ((watched, results), fault) = self.watch_answers(session);
        if !watched.is_empty() {
            let taken = Self::taken(&watched);
            match self.apply(session, pulls, watched, None) {
                Ok(applied) => tick.merge(applied),
                Err(error) => {
                    self.untaken
                        .extend(results.into_iter().map(|(page_id, _)| page_id));
                    return Err(error);
                }
            }
            self.stage_acks(taken);
            self.took(session, results);
            return fault.map_or(Ok(None), Err);
        }
        if let Some(fault) = fault {
            return Err(fault);
        }
        // Every page owed goes in one request, as many as Convex takes as one function's
        // arguments; the rest stay owed for the next.
        let replica = session.replica()?;
        let frame = PageRequest::Ack { pages: Vec::new() }.args(
            &session.config.runtime,
            replica.as_str(),
            self.era,
        )?;
        let room = Limits::FUNCTION_ARGUMENT_BYTES
            .saturating_sub(Value::Array(vec![Value::Object(frame)]).size());
        let mut used = 0;
        let mut pages = Vec::new();
        let mut named = Vec::new();
        let mut owed = std::mem::take(&mut self.acks).into_iter();
        while let Some((page_id, taken)) = owed.next() {
            if !self.pages.contains_key(page_id.as_str()) {
                self.unpark(&page_id);
                continue;
            }
            let page = taken.page(&page_id);
            used += page.size();
            if !named.is_empty() && (named.len() == Limits::ARRAY_ITEMS || used > room) {
                self.acks.insert(page_id, taken);
                self.acks.extend(owed);
                break;
            }
            self.unpark(&page_id);
            named.push(page);
            pages.push((page_id, taken));
        }
        if !pages.is_empty() {
            let then = Then::Ack {
                pages,
                acknowledged: 0,
            };
            self.request(session, &PageRequest::Ack { pages: named }, then)?;
            return Ok(None);
        }
        let mut rerun = self.push(session);
        while let Some(page_id) = rerun.is_none().then(|| self.backlog.pop_front()).flatten() {
            if self.pages.contains_key(&page_id) && !PageRead::staged(&page_id) {
                rerun = Some(page_id);
                break;
            }
        }
        let closing = self.plan().into();
        Ok(Some(Work { closing, rerun }))
    }

    /// Puts a take's next request on the wire: the pages it closes, then the page it re-runs.
    /// The work left, or nothing once it is done.
    fn work(
        &mut self,
        session: &mut Session,
        pulls: &mut PullLane,
        mut work: Work,
    ) -> RemoteResult<Option<Work>> {
        if self.close(session, &mut work.closing)? {
            return Ok(Some(work));
        }
        let Some(page_id) = work.rerun.take() else {
            return Ok(None);
        };
        if self.pushes.remove(&page_id) {
            self.retake(session, pulls, page_id)?;
            if self.asking.is_none() {
                work.rerun = self.push(session);
            }
            return Ok(Some(work));
        }
        let request = PageRequest::Rerun {
            base: self.pages.get(&page_id).and_then(|held| held.base),
            page_id: page_id.to_string(),
        };
        self.request(
            session,
            &request,
            Then::Rerun {
                page_id,
                take: false,
                riding: None,
            },
        )?;
        Ok(Some(work))
    }

    /// The next page whose lone open's pushed answer can be taken: once the results reach the
    /// newest push answered, as an open's read is (docs/spec/sync/pages.yaml, Detected).
    fn push(&self, session: &Session) -> Option<Arc<str>> {
        if !self.reaches(session) {
            return None;
        }
        self.pushes
            .iter()
            .find(|page_id| !PageRead::staged(page_id))
            .cloned()
    }

    /// Takes the answer `page_id`'s lone open pushed as a re-run's read of the page, held by the
    /// re-run's hold, when it reads the page's own range; the page is watched otherwise
    /// (docs/spec/sync/pages.yaml, Detected).
    fn retake(
        &mut self,
        session: &mut Session,
        pulls: &mut PullLane,
        page_id: Arc<str>,
    ) -> RemoteResult<()> {
        let Some(&query) = self.detected.get(&page_id) else {
            return Ok(());
        };
        let Some(detector) = self.detectors.get(&query) else {
            return Ok(());
        };
        let Some(lone) = detector.lone.clone() else {
            return Ok(());
        };
        let subscriber = detector.subscriber_id;
        let alone = detector.pages.len() == 1;
        let results = session.base.latest_results();
        let stamp = results.stamp(&subscriber);
        let printing = self.printing.remove(&page_id).unwrap_or_default();
        match Pushed::of(results, &subscriber, &lone) {
            Pushed::Held => {
                if self.stands(results, &page_id) {
                    self.stand(&page_id);
                }
                return Ok(());
            }
            Pushed::Stands(stamp) => {
                self.restamp(session, query, stamp);
                return Ok(());
            }
            Pushed::Fire => {
                self.fire(query);
                return Ok(());
            }
            Pushed::Push => {}
        }
        let held = self
            .pages
            .get(&page_id)
            .filter(|held| alone && held.answered && !self.refusing.contains_key(&page_id))
            .and_then(|held| Some((held.base?, held.end.clone())));
        let read = match (held, session.base.lift(subscriber)) {
            (Some((base, end)), Some(FunctionResult::Value(value))) => {
                let detection = value
                    .get("detections")
                    .and_then(Self::digest)
                    .map(str::to_owned);
                let carried = value.get("opened").is_some();
                match (PageRead::decode(value)?, detection) {
                    (Answered::Pages(mut read), Some(detection))
                        if read
                            .alone()
                            .is_some_and(|page| End::skeleton(page.get("result")) == end) =>
                    {
                        read.rerun(&page_id, base + 2);
                        Some((read, detection, carried))
                    }
                    _ => None,
                }
            }
            _ => None,
        };
        session.base.settle(subscriber);
        let (Some((read, detection, carried)), Some(stamp)) = (read, stamp) else {
            self.fire(query);
            return Ok(());
        };
        let replica = session.replica()?;
        let args = SyncClient::serialize(
            PageRequest::Detect {
                open: lone.open,
                detection: detection.clone(),
                push: true,
            }
            .args(&session.config.runtime, replica.as_str(), self.era)?,
        );
        if carried && lone.asked.is_none() {
            self.detecting_anew(session, pulls, query, args, detection)?;
        } else {
            session.base.restate(query, args);
            if let Some(Detector {
                lone: Some(lone), ..
            }) = self.detectors.get_mut(&query)
            {
                lone.stamp = Some(stamp);
                lone.detection = detection;
            }
        }
        let asking = Asking {
            replica,
            era: self.era,
            then: Then::Rerun {
                page_id,
                take: true,
                riding: None,
            },
            step: Asked::Read,
        };
        let snapshot = session.results_ts;
        session.effects.extend(printing);
        self.hold_read(session, pulls, asking, read, snapshot, None)?;
        Ok(())
    }

    /// docs/spec/sync/pages.yaml, Detected
    fn detecting_anew(
        &mut self,
        session: &mut Session,
        pulls: &mut PullLane,
        query: QueryId,
        args: SerializedArgs,
        detection: String,
    ) -> RemoteResult<()> {
        let Some(Detector {
            subscriber_id,
            pages,
            lone: Some(lone),
        }) = self.detectors.remove(&query)
        else {
            return Ok(());
        };
        let path = protocol::pull_function()?.into_udf_path();
        let shared = session.base.query_of(&path, &args).into_iter().collect();
        self.share(session, shared)?;
        let detector = session.base.subscribe_serialized(path, args);
        let anew = detector.query();
        for page_id in &pages {
            self.detected.insert(Arc::clone(page_id), anew);
        }
        pulls.feeds.repark(query, anew);
        self.dropped.push(subscriber_id);
        self.unsubscribe(session);
        self.detectors.insert(
            anew,
            Detector {
                subscriber_id: detector,
                pages,
                lone: Some(Lone {
                    stamp: None,
                    asked: Some(detection.clone()),
                    detection,
                    open: lone.open,
                }),
            },
        );
        Ok(())
    }

    /// Puts the close of the pages at the front of `closing` on the wire, as many as Convex takes
    /// as one function's arguments; whether any went.
    fn close(
        &mut self,
        session: &mut Session,
        closing: &mut VecDeque<Arc<str>>,
    ) -> RemoteResult<bool> {
        if closing.is_empty() {
            return Ok(false);
        }
        let replica = session.replica()?;
        let frame = PageRequest::Close {
            page_ids: Vec::new(),
        }
        .args(&session.config.runtime, replica.as_str(), self.era)?;
        let room = Limits::FUNCTION_ARGUMENT_BYTES.saturating_sub(Value::Object(frame).size());
        let mut used = 0;
        let mut page_ids = Vec::new();
        while let Some(page_id) = closing.front() {
            let page_id = Value::String(page_id.to_string());
            used += page_id.size();
            if !page_ids.is_empty() && (page_ids.len() == Limits::ARRAY_ITEMS || used > room) {
                break;
            }
            closing.pop_front();
            if let Value::String(page_id) = page_id {
                page_ids.push(page_id);
            }
        }
        self.request(
            session,
            &PageRequest::Close {
                page_ids: page_ids.clone(),
            },
            Then::Close { page_ids },
        )?;
        Ok(true)
    }

    /// Puts `request` on the wire as the hold's own request, its answer continuing `then`.
    fn request(
        &mut self,
        session: &mut Session,
        request: &PageRequest,
        then: Then,
    ) -> RemoteResult<()> {
        self.ask(session, request, then, None)
    }

    /// Puts `request` on the wire, `ahead` of the hold's traffic or as its request: a watching
    /// replica's open or re-run reads through `embedded:pull` first and holds what it read through
    /// `embedded:page`.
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
        let step = if request.reads() {
            let path = protocol::pull_function()?.into_udf_path();
            let args = SyncClient::serialize(args);
            self.unsubscribe(session);
            let subscriber = session.query_args(waiter, path, args)?;
            match request {
                PageRequest::Open { opens, .. } => {
                    self.asked.insert(subscriber.query(), opens.clone());
                }
                PageRequest::Rerun { page_id, .. } => {
                    self.rereads
                        .insert(subscriber.query(), self.page_key(page_id));
                }
                _ => {}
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
            Asked::Read
        } else {
            session.mutation(waiter, protocol::page_function()?, args)?;
            Asked::Hold {
                read: None,
                snapshot: None,
                seen: None,
                install: None,
            }
        };
        self.slot(
            front,
            Asking {
                replica,
                era: self.era,
                then,
                step,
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

    /// The deployment answered the page request on the wire `ahead` of the hold's traffic or as
    /// its request, the hold at commit time `at`.
    pub(crate) fn answered(
        &mut self,
        session: &mut Session,
        pulls: &mut PullLane,
        result: FunctionResult,
        at: Option<f64>,
        front: Option<u64>,
    ) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        let ahead = front.is_some();
        let Some(Asking {
            replica,
            era,
            mut then,
            step,
        }) = self.unslot(front)
        else {
            self.unkeep(front);
            session.ops.stale = session.ops.stale.saturating_add(1);
            return Ok(tick);
        };
        // An interactive open is watched and settled by the pass it owes.
        if ahead || !self.repinning.is_empty() {
            self.owed = true;
        }
        if let Some(install) = step.install() {
            pulls.feeds.decided(install);
        }
        // The other slot's answer moved the lane to another era since this request went: what it
        // answers holds nothing there (docs/spec/sync/pages.yaml, Order).
        if era != self.era && !matches!(then, Then::Remove { .. }) {
            self.unkeep(front);
            self.left(pulls, then, ahead);
            return Ok(tick);
        }
        let answers = match step {
            Asked::Read => {
                // A query answers as of the newest transition, which nothing has moved since.
                let snapshot = session.results_ts;
                let FunctionResult::Value(value) = result else {
                    self.unkeep(front);
                    return Err(function_result_error(storage::WIRE_ENDPOINT_PULL, &result));
                };
                let asking = Asking {
                    replica,
                    era,
                    then,
                    step: Asked::Read,
                };
                return self.register(session, pulls, asking, value, snapshot, front);
            }
            Asked::Hold {
                read,
                snapshot,
                seen,
                ..
            } => {
                // A re-run read each page as it stands now: an answer its watch gave from before
                // the re-run's commit (a pending page's split) is acted on only once the results
                // reach that commit, so no page is re-run twice for one split.
                if let Then::Rerun { page_id, .. } = &then {
                    self.fence(Arc::clone(page_id), session.base.max_observed_timestamp());
                }
                let snapshot = if read.is_none() { at } else { snapshot };
                let value = match result {
                    FunctionResult::Value(value) => value,
                    FunctionResult::ConvexError(error)
                        if read.is_some() || matches!(then, Then::Hold { .. }) =>
                    {
                        let Some(why) = Refused::held(&error) else {
                            return Err(function_result_error(
                                PAGE_ENDPOINT,
                                &FunctionResult::ConvexError(error),
                            ));
                        };
                        self.withheld(session, pulls, then, &why);
                        return Ok(tick);
                    }
                    result => return Err(function_result_error(PAGE_ENDPOINT, &result)),
                };
                if let Then::Hold { token } = &then {
                    self.named_by(session, pulls, token, &replica, value)?;
                    return Ok(tick);
                }
                let answered = match (read, &mut then) {
                    (Some(read), then) => Self::rerun_held(pulls, then, &replica, read, value)?,
                    (None, Then::Ack { acknowledged, .. }) => {
                        match PageAnswer::acknowledged(value)? {
                            Answered::Pages(count) => {
                                *acknowledged = count;
                                Answered::Pages(Vec::new())
                            }
                            Answered::Rebase(era) => Answered::Rebase(era),
                        }
                    }
                    (None, _) => PageAnswer::decode(value)?,
                };
                match answered {
                    Answered::Pages(answers) => {
                        let Some(answers) = self.held(pulls, &then, answers, snapshot, seen) else {
                            return Ok(tick);
                        };
                        answers
                    }
                    Answered::Rebase(era) => {
                        self.rebase(session, era);
                        Vec::new()
                    }
                }
            }
        };
        tick.merge(self.then(session, pulls, then, answers, ahead)?);
        Ok(tick)
    }

    /// docs/spec/fields/pins.yaml, Held
    fn rerun_held(
        pulls: &mut PullLane,
        then: &Then,
        replica: &ReplicaId,
        read: PageRead,
        value: Value,
    ) -> RemoteResult<Answered<Vec<PageAnswer>>> {
        Ok(match read.answers(value)? {
            Answered::Pages((answers, pinned)) => {
                if let Then::Rerun {
                    riding: Some(token),
                    ..
                } = then
                {
                    pulls.feeds.hold_answered(token, replica, pinned);
                }
                Answered::Pages(answers)
            }
            Answered::Rebase(era) => Answered::Rebase(era),
        })
    }

    /// Holds what the read answered (`read`) as of `snapshot`, in the slot `asking` went in, or
    /// takes up the era it answered instead, and opens beside
    /// the hold the snapshot of each field it discloses that the device holds nothing of
    /// (docs/spec/fields/feeds.yaml, Snapshot). An open's read lands at once (`land`); a re-run's
    /// pages land once the hold answers.
    fn register(
        &mut self,
        session: &mut Session,
        pulls: &mut PullLane,
        asking: Asking,
        read: Value,
        snapshot: Option<f64>,
        front: Option<u64>,
    ) -> RemoteResult<RemoteTick> {
        let read = PageRead::decode(read);
        if !matches!(&read, Ok(Answered::Pages(read)) if read.whole()) {
            self.unkeep(front);
        }
        let read = match read? {
            Answered::Pages(read) => read,
            Answered::Rebase(era) => {
                self.rebase(session, era);
                return self.then(session, pulls, asking.then, Vec::new(), front.is_some());
            }
        };
        self.hold_read(session, pulls, asking, read, snapshot, front)
    }

    fn hold_read(
        &mut self,
        session: &mut Session,
        pulls: &mut PullLane,
        asking: Asking,
        mut read: PageRead,
        snapshot: Option<f64>,
        front: Option<u64>,
    ) -> RemoteResult<RemoteTick> {
        let mut asking = asking;
        if let Then::Open { groups, .. } = &mut asking.then {
            *groups = read.groups()?;
        }
        // docs/spec/sync/pages.yaml, Staged
        if matches!(asking.then, Then::Open { .. }) {
            if !read.whole() {
                return Err(RemoteError::protocol(
                    "embedded:pull closed a group of an open read",
                ));
            }
            return self.land(session, pulls, asking, read, snapshot, front);
        }
        self.reads += 1;
        let merges = read.merges()?;
        let carried = read.opened();
        let pins = pulls
            .feeds
            .ahead(session, &merges, carried, snapshot, self.reads)?;
        let pins = match &mut asking.then {
            Then::Rerun {
                page_id,
                take: true,
                riding,
            } if !pins.is_empty() => {
                let token = value::Hex::encode(&session.entropy.read()[..16]);
                let values = pins.iter().map(Pin::value).collect();
                pulls.feeds.ride(session, &token, pins)?;
                if let Some(&query) = self.detected.get(page_id) {
                    let parking = merges
                        .iter()
                        .map(|merge| (merge.reference.clone(), query))
                        .collect();
                    pulls.feeds.park(&token, &parking);
                }
                *riding = Some(token);
                values
            }
            _ => Vec::new(),
        };
        let hold = read.hold(
            &session.config.runtime,
            asking.replica.as_str(),
            self.era,
            pins,
        )?;
        session.mutation(Self::waiter(front), protocol::page_function()?, hold)?;
        self.slot(
            front,
            Asking {
                step: Asked::Hold {
                    read: Some(read),
                    snapshot,
                    seen: Some(session.base.version().ts),
                    install: Some(self.reads),
                },
                ..asking
            },
        );
        Ok(RemoteTick::default())
    }

    /// Lands what an open's `read` answered as of `snapshot`, each page staged under the read's
    /// token until the hold sent beside it names its id, which the store keeps until then, and
    /// opens beside the hold the snapshot of each field it discloses that the device holds nothing
    /// of, staged once the pages' writes hold the disclosure (docs/spec/sync/pages.yaml, Staged).
    fn land(
        &mut self,
        session: &mut Session,
        pulls: &mut PullLane,
        asking: Asking,
        mut read: PageRead,
        snapshot: Option<f64>,
        front: Option<u64>,
    ) -> RemoteResult<RemoteTick> {
        let Asking {
            replica,
            era,
            then: Then::Open { opens, groups },
            ..
        } = asking
        else {
            return Err(RemoteError::protocol(
                "a read that lands at once is an open's",
            ));
        };
        let merges = read.merges()?;
        let carried = read.opened();
        let token = value::Hex::encode(&session.entropy.read()[..16]);
        let (answers, registration) = read.stage(&token)?;
        pulls.writes.stage_last(PendingRemoteWrite {
            pull_changes: 0,
            read_at: None,
            subscription: format!("{HOLD_KEY}{token}"),
            write: RemoteWrite::Hold(storage::RemoteHold {
                token: token.clone(),
                era,
                registration: registration.clone(),
            }),
            fields: None,
        });
        self.reads += 1;
        let pins = pulls
            .feeds
            .ahead(session, &merges, carried, snapshot, self.reads)?;
        let hold = PageRequest::Hold {
            registration,
            pins: pins.iter().map(Pin::value).collect(),
        }
        .args(&session.config.runtime, replica.as_str(), era)?;
        session.mutation(Self::waiter(front), protocol::page_function()?, hold)?;
        pulls.feeds.ride(session, &token, pins)?;
        self.slot(
            front,
            Asking {
                replica,
                era,
                then: Then::Hold {
                    token: token.clone(),
                },
                step: Asked::Hold {
                    read: None,
                    snapshot: None,
                    seen: None,
                    install: None,
                },
            },
        );
        let answers = answers
            .into_iter()
            .map(|answer| answer.at(snapshot))
            .collect();
        let owned = self.opened(opens, &groups, answers, front.is_some())?;
        let parking = self.kept(session, &owned, front);
        pulls.feeds.park(&token, &parking);
        let tick = self.apply(session, pulls, owned, None)?;
        pulls.feeds.decided(self.reads);
        Ok(tick)
    }

    /// A request answered from an era the lane has left: the entries an open named open again,
    /// ahead of the hold's traffic when it went there, and anything else it named left with the
    /// era.
    fn left(&mut self, pulls: &mut PullLane, then: Then, ahead: bool) {
        match &then {
            Then::Hold { token } => self.unhold(pulls, token, Vec::new()),
            Then::Rerun { riding, .. } => self.rode(pulls, riding.as_deref()),
            _ => {}
        }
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

    /// What a hold's `answers` leave to take up, its rows read at `snapshot` with the results at
    /// `seen`, or `None` when nothing is (docs/spec/queries/watches.yaml, Settled).
    fn held(
        &mut self,
        pulls: &mut PullLane,
        then: &Then,
        answers: Vec<PageAnswer>,
        snapshot: Option<f64>,
        seen: Option<Timestamp>,
    ) -> Option<Vec<PageAnswer>> {
        if seen.is_none_or(|seen| self.pushed <= Some(seen)) {
            return Some(
                answers
                    .into_iter()
                    .map(|answer| answer.at(snapshot))
                    .collect(),
            );
        }
        match then {
            // docs/spec/queries/watches.yaml, Behind
            Then::Rerun {
                page_id,
                take,
                riding,
            } => {
                if *take {
                    self.undetect(page_id);
                }
                let pieces = answers
                    .into_iter()
                    .filter(|answer| answer.page_id() != &**page_id)
                    .map(|answer| match answer {
                        PageAnswer::Rows { page_id, .. } => PageAnswer::Pending { page_id },
                        answer => answer,
                    })
                    .collect::<Vec<_>>();
                if self
                    .pages
                    .get(&**page_id)
                    .is_some_and(|page| !page.answered)
                {
                    self.backlog.push_front(Arc::clone(page_id));
                } else {
                    self.backlog.push_back(Arc::clone(page_id));
                }
                for piece in pieces.iter().rev() {
                    if matches!(piece, PageAnswer::Pending { .. }) {
                        self.backlog.push_front(self.page_key(piece.page_id()));
                    }
                }
                if !pieces.is_empty() {
                    return Some(pieces);
                }
                self.rode(pulls, riding.as_deref());
            }
            Then::Open { .. }
            | Then::Remove { .. }
            | Then::Close { .. }
            | Then::Ack { .. }
            | Then::Hold { .. } => {}
        }
        None
    }

    /// The pages an open's `answers` hold, each group's under its open: a group the hold refused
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
            // An entry a scope write took out while its open was on the wire holds nothing it
            // registered.
            if !self.standings.contains_key(&held.scope) {
                for answer in &group {
                    if !answer.page_id().is_empty() && !matches!(answer, PageAnswer::Closed { .. })
                    {
                        self.closing.insert(self.page_key(answer.page_id()));
                        self.owed = true;
                    }
                }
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

    /// docs/spec/fields/pins.yaml, Held
    fn rode(&mut self, pulls: &mut PullLane, riding: Option<&str>) {
        if let Some(token) = riding {
            self.unhold(pulls, token, Vec::new());
        }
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
            Then::Close { page_ids } => {
                let closed = answers
                    .iter()
                    .filter_map(|answer| match answer {
                        PageAnswer::Closed { page_id } => Some(page_id.as_str()),
                        _ => None,
                    })
                    .collect::<BTreeSet<_>>();
                if !page_ids.is_empty()
                    && !page_ids
                        .iter()
                        .any(|page_id| closed.contains(page_id.as_str()))
                {
                    return Err(RemoteError::protocol(
                        "embedded:page closed none of the pages it was asked to close",
                    ));
                }
                for page_id in &page_ids {
                    if closed.contains(page_id.as_str()) {
                        self.closed(session, pulls, page_id)?;
                    } else {
                        self.closing.insert(self.page_key(page_id));
                        self.owed = true;
                    }
                }
                Ok(RemoteTick::default())
            }
            Then::Open { opens, groups } => {
                let owned = self.opened(opens, &groups, answers, ahead)?;
                self.apply(session, pulls, owned, None)
            }
            Then::Hold { .. } => Ok(RemoteTick::default()),
            Then::Rerun {
                page_id,
                take,
                riding,
            } => {
                let tick = if answers
                    .iter()
                    .any(|answer| matches!(answer, PageAnswer::Withheld { .. }))
                {
                    self.discard(pulls, &page_id);
                    RemoteTick::default()
                } else {
                    self.rerun(session, pulls, &page_id, answers, take)?
                };
                self.rode(pulls, riding.as_deref());
                Ok(tick)
            }
            Then::Ack {
                pages,
                acknowledged,
            } => {
                let at = session.base.max_observed_timestamp();
                for (index, (page_id, taken)) in pages.into_iter().enumerate() {
                    if index < acknowledged {
                        self.fence(self.page_key(&page_id), at);
                        continue;
                    }
                    let mut owed = taken;
                    if let Some(later) = self.acks.remove(&page_id) {
                        owed.then(later);
                    }
                    self.acks.insert(page_id, owed);
                }
                Ok(RemoteTick::default())
            }
        }
    }

    /// A page the deployment released: it forgets the page at once, and its rows leave the store,
    /// unless another page holds them, once every scope entry holds a page (`settle`).
    fn closed(
        &mut self,
        session: &Session,
        pulls: &mut PullLane,
        page_id: &str,
    ) -> RemoteResult<()> {
        // A query that left the scope, even while no driver ran (a crash before its host's scope
        // write), takes its retained result with its last page: the result's rows would otherwise
        // stay held by a result nothing reads.
        if self.forget(page_id) {
            self.superseded.push(Self::key(page_id));
        }
        self.sweep(session, pulls)
    }

    /// Takes up a re-run's answers: the page re-run, and each piece its split left, positioned
    /// after it.
    fn rerun(
        &mut self,
        session: &mut Session,
        pulls: &mut PullLane,
        page_id: &str,
        answers: Vec<PageAnswer>,
        take: bool,
    ) -> RemoteResult<RemoteTick> {
        if !take {
            self.undetect(page_id);
        }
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
                return Err(RemoteError::protocol(
                    "embedded:page answered a page the replica does not hold",
                ));
            };
            // A piece a split registered for an entry a scope write took out while the re-run
            // was on the wire closes with the page it split from.
            if answer.page_id() != page_id && !self.standings.contains_key(&page.scope) {
                self.closing.insert(self.page_key(answer.page_id()));
                self.owed = true;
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
            for page_id in pages {
                self.forget(&page_id);
                self.superseding.push(Self::key(&page_id));
                self.superseded.push(Self::key(&page_id));
                self.closing.insert(page_id);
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

    /// The pages to release. A staged page held is released once its hold names its id; one let
    /// go of since, by that hold's answer (docs/spec/sync/pages.yaml, Staged).
    fn plan(&mut self) -> Vec<Arc<str>> {
        let mut closing = Vec::with_capacity(self.closing.len());
        for page_id in std::mem::take(&mut self.closing) {
            if !PageRead::staged(&page_id) {
                closing.push(page_id);
            } else if self.pages.contains_key(&page_id) {
                self.closing.insert(page_id);
            }
        }
        closing
    }

    /// Watches each page held since and stops watching each page no longer held; whether any
    /// changed. It costs the pages that came and went, never every page held.
    fn watched(&mut self, session: &mut Session) -> RemoteResult<bool> {
        let mut changed = false;
        for page_id in std::mem::take(&mut self.unheld) {
            self.reprinted.remove(&page_id);
            if let Some(watch) = self.watches.remove(&page_id) {
                session.base.unsubscribe(watch.subscriber_id);
                self.watching.remove(&watch.subscriber_id.query());
                self.untaken.remove(&page_id);
                self.parked.remove(&page_id);
                self.current.remove(&page_id);
                changed = true;
            }
        }
        if self.unwatched.is_empty() {
            return Ok(changed);
        }
        let replica = session.replica()?;
        if !self
            .frame
            .as_ref()
            .is_some_and(|frame| frame.holds(replica.as_str(), self.era))
        {
            self.frame = Some(Watch::frame(
                &session.config.runtime,
                replica.as_str(),
                self.era,
            )?);
        }
        let Some(frame) = &self.frame else {
            return Ok(changed);
        };
        while let Some(page_id) = self.unwatched.first() {
            let subscriber_id = session.base.subscribe_serialized(
                protocol::pull_function()?.into_udf_path(),
                frame.args(page_id),
            );
            let Some(page_id) = self.unwatched.pop_first() else {
                break;
            };
            self.watching
                .insert(subscriber_id.query(), Arc::clone(&page_id));
            self.watches.insert(
                page_id,
                PageWatch {
                    subscriber_id,
                    taken: None,
                    printed: None,
                },
            );
        }
        session.need()?;
        Ok(true)
    }

    /// The answers held pages' watches gave since this lane last took them up: a page to re-run
    /// when its watch split, and a rebase when the deployment left the era. A page's answer is
    /// returned with the stamp of the result it came from, whose value is moved into it and
    /// which counts as taken up once `took` records it. A page whose answer is refused is
    /// reported after the answers of the others are applied. It looks through the
    /// results newer than the last it looked through, and the answers not yet taken up, never
    /// every watch.
    fn watch_answers(&mut self, session: &mut Session) -> (Answers, Option<RemoteError>) {
        let results = session.base.latest_results();
        for query in results.since(self.seen) {
            if let Some(page_id) = self.watching.get(&query) {
                self.untaken.insert(Arc::clone(page_id));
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

    /// Records `at` as the fence of `page_id`'s next watch answer. A page parked behind the
    /// fence it had is looked at again against the new one.
    fn fence(&mut self, page_id: Arc<str>, at: Option<Timestamp>) {
        self.through = self.through.max(at);
        if let Some(Some(before)) = self.fences.insert(Arc::clone(&page_id), at) {
            if self.fenced.remove(&(before, Arc::clone(&page_id))) {
                self.untaken.insert(page_id);
            }
        }
    }

    /// The deployment answered a push it committed at `at`.
    pub(crate) fn pushed(&mut self, at: Option<Timestamp>) {
        self.pushed = self.pushed.max(at);
    }

    /// Whether the results reach the newest push the deployment answered. A page read from before
    /// it does not hold the writes that push settled on the device: it is taken up only once a
    /// transition reaches the push's commit, as a watch's answer is.
    pub(crate) fn reaches(&self, session: &Session) -> bool {
        self.pushed.is_none_or(|at| session.base.version().ts >= at)
    }

    /// Looks at `page_id`'s watch again: what it waited on has ended.
    fn unpark(&mut self, page_id: &str) {
        if let Some(page_id) = self.parked.take(page_id) {
            self.untaken.insert(page_id);
        }
    }

    /// Takes up the latest answer of `page_id`'s watch into `answers` or `rebase`. A watch whose
    /// answer is taken here joins `settled`; one with a result it cannot take up yet is parked.
    fn watch_answer(
        &mut self,
        session: &mut Session,
        page_id: &Arc<str>,
        answers: &mut Answers,
        rebase: &mut Option<i64>,
        settled: &mut Vec<SubscriberId>,
    ) -> RemoteResult<()> {
        let Some(watch) = self.watches.get_mut(page_id) else {
            return Ok(());
        };
        let results = session.base.latest_results();
        let Some(latest) = results
            .stamp(&watch.subscriber_id)
            .filter(|latest| Some(*latest) != watch.taken)
        else {
            return Ok(());
        };
        let owed = (page_id.to_string(), 0)..=(page_id.to_string(), u64::MAX);
        if self.acks.contains_key(&**page_id) || self.staged.range(owed).next().is_some() {
            self.parked.insert(page_id.to_owned());
            return Ok(());
        }
        let fence = self.fences.get(page_id).copied().flatten().max(self.pushed);
        if let Some(at) = fence.filter(|at| session.base.version().ts < *at) {
            self.fenced.insert((at, page_id.to_owned()));
            return Ok(());
        }
        self.fences.remove(page_id);
        match results.get(&watch.subscriber_id) {
            Some(FunctionResult::Value(_)) => {}
            Some(result) => return Err(function_result_error(storage::WIRE_ENDPOINT_PULL, result)),
            None => return Ok(()),
        }
        let Some(FunctionResult::Value(value)) = session.base.lift(watch.subscriber_id) else {
            return Ok(());
        };
        match Watch::decode(value)? {
            Watched::Rebase(era) => *rebase = Some(era),
            Watched::Split => self.backlog.push_back(page_id.to_owned()),
            Watched::Page(answer) => {
                if answer.page_id() != &**page_id {
                    return Err(RemoteError::protocol(
                        "embedded:pull watch answered another page",
                    ));
                }
                // A page the store refused is answered at the base its refused answer left it
                // at, changing nothing, until what it answers changes: only then is it read
                // whole again.
                if let Some(at) = self.refusing.get(page_id) {
                    if answer.base().is_some() && answer.base() == *at && !answer.owed() {
                        watch.taken = Some(latest);
                        settled.push(watch.subscriber_id);
                        return Ok(());
                    }
                    self.refusing.remove(page_id);
                }
                if let Some(held) = self.pages.get(page_id) {
                    // Rows answered against a base the store does not hold (a refused answer
                    // cleared the part, or the store closed before its ack went) could leave out
                    // a row the store holds newer: the page is read whole again.
                    if answer.base().is_some_and(|base| held.base != Some(base)) {
                        self.backlog.push_back(page_id.to_owned());
                        watch.taken = Some(latest);
                        settled.push(watch.subscriber_id);
                        return Ok(());
                    }
                    // docs/spec/sync/pages.yaml, Unchanged
                    if answer.stands() && !answer.owed() && held.fresh.is_none() {
                        watch.taken = Some(latest);
                        settled.push(watch.subscriber_id);
                        if self.current.insert(page_id.to_owned()) {
                            if let Some(at) = self.answered.get(page_id) {
                                self.answered_order.remove(&(*at, page_id.to_owned()));
                            }
                        }
                        self.stood(page_id, session.results_ts, None);
                        return Ok(());
                    }
                    let asked = if answer.stands() {
                        held.standing()
                    } else {
                        held.asked()
                    };
                    // A watch answers as of the newest transition, which nothing has moved
                    // since: the merge history read before staging may move it.
                    answers.0.push((answer.at(session.results_ts), asked));
                    answers.1.push((page_id.to_owned(), latest));
                    return Ok(());
                }
            }
        }
        watch.taken = Some(latest);
        settled.push(watch.subscriber_id);
        Ok(())
    }

    /// What each watch answer in `watched` changed of the members and the part the deployment
    /// answered it against: the rows it carried, with each one's member hash, the rows it
    /// dropped, and the digest of the part it carried whole. The deployment applies it to what it
    /// answered against, so it costs what changed, never the page. An answer that changed nothing
    /// the deployment holds is not told.
    fn taken(watched: &[(PageAnswer, HeldPage)]) -> Vec<(String, Taken)> {
        watched
            .iter()
            .filter_map(|(answer, _)| {
                let PageAnswer::Rows { page_id, page } = answer else {
                    return None;
                };
                let pull::PullMembers::Changed { removed } = &page.members else {
                    return None;
                };
                if !page.owed() {
                    return None;
                }
                let taken = Taken {
                    base: page.base,
                    result: match &page.result {
                        Some(pull::PullPart::Whole(result)) => result.hash.clone(),
                        _ => None,
                    },
                    changed: page
                        .changes
                        .iter()
                        .map(|change| {
                            (
                                (change.row.table.clone(), change.row.id.clone()),
                                change.hash.as_ref().unwrap_or(&change.plain_hash).clone(),
                            )
                        })
                        .collect(),
                    removed: removed
                        .iter()
                        .map(|row| (row.table.clone(), row.id.clone()))
                        .collect(),
                };
                Some((page_id.clone(), taken))
            })
            .collect()
    }

    /// Files what each page's answer changed under the write `apply` staged for it, which sends
    /// it once it lands.
    fn stage_acks(&mut self, taken: Vec<(String, Taken)>) {
        for (page_id, taken) in taken {
            let generation = self
                .pages
                .get(page_id.as_str())
                .and_then(|page| page.fresh.as_ref())
                .and_then(|fresh| fresh.generation);
            if let Some(generation) = generation {
                self.staged.insert((page_id, generation), taken);
            }
        }
    }

    /// The write staged as `generation` for `page_id` landed: what it took up is owed to the
    /// deployment, after what an earlier write it has not been told of yet took.
    fn told(&mut self, page_id: &str, generation: u64) {
        let Some(taken) = self.staged.remove(&(page_id.to_owned(), generation)) else {
            return;
        };
        match self.acks.get_mut(page_id) {
            Some(earlier) => earlier.then(taken),
            None => {
                self.acks.insert(page_id.to_owned(), taken);
            }
        }
    }

    /// Lets go of the rows owed to the deployment for `page_id`: the page was read whole again or
    /// is gone.
    fn untold(&mut self, page_id: &str) {
        self.unpark(page_id);
        self.acks.remove(page_id);
        self.staged
            .extract_if(
                (page_id.to_owned(), 0)..=(page_id.to_owned(), u64::MAX),
                |_, _| true,
            )
            .for_each(drop);
    }

    /// Records each watch result as taken up, by its page, and lets go of the value: the store
    /// holds what it answered, and only a new result is read again.
    fn took(&mut self, session: &mut Session, results: Vec<(Arc<str>, u64)>) {
        for (page_id, result) in results {
            if let Some(watch) = self.watches.get_mut(&page_id) {
                watch.taken = Some(result);
                if session.base.latest_results().stamp(&watch.subscriber_id) == Some(result) {
                    session.base.settle(watch.subscriber_id);
                }
                if self.current.insert(Arc::clone(&page_id)) {
                    if let Some(at) = self.answered.get(&page_id) {
                        self.answered_order.remove(&(*at, Arc::clone(&page_id)));
                    }
                }
            }
            self.untaken.remove(&page_id);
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
                } => {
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
                    // its watch answers anew when Convex runs it again, once what the run read
                    // changes or the deployment's functions do, as Convex reruns a query.
                    held.answer(Some(Self::nothing()));
                    Some((page_id, Self::empty(), true))
                }
                PageAnswer::Withheld { .. } => None,
                PageAnswer::Pending { page_id } => {
                    held.answer(None);
                    Some((page_id, Self::empty(), false))
                }
                PageAnswer::Closed { page_id } => {
                    if self.forget(&page_id) {
                        self.superseded.push(Self::key(&page_id));
                    }
                    None
                }
            };
            if let Some((page_id, page, kept)) = page {
                let scope = Arc::clone(&held.scope);
                self.hold(self.page_key(&page_id), held);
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
                page: match &page.members {
                    pull::PullMembers::Whole(members) => !members.is_empty(),
                    pull::PullMembers::Changed { .. } => true,
                }
                .then(|| Self::key(page_id)),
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
            base: 0,
            members: pull::PullMembers::Whole(Vec::new()),
            changes: Vec::new(),
            merge: Vec::new(),
            files: Vec::new(),
            result: None,
            read_at: None,
            seam: None,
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
        // A part another page's write lands, staged after this one, holds the base until it
        // lands: a store closed between the two holds no base for this page.
        if !own && held.fresh.as_ref().is_some_and(|fresh| !fresh.stands) {
            record.base = None;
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
            base: held.base,
            seam: held.seam.clone(),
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
