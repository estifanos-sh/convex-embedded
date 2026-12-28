//! docs/spec/sync/driver.yaml, Link

use std::collections::BTreeMap;

use uuid::Uuid;

use super::{
    Effect, Output,
    clock::{Close, Silence},
    identity::{Auth, Followed, unnamed},
    ops::{Host, OpId, Operations, Waiter},
};
use crate::{
    ConvexArgs, RemoteResult, RemoteTick,
    config::{RemoteConfig, RemoteFunction},
    push::ReplicaId,
    store::{Access, Store},
    sync::{
        Answered, ClientMessage, SerializedArgs, ServerMessage, SessionId, SessionRequestSeqNumber,
        SubscriberId, SyncClient, Timestamp, TransitionChunkDecoder, UdfPath,
    },
};

/// docs/spec/sync/driver.yaml, Down
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Down {
    Idle,
    /// docs/spec/sync/remote.yaml, Clocked
    Failed(Close),
    Unreachable,
}

/// docs/spec/sync/driver.yaml, Dial
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Dial {
    Fresh,
    Renewal,
}

/// docs/spec/sync/driver.yaml, Link
#[derive(Debug)]
pub(crate) enum Link {
    Down {
        why: Down,
        drops: u32,
    },
    Token {
        op: OpId,
        dial: Dial,
        drops: u32,
        /// docs/spec/runtime/kernel.yaml, Admitted
        forced: bool,
    },
    Dialed {
        socket: OpId,
        dial: Dial,
        drops: u32,
        silence: Silence,
    },
    /// docs/spec/sync/frames.yaml, Credit
    Open {
        socket: OpId,
        drops: u32,
        answered: bool,
        silence: Silence,
        granted: bool,
        /// docs/spec/sync/link.yaml, Chunked
        chunks: TransitionChunkDecoder,
    },
    Ended {
        drops: u32,
    },
}

impl Link {
    const fn tries(&self) -> u32 {
        match *self {
            Self::Down { drops, .. }
            | Self::Token { drops, .. }
            | Self::Dialed { drops, .. }
            | Self::Open { drops, .. }
            | Self::Ended { drops } => drops,
        }
    }

    /// docs/spec/mutations/online.yaml, Offline
    const fn drops(&self) -> u32 {
        match self {
            Self::Open { answered: true, .. } => 0,
            _ => self.tries(),
        }
    }

    const fn socket(&self) -> Option<OpId> {
        match *self {
            Self::Dialed { socket, .. } | Self::Open { socket, .. } => Some(socket),
            Self::Down { .. } | Self::Token { .. } | Self::Ended { .. } => None,
        }
    }

    const fn awaited(&self) -> Option<OpId> {
        match *self {
            Self::Token { op, .. } => Some(op),
            _ => self.socket(),
        }
    }

    const fn silence(&self) -> Option<Silence> {
        match *self {
            Self::Dialed { silence, .. } | Self::Open { silence, .. } => Some(silence),
            Self::Down { .. } | Self::Token { .. } | Self::Ended { .. } => None,
        }
    }

    /// docs/spec/sync/driver.yaml, Link
    fn step(&self, named: Option<OpId>, input: Input) -> Option<Move> {
        if named.is_some_and(|op| self.awaited() != Some(op)) {
            return None;
        }
        Some(match (self, input) {
            (
                Self::Down {
                    why: Down::Idle, ..
                },
                Input::Need,
            )
            | (
                Self::Down {
                    why: Down::Failed(_) | Down::Unreachable,
                    ..
                },
                Input::Network(true),
            )
            | (Self::Token { .. } | Self::Dialed { .. }, Input::Provided) => {
                Move::Dial(Dial::Fresh)
            }
            (
                Self::Down {
                    why: Down::Failed(_),
                    ..
                },
                Input::Again(dial),
            ) => Move::Dial(dial),
            (
                &Self::Down {
                    why: Down::Failed(_),
                    drops,
                },
                Input::Network(false),
            ) => Move::Rest(Self::Down {
                why: Down::Unreachable,
                drops,
            }),
            (
                Self::Token { .. } | Self::Dialed { .. } | Self::Open { .. },
                Input::Network(false),
            ) => Move::Cut(Cut::new("offline".to_owned(), Close::Unknown, End::Excused)),
            (Self::Dialed { .. } | Self::Open { .. }, Input::Cut(cut)) => Move::Cut(cut),
            // docs/spec/runtime/kernel.yaml, Admitted
            (
                &Self::Token {
                    dial,
                    forced: false,
                    ..
                },
                Input::Token {
                    token,
                    provider: Some(provider),
                },
            ) if unnamed(&token) => Move::Ask { dial, provider },
            (
                &Self::Token { dial, .. },
                Input::Token {
                    token: Ok(token), ..
                },
            ) => Move::Connect { dial, token },
            (
                Self::Token { .. },
                Input::Token {
                    token: Err(error), ..
                },
            ) => Move::Lost(Cut::new(
                format!("no token to resume the session: {error}"),
                Close::Unknown,
                End::Failed,
            )),
            (&Self::Dialed { socket, drops, .. }, Input::Connected(Ok(()))) => {
                Move::Open { socket, drops }
            }
            (Self::Dialed { .. }, Input::Connected(Err(cut)))
            | (Self::Dialed { .. } | Self::Open { .. }, Input::Closed(cut)) => Move::Lost(cut),
            (
                Self::Down { .. }
                | Self::Token { .. }
                | Self::Dialed { .. }
                | Self::Open { .. }
                | Self::Ended { .. },
                Input::Need
                | Input::Again(_)
                | Input::Network(_)
                | Input::Provided
                | Input::Cut(_)
                | Input::Token { .. }
                | Input::Connected(_)
                | Input::Closed(_),
            ) => return None,
        })
    }
}

