//! docs/spec/runtime/kernel.yaml, Driven

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use binding::{
    CoreAnswer, CoreEffect, CoreInput, DownloadResult, Failure, RemoteOptions, UploadResult,
};
use remote::push::RejectionCode;
use remote::{
    AcceptedIdentity, Answered, AuthenticationToken, Command, Driver, Effect, Input, Operations,
    Output, RemoteConfig, RemoteError, RemoteExit, RemoteTick, Route, Wake,
};
use storage::{EmbeddedStore, Namer};
use value::{Entropy, Time, Value};

use crate::broken::Broken;
use crate::calls::CallId;
use crate::hosted::{Asked, Maker};
use crate::identity::Subject;
use crate::outbox::{On, Outbox};
use crate::sealer::Sealer;
use crate::watches::Watches;

/// docs/spec/runtime/kernel.yaml, Driven
pub(crate) type Arrived<'a> = (u64, u32, Cow<'a, str>);

/// docs/spec/runtime/kernel.yaml, Driven
#[derive(Clone, Copy)]
pub(crate) enum Caller {
    Nobody,
    Identity,
    Host(CallId),
    /// docs/spec/fields/sealed.yaml, Looked
    Lookup(u32),
}

impl Caller {
    const NOBODY: u64 = 1 << 32;
    const IDENTITY: u64 = (1 << 32) + 1;
    const LOOKUP: u64 = 2 << 32;
    const RELAUNCHED: u64 = 1 << 63;

    fn id(self) -> u64 {
        match self {
            Self::Host(CallId::Made(call)) => u64::from(call),
            Self::Host(CallId::Relaunched(call)) => Self::RELAUNCHED | call,
            Self::Nobody => Self::NOBODY,
            Self::Identity => Self::IDENTITY,
            Self::Lookup(lookup) => Self::LOOKUP | u64::from(lookup),
        }
    }

    fn decode(id: u64) -> Option<Self> {
        match (u32::try_from(id), id) {
            (Ok(call), _) => Some(Self::Host(CallId::Made(call))),
            (Err(_), _) if id & Self::RELAUNCHED != 0 => {
                Some(Self::Host(CallId::Relaunched(id & !Self::RELAUNCHED)))
            }
            (Err(_), Self::NOBODY) => Some(Self::Nobody),
            (Err(_), Self::IDENTITY) => Some(Self::Identity),
            (Err(_), _) if id >> 32 == Self::LOOKUP >> 32 => {
                u32::try_from(id & u64::from(u32::MAX))
                    .ok()
                    .map(Self::Lookup)
            }
            (Err(_), _) => None,
        }
    }
}

/// docs/spec/runtime/kernel.yaml, Driven
#[expect(
    clippy::large_enum_variant,
    reason = "docs/spec/runtime/kernel.yaml, Driven"
)]
pub(crate) enum ClientState {
    Idle(Operations),
    Active(Client),
}

impl Default for ClientState {
    fn default() -> Self {
        Self::Idle(Operations::default())
    }
}

impl ClientState {
    pub(crate) const fn active(&self) -> Option<&Client> {
        match self {
            Self::Idle(_) => None,
            Self::Active(client) => Some(client),
        }
    }

    pub(crate) const fn operations(&self) -> &Operations {
        match self {
            Self::Idle(operations) => operations,
            Self::Active(client) => client.operations(),
        }
    }

    pub(crate) const fn operations_mut(&mut self) -> &mut Operations {
        match self {
            Self::Idle(operations) => operations,
            Self::Active(client) => client.operations_mut(),
        }
    }
}

pub(crate) struct Client {
    driver: Driver,
    /// docs/spec/sync/remote.yaml, Turn
    effects: Vec<Effect>,
    out: Vec<Output>,
    arrived: u64,
    waiting: VecDeque<(u64, Input<'static>)>,
    frames: VecDeque<(u64, u32, String)>,
    state: State,
    /// docs/spec/runtime/kernel.yaml, Driven
    provider: Option<(u32, u32)>,
    /// docs/spec/runtime/kernel.yaml, Driven
    authenticates: VecDeque<Option<(u32, u32)>>,
    /// docs/spec/runtime/kernel.yaml, Gated
    asked: BTreeMap<u32, ((u32, u32), bool)>,
    /// docs/spec/runtime/kernel.yaml, Sessioned
    actions: BTreeMap<CallId, Asked>,
    /// docs/spec/runtime/kernel.yaml, Sessioned
    mutations: BTreeMap<CallId, Asked>,
    /// docs/spec/runtime/kernel.yaml, Sessioned
    queries: BTreeMap<u32, (String, Option<u32>)>,
    /// docs/spec/fields/sealed.yaml, Looked
    lookups: BTreeMap<u32, Vec<(String, String)>>,
    /// docs/spec/fields/sealed.yaml, Looked
    looked: Vec<Looked>,
    /// docs/spec/sync/peers.yaml, Landed
    roomed: storage::room::LandedUnits,
    /// docs/spec/mutations/online.yaml, Woken
    landed: bool,
    report: Report,
}

/// docs/spec/runtime/kernel.yaml, Supervised
#[derive(Default)]
pub(crate) struct Report {
    pub(crate) tick: Option<RemoteTick>,
    pub(crate) connections: u32,
    pub(crate) identities: Vec<Negotiation>,
    pub(crate) refused: Option<(u32, u32)>,
    pub(crate) exit: Option<Result<(), RemoteExit>>,
    /// docs/spec/runtime/kernel.yaml, Supervised
    pub(crate) unsent: Vec<Asked>,
    /// docs/spec/patterns.yaml, Subject
    pub(crate) actions: Vec<Asked>,
    /// docs/spec/runtime/kernel.yaml, Supervised
    pub(crate) logs: Vec<(Owner, remote::sync::Logged)>,
    pub(crate) answers: Vec<(String, String, CoreAnswer)>,
}

/// docs/spec/fields/sealed.yaml, Looked
pub(crate) type Looked = (Vec<(String, String)>, Result<Answered, RemoteError>);

/// docs/spec/runtime/kernel.yaml, Supervised
pub(crate) enum Owner {
    Provider(Option<u32>),
    Record {
        mutation: String,
        worker: Option<String>,
    },
    Page(String),
}

/// docs/spec/runtime/kernel.yaml, Supervised
pub(crate) struct Negotiation {
    pub(crate) provider: Option<(u32, u32)>,
    pub(crate) answer: Read,
}

/// docs/spec/sync/replication.yaml, Thrown
pub(crate) enum Read {
    Accepted(AcceptedIdentity),
    Failed(Failure),
    Ended(RemoteError),
}

impl Read {
    fn decode(answer: Result<Answered, RemoteError>) -> Option<Self> {
        match answer {
            Ok(Answered::Identity(accepted)) => Some(Self::Accepted(accepted)),
            Ok(Answered::Failed(cause)) => Some(Self::Failed(Failure::coded(
                cause.code.as_deref().unwrap_or("EMBEDDED_REPLICATION"),
                cause.message,
            ))),
            Ok(
                Answered::Tick(_)
                | Answered::Action(_)
                | Answered::Mutation(_)
                | Answered::Looked(_)
                | Answered::Unanswered { .. }
                | Answered::Unbound
                | Answered::Done,
            ) => None,
            Err(error) => Some(Self::Ended(error)),
        }
    }
}

/// docs/spec/runtime/kernel.yaml, Driven
#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Live,
    Halted { closed: bool },
    Ended { closed: bool },
    Stopped { closed: bool },
}

