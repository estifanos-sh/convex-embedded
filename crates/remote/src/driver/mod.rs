//! The replication driver as a state machine (docs/spec/sync/driver.yaml): every wait
//! is a named state its input ends, and every call does bounded work and returns. A host hands it
//! [`Input`]s and performs the [`Effect`]s it answers with; the driver touches no socket, holds no
//! timer, and waits on nothing but the store (`Store`, `store.rs`).
//!
//! The waits, each with the input that ends it:
//! - `Deployment`: a round trip (a page request, a snapshot request, a push, an upload's
//!   reservation or binding, the identity read), held in the operation table by the wire id its
//!   answer carries. The sync client keeps every query and unanswered mutation across connections
//!   and sends them again on each new one, as Convex's client does, so such a wait always names a
//!   live request and ends on the `Frame` answering it.
//! - `Dialed` (`Link::Dialed`, `session.rs`): `Connected` or `Closed`.
//! - `Token` (`Link::Token`, `session.rs`, an identity call's token): `Token`.
//! - `Failed`: the link after a failure, an entry the store refused, a transfer walk that
//!   failed, an identity read that failed: the reconnect clock (`clock::Reconnect`) or
//!   `Network(true)`. Its failures start over once everything that failed has succeeded.
//! - `Unreachable` (`Down::Unreachable`, `session.rs`): `Network(true)`.
//!
//! The clocks are the driver's own arithmetic over the time each call hands it: the host wakes it
//! at [`RemoteDriver::wake`] and it fires what came due ([`RemoteDriver::due`]).

use std::collections::{BTreeSet, VecDeque};
use std::sync::Arc;

use storage::EmbeddedStore;

use crate::{
    ConvexArgs, Paused, RemoteError, RemoteExit, RemoteMutationCause, RemoteResult, RemoteTick,
    RemoteWork,
    config::RemoteConfig,
    store::Store,
    sync::{
        Answered as Response, FunctionResult, SessionRequestSeqNumber, SyncClient, UdfPath, Value,
    },
    upload::{RemoteUploadReply, RemoteUploadRequest},
};

mod backlog;
mod carried;
pub mod clock;
mod directory;
mod dispatch;
mod downloads;
mod feeds;
mod front;
mod held;
mod hosted;
mod keyrings;
mod ops;
pub mod outcome;
mod owed;
pub mod pages;
pub(crate) mod rows;
mod scope;
pub(crate) mod session;
mod settle;
mod subscription;
mod tails;
mod unlogged;
pub(crate) mod uploads;

use crate::sync::{Asked, Timestamp};
pub use carried::{CarriedAnswer, Carry};
use clock::{Cause, Close, Wake};
use directory::Directory;
pub use directory::{Card, Home};
use dispatch::PushLane;
use downloads::Downloads;
use hosted::Hosted;
pub use keyrings::{KeyringAnswer, KeyringAppend, KeyringRead, KeyringRefusal};
use ops::{Completion, Host, OpId, Retry, Waiter};
pub use ops::{Lent, Operations};
use owed::Owed;
use rows::RowsLane;
pub use session::AcceptedIdentity;
use session::{Received, Session};
use subscription::{PullLane, Written};
use unlogged::Unlogged;
use uploads::Uploads;

/// Settled rows one store job reads to release, so each job stays bounded; a turn runs as many
/// as the rows due through the answered time take (docs/spec/sync/pages.yaml, Applied).
const SETTLED_BATCH: usize = 256;

/// The pull subscription a client publishes: the query `fn(args)` the server re-runs to
/// authorize, scope, and pull initial state. The server, not the client, computes each read-set, so
/// the client publishes exact query descriptors rather than a client-computed range.
#[derive(Debug, Clone, PartialEq)]
pub struct RemoteSubscription {
    /// The `FunctionReference` path of the app query the server re-runs for this subscription.
    pub pull_fn: Box<str>,
    /// The query's args after validator-derived local ids have been translated to hosted ids.
    pub pull_args: Value,
    /// TS-authoritative retained-result cache key, stored verbatim by the pull apply.
    pub result_cache_key: Box<str>,
    /// Boxed, as `end` is: almost every subscription has neither, and each is held once per
    /// scope entry.
    pub cursor: Option<Box<RemoteCursor>>,
    /// Where the device pinned the query's page end, as `{ boundary }`: past the boundary row, or
    /// at the end of the range for a `null` one. The deployment's page ends there too. It is no
    /// part of the entry's key: a pin that moves re-opens the entry's pages in place.
    pub end: Option<Box<Value>>,
}

impl RemoteSubscription {
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn key(&self) -> String {
        value::Hex::encode(&remote_subscription_key(self))
    }

    /// Whether held pages can serve this query: an unpaginated query, or a page of any whole
    /// number of rows, which the deployment opens in pieces. A later page opens after the held
    /// page its cursor continues. Any other entry is refused.
    #[must_use]
    pub fn paged(&self) -> bool {
        let Value::Object(args) = &self.pull_args else {
            return true;
        };
        let Some(pagination) = args.get("paginationOpts") else {
            return true;
        };
        matches!(pagination, Value::Object(pagination)
            if matches!(pagination.get("numItems"), Some(Value::Float64(rows))
                if rows.fract() == 0.0 && *rows >= 1.0))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct RemoteCursor {
    pub path: String,
    pub boundary: Value,
}

/// A change to the hosted query subscriptions a host publishes: the subscriptions it took on and
/// those it let go since its last write. A new driver holds none, so its first write holds every
/// subscription.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RemoteScope {
    pub hold: Vec<Arc<RemoteSubscription>>,
    pub release: Vec<Arc<RemoteSubscription>>,
    /// docs/spec/sync/pages.yaml, Closed
    pub leave: Vec<Arc<RemoteSubscription>>,
}

/// A subscription's identity: the digest of its function, arguments and cursor, whose binary
/// encoding orders an object's fields by name.
fn remote_subscription_key(subscription: &RemoteSubscription) -> value::Digest {
    let mut hash = value::Hasher::new(value::Domain::SUBSCRIPTION_KEY);
    hash.bytes(subscription.pull_fn.as_bytes())
        .value(&subscription.pull_args);
    match &subscription.cursor {
        None => hash.fixed(&[0]),
        Some(cursor) => hash
            .fixed(&[1])
            .bytes(cursor.path.as_bytes())
            .value(&cursor.boundary),
    };
    hash.finish()
}

/// The parts of the driver the bench frees one at a time to count what each holds.
#[cfg(feature = "counters")]
#[derive(Debug, Clone, Copy)]
pub enum Part {
    Rows,
    Feeds,
    Client,
    Scope,
    Writes,
    Paged,
}

/// A host's call to the driver, answered by `Effect::Answer` under the call's id.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// Something happened locally (`local_progress`), or the host asks for progress: the driver
    /// brings its pages in line with the scope, and its uploads when local work may have queued
    /// one. Answered at once with what remains pending.
    Pull { local_progress: bool },
    /// docs/spec/sync/auth/switch.yaml, `InPlace`: answered by the identity the deployment
    /// accepts; an identity read of the provider it replaces answers that the read closed.
    Authenticate { provider: Option<u32> },
    /// A change to the scope.
    Scope(RemoteScope),
    /// Runs the deployment's action `path` once, as Convex's client does: it goes on the session's
    /// socket, now or on the connection being opened, and is never sent again. Answered by how it
    /// ended; refused `EMBEDDED_OFFLINE` while the session cannot reach the deployment.
    Action { path: String, args: ConvexArgs },
    /// Runs the deployment's mutation `path`, as Convex's client does: in request order, sent
    /// again on each new connection while unanswered, and answered once the session's queries
    /// read its commit. One numbered `request` by an earlier driver of the core's session goes
    /// again under it, which the deployment answers with that request's outcome when it ran it.
    /// One that a client may replay (`receipt`: its mutation id and that client) is kept as the
    /// client's receipt before it is sent. A driver that ends first
    /// answers it `Answered::Unanswered`, for the next to send again.
    Mutation {
        path: String,
        args: ConvexArgs,
        request: Option<SessionRequestSeqNumber>,
        receipt: Option<(String, String)>,
        /// docs/spec/sync/push.yaml, Forward
        forward: bool,
    },
    /// Adds the deployment's query `path` to the session's query set as the host's `query`: each
    /// result a transition moves reaches the host as `Effect::Results`. A query subscribed again
    /// replaces it.
    Subscribe {
        query: u64,
        path: String,
        args: ConvexArgs,
    },
    /// Takes the host's `query` out of the query set.
    Unsubscribe { query: u64 },
    /// Ends the driver: the socket goes, and every call after answers that it closed.
    Close,
}

/// What a call answers.
#[derive(Debug, Clone, PartialEq)]
pub enum Answered {
    Tick(RemoteTick),
    Identity(AcceptedIdentity),
    /// docs/spec/sync/replication.yaml, Thrown
    Failed(RemoteMutationCause),
    Action(ActionEnd),
    Mutation(ActionEnd),
    /// The driver ended before the deployment answered the mutation numbered `request`; `sent`
    /// whether a socket took it, so the deployment may have run it. Sent again under `request` on
    /// the core's session, it runs once.
    Unanswered {
        request: SessionRequestSeqNumber,
        sent: bool,
    },
    Done,
}

/// How an action or a mutation of the deployment's ended: the deployment answered it, or what it
/// was sent on went before an answer came, so the deployment may have run it (Convex's
/// "Connection lost while action was in flight").
#[derive(Debug, Clone, PartialEq)]
pub enum ActionEnd {
    Answered(FunctionResult),
    Lost,
}

/// What a host hands the driver: its calls, the completions of the effects it performed, each by
/// the id the effect named, and the events it observes.
#[derive(Debug, Clone, PartialEq)]
pub enum Input<'a> {
    Call {
        call: u64,
        command: Command,
    },
    Connected {
        socket: OpId,
        result: Result<(), String>,
    },
    /// One frame of `socket`, taken on the credit the last `Effect::Receive` granted.
    Frame {
        socket: OpId,
        text: &'a str,
    },
    /// `socket` closed: the driver asked, or the peer closed it.
    Closed {
        socket: OpId,
        reason: String,
        code: Option<u32>,
    },
    Token {
        op: OpId,
        result: Result<Option<String>, String>,
    },
    Uploaded {
        op: OpId,
        result: Result<RemoteUploadReply, String>,
    },
    /// A download's HTTP status, its body appended to the stage the effect named.
    Downloaded {
        op: OpId,
        result: Result<u32, String>,
    },
    /// The host's network went up or down.
    Network(bool),
}

