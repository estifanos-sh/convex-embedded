//! docs/spec/sync/remote.yaml, Linked, Tokens, Identified

use crate::store::Access::Partition;
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use std::collections::BTreeMap;

use storage::{CURRENT_WIRE_CONTRACT_ID, Epoch, WIRE_ENDPOINT_PULL, WIRE_READ_MODULE};

use crate::error::{Behind, Said};
use crate::release::RELEASE;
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

/// docs/spec/sync/remote.yaml, Tokens
const AUTH_CONFIRMATION_ATTEMPTS: u32 = 2;

/// docs/spec/sync/auth/partitions.yaml, Principal
#[derive(Debug, Clone, PartialEq)]
pub struct AcceptedIdentity {
    pub identity: Option<Value>,
    pub identity_key: String,
    pub user: Option<String>,
    pub contract_id: String,
}

/// docs/spec/sync/reset.md, Denied
type Named = Option<(sequence::Writer, Option<u64>, Vec<sequence::Writer>)>;

/// docs/spec/sync/remote.yaml, Identified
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
        return Err(RemoteError::mismatch(
            format!(
                "embedded:pull identity contract mismatch: expected one of {expected_contract_ids:?}, received {received}"
            ),
            Said::Refusal,
        ));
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

/// docs/spec/sync/remote.yaml, Identified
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

/// docs/spec/sync/driver.yaml, Down
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Down {
    /// docs/spec/sync/remote.yaml, Linked
    Idle,
    /// docs/spec/sync/remote.yaml, Linked, Clocked
    Failed(Close),
    /// docs/spec/sync/remote.yaml, Linked
    Unreachable,
}

/// docs/spec/mutations/online.yaml, Offline
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    Failed,
    Closed,
    Offline,
    /// docs/spec/sync/remote.yaml, Tokens
    Refused,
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

impl Lost {
    fn read(reason: &str, code: Option<u32>, base: &SyncClient) -> Option<Self> {
        let request = base.running()?;
        (code == Some(SYSTEM_CLOSE) && LIMITS.contains(&reason)).then(|| Self {
            limit: reason.to_owned(),
            request,
        })
    }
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

/// docs/spec/sync/driver.yaml, Link
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Link {
    Down {
        why: Down,
        drops: u32,
    },
    /// docs/spec/sync/remote.yaml, Tokens
    Token {
        op: OpId,
        dial: Dial,
        drops: u32,
        /// docs/spec/runtime/kernel.yaml, Admitted
        forced: bool,
    },
    /// docs/spec/sync/remote.yaml, Linked, Clocked
    Dialed {
        socket: OpId,
        dial: Dial,
        drops: u32,
        silence: Silence,
    },
    /// docs/spec/sync/remote.yaml, Linked, Clocked; docs/spec/sync/frames.yaml, Credit
    Open {
        socket: OpId,
        drops: u32,
        answered: bool,
        silence: Silence,
        granted: bool,
    },
    /// docs/spec/sync/remote.yaml, Linked
    Ended {
        drops: u32,
    },
}

impl Link {
    /// docs/spec/mutations/online.yaml, Offline
    const fn drops(&self) -> u32 {
        match *self {
            Self::Down { drops, .. }
            | Self::Token { drops, .. }
            | Self::Dialed { drops, .. }
            | Self::Ended { drops }
            | Self::Open {
                drops,
                answered: false,
                ..
            } => drops,
            Self::Open { answered: true, .. } => 0,
        }
    }