impl State {
    const fn closed(self) -> bool {
        match self {
            Self::Live => false,
            Self::Halted { closed } | Self::Ended { closed } | Self::Stopped { closed } => closed,
        }
    }
}

impl Client {
    #[cfg(feature = "counters")]
    pub(crate) fn stall(&self) -> String {
        self.driver.stall()
    }

    /// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/sync/reclaim.yaml, Taken
    #[cfg(feature = "counters")]
    pub(crate) const fn remint(&mut self) {
        self.driver.remint();
    }

    /// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/sync/reclaim.yaml, Sealed
    #[cfg(feature = "counters")]
    pub(crate) fn smuggle(&mut self, id: [u8; 16]) -> [u8; 8] {
        self.driver.smuggle(id)
    }

    pub(crate) fn open(
        options: RemoteOptions,
        provider: Option<(u32, u32)>,
        store: Arc<EmbeddedStore>,
        entropy: Entropy,
        now: Time,
        operations: &mut Operations,
        mismatched: bool,
    ) -> Result<Self, Failure> {
        let mut config = RemoteConfig::try_from(options)?;
        config.provider = provider.map(|(provider, _)| provider);
        Ok(Self {
            driver: Driver::open(
                config,
                store,
                entropy,
                now,
                std::mem::take(operations),
                Caller::Identity.id(),
                mismatched,
            )
            .map_err(Failure::from)?,
            effects: Vec::new(),
            out: Vec::new(),
            arrived: 0,
            waiting: VecDeque::new(),
            frames: VecDeque::new(),
            state: State::Live,
            provider,
            authenticates: VecDeque::new(),
            asked: BTreeMap::new(),
            actions: BTreeMap::new(),
            mutations: BTreeMap::new(),
            queries: BTreeMap::new(),
            lookups: BTreeMap::new(),
            looked: Vec::new(),
            roomed: Vec::new(),
            landed: false,
            report: Report::default(),
        })
    }

    /// docs/spec/sync/peers.yaml, Members
    pub(crate) fn list(
        &mut self,
        now: Time,
        listing: Option<&remote::Card>,
        watches: &mut Watches,
    ) {
        self.send(Input::List(listing), now, watches.names());
    }

    /// docs/spec/sync/peers.yaml, Homes
    pub(crate) fn home(&mut self, now: Time, asked: Vec<remote::Home>, watches: &mut Watches) {
        self.send(Input::Home(asked), now, watches.names());
    }

    /// docs/spec/sync/peers.yaml, Status, Enrolled
    pub(crate) fn placed(
        &mut self,
        now: Time,
        moved: remote::link::room::Moved,
        (store, outbox, watches, broken, sealer): (
            &EmbeddedStore,
            &mut Outbox,
            &mut Watches,
            &mut Broken,
            &mut Sealer,
        ),
    ) {
        watches.rendered(&moved.rows, store, broken);
        self.send(Input::Waited, now, watches.names());
        let released = (self.out.iter()).any(|output| matches!(output, Output::Waited));
        if moved.placed.is_empty()
            && moved.left.is_empty()
            && moved.followed.is_empty()
            && !released
        {
            return;
        }
        self.send(Input::Followed(moved.followed), now, watches.names());
        self.send(Input::Placed(moved.placed), now, watches.names());
        self.send(Input::Left(moved.left), now, watches.names());
        self.drain(store, outbox, watches, broken, sealer);
    }

    /// docs/spec/fields/ids.yaml, Owner
    pub(crate) fn keyed(&mut self, now: Time, key: Option<[u8; 32]>, watches: &mut Watches) {
        self.send(Input::Key(key), now, watches.names());
    }

    /// docs/spec/runtime/kernel.yaml, Barred
    pub(crate) fn bar(
        &mut self,
        now: Time,
        barrier: Option<i64>,
        (store, outbox, watches, broken, sealer): (
            &EmbeddedStore,
            &mut Outbox,
            &mut Watches,
            &mut Broken,
            &mut Sealer,
        ),
    ) {
        self.send(Input::Bar(barrier), now, watches.names());
        self.drain(store, outbox, watches, broken, sealer);
    }