/// docs/spec/sync/remote.yaml, Linked
enum Input {
    Need,
    /// docs/spec/sync/driver.yaml, Dial
    Again(Dial),
    Network(bool),
    /// docs/spec/sync/auth/claims.yaml, None
    Provided,
    Token {
        token: Result<Option<String>, String>,
        provider: Option<u32>,
    },
    Connected(Result<(), Cut>),
    Closed(Cut),
    Cut(Cut),
}

/// docs/spec/sync/remote.yaml, Linked
enum Move {
    Dial(Dial),
    Ask { dial: Dial, provider: u32 },
    Connect { dial: Dial, token: Option<String> },
    Open { socket: OpId, drops: u32 },
    Cut(Cut),
    Lost(Cut),
    Rest(Link),
}

/// docs/spec/sync/remote.yaml, Clocked; docs/spec/sync/driver.yaml, Reach
struct Cut {
    reason: String,
    close: Close,
    end: End,
}

impl Cut {
    fn new(reason: String, close: Close, end: End) -> Self {
        Self { reason, close, end }
    }

    fn reported(reason: String, end: End) -> Self {
        let close = Close::reported(&reason);
        Self::new(reason, close, end)
    }

    /// docs/spec/sync/driver.yaml, Reach
    fn closed(reason: String, code: Option<u32>) -> Self {
        let end = if code.is_some() && !reason.is_empty() {
            End::Closed
        } else {
            End::Failed
        };
        let reason = match code {
            Some(code) if reason.is_empty() => format!("closed with code {code}"),
            _ => reason,
        };
        Self::reported(reason, end)
    }
}

/// docs/spec/mutations/online.yaml, Offline; docs/spec/sync/driver.yaml, Reach
#[derive(Clone, Copy, PartialEq, Eq)]
enum End {
    Failed,
    Closed,
    /// docs/spec/sync/remote.yaml, Tokens
    Excused,
}

/// docs/spec/sync/push.yaml, Lost
const SYSTEM_CLOSE: u32 = 1011;

/// docs/spec/sync/push.yaml, Lost
const LIMITS: [&str; 10] = [
    "TooManyReads",
    "TooManyDocumentsRead",
    "TooManyBytesRead",
    "QueryScannedTooManyDocumentsError",
    "QueryScannedTooMuchDataError",
    "TooManyWrites",
    "TooManyBytesWritten",
    "TooManyFunctionsScheduled",
    "ScheduledFunctionsArgumentsTooLarge",
    "SystemTimeoutError",
];

/// docs/spec/sync/push.yaml, Lost
pub(crate) struct Lost {
    pub(crate) limit: String,
    pub(crate) request: SessionRequestSeqNumber,
}

/// docs/spec/sync/remote.yaml, Linked
pub(crate) enum Received {
    Nothing,
    Answered(Answered),
    Transition,
    /// docs/spec/sync/auth/switch.yaml, Refreshed
    Refused,
}

