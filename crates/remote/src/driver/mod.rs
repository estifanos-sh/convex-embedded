//! docs/spec/sync/driver.yaml, Inputs, Ends; docs/spec/sync/remote.yaml, Turn, Clocked

use crate::store::Access::Partition;
use std::collections::{BTreeSet, VecDeque};
use std::sync::Arc;

use storage::{EmbeddedStore, Namer};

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
mod ledger;
mod ops;
pub mod outcome;
mod owed;
pub mod pages;
mod prints;
#[cfg(feature = "counters")]
pub use held::{Statuses, Wide};
#[cfg(feature = "counters")]
pub use prints::Unprinted;
pub(crate) mod rows;
mod scope;
pub(crate) mod session;
mod settle;
mod subscription;
mod tails;
pub(crate) mod uploads;
mod woken;

use crate::sync::{Asked, Timestamp};
pub use carried::{CarriedAnswer, Carry};
use clock::{Cause, Close, Wake};
use directory::Directory;
pub use directory::{Card, Home};
use dispatch::PushLane;
pub use dispatch::unfiled;
use downloads::Downloads;
use held::Waits;
use hosted::Hosted;
pub use keyrings::{
    KEYRING_READS, KeyringAnswer, KeyringAppend, KeyringRead, KeyringReads, KeyringRefusal,
    KeyringSource, KeyringWrite, Ridden,
};
use ops::{Completion, Host, OpId, Retry, Waiter};
pub use ops::{Lent, Operations};
use owed::Owed;
use rows::RowsLane;
pub use scope::Key;
#[cfg(feature = "counters")]
pub use scope::Unpinned;
pub use session::AcceptedIdentity;
use session::{Received, Session, Stands};
use subscription::{PullLane, Written};
use uploads::Uploads;

/// docs/spec/sync/pages.yaml, Applied; docs/spec/sync/remote.yaml, Turn
const SETTLED_BATCH: usize = 256;

/// docs/spec/sync/remote.yaml, Scoped
#[derive(Debug, Clone, PartialEq)]
pub struct RemoteSubscription {
    /// docs/spec/sync/remote.yaml, Scoped
    pub pull_fn: Box<str>,
    /// docs/spec/sync/remote.yaml, Scoped
    pub pull_args: Value,
    /// docs/spec/sync/remote.yaml, Scoped
    pub result_cache_key: Arc<str>,
    /// docs/spec/sync/remote.yaml, Scoped
    pub cursor: Option<Box<RemoteCursor>>,
    /// docs/spec/sync/remote.yaml, Scoped
    pub end: Option<Box<Value>>,
}

impl RemoteSubscription {
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn key(&self) -> String {
        value::Hex::encode(&remote_subscription_key(self))
    }

    /// docs/spec/sync/remote.yaml, Opened
    #[must_use]
    pub fn pin(&self) -> Option<value::Digest> {
        self.end.as_deref().map(|end| {
            let mut hash = value::Hasher::new(value::Domain::VALUE);
            hash.value(end);
            hash.finish()
        })
    }

    /// docs/spec/sync/remote.yaml, Scoped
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

/// docs/spec/sync/remote.yaml, Scoped
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RemoteScope {
    pub hold: Vec<Arc<RemoteSubscription>>,
    /// docs/spec/sync/pages.yaml, Held, Closed
    pub leave: Vec<Arc<RemoteSubscription>>,
}

/// docs/spec/sync/remote.yaml, Scoped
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

/// docs/spec/sync/remote.yaml, Counted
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

/// docs/spec/sync/push.yaml, Forward; docs/spec/storage/outbox.md, Twice
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Forward {
    pub mutation: String,
    /// docs/spec/storage/outbox.md, Named
    pub replica: storage::Replica,
    /// docs/spec/sync/auth/switch.yaml, `PartitionedLane`
    pub partition: String,
    pub sends: Sends,
}

/// docs/spec/mutations/online.yaml, Barrier
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sends {
    Call,
    Refusal(Refusal),
}

/// docs/spec/mutations/online.yaml, Barrier
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    Sealed,
    Unheld,
    Limit,
}

/// docs/spec/sync/remote.yaml, Called
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// docs/spec/sync/remote.yaml, Turn
    Pull { local_progress: bool },
    /// docs/spec/sync/auth/switch.yaml, `InPlace`
    Authenticate { provider: Option<u32> },
    /// docs/spec/sync/remote.yaml, Scoped
    Scope(RemoteScope),
    /// docs/spec/mutations/online.yaml, Roused
    Wake(Vec<String>),
    /// docs/spec/sync/remote.yaml, Called
    Action { path: String, args: ConvexArgs },
    /// docs/spec/sync/remote.yaml, Called, Numbered
    Mutation {
        path: String,
        args: ConvexArgs,
        request: Option<SessionRequestSeqNumber>,
        receipt: Option<(String, String)>,
        /// docs/spec/sync/push.yaml, Forward; docs/spec/fields/base.yaml, Restart
        forward: Option<(Box<Forward>, storage::Witness)>,
    },
    /// docs/spec/fields/sealed.yaml, Looked
    Lookup { rows: Vec<(String, String)> },
    /// docs/spec/sync/remote.yaml, Called
    Subscribe {
        query: u64,
        path: String,
        args: ConvexArgs,
    },
    /// docs/spec/sync/remote.yaml, Called
    Unsubscribe { query: u64 },
    /// docs/spec/sync/remote.yaml, Ended
    Close,
}

/// docs/spec/sync/remote.yaml, Called
#[derive(Debug, Clone, PartialEq)]
pub enum Answered {
    Tick(RemoteTick),
    Identity(AcceptedIdentity),
    /// docs/spec/sync/replication.yaml, Thrown
    Failed(RemoteMutationCause),
    Action(ActionEnd),
    Mutation(ActionEnd),
    /// docs/spec/sync/remote.yaml, Ended
    Unanswered {
        request: SessionRequestSeqNumber,
        sent: bool,
    },
    /// docs/spec/sync/auth/switch.yaml, `PartitionedLane`
    Unbound,
    /// docs/spec/fields/sealed.yaml, Looked
    Looked(Vec<Named>),
    Done,
}

/// docs/spec/fields/sealed.yaml, Looked
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Named {
    Lineage(String),
    Unnamed,
    Refused(String),
}

/// docs/spec/sync/remote.yaml, Called
#[derive(Debug, Clone, PartialEq)]
pub enum ActionEnd {
    Answered(FunctionResult),
    Lost,
}

/// docs/spec/sync/remote.yaml, Turn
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
    /// docs/spec/sync/remote.yaml, Turn
    Frame {
        socket: OpId,
        text: &'a str,
    },
    /// docs/spec/sync/remote.yaml, Linked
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
    /// docs/spec/sync/remote.yaml, Downloaded
    Downloaded {
        op: OpId,
        result: Result<u32, String>,
    },
    /// docs/spec/sync/remote.yaml, Clocked
    Network(bool),
    /// docs/spec/sync/driver.yaml, Link; docs/spec/storage/owner.yaml, Suspended
    Resumed,
}

/// docs/spec/sync/remote.yaml, Turn
enum Event<'a> {
    Input(Input<'a>),
    Due(Cause),
    /// docs/spec/sync/peers.yaml, Members
    Listed,
    /// docs/spec/sync/reclaim.yaml, Keyed
    Keyed([u8; 32]),
}

/// docs/spec/sync/hosted.yaml, Logs; docs/spec/sync/remote.yaml, Routed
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

/// docs/spec/sync/remote.yaml, Turn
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
    /// docs/spec/sync/remote.yaml, Turn
    Receive {
        socket: OpId,
    },
    /// docs/spec/storage/durability.md, Marker
    Mark {
        sends: u32,
    },
    Close {
        socket: OpId,
    },
    Auth {
        op: OpId,
        /// docs/spec/sync/remote.yaml, Tokens
        provider: u32,
        force_refresh: bool,
    },
    Upload {
        op: OpId,
        request: RemoteUploadRequest,
    },
    /// docs/spec/sync/remote.yaml, Downloaded
    Download {
        op: OpId,
        url: String,
        chunk: u32,
    },
    /// docs/spec/sync/remote.yaml, Downloaded
    Cancel {
        op: OpId,
    },
    /// docs/spec/sync/auth/switch.yaml, Refused
    Refused,
    /// docs/spec/sync/remote.yaml, Turn
    Tick(RemoteTick),
    /// docs/spec/sync/remote.yaml, Called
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
    /// docs/spec/sync/remote.yaml, Ended
    Ended(Result<(), RemoteExit>),
}

/// docs/spec/files/upload.yaml, Answer; docs/spec/sync/auth/switch.yaml, Ends; docs/spec/sync/remote.yaml, Ended
enum Run {
    Live,
    /// docs/spec/storage/end.md, Failed; docs/spec/principles.yaml, Explicit
    Unread(Box<Interrupted>),
    Resumed(Box<Interrupted>),
    /// docs/spec/sync/remote.yaml, Ended
    Closed(Closure),
}

struct Interrupted {
    next: storage::Owed<Next>,
    tick: RemoteTick,
}

enum Next {
    Turn,
    Queue { fenced: bool, landed: bool },
    Held(bool),
    Keyed(bool),
    Fields(bool),
    Flush,
    Release,
    Connected(OpId, Result<(), String>),
    Downloaded(OpId, Result<u32, String>),
    Call(u64, Command),
    Identity(u64),
    Transition,
    Subscriber(crate::sync::SubscriberId, Waiter, bool),
    Stood(Waiter, FunctionResult),
    Adopt(u64, FunctionResult),
    Accept(u64, Box<AcceptedIdentity>, bool),
    Continued(Waiter, FunctionResult),
    Parked(VecDeque<Parked>),
    Routed(Parked),
    Frame(Received, VecDeque<(Route, crate::sync::Logged)>),
    Refresh,
    Authenticate(u64),
    Stamp,
    Upload(OpId, Result<RemoteUploadReply, String>),
    Settled(uploads::Settled),
    EndUpload,
    Late(OpId, Result<RemoteUploadReply, String>, Closure),
}

#[derive(Clone)]
enum Closure {
    Fenced(Vec<u64>),
    Ended(Result<(), RemoteExit>),
}

/// docs/spec/sync/remote.yaml, Identified
type Parked = (Waiter, FunctionResult, Option<Timestamp>);

/// docs/spec/sync/auth/switch.yaml, Paused; docs/spec/sync/replication.yaml, Unaccepted
enum Identity {
    /// docs/spec/sync/remote.yaml, Identified
    Paused {
        held: Vec<Parked>,
        /// docs/spec/sync/replication.yaml, Mismatch
        mismatched: bool,
    },
    /// docs/spec/sync/remote.yaml, Identified
    Unaccepted {
        held: Vec<Parked>,
        /// docs/spec/sync/replication.yaml, Mismatch
        mismatched: bool,
    },
    Accepted,
}