    /// docs/spec/sync/peers.yaml, Return; docs/spec/sync/keys.yaml, Withheld
    pub(crate) fn share(
        &mut self,
        now: Time,
        below: Option<u64>,
        (store, outbox, watches, broken, sealer): (
            &EmbeddedStore,
            &mut Outbox,
            &mut Watches,
            &mut Broken,
            &mut Sealer,
        ),
    ) {
        self.send(Input::Share { below }, now, watches.names());
        self.drain(store, outbox, watches, broken, sealer);
    }

    /// docs/spec/storage/outbox.md, Hidden
    pub(crate) fn relist(
        &mut self,
        now: Time,
        (store, outbox, watches, broken, sealer): (
            &EmbeddedStore,
            &mut Outbox,
            &mut Watches,
            &mut Broken,
            &mut Sealer,
        ),
    ) {
        self.send(Input::Relist, now, watches.names());
        self.drain(store, outbox, watches, broken, sealer);
    }

    /// docs/spec/storage/outbox.md, Hidden
    pub(crate) fn paced(&self, liftable: bool) -> (bool, Option<i64>) {
        self.driver.paced(liftable)
    }

    pub(crate) fn listed(&mut self) -> bool {
        self.driver.listed()
    }

    /// docs/spec/sync/keys.yaml, Held; docs/spec/sync/sealer.yaml, Asked;
    /// docs/spec/sync/remote.yaml, Ended
    pub(crate) fn keyrings(
        &mut self,
        now: Time,
        (store, outbox, watches, broken, sealer): (
            &EmbeddedStore,
            &mut Outbox,
            &mut Watches,
            &mut Broken,
            &mut Sealer,
        ),
    ) {
        if self.ended() {
            return;
        }
        if let Some((reads, appends, reloaded)) = sealer.asks(store, broken) {
            let input = Input::Keyrings {
                reads,
                appends,
                reloaded,
            };
            self.send(input, now, watches.names());
        }
        self.drain(store, outbox, watches, broken, sealer);
    }

    pub(crate) const fn keyring_answers(&mut self) -> &mut Vec<remote::KeyringAnswer> {
        self.driver.keyring_answers()
    }

    /// docs/spec/sync/peers.yaml, Carried
    pub(crate) fn carry(
        &mut self,
        now: Time,
        records: Vec<remote::Carry>,
        (store, outbox, watches, broken, sealer): (
            &EmbeddedStore,
            &mut Outbox,
            &mut Watches,
            &mut Broken,
            &mut Sealer,
        ),
    ) {
        self.send(Input::Carry(records), now, watches.names());
        self.drain(store, outbox, watches, broken, sealer);
    }

    /// docs/spec/sync/keys.yaml, Told
    pub(crate) fn told(&self) -> Option<(String, u64, Vec<remote::Removal>)> {
        self.driver.told()
    }

    /// docs/spec/sync/keys.yaml, Told
    pub(crate) fn answered_told(
        &mut self,
        now: Time,
        declined: bool,
        (store, outbox, watches, broken, sealer): (
            &EmbeddedStore,
            &mut Outbox,
            &mut Watches,
            &mut Broken,
            &mut Sealer,
        ),
    ) {
        self.send(Input::AnsweredTold { declined }, now, watches.names());
        self.drain(store, outbox, watches, broken, sealer);
    }

    /// docs/spec/sync/keys.yaml, Resealed
    pub(crate) fn resealing(&self) -> Option<(String, Vec<remote::Reseal>)> {
        self.driver.resealing()
    }

    /// docs/spec/sync/keys.yaml, Resealed
    pub(crate) fn resealed(
        &mut self,
        now: Time,
        mutation_id: &str,
        (store, outbox, watches, broken, sealer): (
            &EmbeddedStore,
            &mut Outbox,
            &mut Watches,
            &mut Broken,
            &mut Sealer,
        ),
    ) {
        self.send(Input::Resealed(mutation_id), now, watches.names());
        self.drain(store, outbox, watches, broken, sealer);
    }

    pub(crate) fn carried(&mut self) -> Vec<remote::CarriedAnswer> {
        self.driver.carried()
    }

    #[inline(never)]
    pub(crate) fn report(&mut self) -> Report {
        std::mem::take(&mut self.report)
    }

    /// docs/spec/fields/sealed.yaml, Looked
    pub(crate) fn looked(&mut self) -> Vec<Looked> {
        std::mem::take(&mut self.looked)
    }

    pub(crate) fn ended(&self) -> bool {
        matches!(self.state, State::Ended { .. } | State::Stopped { .. })
    }

    /// docs/spec/runtime/kernel.yaml, Driven
    pub(crate) fn running(&self) -> bool {
        self.state == State::Live
    }

    /// docs/spec/patterns.yaml, Subject
    pub(crate) fn speaks(&self) -> Option<Maker> {
        if self.state != State::Live || !self.authenticates.is_empty() {
            return None;
        }
        self.spoken()
    }

    /// docs/spec/patterns.yaml, Subject
    fn spoken(&self) -> Option<Maker> {
        self.driver.speaks().map(|token| {
            Maker::As(match token {
                AuthenticationToken::User(token) => Subject::of(token),
                AuthenticationToken::None => None,
            })
        })
    }

    /// docs/spec/storage/durability.md, Sent
    pub(crate) const fn syncing(&self) -> bool {
        self.driver.syncing()
    }

    /// docs/spec/runtime/kernel.yaml, Driven
    pub(crate) fn owed(&self) -> bool {
        self.driver.interrupted() || !self.waiting.is_empty() || self.driver.keyrings_owed()
    }

    pub(crate) fn unread(&mut self) -> Option<storage::StorageError> {
        self.driver.unread()
    }

    /// docs/spec/patterns.yaml, Readable
    pub(crate) const fn connected(&self) -> bool {
        self.driver.connected()
    }

