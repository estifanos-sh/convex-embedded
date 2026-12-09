//! The Convex sync session: its link to the deployment, its token, the frames it reads, and its
//! round trips.

use std::collections::BTreeMap;

use storage::{CURRENT_WIRE_CONTRACT_ID, Epoch, WIRE_ENDPOINT_PULL};
use uuid::Uuid;

use super::{
    Effect,
    clock::{Close, Silence},
    ops::{Host, OpId, Operations, Waiter},
};
use crate::{
    ConvexArgs, RemoteError, RemoteMutationCause, RemoteResult, RemoteTick,
    chunk::TransitionChunkDecoder,
    codec::Object,
    config::{EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY, RemoteConfig, RemoteFunction},
    held::Code,
    protocol,
    push::{CAPABILITY_REFUSALS, ReplicaId},
    store::Store,
    sync::{
        Answered, AuthenticationToken, ClientMessage, FunctionResult, SerializedArgs,
        ServerMessage, SessionId, SessionRequestSeqNumber, SubscriberId, SyncClient, Timestamp,
        UdfPath, Value,
    },
};

/// Fresh tokens the deployment may refuse before a session runs unauthenticated: Convex's
/// `MAX_TOKEN_CONFIRMATION_ATTEMPTS` (convex-js `browser/sync/authentication_manager.ts`).
const AUTH_CONFIRMATION_ATTEMPTS: u32 = 2;

/// What `embedded:pull identity` answered: the wire contract it accepted, the partition key it names
/// (the unauthenticated one when it names none), the user identity it holds, if any, and the user
/// that identity's Convex Auth session belongs to, when it is one
/// (docs/spec/sync/auth/partitions.yaml, Principal).
#[derive(Debug, Clone, PartialEq)]
pub struct AcceptedIdentity {
    pub identity: Option<Value>,
    pub identity_key: String,
    pub user: Option<String>,
    pub contract_id: String,
}

/// What an identity read names: the store's writer, the newest counter it holds an answer of, and
/// each writer it retired while a field holds a record of it (docs/spec/sync/reset.md, Denied).
type Named = Option<(sequence::Writer, Option<u64>, Vec<sequence::Writer>)>;

/// What the identity read last subscribed named, and whether the store's writers moved while no
/// identity read stood, which the one that stands next follows ([`Session::stood`]).
#[derive(Default)]
struct Trail {
    named: Named,
    owed: bool,
}

pub(crate) fn parse_identity_response(
    answer: &Value,
    expected_contract_ids: &[&str],
) -> RemoteResult<AcceptedIdentity> {
    let received = answer.get("contractId").and_then(Value::as_str);
    let accepted_contract = received
        .filter(|received| expected_contract_ids.contains(received))
        .map(str::to_owned);
    let Some(contract_id) = accepted_contract else {
        let received = received.map_or_else(|| "missing".to_owned(), ToString::to_string);
        return Err(RemoteError::mismatch(format!(
            "embedded:pull identity contract mismatch: expected one of {expected_contract_ids:?}, received {received}"
        )));
    };
    let identity_key = answer
        .get("identityKey")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map_or_else(
            || EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY.to_owned(),
            str::to_owned,
        );
    let identity = match answer
        .get("identity")
        .ok_or_else(|| RemoteError::protocol("embedded:pull identity result missing identity"))?
    {
        Value::Null => None,
        identity => {
            identity
                .get("tokenIdentifier")
                .and_then(Value::as_str)
                .ok_or_else(|| {
                    RemoteError::protocol(
                        "embedded:pull identity snapshot has invalid tokenIdentifier",
                    )
                })?;
            Some(identity.clone())
        }
    };
    let user = match answer.get("userId") {
        None => None,
        Some(Value::String(user)) if identity.is_some() => Some(user.clone()),
        Some(_) => {
            return Err(RemoteError::protocol(
                "embedded:pull identity names a session's user that is not text, or no identity",
            ));
        }
    };
    Ok(AcceptedIdentity {
        identity,
        identity_key,
        user,
        contract_id,
    })
}

/// What `embedded:pull identity` answered `ctx.meta.getDeploymentMetadata()` with: a `name`, a
/// `region` that is text or null, and a `class`, as convex-backend's `deployment_metadata` writes
/// them.
fn parse_deployment(answer: &Value) -> RemoteResult<Value> {
    let deployment = answer
        .get("deployment")
        .ok_or_else(|| RemoteError::protocol("embedded:pull identity result missing deployment"))?;
    let text = |key: &str| deployment.get(key).and_then(Value::as_str).is_some();
    let region = matches!(deployment.get("region"), Some(Value::Null)) || text("region");
    if !(text("name") && text("class") && region) {
        return Err(RemoteError::protocol(
            "embedded:pull identity deployment metadata is malformed",
        ));
    }
    Ok(deployment.clone())
}

/// Why a session holds no socket, and the input that ends the wait.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Down {
    /// Nothing has asked for the deployment yet: the first need connects.
    Idle,
    /// A connect, a socket or a token failed: the reconnect clock (`clock::Reconnect`) or the
    /// network coming up ends it.
    Failed,
    /// The host reports the network down: its coming up ends it.
    Unreachable,
}

/// docs/spec/mutations/online.yaml, Offline
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    Failed,
    Closed,
    Offline,
}

/// convex-backend `errors/src/lib.rs` `close_frame`: the code a socket closes with for an
/// operational internal server error, the class `run_udf` upgrades a nested call's deterministic
/// error to, its short code kept as the close's reason.
const SYSTEM_CLOSE: u32 = 1011;

/// The short codes of Convex's transaction and execution limits (convex-backend
/// `database/src/reads.rs`, `database/src/writes.rs`, `model/src/scheduled_jobs/mod.rs`,
/// `isolate/src/timeout.rs`), each raised as an error Convex holds deterministic.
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

/// docs/spec/sync/push.yaml, Closed: the limit a close names when the deployment closed with a
/// system error carrying a limit's code, which a nested call crossing that limit as it starts
/// raises; none for any other close.
fn lost(reason: &str, code: Option<u32>) -> Option<String> {
    (code == Some(SYSTEM_CLOSE) && LIMITS.contains(&reason)).then(|| reason.to_owned())
}