/// docs/spec/sync/reset.md, Begin
/// docs/spec/sync/driver.yaml, Reset
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reset {
    /// docs/spec/sync/driver.yaml, Reset
    Clear,
    /// docs/spec/sync/driver.yaml, Reset
    Answered,
    /// docs/spec/sync/driver.yaml, Reset
    Refused,
    /// docs/spec/sync/driver.yaml, Reset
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
    /// docs/spec/sync/remote.yaml, Staged
    Unchecked,
    /// docs/spec/sync/remote.yaml, Staged
    UncheckedFenced,
    /// docs/spec/sync/remote.yaml, Staged
    Fenced,
    Open,
}

impl Replay {
    const fn fenced(self) -> bool {
        matches!(self, Self::UncheckedFenced | Self::Fenced)
    }

    /// docs/spec/sync/remote.yaml, Staged
    const fn unchecked(self) -> Self {
        match self {
            Self::Unchecked | Self::Open => Self::Unchecked,
            Self::UncheckedFenced | Self::Fenced => Self::UncheckedFenced,
        }
    }

    /// docs/spec/sync/remote.yaml, Staged
    const fn lifted(self) -> Self {
        match self {
            Self::Unchecked | Self::UncheckedFenced => Self::Unchecked,
            Self::Fenced | Self::Open => Self::Open,
        }
    }
}

/// docs/spec/sync/remote.yaml, Turn
enum Scoped {
    Write(RemoteScope),
    Apply(BTreeSet<scope::Key>, BTreeSet<scope::Key>),
    /// docs/spec/mutations/online.yaml, Roused
    Wake(Vec<String>),
    Reconcile,
}

#[cfg(feature = "counters")]
#[derive(Clone, Copy)]
enum Fault {
    Refused,
    Panicked,
}

/// docs/spec/sync/pages.yaml, Held
#[derive(Clone, Copy, PartialEq, Eq)]
enum Settled {
    /// docs/spec/sync/remote.yaml, Released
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
    /// docs/spec/storage/outbox.md, Named
    directory: Directory,
    keyrings: keyrings::Keyrings,
    carries: carried::Carries,
    /// docs/spec/sync/remote.yaml, Turn
    scopes: VecDeque<Scoped>,
    /// docs/spec/sync/remote.yaml, Turn
    pulled: Vec<u64>,
    /// docs/spec/sync/remote.yaml, Retried
    attach: Retry,
    /// docs/spec/sync/remote.yaml, Turn
    last_observed_pending: Option<RemoteWork>,
    replay: Replay,
    identity: Identity,
    /// docs/spec/sync/remote.yaml, Identified
    reader: u64,
    reset: Reset,
    settled: Settled,
    run: Run,
    #[cfg(feature = "counters")]
    fault: Option<Fault>,
}

/// docs/spec/sync/remote.yaml, Turn
pub struct Turn<'a> {
    pub now: value::Time,
    pub names: &'a mut dyn Namer,
}