    /// docs/spec/sync/peers.yaml, Landed
    pub(crate) fn rooms(&mut self) -> storage::room::LandedUnits {
        std::mem::take(&mut self.roomed)
    }

    /// docs/spec/mutations/online.yaml, Woken
    pub(crate) fn landed(&mut self) -> bool {
        std::mem::take(&mut self.landed)
    }

    /// docs/spec/sync/peers.yaml, Answered
    pub(crate) fn paged(&self) -> Option<&dyn storage::room::Covers> {
        self.connected().then_some(self)
    }

    /// docs/spec/sync/driver.yaml, Dial
    pub(crate) const fn renewing(&self) -> bool {
        self.driver.renewing()
    }

    /// docs/spec/patterns.yaml, Readable
    pub(crate) const fn drops(&self) -> u32 {
        self.driver.drops()
    }

    /// docs/spec/patterns.yaml, Readable
    pub(crate) fn last_close_reason(&self) -> &str {
        self.driver.last_close_reason()
    }

    /// docs/spec/patterns.yaml, Readable
    pub(crate) fn inflight(&self) -> (usize, usize, Option<f64>) {
        self.driver.inflight()
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    pub(crate) fn answered(&mut self, op: u32) -> Option<((u32, u32), bool)> {
        self.asked.remove(&op)
    }

    pub(crate) const fn operations(&self) -> &Operations {
        self.driver.operations()
    }

    pub(crate) const fn operations_mut(&mut self) -> &mut Operations {
        self.driver.operations_mut()
    }

    pub(crate) fn retire(self) -> Operations {
        self.driver.retire()
    }

    /// docs/spec/runtime/kernel.yaml, Woken
    pub(crate) fn wake(&self) -> Option<Wake> {
        self.driver.wake()
    }

    pub(crate) fn stop(&mut self, call: Caller) {
        if !self.ended() {
            self.state = State::Halted {
                closed: self.state.closed(),
            };
        }
        self.wait(Input::Call {
            call: call.id(),
            command: Command::Close,
        });
    }

    /// docs/spec/runtime/kernel.yaml, Driven
    pub(crate) fn close(&mut self) {
        self.state = match self.state {
            State::Live | State::Halted { .. } => State::Halted { closed: true },
            State::Ended { .. } => State::Ended { closed: true },
            State::Stopped { .. } => State::Stopped { closed: true },
        };
        self.stop(Caller::Nobody);
    }

    /// docs/spec/runtime/kernel.yaml, Sessioned
    pub(crate) fn action(&mut self, asked: Asked) {
        let Value::Object(object) = asked.args() else {
            return;
        };
        let call = asked.call();
        let command = Command::Action {
            path: asked.path().to_owned(),
            args: object.clone(),
        };
        self.actions.insert(call, asked);
        self.wait(Input::Call {
            call: Caller::Host(call).id(),
            command,
        });
    }

    /// docs/spec/fields/sealed.yaml, Looked
    pub(crate) fn lookup(&mut self, rows: Vec<(String, String)>) {
        let lookup = self
            .lookups
            .last_key_value()
            .map_or_default(|(last, _)| last.wrapping_add(1));
        self.wait(Input::Call {
            call: Caller::Lookup(lookup).id(),
            command: Command::Lookup { rows: rows.clone() },
        });
        self.lookups.insert(lookup, rows);
    }

    /// docs/spec/runtime/kernel.yaml, Sessioned
    pub(crate) fn mutation(&mut self, asked: Asked, witness: storage::Witness) {
        let Value::Object(object) = asked.args() else {
            return;
        };
        let call = asked.call();
        let command = Command::Mutation {
            path: asked.path().to_owned(),
            args: object.clone(),
            request: asked.request(),
            receipt: asked.receipt().cloned(),
            forward: asked
                .forward()
                .cloned()
                .map(|forward| (Box::new(forward), witness)),
        };
        self.mutations.insert(call, asked);
        self.wait(Input::Call {
            call: Caller::Host(call).id(),
            command,
        });
    }

    /// docs/spec/runtime/kernel.yaml, Sessioned
    pub(crate) fn subscribe(
        &mut self,
        watch: u32,
        path: String,
        args: Value,
        provider: Option<u32>,
    ) {
        let Value::Object(args) = args else {
            return;
        };
        self.queries.insert(watch, (path.clone(), provider));
        self.wait(Input::Call {
            call: Caller::Nobody.id(),
            command: Command::Subscribe {
                query: u64::from(watch),
                path,
                args,
            },
        });
    }

    /// docs/spec/runtime/kernel.yaml, Sessioned
    pub(crate) fn unsubscribe(&mut self, watch: u32) {
        if self.queries.remove(&watch).is_none() {
            return;
        }
        self.wait(Input::Call {
            call: Caller::Nobody.id(),
            command: Command::Unsubscribe {
                query: u64::from(watch),
            },
        });
    }

    /// docs/spec/runtime/kernel.yaml, Driven
    pub(crate) fn give(&mut self, input: CoreInput<'_>) {
        let input: Input<'static> = match input {
            CoreInput::Connected { socket, failure } => Input::Connected {
                socket,
                result: failure.map_or(Ok(()), |failure| Err(failure.message)),
            },
            CoreInput::Closed {
                socket,
                reason,
                code,
            } => Input::Closed {
                socket,
                reason,
                code,
            },
            CoreInput::Token { op, token, failure } => Input::Token {
                op,
                result: failure.map_or(Ok(token), |failure| Err(failure.message)),
            },
            CoreInput::Uploaded { op, result } => {
                let result = uploaded(result);
                self.operations_mut().answer(op, &result);
                Input::Uploaded { op, result }
            }
            CoreInput::Downloaded { op, result } => Input::Downloaded {
                op,
                result: match result {
                    DownloadResult::Replied { status } => Ok(status),
                    DownloadResult::Failed { failure } => Err(failure.message),
                },
            },
            CoreInput::Network { online } => Input::Network(online),
            CoreInput::Found { .. }
            | CoreInput::Browsed
            | CoreInput::Endpoint { .. }
            | CoreInput::Observe { .. }
            | CoreInput::Relay { .. }
            | CoreInput::Dialed { .. }
            | CoreInput::Linked { .. }
            | CoreInput::Received { .. }
            | CoreInput::Writable { .. }
            | CoreInput::Unlinked { .. }
            | CoreInput::Slotted { .. }
            | CoreInput::Filled { .. }
            | CoreInput::Emptied { .. }
            | CoreInput::Marked { .. }
            | CoreInput::Frame { .. }
            | CoreInput::Start { .. }
            | CoreInput::Stop { .. }
            | CoreInput::Flush { .. }
            | CoreInput::Fence { .. }
            | CoreInput::Reset { .. }
            | CoreInput::Close { .. }
            | CoreInput::Arrive { .. }
            | CoreInput::Attach { .. }
            | CoreInput::Ack { .. }
            | CoreInput::Keep { .. }
            | CoreInput::Gone { .. }
            | CoreInput::Ended { .. }
            | CoreInput::Heard { .. }
            | CoreInput::Auth { .. }
            | CoreInput::Watch { .. }
            | CoreInput::Unwatch { .. }
            | CoreInput::Unheld { .. }
            | CoreInput::Shown { .. }
            | CoreInput::Commit { .. }
            | CoreInput::Call { .. }
            | CoreInput::Install { .. }
            | CoreInput::Fetched { .. }
            | CoreInput::Abandon { .. }
            | CoreInput::Jobs { .. }
            | CoreInput::Stage { .. }
            | CoreInput::Write { .. }
            | CoreInput::Open { .. }
            | CoreInput::Release { .. }
            | CoreInput::Retire { .. }
            | CoreInput::Applied { .. }
            | CoreInput::Visibility { .. }
            | CoreInput::Pressed => return,
        };
        self.wait(input);
    }