/// What advances the driver: one of its host's inputs, or one of its clocks come due.
enum Event<'a> {
    Input(Input<'a>),
    Due(Cause),
    /// The core's directory listing changed (docs/spec/sync/peers.yaml, Members).
    Listed,
}

/// Whose client prints the lines of a deployment answer: the host's call that asked for it, the
/// host's queries it answers, the author of a record a batch ran (the worker the store names, or
/// the mutation the core ran), or the watches answering into the retained result a held page
/// files under (docs/spec/sync/hosted.yaml, Logs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route {
    Call(u64),
    Queries(Vec<u64>),
    Record {
        mutation: String,
        worker: Option<String>,
    },
    Page(String),
}

/// What the driver asks of its host, in order.
#[derive(Debug)]
pub enum Effect {
    Connect {
        socket: OpId,
        url: String,
        header: String,
    },
    Send {
        socket: OpId,
        frame: String,
    },
    /// Credit for one frame of `socket`: the host hands over the next frame only then.
    Receive {
        socket: OpId,
    },
    Close {
        socket: OpId,
    },
    Auth {
        op: OpId,
        /// The provider the session is bound to: the token is its, or none.
        provider: u32,
        force_refresh: bool,
    },
    Upload {
        op: OpId,
        request: RemoteUploadRequest,
    },
    /// Read `url`, appending its body under `op` in appends of any size; `chunk` is the store's
    /// unit, the buffer that fills without a copy.
    Download {
        op: OpId,
        url: String,
        chunk: u32,
    },
    /// Abandon the download `op`: its socket went, the session's partition moved, or the driver
    /// closed. The host still answers `Input::Downloaded`, which drops its stage. An upload is
    /// never cancelled: its answer settles what the store holds.
    Cancel {
        op: OpId,
    },
    /// docs/spec/sync/auth/switch.yaml, Refused
    Refused,
    /// What a turn did that its host observes.
    Tick(RemoteTick),
    /// The latest result of each of the host's queries one transition moved, together: Convex's
    /// consistent view of its query set.
    Results(Vec<(u64, Arc<FunctionResult>)>),
    Answer {
        call: u64,
        answer: Result<Answered, RemoteError>,
    },
    /// docs/spec/sync/hosted.yaml, Logs
    Log {
        route: Route,
        logged: crate::sync::Logged,
    },
    /// The driver ended, closed (`Ok`) or by the error it ended with; every call after it answers
    /// so.
    Ended(Result<(), RemoteExit>),
}

/// The driver's life (docs/spec/sync/driver.yaml, Post; docs/spec/sync/auth/switch.yaml, Ends):
/// the session's link is `Ended` in every state but `Live`.
enum Run {
    Live,
    /// The host closed the driver: its close calls answer once no POST is unanswered, and each
    /// answer that comes settles as its upload's receipt.
    Fenced {
        calls: Vec<u64>,
    },
    /// Closed (`Ok`) or ended by the error every later call answers.
    Ended(Result<(), RemoteExit>),
}

/// An answer the identity read holds back until it accepts the session's identity.
type Parked = (Waiter, FunctionResult, Option<Timestamp>);

/// docs/spec/sync/auth/switch.yaml, Paused; docs/spec/sync/replication.yaml, Unaccepted
enum Identity {
    /// The identity read has not yet accepted the session's identity: push, seed and upload
    /// answers wait in `held` for it.
    Paused {
        held: Vec<Parked>,
    },
    /// Its last answer was no accept: no push goes, and none of their answers waits, through
    /// every pause until a read accepts.
    Unaccepted {
        held: Vec<Parked>,
    },
    Accepted,
}

/// docs/spec/sync/reset.md, Begin
/// docs/spec/sync/driver.yaml, Reset
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reset {
    /// The identity read's last answer did not say `resetting`.
    Clear,
    /// It last answered `resetting`.
    Answered,
    /// The deployment refused the `reset` this session sent, which nothing it wrote can answer: it
    /// is sent again on the read's next answer, whatever it says, or on the next connect, whichever
    /// comes first. The read's last answer did not say `resetting`.
    Refused,
    /// `Refused`, where the read's last answer said `resetting`.
    Contested,
}

impl Reset {
    const fn sent(self) -> Self {
        match self {
            Self::Clear | Self::Refused => Self::Clear,
            Self::Answered | Self::Contested => Self::Answered,
        }
    }

    const fn refused(self) -> Self {
        match self {
            Self::Clear | Self::Refused => Self::Refused,
            Self::Answered | Self::Contested => Self::Contested,
        }
    }

    const fn owed(self) -> bool {
        matches!(self, Self::Refused | Self::Contested)
    }
}

/// docs/spec/sync/push.yaml, Serial; docs/spec/sync/pages.yaml, Untaken
#[derive(Clone, Copy, PartialEq, Eq)]
enum Replay {
    /// The store's page attempts wait to be resolved, nothing replaying until they are.
    Unchecked,
    /// As `Unchecked`, while a lost page write fenced replay before.
    UncheckedFenced,
    /// A page write lost to a crash fenced replay: until the scope is written and every held
    /// query's page has landed again.
    Fenced,
    Open,
}

impl Replay {
    const fn fenced(self) -> bool {
        matches!(self, Self::UncheckedFenced | Self::Fenced)
    }

    /// The state once a page write's outcome is unknown: its attempts wait to be resolved.
    const fn unchecked(self) -> Self {
        match self {
            Self::Unchecked | Self::Open => Self::Unchecked,
            Self::UncheckedFenced | Self::Fenced => Self::UncheckedFenced,
        }
    }

    /// The state once the fence a lost page write set is lifted.
    const fn lifted(self) -> Self {
        match self {
            Self::Unchecked | Self::UncheckedFenced => Self::Unchecked,
            Self::Fenced | Self::Open => Self::Open,
        }
    }
}

/// A host's ask of the rows lane: a scope write, or a pull's reconcile behind the writes made
/// before it.
enum Scoped {
    Write(RemoteScope),
    Reconcile,
}

#[cfg(feature = "counters")]
#[derive(Clone, Copy)]
enum Fault {
    Refused,
    Panicked,
}

/// docs/spec/sync/pages.yaml, Held: whether rows applied settlements wrote may still wait to
/// leave the device.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Settled {
    /// Set by every settlement, and from the start, since a store reopened may hold some.
    Kept,
    Released,
}

pub struct RemoteDriver {
    session: Session,
    pushes: PushLane,
    pulls: PullLane,
    rows: RowsLane,
    uploads: Uploads,
    downloads: Downloads,
    hosted: Hosted,
    owed: Owed,
    unlogged: Unlogged,
    directory: Directory,
    keyrings: keyrings::Keyrings,
    carries: carried::Carries,
    /// What the host asked of the rows lane, in the order it asked, waiting for the lane to
    /// finish its pass.
    scopes: VecDeque<Scoped>,
    /// The pull calls this input answers once its turn is done.
    pulled: Vec<u64>,
    /// The socket holding the credit the last `Effect::Receive` granted, until a frame takes it.
    credit: Option<OpId>,
    /// Where the identity reads stand with the reconnect clock.
    attach: Retry,
    /// The `pending` the observer was last shown, so a turn that changes only it is still seen.
    last_observed_pending: Option<RemoteWork>,
    replay: Replay,
    identity: Identity,
    /// The host's call the session's identity reads answer.
    reader: u64,
    reset: Reset,
    settled: Settled,
    run: Run,
    #[cfg(feature = "counters")]
    fault: Option<Fault>,
}

impl RemoteDriver {
    /// Opens a driver on the core's one session, authenticating under its provider for the
    /// host's call `reader` (docs/spec/sync/auth/switch.yaml, `InPlace`); refused when the store
    /// cannot answer.
    pub fn open(
        config: RemoteConfig,
        store: Arc<EmbeddedStore>,
        entropy: value::Entropy,
        now: value::Time,
        operations: Operations,
        reader: u64,
    ) -> RemoteResult<Self> {
        let provider = config.provider;
        let mut driver = Self {
            session: Session::new(config, Store::new(store), entropy, now, operations)?,
            pushes: PushLane::default(),
            pulls: PullLane::default(),
            rows: RowsLane::default(),
            uploads: Uploads::default(),
            downloads: Downloads::default(),
            hosted: Hosted::default(),
            owed: Owed::default(),
            unlogged: Unlogged::default(),
            directory: Directory::default(),
            keyrings: keyrings::Keyrings::default(),
            carries: carried::Carries::default(),
            scopes: VecDeque::new(),
            pulled: Vec::new(),
            credit: None,
            attach: Retry::Clear,
            last_observed_pending: None,
            replay: Replay::Unchecked,
            identity: Identity::Paused { held: Vec::new() },
            reader,
            reset: Reset::Clear,
            settled: Settled::Kept,
            run: Run::Live,
            #[cfg(feature = "counters")]
            fault: None,
        };
        driver.authenticate(reader, provider)?;
        Ok(driver)
    }

    /// docs/spec/sync/peers.yaml, Members: what the device's directory row says, none while its
    /// endpoint is closed or its key unheld.
    pub fn list(&mut self, now: value::Time, listing: Option<&Card>) {
        if self.directory.list(listing) {
            self.event(now, Event::Listed);
        }
    }

    /// docs/spec/sync/peers.yaml, Homes: each held room's ask of its co-members' home relays.
    pub fn home(&mut self, now: value::Time, asked: &[Home]) {
        if self.directory.home(asked) {
            self.event(now, Event::Listed);
        }
    }

    /// docs/spec/sync/peers.yaml, Released: the held records placement filed, each pending until
    /// its author's push is decided.
    pub fn placed(&mut self, now: value::Time, held: Vec<storage::PlacedHeld>) {
        if !held.is_empty() {
            self.pushes.place(held);
            self.event(now, Event::Listed);
        }
    }

    /// docs/spec/sync/peers.yaml, Ranked: the room records their rooms decided at their held
    /// fields' cells, each leaving the held state as its landing or its taking back says.
    pub fn left(&mut self, now: value::Time, left: Vec<storage::LeftHeld>) {
        if !left.is_empty() {
            self.pushes.leave(left);
            self.event(now, Event::Listed);
        }
    }

    /// docs/spec/fields/log.yaml, Followed: a member's frame placed into a field this device does
    /// not follow waits on its landing, which only the driver's turn starts.
    pub fn wanted(&mut self, now: value::Time) {
        self.event(now, Event::Listed);
    }