/// docs/spec/sync/remote.yaml, Linked
pub(crate) struct Session {
    pub base: SyncClient,
    pub store: Store,
    pub clock: value::Time,
    pub entropy: value::Entropy,
    pub config: RemoteConfig,
    pub link: Link,
    pub ops: Operations,
    pub effects: Vec<Effect>,
    pub out: Vec<Output>,
    pub(super) auth: Auth,
    connection_count: u32,
    /// docs/spec/sync/hosted.yaml, Session
    id: SessionId,
    /// docs/spec/sync/remote.yaml, Numbered
    numbered: SessionRequestSeqNumber,
    pub(crate) untaken: BTreeMap<SessionRequestSeqNumber, (String, String)>,
    pub last_close_reason: String,
    /// docs/spec/sync/push.yaml, Lost
    pub(crate) lost: Option<Lost>,
    /// docs/spec/sync/push.yaml, Resent
    pub(crate) crashed: Option<String>,
    /// docs/spec/sync/keys.yaml, Borne
    pub(crate) borne: super::keyrings::Borne,
    pub(super) following: Followed,
    /// docs/spec/sync/remote.yaml, Staged
    pub results_ts: Option<Timestamp>,
    /// docs/spec/sync/contracts.yaml, Said
    pub(super) contract: Option<SubscriberId>,
}

impl Session {
    pub(crate) fn new(
        config: RemoteConfig,
        store: Store,
        entropy: value::Entropy,
        now: value::Time,
        ops: Operations,
    ) -> RemoteResult<Self> {
        let (id, numbered) = store.step(Access::Session, |store| Ok(store.identity().session()))?;
        let mut base = SyncClient::new();
        base.number_from(numbered);
        Ok(Self {
            base,
            store,
            clock: now,
            entropy,
            config,
            link: Link::Down {
                why: Down::Idle,
                drops: 0,
            },
            ops,
            effects: Vec::new(),
            out: Vec::new(),
            auth: Auth::default(),
            connection_count: 0,
            id: SessionId::new(Uuid::from_bytes(id)),
            numbered,
            untaken: BTreeMap::new(),
            last_close_reason: "InitialConnect".to_owned(),
            lost: None,
            crashed: None,
            borne: super::keyrings::Borne::default(),
            following: Followed::default(),
            results_ts: None,
            contract: None,
        })
    }

    pub(crate) fn replica(&self) -> RemoteResult<ReplicaId> {
        ReplicaId::held(self.store.replica()?)
    }

    /// docs/spec/sync/remote.yaml, Identified
    pub(crate) fn root(&self) -> RemoteResult<ReplicaId> {
        ReplicaId::bare(self.store.root()?)
            .ok_or_else(|| crate::RemoteError::protocol("the store has no replica root"))
    }

    pub(crate) fn record_store_jobs(&self, tick: &mut RemoteTick, before: usize) {
        tick.store_jobs += self.store.jobs().saturating_sub(before);
    }

    pub(crate) const fn open(&self) -> bool {
        matches!(self.link, Link::Open { .. })
    }

    /// docs/spec/sync/remote.yaml, Keyrings
    pub(crate) const fn socket(&self) -> Option<OpId> {
        self.link.socket()
    }

    pub(crate) const fn linked(&self) -> bool {
        self.link.socket().is_some()
    }

    /// docs/spec/sync/driver.yaml, Dial
    pub(crate) const fn renewing(&self) -> bool {
        matches!(
            self.link,
            Link::Token {
                dial: Dial::Renewal,
                ..
            } | Link::Dialed {
                dial: Dial::Renewal,
                ..
            }
        )
    }

    pub(crate) const fn drops(&self) -> u32 {
        self.link.drops()
    }

    /// docs/spec/sync/remote.yaml, Clocked
    pub(crate) fn silence_at(&self) -> Option<f64> {
        self.link.silence().and_then(Silence::at)
    }

    pub(crate) fn silent_due(&self, now: value::Time) -> bool {
        self.link.silence().is_some_and(|silence| silence.due(now))
    }

    pub(crate) const fn queued(&mut self, waiting: bool, now: value::Time) {
        if let Link::Dialed { silence, .. } | Link::Open { silence, .. } = &mut self.link {
            silence.queued(waiting, now);
        }
    }

    /// docs/spec/sync/frames.yaml, Credit
    pub(crate) const fn granted(&self, socket: OpId) -> bool {
        matches!(self.link, Link::Open { socket: held, granted: true, .. } if held == socket)
    }

    pub(crate) const fn taken(&mut self, socket: OpId) {
        if let Link::Open {
            socket: held,
            granted,
            ..
        } = &mut self.link
            && *held == socket
        {
            *granted = false;
        }
    }