impl End {
    const fn closed(reason: &str, code: Option<u32>) -> Self {
        if code.is_some() && !reason.is_empty() {
            Self::Closed
        } else {
            Self::Failed
        }
    }
}

/// The session's link to the deployment, each wait naming the input that ends it.
/// docs/spec/sync/driver.yaml, Link
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Link {
    Down(Down),
    /// The token the next connection authenticates with is asked for (`Input::Token`).
    Token {
        op: OpId,
    },
    /// A socket is asked for (`Input::Connected` or `Input::Closed`).
    Dialed {
        socket: OpId,
    },
    /// `answered`: the failed attempts in a row before the deployment first answered on `socket`,
    /// none until it does.
    Open {
        socket: OpId,
        answered: Option<u32>,
    },
    /// The driver closed or ended: it never connects again.
    Ended,
}

/// docs/spec/sync/auth/switch.yaml: what the session authenticates with. Only `Held` has a token
/// to send, so a refused session sends none, whatever answer comes after its refusal.
#[derive(Debug)]
// docs/spec/sync/auth/switch.yaml, Auth
enum Auth {
    /// No token yet: the next connection asks the provider for one.
    Unset,
    /// The token the next connection authenticates with, and the `AuthError`s since the
    /// deployment last confirmed a token. Past [`AUTH_CONFIRMATION_ATTEMPTS`] fresh tokens the
    /// session gives its provider up and runs unauthenticated, as Convex's
    /// `AuthenticationManager` does, so its identity reads as signed out instead of retrying a
    /// token the deployment refuses for as long as the session lives.
    Held {
        token: AuthenticationToken,
        rejections: u32,
        confirmation: Confirmation,
    },
    /// An `AuthError` arrived since the provider last answered: the next token is forced, and one
    /// identical to `token`, the one just refused, ends the provider as Convex's `isNewAuth` does.
    Stale {
        token: Option<AuthenticationToken>,
        rejections: u32,
        confirmation: Confirmation,
    },
    /// docs/spec/sync/auth/switch.yaml, Refused: the provider is given up until the application
    /// authenticates again.
    Refused,
}

/// Whether the deployment confirmed the user token the session sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
// docs/spec/sync/auth/switch.yaml, Confirmation
enum Confirmation {
    /// No transition has confirmed it yet: Convex's
    /// `waitingForServerConfirmationOf{Fresh,Cached}Token`, while which an `AuthError` the token
    /// update did not cause is not the token's.
    Unconfirmed,
    Confirmed,
}

impl Auth {
    /// docs/spec/sync/auth/switch.yaml, Stale
    const fn unconfirmed(&self) -> bool {
        matches!(
            self,
            Self::Held {
                confirmation: Confirmation::Unconfirmed,
                ..
            } | Self::Stale {
                confirmation: Confirmation::Unconfirmed,
                ..
            }
        )
    }
}

impl Confirmation {
    /// A user token sent awaits confirmation; none, or no user's, has none to await.
    const fn sent(token: Option<&AuthenticationToken>) -> Self {
        match token {
            Some(AuthenticationToken::User(_)) => Self::Unconfirmed,
            Some(AuthenticationToken::None) | None => Self::Confirmed,
        }
    }
}

/// What a frame carried for the driver.
pub(crate) enum Received {
    /// Nothing the driver acts on beyond the frame itself.
    Nothing,
    /// A mutation's answer.
    Answered(Answered),
    /// A transition: query results may hold a round trip's answer.
    Transition,
    /// docs/spec/sync/auth/switch.yaml, Refreshed
    Refused,
}

/// The hosted session: the sync client, the link it speaks over, and the local store its traffic
/// settles into.
pub(crate) struct Session {
    pub base: SyncClient,
    pub store: Store,
    pub clock: value::Time,
    pub entropy: value::Entropy,
    pub config: RemoteConfig,
    pub link: Link,
    pub ops: Operations,
    /// What the session asks of its host, in order.
    pub effects: Vec<Effect>,
    decoder: TransitionChunkDecoder,
    auth: Auth,
    connection_count: u32,
    /// The session every connection resumes, the core's one for its life
    /// (`storage::EmbeddedStore::remote().session()`): the deployment knows a mutation sent again,
    /// on a new connection or by a later driver of the core, by it and its request id.
    id: SessionId,
    /// The request id the store records as numbered: every request handed to a socket is below
    /// it first, so no later driver numbers one again.
    numbered: SessionRequestSeqNumber,
    /// The receipts of the mutations no socket took yet, as `(mutation, owner)`.
    pub(crate) untaken: BTreeMap<SessionRequestSeqNumber, (String, String)>,
    /// How the last connection ended, which the reconnect backoff's first wait follows.
    pub close: Close,
    pub silence: Silence,
    pub last_close_reason: String,
    /// docs/spec/sync/push.yaml, Closed: the transaction-limit code the deployment closed the
    /// session's last open socket with, which only a deterministic failure of a call on it names,
    /// and the one request on that socket the close can be laid on.
    pub(crate) lost: Option<(String, SessionRequestSeqNumber)>,
    /// The session's failed attempts in a row, none while a socket the deployment answered stands,
    /// nor a transfer's wait on the shared clock (docs/spec/mutations/online.yaml, Offline).
    drops: u32,
    following: Trail,
    /// The server timestamp the newest `Transition` moved `latest_results` to. A page prepared
    /// from those results is authoritative as of this instant, which is what orders its rows
    /// against the settlements' rows in the store.
    pub results_ts: Option<Timestamp>,
    /// docs/spec/queries/pagination.yaml, Complete
    pub epoch: [u8; 16],
    /// docs/spec/sync/contracts.yaml, Said: the standing read naming this build's contract, from
    /// the session's first pull read past its identity.
    contract: Option<SubscriberId>,
}