    /// docs/spec/sync/peers.yaml, Return: no record of this device's at or past `below` is pushed
    /// while an open session holds it back, and one below `asked`, which it heard a carrier's push
    /// admit, goes by its counter and seed (docs/spec/mutations/admission.yaml, Asked).
    pub fn share(&mut self, now: value::Time, below: Option<u64>, asked: Option<u64>) {
        if self.pushes.shared != below || self.pushes.asked != asked {
            self.pushes.shared = below;
            self.pushes.asked = asked;
            self.event(now, Event::Listed);
        }
    }

    /// Whether a directory answer moved the book's members since this was last asked.
    pub fn listed(&mut self) -> bool {
        self.directory.moved()
    }

    /// docs/spec/sync/keys.yaml, Held: the keyring reads the core wants held, and the appends it
    /// signed since, by keys `reloaded` when they were loaded afresh since they last asked.
    pub fn keyrings(
        &mut self,
        now: value::Time,
        reads: std::collections::BTreeMap<String, KeyringRead>,
        appends: Vec<KeyringAppend>,
        reloaded: bool,
    ) {
        if self.keyrings.want(reads, appends, reloaded) {
            self.event(now, Event::Listed);
        }
    }

    /// Every keyring answer since the core last took them.
    pub fn keyring_answers(&mut self) -> Vec<KeyringAnswer> {
        self.keyrings.answers()
    }

    /// docs/spec/mutations/admission.yaml, Carried: other replicas' records the core's session
    /// released to push since it last handed some.
    pub fn carry(&mut self, now: value::Time, records: Vec<Carry>) {
        if self.carries.carry(records) {
            self.event(now, Event::Listed);
        }
    }

    /// docs/spec/sync/pages.yaml, Echo: rows of other members a link's verdict named the hosted
    /// ids of, `(table, minted)`, which the pull lane asks the deployment in its next resolve.
    pub fn resolve(&mut self, now: value::Time, inserts: Vec<(String, String)>) {
        if self.pulls.peered(inserts) {
            self.event(now, Event::Listed);
        }
    }

    /// The resolves the pull lane sent and the rows they named (docs/spec/sync/pages.yaml, Echo).
    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn resolves(&self) -> (u64, u64) {
        self.pulls.resolves()
    }

    /// Every carried record's answer since the core last took them.
    pub fn carried(&mut self) -> Vec<CarriedAnswer> {
        self.carries.answers()
    }

