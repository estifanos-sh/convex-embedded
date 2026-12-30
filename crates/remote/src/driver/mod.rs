//! docs/spec/sync/driver.yaml, Inputs, Ends; docs/spec/sync/remote.yaml, Turn, Clocked

use std::collections::VecDeque;
use std::sync::Arc;

use storage::{EmbeddedStore, Namer};

use crate::store::Access::Partition;
use crate::{
    ConvexArgs, RemoteError, RemoteExit, RemoteMutationCause, RemoteResult, RemoteTick,
    config::RemoteConfig,
    store::Store,
    sync::{AuthenticationToken, FunctionResult, SessionRequestSeqNumber, SyncClient, UdfPath},
    upload::{RemoteUploadReply, RemoteUploadRequest},
};

mod carried;
pub mod clock;
mod directory;
mod dispatch;
mod downloads;
mod fielded;
mod held;
mod hosted;
mod identity;
mod keyrings;
mod link;
mod ops;
mod pulls;
pub mod reads;
mod reset;
mod route;
mod signed;
pub(crate) mod uploads;

pub use carried::{CarriedAnswer, Carry};
use clock::{Cause, Close, Wake};
use directory::Directory;
pub use directory::{Card, Home};
pub use dispatch::unfiled;
use dispatch::{Front, Heard, On, Pushes};
use downloads::Downloads;
use fielded::Unhanded;
use hosted::Hosted;
pub use identity::AcceptedIdentity;
use identity::{Identity, Parked, unnamed};
pub use keyrings::{
    KEYRING_READS, KeyringAnswer, KeyringAppend, KeyringAsks, KeyringCursor, KeyringRead,
    KeyringReads, KeyringRefusal, KeyringSource, KeyringWrite, Ridden,
};
use link::{Link, Received, Session};
use ops::{Completion, Host, OpId, Retry, Waiter};
pub use ops::{Lent, Operations};
use pulls::Pulls;
use reset::Reset;
pub use route::Route;
use signed::Signed;
use uploads::Uploads;