impl Session {
    pub(crate) fn new(
        config: RemoteConfig,
        store: Store,
        mut entropy: value::Entropy,
        now: value::Time,
        ops: Operations,
    ) -> RemoteResult<Self> {
        let epoch = entropy.uuid();
        let (id, numbered) = store.session(|store| Ok(store.remote().session().open()))?;
        let mut base = SyncClient::new();
        base.number_from(numbered);
        Ok(Self {
            base,
            store,
            clock: now,
            entropy,
            config,
            link: Link::Down(Down::Idle),
            ops,
            effects: Vec::new(),
            decoder: TransitionChunkDecoder::new(),
            auth: Auth::Unset,
            connection_count: 0,
            id: SessionId::new(Uuid::from_bytes(id)),
            numbered,
            untaken: BTreeMap::new(),
            close: Close::Unknown,
            silence: Silence::Off,
            last_close_reason: "InitialConnect".to_owned(),
            lost: None,
            drops: 0,
            following: Trail::default(),
            results_ts: None,
            epoch,
            contract: None,
        })
    }

    /// The newest deployment timestamp a transition or mutation response carried, in
    /// nanoseconds: every row the session has received was committed at or before it.
    pub(crate) fn observed(&self) -> Option<i64> {
        self.base.max_observed_timestamp().map(i64::from)
    }

    pub(crate) fn replica(&self) -> RemoteResult<ReplicaId> {
        ReplicaId::decode(self.store.replica()?)
            .ok_or_else(|| RemoteError::protocol("the store has no replica identity"))
    }

    /// The root the replica was first minted as, which a reclaim's fresh replica keeps.
    pub(crate) fn root(&self) -> RemoteResult<ReplicaId> {
        ReplicaId::decode(self.store.root()?)
            .ok_or_else(|| RemoteError::protocol("the store has no replica root"))
    }

    pub(crate) fn record_store_jobs(&self, tick: &mut RemoteTick, before: usize) {
        tick.store_jobs += self.store.jobs().saturating_sub(before);
    }

    /// Whether a socket is open for the session's messages.
    pub(crate) const fn open(&self) -> bool {
        matches!(self.link, Link::Open { .. })
    }

    /// Whether a socket is open or being opened.
    pub(crate) const fn linked(&self) -> bool {
        matches!(self.link, Link::Open { .. } | Link::Dialed { .. })
    }

    pub(crate) const fn drops(&self) -> u32 {
        self.drops
    }

    /// Whether the link waits on the reconnect clock.
    pub(crate) const fn retrying(&self) -> bool {
        matches!(self.link, Link::Down(Down::Failed))
    }

    /// Something asks for the deployment: a session that never connected connects now. One down
    /// after a failure waits for its clock.
    pub(crate) fn need(&mut self) -> RemoteResult<()> {
        if self.link == Link::Down(Down::Idle) {
            self.begin()?;
        }
        Ok(())
    }

    /// docs/spec/sync/auth/switch.yaml, Refused
    /// Whether the session runs signed out after the deployment refused its tokens.
    pub(crate) const fn refused(&self) -> bool {
        matches!(self.auth, Auth::Refused)
    }

    fn refuse(&mut self) {
        self.auth = Auth::Refused;
        self.effects.push(Effect::Refused);
        let lanes = self.ops.lanes().collect::<Vec<_>>();
        self.base.withhold(lanes);
    }

    /// The provider whose token the session asks for: none once the deployment refused it.
    const fn provider(&self) -> Option<u32> {
        if self.refused() {
            None
        } else {
            self.config.provider
        }
    }

    /// Starts a connection: the provider's token first when the session authenticates and holds
    /// none, forced fresh after the deployment refused one; a plain reconnect resends the token it
    /// holds without asking the host, as Convex's client does, so no host keeps a token of its own.
    fn begin(&mut self) -> RemoteResult<()> {
        let force_refresh = match self.auth {
            Auth::Unset => false,
            Auth::Stale { .. } => true,
            Auth::Held { .. } | Auth::Refused => {
                return self.connect();
            }
        };
        match self.provider() {
            Some(provider) => {
                let op = self.ops.issue(Host::Link)?;
                self.effects.push(Effect::Auth {
                    op,
                    provider,
                    force_refresh,
                });
                self.link = Link::Token { op };
            }
            None => self.connect()?,
        }
        Ok(())
    }

    fn connect(&mut self) -> RemoteResult<()> {
        let socket = self.ops.issue(Host::Socket)?;
        self.decoder.reset();
        self.effects.push(Effect::Connect {
            socket,
            url: self.config.deployment_url.sync_url(),
            header: self.config.convex_client_header.as_ref().to_owned(),
        });
        self.link = Link::Dialed { socket };
        self.silence.heard(socket, self.clock);
        Ok(())
    }

    /// The token for the next connection arrived. A provider that failed leaves the session down
    /// until the clock: no session replays authenticated work on an unauthenticated socket.
    pub(crate) fn token(
        &mut self,
        op: OpId,
        token: Result<Option<String>, String>,
    ) -> RemoteResult<()> {
        if self.link != (Link::Token { op }) {
            self.ops.stale = self.ops.stale.saturating_add(1);
            return Ok(());
        }
        match token {
            Ok(token) => {
                let token = token.map_or(AuthenticationToken::None, AuthenticationToken::User);
                match &self.auth {
                    Auth::Stale { token: refused, .. }
                        if matches!(token, AuthenticationToken::None)
                            || refused.as_ref() == Some(&token) =>
                    {
                        self.refuse();
                    }
                    Auth::Refused => {}
                    Auth::Unset | Auth::Held { .. } | Auth::Stale { .. } => {
                        let rejections = self.rejections();
                        self.auth = Auth::Held {
                            token,
                            rejections,
                            confirmation: Confirmation::Confirmed,
                        };
                    }
                }
                self.connect()?;
            }
            Err(error) => self.down(
                format!("no token to resume the session: {error}"),
                Close::Unknown,
                End::Failed,
            ),
        }
        Ok(())
    }