    /// The effects the inputs so far asked for, in order.
    pub fn effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.session.effects)
    }

    /// As a page write a lost commit left unapplied is read again.
    #[cfg(feature = "counters")]
    pub fn discard(&mut self, page_id: &str) -> RemoteResult<()> {
        self.rows
            .discard(&mut self.session, &mut self.pulls, page_id)
    }

    /// The driver's next identity adoption fails as a commit the store withdrew does.
    #[cfg(feature = "counters")]
    pub fn refuse_write(&self) {
        self.session.store.refuse();
    }

    /// docs/spec/storage/close.md, Settled
    #[cfg(feature = "counters")]
    pub const fn refuse_close(&mut self) {
        self.fault = Some(Fault::Refused);
    }

    /// docs/spec/storage/close.md, Settled
    #[cfg(feature = "counters")]
    pub const fn panic_close(&mut self) {
        self.fault = Some(Fault::Panicked);
    }

    #[cfg(feature = "counters")]
    #[expect(
        clippy::panic,
        clippy::panic_in_result_fn,
        reason = "docs/spec/storage/close.md, Settled"
    )]
    fn fault(&mut self) -> RemoteResult<()> {
        match self.fault.take() {
            None => Ok(()),
            Some(Fault::Refused) => Err(storage::StorageError::withdrawn().into()),
            Some(Fault::Panicked) => panic!("a close step panicked"),
        }
    }

    /// Held records the driver's mints read to size their calls.
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn walked(&self) -> u64 {
        self.pushes.walked()
    }

    /// Chunk answers held back for a copy's rows, and those still held back
    /// (docs/spec/sync/reclaim.yaml, Wait).
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn deferred(&self) -> (u64, usize) {
        self.pushes.deferred()
    }

    /// The reads the held fields hold open.
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn reads(&self) -> usize {
        self.pushes.reads()
    }

    /// The transitions the held fields took up.
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn transitions(&self) -> u64 {
        self.pushes.transitions()
    }

    /// The held fields' pairs the page answers named.
    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn paged(&self) -> u64 {
        self.pulls.paged.taken
    }

    /// Operations outstanding in the driver's table.
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn outstanding(&self) -> usize {
        self.session.ops.len()
    }

    /// The in-flight lookups the session's client has made, which the scale gates count.
    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn looks(&self) -> u64 {
        self.session.base.looks()
    }

    #[cfg(feature = "counters")]
    #[must_use]
    pub fn stall(&self) -> String {
        let store = &self.session.store;
        let unlanded = store.read(|store| Ok(store.fields().stall()?));
        let head = store.read(|store| {
            let Some(front) = store.remote().envelope().after(None)? else {
                return Ok("none".to_owned());
            };
            let landing = store.fields().landing(&front.push)?;
            Ok(format!(
                "{} counter={} rows={} landing={landing}",
                front.push.mutation_id,
                front.push.counter,
                front.push.fields.len()
            ))
        });
        let shown =
            |read: RemoteResult<String>| read.unwrap_or_else(|error| format!("unread: {error}"));
        [
            format!("head: {}", shown(head)),
            format!("push: {}", self.pushes.stall()),
            format!("feeds: {}", self.pulls.feeds.stall()),
            format!("rows: {}", self.rows.stall(&self.session)),
            format!(
                "unlanded: {}",
                shown(unlanded.map(|fields| fields.join("; ")))
            ),
            format!(
                "lanes: operations={} scopes={} fenced={} authenticating={} attempts={} letGo={} sown={}",
                self.session.ops.len(),
                self.scopes.len(),
                self.replay.fenced(),
                self.authenticating(),
                !matches!(self.replay, Replay::Unchecked | Replay::UncheckedFenced),
                store.read(|store| Ok(store.fields().let_go())).unwrap_or(0),
                store.read(|store| Ok(store.fields().sown())).unwrap_or(0)
            ),
        ]
        .join(" | ")
    }

    /// Returns the core's table after this driver's waits have ended.
    #[must_use]
    pub fn retire(self) -> Operations {
        let mut operations = self.session.ops;
        operations.retire();
        operations
    }

    /// docs/spec/sync/peers.yaml, Ranked: the room units each answer landed since this was last
    /// asked carried, in the order they landed.
    pub fn rooms(&mut self) -> Vec<Vec<u8>> {
        self.rows.rooms()
    }

    /// docs/spec/sync/pages.yaml, `CatchUp`
    #[must_use]
    pub fn awake(&self, key: &str) -> bool {
        self.rows.awake(key)
    }

    /// docs/spec/queries/pagination.yaml, Sent
    #[must_use]
    pub fn sent(&self, subscription: &RemoteSubscription) -> bool {
        self.rows.sent(subscription)
    }

    /// Whether the driver has granted `socket` a frame that no frame has taken yet.
    #[must_use]
    pub fn credit(&self, socket: u32) -> bool {
        self.credit == Some(socket)
    }

    /// The core's table, which a host's transfer reads its upload's content and its download's
    /// stage from by the operation it performs.
    #[must_use]
    pub const fn operations(&self) -> &Operations {
        &self.session.ops
    }

    /// The core's table, for the transfers the host asks for beside the driver's own.
    pub const fn operations_mut(&mut self) -> &mut Operations {
        &mut self.session.ops
    }

    #[must_use]
    pub fn holds(&self, socket: u32) -> bool {
        matches!(
            self.session.link,
            session::Link::Dialed { socket: held } | session::Link::Open { socket: held, .. }
                if held == socket
        )
    }

    /// Whether the session's socket is open: Convex's `isWebSocketConnected`.
    #[must_use]
    pub const fn connected(&self) -> bool {
        self.session.open()
    }

    /// The session's failed attempts since the deployment last answered it.
    #[must_use]
    pub const fn drops(&self) -> u32 {
        self.session.drops()
    }

    /// Why the session's last connection ended: Convex's `lastCloseReason`.
    #[must_use]
    pub fn last_close_reason(&self) -> &str {
        &self.session.last_close_reason
    }

    /// The application's mutations in flight as Convex counts them, the protocol's own requests
    /// and the push batches, whose writes the store counts, never among them; its actions in
    /// flight; and the wall instant the oldest was requested at.
    #[must_use]
    pub fn inflight(&self) -> (usize, usize, Option<f64>) {
        let base = &self.session.base;
        (base.inflight(), base.actions(), base.oldest())
    }

    /// Frees `part`, which the bench counts the bytes of.
    #[cfg(feature = "counters")]
    pub fn shed(&mut self, part: Part) {
        match part {
            Part::Rows => self.rows = RowsLane::default(),
            Part::Feeds => self.pulls.feeds = feeds::Feeds::default(),
            Part::Client => self.session.base = crate::sync::SyncClient::new(),
            Part::Scope => self.pulls.scope = scope::Scope::default(),
            Part::Writes => self.pulls.writes = subscription::WriteQueue::default(),
            Part::Paged => self.pulls.paged = held::Paged::default(),
        }
    }

    /// The core's stale-completion count, carried across drivers as operation ids are.
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn stale(&self) -> usize {
        self.session.ops.stale
    }

    /// Whether the driver has ended.
    #[must_use]
    pub const fn ended(&self) -> bool {
        !self.live()
    }

    const fn live(&self) -> bool {
        matches!(self.run, Run::Live)
    }

    /// docs/spec/sync/auth/switch.yaml, Paused
    const fn authenticating(&self) -> bool {
        !matches!(self.identity, Identity::Accepted)
    }

    /// The earliest instant one of the driver's clocks comes due at: its reconnect backoff, or the
    /// silence of the socket it waits on.
    #[must_use]
    pub fn wake(&self) -> Option<Wake> {
        if !self.live() {
            return None;
        }
        let reconnect = self.session.ops.reconnect.at().map(|at| Wake {
            at,
            cause: Cause::Reconnect,
        });
        let silence = self.session.silence.at().map(|at| Wake {
            at,
            cause: Cause::Silence,
        });
        Wake::min(reconnect, silence)
    }

    /// Fires the clocks come due by `now`, each a turn of its own.
    pub fn due(&mut self, now: value::Time) {
        if !self.live() {
            return;
        }
        if self.session.silence.due(now).is_some() {
            self.event(now, Event::Due(Cause::Silence));
        }
        if self.live() && self.session.ops.reconnect.due(now) {
            self.event(now, Event::Due(Cause::Reconnect));
        }
    }

    /// Whether a frame of the socket the driver waits on waits in its host's queue, which holds the
    /// silence clock: a frame kept back for credit is never silence.
    pub fn queued(&mut self, now: value::Time, waiting: bool) {
        self.session.silence.queued(waiting, now);
    }

    /// Takes one input, does the turn it calls for, and appends the effects it asks for. A
    /// failure no turn outlives ends the driver.
    pub fn input(&mut self, now: value::Time, input: Input<'_>) {
        self.event(now, Event::Input(input));
    }

    fn event(&mut self, now: value::Time, event: Event<'_>) {
        self.session.clock = now;
        if !self.live() {
            let Event::Input(input) = event else {
                return;
            };
            match (input, &mut self.run) {
                (
                    Input::Call {
                        call,
                        command: Command::Close,
                    },
                    Run::Fenced { calls },
                ) => calls.push(call),
                // docs/spec/storage/close.md, Settled: a second close answers as the first.
                (
                    Input::Call {
                        call,
                        command: Command::Close,
                    },
                    Run::Ended(Ok(())),
                ) => self.answer(call, Ok(Answered::Done)),
                (Input::Uploaded { op, result }, _) => {
                    if let Ok(Some(Host::Post(posted))) =
                        self.session.ops.complete(op, Completion::Upload)
                    {
                        // An ended driver has no turn to fail: a store that cannot keep the
                        // receipt has ended too.
                        #[expect(
                            clippy::unused_result_ok,
                            reason = "an ended driver has no turn to fail: a store that cannot \
                                keep the receipt has ended too"
                        )]
                        self.session
                            .store
                            .settle(&posted, result, false, now.now_ms())
                            .ok();
                    }
                    self.closed();
                }
                (Input::Call { call, .. }, run) => {
                    let error = match run {
                        Run::Ended(Err(exit)) => RemoteError::Exited(exit.clone()),
                        Run::Live | Run::Fenced { .. } | Run::Ended(Ok(())) => RemoteError::Closed,
                    };
                    self.session.effects.push(Effect::Answer {
                        call,
                        answer: Err(error),
                    });
                }
                (Input::Network(up), _) => self.session.ops.network(up),
                _ => self.session.ops.stale = self.session.ops.stale.saturating_add(1),
            }
            return;
        }
        let store_jobs_before = self.session.store.jobs();
        let linked = self.session.linked();
        let mut tick = RemoteTick::default();
        let turned = self.take(event, &mut tick).and_then(|()| {
            if self.live() {
                self.turn(&mut tick)
            } else {
                Ok(())
            }
        });
        if linked && !self.session.linked() {
            self.downloads.abandon(&mut self.session);
        }
        match turned {
            Ok(()) if !self.live() => {}
            Ok(()) => {
                tick.merge(self.pushes.carried());
                self.session.record_store_jobs(&mut tick, store_jobs_before);
                self.observe(tick);
                self.land();
                self.waits();
                self.answer_pulls();
            }
            Err(error) => {
                // What the turn settled before it failed is in the store: the host sees it
                // before the end.
                tick.merge(self.pushes.carried());
                self.session.record_store_jobs(&mut tick, store_jobs_before);
                self.observe(tick);
                // docs/spec/sync/auth/switch.yaml, Ends
                let ended = if self.session.store.moved() {
                    Ok(())
                } else {
                    Err(RemoteExit::from(&error))
                };
                self.finish(ended);
            }
        }
    }

    /// The driver ended by a panic its host caught: what it held is let go, and every call
    /// answers the panic.
    /// docs/spec/storage/close.md, Settled
    pub fn panicked(&mut self, exit: RemoteExit) {
        match self.run {
            Run::Live | Run::Fenced { .. } => self.finish(Err(exit)),
            Run::Ended(_) => {}
        }
    }

    /// A clock's instant came: the reconnect clock ends every wait on it, the silence clock closes
    /// the socket the session waited on; a scheduled job is the core's to run.
    fn fire(&mut self, cause: Cause, tick: &mut RemoteTick) -> RemoteResult<()> {
        match cause {
            Cause::Silence => {
                if self.session.silent() {
                    tick.connected = Some(false);
                }
            }
            Cause::Reconnect => {
                self.session.retry()?;
                self.retry();
            }
            Cause::Scheduled => {}
        }
        Ok(())
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one arm an input or event, as the host sends them"
    )]
    fn take(&mut self, event: Event<'_>, tick: &mut RemoteTick) -> RemoteResult<()> {
        let input = match event {
            Event::Input(input) => input,
            Event::Due(cause) => return self.fire(cause, tick),
            Event::Listed => return Ok(()),
        };
        match input {
            Input::Call { call, command } => self.call(call, command, tick)?,
            Input::Connected { socket, result } => {
                if !self.session.ops.socket(socket)? {
                    return Ok(());
                }
                self.opened(socket, result, tick)?;
            }
            Input::Frame { socket, text } => {
                if !self.session.ops.socket(socket)? {
                    return Ok(());
                }
                if self.credit == Some(socket) {
                    self.credit = None;
                }
                match self.received(socket, text, tick)? {
                    Received::Answered(answered) => self.route(answered, tick)?,
                    Received::Transition => {
                        if let Some(refused) = self.session.contract_refused() {
                            return Err(refused);
                        }
                        self.ready(tick)?;
                        if self.live() {
                            self.hosted.transitioned(&mut self.session);
                        }
                    }
                    Received::Refused => self.refreshed()?,
                    Received::Nothing => {}
                }
                // A refusal of a reset while no identity read is outstanding means the stamp moved
                // since the last answer said no reset runs: a reset begun since, or this refusal
                // sent apart from and after that answer, as Convex sends a failed mutation's
                // answer (`crates/sync/src/worker.rs`, its `select_biased!`). The read tells them
                // apart, and its answer holds or sends the round trips held meanwhile.
                if self.session.base.resetting() && self.live() && !self.session.ops.reading() {
                    self.session.stamp()?;
                }
            }
            Input::Closed {
                socket,
                reason,
                code,
            } => {
                if !self.session.ops.socket(socket)? {
                    return Ok(());
                }
                if self.session.closed(socket, reason, code) {
                    tick.connected = Some(false);
                }
            }
            Input::Token { op, result } => {
                match self.session.ops.complete(op, Completion::Token)? {
                    Some(Host::Link) => self.session.token(op, result)?,
                    Some(Host::Identity { call }) => match result {
                        Ok(token) => self.session.identity_token(call, token)?,
                        Err(error) => {
                            self.attach = Retry::Backoff;
                            self.answer(
                                call,
                                Err(RemoteError::Auth(format!(
                                    "auth.fetchToken failed: {error}"
                                ))),
                            );
                        }
                    },
                    Some(
                        Host::Socket
                        | Host::Post(_)
                        | Host::Fetch { .. }
                        | Host::Lent(_)
                        | Host::Admission { .. },
                    )
                    | None => {}
                }
            }
            Input::Uploaded { op, result } => {
                if let Some(Host::Post(posted)) =
                    self.session.ops.complete(op, Completion::Upload)?
                {
                    let accepted = !self.authenticating();
                    tick.merge(self.uploads.uploaded(
                        &mut self.session,
                        op,
                        &posted,
                        result,
                        accepted,
                    )?);
                }
            }
            Input::Downloaded { op, result } => {
                if self
                    .session
                    .ops
                    .complete(op, Completion::Download)?
                    .is_some_and(|host| matches!(host, Host::Fetch { .. }))
                {
                    tick.merge(self.downloads.downloaded(&mut self.session, op, &result)?);
                }
            }
            Input::Network(up) => self.reach(up, tick)?,
        }
        Ok(())
    }

    /// The host's network went up, which ends every wait on the reconnect clock at once, or down.
    fn reach(&mut self, up: bool, tick: &mut RemoteTick) -> RemoteResult<()> {
        let open = self.session.open();
        self.session.network(up)?;
        if up {
            self.retry();
        } else if open {
            tick.connected = Some(false);
        }
        Ok(())
    }

    /// The actions a session that is down cannot run: each fails as the link did. Its identity
    /// read waits on, as a query of Convex's client does across a reconnect: the next socket
    /// subscribes it again, and a token it waits for still answers it.
    fn unreachable(&mut self) {
        if !matches!(
            self.session.link,
            session::Link::Down(session::Down::Failed | session::Down::Unreachable)
        ) {
            return;
        }
        let reason = self.session.last_close_reason.clone();
        let offline = || {
            RemoteError::Offline(format!(
                "The deployment is not reachable, so the action cannot run: {reason}"
            ))
        };
        let ends = self.abandon_actions(&offline);
        self.session.effects.extend(ends);
    }

    /// Ends every action unanswered, as the socket goes: one sent on it is lost, since the
    /// deployment may be running it, and one never sent ends with `unsent`.
    fn abandon_actions(&mut self, unsent: &dyn Fn() -> RemoteError) -> Vec<Effect> {
        let mut ends = Vec::new();
        for (request, sent) in self.session.base.abandon() {
            let Some(Waiter::Action { call }) = self.session.ops.answered(request) else {
                continue;
            };
            let answer = if sent {
                Ok(Answered::Action(ActionEnd::Lost))
            } else {
                Err(unsent())
            };
            ends.push(Effect::Answer { call, answer });
        }
        ends
    }

    fn opened(
        &mut self,
        socket: u32,
        result: Result<(), String>,
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        let offline = !self.session.ops.reconnect.online();
        if result.is_ok() {
            self.session.follow(true)?;
        }
        self.rows.connecting(&mut self.session)?;
        self.hosted.lost(&mut self.session);
        self.pushes.reopened(&mut self.session);
        match self.session.connected(socket, result) {
            Some(true) => self.reconnected(offline, tick),
            Some(false) => {
                tick.connected = Some(false);
                Ok(())
            }
            None => Ok(()),
        }
    }

    /// A socket opened: every query runs again, and, after the network was down, every
    /// `Failed` wait ends.
    fn reconnected(&mut self, offline: bool, tick: &mut RemoteTick) -> RemoteResult<()> {
        tick.connected = Some(true);
        tick.reconnected = true;
        self.rows.reconnected(&self.pulls.scope);
        self.pushes.rebind();
        if offline {
            self.retry();
        }
        if self.reset.owed() && self.session.ops.reading() {
            self.session.reset()?;
            self.reset = self.reset.sent();
        }
        Ok(())
    }

    /// The reconnect clock fired or the network came up: every `Failed` wait ends.
    fn retry(&mut self) {
        self.session.ops.reconnect.fired();
        self.attach.fired();
        self.uploads.retry();
        self.downloads.retry();
    }

    fn call(&mut self, call: u64, command: Command, tick: &mut RemoteTick) -> RemoteResult<()> {
        match command {
            Command::Pull { local_progress } => {
                self.require_attempts_resolved()?;
                self.session.need()?;
                if local_progress
                    && !self.replay.fenced()
                    && !self.authenticating()
                    && !self.session.ops.mismatched
                    && !self.session.refused()
                {
                    tick.merge(self.uploads.drain(&mut self.session)?);
                }
                self.downloads.pulled();
                self.scopes.push_back(Scoped::Reconcile);
                self.pulled.push(call);
                // The core forgets what remains pending when it pulls after an attach or a local
                // commit: this turn reports it, unchanged or not.
                self.last_observed_pending = None;
            }
            Command::Authenticate { provider } => self.authenticate(call, provider)?,
            Command::Scope(scope) => {
                self.scopes.push_back(Scoped::Write(scope));
                self.answer(call, Ok(Answered::Done));
            }
            Command::Action { path, args } => match path.parse::<UdfPath>() {
                Ok(path) => {
                    let request = self.session.base.action(
                        path,
                        SyncClient::serialize(args),
                        self.session.clock.wall_ms(),
                    );
                    self.session.ops.mutation(request, Waiter::Action { call });
                    self.session.need()?;
                }
                Err(error) => self.answer(call, Err(error)),
            },
            Command::Mutation {
                path,
                args,
                request,
                receipt,
                forward,
            } => {
                let sent = if forward {
                    self.forward(&path, args)
                } else {
                    path.parse::<UdfPath>().map(|path| (path, args))
                };
                match sent {
                    Ok((path, args)) => {
                        Hosted::mutation(&mut self.session, call, path, args, request, receipt)?;
                        if forward {
                            self.hosted.forwarded(call);
                        }
                    }
                    Err(error) => self.answer(call, Err(error)),
                }
            }
            Command::Subscribe { query, path, args } => {
                self.hosted
                    .subscribe(&mut self.session, query, &path, args)?;
                self.answer(call, Ok(Answered::Done));
            }
            Command::Unsubscribe { query } => {
                self.hosted.unsubscribe(&mut self.session, query);
                self.answer(call, Ok(Answered::Done));
            }
            Command::Close => {
                "ClientClose".clone_into(&mut self.session.last_close_reason);
                // docs/spec/storage/close.md, Settled
                self.run = Run::Fenced { calls: vec![call] };
                // docs/spec/sync/pages.yaml, Held: a release the host made before the close marks
                // its pages closing first.
                while let Some(asked) = self.scopes.pop_front() {
                    if let Scoped::Write(scope) = asked {
                        self.scope_write(scope)?;
                    }
                }
                self.rows.conclude(&self.session)?;
                self.rows.clear(&mut self.session);
                #[cfg(feature = "counters")]
                self.fault()?;
                self.session.flush()?;
                self.finish(Ok(()));
            }
        }
        Ok(())
    }

    fn authenticate(&mut self, call: u64, provider: Option<u32>) -> RemoteResult<()> {
        self.pause();
        self.session.base.pause();
        self.reader = call;
        for replaced in self.session.authenticate(call, provider)? {
            self.answer(replaced, Err(RemoteError::Closed));
        }
        Ok(())
    }

    /// docs/spec/sync/auth/switch.yaml, Paused
    fn pause(&mut self) {
        if let Identity::Accepted = self.identity {
            self.identity = Identity::Paused { held: Vec::new() };
        }
        self.pushes.rebind();
        let lanes = self.session.ops.lanes().collect::<Vec<_>>();
        self.session.base.withhold(lanes);
    }

    /// docs/spec/sync/auth/switch.yaml, Refreshed
    fn refreshed(&mut self) -> RemoteResult<()> {
        self.pause();
        if !self.session.ops.identifying() {
            self.session.identity_read(self.reader)?;
        }
        Ok(())
    }

    fn answer(&mut self, call: u64, answer: Result<Answered, RemoteError>) {
        self.session.effects.push(Effect::Answer { call, answer });
    }

    /// docs/spec/sync/push.yaml, Forward
    fn forward(&self, function: &str, args: ConvexArgs) -> RemoteResult<(UdfPath, ConvexArgs)> {
        let session = &self.session;
        let args = crate::push::Forward {
            replica: &session.replica()?,
            root: &session.root()?,
            runtime: &session.config.runtime,
            function,
            args,
        }
        .args();
        Ok((crate::protocol::push_function()?.into_udf_path(), args))
    }

    /// Answers this input's pull calls with what remains pending; what the turns did reaches the
    /// host through `Effect::Tick`, in one ordered stream.
    fn answer_pulls(&mut self) {
        if self.pulled.is_empty() {
            return;
        }
        let pending = self.pending_read();
        for call in std::mem::take(&mut self.pulled) {
            let answer = match &pending {
                Ok(pending) => Ok(Answered::Tick(RemoteTick {
                    pending: Some(pending.clone()),
                    ..RemoteTick::default()
                })),
                Err(error) => Err(RemoteError::Command(error.to_string())),
            };
            self.answer(call, answer);
        }
    }

    /// Ends the driver: the uploads it holds claimed are let go for the next driver, every call
    /// still waiting answers, and nothing connects again.
    fn finish(&mut self, ended: Result<(), RemoteExit>) {
        self.downloads.abandon(&mut self.session);
        let released = self.uploads.abandon(&mut self.session);
        let ended = match (ended, released) {
            (Ok(()), Err(error)) => Err(RemoteExit::from(&error)),
            (ended, _) => ended,
        };
        let closed = || match &ended {
            Ok(()) => RemoteError::Closed,
            Err(exit) => RemoteError::Exited(exit.clone()),
        };
        let ends = self.abandon_actions(&closed);
        self.session.effects.extend(ends);
        self.hosted.ended(&mut self.session);
        let mismatched = matches!(&ended, Err(exit) if exit.ending == crate::Halt::Mismatch);
        self.session.ops.mismatched |= mismatched;
        if ended.is_err() && !mismatched {
            // The client started in this one's place waits for the backoff, as a reconnect does.
            let session = &mut self.session;
            session
                .ops
                .reconnect
                .arm(session.clock, Close::Unknown, &mut session.entropy);
        }
        let mut waiting = self
            .session
            .ops
            .calls()
            .into_iter()
            .map(|(call, _)| call)
            .collect::<Vec<_>>();
        waiting.append(&mut self.pulled);
        for call in waiting {
            let error = match &ended {
                Ok(()) => RemoteError::Closed,
                Err(exit) => RemoteError::Exited(exit.clone()),
            };
            self.answer(call, Err(error));
        }
        self.session.end();
        match (ended, std::mem::replace(&mut self.run, Run::Live)) {
            (Ok(()), Run::Fenced { calls }) => {
                self.run = Run::Fenced { calls };
                self.closed();
            }
            (ended, run) => {
                if let Run::Fenced { calls } = run {
                    for call in calls {
                        let error = match &ended {
                            Ok(()) => RemoteError::Closed,
                            Err(exit) => RemoteError::Exited(exit.clone()),
                        };
                        self.answer(call, Err(error));
                    }
                }
                self.session.effects.push(Effect::Ended(ended.clone()));
                self.run = Run::Ended(ended);
            }
        }
    }

    /// Answers the close calls once no POST is unanswered, then reports the driver ended.
    fn closed(&mut self) {
        let Run::Fenced { calls } = &mut self.run else {
            return;
        };
        if self.session.ops.posting() {
            return;
        }
        for call in std::mem::take(calls) {
            self.session.effects.push(Effect::Answer {
                call,
                answer: Ok(Answered::Done),
            });
        }
        self.session.effects.push(Effect::Ended(Ok(())));
        self.run = Run::Ended(Ok(()));
    }

    /// One frame of `socket`, its console output released before the answer it carries is routed.
    fn received(
        &mut self,
        socket: OpId,
        text: &str,
        tick: &mut RemoteTick,
    ) -> RemoteResult<Received> {
        let received = self.session.frame(socket, text, tick);
        self.heard()?;
        Ok(received)
    }

    /// Names the console output the frame carried and releases it to the clients that print it
    /// (docs/spec/sync/hosted.yaml, Printed).
    fn heard(&mut self) -> RemoteResult<()> {
        for heard in self.session.base.take_heard() {
            if let Asked::Query(query) = heard.asked {
                self.rows.reread(query, heard.lines());
            }
            let waiting = match heard.asked {
                Asked::Request(request) => self.session.ops.waiting(request),
                Asked::Query(_) => None,
            };
            let queries = match heard.asked {
                Asked::Query(query) => self.hosted.sharing(query),
                Asked::Request(_) => Vec::new(),
            };
            let watched = match heard.asked {
                Asked::Query(query) => self.rows.watched_page(query),
                Asked::Request(_) => None,
            };
            if let Some((page_id, _)) = &watched
                && !self.rows.prints(page_id, &self.session.base, heard.lines())
            {
                continue;
            }
            let pages = &self.rows;
            let opened = match heard.asked {
                Asked::Query(query) => pages.opens_of(query),
                Asked::Request(_) => None,
            };
            let named = match (watched, opened) {
                (Some((_, page)), _) => vec![heard.held(page)],
                (None, Some(_)) if heard.again => Vec::new(),
                (None, Some(open)) => vec![heard.held(open)],
                (None, None) => heard.named(&|page| pages.page_of(page)),
            };
            for named in named {
                let route = match (waiting, named.mutation, named.page) {
                    (_, Some(mutation), _) => {
                        let worker = self
                            .session
                            .store
                            .read(|store| Ok(store.remote().envelope().author(&mutation)?))?;
                        Route::Record { mutation, worker }
                    }
                    (Some(Waiter::Mutation { call } | Waiter::Action { call }), None, _) => {
                        Route::Call(call)
                    }
                    (_, None, Some(page)) => Route::Page(page),
                    _ if !queries.is_empty() => Route::Queries(queries.clone()),
                    _ => continue,
                };
                self.session.effects.push(Effect::Log {
                    route,
                    logged: named.logged,
                });
            }
        }
        Ok(())
    }

    /// Routes a mutation's answer to the lane whose round trip it answers.
    fn route(&mut self, answered: Response, tick: &mut RemoteTick) -> RemoteResult<()> {
        let at = answered.ts;
        let Some(waiter) = self.session.ops.answered(answered.request_id) else {
            return Ok(());
        };
        let refused = self.session.base.refused(answered.request_id);
        if refused.is_none() && matches!(waiter, Waiter::Push) {
            self.rows.pushed(answered.ts);
        }
        if let Waiter::Mutation { call } = waiter {
            self.hosted
                .answered(&mut self.session, call, answered.result, answered.ts);
            return Ok(());
        }
        if let Some((path, args)) = refused {
            self.session.ops.hold(waiter, path, args);
            return Ok(());
        }
        self.continued(waiter, answered.result, at, tick)
    }

    /// docs/spec/sync/replication.yaml, Unaccepted
    fn identified(&mut self, subscriber: crate::sync::SubscriberId) {
        let unaccepted = self
            .session
            .base
            .latest_results()
            .get(&subscriber)
            .is_none_or(|result| Session::identity_answer(result).is_err());
        self.identity = match std::mem::replace(&mut self.identity, Identity::Accepted) {
            Identity::Paused { mut held } | Identity::Unaccepted { mut held } if unaccepted => {
                held.retain(|(waiter, ..)| !matches!(waiter, Waiter::Push));
                Identity::Unaccepted { held }
            }
            Identity::Paused { held } | Identity::Unaccepted { held } => Identity::Paused { held },
            Identity::Accepted => Identity::Accepted,
        };
        if unaccepted {
            self.pushes.forget(&mut self.session);
        }
    }

    /// docs/spec/sync/reset.md, Epoch, Denied: an identity answer naming another epoch than the
    /// store replicated ends the instance, the writes it denied the store kept `rejected` first.
    fn moved(
        session: &Session,
        pushes: &mut PushLane,
        result: Option<&FunctionResult>,
    ) -> RemoteResult<()> {
        if session.epoch_moved(result)? {
            pushes.denied(session, result)?;
            return Err(RemoteError::Epoch);
        }
        Ok(())
    }

    /// Takes up each query round trip whose result a transition brought.
    fn ready(&mut self, tick: &mut RemoteTick) -> RemoteResult<()> {
        while self.live() {
            let pages = !self.authenticating() && self.rows.reaches(&self.session);
            let results = self.session.base.latest_results();
            let (subscriber, waiter, parked) = match self.session.ops.unparked(results) {
                Some((subscriber, waiter)) => (subscriber, waiter, true),
                None => match self.session.ops.ready(results, pages) {
                    Some((subscriber, waiter)) => (subscriber, waiter, false),
                    None => break,
                },
            };
            let identity = matches!(
                waiter,
                Waiter::Identity { .. } | Waiter::Stamp | Waiter::Epoch
            );
            if matches!(waiter, Waiter::Identity { .. }) {
                self.identified(subscriber);
            }
            let results = self.session.base.latest_results();
            if identity && Session::resetting(results.get(&subscriber)) {
                let stamp = results.stamp(&subscriber).unwrap_or_default();
                let stalled = Session::stalled(results.get(&subscriber));
                let waiter = if matches!(waiter, Waiter::Epoch) {
                    Waiter::Stamp
                } else {
                    waiter
                };
                self.session.ops.park(subscriber, waiter, stamp);
                self.resetting(parked, stalled)?;
                continue;
            }
            if identity {
                self.unreset()?;
            }
            let results = self.session.base.latest_results();
            if let Waiter::Identity { call } = waiter {
                if let Some(cause) = Session::failing(results.get(&subscriber)) {
                    let stamp = results.stamp(&subscriber).unwrap_or_default();
                    self.session.ops.park(subscriber, waiter, stamp);
                    self.answer(call, Ok(Answered::Failed(cause)));
                    continue;
                }
                if let Some(mismatch) = Session::mismatched(results.get(&subscriber)) {
                    let stamp = results.stamp(&subscriber).unwrap_or_default();
                    self.session.ops.park(subscriber, waiter, stamp);
                    self.session.ops.mismatched = true;
                    self.answer(call, Err(mismatch));
                    continue;
                }
            } else if identity && let Some(mismatch) = Session::mismatched(results.get(&subscriber))
            {
                return Err(mismatch);
            }
            if identity {
                Self::moved(&self.session, &mut self.pushes, results.get(&subscriber))?;
            }
            // docs/spec/sync/reset.md, Identity, Adopted: the read stays subscribed, so the next
            // reset's begin and end reach the store as its answers, whatever the device sends.
            let kept = identity && !self.session.ops.watching();
            // docs/spec/sync/pages.yaml, Subscribed
            if matches!(waiter, Waiter::Page | Waiter::Open { .. }) {
                let failed = results
                    .get(&subscriber)
                    .filter(|result| !matches!(result, FunctionResult::Value(_)))
                    .cloned();
                if let Some(failed) = failed {
                    let stamp = results.stamp(&subscriber).unwrap_or_default();
                    tick.merge(self.rows.read_failed(
                        &mut self.session,
                        &mut self.pulls,
                        &failed,
                        waiter.front(),
                        (subscriber, stamp),
                    )?);
                    continue;
                }
            }
            let result = if kept {
                let stamp = results.stamp(&subscriber).unwrap_or_default();
                let result = results.get(&subscriber).cloned();
                self.session.ops.park(subscriber, Waiter::Epoch, stamp);
                self.session.stood()?;
                result
            } else {
                if matches!(waiter, Waiter::Page | Waiter::Open { .. }) {
                    self.rows.released(subscriber.query());
                }
                match waiter {
                    Waiter::Open { open } if self.rows.asks_open(open) => {
                        self.session.base.lift(subscriber)
                    }
                    _ => self.session.base.take(subscriber),
                }
            };
            let Some(result) = result else {
                continue;
            };
            self.continued(waiter, result, None, tick)?;
        }
        Ok(())
    }

    fn continued(
        &mut self,
        waiter: Waiter,
        result: FunctionResult,
        at: Option<Timestamp>,
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        if let Identity::Paused { held } | Identity::Unaccepted { held } = &mut self.identity
            && matches!(waiter, Waiter::Push | Waiter::Seed { .. } | Waiter::Upload)
        {
            held.push((waiter, result, at));
            return Ok(());
        }
        match waiter {
            Waiter::Push => {
                self.pushes.answered(result, at);
            }
            Waiter::Page | Waiter::Open { .. } => {
                tick.merge(self.rows.answered(
                    &mut self.session,
                    &mut self.pulls,
                    result,
                    waiter.front(),
                )?);
            }
            Waiter::Seed { open } => {
                self.pulls.feeds.opened(&mut self.session, open, result)?;
            }
            Waiter::Resolve => self.pulls.answered_resolve(&self.session, result, tick)?,
            Waiter::Upload => {
                let next = !self.replay.fenced();
                tick.merge(self.uploads.answered(&mut self.session, result, next)?);
            }
            Waiter::Action { call } => {
                self.answer(call, Ok(Answered::Action(ActionEnd::Answered(result))));
            }
            Waiter::Mutation { call } => {
                self.answer(call, Ok(Answered::Mutation(ActionEnd::Answered(result))));
            }
            Waiter::Reset => self.reset_answered(&result, tick),
            Waiter::Directory => self.directory.answered(&result, tick),
            Waiter::Keyring { id } => self.keyrings.answered(id, &result),
            Waiter::Carry => self.carries.answered(&result, tick),
            // While the session authenticates in place, the host's identity read is outstanding
            // and sends the held round trips once it answers which partition they belong to.
            Waiter::Stamp | Waiter::Epoch if self.authenticating() => {}
            Waiter::Stamp | Waiter::Epoch => self.session.resend()?,
            Waiter::Identity { call } => {
                let answer = Session::identity_answer(&result);
                let leaving = match &answer {
                    Ok((accepted, _)) => self.session.store.leaves(&accepted.identity_key),
                    Err(_) => Ok(false),
                };
                let leaving = match leaving {
                    Ok(leaving) => leaving,
                    Err(error) => {
                        self.answer(call, Err(RemoteError::Exited(RemoteExit::from(&error))));
                        return Err(error);
                    }
                };
                if leaving {
                    // The claims go back in the partition they were taken in, before the move.
                    self.uploads.abandon(&mut self.session)?;
                }
                let answer = answer.and_then(|(accepted, deployment)| {
                    self.session.identity_adopt(&accepted, deployment)?;
                    Ok(accepted)
                });
                self.session.ops.mismatched &= answer.is_err();
                // docs/spec/sync/auth/switch.yaml, Ends
                if leaving {
                    if let Identity::Paused { held } | Identity::Unaccepted { held } =
                        &mut self.identity
                    {
                        held.clear();
                    }
                    let ended = answer.as_ref().map(|_| ()).map_err(RemoteExit::from);
                    self.answer(call, answer.map(Answered::Identity));
                    self.finish(ended);
                    return Ok(());
                }
                if answer.is_ok() {
                    self.session.resend()?;
                }
                self.attach = if answer.is_ok() {
                    Retry::Clear
                } else {
                    Retry::Backoff
                };
                let accepted = answer.is_ok();
                self.answer(call, answer.map(Answered::Identity));
                if accepted
                    && let Identity::Paused { held } | Identity::Unaccepted { held } =
                        std::mem::replace(&mut self.identity, Identity::Accepted)
                {
                    if !self.session.refused() {
                        self.session.base.resume();
                    }
                    for (waiter, result, at) in held {
                        self.continued(waiter, result, at, tick)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// docs/spec/sync/reset.md, Begin: the identity read answered `resetting`. Its first such
    /// answer, a `stalled` one, or any while a refused `reset` is owed sends one.
    fn resetting(&mut self, parked: bool, stalled: bool) -> RemoteResult<()> {
        let send = match self.reset {
            Reset::Clear | Reset::Refused | Reset::Contested => true,
            Reset::Answered => !parked,
        };
        self.reset = Reset::Answered;
        if send || stalled {
            self.session.reset()?;
        }
        Ok(())
    }

    /// docs/spec/sync/reset.md, Begin: the identity read answered otherwise; a refused `reset`
    /// owed goes now, whatever it said.
    fn unreset(&mut self) -> RemoteResult<()> {
        if self.reset.owed() {
            self.session.reset()?;
        }
        self.reset = Reset::Clear;
        Ok(())
    }

    /// docs/spec/sync/reset.md, Begin
    fn reset_answered(&mut self, result: &FunctionResult, tick: &mut RemoteTick) {
        if matches!(result, FunctionResult::Value(_)) {
            self.reset = self.reset.sent();
            return;
        }
        self.reset = self.reset.refused();
        tick.notice(session::function_result_error(storage::WIRE_ENDPOINT_PUSH, result).cause());
    }

    /// Takes up what the store reported of followed fields (docs/spec/sync/pages.yaml, Closed).
    fn fields_turn(&mut self) -> RemoteResult<bool> {
        let through = self.through().map(i64::from);
        let rows = &self.rows;
        let followed = self
            .pulls
            .feeds
            .follow(&mut self.session, through, &|page| rows.awake(page))?;
        let moved = !followed.moved.is_empty();
        for at in &followed.reopened {
            self.rows.tails.stalled(at);
        }
        self.rows.followed(&mut self.session, &followed.pages)?;
        self.rows.unlinger(&mut self.session, &followed.moved)?;
        for at in followed.owing {
            self.rows.owed_field(&mut self.session, &at)?;
        }
        let mut relisted = self.rows.tails.relisted();
        for place in self.rows.tails.dropped() {
            self.session
                .store
                .read(|store| Ok(store.fields().unfollowed(&place)?))?;
            relisted.push(place);
        }
        let rows = &self.rows;
        self.pulls
            .feeds
            .relist(&self.session, &relisted, &|page| rows.awake(page))?;
        for (at, shown, more) in self.rows.tails.shown() {
            self.pulls.feeds.shown(&at, shown, more);
        }
        self.reread()?;
        Ok(moved)
    }

    /// The turn every input ends with: settle what arrived, take up the feeds' answers, dispatch,
    /// bring the pages in line, land the page writes they staged, and release what settled.
    fn turn(&mut self, tick: &mut RemoteTick) -> RemoteResult<()> {
        self.require_attempts_resolved()?;
        let fenced = self.replay.fenced();
        let mismatched = self.session.ops.mismatched;
        let landed = !mismatched && self.lanes(tick)?;
        // docs/spec/sync/push.yaml, Serial
        let lifted = fenced && !self.replay.fenced();
        if (landed || lifted) && !self.authenticating() && !mismatched {
            self.settle_and_dispatch(tick)?;
        }
        self.unreachable();
        if !mismatched && self.fields_turn()? && !self.authenticating() {
            self.settle_and_dispatch(tick)?;
        }
        // docs/spec/fields/merge.yaml, Holds: a row the feeds rendered takes its held answers in
        // the turn of its render.
        if !mismatched && !self.authenticating() && self.pushes.withholding() {
            tick.merge(
                self.pushes
                    .held_turn(&mut self.session, &mut self.pulls.paged)?,
            );
            if std::mem::take(&mut self.pushes.keyed) && !self.replay.fenced() {
                tick.merge(self.pushes.dispatch(&mut self.session)?);
            }
            if self.fields_turn()? {
                self.settle_and_dispatch(tick)?;
            }
        }
        if !mismatched && !self.authenticating() {
            self.directory.turn(&mut self.session)?;
            self.keyrings.turn(&mut self.session)?;
            self.carries.turn(&mut self.session)?;
        }
        tick.sent += self.session.flush()?;
        self.tick_release(tick)
    }

    /// docs/spec/fields/log.yaml, Reread
    fn reread(&mut self) -> RemoteResult<()> {
        if self.authenticating() || !self.pulls.feeds.passing() || !self.rows.quiet(&self.session) {
            return Ok(());
        }
        let unbound = self
            .pulls
            .feeds
            .unbound(&self.session, &|key| self.rows.awake(key))?;
        for (page, table, row) in unbound {
            self.rows.again(&mut self.session, &page, table, row)?;
        }
        Ok(())
    }

    /// docs/spec/sync/auth/switch.yaml, Paused; whether a feed's row landed
    /// (docs/spec/fields/feeds.yaml, Tail).
    fn lanes(&mut self, tick: &mut RemoteTick) -> RemoteResult<bool> {
        let paused = self.authenticating();
        if !paused {
            self.settle_and_dispatch(tick)?;
            if self
                .scopes
                .iter()
                .any(|asked| matches!(asked, Scoped::Write(_)))
                && self.fields_turn()?
            {
                self.settle_and_dispatch(tick)?;
            }
        }
        let mut reconcile = false;
        while let Some(asked) = self.scopes.pop_front() {
            match asked {
                Scoped::Write(scope) => self.scope_write(scope)?,
                Scoped::Reconcile => reconcile = true,
            }
        }
        if reconcile {
            tick.merge(self.rows.sync(&mut self.session, &mut self.pulls, paused)?);
        }
        if paused {
            tick.merge(
                self.rows
                    .advance(&mut self.session, &mut self.pulls, true)?,
            );
            if !self.replay.fenced() && !matches!(self.identity, Identity::Unaccepted { .. }) {
                tick.merge(self.pushes.dispatch(&mut self.session)?);
            }
            return Ok(false);
        }
        let (changed, landed) = self.queue_changed_results()?;
        tick.merge(changed);
        tick.merge(
            self.pushes
                .held_turn(&mut self.session, &mut self.pulls.paged)?,
        );
        if std::mem::take(&mut self.pushes.keyed) && !self.replay.fenced() {
            tick.merge(self.pushes.dispatch(&mut self.session)?);
        }
        if let Some(through) = self
            .session
            .results_ts
            .filter(|_| self.pulls.writes.pending.is_empty())
        {
            self.rows.confirm(&self.session, through)?;
        }
        if self.uploads.owed() && !self.replay.fenced() && !self.session.refused() {
            tick.merge(self.uploads.drain(&mut self.session)?);
        }
        tick.merge(self.downloads.drain(&mut self.session)?);
        for key in self.rows.landings(&self.pulls.scope) {
            tick.result(key);
        }
        Ok(landed)
    }

    /// Takes up what the watches answered, then lands every page write the lane staged, taking up
    /// what each landing changed, and whether a feed's row landed.
    fn queue_changed_results(&mut self) -> RemoteResult<(RemoteTick, bool)> {
        let mut tick = RemoteTick::default();
        let mut landed = false;
        loop {
            tick.merge(
                self.rows
                    .advance(&mut self.session, &mut self.pulls, false)?,
            );
            self.rows_fence_release();
            let echo = self.pushes.echo(self.replay.fenced());
            let Some(written) = self.pulls.write_next(&mut self.session, echo)? else {
                return Ok((tick, landed));
            };
            let (written, moved) = self.complete_write(written)?;
            tick.merge(written);
            landed |= moved;
        }
    }

    /// Lifts the replay fence a lost page write set once the scope is written and every held
    /// query's page has landed again.
    fn rows_fence_release(&mut self) {
        if self.rows.scoped()
            && self.replay.fenced()
            && !self.pulls.writes.holds(rows::FENCE)
            && self.rows.pending().0 == 0
        {
            self.replay = self.replay.lifted();
        }
    }

    fn require_attempts_resolved(&mut self) -> RemoteResult<()> {
        self.resolve_attempts()?;
        self.pulls.feeds.restore(&self.session)
    }

    fn resolve_attempts(&mut self) -> RemoteResult<()> {
        let mut fenced = match self.replay {
            Replay::Unchecked => false,
            Replay::UncheckedFenced => true,
            Replay::Fenced | Replay::Open => return Ok(()),
        };
        self.rows.restore(&self.session, &mut self.pulls)?;
        let resolutions = self.session.store.read(|store| {
            let mut resolutions = Vec::new();
            let mut after = String::new();
            while let Some(attempt) = store.remote().page().attempt().list(&after, 1)?.pop() {
                after.clone_from(&attempt.subscription);
                let resolution = store
                    .remote()
                    .page()
                    .attempt()
                    .resolve(&attempt.subscription)?;
                resolutions.push((attempt.subscription, resolution));
            }
            Ok(resolutions)
        })?;
        for (subscription, resolution) in resolutions {
            if resolution != Some(storage::RemotePageAttemptResolution::NotApplied) {
                continue;
            }
            if let Some(page_id) = RowsLane::page_id(&subscription) {
                self.rows
                    .discard(&mut self.session, &mut self.pulls, page_id)?;
                // Replay waits until every held query's page is written again.
                fenced = true;
            }
        }
        self.replay = if fenced { Replay::Fenced } else { Replay::Open };
        Ok(())
    }

    fn pending_read(&mut self) -> RemoteResult<RemoteWork> {
        let durable = self
            .session
            .store
            .read(|store| Ok(store.remote().pending().read()?))?;
        let (waiting, refused) = self.rows.pending();
        let lagging = self.pushes.lagging(&self.session)?;
        Ok(RemoteWork {
            inflight: self.pushes.inflight() + self.pulls.feeds.owing(),
            mutations: durable.mutations,
            refused,
            scope: waiting + self.pulls.writes.pending.len() + self.rows.owing(&self.session),
            settlements: self.pulls.feeds.landing() + lagging,
            owed: self.owed.owes(&self.session)?,
            wedged: self.owed.wedged(&self.session),
            uploads: durable.uploads,
            paused: self.paused(),
        })
    }

    /// docs/spec/sync/status.yaml, Paused
    fn paused(&self) -> Option<Paused> {
        if matches!(self.session.link, session::Link::Token { .. }) || self.session.ops.asking() {
            Some(Paused::Token)
        } else if self.authenticating() {
            Some(Paused::Identity)
        } else {
            None
        }
    }

    /// Finishes the turn's tick: what settled is released, and its pending and store counts are
    /// read.
    fn tick_release(&mut self, tick: &mut RemoteTick) -> RemoteResult<()> {
        if tick.settled() {
            self.settled = Settled::Kept;
        }
        if !self.authenticating()
            && let Some(through) = self.through()
        {
            let retracted = self
                .pushes
                .held_retract(&self.session, u64::from(through))?;
            dispatch::told(tick, retracted);
            self.settled_release(tick, through)?;
        }
        tick.pending = Some(self.pending_read()?);
        tick.stale = self.session.ops.stale;
        Ok(())
    }

    /// Hands the core what the turn did, when it must see it, then the next frame's credit: the
    /// core takes up a tick before the frame behind it, so a frame is never taken ahead of what
    /// the one before it did.
    fn observe(&mut self, tick: RemoteTick) {
        if self.should_observe(&tick) {
            self.session.effects.push(Effect::Tick(tick));
        }
        if let session::Link::Open { socket, .. } = self.session.link
            && self.credit != Some(socket)
        {
            self.credit = Some(socket);
            self.session.effects.push(Effect::Receive { socket });
        }
    }

    /// Arms the reconnect clock when a `Failed` wait began, its first wait following how the
    /// session's last connection ended when the session waits, and lets its failures start over
    /// once everything that failed has succeeded and the session has synced past its last
    /// reconnect (Convex's `hasSyncedPastLastReconnect`).
    fn waits(&mut self) {
        let session = self.session.retrying();
        let retrying = session
            || self.attach.waiting()
            || self.uploads.retrying()
            || self.downloads.retrying();
        if retrying {
            let close = if session {
                self.session.close
            } else {
                Close::Unknown
            };
            let session = &mut self.session;
            session
                .ops
                .reconnect
                .arm(session.clock, close, &mut session.entropy);
        }
        let failing = self.attach.failing() || self.uploads.failing() || self.downloads.failing();
        if self.session.ops.reconnect.unsynced()
            && !retrying
            && !failing
            && self.session.open()
            && self.session.base.synced()
        {
            self.session.ops.reconnect.synced();
        }
    }

    /// Lets the rows applied settlements wrote that no held query lists leave the device, once
    /// every held page has answered at the deployment time the latest results were read at,
    /// `through`: a device keeps a row only while a query it holds lists it or its own write to it
    /// is pending.
    fn settled_release(&mut self, tick: &mut RemoteTick, through: Timestamp) -> RemoteResult<()> {
        if self.settled == Settled::Released {
            return Ok(());
        }
        let through = i64::from(through);
        loop {
            let (released, remaining, full) = self.session.store.write(move |store| {
                Ok(store.remote().settled().release(through, SETTLED_BATCH)?)
            })?;
            self.settled = if remaining {
                Settled::Kept
            } else {
                Settled::Released
            };
            tick.rows_applied += released.committed.len();
            tick.revisions(released.reroots);
            for commit in &released.committed {
                tick.committed(commit);
            }
            for row in released.kept {
                tick.kept(row);
            }
            if !(remaining && full) {
                return Ok(());
            }
        }
    }

    /// The deployment time every held page has landed an answer read at or after in the store,
    /// with nothing to land, open or take up: `None` until then (docs/spec/sync/pages.yaml, Quiet).
    /// The one release decision: the settled rows and the records answered retracted beside them
    /// leave through it in one turn (docs/spec/fields/log.yaml, Prepared).
    fn through(&self) -> Option<Timestamp> {
        let latest = self.session.results_ts?;
        if !self.pulls.writes.pending.is_empty() || !self.rows.quiet(&self.session) {
            return None;
        }
        self.rows.answered_through(latest)
    }

    /// Answers the deployment's mutations whose commits the device reads, after the tick that
    /// landed their rows, so the core reruns the watches they moved first, and once no held field
    /// trails the row a page showed, so a write after the answer runs on the device; with no scope
    /// written, or the pages stopped by a mismatch, no page waits, and the transition decides
    /// (docs/spec/sync/hosted.yaml, Resolved).
    fn land(&mut self) {
        if !self.hosted.landing() {
            return;
        }
        let through = if self.rows.scoped() && !self.session.ops.mismatched {
            self.through().filter(|_| !self.pushes.trailing())
        } else {
            self.session.results_ts
        };
        if let Some(through) = through {
            self.hosted.land(&mut self.session, through);
        }
    }

    /// Settle what the socket delivered, take up the feeds' answers and install what they could
    /// not continue, then let the push lane send its next batch.
    fn settle_and_dispatch(&mut self, tick: &mut RemoteTick) -> RemoteResult<()> {
        let answered = self.pushes.answered;
        let pushed = self.pushes.settle(&mut self.session)?;
        tick.merge(pushed);
        if self.pushes.answered != answered {
            self.rows.unpark(&mut self.session)?;
        }
        if self.owed.passed(&mut self.session, self.pushes.waits())? {
            self.pushes.pass();
        }
        if !self.replay.fenced() {
            tick.merge(self.pushes.dispatch(&mut self.session)?);
        }
        let (unlogged, placed) = self.unlogged.turn(&mut self.session)?;
        self.pushes.place(placed);
        tick.merge(unlogged);
        let reached = self.rows.reaches(&self.session);
        self.owed.turn(&mut self.session, reached)
    }

    /// docs/spec/sync/pages.yaml, Untaken
    fn complete_write(&mut self, written: Written) -> RemoteResult<(RemoteTick, bool)> {
        let indeterminate = match &written {
            Written::Other(result) => {
                matches!(result, Err(storage::StorageError::CommitIndeterminate(_)))
            }
            Written::Held { result, .. } => {
                matches!(result, Err(storage::StorageError::CommitIndeterminate(_)))
            }
        };
        if indeterminate {
            self.replay = self.replay.unchecked();
        }
        let units = match written {
            Written::Other(result) => {
                let written = match result {
                    Ok(written) => written,
                    Err(error) => return Ok((PullLane::refused(error)?, false)),
                };
                let (tick, _, moved) = self.written(written, 0)?;
                self.rows_fence_release();
                return Ok((tick, moved));
            }
            Written::Held { units, result } => {
                result?;
                units
            }
        };
        let mut tick = RemoteTick::default();
        let mut moved = false;
        for unit in units {
            let Some(written) = unit.held.written else {
                return Err(RemoteError::protocol(
                    "the store answered no outcome of a held write",
                ));
            };
            let (landed, unit_moved) = self.complete_unit(unit.generation, unit.pages, written)?;
            tick.merge(landed);
            moved |= unit_moved;
        }
        Ok((tick, moved))
    }

    /// docs/spec/sync/pages.yaml, Untaken: what one entry's write came to.
    fn complete_unit(
        &mut self,
        generation: u64,
        pages: Vec<subscription::Settle>,
        written: storage::HeldWritten,
    ) -> RemoteResult<(RemoteTick, bool)> {
        let mut tick = RemoteTick::default();
        let mut moved = false;
        match written {
            storage::HeldWritten::Landed(results) => {
                for (page, result) in pages.into_iter().zip(results) {
                    let rewritten = !result.projection.committed.is_empty();
                    let (landed, stood, fed) = self.written(result, page.pull_changes)?;
                    tick.merge(landed);
                    moved |= fed;
                    self.rows
                        .landed(&page.page_id, page.read_at, generation, stood);
                    if rewritten {
                        self.rows.rewritten(&page.page_id);
                    }
                }
                self.rows_fence_release();
            }
            storage::HeldWritten::Stale => {
                for page in pages {
                    self.rows.untaken(&page.page_id, generation);
                }
            }
            storage::HeldWritten::Refused { at, error } => {
                // docs/spec/queries/watches.yaml, StoreRefused
                if pages.get(at).is_none_or(|page| page.kept) {
                    return Err(error.into());
                }
                let error = RemoteError::from(error);
                tick.diagnostic(error.cause());
                let pages = pages.iter().map(|page| &*page.page_id).collect::<Vec<_>>();
                self.rows.refuse(
                    &mut self.session,
                    &mut self.pulls,
                    (&pages, at, generation),
                    &error,
                )?;
            }
        }
        Ok((tick, moved))
    }

    /// The tick a landed write reports, whether a tail it filed waits, and whether a feed's row
    /// moved.
    fn written(
        &mut self,
        mut written: storage::RemotePageWriteResult,
        pull_changes: usize,
    ) -> RemoteResult<(RemoteTick, bool, bool)> {
        let downloads = written.downloads;
        self.pushes.place(std::mem::take(&mut written.placed));
        let fed = std::mem::take(&mut written.fed);
        let mut tick = PullLane::written(written, pull_changes);
        let mut landed = false;
        let stood = fed.iter().any(|(_, fed)| {
            matches!(
                fed,
                storage::Fed::Wait(_) | storage::Fed::Applied { stalled: true, .. }
            )
        });
        for (at, fed) in fed {
            match fed {
                storage::Fed::Wait(_) => self.rows.tails.park(&at),
                storage::Fed::Unseeded => self.pulls.feeds.fed(&mut self.session, &at, &fed)?,
                storage::Fed::Applied { moved, stalled } => {
                    if stalled {
                        self.rows.tails.stalled(&at);
                    }
                    if moved {
                        landed = true;
                        tick.row(crate::tick::ChangedRow {
                            table: at.0,
                            id: at.1,
                            fields: vec![at.2],
                            paged: false,
                            deleted: false,
                        });
                    }
                }
            }
        }
        if downloads {
            self.downloads.owe();
        }
        Ok((tick, stood, landed))
    }

    /// Whether the observer must see this tick: one that changed only `pending` too, since its
    /// only feed for it is the tick, which [`RemoteTick::has_observable_progress`] ignores.
    fn should_observe(&mut self, tick: &RemoteTick) -> bool {
        let pending_changed = tick.pending.is_some() && tick.pending != self.last_observed_pending;
        if pending_changed {
            self.last_observed_pending.clone_from(&tick.pending);
        }
        pending_changed || tick.has_observable_progress()
    }

    pub(crate) fn scope_write(&mut self, scope: RemoteScope) -> RemoteResult<()> {
        let mut gone = |subscriptions: &[Arc<RemoteSubscription>]| {
            let mut keys = BTreeSet::new();
            for subscription in subscriptions {
                let key = scope::Key::of(subscription);
                self.pulls.scope.remove(&key);
                keys.insert(key);
            }
            keys
        };
        let mut released = gone(&scope.release);
        let mut left = gone(&scope.leave);
        let mut held = BTreeSet::new();
        for subscription in scope.hold {
            if subscription.pull_fn.is_empty() {
                continue;
            }
            let key = scope::Key::of(&subscription);
            released.remove(&key);
            left.remove(&key);
            self.pulls.scope.insert(key.clone(), subscription);
            held.insert(key);
        }
        let (dropped, reheld) =
            self.rows
                .rescope((&released, &left), &held, &self.session, &mut self.pulls)?;
        if dropped.is_empty() && reheld.is_empty() {
            return Ok(());
        }
        self.session.store.apply(move |store| {
            let held = store.remote().held();
            if !reheld.is_empty() {
                held.reopen(&reheld)?;
            }
            if !dropped.is_empty() {
                held.close(&dropped)?;
            }
            Ok(())
        })?;
        Ok(())
    }
}