    pub(crate) const fn grant(&mut self) -> Option<OpId> {
        match &mut self.link {
            Link::Open {
                socket,
                granted: granted @ false,
                ..
            } => {
                *granted = true;
                Some(*socket)
            }
            _ => None,
        }
    }

    /// docs/spec/sync/remote.yaml, Retried
    pub(crate) const fn retrying(&self) -> Option<Close> {
        match self.link {
            Link::Down {
                why: Down::Failed(close),
                ..
            } => Some(close),
            _ => None,
        }
    }

    fn advance(&mut self, named: Option<OpId>, input: Input) -> RemoteResult<bool> {
        let Some(next) = self.link.step(named, input) else {
            if named.is_some() {
                self.ops.discard();
            }
            return Ok(false);
        };
        match next {
            Move::Dial(dial) => {
                self.shut();
                self.release();
                self.begin(dial)?;
            }
            Move::Ask { dial, provider } => self.ask(provider, dial, true)?,
            Move::Connect { dial, token } => {
                self.given(token);
                self.connect(dial)?;
            }
            Move::Open { socket, drops } => self.greet(socket, drops),
            Move::Cut(cut) => {
                self.shut();
                self.lose(cut);
            }
            Move::Lost(cut) => self.lose(cut),
            Move::Rest(link) => self.link = link,
        }
        Ok(true)
    }

    fn shut(&mut self) {
        if let Some(socket) = self.link.socket() {
            self.effects.push(Effect::Close { socket });
        }
    }

    fn release(&mut self) {
        if let Some(op) = self.link.awaited() {
            self.ops.abandon(op);
        }
    }

    /// docs/spec/sync/remote.yaml, Linked
    pub(crate) fn need(&mut self) -> RemoteResult<()> {
        self.advance(None, Input::Need).map(drop)
    }

    /// docs/spec/sync/driver.yaml, Dial
    pub(crate) fn reopen(&mut self) -> RemoteResult<()> {
        self.advance(None, Input::Again(Dial::Renewal)).map(drop)
    }

    /// docs/spec/sync/remote.yaml, Retried
    pub(crate) fn retry(&mut self) -> RemoteResult<()> {
        self.advance(None, Input::Again(Dial::Fresh)).map(drop)
    }

    /// docs/spec/sync/auth/claims.yaml, None
    pub(super) fn provided(&mut self) -> RemoteResult<()> {
        self.advance(None, Input::Provided).map(drop)
    }

    /// docs/spec/sync/remote.yaml, Tokens
    pub(super) fn begin(&mut self, dial: Dial) -> RemoteResult<()> {
        match (self.auth.asks(), self.provider()) {
            (Some(forced), Some(provider)) => self.ask(provider, dial, forced),
            _ => self.connect(dial),
        }
    }

    fn ask(&mut self, provider: u32, dial: Dial, forced: bool) -> RemoteResult<()> {
        let op = self.ops.issue(Host::Link)?;
        self.effects.push(Effect::Auth {
            op,
            provider,
            force_refresh: forced,
        });
        self.link = Link::Token {
            op,
            dial,
            drops: self.link.drops(),
            forced,
        };
        Ok(())
    }