    /// The host answered the connect of `socket`: open, the session's identity, its query set and
    /// every unanswered mutation go first on the new socket, since the deployment holds none of it
    /// there. Whether it opened, or nothing for a socket the session no longer holds. A socket that
    /// opens proves the network up, whatever the host last reported.
    pub(crate) fn connected(&mut self, socket: OpId, result: Result<(), String>) -> Option<bool> {
        if self.link != (Link::Dialed { socket }) {
            self.ops.stale = self.ops.stale.saturating_add(1);
            return None;
        }
        if let Err(error) = result {
            let close = Close::reported(&error);
            self.down(error, close, End::Failed);
            return Some(false);
        }
        self.link = Link::Open {
            socket,
            answered: None,
        };
        self.silence.heard(socket, self.clock);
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
        let token = match &mut self.auth {
            Auth::Held {
                token,
                confirmation,
                ..
            } => {
                *confirmation = Confirmation::sent(Some(token));
                Some(token.clone())
            }
            Auth::Stale {
                token,
                confirmation,
                ..
            } => {
                *confirmation = Confirmation::sent(token.as_ref());
                token.clone()
            }
            Auth::Unset | Auth::Refused => None,
        };
        self.base.restart(token);
        Some(true)
    }

    /// The host closed `socket`, or it failed: whether it was the session's.
    pub(crate) fn closed(&mut self, socket: OpId, reason: String, code: Option<u32>) -> bool {
        match self.link {
            Link::Open { socket: held, .. } | Link::Dialed { socket: held } if held == socket => {
                if matches!(self.link, Link::Open { .. }) {
                    self.lost = lost(&reason, code)
                        .and_then(|limit| self.base.running().map(|request| (limit, request)));
                }
                let end = End::closed(&reason, code);
                let reason = match code {
                    Some(code) if reason.is_empty() => format!("closed with code {code}"),
                    _ => reason,
                };
                let close = Close::reported(&reason);
                self.down(reason, close, end);
                true
            }
            _ => {
                self.ops.stale = self.ops.stale.saturating_add(1);
                false
            }
        }
    }

    /// The session's socket is gone, as `close` says: it waits for the clock, or for the network.
    fn down(&mut self, reason: String, close: Close, end: End) {
        let answered = match self.link {
            Link::Open { socket, answered } => {
                self.ops.abandon(socket);
                answered
            }
            Link::Dialed { socket } => {
                self.ops.abandon(socket);
                None
            }
            Link::Token { op } => {
                self.ops.abandon(op);
                None
            }
            Link::Down(_) | Link::Ended => None,
        };
        self.last_close_reason = reason;
        self.drops = match answered {
            _ if end == End::Offline => self.drops,
            Some(_) if end == End::Closed => self.drops,
            Some(before) => before.saturating_add(1),
            None => self.drops.saturating_add(1),
        };
        self.close = close;
        self.silence.off();
        self.decoder.reset();
        self.link = Link::Down(if self.ops.reconnect.online() {
            Down::Failed
        } else {
            Down::Unreachable
        });
    }

    /// Ends the socket for `reason` and waits to connect again, as Convex's client's
    /// `closeAndReconnect` does on a protocol failure or a silent server.
    fn restart(&mut self, reason: String, close: Close, end: End) {
        if let Link::Open { socket, .. } | Link::Dialed { socket } = self.link {
            self.effects.push(Effect::Close { socket });
        }
        self.down(reason, close, end);
    }

    /// The socket has been silent for `Clocks::SILENCE_MS` while the session waited on it for a
    /// frame: it is closed, as Convex's client closes it (`InactiveServer`). Whether it was open.
    pub(crate) fn silent(&mut self) -> bool {
        let open = self.open();
        self.restart("InactiveServer".to_owned(), Close::Client, End::Failed);
        open
    }

    /// The reconnect clock fired: a session waiting for it connects again.
    pub(crate) fn retry(&mut self) -> RemoteResult<()> {
        if self.link == Link::Down(Down::Failed) {
            self.begin()?;
        }
        Ok(())
    }

    /// The host's network went up or down. Up ends a wait for it, or for the clock, at once, as
    /// Convex's client's `tryReconnectImmediately` does on `online`; down lets go of the socket,
    /// and the session waits for the network to come up.
    pub(crate) fn network(&mut self, up: bool) -> RemoteResult<()> {
        self.ops.reconnect.network(up);
        match (up, self.link) {
            (true, Link::Down(Down::Failed | Down::Unreachable)) => self.begin()?,
            (false, Link::Down(Down::Failed)) => self.link = Link::Down(Down::Unreachable),
            (false, Link::Open { .. } | Link::Dialed { .. }) => {
                self.restart("offline".to_owned(), Close::Unknown, End::Offline);
            }
            _ => {}
        }
        Ok(())
    }

    /// Closes the session for good: the socket goes, and nothing connects again.
    pub(crate) fn end(&mut self) {
        match self.link {
            Link::Open { socket, .. } | Link::Dialed { socket } => {
                self.ops.abandon(socket);
                self.effects.push(Effect::Close { socket });
            }
            Link::Token { op } => self.ops.abandon(op),
            Link::Down(_) | Link::Ended => {}
        }
        self.silence.off();
        self.link = Link::Ended;
    }

    /// Records in the store every request id the sync client numbered, so no later driver of the
    /// session numbers one again.
    pub(crate) fn number(&mut self) -> RemoteResult<()> {
        let next = self.base.next_request();
        if next > self.numbered {
            self.store.session(|store| {
                store.remote().session().advance(next);
                Ok(())
            })?;
            self.numbered = next;
        }
        Ok(())
    }

    /// Sends what the sync client queued, on the open socket. With none open the messages wait:
    /// the next connection's restart sends the session's state whole.
    pub(crate) fn flush(&mut self) -> RemoteResult<usize> {
        let Link::Open { socket, .. } = self.link else {
            return Ok(0);
        };
        self.number()?;
        let mut sent = 0;
        while let Some(message) = self.base.pop_next_message() {
            if let ClientMessage::Mutation { request_id, .. } = &message
                && let Some((mutation, owner)) = self.untaken.remove(request_id)
            {
                self.store
                    .write(|store| Ok(store.mutation().receipt().send(&owner, &mutation)?))?;
            }
            self.effects.push(Effect::Send {
                socket,
                frame: message.encode(),
            });
            sent += 1;
        }
        Ok(sent)
    }