    /// docs/spec/sync/remote.yaml, Clocked
    const fn silence(&mut self) -> Option<&mut Silence> {
        match self {
            Self::Dialed { silence, .. } | Self::Open { silence, .. } => Some(silence),
            Self::Down { .. } | Self::Token { .. } | Self::Ended { .. } => None,
        }
    }
}

/// docs/spec/sync/driver.yaml, Dial
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Dial {
    Fresh,
    Renewal,
}

/// docs/spec/sync/remote.yaml, Tokens
#[derive(Debug)]
// docs/spec/sync/auth/switch.yaml, Auth
enum Auth {
    /// docs/spec/sync/remote.yaml, Tokens
    Unset,
    /// docs/spec/sync/remote.yaml, Tokens
    Held {
        token: AuthenticationToken,
        rejections: u32,
        confirmation: Confirmation,
        refetch: Refetch,
    },
    /// docs/spec/sync/remote.yaml, Tokens
    Stale {
        token: Option<AuthenticationToken>,
        rejections: u32,
        confirmation: Confirmation,
    },
    /// docs/spec/sync/auth/switch.yaml, Refused
    Refused,
}

/// docs/spec/sync/remote.yaml, Tokens
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
// docs/spec/sync/auth/switch.yaml, Confirmation
enum Confirmation {
    /// docs/spec/sync/remote.yaml, Tokens
    Unconfirmed,
    Confirmed,
}

/// docs/spec/sync/auth/switch.yaml, Refetch
#[derive(Clone, Copy, Debug, PartialEq)]
enum Refetch {
    /// docs/spec/sync/auth/switch.yaml, Refetch
    Cached,
    /// docs/spec/sync/auth/switch.yaml, Refetch
    Fresh,
    /// docs/spec/sync/auth/switch.yaml, Refetch
    Due { at: f64 },
    /// docs/spec/sync/auth/switch.yaml, Refetch
    Asked { op: OpId },
    /// docs/spec/sync/auth/switch.yaml, Refetch
    Off,
}

impl Refetch {
    /// docs/spec/sync/auth/switch.yaml, Refetch
    fn confirmed(self, token: &AuthenticationToken, now: f64, leeway: f64) -> Self {
        let token = match token {
            AuthenticationToken::User(token) if !token.is_empty() => token,
            AuthenticationToken::User(_) | AuthenticationToken::None => return Self::Off,
        };
        match self {
            Self::Cached => Self::Due { at: now },
            Self::Fresh => lifetime(token).map_or(Self::Off, |lifetime| {
                let delay = (lifetime - leeway) * 1000.0;
                Self::Due {
                    at: now
                        + if delay > 0.0 {
                            delay.min(REFETCH_MAX_MS)
                        } else {
                            0.0
                        },
                }
            }),
            Self::Due { .. } | Self::Asked { .. } | Self::Off => self,
        }
    }
}

/// docs/spec/sync/auth/switch.yaml, Refetch
const REFETCH_MAX_MS: f64 = 20.0 * 24.0 * 60.0 * 60.0 * 1000.0;

/// docs/spec/sync/auth/switch.yaml, Refetch
fn lifetime(token: &str) -> Option<f64> {
    let payload = token.split('.').nth(1)?;
    let bytes = URL_SAFE_NO_PAD.decode(payload.trim_end_matches('=')).ok()?;
    let claims = storage::json::object(std::str::from_utf8(&bytes).ok()?).ok()?;
    let claim = |name: &str| claims.get(name)?.get().parse::<f64>().ok();
    let lifetime = claim("exp")? - claim("iat")?;
    (lifetime > 2.0).then_some(lifetime)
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
    /// docs/spec/sync/remote.yaml, Tokens
    const fn sent(token: Option<&AuthenticationToken>) -> Self {
        match token {
            Some(AuthenticationToken::User(_)) => Self::Unconfirmed,
            Some(AuthenticationToken::None) | None => Self::Confirmed,
        }
    }
}

/// docs/spec/sync/remote.yaml, Linked
pub(crate) enum Received {
    /// docs/spec/sync/remote.yaml, Linked
    Nothing,
    /// docs/spec/sync/remote.yaml, Linked
    Answered(Answered),
    /// docs/spec/sync/remote.yaml, Linked
    Transition,
    /// docs/spec/sync/auth/switch.yaml, Refreshed
    Refused,
}

/// docs/spec/sync/reset.md, Epoch
pub(crate) enum Stands {
    Held,
    Moved,
    /// docs/spec/sync/reset.md, Foreign
    Foreign,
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
    /// docs/spec/sync/remote.yaml, Linked
    pub effects: Vec<Effect>,
    decoder: TransitionChunkDecoder,
    auth: Auth,
    connection_count: u32,
    /// docs/spec/sync/remote.yaml, Numbered
    /// docs/spec/sync/hosted.yaml, Session
    id: SessionId,
    /// docs/spec/sync/remote.yaml, Numbered
    numbered: SessionRequestSeqNumber,
    /// docs/spec/sync/remote.yaml, Numbered
    pub(crate) untaken: BTreeMap<SessionRequestSeqNumber, (String, String)>,
    pub last_close_reason: String,
    /// docs/spec/sync/push.yaml, Lost
    pub(crate) lost: Option<Lost>,
    /// docs/spec/sync/keys.yaml, Borne
    pub(crate) borne: super::keyrings::Borne,
    following: Trail,
    /// docs/spec/sync/remote.yaml, Staged
    pub results_ts: Option<Timestamp>,
    /// docs/spec/queries/pagination.yaml, Complete
    pub epoch: [u8; 16],
    /// docs/spec/sync/contracts.yaml, Said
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
        let (id, numbered) = store.step(crate::store::Access::Session, |store| {
            Ok(store.session().open())
        })?;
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
            decoder: TransitionChunkDecoder::new(),
            auth: Auth::Unset,
            connection_count: 0,
            id: SessionId::new(Uuid::from_bytes(id)),
            numbered,
            untaken: BTreeMap::new(),
            last_close_reason: "InitialConnect".to_owned(),
            lost: None,
            borne: super::keyrings::Borne::default(),
            following: Trail::default(),
            results_ts: None,
            epoch,
            contract: None,
        })
    }

    /// docs/spec/sync/remote.yaml, Released
    pub(crate) fn observed(&self) -> Option<i64> {
        self.base.max_observed_timestamp().map(i64::from)
    }

    pub(crate) fn replica(&self) -> RemoteResult<ReplicaId> {
        ReplicaId::held(self.store.replica()?)
    }

    /// docs/spec/sync/remote.yaml, Identified
    pub(crate) fn root(&self) -> RemoteResult<ReplicaId> {
        ReplicaId::bare(self.store.root()?)
            .ok_or_else(|| RemoteError::protocol("the store has no replica root"))
    }

    pub(crate) fn record_store_jobs(&self, tick: &mut RemoteTick, before: usize) {
        tick.store_jobs += self.store.jobs().saturating_sub(before);
    }

    /// docs/spec/sync/remote.yaml, Linked
    pub(crate) const fn open(&self) -> bool {
        matches!(self.link, Link::Open { .. })
    }

    /// docs/spec/sync/remote.yaml, Keyrings
    pub(crate) const fn socket(&self) -> Option<OpId> {
        match self.link {
            Link::Open { socket, .. } | Link::Dialed { socket, .. } => Some(socket),
            Link::Token { .. } | Link::Down { .. } | Link::Ended { .. } => None,
        }
    }

    /// docs/spec/sync/remote.yaml, Linked
    pub(crate) const fn linked(&self) -> bool {
        matches!(self.link, Link::Open { .. } | Link::Dialed { .. })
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
    pub(crate) const fn silence_at(&self) -> Option<f64> {
        match &self.link {
            Link::Dialed { silence, .. } | Link::Open { silence, .. } => silence.at(),
            Link::Down { .. } | Link::Token { .. } | Link::Ended { .. } => None,
        }
    }

    /// docs/spec/sync/remote.yaml, Clocked
    pub(crate) fn silent_due(&self, now: value::Time) -> bool {
        match &self.link {
            Link::Dialed { silence, .. } | Link::Open { silence, .. } => silence.due(now),
            Link::Down { .. } | Link::Token { .. } | Link::Ended { .. } => false,
        }
    }

    /// docs/spec/sync/remote.yaml, Clocked
    pub(crate) const fn queued(&mut self, waiting: bool, now: value::Time) {
        if let Some(silence) = self.link.silence() {
            silence.queued(waiting, now);
        }
    }

    /// docs/spec/sync/frames.yaml, Credit
    pub(crate) const fn granted(&self, socket: OpId) -> bool {
        matches!(self.link, Link::Open { socket: held, granted: true, .. } if held == socket)
    }

    /// docs/spec/sync/frames.yaml, Credit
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

    /// docs/spec/sync/frames.yaml, Credit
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
        if matches!(
            self.link,
            Link::Down {
                why: Down::Idle,
                ..
            }
        ) {
            self.begin(Dial::Fresh)?;
        }
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Tokens; docs/spec/sync/driver.yaml, Dial
    pub(crate) fn reopen(&mut self) -> RemoteResult<()> {
        if matches!(
            self.link,
            Link::Down {
                why: Down::Failed(_),
                ..
            }
        ) {
            self.begin(Dial::Renewal)?;
        }
        Ok(())
    }

    /// docs/spec/sync/auth/switch.yaml, Refused
    pub(crate) const fn refused(&self) -> bool {
        matches!(self.auth, Auth::Refused)
    }

    fn refuse(&mut self) {
        self.replace(Auth::Refused);
        self.effects.push(Effect::Refused);
        let lanes = self
            .ops
            .lanes()
            .map(|(request, _)| request)
            .collect::<Vec<_>>();
        self.base.withhold(lanes);
    }

    /// docs/spec/sync/remote.yaml, Tokens
    const fn provider(&self) -> Option<u32> {
        if self.refused() {
            None
        } else {
            self.config.provider
        }
    }

    /// docs/spec/sync/remote.yaml, Tokens
    fn begin(&mut self, dial: Dial) -> RemoteResult<()> {
        let force_refresh = match self.auth {
            Auth::Unset => false,
            Auth::Stale { .. } => true,
            Auth::Held { .. } | Auth::Refused => {
                return self.connect(dial);
            }
        };
        match self.provider() {
            Some(provider) => self.ask(provider, dial, force_refresh),
            None => self.connect(dial),
        }
    }

    /// docs/spec/sync/remote.yaml, Tokens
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
                self.ops.stale = self.ops.stale.saturating_add(1);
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
                        let refetch = if matches!(self.auth, Auth::Stale { .. }) {
                            Refetch::Fresh
                        } else {
                            Refetch::Cached
                        };
                        let rejections = self.rejections();
                        self.replace(Auth::Held {
                            token,
                            rejections,
                            confirmation: Confirmation::Confirmed,
                            refetch,
                        });
                    }
                }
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

    /// docs/spec/sync/remote.yaml, Linked; docs/spec/sync/driver.yaml, Lost
    pub(crate) fn connected(&mut self, socket: OpId, result: Result<(), String>) -> Option<bool> {
        let Link::Dialed {
            socket: held,
            drops,
            ..
        } = self.link
        else {
            self.ops.stale = self.ops.stale.saturating_add(1);
            return None;
        };
        if held != socket {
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

    /// docs/spec/sync/remote.yaml, Linked
    pub(crate) fn closed(&mut self, socket: OpId, reason: String, code: Option<u32>) -> bool {
        match self.link {
            Link::Open { socket: held, .. } | Link::Dialed { socket: held, .. }
                if held == socket =>
            {
                if matches!(self.link, Link::Open { .. }) {
                    self.lost = Lost::read(&reason, code, &self.base);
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

    /// docs/spec/sync/remote.yaml, Linked
    fn down(&mut self, reason: String, close: Close, end: End) {
        let (answered, held) = match self.link {
            Link::Open {
                socket,
                drops,
                answered,
                ..
            } => {
                self.ops.abandon(socket);
                (answered, drops)
            }
            Link::Dialed { socket, drops, .. } => {
                self.ops.abandon(socket);
                (false, drops)
            }
            Link::Token { op, drops, .. } => {
                self.ops.abandon(op);
                (false, drops)
            }
            Link::Down { drops, .. } | Link::Ended { drops } => (false, drops),
        };
        self.last_close_reason = reason;
        let drops =
            if matches!(end, End::Offline | End::Refused) || (answered && end == End::Closed) {
                self.link.drops()
            } else {
                held.saturating_add(1)
            };
        self.decoder.reset();
        let why = if self.ops.reconnect.online() {
            Down::Failed(close)
        } else {
            Down::Unreachable
        };
        self.link = Link::Down { why, drops };
    }

    /// docs/spec/sync/remote.yaml, Linked
    fn restart(&mut self, reason: String, close: Close, end: End) {
        if let Link::Open { socket, .. } | Link::Dialed { socket, .. } = self.link {
            self.effects.push(Effect::Close { socket });
        }
        self.down(reason, close, end);
    }

    /// docs/spec/sync/push.yaml, Resent
    pub(crate) fn leave(&mut self) -> RemoteResult<()> {
        self.base.leave();
        if matches!(self.link, Link::Open { .. } | Link::Dialed { .. }) {
            self.restart("Resent".to_owned(), Close::Client, End::Closed);
            if matches!(
                self.link,
                Link::Down {
                    why: Down::Failed(_),
                    ..
                }
            ) {
                self.begin(Dial::Fresh)?;
            }
        }
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Clocked
    pub(crate) fn silent(&mut self) -> bool {
        let open = self.open();
        self.restart("InactiveServer".to_owned(), Close::Client, End::Failed);
        open
    }

    /// docs/spec/sync/remote.yaml, Retried
    pub(crate) fn retry(&mut self) -> RemoteResult<()> {
        if matches!(
            self.link,
            Link::Down {
                why: Down::Failed(_),
                ..
            }
        ) {
            self.begin(Dial::Fresh)?;
        }
        Ok(())
    }

    /// docs/spec/sync/driver.yaml, Link, Dial; docs/spec/storage/owner.yaml, Suspended
    pub(crate) fn resumed(&mut self) -> RemoteResult<()> {
        if matches!(self.link, Link::Open { .. } | Link::Dialed { .. }) {
            self.restart("suspended".to_owned(), Close::Client, End::Offline);
            if matches!(
                self.link,
                Link::Down {
                    why: Down::Failed(_),
                    ..
                }
            ) {
                self.begin(Dial::Renewal)?;
            }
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
                    ..
                },
            ) => {
                self.link = Link::Down {
                    why: Down::Unreachable,
                    drops: self.link.drops(),
                };
            }
            (false, Link::Open { .. } | Link::Dialed { .. } | Link::Token { .. }) => {
                self.restart("offline".to_owned(), Close::Unknown, End::Offline);
            }
            _ => {}
        }
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Linked
    pub(crate) fn end(&mut self) {
        match self.link {
            Link::Open { socket, .. } | Link::Dialed { socket, .. } => {
                self.ops.abandon(socket);
                self.effects.push(Effect::Close { socket });
            }
            Link::Token { op, .. } => self.ops.abandon(op),
            Link::Down { .. } | Link::Ended { .. } => {}
        }
        self.link = Link::Ended {
            drops: self.link.drops(),
        };
    }

    /// docs/spec/sync/remote.yaml, Numbered
    pub(crate) fn number(&mut self) -> RemoteResult<()> {
        let next = self.base.next_request();
        if next > self.numbered {
            self.store.step(crate::store::Access::Session, |store| {
                store.session().advance(next);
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
                self.store.step(Partition, |store| {
                    Ok(store.mutation().receipt().send(owner, mutation)?)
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
        let Link::Open {
            socket: held,
            answered,
            ..
        } = self.link
        else {
            self.ops.stale = self.ops.stale.saturating_add(1);
            return Received::Nothing;
        };
        if held != socket {
            self.ops.stale = self.ops.stale.saturating_add(1);
            return Received::Nothing;
        }
        if let Some(silence) = self.link.silence() {
            *silence = Silence::heard(self.clock);
        }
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
        if (transition || refused)
            && !answered
            && let Link::Open { answered, .. } = &mut self.link
        {
            *answered = true;
        }
        match &message {
            ServerMessage::Transition {
                start_version,
                end_version,
                ..
            } => {
                if end_version.identity > start_version.identity {
                    let now = self.clock.mono_ms();
                    let leeway = self.config.auth_refresh_token_leeway;
                    match &mut self.auth {
                        Auth::Held {
                            token,
                            rejections,
                            confirmation,
                            refetch,
                        } => {
                            *rejections = 0;
                            *confirmation = Confirmation::Confirmed;
                            *refetch = refetch.confirmed(token, now, leeway);
                        }
                        Auth::Stale {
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
            // docs/spec/sync/remote.yaml, Tokens
            ServerMessage::AuthError {
                base_version,
                auth_update_attempted,
                ..
            } if self.passed_over(*base_version, *auth_update_attempted) => {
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
                let end = if refused { End::Refused } else { End::Failed };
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

    /// docs/spec/sync/auth/switch.yaml, Stale
    fn passed_over(
        &self,
        base_version: Option<crate::sync::IdentityVersion>,
        attempted: Option<bool>,
    ) -> bool {
        matches!(self.auth, Auth::Unset)
            || self.base.unsent()
            || (attempted == Some(false) && self.auth.unconfirmed())
            || base_version
                .is_some_and(|base| base.saturating_add(1) < self.base.identity_version())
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

    /// docs/spec/sync/contracts.yaml, Said
    pub(crate) fn said(&mut self) -> RemoteResult<()> {
        if self.contract.is_none() {
            self.contract = Some(self.base.subscribe_serialized(
                protocol::pull_function()?.into_udf_path(),
                protocol::contract_args(),
            ));
        }
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Identified
    pub(crate) fn pull(&mut self, args: ConvexArgs) -> RemoteResult<SubscriberId> {
        self.said()?;
        Ok(self
            .base
            .subscribe(protocol::pull_function()?.into_udf_path(), args))
    }

    /// docs/spec/sync/pages.yaml, Transport
    /// docs/spec/queries/pagination.yaml, Journal
    pub(crate) fn page_read(
        &mut self,
        path: RemoteFunction,
        args: ConvexArgs,
        journal: Option<String>,
    ) -> RemoteResult<SubscriberId> {
        self.said()?;
        Ok(match journal {
            None => self.base.subscribe(path.into_udf_path(), args),
            journal => self.base.read_serialized(
                path.into_udf_path(),
                SyncClient::serialize(args),
                journal,
            ),
        })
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

    /// docs/spec/sync/remote.yaml, Linked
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

    /// docs/spec/sync/remote.yaml, Resets
    pub(crate) fn resend(&mut self) -> RemoteResult<Option<SessionRequestSeqNumber>> {
        let refused = self.ops.held();
        if refused.is_empty() {
            return Ok(None);
        }
        let mut push = None;
        for (waiter, path, args) in refused {
            let at = self.clock.wall_ms();
            let request = self.base.mutation(path, args, at);
            if matches!(waiter, Waiter::Mutation { .. }) {
                self.base.claim(request);
            }
            if matches!(waiter, Waiter::Push) {
                push = Some(request);
            }
            self.ops.mutation(request, waiter);
        }
        self.need()?;
        Ok(push)
    }

    /// docs/spec/sync/remote.yaml, Tokens
    pub(crate) fn identity(&mut self, call: u64, forced: bool) -> RemoteResult<()> {
        if let Some(provider) = self.provider() {
            let op = self.ops.issue(Host::Identity { call, forced })?;
            self.effects.push(Effect::Auth {
                op,
                provider,
                force_refresh: forced,
            });
            self.need()?;
            return Ok(());
        }
        if self.config.provider.is_some() {
            self.base.authenticate(AuthenticationToken::None);
        }
        self.identity_read(call)
    }

    /// docs/spec/sync/remote.yaml, Tokens
    pub(crate) fn authenticate(
        &mut self,
        call: u64,
        provider: Option<u32>,
    ) -> RemoteResult<Vec<u64>> {
        self.config.provider = provider;
        self.replace(Auth::Unset);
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
            Link::Token { op, .. } => {
                self.ops.abandon(op);
                self.begin(Dial::Fresh)?;
            }
            Link::Dialed { socket, .. } => {
                self.ops.abandon(socket);
                self.effects.push(Effect::Close { socket });
                self.begin(Dial::Fresh)?;
            }
            Link::Down { .. } | Link::Open { .. } | Link::Ended { .. } => {}
        }
        // docs/spec/sync/auth/claims.yaml, None
        if provider.is_none() {
            self.base.authenticate(AuthenticationToken::None);
        }
        Ok(replaced)
    }

    /// docs/spec/sync/auth/switch.yaml, Refused
    pub(crate) fn identity_token(&mut self, token: Option<String>) {
        let token = token.map_or(AuthenticationToken::None, AuthenticationToken::User);
        let rejections = self.rejections();
        match &mut self.auth {
            Auth::Refused => {
                self.base.authenticate(AuthenticationToken::None);
                return;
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
                self.replace(Auth::Held {
                    token: token.clone(),
                    rejections,
                    confirmation: Confirmation::sent(Some(&token)),
                    refetch: Refetch::Cached,
                });
            }
        }
        self.base.authenticate(token);
    }

    /// docs/spec/sync/auth/switch.yaml, Refetch
    fn replace(&mut self, auth: Auth) -> Auth {
        if let Auth::Held {
            refetch: Refetch::Asked { op },
            ..
        } = self.auth
        {
            self.ops.abandon(op);
        }
        std::mem::replace(&mut self.auth, auth)
    }

    /// docs/spec/sync/auth/switch.yaml, Refetch
    pub(crate) const fn refetch_at(&self) -> Option<f64> {
        match (&self.auth, self.link) {
            (
                Auth::Held {
                    refetch: Refetch::Due { at },
                    ..
                },
                Link::Open { .. },
            ) => Some(*at),
            (Auth::Unset | Auth::Held { .. } | Auth::Stale { .. } | Auth::Refused, _) => None,
        }
    }

    /// docs/spec/sync/auth/switch.yaml, Refetch
    pub(crate) fn refetch(&mut self) -> RemoteResult<()> {
        if self.refetch_at().is_none_or(|at| at > self.clock.mono_ms()) {
            return Ok(());
        }
        let next = match self.provider() {
            Some(provider) => {
                let op = self.ops.issue(Host::Refetch)?;
                self.effects.push(Effect::Auth {
                    op,
                    provider,
                    force_refresh: true,
                });
                Refetch::Asked { op }
            }
            None => Refetch::Off,
        };
        if let Auth::Held { refetch, .. } = &mut self.auth {
            *refetch = next;
        }
        Ok(())
    }

    /// docs/spec/sync/auth/switch.yaml, Refetch
    pub(crate) fn refetched(&mut self, op: OpId, token: Result<Option<String>, String>) -> bool {
        let Auth::Held {
            token: held,
            confirmation,
            refetch,
            ..
        } = &mut self.auth
        else {
            self.ops.stale = self.ops.stale.saturating_add(1);
            return false;
        };
        if *refetch != (Refetch::Asked { op }) {
            self.ops.stale = self.ops.stale.saturating_add(1);
            return false;
        }
        match token {
            Ok(Some(token)) if token.is_empty() => {
                self.refuse();
                self.base.authenticate(AuthenticationToken::None);
                true
            }
            Ok(Some(token)) if !matches!(held, AuthenticationToken::User(same) if *same == token) =>
            {
                let token = AuthenticationToken::User(token);
                *confirmation = Confirmation::sent(Some(&token));
                *refetch = Refetch::Fresh;
                held.clone_from(&token);
                self.base.authenticate(token);
                true
            }
            Ok(Some(_)) | Err(_) => {
                *refetch = Refetch::Off;
                false
            }
            Ok(None) => {
                self.refuse();
                self.base.authenticate(AuthenticationToken::None);
                true
            }
        }
    }

    /// docs/spec/sync/remote.yaml, Tokens
    fn rejected(&mut self) {
        let rejections = self.rejections().saturating_add(1);
        let token = match self.replace(Auth::Unset) {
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

    /// docs/spec/sync/remote.yaml, Tokens
    const fn rejections(&self) -> u32 {
        match self.auth {
            Auth::Held { rejections, .. } | Auth::Stale { rejections, .. } => rejections,
            Auth::Unset | Auth::Refused => 0,
        }
    }

    pub(crate) fn identity_read(&mut self, call: u64) -> RemoteResult<()> {
        self.read(Waiter::Identity { call })
    }

    /// docs/spec/sync/remote.yaml, Identified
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
        // docs/spec/sync/auth/switch.yaml, InPlace
        self.read_args(
            waiter,
            protocol::pull_function()?.into_udf_path(),
            protocol::identity_args(&[CURRENT_WIRE_CONTRACT_ID], named),
            None,
        )?;
        Ok(())
    }

    /// docs/spec/sync/reset.md, Denied
    fn named(&self) -> RemoteResult<Named> {
        let replica = ReplicaId::decode(self.store.replica()?);
        self.store.step(Partition, |store| {
            let fields = store.fields();
            let writer = match (fields.writer()?, &replica) {
                (Some(writer), _) => writer,
                (None, Some(replica)) => replica.writer(),
                (None, None) => return Ok(None),
            };
            let mut retired = store.replica().writers()?;
            retired.retain(|each| *each != writer);
            Ok(Some((writer, fields.acked()?, retired)))
        })
    }

    /// docs/spec/sync/reset.md, Denied; docs/spec/sync/reclaim.yaml, Taken; docs/spec/sync/drift.yaml, Diverged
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

    /// docs/spec/sync/remote.yaml, Identified
    pub(crate) fn stood(&mut self) -> RemoteResult<()> {
        if self.following.owed {
            self.follow(false)?;
            self.following.owed = false;
        }
        Ok(())
    }

    /// docs/spec/sync/reset.md, Identity
    pub(crate) fn reset_named(result: Option<&FunctionResult>) -> bool {
        matches!(result, Some(FunctionResult::Value(value)) if value.value().is_ok_and(|value| value.get("reset").is_some_and(|reset| *reset != Value::Null)))
    }

    /// docs/spec/sync/reset.md, Begin
    pub(crate) fn stalled(result: Option<&FunctionResult>) -> bool {
        matches!(result, Some(FunctionResult::Value(value)) if value.value().is_ok_and(|value| value.get("reset").and_then(Value::as_str) == Some("stalled")))
    }

    /// docs/spec/sync/reset.md, Epoch
    pub(crate) fn epoch_stands(&self, result: Option<&FunctionResult>) -> RemoteResult<Stands> {
        let Some(FunctionResult::Value(value)) = result else {
            return Ok(Stands::Held);
        };
        let value = &value.value()?;
        if value.get("contractId").and_then(Value::as_str) != Some(CURRENT_WIRE_CONTRACT_ID) {
            return Ok(Stands::Held);
        }
        let name = parse_deployment(value)?.get("name").cloned();
        // docs/spec/sync/reset.md, Foreign
        if self.store.step(Partition, move |store| {
            let held = store.deployment().read()?;
            Ok(held.is_some_and(|held| held.get("name") != name.as_ref()))
        })? {
            return Ok(Stands::Foreign);
        }
        // docs/spec/sync/drift.yaml, Diverged
        if value.get("diverged") == Some(&Value::Boolean(true)) {
            return Ok(Stands::Moved);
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
        self.store.step(Partition, move |store| {
            let deployment = store.deployment();
            match deployment.epoch()? {
                Some(held) if held == named => return Ok(Stands::Held),
                Some(Epoch::Named(_)) => return Ok(Stands::Moved),
                // docs/spec/sync/reset.md, Adopted
                Some(Epoch::Before) if !first => return Ok(Stands::Moved),
                Some(Epoch::Before) | None => {}
            }
            deployment.epoch_write(&named)?;
            Ok(Stands::Held)
        })
    }

    /// docs/spec/sync/reset.md, Denied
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

    /// docs/spec/sync/reset.md, Pushed
    pub(crate) fn epoch(&self) -> RemoteResult<Option<Epoch>> {
        self.store
            .step(Partition, |store| Ok(store.deployment().epoch()?))
    }

    /// docs/spec/sync/remote.yaml, Identified
    pub(crate) fn read_epoch(&self) -> RemoteResult<Epoch> {
        self.epoch()?
            .ok_or_else(|| RemoteError::protocol("the store has read no epoch"))
    }

    /// docs/spec/sync/remote.yaml, Resets
    pub(crate) fn reset(&mut self) -> RemoteResult<()> {
        let args = Object::default()
            .text("kind", "reset")
            .text("contract", &self.config.runtime.contract_id)
            .request();
        self.mutation(Waiter::Reset, protocol::push_function()?, args)?;
        Ok(())
    }

    /// docs/spec/sync/contracts.yaml, Said; docs/spec/sync/upgrade.yaml, Envelope, Held
    pub(crate) fn contract_refused(&self) -> Option<RemoteError> {
        let result = self.base.latest_results().get(&self.contract?)?;
        let FunctionResult::Value(value) = result else {
            return contract_failure(WIRE_ENDPOINT_PULL, result).map(|_| unanswered(result));
        };
        let value = match value.value() {
            Ok(value) => value,
            Err(error) => return Some(error),
        };
        let wire = value
            .get("contracts")
            .and_then(|contracts| contracts.get("wire"))
            .and_then(Value::as_str);
        if wire == Some(self.config.runtime.contract_id.as_str()) {
            return None;
        }
        Some(held(
            wire,
            behind(value.get("release").and_then(Value::as_str)),
        ))
    }

    /// docs/spec/sync/replication.yaml, Mismatch
    pub(crate) fn mismatched(result: Option<&FunctionResult>) -> Option<RemoteError> {
        match Self::identity_answer(result?) {
            Err(error @ RemoteError::DeploymentMismatch { .. }) => Some(error),
            Ok(_) | Err(_) => None,
        }
    }

    /// docs/spec/sync/replication.yaml, Thrown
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

    /// docs/spec/sync/remote.yaml, Identified; docs/spec/sync/reset.md, Accepted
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

    /// docs/spec/sync/remote.yaml, Identified
    pub(crate) fn deployment(&self, deployment: &Value) -> RemoteResult<()> {
        #[cfg(feature = "counters")]
        self.store.refused()?;
        self.store.step(Partition, |store| {
            Ok(store.deployment().write(deployment)?)
        })
    }

    pub(crate) fn identity_adopt(&mut self, accepted: &AcceptedIdentity) -> RemoteResult<()> {
        self.store.step(Partition, |store| {
            Ok(store.identity().write(
                &accepted.identity_key,
                accepted.identity.as_ref(),
                accepted.user.as_deref(),
            )?)
        })?;
        self.config
            .runtime
            .contract_id
            .clone_from(&accepted.contract_id);
        Ok(())
    }
}

/// docs/spec/sync/upgrade.yaml, Held
#[cold]
#[optimize(size)]
#[inline(never)]
fn held(wire: Option<&str>, behind: Behind) -> RemoteError {
    RemoteError::mismatch(
        format!(
            "{WIRE_ENDPOINT_PULL} contract names the deployment's wire {}, not this build's {CURRENT_WIRE_CONTRACT_ID}",
            wire.unwrap_or("(none)")
        ),
        Said::Envelope(behind),
    )
}

/// docs/spec/sync/upgrade.yaml, Behind
#[cold]
#[optimize(size)]
#[inline(never)]
fn unanswered(result: &FunctionResult) -> RemoteError {
    let (message, ..) = failure_parts(result);
    RemoteError::mismatch(
        format!("{WIRE_ENDPOINT_PULL} answers no envelope: {message}"),
        Said::Envelope(Behind::Deployment),
    )
}

/// docs/spec/sync/upgrade.yaml, Behind
fn behind(deployment: Option<&str>) -> Behind {
    let Some(deployment) = deployment else {
        return Behind::Deployment;
    };
    let order = Release::decode(deployment)
        .zip(Release::decode(RELEASE))
        .map(|(deployment, device)| deployment.order(&device));
    match order {
        Some(std::cmp::Ordering::Greater) => Behind::Device,
        Some(std::cmp::Ordering::Less) => Behind::Deployment,
        Some(std::cmp::Ordering::Equal) | None => Behind::Neither,
    }
}

/// docs/spec/sync/upgrade.yaml, Behind
struct Release<'a> {
    core: [u64; 3],
    pre: Option<&'a str>,
}

impl<'a> Release<'a> {
    fn decode(text: &'a str) -> Option<Self> {
        let (version, build) = text
            .split_once('+')
            .map_or((text, None), |(version, build)| (version, Some(build)));
        if build.is_some_and(|build| !build.split('.').all(identifier)) {
            return None;
        }
        let (core, pre) = version
            .split_once('-')
            .map_or((version, None), |(core, pre)| (core, Some(pre)));
        let valid = |part: &str| {
            identifier(part)
                && (!part.bytes().all(|byte| byte.is_ascii_digit()) || numeric(part).is_some())
        };
        if pre.is_some_and(|pre| !pre.split('.').all(valid)) {
            return None;
        }
        let mut parts = core.split('.').map(numeric);
        let release = Self {
            core: [parts.next()??, parts.next()??, parts.next()??],
            pre,
        };
        parts.next().is_none().then_some(release)
    }

    fn order(&self, other: &Self) -> std::cmp::Ordering {
        self.core
            .cmp(&other.core)
            .then_with(|| match (self.pre, other.pre) {
                (None, None) => std::cmp::Ordering::Equal,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (Some(_), None) => std::cmp::Ordering::Less,
                (Some(left), Some(right)) => {
                    let mut left = left.split('.');
                    let mut right = right.split('.');
                    loop {
                        let order = match (left.next(), right.next()) {
                            (None, None) => return std::cmp::Ordering::Equal,
                            (None, Some(_)) => return std::cmp::Ordering::Less,
                            (Some(_), None) => return std::cmp::Ordering::Greater,
                            (Some(a), Some(b)) => match (numeric(a), numeric(b)) {
                                (Some(a), Some(b)) => a.cmp(&b),
                                (Some(_), None) => std::cmp::Ordering::Less,
                                (None, Some(_)) => std::cmp::Ordering::Greater,
                                (None, None) => a.cmp(b),
                            },
                        };
                        if order.is_ne() {
                            return order;
                        }
                    }
                }
            })
    }
}

/// docs/spec/sync/upgrade.yaml, Behind
fn identifier(part: &str) -> bool {
    !part.is_empty()
        && part
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

/// docs/spec/sync/upgrade.yaml, Behind
fn numeric(part: &str) -> Option<u64> {
    let digits = !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    (digits && (part == "0" || !part.starts_with('0')))
        .then(|| part.parse().ok())
        .flatten()
}

/// docs/spec/sync/replication.yaml, Mismatch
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
            RemoteError::mismatch(
                format!("{WIRE_ENDPOINT_PULL} identity is not one this build speaks: {message}"),
                Said::Refusal,
            )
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

/// docs/spec/sync/remote.yaml, Refusals
pub(crate) type FailureParts = (String, Option<String>, Option<String>, Option<Value>);

/// docs/spec/sync/replication.yaml, Mismatch
#[cold]
#[optimize(size)]
#[inline(never)]
pub(crate) fn read_failure(result: &FunctionResult) -> RemoteResult<FailureParts> {
    if let FunctionResult::ErrorMessage(message) = result
        && message.contains("Could not find public function")
    {
        return Err(RemoteError::mismatch(
            format!("{WIRE_READ_MODULE} serves no read this build places: {message}"),
            Said::Refusal,
        ));
    }
    match contract_failure(WIRE_READ_MODULE, result) {
        Some(error) => Err(error),
        None => Ok(failure_parts(result)),
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
pub(crate) fn failure_parts(result: &FunctionResult) -> FailureParts {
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
                said: Said::Refusal,
            },
            _ => RemoteError::Protocol(format!(
                "{function_name} failed: {} data={:?}",
                error.message, error.data
            )),
        },
    }
}

/// docs/spec/sync/remote.yaml, Identified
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

/// docs/spec/runtime/kernel.yaml, Admitted
pub(crate) fn unnamed(token: &Result<Option<String>, String>) -> bool {
    matches!(token, Ok(token) if token.as_deref().is_none_or(str::is_empty))
}
