//! The replication client on the core's thread: the driver, the inputs that wait for the store's
//! gate, and the frames that wait for the driver's credit. Every effect the driver answers with is
//! released through the outbox, in order; the host performs it and hands back its completion. What
//! the supervisor acts on (the turns' ticks, the identity read, the driver's end) is kept for it
//! as the run's [`Report`].

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use binding::{
    CoreAnswer, CoreEffect, CoreInput, Failure, HostFailure, RemoteOptions, Upload, UploadReply,
};
use remote::{
    AcceptedIdentity, Answered, Command, Effect, Input, Operations, RemoteConfig, RemoteDriver,
    RemoteError, RemoteExit, RemoteScope, RemoteTick, Route, Wake,
};
use storage::EmbeddedStore;
use value::{Entropy, Time, Value};

use crate::hosted::Asked;
use crate::outbox::{On, Outbox};
use crate::watches::Watches;

/// A frame of the host's socket with the order it arrived in, lent from the buffer it was decoded
/// from until the turn that does not take it on its credit keeps it.
pub(crate) type Arrived<'a> = (u64, u32, Cow<'a, str>);

/// Who a call to the driver answers: no one, the supervisor's identity read, whose answer the
/// run's report keeps, or the host's call.
#[derive(Clone, Copy)]
pub(crate) enum Caller {
    Nobody,
    Identity,
    Host(u32),
}

impl Caller {
    const NOBODY: u64 = 1 << 32;
    const IDENTITY: u64 = (1 << 32) + 1;

    fn id(self) -> u64 {
        match self {
            Self::Host(call) => u64::from(call),
            Self::Nobody => Self::NOBODY,
            Self::Identity => Self::IDENTITY,
        }
    }

    fn decode(id: u64) -> Option<Self> {
        match (u32::try_from(id), id) {
            (Ok(call), _) => Some(Self::Host(call)),
            (Err(_), Self::NOBODY) => Some(Self::Nobody),
            (Err(_), Self::IDENTITY) => Some(Self::Identity),
            (Err(_), _) => None,
        }
    }
}

pub(crate) struct Client {
    driver: RemoteDriver,
    arrived: u64,
    waiting: VecDeque<(u64, Input<'static>)>,
    frames: VecDeque<(u64, u32, String)>,
    state: State,
    /// The token provider the session authenticates with, and which of its sources.
    provider: Option<(u32, u32)>,
    /// The sources the `Authenticate` inputs waiting for the driver authenticate with, in order.
    authenticates: VecDeque<Option<(u32, u32)>>,
    /// The path of each action the session runs, by its call: an error it ends with names it.
    actions: BTreeMap<u32, (String, Option<u32>)>,
    /// Each mutation the session runs, by its call, kept whole: one the session ends before its
    /// answer goes on the next.
    mutations: BTreeMap<u32, Asked>,
    /// The path of each watch's query the session holds, by the watch, and the provider whose
    /// client prints the lines of its answers.
    queries: BTreeMap<u32, (String, Option<u32>)>,
    report: Report,
}

/// What the client's runs did since the supervisor last took it: the turns' ticks folded in
/// order, the sockets that opened, the identity reads' answers in order, and how the driver
/// ended.
#[derive(Default)]
pub(crate) struct Report {
    pub(crate) tick: Option<RemoteTick>,
    pub(crate) connections: u32,
    pub(crate) identities: Vec<Negotiation>,
    pub(crate) refused: Option<(u32, u32)>,
    pub(crate) exit: Option<Result<(), RemoteExit>>,
    /// The mutations the driver ended before sending, in the order they came.
    pub(crate) unsent: Vec<Asked>,
    /// The console output of the answers received, in order, and whose client prints each.
    pub(crate) logs: Vec<(Owner, remote::sync::Logged)>,
    pub(crate) answers: Vec<(String, String, CoreAnswer)>,
}

/// The client that prints the lines of a deployment answer: the provider that made the call, or
/// one the core finds from the author of a record or the watches of a page's retained result.
pub(crate) enum Owner {
    Provider(Option<u32>),
    Record {
        mutation: String,
        worker: Option<String>,
    },
    Page(String),
}

/// An answer of the session's identity read: the provider the session authenticated with when it
/// came, and what the deployment accepted. Every answer is kept, since the driver wrote the
/// store's identity before it reported one.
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
                | Answered::Unanswered { .. }
                | Answered::Done,
            ) => None,
            Err(error) => Some(Self::Ended(error)),
        }
    }
}