    /// One frame the host's socket received. A frame of a socket the session no longer holds is
    /// stale; one the protocol refuses restarts the socket.
    pub(crate) fn frame(&mut self, socket: OpId, text: &str, tick: &mut RemoteTick) -> Received {
        let Link::Open {
            socket: held,
            answered,
        } = self.link
        else {
            self.ops.stale = self.ops.stale.saturating_add(1);
            return Received::Nothing;
        };
        if held != socket {
            self.ops.stale = self.ops.stale.saturating_add(1);
            return Received::Nothing;
        }
        self.silence.heard(socket, self.clock);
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
        match &message {
            ServerMessage::Transition {
                start_version,
                end_version,
                ..
            } => {
                if answered.is_none() {
                    self.link = Link::Open {
                        socket,
                        answered: Some(self.drops),
                    };
                }
                self.drops = 0;
                if end_version.identity > start_version.identity {
                    match &mut self.auth {
                        Auth::Held {
                            rejections,
                            confirmation,
                            ..
                        }
                        | Auth::Stale {
                            rejections,
                            confirmation,
                            ..
                        } => {
                            *rejections = 0;
                            *confirmation = Confirmation::Confirmed;
                        }
                        Auth::Unset | Auth::Refused => {}
                    }
                }
            }
            // As convex-js `AuthenticationManager.onAuthError`: an error the token update did not
            // cause while a token waits for confirmation, or one of an identity version the session
            // has moved past (`isCurrentOrNewerAuthVersion(baseVersion + 1)`), is not the current
            // token's, and neither refuses it nor restarts the socket.
            ServerMessage::AuthError {
                base_version,
                auth_update_attempted,
                ..
            } if (*auth_update_attempted == Some(false) && self.auth.unconfirmed())
                || base_version
                    .is_some_and(|base| base.saturating_add(1) < self.base.identity_version()) =>
            {
                return Received::Nothing;
            }
            ServerMessage::AuthError { .. } => self.rejected(),
            _ => {}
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
                self.restart(reason, Close::Client, End::Failed);
                tick.connected = Some(false);
                if refused {
                    Received::Refused
                } else {
                    Received::Nothing
                }
            }
        }
    }

    /// Subscribes a one-shot query whose result `waiter` takes up.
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
    ) -> RemoteResult<SubscriberId> {
        let subscriber = self.base.read_serialized(path, args);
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

    /// docs/spec/sync/contracts.yaml, Said: names this build's contract once a session, in the
    /// query set its first pull read past the identity joins.
    pub(crate) fn said(&mut self) -> RemoteResult<()> {
        if self.contract.is_none() {
            self.contract = Some(self.base.subscribe_serialized(
                protocol::pull_function()?.into_udf_path(),
                protocol::contract_args(&self.config.runtime.contract_id),
            ));
        }
        Ok(())
    }

    /// Subscribes the standing pull read `args`, the contract said first ([`Self::said`]).
    pub(crate) fn pull(&mut self, args: ConvexArgs) -> RemoteResult<SubscriberId> {
        self.said()?;
        Ok(self
            .base
            .subscribe(protocol::pull_function()?.into_udf_path(), args))
    }

    /// Queues a mutation whose answer `waiter` takes up.
    pub(crate) fn mutation(
        &mut self,
        waiter: Waiter,
        path: RemoteFunction,
        args: ConvexArgs,
    ) -> RemoteResult<SessionRequestSeqNumber> {
        self.mutation_args(waiter, path, SyncClient::serialize(args))
    }

    /// [`Self::mutation`] with its arguments already serialized.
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

    /// Sends again, each under a new request number, the round trips the deployment refused while
    /// its state was reset (`Operations::hold`).
    pub(crate) fn resend(&mut self) -> RemoteResult<()> {
        let refused = self.ops.held();
        if refused.is_empty() {
            return Ok(());
        }
        for (waiter, path, args) in refused {
            let at = self.clock.wall_ms();
            let request = self.base.mutation(path, args, at);
            if matches!(waiter, Waiter::Mutation { .. }) {
                self.base.claim(request);
            }
            self.ops.mutation(request, waiter);
        }
        self.need()
    }

    /// Asks for the token the host's identity call `call` authenticates with, or reads the
    /// identity at once when the session has no provider to ask.
    pub(crate) fn identity(&mut self, call: u64) -> RemoteResult<()> {
        if let Some(provider) = self.provider() {
            let op = self.ops.issue(Host::Identity { call })?;
            self.effects.push(Effect::Auth {
                op,
                provider,
                force_refresh: false,
            });
            self.need()?;
            return Ok(());
        }
        if self.config.provider.is_some() {
            self.base.authenticate(AuthenticationToken::None);
        }
        self.identity_read(call)
    }

    /// Authenticates the session under `provider` from now on, on the link it holds, and reads
    /// the identity the deployment accepts for its token for the host's call `call`. A token or
    /// read the replaced provider still waits on is let go, so no answer of its reaches the new
    /// provider; the other calls it held are returned, for their caller to answer. The replaced
    /// provider's token is forgotten, and a socket still opening is opened again under the new
    /// provider's, as convex-js holds its socket paused until the new token is in: no connection
    /// authenticates with the token of a provider the application replaced.
    pub(crate) fn authenticate(
        &mut self,
        call: u64,
        provider: Option<u32>,
    ) -> RemoteResult<Vec<u64>> {
        self.config.provider = provider;
        self.auth = Auth::Unset;
        let mut replaced = Vec::new();
        for (held, query) in self.ops.calls() {
            if let Some(query) = query {
                self.base.unsubscribe(query);
            }
            if held != call {
                replaced.push(held);
            }
        }
        match self.link {
            Link::Token { op } => {
                self.ops.abandon(op);
                self.begin()?;
            }
            Link::Dialed { socket } => {
                self.ops.abandon(socket);
                self.effects.push(Effect::Close { socket });
                self.silence.off();
                self.begin()?;
            }
            Link::Down(_) | Link::Open { .. } | Link::Ended => {}
        }
        if provider.is_none() {
            self.base.authenticate(AuthenticationToken::None);
        }
        self.identity(call)?;
        Ok(replaced)
    }

    /// The token the identity call asked for: the session authenticates with it, then reads. A
    /// session the deployment refused since the call asked sends no token: it reads signed out
    /// (docs/spec/sync/auth/switch.yaml, Refused), as [`Self::identity`] does once refused.
    pub(crate) fn identity_token(&mut self, call: u64, token: Option<String>) -> RemoteResult<()> {
        let token = token.map_or(AuthenticationToken::None, AuthenticationToken::User);
        let rejections = self.rejections();
        match &mut self.auth {
            Auth::Refused => {
                self.base.authenticate(AuthenticationToken::None);
                return self.identity_read(call);
            }
            Auth::Stale {
                token: held,
                confirmation,
                ..
            } => {
                *confirmation = Confirmation::sent(Some(&token));
                *held = Some(token.clone());
            }
            Auth::Unset | Auth::Held { .. } => {
                self.auth = Auth::Held {
                    token: token.clone(),
                    rejections,
                    confirmation: Confirmation::sent(Some(&token)),
                };
            }
        }
        self.base.authenticate(token);
        self.identity_read(call)
    }

    /// The deployment refused the session's token: the next is forced, and past
    /// [`AUTH_CONFIRMATION_ATTEMPTS`] the provider is given up. A session refused already stays
    /// so, reporting nothing again.
    fn rejected(&mut self) {
        let rejections = self.rejections().saturating_add(1);
        let token = match std::mem::replace(&mut self.auth, Auth::Unset) {
            Auth::Held { token, .. } => Some(Some(token)),
            Auth::Stale { token, .. } => Some(token),
            Auth::Unset => Some(None),
            Auth::Refused => None,
        };
        match token {
            None => self.auth = Auth::Refused,
            Some(_) if rejections > AUTH_CONFIRMATION_ATTEMPTS => self.refuse(),
            Some(token) => {
                self.auth = Auth::Stale {
                    token,
                    rejections,
                    confirmation: Confirmation::Confirmed,
                }
            }
        }
    }

    /// The `AuthError`s since the deployment last confirmed a token.
    const fn rejections(&self) -> u32 {
        match self.auth {
            Auth::Held { rejections, .. } | Auth::Stale { rejections, .. } => rejections,
            Auth::Unset | Auth::Refused => 0,
        }
    }

    pub(crate) fn identity_read(&mut self, call: u64) -> RemoteResult<()> {
        self.read(Waiter::Identity { call })
    }

    /// Reads the identity again for the stamp alone (`Waiter::Stamp`).
    pub(crate) fn stamp(&mut self) -> RemoteResult<()> {
        self.read(Waiter::Stamp)
    }

    fn read(&mut self, waiter: Waiter) -> RemoteResult<()> {
        let named = self.named()?;
        self.subscribe(waiter, named)
    }

    fn subscribe(&mut self, waiter: Waiter, named: Named) -> RemoteResult<()> {
        if let Some(watched) = self.ops.unwatch() {
            self.base.unsubscribe(watched);
        }
        self.following = Trail {
            named: named.clone(),
            owed: false,
        };
        self.query_args(
            waiter,
            protocol::pull_function()?.into_udf_path(),
            protocol::identity_args(&[CURRENT_WIRE_CONTRACT_ID], named),
        )?;
        Ok(())
    }

    /// docs/spec/sync/reset.md, Denied: the writer is named from the store's first read, for
    /// the deployment answers this subscription again across a reset without its arguments
    /// moving, and a store that authored nothing yet holds the replica's writer all the same.
    /// Each writer a rotation or a fresh writer at an open retired is named beside it while a
    /// field holds a record of it, so its answered records a reset cleared reach the store under
    /// the writer they were pushed under.
    fn named(&self) -> RemoteResult<Named> {
        let replica = ReplicaId::decode(self.store.replica()?);
        self.store.read(|store| {
            let fields = store.fields();
            let writer = match (fields.writer()?, &replica) {
                (Some(writer), _) => writer,
                (None, Some(replica)) => sequence::Writer::replica(replica.as_str()),
                (None, None) => return Ok(None),
            };
            let mut retired = store.replica().writers()?;
            retired.retain(|each| *each != writer);
            Ok(Some((writer, fields.acked()?, retired)))
        })
    }

    /// docs/spec/sync/reset.md, Denied: the standing identity read subscribed again once the
    /// writers it names are no longer the store's, as a rotation leaves them
    /// (docs/spec/sync/reclaim.yaml, Taken), so the records answered under the fresh writer are
    /// the ones a reset's denials name; with `through`, once the newest counter the store holds an
    /// answer of moved too (docs/spec/sync/drift.yaml, Diverged), as a connect asks, whose query
    /// set goes whole on its socket, so naming the read anew there runs nothing more. A move while
    /// no read stands is owed to the one that stands next ([`Self::stood`]).
    pub(crate) fn follow(&mut self, through: bool) -> RemoteResult<()> {
        if !self.ops.watching() {
            self.following.owed = true;
            return Ok(());
        }
        let named = self.named()?;
        let moved = match (&named, &self.following.named) {
            (Some((writer, at, retired)), Some((was, at_was, retired_was))) => {
                writer != was || retired != retired_was || (through && at != at_was)
            }
            (named, was) => named.is_some() != was.is_some(),
        };
        if moved {
            self.subscribe(Waiter::Stamp, named)?;
        }
        Ok(())
    }

    /// The identity read stands again: a move of the store's writers it was owed is followed.
    pub(crate) fn stood(&mut self) -> RemoteResult<()> {
        if std::mem::take(&mut self.following.owed) {
            return self.follow(false);
        }
        Ok(())
    }

    /// Whether `embedded:pull identity` answered that the deployment's state is another wire
    /// contract's, or being reset to this one, its reset running or stalled
    /// (docs/spec/sync/reset.md, Identity).
    pub(crate) fn resetting(result: Option<&FunctionResult>) -> bool {
        matches!(result, Some(FunctionResult::Value(value)) if value.value().is_ok_and(|value| value.get("resetting").is_some_and(|resetting| *resetting != Value::Null)))
    }

    /// Whether `embedded:pull identity` answered that the reset's slice ended without scheduling
    /// the next (docs/spec/sync/reset.md, Begin).
    pub(crate) fn stalled(result: Option<&FunctionResult>) -> bool {
        matches!(result, Some(FunctionResult::Value(value)) if value.value().is_ok_and(|value| value.get("resetting").and_then(Value::as_str) == Some("stalled")))
    }

    /// Whether an identity read that says no reset runs names another epoch than the store
    /// replicated: a reset ran under it (docs/spec/sync/reset.md, Epoch), or the store replicated
    /// another deployment. Only an answer of a contract this build speaks names an
    /// epoch of its state: one of another contract leaves the store whole for its mismatch to be
    /// reported. A store that never read one takes the one named, and one that read the one
    /// before the first stamp takes the first stamp's.
    pub(crate) fn epoch_moved(&self, result: Option<&FunctionResult>) -> RemoteResult<bool> {
        let Some(FunctionResult::Value(value)) = result else {
            return Ok(false);
        };
        let value = &value.value()?;
        if value.get("contractId").and_then(Value::as_str) != Some(CURRENT_WIRE_CONTRACT_ID) {
            return Ok(false);
        }
        // docs/spec/sync/drift.yaml, Diverged
        if value.get("diverged") == Some(&Value::Boolean(true)) {
            return Ok(true);
        }
        let (named, first) = match value.get("epoch") {
            Some(Value::Null) => (Epoch::Before, false),
            Some(Value::Object(epoch)) => match (epoch.get("id"), epoch.get("first")) {
                (Some(Value::String(id)), Some(Value::Boolean(first))) => {
                    (Epoch::Named(id.clone()), *first)
                }
                _ => return Err(epoch_unread()),
            },
            _ => return Err(epoch_unread()),
        };
        let name = parse_deployment(value)?.get("name").cloned();
        self.store.write(move |store| {
            let deployment = store.deployment();
            // docs/spec/sync/reset.md, Foreign
            if deployment
                .read()?
                .is_some_and(|held| held.get("name") != name.as_ref())
            {
                return Ok(true);
            }
            match deployment.epoch()? {
                Some(held) if held == named => return Ok(false),
                Some(Epoch::Named(_)) => return Ok(true),
                // docs/spec/sync/reset.md, Adopted
                Some(Epoch::Before) if !first => return Ok(true),
                Some(Epoch::Before) | None => {}
            }
            deployment.epoch_write(&named)?;
            Ok(false)
        })
    }

    /// docs/spec/sync/reset.md, Denied: the asking writers' answered records an identity answer
    /// names as cleared untold, each by its field's wire reference, counter, code and writer.
    pub(crate) fn denied(
        result: Option<&FunctionResult>,
    ) -> RemoteResult<Vec<(String, i64, Code, sequence::Writer)>> {
        let Some(FunctionResult::Value(value)) = result else {
            return Ok(Vec::new());
        };
        let value = &value.value()?;
        let Some(denied) = value.get("denied") else {
            return Ok(Vec::new());
        };
        let Value::Array(denied) = denied else {
            return Err(denial_unread());
        };
        let mut out = Vec::with_capacity(denied.len());
        for record in denied {
            let counter = match record.get("counter") {
                Some(Value::Float64(number)) => crate::codec::Number::decode(*number),
                Some(Value::Int64(integer)) => Some(*integer),
                _ => None,
            };
            let (
                Some(Value::String(field)),
                Some(counter),
                Some(Value::String(code)),
                Some(writer),
            ) = (
                record.get("field"),
                counter,
                record.get("code"),
                record
                    .get("writer")
                    .and_then(Value::as_str)
                    .and_then(value::Hex::decode)
                    .and_then(|bytes| bytes.try_into().ok())
                    .map(sequence::Writer),
            )
            else {
                return Err(denial_unread());
            };
            out.push((
                field.clone(),
                counter,
                Code::decode(code).unwrap_or(Code::Invariant),
                writer,
            ));
        }
        Ok(out)
    }

    /// The epoch of the deployment's state the store replicated, which each push names; none
    /// before the store read one (docs/spec/sync/reset.md, Pushed).
    pub(crate) fn epoch(&self) -> RemoteResult<Option<Epoch>> {
        self.store.read(|store| Ok(store.deployment().epoch()?))
    }

    /// The epoch a lane read before it began the round trip that names it again.
    pub(crate) fn read_epoch(&self) -> RemoteResult<Epoch> {
        self.epoch()?
            .ok_or_else(|| RemoteError::protocol("the store has read no epoch"))
    }

    /// Begins the reset an identity read answered `resetting`: a deployment whose reset runs, or
    /// whose state is current, does nothing.
    pub(crate) fn reset(&mut self) -> RemoteResult<()> {
        let args = Object::default()
            .text("kind", "reset")
            .text("contract", &self.config.runtime.contract_id)
            .request();
        self.mutation(Waiter::Reset, protocol::push_function()?, args)?;
        Ok(())
    }

    /// docs/spec/sync/contracts.yaml, Said: the deployment refused the contract the session names,
    /// or the read's shape.
    pub(crate) fn contract_refused(&self) -> Option<RemoteError> {
        let result = self.base.latest_results().get(&self.contract?)?;
        if matches!(result, FunctionResult::Value(_)) {
            return None;
        }
        contract_failure(WIRE_ENDPOINT_PULL, result)
    }

    /// docs/spec/sync/replication.yaml, Mismatch
    pub(crate) fn mismatched(result: Option<&FunctionResult>) -> Option<RemoteError> {
        match Self::identity_answer(result?) {
            Err(error @ RemoteError::DeploymentMismatch { .. }) => Some(error),
            Ok(_) | Err(_) => None,
        }
    }

    /// docs/spec/sync/replication.yaml, Failing
    pub(crate) fn failing(result: Option<&FunctionResult>) -> Option<RemoteMutationCause> {
        let result = result?;
        if matches!(result, FunctionResult::Value(_)) {
            return None;
        }
        match Self::identity_answer(result) {
            Err(error @ RemoteError::Protocol(_)) => Some(error.cause()),
            Ok(_) | Err(_) => None,
        }
    }

    /// What `embedded:pull identity` answered: the identity it accepts and the deployment it names.
    pub(crate) fn identity_answer(
        result: &FunctionResult,
    ) -> RemoteResult<(AcceptedIdentity, Value)> {
        let FunctionResult::Value(value) = result else {
            return Err(unspoken(result)
                .unwrap_or_else(|| function_result_error(WIRE_ENDPOINT_PULL, result)));
        };
        let value = &value.value()?;
        let accepted = parse_identity_response(value, &[CURRENT_WIRE_CONTRACT_ID])?;
        Ok((accepted, parse_deployment(value)?))
    }

    /// The store takes the partition and deployment `embedded:pull identity` answered.
    pub(crate) fn identity_adopt(
        &mut self,
        accepted: &AcceptedIdentity,
        deployment: Value,
    ) -> RemoteResult<()> {
        self.config
            .runtime
            .contract_id
            .clone_from(&accepted.contract_id);
        #[cfg(feature = "counters")]
        self.store.refused()?;
        let key = accepted.identity_key.clone();
        let identity = accepted.identity.clone();
        let user = accepted.user.clone();
        self.store.write(move |store| {
            store.deployment().write(&deployment)?;
            Ok(store
                .identity()
                .write(&key, identity.as_ref(), user.as_deref())?)
        })
    }
}