impl RemoteDriver {
    /// docs/spec/sync/auth/switch.yaml, `InPlace`
    pub fn open(
        config: RemoteConfig,
        store: Arc<EmbeddedStore>,
        entropy: value::Entropy,
        now: value::Time,
        operations: Operations,
        reader: u64,
        mismatched: bool,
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
            directory: Directory::default(),
            keyrings: keyrings::Keyrings::default(),
            carries: carried::Carries::default(),
            scopes: VecDeque::new(),
            pulled: Vec::new(),
            attach: Retry::Clear,
            last_observed_pending: None,
            replay: Replay::Unchecked,
            identity: Identity::Paused {
                held: Vec::new(),
                mismatched,
            },
            reader,
            reset: Reset::Clear,
            settled: Settled::Kept,
            run: Run::Live,
            #[cfg(feature = "counters")]
            fault: None,
        };
        driver.authenticate(reader, provider)?;
        match driver.session.identity(reader, false) {
            Err(RemoteError::Storage(error)) => {
                driver.run = Run::Unread(Box::new(Interrupted {
                    next: storage::Owed::Fresh(Next::Authenticate(reader)).unread(error)?,
                    tick: RemoteTick::default(),
                }));
            }
            other => other?,
        }
        Ok(driver)
    }

    /// docs/spec/sync/peers.yaml, Members
    pub fn list(&mut self, turn: Turn<'_>, listing: Option<&Card>) {
        let Turn { now, names } = turn;
        if self.directory.list(listing) {
            self.event(names, now, Event::Listed);
        }
    }

    /// docs/spec/sync/peers.yaml, Homes
    pub fn home(&mut self, turn: Turn<'_>, asked: Vec<Home>) {
        let Turn { now, names } = turn;
        if self.directory.home(asked) {
            self.event(names, now, Event::Listed);
        }
    }

    /// docs/spec/sync/peers.yaml, Status
    pub fn placed(&mut self, turn: Turn<'_>, held: Vec<storage::PlacedHeld>) {
        let Turn { now, names } = turn;
        if !held.is_empty() {
            self.pushes.place(held);
            self.event(names, now, Event::Listed);
        }
    }

    /// docs/spec/sync/peers.yaml, Waited
    pub fn waited(&mut self, turn: Turn<'_>) -> bool {
        let Turn { now, names } = turn;
        let released = self
            .pushes
            .released(&self.session, &self.rows)
            .unwrap_or(true);
        if released {
            self.event(names, now, Event::Listed);
        }
        released
    }

    /// docs/spec/sync/peers.yaml, Enrolled
    pub fn followed(&mut self, turn: Turn<'_>, followed: Vec<String>) {
        let Turn { now, names } = turn;
        if !followed.is_empty() {
            self.pushes.followed.extend(followed);
            self.event(names, now, Event::Listed);
        }
    }

    /// docs/spec/sync/peers.yaml, Dropped
    pub fn left(&mut self, turn: Turn<'_>, left: Vec<storage::LeftHeld>) {
        let Turn { now, names } = turn;
        if !left.is_empty() {
            self.pushes.leave(left);
            self.event(names, now, Event::Listed);
        }
    }

    /// docs/spec/fields/log.yaml, Followed
    pub fn wanted(&mut self, turn: Turn<'_>) {
        let Turn { now, names } = turn;
        self.event(names, now, Event::Listed);
    }

    /// docs/spec/fields/ids.yaml, Owner; docs/spec/sync/reclaim.yaml, Keyed
    pub fn key(&mut self, turn: Turn<'_>, key: Option<[u8; 32]>) {
        let Turn { now, names } = turn;
        let Some(key) = key else {
            return;
        };
        if self
            .session
            .store
            .replica()
            .is_ok_and(|own| own.key == Some(key))
        {
            return;
        }
        self.event(names, now, Event::Keyed(key));
    }

    /// docs/spec/sync/peers.yaml, Return; docs/spec/mutations/admission.yaml, Asked
    pub fn share(&mut self, turn: Turn<'_>, below: Option<u64>, asked: Option<u64>) {
        let Turn { now, names } = turn;
        if self.pushes.shared != below || self.pushes.asked != asked {
            self.pushes.shared = below;
            self.pushes.asked = asked;
            self.event(names, now, Event::Listed);
        }
    }

    /// docs/spec/storage/outbox.md, Hidden
    pub fn relist(&mut self, turn: Turn<'_>) {
        let Turn { now, names } = turn;
        self.event(names, now, Event::Listed);
    }

    /// docs/spec/storage/outbox.md, Hidden
    #[must_use]
    pub fn paced(&self, liftable: bool) -> (bool, Option<i64>) {
        let through = (!self.authenticating())
            .then(|| self.through())
            .flatten()
            .map(i64::from);
        let owed = self.pushes.owed(!self.uploads.retrying(), liftable);
        (owed, through)
    }

    /// docs/spec/sync/remote.yaml, Listed
    pub fn listed(&mut self) -> bool {
        self.directory.moved()
    }

    /// docs/spec/sync/keys.yaml, Held
    pub fn keyrings(
        &mut self,
        turn: Turn<'_>,
        reads: KeyringReads,
        appends: Vec<KeyringAppend>,
        reloaded: bool,
    ) {
        let Turn { now, names } = turn;
        // docs/spec/sync/remote.yaml, Ended
        if self.ended() {
            self.keyrings
                .ended(appends.iter().map(|append| append.id).collect());
            return;
        }
        // docs/spec/sync/keys.yaml, Borne
        let (borne, appends): (Vec<_>, Vec<_>) = appends
            .into_iter()
            .partition(|append| append.carried.is_some());
        if reloaded {
            self.session.borne.reload();
        }
        let parked = !borne.is_empty();
        for append in borne {
            self.session.borne.park(append);
        }
        if self.keyrings.want(reads, appends, reloaded) || parked {
            self.event(names, now, Event::Listed);
        }
    }

    /// docs/spec/sync/keys.yaml, Resealed
    #[must_use]
    pub fn resealing(&self) -> Option<(String, Vec<crate::push::Reseal>)> {
        self.pushes
            .resealing()
            .map(|(mutation_id, named)| (mutation_id.to_owned(), named.to_vec()))
    }

    /// docs/spec/sync/keys.yaml, Resealed
    pub fn resealed(&mut self, turn: Turn<'_>, mutation_id: &str) {
        let Turn { now, names } = turn;
        if self.ended() {
            return;
        }
        self.pushes.resealed(mutation_id);
        self.event(names, now, Event::Listed);
    }

    /// docs/spec/sync/remote.yaml, Keyrings
    /// docs/spec/sync/remote.yaml, Ended
    #[must_use]
    pub const fn keyrings_owed(&self) -> bool {
        self.keyrings.owed()
    }

    pub fn keyring_answers(&mut self) -> Vec<KeyringAnswer> {
        self.keyrings.answers()
    }

    /// docs/spec/sync/remote.yaml, Counted
    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn keyring_visits(&self) -> usize {
        self.keyrings.visited()
    }

    /// docs/spec/sync/remote.yaml, Counted
    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn carried_visits(&self) -> usize {
        self.carries.visited()
    }

    /// docs/spec/mutations/admission.yaml, Carried
    pub fn carry(&mut self, turn: Turn<'_>, records: Vec<Carry>) {
        let Turn { now, names } = turn;
        if self.carries.carry(records) {
            self.event(names, now, Event::Listed);
        }
    }

    /// docs/spec/sync/remote.yaml, Relayed
    pub fn carried(&mut self) -> Vec<CarriedAnswer> {
        self.carries.answers()
    }

    /// docs/spec/sync/remote.yaml, Turn
    pub fn effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.session.effects)
    }

    /// docs/spec/sync/remote.yaml, Staged
    #[cfg(feature = "counters")]
    pub fn discard(&mut self, names: &mut dyn Namer, page_id: &str) -> RemoteResult<()> {
        self.rows
            .discard(&mut self.session, names, &mut self.pulls, page_id)
    }

    /// docs/spec/sync/remote.yaml, Counted
    #[cfg(feature = "counters")]
    pub fn refuse_write(&self) {
        self.session.store.refuse();
    }

    /// docs/spec/sync/pages.yaml, Untaken
    #[cfg(feature = "counters")]
    pub fn untake_held(&self) -> RemoteResult<()> {
        self.session.store.step(Partition, |store| {
            store.remote().held().untake();
            Ok(())
        })
    }

    /// docs/spec/sync/pages.yaml, Fingerprint
    #[cfg(feature = "counters")]
    pub fn spelled(&self, names: &dyn Namer) -> Vec<(String, String)> {
        self.rows.spelled(names)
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

    /// docs/spec/sync/remote.yaml, Counted
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn walked(&self) -> u64 {
        self.pushes.walked()
    }

    /// docs/spec/sync/reclaim.yaml, Wait; docs/spec/sync/remote.yaml, Counted
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn deferred(&self) -> (u64, usize) {
        self.pushes.deferred()
    }

    /// docs/spec/sync/remote.yaml, Counted
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn reads(&self) -> usize {
        self.pushes.reads()
    }

    /// docs/spec/sync/remote.yaml, Counted
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn transitions(&self) -> u64 {
        self.pushes.transitions()
    }

    /// docs/spec/sync/remote.yaml, Counted
    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn paged(&self) -> u64 {
        self.pulls.paged.taken
    }

    /// docs/spec/sync/remote.yaml, Counted
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn outstanding(&self) -> usize {
        self.session.ops.len()
    }

    /// docs/spec/sync/remote.yaml, Counted
    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn looks(&self) -> u64 {
        self.session.base.looks()
    }

    /// docs/spec/sync/driver.yaml, Follow; docs/spec/sync/remote.yaml, Counted
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn follows(&self) -> usize {
        self.pushes.follows()
    }

    /// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/sync/reclaim.yaml, Taken
    #[cfg(feature = "counters")]
    pub const fn remint(&mut self) {
        self.pushes.remint();
    }

    /// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/sync/reclaim.yaml, Sealed
    #[cfg(feature = "counters")]
    pub fn smuggle(&mut self, id: [u8; 16]) -> [u8; 8] {
        self.pushes.smuggle(id);
        sequence::Writer::replica(&value::Hex::encode(&id)).prefix()
    }

    #[cfg(feature = "counters")]
    #[must_use]
    pub fn stall(&self) -> String {
        let store = &self.session.store;
        let unlanded = store.step(Partition, |store| Ok(store.fields().stall()?));
        let head = store.step(Partition, |store| {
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
                store.step(Partition, |store| Ok(store.fields().let_go())).unwrap_or(0),
                store.step(Partition, |store| Ok(store.fields().sown())).unwrap_or(0)
            ),
        ]
        .join(" | ")
    }

    /// docs/spec/sync/remote.yaml, Tabled
    #[must_use]
    pub fn retire(mut self, names: &mut dyn Namer) -> Operations {
        self.rows.retire(names);
        let mut operations = self.session.ops;
        operations.retire();
        operations
    }

    /// docs/spec/sync/peers.yaml, Landed
    pub fn rooms(&mut self) -> Vec<(String, String, Vec<u8>)> {
        self.rows.rooms()
    }

    /// docs/spec/mutations/online.yaml, Woken
    #[must_use]
    pub fn page_stand(&self, page: &str) -> storage::PageStand {
        self.rows.page_stand(page)
    }

    /// docs/spec/mutations/online.yaml, Woken
    #[must_use]
    pub fn unconfirmable(&self) -> bool {
        self.rows.unconfirmable()
    }

    /// docs/spec/mutations/online.yaml, Woken
    pub fn woken_moved(&mut self) -> bool {
        self.rows.woken.take()
    }

    /// docs/spec/sync/pages.yaml, `CatchUp`
    #[must_use]
    pub fn awake(&self, key: &str) -> bool {
        self.rows.awake(key)
    }

    /// docs/spec/sync/peers.yaml, Answered
    #[must_use]
    pub fn covers(&self, key: &str) -> bool {
        self.rows.covers(key)
    }

    /// docs/spec/queries/watches.yaml, Upgraded
    #[must_use]
    pub fn current(&self, key: &str) -> bool {
        self.rows.current(key)
    }

    /// docs/spec/sync/remote.yaml, Turn; docs/spec/sync/frames.yaml, Credit
    #[must_use]
    pub fn credit(&self, socket: u32) -> bool {
        self.session.granted(socket)
    }

    /// docs/spec/sync/remote.yaml, Tabled
    #[must_use]
    pub const fn operations(&self) -> &Operations {
        &self.session.ops
    }

    /// docs/spec/sync/remote.yaml, Tabled
    pub const fn operations_mut(&mut self) -> &mut Operations {
        &mut self.session.ops
    }

    #[must_use]
    pub fn holds(&self, socket: u32) -> bool {
        matches!(
            self.session.link,
            session::Link::Dialed { socket: held, .. } | session::Link::Open { socket: held, .. }
                if held == socket
        )
    }

    /// docs/spec/sync/remote.yaml, Linked
    #[must_use]
    pub const fn connected(&self) -> bool {
        self.session.open()
    }

    /// docs/spec/sync/driver.yaml, Dial
    #[must_use]
    pub const fn renewing(&self) -> bool {
        self.session.renewing()
    }

    /// docs/spec/sync/remote.yaml, Linked
    #[must_use]
    pub const fn drops(&self) -> u32 {
        self.session.drops()
    }

    /// docs/spec/sync/remote.yaml, Linked
    #[must_use]
    pub fn last_close_reason(&self) -> &str {
        &self.session.last_close_reason
    }

    /// docs/spec/sync/remote.yaml, Called
    #[must_use]
    pub fn inflight(&self) -> (usize, usize, Option<f64>) {
        let base = &self.session.base;
        (base.inflight(), base.actions(), base.oldest())
    }

    /// docs/spec/sync/remote.yaml, Counted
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

    /// docs/spec/sync/remote.yaml, Counted
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn stale(&self) -> usize {
        self.session.ops.stale
    }

    /// docs/spec/sync/remote.yaml, Ended
    #[must_use]
    pub const fn ended(&self) -> bool {
        matches!(self.run, Run::Closed(_))
    }

    pub const fn interrupted(&self) -> bool {
        matches!(self.run, Run::Unread(_) | Run::Resumed(_))
    }

    pub fn unread(&mut self) -> Option<storage::StorageError> {
        let Run::Unread(work) = &self.run else {
            return None;
        };
        let storage::Owed::Again { first, .. } = &work.next else {
            return None;
        };
        let error = first.clone();
        if let Run::Unread(work) = std::mem::replace(&mut self.run, Run::Live) {
            self.run = Run::Resumed(work);
        }
        Some(error)
    }

    pub fn resume(&mut self, turn: Turn<'_>) {
        let Turn { now, names } = turn;
        if !matches!(self.run, Run::Resumed(_)) {
            return;
        }
        if let Run::Resumed(work) = std::mem::replace(&mut self.run, Run::Live) {
            self.session.clock = now;
            let jobs = self.session.store.jobs();
            self.drive(names, work.next, work.tick, jobs);
        }
    }

    const fn live(&self) -> bool {
        matches!(self.run, Run::Live)
    }

    /// docs/spec/sync/auth/switch.yaml, Paused
    const fn authenticating(&self) -> bool {
        !matches!(self.identity, Identity::Accepted)
    }

    /// docs/spec/sync/replication.yaml, Mismatch
    const fn mismatched(&self) -> bool {
        matches!(
            self.identity,
            Identity::Paused {
                mismatched: true,
                ..
            } | Identity::Unaccepted {
                mismatched: true,
                ..
            }
        )
    }

    /// docs/spec/sync/remote.yaml, Clocked
    #[must_use]
    pub fn wake(&self) -> Option<Wake> {
        if !self.live() {
            return None;
        }
        let reconnect = self.session.ops.reconnect.at().map(|at| Wake {
            at,
            cause: Cause::Reconnect,
        });
        let silence = self.session.silence_at().map(|at| Wake {
            at,
            cause: Cause::Silence,
        });
        let refresh = self.session.refetch_at().map(|at| Wake {
            at,
            cause: Cause::Refresh,
        });
        Wake::min(Wake::min(reconnect, silence), refresh)
    }

    /// docs/spec/sync/remote.yaml, Clocked
    pub fn due(&mut self, turn: Turn<'_>) {
        let Turn { now, names } = turn;
        if !self.live() {
            return;
        }
        if self.session.silent_due(now) {
            self.event(names, now, Event::Due(Cause::Silence));
        }
        if self.live() && self.session.ops.reconnect.due(now) {
            self.event(names, now, Event::Due(Cause::Reconnect));
        }
        if self.live()
            && self
                .session
                .refetch_at()
                .is_some_and(|at| at <= now.mono_ms())
        {
            self.event(names, now, Event::Due(Cause::Refresh));
        }
        // docs/spec/storage/durability.md, Sent
        if self.live() && self.pushes.synced(&self.session).unwrap_or(true) {
            self.event(names, now, Event::Due(Cause::Scheduled));
        }
    }

    /// docs/spec/storage/durability.md, Sent
    #[must_use]
    pub const fn syncing(&self) -> bool {
        self.pushes.syncing()
    }

    /// docs/spec/sync/remote.yaml, Clocked
    pub fn queued(&mut self, now: value::Time, waiting: bool) {
        self.session.queued(waiting, now);
    }

    /// docs/spec/sync/remote.yaml, Turn, Ended
    pub fn input(&mut self, turn: Turn<'_>, input: Input<'_>) {
        let Turn { now, names } = turn;
        self.event(names, now, Event::Input(input));
    }

    fn event(&mut self, names: &mut dyn Namer, now: value::Time, event: Event<'_>) {
        self.session.clock = now;
        if self.interrupted() {
            return;
        }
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
                    Run::Closed(Closure::Fenced(calls)),
                ) => calls.push(call),
                // docs/spec/storage/close.md, Settled
                (
                    Input::Call {
                        call,
                        command: Command::Close,
                    },
                    Run::Closed(Closure::Ended(Ok(()))),
                ) => self.answer(call, Ok(Answered::Done)),
                (Input::Uploaded { op, result }, run) => {
                    let Run::Closed(closing) = std::mem::replace(run, Run::Live) else {
                        return;
                    };
                    let jobs = self.session.store.jobs();
                    self.advance(
                        names,
                        Next::Late(op, result, closing),
                        RemoteTick::default(),
                        jobs,
                    );
                }
                (Input::Call { call, .. }, run) => {
                    let error = match run {
                        Run::Closed(Closure::Ended(Err(exit))) => RemoteError::Exited(exit.clone()),
                        _ => RemoteError::Closed,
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
        let mut next = Next::Turn;
        let taken = self.take(event, &mut tick, &mut next);
        if linked && !self.session.linked() {
            self.downloads.abandon(&mut self.session);
        }
        match taken {
            Ok(()) if self.live() => self.advance(names, next, tick, store_jobs_before),
            Ok(()) => {}
            Err(error) => self.failed_step(&error, tick, store_jobs_before),
        }
    }

    fn advance(&mut self, names: &mut dyn Namer, next: Next, tick: RemoteTick, jobs: usize) {
        self.drive(names, storage::Owed::Fresh(next), tick, jobs);
    }

    fn handle(
        &mut self,
        names: &mut dyn Namer,
        next: &mut Next,
        tick: &mut RemoteTick,
    ) -> RemoteResult<Option<Next>> {
        match *next {
            // docs/spec/sync/auth/switch.yaml, Paused
            Next::Upload(op, ref reply) => {
                let hold =
                    !matches!(self.identity, Identity::Unaccepted { .. }) && !self.mismatched();
                self.uploads
                    .uploaded(&mut self.session, op, reply, hold)
                    .map(|settled| Some(settled.map_or(Next::Turn, Next::Settled)))
            }
            Next::Settled(ref settled) => self
                .uploads
                .settled(&mut self.session, settled, tick)
                .map(|end| Some(if end { Next::EndUpload } else { Next::Turn })),
            Next::EndUpload => self.uploads.ended(&self.session).map(|()| Some(Next::Turn)),
            Next::Late(op, ref reply, _) => self.late(op, reply).map(|()| None),
            Next::Frame(ref mut received, ref mut logs) => self.received(received, logs).map(Some),
            Next::Refresh => self.refreshed().map(|()| Some(Next::Stamp)),
            Next::Authenticate(call) => self
                .session
                .identity(call, false)
                .map(|()| Some(Next::Turn)),
            Next::Transition => Ok(Some(self.transition())),
            Next::Subscriber(subscriber, waiter, parked) => self
                .subscriber(names, subscriber, waiter, parked, tick)
                .map(Some),
            Next::Stood(waiter, ref result) => self
                .session
                .stood()
                .map(|()| Some(Self::continued_step(waiter, result.clone()))),
            Next::Adopt(call, ref result) => self.adopt(call, result).map(Some),
            Next::Accept(call, ref accepted, leaving) => {
                let answer = self
                    .session
                    .identity_adopt(accepted)
                    .map(|()| (**accepted).clone());
                self.accept(call, answer, leaving).map(Some)
            }
            Next::Continued(waiter, ref result) => self
                .continued(names, waiter, result.clone(), None, tick)
                .map(|()| Some(Next::Transition)),
            Next::Parked(ref mut held) => self
                .unpark(names, held, tick)
                .map(|()| Some(Next::Transition)),
            Next::Routed((waiter, ref result, at)) => self
                .continued(names, waiter, result.clone(), at, tick)
                .map(|()| Some(Next::Stamp)),
            Next::Stamp => self.stamp().map(|()| Some(Next::Turn)),
            Next::Identity(call) => self.session.identity_read(call).map(|()| Some(Next::Turn)),
            Next::Connected(socket, ref result) => self
                .opened(socket, result.clone(), tick)
                .map(|()| Some(Next::Turn)),
            Next::Downloaded(op, ref result) => self
                .downloads
                .downloaded(&mut self.session, op, result, tick)
                .map(|()| Some(Next::Turn)),
            Next::Call(call, ref mut command) => self.call(names, call, command, tick).map(Some),
            Next::Turn => self.turn(names, tick).map(Some),
            Next::Queue { fenced, landed } => self
                .queue_changed_results(names, tick, fenced, landed)
                .map(Some),
            Next::Held(dispatch) => self
                .pushes
                .held_turn(
                    &mut self.session,
                    &mut self.pulls.paged,
                    tick,
                    &mut self.rows.seats,
                )
                .map(|()| Some(Next::Keyed(dispatch))),
            Next::Keyed(dispatch) => self.keyed(tick).map(|()| Some(Next::Fields(dispatch))),
            Next::Fields(dispatch) => self
                .fields(names, tick, dispatch)
                .map(|()| Some(Next::Flush)),
            Next::Flush => self.flush(tick).map(|()| Some(Next::Release)),
            Next::Release => self.tick_release(names, tick).map(|()| None),
        }
    }

    fn drive(
        &mut self,
        names: &mut dyn Namer,
        mut owed: storage::Owed<Next>,
        mut tick: RemoteTick,
        jobs: usize,
    ) {
        loop {
            let next = match &mut owed {
                storage::Owed::Fresh(input) | storage::Owed::Again { input, .. } => input,
            };
            let result = self.handle(names, next, &mut tick);
            match result {
                Ok(None) if matches!(next, Next::Late(..)) => {
                    if let Next::Late(_, _, closing) = std::mem::replace(next, Next::Turn) {
                        self.run = Run::Closed(closing);
                        self.closed();
                    }
                    return;
                }
                Ok(_) if !self.live() => return,
                Ok(Some(step)) => owed = storage::Owed::Fresh(step),
                Ok(None) => break,
                Err(error) => {
                    let closing = match next {
                        Next::Late(_, _, closing) => Some(closing.clone()),
                        Next::Call(call, Command::Close) => Some(Closure::Fenced(vec![*call])),
                        _ => None,
                    };
                    let error = match error {
                        RemoteError::Storage(error) => match owed.unread(error) {
                            Ok(next) => {
                                self.session.record_store_jobs(&mut tick, jobs);
                                self.run = Run::Unread(Box::new(Interrupted { next, tick }));
                                return;
                            }
                            Err(first) => RemoteError::Storage(first),
                        },
                        other => other,
                    };
                    if let Some(closing) = closing {
                        self.run = Run::Closed(closing);
                    }
                    return self.failed_step(&error, tick, jobs);
                }
            }
        }
        self.session.record_store_jobs(&mut tick, jobs);
        self.answer_pulls(tick.pending.as_ref());
        self.observe(tick);
        self.land();
        self.waits();
    }

    fn failed_step(&mut self, error: &RemoteError, mut tick: RemoteTick, store_jobs_before: usize) {
        // docs/spec/sync/remote.yaml, Ended
        self.session.record_store_jobs(&mut tick, store_jobs_before);
        self.observe(tick);
        // docs/spec/sync/auth/switch.yaml, Ends
        let ended = if self.session.store.moved() {
            Ok(())
        } else {
            Err(RemoteExit::from(error))
        };
        self.finish(ended);
    }

    fn late(&mut self, op: OpId, reply: &Result<RemoteUploadReply, String>) -> RemoteResult<()> {
        if let Some(posted) = self.session.ops.post(op)? {
            self.session
                .store
                .step(crate::store::Access::Session, |store| {
                    Ok(posted.settle(
                        store,
                        reply
                            .as_ref()
                            .map(|r| (r.status, r.body.as_str()))
                            .map_err(String::as_str),
                        false,
                        self.session.clock.now_ms(),
                    )?)
                })?;
            self.session.ops.posted(op);
        }
        Ok(())
    }

    /// docs/spec/storage/close.md, Settled; docs/spec/sync/remote.yaml, Ended
    pub fn panicked(&mut self, exit: RemoteExit) {
        match self.run {
            Run::Live | Run::Unread(_) | Run::Resumed(_) | Run::Closed(Closure::Fenced(_)) => {
                self.finish(Err(exit));
            }
            Run::Closed(Closure::Ended(_)) => {}
        }
    }

    /// docs/spec/sync/remote.yaml, Clocked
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
            Cause::Refresh => self.session.refetch()?,
            Cause::Scheduled => {}
        }
        Ok(())
    }

    fn take(
        &mut self,
        event: Event<'_>,
        tick: &mut RemoteTick,
        next: &mut Next,
    ) -> RemoteResult<()> {
        let input = match event {
            Event::Input(input) => input,
            Event::Due(cause) => return self.fire(cause, tick),
            Event::Listed => return Ok(()),
            Event::Keyed(key) => {
                return self
                    .session
                    .store
                    .step(Partition, |store| Ok(store.replica().keyed(key)?));
            }
        };
        match input {
            Input::Call { call, command } => *next = Next::Call(call, command),
            Input::Connected { socket, result } => {
                if !self.session.ops.socket(socket)? {
                    return Ok(());
                }
                *next = Next::Connected(socket, result);
            }
            Input::Frame { socket, text } => {
                if !self.session.ops.socket(socket)? {
                    return Ok(());
                }
                self.session.taken(socket);
                let received = self.session.frame(socket, text, tick);
                self.session.refetch()?;
                *next = Next::Frame(received, self.heard());
            }
            Input::Closed {
                socket,
                reason,
                code,
            } => {
                if !self.session.ops.socket(socket)? {
                    return Ok(());
                }
                // docs/spec/sync/auth/switch.yaml, Dropped
                if self.session.closed(socket, reason, code) {
                    tick.connected = Some(false);
                }
            }
            Input::Token { op, result } => {
                match self.session.ops.complete(op, Completion::Token)? {
                    Some(Host::Link) => self.session.token(op, result)?,
                    Some(Host::Refetch) => {
                        if self.session.refetched(op, result) {
                            self.pause();
                            self.identify()?;
                        }
                    }
                    // docs/spec/runtime/kernel.yaml, Admitted
                    Some(Host::Identity {
                        call,
                        forced: false,
                    }) if session::unnamed(&result) => {
                        self.session.identity(call, true)?;
                    }
                    Some(Host::Identity { call, .. }) => match result {
                        Ok(token) => {
                            self.session.identity_token(token);
                            *next = Next::Identity(call);
                        }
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
                        Host::Socket | Host::Fetch { .. } | Host::Lent(_) | Host::Admission { .. },
                    )
                    | None => {}
                }
            }
            Input::Uploaded { op, result } => {
                *next = Next::Upload(op, result);
            }
            Input::Downloaded { op, result } => {
                if self
                    .session
                    .ops
                    .complete(op, Completion::Download)?
                    .is_some_and(|host| matches!(host, Host::Fetch { .. }))
                {
                    *next = Next::Downloaded(op, result);
                }
            }
            Input::Network(up) => self.reach(up, tick)?,
            Input::Resumed => self.session.resumed()?,
        }
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Clocked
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

    /// docs/spec/sync/remote.yaml, Called
    fn unreachable(&mut self) {
        if !matches!(
            self.session.link,
            session::Link::Down {
                why: session::Down::Failed(_) | session::Down::Unreachable,
                ..
            }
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

    /// docs/spec/sync/remote.yaml, Called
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

    /// docs/spec/sync/remote.yaml, Linked, Retried
    fn reconnected(&mut self, offline: bool, tick: &mut RemoteTick) -> RemoteResult<()> {
        tick.connected = Some(true);
        tick.reconnected = true;
        self.rows.reconnected(&self.pulls.scope);
        self.pushes.rebind();
        self.uploads.rebind();
        self.hosted.rebind(&mut self.session);
        if offline {
            self.retry();
        }
        if self.reset.owed() && self.session.ops.reading() {
            self.session.reset()?;
            self.reset = self.reset.sent();
        }
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Retried
    fn retry(&mut self) {
        self.session.ops.reconnect.fired();
        self.attach.fired();
        self.pushes.retry.fired();
        self.uploads.retry();
        self.downloads.retry();
    }

    fn call(
        &mut self,
        names: &mut dyn Namer,
        call: u64,
        command: &mut Command,
        tick: &mut RemoteTick,
    ) -> RemoteResult<Next> {
        match command {
            Command::Pull { local_progress } => {
                self.require_attempts_resolved(names)?;
                self.session.need()?;
                // docs/spec/sync/remote.yaml, Owed
                if *local_progress {
                    self.uploads.owe();
                    self.pushes.keys.keyable();
                    #[cfg(feature = "counters")]
                    crate::keyless(false);
                }
                self.downloads.pulled();
                self.scopes.push_back(Scoped::Reconcile);
                self.pulled.push(call);
                // docs/spec/sync/remote.yaml, Turn
                self.last_observed_pending = None;
            }
            Command::Authenticate { provider } => {
                self.authenticate(call, *provider)?;
                return Ok(Next::Authenticate(call));
            }
            Command::Scope(scope) => self.queue(call, Scoped::Write(std::mem::take(scope))),
            Command::Wake(pages) => self.queue(call, Scoped::Wake(std::mem::take(pages))),
            Command::Action { path, args } => match path.parse::<UdfPath>() {
                Ok(path) => {
                    let request = self.session.base.action(
                        path,
                        SyncClient::serialize(std::mem::take(args)),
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
                let sent = if let Some((forwarding, witness)) = forward {
                    let Some(epoch) = self.names()? else {
                        self.hosted.unnamed(call);
                        return Ok(Next::Turn);
                    };
                    self.forward(path, args, forwarding, (*witness, &epoch))
                } else {
                    path.parse::<UdfPath>()
                        .map(|path| (path, std::mem::take(args)))
                };
                match sent {
                    Ok((path, args)) => {
                        Hosted::mutation(
                            &mut self.session,
                            call,
                            path,
                            args,
                            *request,
                            receipt.take(),
                        )?;
                        if forward.is_some() {
                            self.hosted.forwarded(call);
                        }
                    }
                    Err(error @ RemoteError::Storage(_)) => return Err(error),
                    Err(error) => self.answer(call, Err(error)),
                }
            }
            Command::Lookup { rows } => self.lookup(call, rows)?,
            Command::Subscribe { query, path, args } => {
                self.hosted
                    .subscribe(&mut self.session, *query, path, std::mem::take(args))?;
                self.answer(call, Ok(Answered::Done));
            }
            Command::Unsubscribe { query } => {
                self.hosted.unsubscribe(&mut self.session, *query);
                self.answer(call, Ok(Answered::Done));
            }
            Command::Close => {
                "ClientClose".clone_into(&mut self.session.last_close_reason);
                // docs/spec/storage/close.md, Settled
                // docs/spec/sync/pages.yaml, Held; docs/spec/sync/remote.yaml, Turn
                self.apply_scopes(names, None, tick)?;
                self.rows.conclude(&self.session)?;
                self.rows.clear(&mut self.session);
                self.rows.tell(&self.pulls.scope, tick);
                #[cfg(feature = "counters")]
                self.fault()?;
                self.session.flush()?;
                let observed = std::mem::take(tick);
                if self.should_observe(&observed) {
                    self.session.effects.push(Effect::Tick(observed));
                }
                self.run = Run::Closed(Closure::Fenced(vec![call]));
                self.finish(Ok(()));
            }
        }
        Ok(Next::Turn)
    }

    fn authenticate(&mut self, call: u64, provider: Option<u32>) -> RemoteResult<()> {
        self.pause();
        self.session.base.pause();
        self.reader = call;
        self.keyrings.restarted();
        for replaced in self.session.authenticate(call, provider)? {
            self.answer(replaced, Err(RemoteError::Closed));
        }
        Ok(())
    }

    /// docs/spec/sync/auth/switch.yaml, Paused
    fn pause(&mut self) {
        if let Identity::Accepted = self.identity {
            self.identity = Identity::Paused {
                held: Vec::new(),
                mismatched: false,
            };
        }
        self.pushes.rebind();
        self.uploads.rebind();
        self.hosted.rebind(&mut self.session);
        let lanes = self
            .session
            .ops
            .lanes()
            .filter(|(_, waiter)| !matches!(waiter, Waiter::Push | Waiter::Upload))
            .map(|(request, _)| request)
            .collect::<Vec<_>>();
        self.session.base.withhold(lanes);
    }

    /// docs/spec/sync/auth/switch.yaml, Refreshed
    fn refreshed(&mut self) -> RemoteResult<()> {
        self.pause();
        // docs/spec/sync/link.yaml, Requests
        self.unreachable();
        self.session.reopen()?;
        self.identify()
    }

    /// docs/spec/sync/auth/switch.yaml, `InPlace`
    fn identify(&mut self) -> RemoteResult<()> {
        if self.session.ops.asking() {
            return Ok(());
        }
        let waiting = self.session.ops.calls();
        if waiting.is_empty() {
            return self.session.identity_read(self.reader);
        }
        for (call, query) in waiting {
            if let Some(query) = query {
                self.session.base.unsubscribe(query);
            }
            self.session.identity_read(call)?;
        }
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Turn
    fn queue(&mut self, call: u64, scoped: Scoped) {
        self.scopes.push_back(scoped);
        self.answer(call, Ok(Answered::Done));
    }

    fn answer(&mut self, call: u64, answer: Result<Answered, RemoteError>) {
        self.session.effects.push(Effect::Answer { call, answer });
    }

    /// docs/spec/sync/reset.md, Pushed
    fn names(&self) -> RemoteResult<Option<storage::Epoch>> {
        let read = self.session.ops.watching();
        Ok(self
            .session
            .epoch()?
            .filter(|epoch| read || matches!(epoch, storage::Epoch::Named(_))))
    }

    /// docs/spec/sync/push.yaml, Forward
    fn forward(
        &self,
        function: &str,
        args: &mut ConvexArgs,
        forwarding: &Forward,
        (witness, epoch): (storage::Witness, &storage::Epoch),
    ) -> RemoteResult<(UdfPath, ConvexArgs)> {
        let session = &self.session;
        let replica = crate::push::ReplicaId::held(forwarding.replica)?;
        let next = session.store.step(Partition, |store| {
            let outbox = store.outbox();
            Ok(outbox.next(&forwarding.mutation, forwarding.replica)?)
        })?;
        let args = crate::push::Forward {
            partition: &forwarding.partition,
            replica: &replica,
            root: &session.root()?,
            runtime: &session.config.runtime,
            mutation: &forwarding.mutation,
            next,
            sends: match &forwarding.sends {
                Sends::Call => crate::push::Sent::Call {
                    crossed: witness.crossed(),
                    epoch,
                    function,
                    args: std::mem::take(args),
                },
                Sends::Refusal(refusal) => crate::push::Sent::Refusal(*refusal),
            },
        }
        .args();
        Ok((crate::protocol::push_function()?.into_udf_path(), args))
    }

    /// docs/spec/sync/remote.yaml, Turn
    fn answer_pulls(&mut self, pending: Option<&RemoteWork>) {
        for call in std::mem::take(&mut self.pulled) {
            let answer = Ok(Answered::Tick(RemoteTick {
                pending: pending.cloned(),
                ..RemoteTick::default()
            }));
            self.answer(call, answer);
        }
    }

    /// docs/spec/sync/remote.yaml, Ended
    fn finish(&mut self, ended: Result<(), RemoteExit>) {
        let fetched = self.downloads.end(&mut self.session);
        let released = self.uploads.abandon(&mut self.session);
        let released = fetched.and(released);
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
        let mut sent = self.session.ops.keyrings();
        sent.extend(self.session.borne.ended());
        self.keyrings.restarted();
        self.keyrings.ended(sent);
        let mismatched =
            matches!(&ended, Err(exit) if matches!(exit.ending, crate::Halt::Mismatch(_)));
        if ended.is_err() && !mismatched {
            // docs/spec/sync/remote.yaml, Ended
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
            (Ok(()), run @ Run::Closed(Closure::Fenced(_))) => {
                self.run = run;
                self.closed();
            }
            (ended, run) => {
                if let Run::Closed(Closure::Fenced(calls)) = run {
                    for call in calls {
                        let error = match &ended {
                            Ok(()) => RemoteError::Closed,
                            Err(exit) => RemoteError::Exited(exit.clone()),
                        };
                        self.answer(call, Err(error));
                    }
                }
                self.session.effects.push(Effect::Ended(ended.clone()));
                self.run = Run::Closed(Closure::Ended(ended));
            }
        }
    }

    /// docs/spec/sync/remote.yaml, Ended
    fn closed(&mut self) {
        let Run::Closed(Closure::Fenced(calls)) = &mut self.run else {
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
        self.run = Run::Closed(Closure::Ended(Ok(())));
    }

    /// docs/spec/sync/remote.yaml, Routed
    fn received(
        &mut self,
        received: &mut Received,
        logs: &mut VecDeque<(Route, crate::sync::Logged)>,
    ) -> RemoteResult<Next> {
        while let Some((route, _)) = logs.front_mut() {
            if let Route::Record { mutation, worker } = route {
                *worker = self.session.store.step(Partition, |store| {
                    Ok(store.remote().envelope().author(mutation)?)
                })?;
            }
            if let Some((route, logged)) = logs.pop_front() {
                self.session.effects.push(Effect::Log { route, logged });
            }
        }
        Ok(match std::mem::replace(received, Received::Nothing) {
            Received::Answered(answered) => self.route(answered),
            Received::Transition => {
                if let Some(refused) = self.session.contract_refused() {
                    return Err(refused);
                }
                Next::Transition
            }
            Received::Refused => Next::Refresh,
            Received::Nothing => Next::Stamp,
        })
    }

    /// docs/spec/sync/hosted.yaml, Printed
    fn heard(&mut self) -> VecDeque<(Route, crate::sync::Logged)> {
        let mut logs = VecDeque::new();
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
                    (_, Some(mutation), _) => Route::Record {
                        mutation,
                        worker: None,
                    },
                    (Some(Waiter::Mutation { call } | Waiter::Action { call }), None, _) => {
                        Route::Call(call)
                    }
                    (_, None, Some(page)) => Route::Page(page),
                    _ if !queries.is_empty() => Route::Queries(queries.clone()),
                    _ => continue,
                };
                logs.push_back((route, named.logged));
            }
        }
        logs
    }

    /// docs/spec/sync/remote.yaml, Tabled
    fn route(&mut self, answered: Response) -> Next {
        let at = answered.ts;
        let Some(waiter) = self.session.ops.answered(answered.request_id) else {
            return Next::Stamp;
        };
        let refused = self.session.base.refused(answered.request_id);
        if refused.is_none() && matches!(waiter, Waiter::Push) {
            self.rows.pushed(answered.ts);
        }
        if let Waiter::Mutation { call } = waiter {
            self.hosted
                .answered(&mut self.session, call, answered.result, answered.ts);
            return Next::Stamp;
        }
        if let Some((path, args)) = refused {
            // docs/spec/sync/push.yaml, Resent
            if matches!(waiter, Waiter::Push) {
                self.pushes.held(&mut self.session);
            }
            self.session.ops.hold(waiter, path, args);
            return Next::Stamp;
        }
        Next::Routed((waiter, answered.result, at))
    }

    /// docs/spec/sync/replication.yaml, Unaccepted
    fn identified(
        &mut self,
        subscriber: crate::sync::SubscriberId,
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        let unaccepted = self
            .session
            .base
            .latest_results()
            .get(&subscriber)
            .is_none_or(|result| Session::identity_answer(result).is_err());
        self.identity = match std::mem::replace(&mut self.identity, Identity::Accepted) {
            Identity::Paused { held, mismatched } | Identity::Unaccepted { held, mismatched }
                if unaccepted =>
            {
                Identity::Unaccepted { held, mismatched }
            }
            Identity::Paused { held, mismatched } | Identity::Unaccepted { held, mismatched } => {
                Identity::Paused { held, mismatched }
            }
            Identity::Accepted => Identity::Accepted,
        };
        if unaccepted {
            self.pushes.forget(&mut self.session, tick)?;
        }
        Ok(())
    }

    /// docs/spec/sync/reset.md, Epoch, Denied
    fn moved(
        session: &Session,
        pushes: &mut PushLane,
        result: Option<&FunctionResult>,
        tick: &mut RemoteTick,
    ) -> RemoteResult<Stands> {
        let stands = session.epoch_stands(result)?;
        if !matches!(stands, Stands::Held) {
            pushes.denied(session, result, tick)?;
        }
        Ok(stands)
    }

    /// docs/spec/sync/remote.yaml, Tabled
    fn transition(&mut self) -> Next {
        let pages = !self.authenticating() && self.rows.reaches(&self.session);
        let results = self.session.base.latest_results();
        if let Some((subscriber, waiter)) = self.session.ops.unparked(results) {
            return Next::Subscriber(subscriber, waiter, true);
        }
        if let Some((subscriber, waiter)) = self.session.ops.ready(results, pages) {
            return Next::Subscriber(subscriber, waiter, false);
        }
        self.hosted.transitioned(&mut self.session);
        Next::Stamp
    }

    fn subscriber(
        &mut self,
        names: &mut dyn Namer,
        subscriber: crate::sync::SubscriberId,
        waiter: Waiter,
        parked: bool,
        tick: &mut RemoteTick,
    ) -> RemoteResult<Next> {
        let identity = matches!(
            waiter,
            Waiter::Identity { .. } | Waiter::Stamp | Waiter::Epoch
        );
        if matches!(waiter, Waiter::Identity { .. }) {
            self.identified(subscriber, tick)?;
        }
        let results = self.session.base.latest_results();
        if identity && Session::reset_named(results.get(&subscriber)) {
            let stamp = results.stamp(&subscriber).unwrap_or_default();
            let stalled = Session::stalled(results.get(&subscriber));
            let waiter = if matches!(waiter, Waiter::Epoch) {
                Waiter::Stamp
            } else {
                waiter
            };
            self.reset_read(parked, stalled)?;
            self.session.ops.park(subscriber, waiter, stamp);
            return Ok(Next::Transition);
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
                return Ok(Next::Transition);
            }
            if let Some(mismatch) = Session::mismatched(results.get(&subscriber)) {
                let stamp = results.stamp(&subscriber).unwrap_or_default();
                self.session.ops.park(subscriber, waiter, stamp);
                if let Identity::Paused { mismatched, .. }
                | Identity::Unaccepted { mismatched, .. } = &mut self.identity
                {
                    *mismatched = true;
                }
                self.answer(call, Err(mismatch));
                return Ok(Next::Transition);
            }
        } else if identity && let Some(mismatch) = Session::mismatched(results.get(&subscriber)) {
            return Err(mismatch);
        }
        if identity {
            let result = results.get(&subscriber);
            match Self::moved(&self.session, &mut self.pushes, result, tick)? {
                Stands::Held => {}
                Stands::Moved => return Err(RemoteError::Epoch),
                Stands::Foreign => {
                    self.session.ops.foreign();
                    return Err(RemoteError::Epoch);
                }
            }
        }
        // docs/spec/sync/reset.md, Identity, Adopted
        let kept = identity && !self.session.ops.watching();
        // docs/spec/sync/pages.yaml, Subscribed
        if matches!(waiter, Waiter::Page | Waiter::Open { .. }) {
            let failed = results
                .get(&subscriber)
                .filter(|result| !matches!(result, FunctionResult::Value(_)))
                .cloned();
            if let Some(failed) = failed {
                let stamp = results.stamp(&subscriber).unwrap_or_default();
                self.rows.read_failed(
                    &mut self.session,
                    names,
                    &mut self.pulls,
                    &failed,
                    (waiter.front(), (subscriber, stamp)),
                    tick,
                )?;
                return Ok(Next::Transition);
            }
        }
        let result = if kept {
            let stamp = results.stamp(&subscriber).unwrap_or_default();
            let result = results.get(&subscriber).cloned();
            self.session.ops.park(subscriber, Waiter::Epoch, stamp);
            if let Some(result) = result {
                return Ok(Next::Stood(waiter, result));
            }
            None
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
        Ok(result.map_or(Next::Transition, |result| {
            Self::continued_step(waiter, result)
        }))
    }

    /// docs/spec/fields/sealed.yaml, Looked
    fn lookup(&mut self, call: u64, rows: &[(String, String)]) -> RemoteResult<()> {
        let asked = rows
            .iter()
            .map(|(table, row)| {
                crate::codec::Object::default()
                    .text("table", table)
                    .text("rowId", row)
                    .finish()
            })
            .collect();
        let args = crate::codec::Object::default()
            .text("kind", "lookup")
            .value("rows", Value::Array(asked))
            .request();
        let count = u32::try_from(rows.len()).unwrap_or(u32::MAX);
        self.session.query(
            Waiter::Lookup { call, count },
            crate::protocol::pull_function()?,
            args,
        )?;
        Ok(())
    }

    /// docs/spec/fields/sealed.yaml, Looked
    fn looked(
        &mut self,
        call: u64,
        count: u32,
        result: &FunctionResult,
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        let FunctionResult::Value(value) = result else {
            if let Some(error) = session::contract_failure(storage::WIRE_ENDPOINT_PULL, result) {
                return Err(error);
            }
            let failure = session::function_result_error(storage::WIRE_ENDPOINT_PULL, result);
            tick.notice(failure.cause());
            self.answer(call, Err(failure));
            return Ok(());
        };
        let looked = crate::fields::Spans::exact(value.bytes(), "lookup answer", &["looked"])?
            .array("looked")?;
        if looked.len() != usize::try_from(count).unwrap_or(usize::MAX) {
            return Err(RemoteError::protocol(
                "a lookup answer names another count of rows",
            ));
        }
        let named = looked
            .into_iter()
            .map(|named| match Value::decode(named) {
                Ok(Value::String(lineage)) => Ok(Named::Lineage(lineage)),
                Ok(Value::Null) => Ok(Named::Unnamed),
                Ok(refused @ Value::Object(_)) => match refused.get("refused") {
                    Some(Value::String(words)) => Ok(Named::Refused(words.clone())),
                    _ => Err(RemoteError::protocol("a lookup answer names a non-id")),
                },
                _ => Err(RemoteError::protocol("a lookup answer names a non-id")),
            })
            .collect::<RemoteResult<Vec<_>>>()?;
        self.answer(call, Ok(Answered::Looked(named)));
        Ok(())
    }

    fn continued_step(waiter: Waiter, result: FunctionResult) -> Next {
        match waiter {
            Waiter::Identity { call } => Next::Adopt(call, result),
            _ => Next::Continued(waiter, result),
        }
    }

    fn stamp(&mut self) -> RemoteResult<()> {
        if self.session.base.reset_refused() && !self.session.ops.reading() {
            self.session.stamp()?;
        }
        Ok(())
    }

    fn unpark(
        &mut self,
        names: &mut dyn Namer,
        held: &mut VecDeque<Parked>,
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        while let Some((waiter, result, at)) = held.front() {
            self.continued(names, *waiter, result.clone(), *at, tick)?;
            held.pop_front();
        }
        Ok(())
    }

    fn continued(
        &mut self,
        names: &mut dyn Namer,
        waiter: Waiter,
        result: FunctionResult,
        at: Option<Timestamp>,
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        match (&mut self.identity, waiter) {
            // docs/spec/sync/remote.yaml, Identified
            (Identity::Unaccepted { .. }, Waiter::Push) => return Ok(()),
            (Identity::Unaccepted { held, .. }, Waiter::Seed { .. } | Waiter::Upload)
            | (Identity::Paused { held, .. }, Waiter::Seed { .. }) => {
                held.push((waiter, result, at));
                return Ok(());
            }
            _ => {}
        }
        match waiter {
            Waiter::Push => {
                self.pushes.answered(result, at);
                // docs/spec/sync/keys.yaml, Borne
                let landed = self.session.borne.landed();
                self.keyrings.unanswered(landed);
            }
            Waiter::Page | Waiter::Open { .. } => {
                self.rows.answered(
                    &mut self.session,
                    names,
                    &mut self.pulls,
                    &result,
                    waiter.front(),
                    tick,
                )?;
            }
            Waiter::Seed { open } => {
                let unprinted = self.pulls.feeds.opened(
                    &mut self.session,
                    open,
                    result,
                    (tick, &mut self.rows.ungranted),
                )?;
                self.rows.unprint(names, &unprinted);
            }
            Waiter::Lookup { call, count } => self.looked(call, count, &result, tick)?,
            Waiter::Upload => {
                let next = !self.replay.fenced();
                self.uploads
                    .answered(&mut self.session, result, next, tick)?;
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
            // docs/spec/sync/remote.yaml, Identified
            Waiter::Stamp | Waiter::Epoch if self.authenticating() => {}
            Waiter::Stamp | Waiter::Epoch => {
                self.pushes.resend(&mut self.session)?;
                self.hosted.stood(&mut self.session);
            }
            Waiter::Identity { .. } => {
                return Err(RemoteError::protocol(
                    "a mutation answer names an identity query",
                ));
            }
        }
        Ok(())
    }

    fn adopt(&mut self, call: u64, result: &FunctionResult) -> RemoteResult<Next> {
        let (accepted, deployment) = match Session::identity_answer(result) {
            Ok(answer) => answer,
            Err(error) => return self.accept(call, Err(error), false),
        };
        let leaving = self.session.store.leaves(&accepted.identity_key)?;
        if leaving {
            self.uploads.abandon(&mut self.session)?;
        }
        match self.session.deployment(&deployment) {
            Ok(()) => Ok(Next::Accept(call, Box::new(accepted), leaving)),
            Err(error) => self.accept(call, Err(error), leaving),
        }
    }

    fn accept(
        &mut self,
        call: u64,
        answer: RemoteResult<AcceptedIdentity>,
        leaving: bool,
    ) -> RemoteResult<Next> {
        if let Err(RemoteError::Storage(error)) = &answer
            && !error.refuses()
            && !matches!(error, storage::StorageError::CommitIndeterminate(_))
        {
            return Err(error.clone().into());
        }
        // docs/spec/sync/auth/switch.yaml, Ends
        if leaving {
            if let Identity::Paused { held, .. } | Identity::Unaccepted { held, .. } =
                &mut self.identity
            {
                held.clear();
            }
            let ended = answer.as_ref().map(|_| ()).map_err(RemoteExit::from);
            self.answer(call, answer.map(Answered::Identity));
            self.finish(ended);
            return Ok(Next::Parked(VecDeque::new()));
        }
        if answer.is_ok() {
            self.pushes.resend(&mut self.session)?;
        }
        self.attach = if answer.is_ok() {
            Retry::Clear
        } else {
            Retry::Backoff
        };
        let accepted = answer.is_ok();
        self.answer(call, answer.map(Answered::Identity));
        // docs/spec/mutations/admission.yaml, Unbound
        if accepted {
            self.pushes.rebind();
            self.uploads.rebind();
            self.hosted.rebind(&mut self.session);
            self.hosted.stood(&mut self.session);
        }
        if accepted
            && let Identity::Paused { held, .. } | Identity::Unaccepted { held, .. } =
                std::mem::replace(&mut self.identity, Identity::Accepted)
        {
            if !self.session.refused() {
                self.session.base.resume();
            }
            return Ok(Next::Parked(held.into()));
        }
        Ok(Next::Parked(VecDeque::new()))
    }

    /// docs/spec/sync/reset.md, Begin
    fn reset_read(&mut self, parked: bool, stalled: bool) -> RemoteResult<()> {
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

    /// docs/spec/sync/reset.md, Begin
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

    /// docs/spec/sync/pages.yaml, Rewritten
    pub fn unprint(&mut self, turn: Turn<'_>, unprinted: &[(String, [u8; 8])]) {
        let Turn { names, .. } = turn;
        self.rows.unprint(names, unprinted);
    }

    /// docs/spec/sync/pages.yaml, Closed
    fn fields_turn(&mut self, names: &mut dyn Namer) -> RemoteResult<bool> {
        let through = self.through().map(i64::from);
        let rows = &self.rows;
        self.pulls.feeds.follow(
            &mut self.session,
            through,
            &|page| rows.awake(page),
            &|at| rows.tails.naming_place(at).is_some(),
        )?;
        let followed = &self.pulls.feeds.followed;
        let moved = !followed.moved.is_empty();
        self.rows.unprint(names, &followed.unprinted);
        for at in &followed.reopened {
            self.rows.tails.stalled(at);
        }
        self.rows
            .followed(&mut self.session, names, &followed.pages)?;
        self.rows.unlinger(
            &mut self.session,
            names,
            &mut self.pulls.paged,
            &followed.moved,
        )?;
        for at in &followed.owing {
            self.rows.owed_field(&mut self.session, names, at)?;
        }
        self.pulls.feeds.followed = feeds::Followed::default();
        let rows = &self.rows;
        let mut relisted = Vec::new();
        for (place, named) in rows.tails.relisted() {
            if !named {
                self.session
                    .store
                    .step(Partition, |store| Ok(store.fields().unfollowed(place)?))?;
            }
            relisted.push(place.clone());
        }
        self.pulls
            .feeds
            .relist(&self.session, &relisted, &|page| rows.awake(page))?;
        self.rows.tails.checked();
        for (at, shown, more) in self.rows.tails.shown() {
            self.pulls.feeds.shown(&at, shown, more);
        }
        self.reread(names)?;
        self.reask(names)?;
        Ok(moved)
    }

    /// docs/spec/fields/feeds.yaml, Unrevoked, Durable
    fn reask(&mut self, names: &mut dyn Namer) -> RemoteResult<()> {
        self.rows.ungranted.append(&mut self.pulls.paged.ungranted);
        if self.authenticating()
            || self.rows.ungranted.is_empty()
            || !self.rows.quiet(&self.session)
        {
            return Ok(());
        }
        self.rows.reask(&mut self.session, names)
    }

    /// docs/spec/sync/driver.yaml, Follow; docs/spec/fields/log.yaml, Unshown
    fn unhanded(&mut self, names: &mut dyn Namer, tick: &mut RemoteTick) -> RemoteResult<bool> {
        if !self.session.open() || !self.rows.scoped() {
            return Ok(false);
        }
        self.rows.reckon(&self.session);
        let (row, waits) = match self.pushes.unhanded()? {
            None => return Ok(false),
            Some(held::Unhanded::Asks) => return Ok(true),
            Some(held::Unhanded::Waits(row, waits)) => (row, waits),
        };
        if let Waits::Unwaited | Waits::Spent = waits {
            let Some(newest) = self.rows.newest(&self.session) else {
                return Ok(false);
            };
            *waits = Waits::Owed(newest);
        }
        if let Waits::Owed(through) = *waits {
            if !self.rows.answered_by(through) {
                return Ok(false);
            }
            let key = (&*row.0, &*row.1);
            *waits = Waits::Reasked(self.rows.rouse_row(&mut self.session, names, key)?);
        }
        if let Waits::Reasked(through) = *waits
            && !self.rows.heard_by(through)
        {
            return Ok(false);
        }
        *waits = Waits::Spent;
        self.pushes.unshown(&self.session, tick, &row)?;
        Ok(true)
    }

    /// docs/spec/sync/driver.yaml, Follow; docs/spec/queries/watches.yaml, Late
    fn spent(&mut self) -> RemoteResult<bool> {
        if !self.session.open() || !self.rows.scoped() {
            return Ok(false);
        }
        self.rows.reckon(&self.session);
        let newest = self.rows.newest(&self.session);
        let rows = &self.rows;
        self.pushes
            .spend(&self.session, newest, &|through| rows.answered_by(through))
    }

    /// docs/spec/fields/merge.yaml, Holds
    fn held(&mut self, names: &mut dyn Namer, tick: &mut RemoteTick) -> RemoteResult<()> {
        self.pushes.held_turn(
            &mut self.session,
            &mut self.pulls.paged,
            tick,
            &mut self.rows.seats,
        )?;
        if self.pushes.keys.keyed() && !self.replay.fenced() {
            self.pushes.dispatch(&mut self.session, &self.rows, tick)?;
        }
        if self.fields_turn(names)? {
            self.settle_and_dispatch(names, tick)?;
        }
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Turn
    fn turn(&mut self, names: &mut dyn Namer, tick: &mut RemoteTick) -> RemoteResult<Next> {
        self.require_attempts_resolved(names)?;
        if self.mismatched() {
            return Ok(Next::Fields(false));
        }
        self.lanes(names, tick)
    }

    fn fields(
        &mut self,
        names: &mut dyn Namer,
        tick: &mut RemoteTick,
        dispatch: bool,
    ) -> RemoteResult<()> {
        let mismatched = self.mismatched();
        let released = !mismatched
            && !self.authenticating()
            && self.pushes.released(&self.session, &self.rows)?;
        if dispatch || released {
            self.settle_and_dispatch(names, tick)?;
        }
        self.unreachable();
        if !mismatched && self.fields_turn(names)? && !self.authenticating() {
            self.settle_and_dispatch(names, tick)?;
        }
        if mismatched || self.authenticating() {
            return Ok(());
        }
        // docs/spec/fields/merge.yaml, Holds
        if self.pushes.withholding() {
            self.held(names, tick)?;
        }
        if self.unhanded(names, tick)? {
            self.held(names, tick)?;
        }
        if self.spent()? {
            self.held(names, tick)?;
        }
        Ok(())
    }

    fn flush(&mut self, tick: &mut RemoteTick) -> RemoteResult<()> {
        let mismatched = self.mismatched();
        self.keyrings.closed(self.session.socket());
        if !mismatched && !self.authenticating() {
            self.directory.turn(&mut self.session, tick)?;
            self.keyrings.turn(&mut self.session)?;
            self.carries.turn(&mut self.session)?;
        }
        tick.sent += self.session.flush()?;
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Reread
    fn reread(&mut self, names: &mut dyn Namer) -> RemoteResult<()> {
        if self.authenticating() || !self.pulls.feeds.passing() || !self.rows.quiet(&self.session) {
            return Ok(());
        }
        let unbound = self
            .pulls
            .feeds
            .unbound(&self.session, &|key| self.rows.awake(key))?;
        let asks = unbound
            .into_iter()
            .map(|(page, table, row)| (page, vec![(table, row)]))
            .collect();
        self.rows.again(&mut self.session, names, asks)
    }

    /// docs/spec/sync/auth/switch.yaml, Paused; docs/spec/fields/feeds.yaml, Tail
    fn lanes(&mut self, names: &mut dyn Namer, tick: &mut RemoteTick) -> RemoteResult<Next> {
        let fenced = self.replay.fenced();
        let paused = self.authenticating();
        if !paused {
            self.settle_and_dispatch(names, tick)?;
            if self
                .scopes
                .iter()
                .any(|asked| !matches!(asked, Scoped::Reconcile))
                && self.fields_turn(names)?
            {
                self.settle_and_dispatch(names, tick)?;
            }
        }
        self.apply_scopes(names, Some(paused), tick)?;
        if paused {
            self.rows
                .advance(&mut self.session, names, &mut self.pulls, true, tick)?;
            self.rows.tell(&self.pulls.scope, tick);
            if !matches!(self.identity, Identity::Unaccepted { .. }) {
                self.settle(names, tick)?;
                if !self.replay.fenced() {
                    self.pushes.dispatch(&mut self.session, &self.rows, tick)?;
                    if self.uploads.owed() && !self.session.refused() {
                        self.uploads.drain(&mut self.session, tick)?;
                    }
                }
            }
            return Ok(Next::Fields(false));
        }
        Ok(Next::Queue {
            fenced,
            landed: false,
        })
    }

    fn keyed(&mut self, tick: &mut RemoteTick) -> RemoteResult<()> {
        if self.pushes.keys.keyed() && !self.replay.fenced() {
            self.pushes.dispatch(&mut self.session, &self.rows, tick)?;
        }
        if let Some(through) = self
            .session
            .results_ts
            .filter(|_| self.pulls.writes.pending.is_empty())
        {
            self.rows.confirm(&self.session, through)?;
        }
        if self.uploads.owed() && !self.replay.fenced() && !self.session.refused() {
            self.uploads.drain(&mut self.session, tick)?;
        }
        self.downloads.drain(&mut self.session, tick)?;
        for key in self.rows.landings(&self.pulls.scope) {
            tick.result(key);
        }
        self.rows.tell(&self.pulls.scope, tick);
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Staged
    fn queue_changed_results(
        &mut self,
        names: &mut dyn Namer,
        tick: &mut RemoteTick,
        fenced: bool,
        landed: bool,
    ) -> RemoteResult<Next> {
        self.rows
            .advance(&mut self.session, names, &mut self.pulls, false, tick)?;
        self.rows_fence_release();
        self.pulls.feeds.open_owed(&mut self.session)?;
        let Some(written) = self.pulls.write_next(&mut self.session)? else {
            return Ok(Next::Held(landed || (fenced && !self.replay.fenced())));
        };
        let moved = self.complete_write(names, written, tick)?;
        Ok(Next::Queue {
            fenced,
            landed: landed || moved,
        })
    }

    /// docs/spec/sync/remote.yaml, Staged
    fn rows_fence_release(&mut self) {
        if self.rows.scoped()
            && self.replay.fenced()
            && !self.pulls.writes.holds(rows::FENCE)
            && self.rows.pending().0 == 0
        {
            self.replay = self.replay.lifted();
        }
    }

    fn require_attempts_resolved(&mut self, names: &mut dyn Namer) -> RemoteResult<()> {
        self.resolve_attempts(names)?;
        self.pulls.feeds.restore(&self.session)
    }

    fn resolve_attempts(&mut self, names: &mut dyn Namer) -> RemoteResult<()> {
        let mut fenced = match self.replay {
            Replay::Unchecked => false,
            Replay::UncheckedFenced => true,
            Replay::Fenced | Replay::Open => return Ok(()),
        };
        self.rows.restore(&self.session, names, &mut self.pulls)?;
        let resolutions = self.session.store.step(Partition, |store| {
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
                    .discard(&mut self.session, names, &mut self.pulls, page_id)?;
                // docs/spec/sync/remote.yaml, Staged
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
            .step(Partition, |store| Ok(store.remote().pending().read()?))?;
        let (waiting, refused) = self.rows.pending();
        let lagging = self.pushes.lagging(&self.session, &self.rows.seats)?;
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

    /// docs/spec/sync/remote.yaml, Turn
    fn tick_release(&mut self, names: &mut dyn Namer, tick: &mut RemoteTick) -> RemoteResult<()> {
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
            self.settled_release(names, tick, through)?;
        }
        tick.pending = Some(self.pending_read()?);
        tick.stale = self.session.ops.stale;
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Turn
    fn observe(&mut self, tick: RemoteTick) {
        if self.should_observe(&tick) {
            self.session.effects.push(Effect::Tick(tick));
        }
        if let Some(socket) = self.session.grant() {
            self.session.effects.push(Effect::Receive { socket });
        }
    }

    /// docs/spec/sync/remote.yaml, Retried
    fn waits(&mut self) {
        let session = self.session.retrying();
        let retrying = session.is_some()
            || self.attach.waiting()
            || self.pushes.retry.waiting()
            || self.uploads.retrying()
            || self.downloads.retrying();
        if retrying {
            let close = session.unwrap_or(Close::Unknown);
            let session = &mut self.session;
            session
                .ops
                .reconnect
                .arm(session.clock, close, &mut session.entropy);
        }
        let failing = self.attach.failing()
            || self.pushes.retry.failing()
            || self.uploads.failing()
            || self.downloads.failing();
        if self.session.ops.reconnect.unsynced()
            && !retrying
            && !failing
            && self.session.open()
            && self.session.base.synced()
        {
            self.session.ops.reconnect.synced();
        }
    }

    /// docs/spec/sync/remote.yaml, Released
    fn settled_release(
        &mut self,
        names: &mut dyn Namer,
        tick: &mut RemoteTick,
        through: Timestamp,
    ) -> RemoteResult<()> {
        if self.settled == Settled::Released {
            return Ok(());
        }
        let through = i64::from(through);
        loop {
            let rows = &self.rows;
            let dormant = |subscription: &str| rows.dormant(subscription);
            let (released, remaining, full) = self.session.store.step(Partition, move |store| {
                Ok(store
                    .remote()
                    .settled()
                    .release(through, SETTLED_BATCH, &dormant)?)
            })?;
            self.rows.unprint(names, &released.unprinted);
            self.settled = if remaining {
                Settled::Kept
            } else {
                Settled::Released
            };
            tick.rows_applied += released.committed.len();
            tick.revisions(released.reroots, crate::Retained::Archive);
            for commit in &released.committed {
                tick.committed(commit);
            }
            for row in released.kept {
                tick.kept(row);
            }
            tick.events
                .extend(released.released.into_iter().map(crate::TickEvent::Landed));
            if !(remaining && full) {
                return Ok(());
            }
        }
    }

    /// docs/spec/sync/pages.yaml, Quiet; docs/spec/fields/log.yaml, Prepared; docs/spec/sync/remote.yaml, Released
    fn through(&self) -> Option<Timestamp> {
        let latest = self.session.results_ts?;
        if !self.pulls.writes.pending.is_empty() || !self.rows.quiet(&self.session) {
            return None;
        }
        self.rows.answered_through(latest)
    }

    /// docs/spec/sync/hosted.yaml, Resolved; docs/spec/sync/remote.yaml, Released
    fn land(&mut self) {
        if !self.hosted.landing() {
            return;
        }
        let through = if self.rows.scoped() && !self.mismatched() {
            self.through().filter(|_| !self.pushes.trailing())
        } else {
            self.session.results_ts
        };
        if let Some(through) = through {
            self.hosted.land(&mut self.session, through);
        }
    }

    /// docs/spec/sync/remote.yaml, Settled
    fn settle(&mut self, names: &mut dyn Namer, tick: &mut RemoteTick) -> RemoteResult<()> {
        let answered = self.pushes.answered;
        self.pushes.settle(&mut self.session, tick)?;
        if self.pushes.answered != answered {
            self.rows.unpark(&mut self.session, names)?;
        }
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Turn
    fn settle_and_dispatch(
        &mut self,
        names: &mut dyn Namer,
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        self.settle(names, tick)?;
        self.pushes.alone(&mut self.session)?;
        if !self.replay.fenced() {
            self.pushes.dispatch(&mut self.session, &self.rows, tick)?;
        }
        let reached = self.rows.reaches(&self.session);
        self.owed.turn(&mut self.session, reached)
    }

    /// docs/spec/sync/pages.yaml, Untaken
    fn complete_write(
        &mut self,
        names: &mut dyn Namer,
        written: Written,
        tick: &mut RemoteTick,
    ) -> RemoteResult<bool> {
        let indeterminate = match &written {
            Written::Other(result)
            | Written::Tail {
                written: result, ..
            } => {
                matches!(result, Err(storage::StorageError::CommitIndeterminate(_)))
            }
            Written::Held(result) => {
                matches!(result, Err(storage::StorageError::CommitIndeterminate(_)))
            }
        };
        if indeterminate {
            self.replay = self.replay.unchecked();
        }
        let (result, mut tail) = match written {
            Written::Other(result) => (result, None),
            Written::Tail {
                page_id,
                again,
                written,
            } => (written, Some((page_id, again))),
            Written::Held(result) => return self.complete_units(names, result?, tick),
        };
        let written = match result {
            Ok(written) => *written,
            Err(error) => {
                PullLane::refused(error, tick)?;
                return Ok(false);
            }
        };
        if let Some((_, again)) = &mut tail {
            self.rows.tails.stops(&written.fed, again);
        }
        let moved = self.written(names, written, (0, true), tick);
        match tail {
            None => self.rows_fence_release(),
            Some((page_id, again)) => {
                self.rows
                    .tail_landed(&mut self.session, names, page_id, &again)?;
            }
        }
        Ok(moved)
    }

    /// docs/spec/sync/pages.yaml, Untaken
    fn complete_units(
        &mut self,
        names: &mut dyn Namer,
        units: Vec<subscription::Unit>,
        tick: &mut RemoteTick,
    ) -> RemoteResult<bool> {
        let mut moved = false;
        let mut refused = Ok(());
        for unit in units {
            // docs/spec/storage/durability.md, Cached
            match self.complete_unit(names, unit, tick) {
                Ok(unit_moved) => moved |= unit_moved,
                Err(error) => refused = refused.and(Err(error)),
            }
        }
        refused.map(|()| moved)
    }

    /// docs/spec/sync/pages.yaml, Untaken
    fn complete_unit(
        &mut self,
        names: &mut dyn Namer,
        subscription::Unit {
            generation,
            pages,
            written,
        }: subscription::Unit,
        tick: &mut RemoteTick,
    ) -> RemoteResult<bool> {
        let mut moved = false;
        match written {
            storage::HeldWritten::Landed(results) => {
                for (page, result) in pages.into_iter().zip(results) {
                    let tracked = self.rows.tracks(&page.page_id);
                    let rewritten = !result.projection.committed.is_empty()
                        || (tracked && result.result_changed.is_some());
                    moved |= self.written(names, result, (page.pull_changes, !tracked), tick);
                    self.rows
                        .landed(names, &page.page_id, page.read_at, generation);
                    if rewritten {
                        self.rows.rewritten(&page.page_id);
                    }
                }
                self.rows_fence_release();
            }
            storage::HeldWritten::Stale => {
                for page in pages {
                    self.rows.untaken(names, &page.page_id, generation);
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
                    names,
                    &mut self.pulls,
                    (&pages, at, generation),
                    &error,
                )?;
            }
        }
        Ok(moved)
    }

    /// docs/spec/sync/remote.yaml, Staged
    fn written(
        &mut self,
        names: &mut dyn Namer,
        mut written: storage::RemotePageWriteResult,
        (pull_changes, emit_result): (usize, bool),
        tick: &mut RemoteTick,
    ) -> bool {
        self.rows.unprint(names, &written.projection.unprinted);
        let downloads = written.downloads;
        let fed = std::mem::take(&mut written.fed);
        // docs/spec/fields/feeds.yaml, Renewed
        self.pulls
            .paged
            .moved
            .extend(std::mem::take(&mut written.unlisted));
        PullLane::written(written, pull_changes, emit_result, tick);
        let mut landed = false;
        for (at, fed) in fed {
            match fed {
                storage::Fed::Wait(_) => self.rows.tails.park(&at),
                storage::Fed::Unseeded => self.pulls.feeds.unseeded(&at),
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
        landed
    }

    /// docs/spec/sync/remote.yaml, Turn
    fn should_observe(&mut self, tick: &RemoteTick) -> bool {
        let pending_changed = tick.pending.is_some() && tick.pending != self.last_observed_pending;
        if pending_changed {
            self.last_observed_pending.clone_from(&tick.pending);
        }
        pending_changed || tick.has_observable_progress()
    }

    fn apply_scopes(
        &mut self,
        names: &mut dyn Namer,
        paused: Option<bool>,
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        let mut reconcile = false;
        while let Some(scope) = self.scopes.pop_front() {
            let (left, held) = match scope {
                Scoped::Write(scope) => self.scope_write(scope),
                Scoped::Apply(left, held) => (left, held),
                Scoped::Wake(pages) => (
                    BTreeSet::new(),
                    self.rows.wake(&pages, &mut self.pulls.scope),
                ),
                Scoped::Reconcile => {
                    reconcile = true;
                    continue;
                }
            };
            if let Err(error) =
                self.rows
                    .rescope(&left, &held, &mut self.session, names, &mut self.pulls)
            {
                self.scopes.push_front(Scoped::Apply(left, held));
                if reconcile {
                    self.scopes.push_back(Scoped::Reconcile);
                }
                return Err(error);
            }
        }
        if reconcile && let Some(paused) = paused {
            self.scopes.push_back(Scoped::Reconcile);
            self.rows
                .sync(&mut self.session, names, &mut self.pulls, paused, tick)?;
            self.scopes.pop_back();
        }
        Ok(())
    }

    fn scope_write(&mut self, scope: RemoteScope) -> (BTreeSet<scope::Key>, BTreeSet<scope::Key>) {
        let mut left = BTreeSet::new();
        for subscription in &scope.leave {
            let key = scope::Key::of(subscription);
            if self.rows.woken.leaves(&key) {
                self.pulls.scope.remove(&key);
                left.insert(key);
            }
        }
        let mut held = BTreeSet::new();
        for subscription in scope.hold {
            if subscription.pull_fn.is_empty() {
                continue;
            }
            let key = scope::Key::of(&subscription);
            left.remove(&key);
            self.rows.woken.joined(&key);
            self.pulls.scope.insert(key.clone(), subscription);
            held.insert(key);
        }
        (left, held)
    }
}