    /// docs/spec/files/upload.yaml, Answer; docs/spec/runtime/kernel.yaml, Reopened
    pub(crate) fn answers(&mut self) {
        for (op, result) in self.operations().answers() {
            self.wait(Input::Uploaded { op, result });
        }
    }

    /// docs/spec/storage/owner.yaml, Suspended
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn resumed(&mut self) {
        self.wait(Input::Resumed);
    }

    /// docs/spec/sync/pages.yaml, Watch; docs/spec/patterns.yaml, Held
    pub(crate) fn command(&mut self, command: Command) {
        self.wait(Input::Call {
            call: Caller::Nobody.id(),
            command,
        });
        self.pull(false);
    }

    /// docs/spec/sync/auth/switch.yaml, `InPlace`
    pub(crate) fn authenticate(&mut self, provider: Option<(u32, u32)>) {
        self.authenticates.push_back(provider);
        self.wait(Input::Call {
            call: Caller::Identity.id(),
            command: Command::Authenticate {
                provider: provider.map(|(provider, _)| provider),
            },
        });
    }

    /// docs/spec/runtime/kernel.yaml, Supervised
    pub(crate) fn pull(&mut self, local_progress: bool) {
        self.wait(Input::Call {
            call: Caller::Nobody.id(),
            command: Command::Pull { local_progress },
        });
    }

    fn wait(&mut self, input: Input<'static>) {
        self.arrived += 1;
        self.waiting.push_back((self.arrived, input));
    }