    fn connect(&mut self, dial: Dial) -> RemoteResult<()> {
        let socket = self.ops.issue(Host::Socket)?;
        self.effects.push(Effect::Connect {
            socket,
            url: self.config.deployment_url.sync_url(),
            header: self.config.convex_client_header.as_ref().to_owned(),
        });
        self.link = Link::Dialed {
            socket,
            dial,
            drops: self.link.drops(),
            silence: Silence::heard(self.clock),
        };
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Tokens
    pub(crate) fn token(
        &mut self,
        op: OpId,
        token: Result<Option<String>, String>,
    ) -> RemoteResult<()> {
        let provider = self.provider();
        self.advance(Some(op), Input::Token { token, provider })
            .map(drop)
    }

    /// docs/spec/sync/driver.yaml, Lost
    pub(crate) fn connected(
        &mut self,
        socket: OpId,
        result: Result<(), String>,
    ) -> RemoteResult<Option<bool>> {
        // docs/spec/sync/driver.yaml, Lost
        let result = result.map_err(|error| Cut::reported(error, End::Failed));
        let moved = self.advance(Some(socket), Input::Connected(result))?;
        Ok(moved.then(|| self.open()))
    }

    fn greet(&mut self, socket: OpId, drops: u32) {
        self.link = Link::Open {
            socket,
            drops,
            answered: false,
            silence: Silence::heard(self.clock),
            granted: false,
            chunks: TransitionChunkDecoder::new(),
        };
        self.ops.reconnect.network(true);
        let connect = ClientMessage::Connect {
            session_id: self.id,
            connection_count: self.connection_count,
            last_close_reason: self.last_close_reason.clone(),
            max_observed_timestamp: self.base.max_observed_timestamp(),
            client_ts: Some(0),
        };
        self.effects.push(Effect::Send {
            socket,
            frame: connect.encode(),
        });
        self.connection_count = self.connection_count.saturating_add(1);
        self.base.restart(self.auth.sent());
    }

    /// docs/spec/sync/remote.yaml, Linked
    pub(crate) fn closed(
        &mut self,
        socket: OpId,
        reason: String,
        code: Option<u32>,
    ) -> RemoteResult<bool> {
        // docs/spec/sync/push.yaml, Lost
        if self.open() && self.link.awaited() == Some(socket) {
            self.lost = self
                .base
                .running()
                .filter(|_| code == Some(SYSTEM_CLOSE) && LIMITS.contains(&reason.as_str()))
                .map(|request| Lost {
                    limit: reason.clone(),
                    request,
                });
            self.crashed = (code == Some(SYSTEM_CLOSE)).then(|| reason.clone());
        }
        self.advance(Some(socket), Input::Closed(Cut::closed(reason, code)))
    }

    fn lose(&mut self, cut: Cut) {
        self.release();
        let answered = matches!(self.link, Link::Open { answered: true, .. });
        let drops = if cut.end == End::Excused || (answered && cut.end == End::Closed) {
            self.link.drops()
        } else {
            self.link.tries().saturating_add(1)
        };
        self.last_close_reason = cut.reason;
        let why = if self.ops.reconnect.online() {
            Down::Failed(cut.close)
        } else {
            Down::Unreachable
        };
        self.link = Link::Down { why, drops };
    }

    /// docs/spec/sync/push.yaml, Resent
    fn leave(&mut self) -> RemoteResult<()> {
        if self.base.alone() {
            return Ok(());
        }
        self.base.leave();
        if self.linked() {
            // docs/spec/sync/remote.yaml, Called
            for request in self.base.sever() {
                if let Some(Waiter::Action { call }) = self.ops.answered(request) {
                    self.out.push(Output::Answered {
                        call,
                        answer: Ok(super::Answered::Action(super::ActionEnd::Lost)),
                    });
                }
            }
            let resent = Cut::new("Resent".to_owned(), Close::Client, End::Closed);
            self.advance(None, Input::Cut(resent))?;
            self.retry()?;
        }
        Ok(())
    }

    /// docs/spec/sync/push.yaml, Resent
    pub(crate) fn mutation_alone(
        &mut self,
        waiter: Waiter,
        path: RemoteFunction,
        args: SerializedArgs,
    ) -> RemoteResult<SessionRequestSeqNumber> {
        self.leave()?;
        let request = self.mutation_args(waiter, path, args)?;
        self.base.carry(request);
        Ok(request)
    }

    /// docs/spec/sync/remote.yaml, Clocked
    pub(crate) fn silent(&mut self) -> RemoteResult<bool> {
        let open = self.open();
        let silent = Cut::new("InactiveServer".to_owned(), Close::Client, End::Failed);
        self.advance(None, Input::Cut(silent))?;
        Ok(open)
    }

    /// docs/spec/storage/owner.yaml, Suspended
    pub(crate) fn resumed(&mut self) -> RemoteResult<()> {
        let suspended = Cut::new("suspended".to_owned(), Close::Client, End::Excused);
        if self.advance(None, Input::Cut(suspended))? {
            self.reopen()?;
        }
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Linked
    pub(crate) fn network(&mut self, up: bool) -> RemoteResult<()> {
        self.ops.reconnect.network(up);
        self.advance(None, Input::Network(up)).map(drop)
    }

    pub(crate) fn end(&mut self) {
        self.shut();
        self.release();
        self.link = Link::Ended {
            drops: self.link.drops(),
        };
    }

    /// docs/spec/sync/remote.yaml, Numbered
    pub(crate) fn number(&mut self) -> RemoteResult<()> {
        let next = self.base.next_request();
        if next > self.numbered {
            self.store.step(Access::Session, |store| {
                store.identity().advance(next);
                Ok(())
            })?;
            self.numbered = next;
        }
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Linked
    pub(crate) fn flush(&mut self) -> RemoteResult<usize> {
        let Link::Open { socket, .. } = self.link else {
            return Ok(0);
        };
        self.number()?;
        let mut sent = 0;
        while let Some(message) = self.base.next_message() {
            if let ClientMessage::Mutation { request_id, .. } = message
                && let Some((mutation, owner)) = self.untaken.get(request_id)
            {
                self.store.step(Access::Partition, |store| {
                    Ok(store.writes().receipt().send(owner, mutation)?)
                })?;
                self.untaken.remove(request_id);
            }
            self.effects.push(Effect::Send {
                socket,
                frame: message.encode(),
            });
            self.base.pop_next_message();
            sent += 1;
        }
        Ok(sent)
    }

    /// docs/spec/sync/remote.yaml, Linked
    pub(crate) fn frame(
        &mut self,
        socket: OpId,
        text: &str,
        tick: &mut RemoteTick,
    ) -> RemoteResult<Received> {
        let (answered, chunks) = match &mut self.link {
            Link::Open {
                socket: held,
                answered,
                silence,
                chunks,
                ..
            } if *held == socket => {
                *silence = Silence::heard(self.clock);
                (answered, chunks)
            }
            _ => {
                self.ops.discard();
                return Ok(Received::Nothing);
            }
        };
        let message = match chunks.accept(text) {
            Ok(Some(message)) => message,
            Ok(None) => return Ok(Received::Nothing),
            Err(error) => {
                let unread = Cut::new(
                    format!("TransportReceiveError: {error}"),
                    Close::Client,
                    End::Failed,
                );
                self.advance(None, Input::Cut(unread))?;
                tick.connected = Some(false);
                return Ok(Received::Nothing);
            }
        };
        tick.received += 1;
        let transition = matches!(message, ServerMessage::Transition { .. });
        let refused = matches!(message, ServerMessage::AuthError { .. });
        // docs/spec/sync/driver.yaml, Reach
        *answered |= transition || refused;
        if !self.authed(&message) {
            return Ok(Received::Nothing);
        }
        Ok(match self.base.receive_message(message) {
            Ok(Some(answered)) => Received::Answered(answered),
            Ok(None) if transition => {
                self.results_ts = Some(self.base.version().ts);
                Received::Transition
            }
            Ok(None) => Received::Nothing,
            Err(reason) => {
                let (end, received) = if refused {
                    (End::Excused, Received::Refused)
                } else {
                    (End::Failed, Received::Nothing)
                };
                self.advance(None, Input::Cut(Cut::new(reason, Close::Client, end)))?;
                tick.connected = Some(false);
                received
            }
        })
    }

    /// docs/spec/sync/remote.yaml, Linked
    pub(crate) fn query(
        &mut self,
        waiter: Waiter,
        path: RemoteFunction,
        args: ConvexArgs,
    ) -> RemoteResult<SubscriberId> {
        self.query_args(waiter, path.into_udf_path(), SyncClient::serialize(args))
    }

    pub(crate) fn read_args(
        &mut self,
        waiter: Waiter,
        path: UdfPath,
        args: SerializedArgs,
        journal: Option<String>,
    ) -> RemoteResult<SubscriberId> {
        let subscriber = self.base.read_serialized(path, args, journal);
        self.ops.query(subscriber, waiter);
        self.need()?;
        Ok(subscriber)
    }

    pub(crate) fn query_args(
        &mut self,
        waiter: Waiter,
        path: UdfPath,
        args: SerializedArgs,
    ) -> RemoteResult<SubscriberId> {
        let subscriber = self.base.subscribe_serialized(path, args);
        self.ops.query(subscriber, waiter);
        self.need()?;
        Ok(subscriber)
    }

    /// docs/spec/sync/remote.yaml, Linked
    pub(crate) fn mutation(
        &mut self,
        waiter: Waiter,
        path: RemoteFunction,
        args: ConvexArgs,
    ) -> RemoteResult<SessionRequestSeqNumber> {
        self.mutation_args(waiter, path, SyncClient::serialize(args))
    }

    pub(crate) fn mutation_args(
        &mut self,
        waiter: Waiter,
        path: RemoteFunction,
        args: SerializedArgs,
    ) -> RemoteResult<SessionRequestSeqNumber> {
        let request = self
            .base
            .mutation(path.into_udf_path(), args, self.clock.wall_ms());
        self.ops.mutation(request, waiter);
        self.need()?;
        Ok(request)
    }
}