/// Where the driver stands: running, asked to stop by the host's call, ended on its own (its calls
/// answer how until the host stops it), or ended by the host's stop.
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
    pub(crate) const fn looks(&self) -> u64 {
        self.driver.looks()
    }

    #[cfg(feature = "counters")]
    pub(crate) fn stall(&self) -> String {
        self.driver.stall()
    }

    pub(crate) fn open(
        options: RemoteOptions,
        provider: Option<(u32, u32)>,
        store: Arc<EmbeddedStore>,
        entropy: Entropy,
        now: Time,
        operations: &mut Operations,
    ) -> Result<Self, Failure> {
        let mut config = RemoteConfig::try_from(options)?;
        config.provider = provider.map(|(provider, _)| provider);
        Ok(Self {
            driver: RemoteDriver::open(
                config,
                store,
                entropy,
                now,
                std::mem::take(operations),
                Caller::Identity.id(),
            )
            .map_err(Failure::from)?,
            arrived: 0,
            waiting: VecDeque::new(),
            frames: VecDeque::new(),
            state: State::Live,
            provider,
            authenticates: VecDeque::new(),
            actions: BTreeMap::new(),
            mutations: BTreeMap::new(),
            queries: BTreeMap::new(),
            report: Report::default(),
        })
    }

    /// docs/spec/sync/peers.yaml, Members
    pub(crate) fn list(&mut self, now: Time, listing: Option<&remote::Card>) {
        self.driver.list(now, listing);
    }

    /// docs/spec/sync/peers.yaml, Homes
    pub(crate) fn home(&mut self, now: Time, asked: &[remote::Home]) {
        self.driver.home(now, asked);
    }

    /// docs/spec/sync/peers.yaml, Released, Ranked
    pub(crate) fn placed(
        &mut self,
        now: Time,
        (held, left): (Vec<storage::PlacedHeld>, Vec<storage::LeftHeld>),
    ) {
        self.driver.placed(now, held);
        self.driver.left(now, left);
    }

    /// docs/spec/fields/log.yaml, Followed
    pub(crate) fn wanted(&mut self, now: Time) {
        self.driver.wanted(now);
    }

    /// docs/spec/sync/peers.yaml, Return
    pub(crate) fn share(&mut self, now: Time, below: Option<u64>, asked: Option<u64>) {
        self.driver.share(now, below, asked);
    }

    /// docs/spec/sync/pages.yaml, Echo
    pub(crate) fn resolve(&mut self, now: Time, inserts: Vec<(String, String)>) {
        self.driver.resolve(now, inserts);
    }

    pub(crate) fn listed(&mut self) -> bool {
        self.driver.listed()
    }

    /// docs/spec/sync/keys.yaml, Held
    pub(crate) fn keyrings(
        &mut self,
        now: Time,
        reads: BTreeMap<String, remote::KeyringRead>,
        appends: Vec<remote::KeyringAppend>,
        reloaded: bool,
    ) {
        self.driver.keyrings(now, reads, appends, reloaded);
    }

    pub(crate) fn keyring_answers(&mut self) -> Vec<remote::KeyringAnswer> {
        self.driver.keyring_answers()
    }

    /// docs/spec/mutations/admission.yaml, Carried: hands the driver the records the session
    /// released to push, releasing what the driver answers at once.
    pub(crate) fn carry(
        &mut self,
        now: Time,
        records: Vec<remote::Carry>,
        outbox: &mut Outbox,
        watches: &mut Watches,
    ) {
        self.driver.carry(now, records);
        for effect in self.driver.effects() {
            self.release(effect, outbox, watches);
        }
    }

    pub(crate) fn carried(&mut self) -> Vec<remote::CarriedAnswer> {
        self.driver.carried()
    }

    /// docs/spec/sync/peers.yaml, Ranked
    pub(crate) fn rooms(&mut self) -> Vec<Vec<u8>> {
        self.driver.rooms()
    }

    #[inline(never)]
    pub(crate) fn report(&mut self) -> Report {
        std::mem::take(&mut self.report)
    }

    pub(crate) fn awake(&self, key: &str) -> bool {
        self.driver.awake(key)
    }

    pub(crate) fn sent(&self, subscription: &remote::RemoteSubscription) -> bool {
        self.driver.sent(subscription)
    }

    pub(crate) fn ended(&self) -> bool {
        matches!(self.state, State::Ended { .. } | State::Stopped { .. })
    }

    /// Whether the driver runs and no stop was asked of it.
    pub(crate) fn running(&self) -> bool {
        self.state == State::Live
    }

    /// Whether inputs wait for the client's next run.
    pub(crate) fn owed(&self) -> bool {
        !self.waiting.is_empty()
    }

    /// Whether the session's socket is open: Convex's `isWebSocketConnected`.
    pub(crate) const fn connected(&self) -> bool {
        self.driver.connected()
    }

    /// The session's failed attempts since the deployment last answered it.
    pub(crate) const fn drops(&self) -> u32 {
        self.driver.drops()
    }

    /// Why the session's last connection ended.
    pub(crate) fn last_close_reason(&self) -> &str {
        self.driver.last_close_reason()
    }

    /// The mutations and actions in flight, and the wall instant the oldest was requested at.
    pub(crate) fn inflight(&self) -> (usize, usize, Option<f64>) {
        self.driver.inflight()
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

    /// The earliest instant one of the driver's clocks comes due at.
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

    /// The store closes: the driver stops, and an action in flight is indeterminate.
    pub(crate) fn close(&mut self) {
        self.state = match self.state {
            State::Live | State::Halted { .. } => State::Halted { closed: true },
            State::Ended { .. } => State::Ended { closed: true },
            State::Stopped { .. } => State::Stopped { closed: true },
        };
        self.stop(Caller::Nobody);
    }

    /// Runs the deployment's action `path` for the host's call `call`.
    pub(crate) fn action(&mut self, call: u32, path: String, args: Value, provider: Option<u32>) {
        let Value::Object(args) = args else {
            return;
        };
        self.actions.insert(call, (path.clone(), provider));
        self.wait(Input::Call {
            call: Caller::Host(call).id(),
            command: Command::Action { path, args },
        });
    }

    /// Runs the deployment's mutation `asked` for the host's call that asked it.
    pub(crate) fn mutation(&mut self, asked: Asked) {
        let Value::Object(object) = asked.args() else {
            return;
        };
        let call = asked.call();
        let command = Command::Mutation {
            path: asked.path().to_owned(),
            args: object.clone(),
            request: asked.request(),
            receipt: asked.receipt().cloned(),
            forward: asked.forward(),
        };
        self.mutations.insert(call, asked);
        self.wait(Input::Call {
            call: Caller::Host(call).id(),
            command,
        });
    }

    /// Adds the deployment's query `path` the watch `watch` reads to the session's query set.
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

    /// Takes the watch `watch` out of the session's query set.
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

    /// Queues one of the host's inputs for the driver's next run.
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
            CoreInput::Uploaded { op, reply, failure } => Input::Uploaded {
                op,
                result: uploaded(reply, failure),
            },
            CoreInput::Downloaded {
                op,
                status,
                failure,
            } => Input::Downloaded {
                op,
                result: match (status, failure) {
                    (Some(status), None) => Ok(status),
                    (_, failure) => Err(failure.map_or_default(|failure| failure.message)),
                },
            },
            CoreInput::Network { online } => Input::Network(online),
            CoreInput::Found { .. }
            | CoreInput::Browsed
            | CoreInput::Endpoint { .. }
            | CoreInput::Observe { .. }
            | CoreInput::Relay { .. }
            | CoreInput::Session { .. }
            | CoreInput::Dialed { .. }
            | CoreInput::Linked { .. }
            | CoreInput::Received { .. }
            | CoreInput::Writable { .. }
            | CoreInput::Channeled { .. }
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
            | CoreInput::Visibility { .. } => return,
        };
        self.wait(input);
    }

    /// Hands the driver what moved in the watches' hosted scope, and the pull that lines its pages
    /// up with it.
    pub(crate) fn scope(&mut self, scope: RemoteScope) {
        self.wait(Input::Call {
            call: Caller::Nobody.id(),
            command: Command::Scope(scope),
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

    /// Pulls; `local_progress` first drains the uploads local writes queued.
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

    /// Stamps a frame of the host's socket with its place among the inputs that wait.
    pub(crate) fn arrive<'a>(&mut self, socket: u32, text: Cow<'a, str>) -> Arrived<'a> {
        self.arrived += 1;
        (self.arrived, socket, text)
    }

    /// Keeps the frames a turn did not feed the driver, copied out of the buffers they lent from.
    pub(crate) fn hold<'a>(&mut self, frames: impl IntoIterator<Item = Arrived<'a>>) {
        self.frames.extend(
            frames
                .into_iter()
                .map(|(at, socket, text)| (at, socket, text.into_owned())),
        );
    }

    /// Feeds the driver what is waiting in arrival order, then fires its clocks come due. The
    /// frames this turn brought are lent from the buffer they arrived in: one the driver has
    /// granted no credit for waits, copied out when the turn ends, and what arrived after it goes
    /// first.
    #[inline(never)]
    pub(crate) fn run(
        &mut self,
        now: Time,
        outbox: &mut Outbox,
        watches: &mut Watches,
        brought: Vec<Arrived<'_>>,
    ) {
        let mut frames = VecDeque::from(brought);
        for (at, socket, text) in std::mem::take(&mut self.frames).into_iter().rev() {
            frames.push_front((at, socket, Cow::Owned(text)));
        }
        loop {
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
                    outbox,
                    watches,
                );
            } else if let Some((_, input)) = self.waiting.pop_front() {
                self.input(now, input, outbox, watches);
            } else {
                break;
            }
        }
        // What is left is a frame of the socket the driver holds, waiting for its credit.
        let held = frames
            .front()
            .is_some_and(|(_, socket, _)| self.driver.holds(*socket));
        self.hold(frames);
        self.driver.queued(now, held);
        if let Err(payload) = catch_unwind(AssertUnwindSafe(|| self.driver.due(now))) {
            self.driver
                .panicked(RemoteExit::panic(payload.as_ref(), None));
        }
        for effect in self.driver.effects() {
            self.release(effect, outbox, watches);
        }
    }

    /// Feeds one input to the driver and releases what it answers. A driver that panics ends: its
    /// calls answer the panic, and nothing it held is used again.
    fn input(&mut self, now: Time, input: Input<'_>, outbox: &mut Outbox, watches: &mut Watches) {
        // An ended driver's earlier queued calls must settle before stop lets the core drop it.
        let input = match input {
            Input::Call {
                call,
                command: Command::Close,
            } if self.ended() => {
                self.state = State::Stopped {
                    closed: self.state.closed(),
                };
                self.release(
                    Effect::Answer {
                        call,
                        answer: Ok(Answered::Done),
                    },
                    outbox,
                    watches,
                );
                return;
            }
            input => input,
        };
        // The session is the new provider's from the input that moves it on: an identity the run
        // read before it answered the provider it replaced.
        if let Input::Call {
            command: Command::Authenticate { .. },
            ..
        } = &input
        {
            self.provider = self.authenticates.pop_front().flatten();
        }
        if let Err(payload) = catch_unwind(AssertUnwindSafe(|| self.driver.input(now, input))) {
            self.driver
                .panicked(RemoteExit::panic(payload.as_ref(), None));
        }
        for effect in self.driver.effects() {
            self.release(effect, outbox, watches);
        }
    }

    fn logged(&mut self, route: Route, logged: &remote::sync::Logged) {
        for owner in self.owners(route) {
            self.report.logs.push((owner, logged.clone()));
        }
    }

    /// The clients that print the lines of an answer routed `route`.
    fn owners(&self, route: Route) -> Vec<Owner> {
        match route {
            Route::Call(call) => {
                let call = u32::try_from(call).ok();
                let asked = call.and_then(|call| self.mutations.get(&call));
                // docs/spec/sync/hosted.yaml, Logs: a client outlives the provider that asked.
                if let Some((mutation, client)) = asked.and_then(Asked::receipt) {
                    return vec![Owner::Record {
                        mutation: mutation.clone(),
                        worker: Some(client.clone()),
                    }];
                }
                let provider = asked.map(Asked::provider).or_else(|| {
                    call.and_then(|call| self.actions.get(&call))
                        .map(|(_, provider)| *provider)
                });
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

    fn release(&mut self, effect: Effect, outbox: &mut Outbox, watches: &mut Watches) {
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
            Effect::Close { socket } => CoreEffect::Close { socket },
            Effect::Auth {
                op,
                provider,
                force_refresh,
            } => CoreEffect::Auth {
                op,
                provider,
                force_refresh_token: force_refresh,
            },
            Effect::Upload { op, request } => CoreEffect::Upload {
                op,
                upload: Upload {
                    size: request.size,
                    content_type: request.content_type,
                    upload_url: request.upload_url,
                },
            },
            Effect::Download { op, url, chunk } => CoreEffect::Download { op, url, chunk },
            Effect::Cancel { op } => CoreEffect::Cancel { op },
            Effect::Results(results) => return self.results(results, outbox, watches),
            Effect::Refused => {
                self.report.refused = self.provider;
                return;
            }
            Effect::Log { route, logged } => return self.logged(route, &logged),
            Effect::Tick(tick) => {
                watches.remote(&tick, outbox);
                if tick.reconnected {
                    self.report.connections = self.report.connections.saturating_add(1);
                }
                match &mut self.report.tick {
                    Some(folded) => folded.then(tick),
                    None => self.report.tick = Some(tick),
                }
                return;
            }
            Effect::Answer { call, answer } => {
                let call = match Caller::decode(call) {
                    None => return self.unaddressable(outbox, watches),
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
                    Some(Caller::Host(call)) => call,
                };
                if let Some(asked) = self.mutations.remove(&call) {
                    return self.mutated(asked, answer, outbox, watches.sequence());
                }
                let answer = match (self.actions.remove(&call), answer) {
                    (Some((path, _)), Ok(Answered::Action(end))) => {
                        crate::hosted::answer(&path, Ok(end), self.state.closed())
                    }
                    (Some((path, _)), Err(error)) => {
                        crate::hosted::answer(&path, Err(error), self.state.closed())
                    }
                    (_, answer) => answered(answer),
                };
                outbox.settle(call, answer);
                return;
            }
            Effect::Ended(ended) => {
                self.state = match self.state {
                    State::Halted { closed } => State::Stopped { closed },
                    state => State::Ended {
                        closed: state.closed(),
                    },
                };
                // No driver reads these frames now: each is let go, so its socket's reader moves on.
                for (_, socket, _) in self.frames.drain(..) {
                    outbox.effect(&CoreEffect::Taken { socket });
                }
                self.report.exit = Some(ended);
                return;
            }
        };
        outbox.effect(&effect);
    }

    /// Publishes each result of the deployment's queries one transition moved, together.
    fn results(
        &self,
        results: Vec<(u64, Arc<remote::sync::FunctionResult>)>,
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
            outbox.publish(watch, at, Some(answer));
        }
    }

    /// Answers the deployment's mutation `asked`, or keeps it for the next driver when this one
    /// ended before its answer: under the number it was sent with, which the core's session
    /// keeps, so the deployment runs it once. The store's close leaves no next session: one a
    /// socket took is indeterminate. One that returned waits for every watch of its client's that
    /// owes an answer for a change up to `at`, the landing that brought its rows among them
    /// (docs/spec/sync/hosted.yaml, Resolved).
    fn mutated(
        &mut self,
        asked: Asked,
        answer: Result<Answered, RemoteError>,
        outbox: &mut Outbox,
        at: u64,
    ) {
        let call = asked.call();
        match answer {
            Ok(Answered::Mutation(remote::ActionEnd::Answered(
                remote::sync::FunctionResult::Value(value),
            ))) if asked.forward() => {
                let Some(value) = value.value().ok().and_then(forwarded) else {
                    let failure = Failure::coded(
                        "EMBEDDED_INVARIANT",
                        "the deployment answered a forwarded call with no forwarded answer",
                    );
                    return outbox.settle(call, CoreAnswer::Failed { failure });
                };
                let answer = CoreAnswer::Returned {
                    value: value.encode(),
                };
                self.kept(&asked, &answer);
                outbox.settle_at(call, answer, at, On::Deployment);
            }
            Ok(Answered::Unanswered { sent, .. }) if self.state.closed() => {
                let end = if sent {
                    Ok(remote::ActionEnd::Lost)
                } else {
                    Err(RemoteError::Closed)
                };
                outbox.settle(call, crate::hosted::answer(asked.path(), end, true));
            }
            Ok(Answered::Unanswered { request, .. }) => {
                self.report.unsent.push(asked.numbered(request));
            }
            Ok(Answered::Mutation(end)) => {
                let answer = crate::hosted::answer(asked.path(), Ok(end), true);
                self.kept(&asked, &answer);
                if matches!(answer, CoreAnswer::Returned { .. }) {
                    outbox.settle_at(call, answer, at, On::Deployment);
                } else {
                    outbox.settle(call, answer);
                }
            }
            Err(RemoteError::Closed | RemoteError::Exited(_)) if !self.state.closed() => {
                self.report.unsent.push(asked);
            }
            Err(error) => {
                let answer = crate::hosted::answer(asked.path(), Err(error), self.state.closed());
                outbox.settle(call, answer);
            }
            Ok(answer) => outbox.settle(call, answered(Ok(answer))),
        }
    }

    /// docs/spec/runtime/tabs.yaml, Hosted.
    fn kept(&mut self, asked: &Asked, answer: &CoreAnswer) {
        if let (Some((mutation, client)), CoreAnswer::Returned { .. } | CoreAnswer::Threw { .. }) =
            (asked.receipt(), answer)
        {
            self.report
                .answers
                .push((mutation.clone(), client.clone(), answer.clone()));
        }
    }

    /// An id the host's wire cannot carry ends the driver with a typed failure.
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn unaddressable(&mut self, outbox: &mut Outbox, watches: &mut Watches) {
        self.driver.panicked(RemoteExit {
            code: "EMBEDDED_INVARIANT",
            message: "an id exceeds the host wire's range".to_owned(),
            ending: remote::Halt::Terminal,
        });
        for effect in self.driver.effects() {
            self.release(effect, outbox, watches);
        }
    }
}

/// A POST's completion as the driver takes it: the reply, or why the host has none.
pub(crate) fn uploaded(
    reply: Option<UploadReply>,
    failure: Option<HostFailure>,
) -> Result<remote::upload::RemoteUploadReply, String> {
    match (reply, failure) {
        (Some(reply), None) => Ok(remote::upload::RemoteUploadReply {
            status: reply.status,
            body: reply.body,
        }),
        (_, failure) => Err(failure.map_or_default(|failure| failure.message)),
    }
}

/// docs/spec/sync/push.yaml, Forward
fn forwarded(answer: Value) -> Option<Value> {
    let Value::Object(mut answer) = answer else {
        return None;
    };
    answer.remove("value")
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