/// docs/spec/sync/push.yaml, Forward; docs/spec/storage/outbox.md, Twice
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Forward {
    pub mutation: String,
    /// docs/spec/storage/outbox.md, Named
    pub replica: storage::Replica,
    /// docs/spec/patterns.yaml, Subject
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
    /// docs/spec/sync/pages.yaml, Watch, Order
    Watch {
        query: value::QueryKey,
        request: Arc<storage::page::Request>,
        after: Option<value::QueryKey>,
    },
    /// docs/spec/patterns.yaml, Held
    Unwatch { query: value::QueryKey },
    Restate {
        query: value::QueryKey,
        named: Arc<reads::Named>,
    },
    /// docs/spec/mutations/online.yaml, Roused
    Wake {
        pages: Vec<(value::QueryKey, Arc<storage::page::Request>)>,
    },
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
    /// docs/spec/patterns.yaml, Subject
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
    /// docs/spec/sync/peers.yaml, Members
    List(Option<&'a Card>),
    /// docs/spec/sync/peers.yaml, Homes
    Home(Vec<Home>),
    /// docs/spec/sync/peers.yaml, Status
    Placed(Vec<storage::PlacedHeld>),
    /// docs/spec/sync/peers.yaml, Waited
    Waited,
    /// docs/spec/sync/peers.yaml, Enrolled
    Followed(Vec<String>),
    /// docs/spec/sync/peers.yaml, Dropped
    Left(Vec<storage::LeftHeld>),
    /// docs/spec/fields/ids.yaml, Owner; docs/spec/sync/reclaim.yaml, Keyed
    Key(Option<[u8; 32]>),
    /// docs/spec/sync/peers.yaml, Return
    Share {
        below: Option<u64>,
    },
    /// docs/spec/runtime/kernel.yaml, Barred
    Bar(Option<i64>),
    /// docs/spec/storage/outbox.md, Hidden
    Relist,
    /// docs/spec/sync/keys.yaml, Held
    Keyrings {
        reads: KeyringReads,
        appends: Vec<KeyringAppend>,
        reloaded: bool,
    },
    /// docs/spec/sync/keys.yaml, Resealed
    Resealed(&'a str),
    /// docs/spec/sync/keys.yaml, Told
    AnsweredTold {
        declined: bool,
    },
    /// docs/spec/mutations/admission.yaml, Carried
    Carry(Vec<Carry>),
    /// docs/spec/sync/remote.yaml, Clocked
    Due,
    /// docs/spec/sync/remote.yaml, Clocked
    Queued(bool),
    /// docs/spec/storage/end.md, Failed
    Reread,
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
}

/// docs/spec/sync/remote.yaml, Turn
#[derive(Debug)]
pub enum Output {
    /// docs/spec/queries.yaml, Together
    Landed(storage::page::Landed),
    Answered {
        call: u64,
        answer: Result<Answered, RemoteError>,
    },
    /// docs/spec/sync/remote.yaml, Turn
    Status(RemoteTick),
    /// docs/spec/sync/remote.yaml, Ended
    Ended(Result<(), RemoteExit>),
    /// docs/spec/sync/auth/switch.yaml, Refused
    Refused,
    /// docs/spec/sync/remote.yaml, Called
    Results(Vec<(u64, Arc<FunctionResult>)>),
    /// docs/spec/sync/hosted.yaml, Logs
    Log {
        route: Route,
        logged: crate::sync::Logged,
    },
    /// docs/spec/sync/peers.yaml, Waited
    Waited,
}

/// docs/spec/files/upload.yaml, Answer; docs/spec/sync/auth/switch.yaml, Ends; docs/spec/sync/remote.yaml, Ended
enum Run {
    Live,
    /// docs/spec/storage/end.md, Failed; docs/spec/principles.yaml, `OnePath`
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
    Held,
    Outweighed,
    Keyed,
    Fields,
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

pub struct Driver {
    session: Session,
    pushes: Pushes,
    reads: reads::Reads,
    paged: held::Paged,
    uploads: Uploads,
    downloads: Downloads,
    hosted: Hosted,
    /// docs/spec/storage/outbox.md, Named
    directory: Directory,
    keyrings: keyrings::Keyrings,
    carries: carried::Carries,
    pulls: Pulls,
    /// docs/spec/sync/remote.yaml, Retried
    attach: Retry,
    identity: Identity,
    /// docs/spec/patterns.yaml, Subject
    spoke: Option<AuthenticationToken>,
    /// docs/spec/sync/remote.yaml, Identified
    reader: u64,
    reset: Reset,
    run: Run,
}

impl Driver {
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
            pushes: Pushes::default(),
            reads: reads::Reads::default(),
            paged: held::Paged::default(),
            uploads: Uploads::default(),
            downloads: Downloads::default(),
            hosted: Hosted::default(),
            directory: Directory::default(),
            keyrings: keyrings::Keyrings::default(),
            carries: carried::Carries::default(),
            pulls: Pulls::default(),
            attach: Retry::Clear,
            identity: Identity::open(mismatched),
            spoke: None,
            reader,
            reset: Reset::Clear,
            run: Run::Live,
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

    /// docs/spec/sync/remote.yaml, Turn, Ended
    pub fn input(
        &mut self,
        input: Input<'_>,
        now: value::Time,
        _names: &mut dyn Namer,
        effects: &mut Vec<Effect>,
        out: &mut Vec<Output>,
    ) {
        self.accepted(input, now);
        self.hand(effects, out);
    }

    fn hand(&mut self, effects: &mut Vec<Effect>, out: &mut Vec<Output>) {
        effects.append(&mut self.session.effects);
        out.append(&mut self.session.out);
        self.reads.late(out);
    }

    fn accepted(&mut self, input: Input<'_>, now: value::Time) {
        match input {
            Input::List(listing) => {
                if self.directory.list(listing) {
                    self.event(now, Event::Listed);
                }
            }
            Input::Home(asked) => {
                if self.directory.home(asked) {
                    self.event(now, Event::Listed);
                }
            }
            Input::Placed(held) => {
                if !held.is_empty() {
                    self.pushes.place(held);
                    self.event(now, Event::Listed);
                }
            }
            Input::Waited => {
                if self.pushes.shown() {
                    self.pushes.hear(Heard::Paged);
                    self.event(now, Event::Listed);
                    if !self.pushes.shown() {
                        self.session.out.push(Output::Waited);
                    }
                }
            }
            Input::Followed(followed) => {
                if !followed.is_empty() {
                    self.pushes.followed.extend(followed);
                    self.event(now, Event::Listed);
                }
            }
            Input::Left(left) => {
                if !left.is_empty() {
                    self.pushes.leave(left);
                    self.event(now, Event::Listed);
                }
            }
            Input::Key(key) => self.keyed_by(now, key),
            Input::Share { below } => {
                if self.pushes.shared != below {
                    self.pushes.shared = below;
                    self.pushes.hear(Heard::Shared);
                    self.event(now, Event::Listed);
                }
            }
            Input::Bar(barrier) => {
                self.pushes.barred = barrier;
                self.pushes.hear(Heard::Barred);
                self.event(now, Event::Listed);
            }
            Input::Relist => {
                self.pushes.hear(Heard::Appended);
                self.event(now, Event::Listed);
            }
            Input::Keyrings {
                reads,
                appends,
                reloaded,
            } => self.wanted(now, reads, appends, reloaded),
            Input::Resealed(mutation_id) => {
                if !self.ended() {
                    self.pushes.resealed(mutation_id);
                    self.event(now, Event::Listed);
                }
            }
            Input::AnsweredTold { declined } => {
                if !self.ended() {
                    self.pushes.answered_told(declined);
                    self.event(now, Event::Listed);
                }
            }
            Input::Carry(records) => {
                if self.carries.carry(records) {
                    self.event(now, Event::Listed);
                }
            }
            Input::Due => self.due(now),
            Input::Queued(waiting) => self.session.queued(waiting, now),
            Input::Reread => self.reread(now),
            input @ (Input::Call { .. }
            | Input::Connected { .. }
            | Input::Frame { .. }
            | Input::Closed { .. }
            | Input::Token { .. }
            | Input::Uploaded { .. }
            | Input::Downloaded { .. }
            | Input::Network(_)
            | Input::Resumed) => self.event(now, Event::Input(input)),
        }
    }

    /// docs/spec/fields/ids.yaml, Owner; docs/spec/sync/reclaim.yaml, Keyed
    fn keyed_by(&mut self, now: value::Time, key: Option<[u8; 32]>) {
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
        self.event(now, Event::Keyed(key));
    }

    /// docs/spec/sync/keys.yaml, Held
    fn wanted(
        &mut self,
        now: value::Time,
        reads: KeyringReads,
        appends: Vec<KeyringAppend>,
        reloaded: bool,
    ) {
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
            self.pushes.hear(Heard::Appended);
        }
        if self.keyrings.want(reads, appends, reloaded) || parked {
            self.event(now, Event::Listed);
        }
    }

    /// docs/spec/sync/remote.yaml, Clocked
    fn due(&mut self, now: value::Time) {
        if !self.live() {
            return;
        }
        if self.session.silent_due(now) {
            self.event(now, Event::Due(Cause::Silence));
        }
        if self.live() && self.session.ops.reconnect.due(now) {
            self.event(now, Event::Due(Cause::Reconnect));
        }
        if self.live()
            && self
                .session
                .refetch_at()
                .is_some_and(|at| at <= now.mono_ms())
        {
            self.event(now, Event::Due(Cause::Refresh));
        }
        // docs/spec/storage/durability.md, Sent
        if self.live() && self.pushes.synced(&self.session).unwrap_or(true) {
            self.pushes.hear(Heard::Fenced);
            self.event(now, Event::Due(Cause::Scheduled));
        }
    }

    fn reread(&mut self, now: value::Time) {
        if !matches!(self.run, Run::Resumed(_)) {
            return;
        }
        if let Run::Resumed(work) = std::mem::replace(&mut self.run, Run::Live) {
            self.session.clock = now;
            let jobs = self.session.store.jobs();
            self.drive(work.next, work.tick, jobs);
        }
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

    /// docs/spec/sync/keys.yaml, Resealed
    #[must_use]
    pub fn resealing(&self) -> Option<(String, Vec<crate::push::Reseal>)> {
        self.pushes
            .resealing()
            .map(|(mutation_id, named)| (mutation_id.to_owned(), named.to_vec()))
    }

    /// docs/spec/sync/keys.yaml, Told
    #[must_use]
    pub fn told(&self) -> Option<(String, u64, Vec<crate::push::Removal>)> {
        self.pushes
            .told()
            .map(|(mutation_id, seq, removals)| (mutation_id.to_owned(), seq, removals.to_vec()))
    }

    /// docs/spec/sync/remote.yaml, Keyrings
    /// docs/spec/sync/remote.yaml, Ended
    #[must_use]
    pub const fn keyrings_owed(&self) -> bool {
        self.keyrings.owed()
    }

    pub const fn keyring_answers(&mut self) -> &mut Vec<KeyringAnswer> {
        self.keyrings.answers()
    }

    /// docs/spec/sync/remote.yaml, Relayed
    pub fn carried(&mut self) -> Vec<CarriedAnswer> {
        self.carries.answers()
    }

    /// docs/spec/sync/remote.yaml, Counted
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn reads(&self) -> usize {
        self.pushes.reads()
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
        let head = store.step(Partition, |store| {
            let Some((seq, _)) = store.writes().next()? else {
                return Ok("none".to_owned());
            };
            Ok(format!("seq={seq}"))
        });
        let shown =
            |read: RemoteResult<String>| read.unwrap_or_else(|error| format!("unread: {error}"));
        [
            format!("head: {}", shown(head)),
            format!("push: {}", self.pushes.stall()),
            format!(
                "lanes: operations={} authenticating={}",
                self.session.ops.len(),
                self.authenticating(),
            ),
        ]
        .join(" | ")
    }

    /// docs/spec/sync/remote.yaml, Tabled
    #[must_use]
    pub fn retire(self) -> Operations {
        let mut operations = self.session.ops;
        operations.retire();
        operations
    }

    /// docs/spec/sync/peers.yaml, Answered; docs/spec/mutations/online.yaml, Woken
    #[must_use]
    pub fn covers(&self, query: value::QueryKey) -> bool {
        self.reads.switched(query) == Some(true)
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
            Link::Dialed { socket: held, .. } | Link::Open { socket: held, .. }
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

    /// docs/spec/patterns.yaml, Subject
    #[must_use]
    pub const fn speaks(&self) -> Option<&AuthenticationToken> {
        if self.session.open() {
            self.session.base.speaks()
        } else {
            None
        }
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

    const fn live(&self) -> bool {
        matches!(self.run, Run::Live)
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

    /// docs/spec/storage/durability.md, Sent
    #[must_use]
    pub const fn syncing(&self) -> bool {
        self.pushes.syncing()
    }

    fn event(&mut self, now: value::Time, event: Event<'_>) {
        self.session.clock = now;
        if self.interrupted() {
            return;
        }
        if !self.live() {
            if let Event::Input(input) = event {
                self.after_end(input);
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
            Ok(()) if self.live() => {
                self.drive(storage::Owed::Fresh(next), tick, store_jobs_before);
            }
            Ok(()) => {}
            Err(error) => self.failed_step(&error, tick, store_jobs_before),
        }
    }

    /// docs/spec/sync/remote.yaml, Ended
    fn after_end(&mut self, input: Input<'_>) {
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
                self.drive(
                    storage::Owed::Fresh(Next::Late(op, result, closing)),
                    RemoteTick::default(),
                    jobs,
                );
            }
            (Input::Call { call, .. }, run) => {
                let error = match run {
                    Run::Closed(Closure::Ended(Err(exit))) => RemoteError::Exited(exit.clone()),
                    _ => RemoteError::Closed,
                };
                self.answer(call, Err(error));
            }
            (Input::Network(up), _) => self.session.ops.network(up),
            _ => self.session.ops.discard(),
        }
    }

    fn handle(&mut self, next: &mut Next, tick: &mut RemoteTick) -> RemoteResult<Option<Next>> {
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
                .settled(&mut self.session, settled, Signed::of(&self.identity), tick)
                .map(|end| Some(if end { Next::EndUpload } else { Next::Turn })),
            Next::EndUpload => self.uploads.ended(&self.session).map(|()| Some(Next::Turn)),
            Next::Late(op, ref reply, _) => self.late(op, reply).map(|()| None),
            Next::Frame(ref mut received, ref mut logs) => self.received(received, logs).map(Some),
            Next::Refresh => self.refreshed().map(|()| Some(Next::Stamp)),
            Next::Authenticate(call) => self
                .session
                .identity(call, false)
                .map(|()| Some(Next::Turn)),
            Next::Transition => self.landed(tick).map(|()| Some(self.transition())),
            Next::Subscriber(subscriber, waiter, parked) => {
                self.subscriber(subscriber, waiter, parked, tick).map(Some)
            }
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
                .continued(waiter, result.clone(), None, tick)
                .map(|()| Some(Next::Transition)),
            Next::Parked(ref mut held) => self.unpark(held, tick).map(|()| Some(Next::Transition)),
            Next::Routed((waiter, ref result, at)) => self
                .continued(waiter, result.clone(), at, tick)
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
            Next::Call(call, ref mut command) => self.call(call, command, tick).map(Some),
            Next::Turn => self.turn(tick).map(Some),
            Next::Held => self
                .pushes
                .held_turn(
                    &mut self.session,
                    &mut self.paged,
                    tick,
                    &mut self.reads.seats,
                )
                .map(|()| Some(Next::Outweighed)),
            Next::Outweighed => {
                let Session { base, store, .. } = &mut self.session;
                let scoped = |query| reads::scoped(store, query);
                self.reads
                    .outweighed(base, &scoped)
                    .map(|()| Some(Next::Keyed))
            }
            Next::Keyed => self.keyed(tick).map(|()| Some(Next::Fields)),
            Next::Fields => self.fields(tick).map(|()| Some(Next::Flush)),
            Next::Flush => self.flush(tick).map(|()| Some(Next::Release)),
            Next::Release => self.release(tick).map(|()| None),
        }
    }

    fn drive(&mut self, mut owed: storage::Owed<Next>, mut tick: RemoteTick, jobs: usize) {
        loop {
            let next = match &mut owed {
                storage::Owed::Fresh(input) | storage::Owed::Again { input, .. } => input,
            };
            let result = self.handle(next, &mut tick);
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
        self.pulls
            .answer(tick.pending.as_ref(), &mut self.session.out);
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
    pub fn panicked(&mut self, exit: RemoteExit, effects: &mut Vec<Effect>, out: &mut Vec<Output>) {
        match self.run {
            Run::Live | Run::Unread(_) | Run::Resumed(_) | Run::Closed(Closure::Fenced(_)) => {
                self.finish(Err(exit));
            }
            Run::Closed(Closure::Ended(_)) => {}
        }
        self.hand(effects, out);
    }

    /// docs/spec/sync/remote.yaml, Clocked
    fn fire(&mut self, cause: Cause, tick: &mut RemoteTick) -> RemoteResult<()> {
        match cause {
            Cause::Silence => {
                if self.session.silent()? {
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
                self.session
                    .store
                    .step(Partition, |store| Ok(store.identity().keyed(key)?))?;
                self.pushes.hear(Heard::Moved);
                return Ok(());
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
                let received = self.session.frame(socket, text, tick)?;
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
                if self.session.closed(socket, reason, code)? {
                    tick.connected = Some(false);
                }
            }
            Input::Token { op, result } => self.token(op, result, next)?,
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
            Input::List(_)
            | Input::Home(_)
            | Input::Placed(_)
            | Input::Waited
            | Input::Followed(_)
            | Input::Left(_)
            | Input::Key(_)
            | Input::Share { .. }
            | Input::Bar(_)
            | Input::Relist
            | Input::Keyrings { .. }
            | Input::Resealed(_)
            | Input::AnsweredTold { .. }
            | Input::Carry(_)
            | Input::Due
            | Input::Queued(_)
            | Input::Reread => {}
        }
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Tokens
    fn token(
        &mut self,
        op: OpId,
        result: Result<Option<String>, String>,
        next: &mut Next,
    ) -> RemoteResult<()> {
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
            }) if unnamed(&result) => {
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
            Some(Host::Socket | Host::Fetch { .. } | Host::Lent(_) | Host::Admission { .. })
            | None => {}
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

    /// docs/spec/patterns.yaml, Subject; docs/spec/sync/remote.yaml, Called
    fn give_back(&mut self) {
        if self.session.open() {
            return;
        }
        self.hosted.lost(&mut self.session);
        let ends = self.abandon_actions(&|| RemoteError::Closed);
        self.session.out.extend(ends);
        self.hosted.returned(&mut self.session);
    }

    /// docs/spec/sync/remote.yaml, Called
    fn abandon_actions(&mut self, unsent: &dyn Fn() -> RemoteError) -> Vec<Output> {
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
            ends.push(Output::Answered { call, answer });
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
        self.pushes.reopened(&mut self.session);
        match self.session.connected(socket, result)? {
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
        self.pushes.rebind();
        self.uploads.rebind();
        self.hosted.rebind(&mut self.session);
        self.reads.reconnected();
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
        self.pushes.retried();
        self.uploads.retry();
        self.downloads.retry();
    }

    fn call(
        &mut self,
        call: u64,
        command: &mut Command,
        tick: &mut RemoteTick,
    ) -> RemoteResult<Next> {
        match command {
            Command::Pull { local_progress } => {
                self.session.need()?;
                // docs/spec/sync/remote.yaml, Owed
                if *local_progress {
                    self.uploads.owe();
                    self.pushes.hear(Heard::Moved);
                    self.pushes.hear(Heard::Held);
                    #[cfg(feature = "counters")]
                    crate::keyless(false);
                }
                self.downloads.pulled();
                self.pulls.pulled(call);
            }
            Command::Authenticate { provider } => {
                self.authenticate(call, *provider)?;
                return Ok(Next::Authenticate(call));
            }
            Command::Watch { .. }
            | Command::Unwatch { .. }
            | Command::Restate { .. }
            | Command::Wake { .. } => {
                self.read(command)?;
                self.session.need()?;
                self.answer(call, Ok(Answered::Done));
            }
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
                self.session.flush()?;
                let observed = std::mem::take(tick);
                if self.pulls.observes(&observed) {
                    self.session.out.push(Output::Status(observed));
                }
                self.run = Run::Closed(Closure::Fenced(vec![call]));
                self.finish(Ok(()));
            }
        }
        Ok(Next::Turn)
    }

    /// docs/spec/sync/pages.yaml, Watch; docs/spec/patterns.yaml, Held;
    /// docs/spec/sync/peers.yaml, Scope
    fn read(&mut self, command: &Command) -> RemoteResult<()> {
        let Session { base, store, .. } = &mut self.session;
        let scoped = |query| reads::scoped(store, query);
        match command {
            Command::Watch {
                query,
                request,
                after,
            } => {
                let unsettled = store.step(crate::store::Access::Partition, |store| {
                    Ok(store.writes().unsettled(&request.args)?)
                })?;
                let waits = (*after, unsettled);
                self.reads
                    .watch(base, &scoped, *query, Arc::clone(request), waits)
            }
            Command::Unwatch { query } => {
                let unwatched = self.reads.unwatch(base, &scoped, *query);
                self.pushes.hear(Heard::Paged);
                unwatched
            }
            Command::Restate { query, named } => {
                self.reads
                    .restate(base, &scoped, *query, Some(Arc::clone(named)))
            }
            Command::Wake { pages } => self.reads.rouse(base, &scoped, pages),
            _ => Ok(()),
        }
    }

    fn answer(&mut self, call: u64, answer: Result<Answered, RemoteError>) {
        self.session.out.push(Output::Answered { call, answer });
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
            let outbox = store.lifecycle().outbox();
            Ok(outbox.next(&forwarding.mutation, forwarding.replica)?)
        })?;
        // docs/spec/sync/push.yaml, Sent
        let mut bound = value::Value::Object(std::mem::take(args));
        session.store.step(Partition, |store| {
            dispatch::Resolved::new(store).bind(&mut bound)
        })?;
        if let value::Value::Object(bound) = bound {
            *args = bound;
        }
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
        self.session.out.extend(ends);
        self.hosted.ended(&mut self.session);
        let mut sent = self.session.ops.keyrings();
        sent.extend(self.session.borne.ended());
        self.keyrings.restarted();
        self.reads.restarted();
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
        waiting.append(&mut self.pulls.take());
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
                self.session.out.push(Output::Ended(ended.clone()));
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
            self.session.out.push(Output::Answered {
                call,
                answer: Ok(Answered::Done),
            });
        }
        self.session.out.push(Output::Ended(Ok(())));
        self.run = Run::Closed(Closure::Ended(Ok(())));
    }

    /// docs/spec/sync/remote.yaml, Turn
    fn turn(&mut self, tick: &mut RemoteTick) -> RemoteResult<Next> {
        if self.mismatched() {
            return Ok(Next::Fields);
        }
        // docs/spec/sync/auth/switch.yaml, Paused
        if self.authenticating() {
            if !matches!(self.identity, Identity::Unaccepted { .. }) {
                self.settle_and_dispatch(tick)?;
            }
            return Ok(Next::Fields);
        }
        self.settle_and_dispatch(tick)?;
        // docs/spec/sync/pages.yaml, Abreast
        self.pushes.restate(&self.paged, &mut self.reads.seats)?;
        let Session { base, store, .. } = &mut self.session;
        let scoped = |query| reads::scoped(store, query);
        self.reads.rename(base, &scoped)?;
        Ok(Next::Held)
    }

    fn fields(&mut self, tick: &mut RemoteTick) -> RemoteResult<()> {
        let mismatched = self.mismatched();
        let clear = !mismatched && !self.authenticating();
        if clear {
            self.settle_and_dispatch(tick)?;
        }
        if !self.pushes.hidden.is_empty() {
            let Session { base, store, .. } = &mut self.session;
            let scoped = |query| reads::scoped(store, query);
            self.reads.uncover(base, &scoped, &self.pushes.hidden)?;
            self.pushes.hidden.clear();
            self.session.need()?;
        }
        self.give_back();
        if clear {
            self.unhanded(tick)?;
            self.settle_and_dispatch(tick)?;
        }
        Ok(())
    }

    fn flush(&mut self, tick: &mut RemoteTick) -> RemoteResult<()> {
        let mismatched = self.mismatched();
        self.pushes.rejoin(&mut self.session);
        self.keyrings.closed(self.session.socket());
        if !mismatched && !self.authenticating() {
            self.directory.turn(&mut self.session, tick)?;
            self.keyrings.turn(&mut self.session)?;
            self.carries.turn(&mut self.session)?;
        }
        tick.sent += self.session.flush()?;
        // docs/spec/patterns.yaml, Subject
        if self.speaks() != self.spoke.as_ref() {
            self.spoke = self.speaks().cloned();
            tick.told = true;
        }
        Ok(())
    }

    /// docs/spec/sync/driver.yaml, Heard
    fn unhanded(&mut self, tick: &mut RemoteTick) -> RemoteResult<()> {
        if !self.session.open() || !matches!(self.pushes.front, Front::Waits(On::Keys { .. })) {
            return Ok(());
        }
        // docs/spec/sync/driver.yaml, Heard
        self.pushes.restate(&self.paged, &mut self.reads.seats)?;
        let Session { base, store, .. } = &mut self.session;
        let scoped = |query| reads::scoped(store, query);
        self.reads.rename(base, &scoped)?;
        match (self.pushes).unhanded(&self.session, tick, &self.reads)? {
            Unhanded::Waits => Ok(()),
            Unhanded::Ask(asked) => {
                let Session { base, store, .. } = &mut self.session;
                let scoped = |query| reads::scoped(store, query);
                self.reads.ask_again(base, &scoped, &asked.1)?;
                self.pushes.turn.asked_again = Some(asked.1);
                Ok(())
            }
            Unhanded::Wake(pages) => {
                let Session { base, store, .. } = &mut self.session;
                let scoped = |query| reads::scoped(store, query);
                self.reads.rouse(base, &scoped, &pages)
            }
        }
    }

    fn keyed(&mut self, tick: &mut RemoteTick) -> RemoteResult<()> {
        if self.uploads.owed()
            && !self.session.refused()
            && let Some(signed) = Signed::of(&self.identity)
        {
            self.uploads.drain(signed, &mut self.session, tick)?;
        }
        self.downloads.drain(&mut self.session, tick)?;
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Turn
    fn release(&mut self, tick: &mut RemoteTick) -> RemoteResult<()> {
        if !self.authenticating()
            && let Some(through) = self.through()
        {
            let retracted = self
                .pushes
                .held_retract(&self.session, u64::from(through))?;
            dispatch::told(tick, retracted);
        }
        tick.pending = Some(self.pending_read()?);
        tick.stale = self.session.ops.stale;
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Turn
    fn observe(&mut self, tick: RemoteTick) {
        if self.pulls.observes(&tick) {
            self.session.out.push(Output::Status(tick));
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

    /// docs/spec/fields/log.yaml, Prepared; docs/spec/patterns.yaml, Held
    fn through(&self) -> Option<crate::sync::Timestamp> {
        self.session.results_ts.filter(|_| !self.reads.holding())
    }

    /// docs/spec/sync/hosted.yaml, Resolved; docs/spec/patterns.yaml, Held
    fn land(&mut self) {
        if !self.hosted.landing() {
            return;
        }
        let through = if self.mismatched() {
            self.session.results_ts
        } else {
            self.through().filter(|_| !self.pushes.trailing())
        };
        if let Some(through) = through {
            self.hosted.land(&mut self.session, through);
        }
    }

    /// docs/spec/sync/remote.yaml, Settled
    fn settle(&mut self, tick: &mut RemoteTick) -> RemoteResult<()> {
        self.pushes.settle(&mut self.session, &self.reads, tick)?;
        if let Some(seq) = self.pushes.concluded {
            let Session { base, store, .. } = &mut self.session;
            let scoped = |query| reads::scoped(store, query);
            self.reads.settled(base, &scoped, seq)?;
            self.pushes.concluded = None;
        }
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Turn
    fn settle_and_dispatch(&mut self, tick: &mut RemoteTick) -> RemoteResult<()> {
        self.settle(tick)?;
        if std::mem::take(&mut self.uploads.mapped) {
            self.pushes.hear(Heard::Mapped);
        }
        let signed = Signed::of(&self.identity);
        self.pushes
            .dispatch(signed, &mut self.session, &self.reads, tick)
    }
}