/// The mismatch an identity read's untyped refusal is, when Convex refuses it for the call's shape:
/// a deployment whose `embedded:pull` has other arguments, or none, is one release apart from this
/// build (docs/spec/sync/replication.yaml, Mismatch). Any other untyped failure is the deployment's
/// own and is tried again.
#[cold]
#[optimize(size)]
#[inline(never)]
fn unspoken(result: &FunctionResult) -> Option<RemoteError> {
    let FunctionResult::ErrorMessage(message) = result else {
        return None;
    };
    ["ArgumentValidationError", "Could not find public function"]
        .iter()
        .any(|shape| message.contains(shape))
        .then(|| {
            RemoteError::mismatch(format!(
                "{WIRE_ENDPOINT_PULL} identity is not one this build speaks: {message}"
            ))
        })
}

/// docs/spec/sync/replication.yaml, Answers
#[cold]
#[optimize(size)]
#[inline(never)]
pub(crate) fn contract_failure(
    function_name: &str,
    result: &FunctionResult,
) -> Option<RemoteError> {
    let failed = match result {
        FunctionResult::Value(_) => true,
        FunctionResult::ErrorMessage(message) => [
            "ArgumentValidationError",
            "ReturnsValidationError",
            "Could not find public function",
        ]
        .iter()
        .any(|shape| message.contains(shape)),
        FunctionResult::ConvexError(error) => {
            convex_error_code(&error.data) == Some("EMBEDDED_PROTOCOL_MISMATCH")
        }
    };
    failed.then(|| function_result_error(function_name, result))
}

