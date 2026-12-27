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
#[derive(Clone, Copy, Debug, PartialEq)]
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

    const fn failed(&self) -> bool {
        matches!(
            self,
            Self::Down {
                why: Down::Failed(_),
                ..
            }
        )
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
    decoder: TransitionChunkDecoder,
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
            decoder: TransitionChunkDecoder::new(),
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

    /// docs/spec/sync/remote.yaml, Linked
    pub(crate) fn need(&mut self) -> RemoteResult<()> {
        if let Link::Down {
            why: Down::Idle, ..
        } = self.link
        {
            self.begin(Dial::Fresh)?;
        }
        Ok(())
    }

    /// docs/spec/sync/driver.yaml, Dial
    pub(crate) fn reopen(&mut self) -> RemoteResult<()> {
        if self.link.failed() {
            self.begin(Dial::Renewal)?;
        }
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Retried
    pub(crate) fn retry(&mut self) -> RemoteResult<()> {
        if self.link.failed() {
            self.begin(Dial::Fresh)?;
        }
        Ok(())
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
        self.decoder.reset();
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
        let (dial, forced) = match self.link {
            Link::Token {
                op: held,
                dial,
                forced,
                ..
            } if held == op => (dial, forced),
            _ => {
                self.ops.discard();
                return Ok(());
            }
        };
        // docs/spec/runtime/kernel.yaml, Admitted
        if !forced
            && unnamed(&token)
            && let Some(provider) = self.provider()
        {
            return self.ask(provider, dial, true);
        }
        match token {
            Ok(token) => {
                self.given(token);
                self.connect(dial)?;
            }
            Err(error) => self.down(
                format!("no token to resume the session: {error}"),
                Close::Unknown,
                End::Failed,
            ),
        }
        Ok(())
    }

    /// docs/spec/sync/driver.yaml, Lost
    pub(crate) fn connected(&mut self, socket: OpId, result: Result<(), String>) -> Option<bool> {
        let drops = match self.link {
            Link::Dialed {
                socket: held,
                drops,
                ..
            } if held == socket => drops,
            _ => {
                self.ops.discard();
                return None;
            }
        };
        if let Err(error) = result {
            let close = Close::reported(&error);
            self.down(error, close, End::Failed);
            return Some(false);
        }
        self.link = Link::Open {
            socket,
            drops,
            answered: false,
            silence: Silence::heard(self.clock),
            granted: false,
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
        Some(true)
    }

    /// docs/spec/sync/remote.yaml, Linked
    pub(crate) fn closed(&mut self, socket: OpId, reason: String, code: Option<u32>) -> bool {
        if self.link.socket() != Some(socket) {
            self.ops.discard();
            return false;
        }
        if self.open() {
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
        let end = if code.is_some() && !reason.is_empty() {
            End::Closed
        } else {
            End::Failed
        };
        let reason = match code {
            Some(code) if reason.is_empty() => format!("closed with code {code}"),
            _ => reason,
        };
        let close = Close::reported(&reason);
        self.down(reason, close, end);
        true
    }

    fn down(&mut self, reason: String, close: Close, end: End) {
        if let Some(op) = self.link.awaited() {
            self.ops.abandon(op);
        }
        let answered = matches!(self.link, Link::Open { answered: true, .. });
        let drops = if end == End::Excused || (answered && end == End::Closed) {
            self.link.drops()
        } else {
            self.link.tries().saturating_add(1)
        };
        self.last_close_reason = reason;
        self.decoder.reset();
        let why = if self.ops.reconnect.online() {
            Down::Failed(close)
        } else {
            Down::Unreachable
        };
        self.link = Link::Down { why, drops };
    }

    fn restart(&mut self, reason: String, close: Close, end: End) {
        if let Some(socket) = self.link.socket() {
            self.effects.push(Effect::Close { socket });
        }
        self.down(reason, close, end);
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
            self.restart("Resent".to_owned(), Close::Client, End::Closed);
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
    pub(crate) fn silent(&mut self) -> bool {
        let open = self.open();
        self.restart("InactiveServer".to_owned(), Close::Client, End::Failed);
        open
    }

    /// docs/spec/storage/owner.yaml, Suspended
    pub(crate) fn resumed(&mut self) -> RemoteResult<()> {
        if self.linked() {
            self.restart("suspended".to_owned(), Close::Client, End::Excused);
            self.reopen()?;
        }
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Linked
    pub(crate) fn network(&mut self, up: bool) -> RemoteResult<()> {
        self.ops.reconnect.network(up);
        match (up, self.link) {
            (
                true,
                Link::Down {
                    why: Down::Failed(_) | Down::Unreachable,
                    ..
                },
            ) => self.begin(Dial::Fresh)?,
            (
                false,
                Link::Down {
                    why: Down::Failed(_),
                    drops,
                },
            ) => {
                self.link = Link::Down {
                    why: Down::Unreachable,
                    drops,
                };
            }
            (false, Link::Open { .. } | Link::Dialed { .. } | Link::Token { .. }) => {
                self.restart("offline".to_owned(), Close::Unknown, End::Excused);
            }
            (
                true,
                Link::Down {
                    why: Down::Idle, ..
                }
                | Link::Open { .. }
                | Link::Dialed { .. }
                | Link::Token { .. }
                | Link::Ended { .. },
            )
            | (
                false,
                Link::Down {
                    why: Down::Idle | Down::Unreachable,
                    ..
                }
                | Link::Ended { .. },
            ) => {}
        }
        Ok(())
    }

    pub(crate) fn end(&mut self) {
        if let Some(op) = self.link.awaited() {
            self.ops.abandon(op);
        }
        if let Some(socket) = self.link.socket() {
            self.effects.push(Effect::Close { socket });
        }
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
    pub(crate) fn frame(&mut self, socket: OpId, text: &str, tick: &mut RemoteTick) -> Received {
        let answered = match &mut self.link {
            Link::Open {
                socket: held,
                answered,
                silence,
                ..
            } if *held == socket => {
                *silence = Silence::heard(self.clock);
                answered
            }
            _ => {
                self.ops.discard();
                return Received::Nothing;
            }
        };
        let message = match self.decoder.accept(text) {
            Ok(Some(message)) => message,
            Ok(None) => return Received::Nothing,
            Err(error) => {
                self.restart(
                    format!("TransportReceiveError: {error}"),
                    Close::Client,
                    End::Failed,
                );
                tick.connected = Some(false);
                return Received::Nothing;
            }
        };
        tick.received += 1;
        let transition = matches!(message, ServerMessage::Transition { .. });
        let refused = matches!(message, ServerMessage::AuthError { .. });
        // docs/spec/sync/driver.yaml, Reach
        *answered |= transition || refused;
        if !self.authed(&message) {
            return Received::Nothing;
        }
        let received = self.base.receive_message(message);
        if transition && received.is_ok() {
            self.results_ts = Some(self.base.version().ts);
        }
        match received {
            Ok(Some(answered)) => Received::Answered(answered),
            Ok(None) if transition => Received::Transition,
            Ok(None) => Received::Nothing,
            Err(reason) => {
                let end = if refused { End::Excused } else { End::Failed };
                self.restart(reason, Close::Client, end);
                tick.connected = Some(false);
                if refused {
                    Received::Refused
                } else {
                    Received::Nothing
                }
            }
        }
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