    /// docs/spec/runtime/kernel.yaml, Driven
    pub(crate) fn arrive<'a>(&mut self, socket: u32, text: Cow<'a, str>) -> Arrived<'a> {
        self.arrived += 1;
        (self.arrived, socket, text)
    }

    /// docs/spec/runtime/kernel.yaml, Driven
    pub(crate) fn hold<'a>(&mut self, frames: impl IntoIterator<Item = Arrived<'a>>) {
        self.frames.extend(
            frames
                .into_iter()
                .map(|(at, socket, text)| (at, socket, text.into_owned())),
        );
    }

    /// docs/spec/runtime/kernel.yaml, Driven
    #[inline(never)]
    pub(crate) fn run(
        &mut self,
        now: Time,
        (store, outbox, watches, broken, sealer): (
            &EmbeddedStore,
            &mut Outbox,
            &mut Watches,
            &mut Broken,
            &mut Sealer,
        ),
        brought: Vec<Arrived<'_>>,
    ) {
        let mut frames = VecDeque::from(brought);
        for (at, socket, text) in std::mem::take(&mut self.frames).into_iter().rev() {
            frames.push_front((at, socket, Cow::Owned(text)));
        }
        self.guarded(Input::Reread, now, watches.names());
        while !self.driver.interrupted() {
            let frame_first = match (frames.front(), self.waiting.front()) {
                (Some((at, socket, _)), waiting) => {
                    (!self.driver.holds(*socket) || self.driver.credit(*socket))
                        && waiting.is_none_or(|(next, _)| at < next)
                }
                (None, _) => false,
            };
            if frame_first {
                let Some((_, socket, text)) = frames.pop_front() else {
                    break;
                };
                outbox.effect(&CoreEffect::Taken { socket });
                self.input(
                    now,
                    Input::Frame {
                        socket,
                        text: &text,
                    },
                    (store, outbox, watches, broken, sealer),
                );
            } else if let Some((_, input)) = self.waiting.pop_front() {
                self.input(now, input, (store, outbox, watches, broken, sealer));
            } else {
                break;
            }
        }
        // docs/spec/runtime/kernel.yaml, Driven
        let held = frames
            .front()
            .is_some_and(|(_, socket, _)| self.driver.holds(*socket));
        self.hold(frames);
        self.send(Input::Queued(held), now, watches.names());
        self.guarded(Input::Due, now, watches.names());
        self.drain(store, outbox, watches, broken, sealer);
    }

    /// docs/spec/runtime/kernel.yaml, Driven
    fn input(
        &mut self,
        now: Time,
        input: Input<'_>,
        (store, outbox, watches, broken, sealer): (
            &EmbeddedStore,
            &mut Outbox,
            &mut Watches,
            &mut Broken,
            &mut Sealer,
        ),
    ) {
        // docs/spec/runtime/kernel.yaml, Driven
        let input = match input {
            Input::Call {
                call,
                command: Command::Close,
            } if self.ended() => {
                self.state = State::Stopped {
                    closed: self.state.closed(),
                };
                self.deliver(
                    Output::Answered {
                        call,
                        answer: Ok(Answered::Done),
                    },
                    store,
                    outbox,
                    watches,
                    broken,
                    sealer,
                );
                return;
            }
            input => input,
        };
        // docs/spec/runtime/kernel.yaml, Driven
        if let Input::Call {
            command: Command::Authenticate { .. },
            ..
        } = &input
        {
            self.provider = self.authenticates.pop_front().flatten();
        }
        // docs/spec/patterns.yaml, Subject
        if let Input::Call {
            call,
            command: Command::Mutation { .. } | Command::Action { .. },
        } = input
            && let Some(Caller::Host(host)) = Caller::decode(call)
            && let Some(asked) = self
                .mutations
                .get(&host)
                .or_else(|| self.actions.get(&host))
            && !asked.goes(self.spoken().as_ref())
        {
            let mut back = vec![call];
            self.waiting.retain(|(_, input)| match input {
                Input::Call {
                    call,
                    command: Command::Mutation { .. } | Command::Action { .. },
                } => {
                    back.push(*call);
                    false
                }
                _ => true,
            });
            for call in back {
                let answer = Err(RemoteError::Closed);
                let output = Output::Answered { call, answer };
                self.deliver(output, store, outbox, watches, broken, sealer);
            }
            return;
        }
        self.guarded(input, now, watches.names());
        self.drain(store, outbox, watches, broken, sealer);
    }

    fn send(&mut self, input: Input<'_>, now: Time, names: &mut dyn Namer) {
        (self.driver).input(input, now, names, &mut self.effects, &mut self.out);
    }

    /// docs/spec/storage/close.md, Settled; docs/spec/sync/remote.yaml, Ended
    fn guarded(&mut self, input: Input<'_>, now: Time, names: &mut dyn Namer) {
        if let Err(payload) = catch_unwind(AssertUnwindSafe(|| self.send(input, now, names))) {
            let exit = RemoteExit::panic(payload.as_ref(), None);
            (self.driver).panicked(exit, &mut self.effects, &mut self.out);
        }
    }

    fn drain(
        &mut self,
        store: &EmbeddedStore,
        outbox: &mut Outbox,
        watches: &mut Watches,
        broken: &mut Broken,
        sealer: &mut Sealer,
    ) {
        for effect in std::mem::take(&mut self.effects) {
            self.release(effect, outbox);
        }
        for output in std::mem::take(&mut self.out) {
            self.deliver(output, store, outbox, watches, broken, sealer);
        }
    }

    fn logged(&mut self, route: Route, logged: &remote::sync::Logged) {
        for owner in self.owners(route) {
            self.report.logs.push((owner, logged.clone()));
        }
    }

    /// docs/spec/runtime/kernel.yaml, Supervised
    fn owners(&self, route: Route) -> Vec<Owner> {
        match route {
            Route::Call(call) => {
                let call = match Caller::decode(call) {
                    Some(Caller::Host(call)) => Some(call),
                    _ => None,
                };
                let asked = call.and_then(|call| self.mutations.get(&call));
                // docs/spec/runtime/kernel.yaml, Supervised; docs/spec/sync/hosted.yaml, Logs
                if let Some((mutation, client)) = asked.and_then(Asked::receipt) {
                    return vec![Owner::Record {
                        mutation: mutation.clone(),
                        worker: Some(client.clone()),
                    }];
                }
                let provider = asked
                    .or_else(|| call.and_then(|call| self.actions.get(&call)))
                    .map(Asked::provider);
                vec![Owner::Provider(provider.flatten())]
            }
            Route::Queries(queries) => {
                let mut providers = BTreeSet::new();
                for query in queries {
                    let held = u32::try_from(query)
                        .ok()
                        .and_then(|query| self.queries.get(&query));
                    providers.extend(held.map(|(_, provider)| *provider));
                }
                providers.into_iter().map(Owner::Provider).collect()
            }
            Route::Record { mutation, worker } => vec![Owner::Record { mutation, worker }],
            Route::Page(key) => vec![Owner::Page(key)],
        }
    }

    fn release(&mut self, effect: Effect, outbox: &mut Outbox) {
        let effect = match effect {
            Effect::Connect {
                socket,
                url,
                header,
            } => CoreEffect::Connect {
                socket,
                url,
                convex_client_header: header,
            },
            Effect::Send { socket, frame } => CoreEffect::Send {
                socket,
                message: frame,
            },
            Effect::Receive { .. } => return,
            Effect::Mark { sends } => return outbox.mark(sends, 0),
            Effect::Close { socket } => CoreEffect::Close { socket },
            Effect::Auth {
                op,
                provider,
                force_refresh,
            } => {
                if let Some(source) = self.provider {
                    self.asked.insert(op, (source, force_refresh));
                }
                CoreEffect::Auth {
                    op,
                    provider,
                    force_refresh_token: force_refresh,
                }
            }
            Effect::Upload { op, request } => CoreEffect::Upload {
                op,
                upload: request,
            },
            Effect::Download { op, url, chunk } => CoreEffect::Download { op, url, chunk },
            Effect::Cancel { op } => CoreEffect::Cancel { op },
        };
        outbox.effect(&effect);
    }

    fn deliver(
        &mut self,
        output: Output,
        store: &EmbeddedStore,
        outbox: &mut Outbox,
        watches: &mut Watches,
        broken: &mut Broken,
        sealer: &mut Sealer,
    ) {
        match output {
            Output::Waited => {}
            Output::Results(results) => {
                self.results(results, (store, broken, sealer), outbox, watches);
            }
            Output::Refused => {
                self.report.refused = self.provider;
            }
            Output::Log { route, logged } => self.logged(route, &logged),
            Output::Landed(mut landed) => {
                self.roomed.append(&mut landed.units);
                self.landed = true;
                watches.landed(&landed, (outbox, broken, sealer));
            }
            Output::Status(tick) => {
                if tick.reconnected {
                    self.report.connections = self.report.connections.saturating_add(1);
                }
                match &mut self.report.tick {
                    Some(folded) => folded.then(tick),
                    None => self.report.tick = Some(tick),
                }
            }
            Output::Answered { call, answer } => {
                let call = match Caller::decode(call) {
                    None => return self.unaddressable(store, outbox, watches, broken, sealer),
                    Some(Caller::Nobody) => return,
                    Some(Caller::Identity) => {
                        let Some(answer) = Read::decode(answer) else {
                            return;
                        };
                        self.report.identities.push(Negotiation {
                            provider: self.provider,
                            answer,
                        });
                        return;
                    }
                    Some(Caller::Lookup(lookup)) => {
                        if let Some(rows) = self.lookups.remove(&lookup) {
                            self.looked.push((rows, answer));
                        }
                        return;
                    }
                    Some(Caller::Host(call)) => call,
                };
                if let Some(asked) = self.mutations.remove(&call) {
                    return self.mutated(
                        asked,
                        answer,
                        (store, broken, sealer),
                        outbox,
                        watches.sequence(),
                    );
                }
                let answer = match (self.actions.remove(&call), answer) {
                    // docs/spec/patterns.yaml, Subject
                    (Some(asked), Err(RemoteError::Closed | RemoteError::Exited(_)))
                        if !self.state.closed() =>
                    {
                        return self.report.actions.push(asked);
                    }
                    (Some(asked), Ok(Answered::Action(end))) => {
                        crate::hosted::answer(asked.path(), Ok(end), self.state.closed())
                    }
                    (Some(asked), Err(error)) => {
                        crate::hosted::answer(asked.path(), Err(error), self.state.closed())
                    }
                    (_, answer) => answered(answer),
                };
                outbox.settle((store, broken, sealer), call, answer);
            }
            Output::Ended(ended) => {
                self.state = match self.state {
                    State::Halted { closed } => State::Stopped { closed },
                    state => State::Ended {
                        closed: state.closed(),
                    },
                };
                // docs/spec/fields/sealed.yaml, Looked
                for rows in std::mem::take(&mut self.lookups).into_values() {
                    self.looked.push((rows, Err(RemoteError::Closed)));
                }
                // docs/spec/runtime/kernel.yaml, Driven
                for (_, socket, _) in self.frames.drain(..) {
                    outbox.effect(&CoreEffect::Taken { socket });
                }
                self.report.exit = Some(ended);
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Driven
    fn results(
        &self,
        results: Vec<(u64, Arc<remote::sync::FunctionResult>)>,
        (store, broken, sealer): (&EmbeddedStore, &mut Broken, &mut Sealer),
        outbox: &mut Outbox,
        watches: &Watches,
    ) {
        let at = watches.at();
        for (query, result) in results {
            let Ok(watch) = u32::try_from(query) else {
                continue;
            };
            let Some((path, _)) = self.queries.get(&watch) else {
                continue;
            };
            let answer = crate::hosted::answered(path, &result);
            outbox.publish((store, &mut *broken, &mut *sealer), watch, at, Some(answer));
        }
    }

    /// docs/spec/runtime/kernel.yaml, Sessioned; docs/spec/sync/hosted.yaml, Resolved
    fn mutated(
        &mut self,
        asked: Asked,
        answer: Result<Answered, RemoteError>,
        (store, broken, sealer): (&EmbeddedStore, &mut Broken, &mut Sealer),
        outbox: &mut Outbox,
        at: u64,
    ) {
        let call = asked.call();
        match answer {
            Ok(Answered::Mutation(remote::ActionEnd::Answered(
                remote::sync::FunctionResult::Value(value),
            ))) if asked.forward().is_some() => {
                match value.value().ok().and_then(Forwarded::decode) {
                    Some(Forwarded::Ran(value)) => {
                        let answer = CoreAnswer::Returned {
                            value: value.encode(),
                        };
                        self.kept(&asked, &answer);
                        outbox.settle_at((store, broken, sealer), call, answer, at, On::Deployment);
                    }
                    // docs/spec/storage/outbox.md, Twice
                    Some(Forwarded::Refused {
                        message,
                        data,
                        barred,
                    }) => {
                        let answer = crate::hosted::threw(asked.path(), message, data);
                        self.kept(&asked, &answer);
                        if let Some(barred) = barred {
                            outbox.barred(call, barred);
                        }
                        outbox.settle((store, broken, sealer), call, answer);
                    }
                    // docs/spec/storage/outbox.md, Late
                    Some(Forwarded::Reclaimed) => {
                        let code = RejectionCode::Reclaimed;
                        let failure = Failure {
                            path: Some(asked.path().to_owned()),
                            ..Failure::coded(code.as_str(), code.text())
                        };
                        let answer = CoreAnswer::Threw { failure };
                        self.kept(&asked, &answer);
                        outbox.settle((store, broken, sealer), call, answer);
                    }
                    None => {
                        let failure = Failure::coded(
                            "EMBEDDED_INVARIANT",
                            "the deployment answered a forwarded call with no forwarded answer",
                        );
                        outbox.settle(
                            (store, broken, sealer),
                            call,
                            CoreAnswer::Failed { failure },
                        );
                    }
                }
            }
            // docs/spec/mutations/online.yaml, Barrier
            Ok(Answered::Mutation(remote::ActionEnd::Answered(
                remote::sync::FunctionResult::ConvexError(ref error),
            ))) if asked.forwards() && limited(&error.data) => {
                if self.state.closed() {
                    let answer = crate::hosted::unanswered(true, storage::StorageError::Closed);
                    outbox.settle((store, broken, sealer), call, answer);
                } else {
                    let refusal = remote::Refusal::Limit;
                    self.report.unsent.push(asked.refusing(refusal));
                }
            }
            Ok(Answered::Unanswered { sent, .. }) if self.state.closed() => {
                let answer = crate::hosted::unanswered(sent, storage::StorageError::Closed);
                outbox.settle((store, broken, sealer), call, answer);
            }
            Ok(Answered::Unanswered { request, sent }) => {
                self.report.unsent.push(asked.numbered(request, sent));
            }
            Ok(Answered::Unbound) if self.state.closed() => {
                let answer = crate::hosted::answer(asked.path(), Err(RemoteError::Closed), true);
                outbox.settle((store, broken, sealer), call, answer);
            }
            // docs/spec/patterns.yaml, Subject
            Ok(Answered::Unbound) => self.report.unsent.push(asked.unnumbered()),
            Ok(Answered::Mutation(end)) => {
                let answer = crate::hosted::answer(asked.path(), Ok(end), true);
                self.kept(&asked, &answer);
                if matches!(answer, CoreAnswer::Returned { .. }) {
                    outbox.settle_at((store, broken, sealer), call, answer, at, On::Deployment);
                } else {
                    outbox.settle((store, broken, sealer), call, answer);
                }
            }
            Err(RemoteError::Closed | RemoteError::Exited(_)) if !self.state.closed() => {
                self.report.unsent.push(asked);
            }
            Err(error) => {
                let answer = crate::hosted::answer(asked.path(), Err(error), self.state.closed());
                outbox.settle((store, broken, sealer), call, answer);
            }
            Ok(answer) => outbox.settle((store, broken, sealer), call, answered(Ok(answer))),
        }
    }

    /// docs/spec/runtime/kernel.yaml, Sessioned; docs/spec/runtime/tabs.yaml, Hosted
    fn kept(&mut self, asked: &Asked, answer: &CoreAnswer) {
        if let (Some((mutation, client)), CoreAnswer::Returned { .. } | CoreAnswer::Threw { .. }) =
            (asked.receipt(), answer)
        {
            self.report
                .answers
                .push((mutation.clone(), client.clone(), answer.clone()));
        }
    }

    /// docs/spec/runtime/kernel.yaml, Driven
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn unaddressable(
        &mut self,
        store: &EmbeddedStore,
        outbox: &mut Outbox,
        watches: &mut Watches,
        broken: &mut Broken,
        sealer: &mut Sealer,
    ) {
        let exit = RemoteExit {
            code: "EMBEDDED_INVARIANT",
            message: "an id exceeds the host wire's range".to_owned(),
            ending: remote::Halt::Terminal,
        };
        (self.driver).panicked(exit, &mut self.effects, &mut self.out);
        self.drain(store, outbox, watches, broken, sealer);
    }
}

/// docs/spec/runtime/kernel.yaml, Driven
pub(crate) fn uploaded(result: UploadResult) -> Result<remote::upload::RemoteUploadReply, String> {
    match result {
        UploadResult::Replied { reply } => Ok(reply),
        UploadResult::Failed { failure } => Err(failure.message),
    }
}

/// docs/spec/sync/push.yaml, Forward
enum Forwarded {
    Ran(Value),
    /// docs/spec/storage/outbox.md, Twice
    Refused {
        message: String,
        data: Option<Value>,
        /// docs/spec/mutations/online.yaml, Barrier
        barred: Option<remote::Refusal>,
    },
    /// docs/spec/storage/outbox.md, Late
    Reclaimed,
}

impl Forwarded {
    fn decode(answer: Value) -> Option<Self> {
        let Value::Object(mut answer) = answer else {
            return None;
        };
        if let Some(Value::Boolean(true)) = answer.get("reclaimed") {
            return Some(Self::Reclaimed);
        }
        match answer.remove("refused") {
            Some(Value::Object(mut refused)) => match refused.remove("message") {
                Some(Value::String(message)) => Some(Self::Refused {
                    message,
                    data: refused.remove("data"),
                    barred: match refused.get("barred").and_then(Value::as_str) {
                        Some("sealed") => Some(remote::Refusal::Sealed),
                        Some("unheld") => Some(remote::Refusal::Unheld),
                        Some("limit") => Some(remote::Refusal::Limit),
                        _ => None,
                    },
                }),
                _ => None,
            },
            _ => answer.remove("value").map(Self::Ran),
        }
    }
}

/// docs/spec/mutations/online.yaml, Barrier
fn limited(data: &Value) -> bool {
    let text = |name| data.get(name).and_then(Value::as_str);
    text("code") == Some("EMBEDDED_INADMISSIBLE") && text("refusal") == Some("limitExceeded")
}

fn answered(answer: Result<Answered, RemoteError>) -> CoreAnswer {
    match answer {
        Ok(_) => CoreAnswer::Done,
        Err(error) => CoreAnswer::Failed {
            failure: Failure::from(error),
        },
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
pub(crate) fn exited(exit: &RemoteExit) -> Failure {
    Failure::coded(exit.code, format!("remote driver exited: {}", exit.message))
}

impl storage::room::Covers for Client {
    /// docs/spec/sync/peers.yaml, Answered
    fn covers(&self, page: value::QueryKey) -> bool {
        self.driver.covers(page)
    }
}