#[cold]
#[optimize(size)]
#[inline(never)]
pub(crate) fn failure_parts(
    result: &FunctionResult,
) -> (String, Option<String>, Option<String>, Option<Value>) {
    match result {
        FunctionResult::Value(_) => (String::new(), None, None, None),
        FunctionResult::ErrorMessage(message) => (message.clone(), None, None, None),
        FunctionResult::ConvexError(error) => match convex_error_code(&error.data) {
            Some(code) if code.starts_with("EMBEDDED_") => (
                error
                    .data
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or(&error.message)
                    .to_owned(),
                Some(code.to_owned()),
                error
                    .data
                    .get("refusal")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                None,
            ),
            _ => (error.message.clone(), None, None, Some(error.data.clone())),
        },
    }
}

#[must_use]
#[cold]
#[optimize(size)]
#[inline(never)]
pub(crate) fn function_result_error(function_name: &str, result: &FunctionResult) -> RemoteError {
    match result {
        FunctionResult::Value(_) => RemoteError::Protocol(format!(
            "{function_name} failed: expected Convex application error but received value"
        )),
        FunctionResult::ErrorMessage(message) => {
            RemoteError::Protocol(format!("{function_name} failed: {message}"))
        }
        FunctionResult::ConvexError(error) => match convex_error_code(&error.data) {
            Some("EMBEDDED_PROTOCOL_MISMATCH") => RemoteError::DeploymentMismatch {
                message: format!(
                    "{function_name} failed: {}",
                    error
                        .data
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or(&error.message)
                ),
                data: Some(Box::new(error.data.clone())),
            },
            _ => RemoteError::Protocol(format!(
                "{function_name} failed: {} data={:?}",
                error.message, error.data
            )),
        },
    }
}

/// The capability refusal (`CAPABILITY_CODES`) a result is, with the deployment's words.
pub(crate) fn capability_refused(result: &FunctionResult) -> Option<(&'static str, &str)> {
    let FunctionResult::ConvexError(error) = result else {
        return None;
    };
    if convex_error_code(&error.data) != Some("EMBEDDED_INVALID_ARGUMENT") {
        return None;
    }
    let Value::Object(fields) = &error.data else {
        return None;
    };
    let refusal = match fields.get("refusal") {
        Some(Value::String(refusal)) => CAPABILITY_REFUSALS
            .into_iter()
            .find(|known| known == refusal)?,
        _ => return None,
    };
    let message = match fields.get("message") {
        Some(Value::String(message)) => message.as_str(),
        _ => error.message.as_str(),
    };
    Some((refusal, message))
}

fn convex_error_code(data: &Value) -> Option<&str> {
    match data {
        Value::Object(fields) => match fields.get("code") {
            Some(Value::String(code)) => Some(code.as_str()),
            _ => None,
        },
        _ => None,
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn denial_unread() -> RemoteError {
    RemoteError::protocol("embedded:pull identity denied is no list of denied records")
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn epoch_unread() -> RemoteError {
    RemoteError::protocol("embedded:pull identity epoch is neither an epoch nor null")
}
