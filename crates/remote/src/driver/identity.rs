//! docs/spec/sync/remote.yaml, Tokens, Identified

use std::cmp::Ordering;
use std::collections::VecDeque;

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use storage::CURRENT_WIRE_CONTRACT_ID;

use super::{
    Answered, Driver, Effect, Next, Output, Signed,
    link::{Dial, Link, Session},
    ops::{Host, OpId, Retry, Waiter},
};
use crate::{
    RemoteError, RemoteExit, RemoteMutationCause, RemoteResult, RemoteTick,
    config::{EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY, RemoteFunction},
    error::{Behind, Said},
    protocol,
    push::ReplicaId,
    release::RELEASE,
    store::Access::Partition,
    sync::{
        AuthenticationToken, FunctionResult, IdentityVersion, ServerMessage, SubscriberId,
        Timestamp, Value,
    },
};

/// docs/spec/sync/remote.yaml, Tokens
const AUTH_CONFIRMATION_ATTEMPTS: u32 = 2;

/// docs/spec/sync/auth/switch.yaml, Refetch
const REFETCH_MAX_MS: f64 = 20.0 * 24.0 * 60.0 * 60.0 * 1000.0;

/// docs/spec/sync/auth/partitions.yaml, Principal
#[derive(Debug, Clone, PartialEq)]
pub struct AcceptedIdentity {
    pub identity: Option<Value>,
    pub identity_key: String,
    pub user: Option<String>,
    pub contract_id: String,
}

/// docs/spec/sync/remote.yaml, Identified
pub(super) type Parked = (Waiter, FunctionResult, Option<Timestamp>);

/// docs/spec/sync/auth/switch.yaml, Paused; docs/spec/sync/replication.yaml, Unaccepted
pub(super) enum Identity {
    /// docs/spec/sync/remote.yaml, Identified
    Paused {
        held: Vec<Parked>,
        deployment: Deployment,
    },
    /// docs/spec/sync/remote.yaml, Identified
    Unaccepted {
        held: Vec<Parked>,
        deployment: Deployment,
    },
    Accepted,
}

/// docs/spec/sync/replication.yaml, Mismatch
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Deployment {
    Unproven,
    Mismatched,
}

impl Identity {
    pub(super) const fn open(mismatched: bool) -> Self {
        Self::Paused {
            held: Vec::new(),
            deployment: if mismatched {
                Deployment::Mismatched
            } else {
                Deployment::Unproven
            },
        }
    }

    /// docs/spec/sync/replication.yaml, Mismatch
    pub(super) const fn mismatch(&mut self) {
        match self {
            Self::Paused { deployment, .. } | Self::Unaccepted { deployment, .. } => {
                *deployment = Deployment::Mismatched;
            }
            Self::Accepted => {}
        }
    }
}

/// docs/spec/sync/auth/switch.yaml, Auth
#[derive(Default)]
pub(super) enum Auth {
    #[default]
    Unset,
    Held {
        token: AuthenticationToken,
        rejections: u32,
        confirmation: Confirmation,
        refetch: Refetch,
    },
    /// docs/spec/sync/auth/switch.yaml, Stale
    Stale {
        token: Option<AuthenticationToken>,
        rejections: u32,
        confirmation: Confirmation,
    },
    /// docs/spec/sync/auth/switch.yaml, Refused
    Refused,
}

/// docs/spec/sync/auth/switch.yaml, Confirmation
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Confirmation {
    Unconfirmed,
    Confirmed,
}

/// docs/spec/sync/auth/switch.yaml, Refetch
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Refetch {
    Cached,
    Fresh,
    Due { at: f64 },
    Asked { op: OpId },
    Off,
}

impl Confirmation {
    const fn sent(token: Option<&AuthenticationToken>) -> Self {
        match token {
            Some(AuthenticationToken::User(_)) => Self::Unconfirmed,
            Some(AuthenticationToken::None) | None => Self::Confirmed,
        }
    }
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
                let delay = if delay > 0.0 {
                    delay.min(REFETCH_MAX_MS)
                } else {
                    0.0
                };
                Self::Due { at: now + delay }
            }),
            Self::Due { .. } | Self::Asked { .. } | Self::Off => self,
        }
    }
}

impl Auth {
    pub(super) const fn asks(&self) -> Option<bool> {
        match self {
            Self::Unset => Some(false),
            Self::Stale { .. } => Some(true),
            Self::Held { .. } | Self::Refused => None,
        }
    }

    pub(super) fn sent(&mut self) -> Option<AuthenticationToken> {
        match self {
            Self::Held {
                token,
                confirmation,
                ..
            } => {
                *confirmation = Confirmation::sent(Some(token));
                Some(token.clone())
            }
            Self::Stale {
                token,
                confirmation,
                ..
            } => {
                *confirmation = Confirmation::sent(token.as_ref());
                token.clone()
            }
            Self::Unset | Self::Refused => None,
        }
    }

    const fn rejections(&self) -> u32 {
        match self {
            Self::Held { rejections, .. } | Self::Stale { rejections, .. } => *rejections,
            Self::Unset | Self::Refused => 0,
        }
    }

    /// docs/spec/sync/auth/switch.yaml, Confirmation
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

pub(super) enum Followed {
    Read(Named),
    Owed(Named),
}

/// docs/spec/sync/drift.yaml, Diverged
type Named = Option<(sequence::Writer, Option<u64>)>;

impl Default for Followed {
    fn default() -> Self {
        Self::Read(None)
    }
}

impl Followed {
    fn named(&self) -> &Named {
        match self {
            Self::Read(named) | Self::Owed(named) => named,
        }
    }

    fn take(&mut self) -> Named {
        match std::mem::take(self) {
            Self::Read(named) | Self::Owed(named) => named,
        }
    }
}

impl Session {
    /// docs/spec/sync/auth/switch.yaml, Refused
    pub(crate) const fn refused(&self) -> bool {
        matches!(self.auth, Auth::Refused)
    }

    fn refuse(&mut self) {
        self.replace(Auth::Refused);
        self.out.push(Output::Refused);
        self.base
            .withhold(self.ops.lanes().map(|(request, _)| request));
    }

    /// docs/spec/sync/remote.yaml, Tokens
    pub(super) const fn provider(&self) -> Option<u32> {
        if self.refused() {
            None
        } else {
            self.config.provider
        }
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

    /// docs/spec/sync/remote.yaml, Tokens
    pub(super) fn given(&mut self, token: Option<String>) {
        let token = token.map_or(AuthenticationToken::None, AuthenticationToken::User);
        match &self.auth {
            Auth::Stale { token: refused, .. }
                if token == AuthenticationToken::None || refused.as_ref() == Some(&token) =>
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
                let rejections = self.auth.rejections();
                self.replace(Auth::Held {
                    token,
                    rejections,
                    confirmation: Confirmation::Confirmed,
                    refetch,
                });
            }
        }
    }

    pub(super) fn authed(&mut self, message: &ServerMessage) -> bool {
        match message {
            ServerMessage::Transition {
                start_version,
                end_version,
                ..
            } if end_version.identity > start_version.identity => {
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
            ServerMessage::AuthError {
                base_version,
                auth_update_attempted,
                ..
            } => {
                if self.passed_over(*base_version, *auth_update_attempted) {
                    return false;
                }
                self.rejected();
            }
            _ => {}
        }
        true
    }

    /// docs/spec/sync/auth/switch.yaml, Stale
    fn passed_over(&self, base: Option<IdentityVersion>, attempted: Option<bool>) -> bool {
        matches!(self.auth, Auth::Unset)
            || self.base.unsent()
            || (attempted == Some(false) && self.auth.unconfirmed())
            || base.is_some_and(|base| base.saturating_add(1) < self.base.identity_version())
    }

    /// docs/spec/sync/remote.yaml, Tokens
    fn rejected(&mut self) {
        let rejections = self.auth.rejections().saturating_add(1);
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
                };
            }
        }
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
            return self.need();
        }
        if self.config.provider.is_some() {
            self.base.authenticate(AuthenticationToken::None);
        }
        self.identity_read(call)
    }

    /// docs/spec/sync/auth/switch.yaml, `InPlace`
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
        let rejections = self.auth.rejections();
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
            self.ops.discard();
            return false;
        };
        if *refetch != (Refetch::Asked { op }) {
            self.ops.discard();
            return false;
        }
        match token {
            Ok(Some(token)) if !token.is_empty() => {
                if matches!(held, AuthenticationToken::User(same) if *same == token) {
                    *refetch = Refetch::Off;
                    return false;
                }
                let token = AuthenticationToken::User(token);
                *confirmation = Confirmation::sent(Some(&token));
                *refetch = Refetch::Fresh;
                held.clone_from(&token);
                self.base.authenticate(token);
                true
            }
            Ok(_) => {
                self.refuse();
                self.base.authenticate(AuthenticationToken::None);
                true
            }
            Err(_) => {
                *refetch = Refetch::Off;
                false
            }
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
        let args = protocol::identity_args(&[CURRENT_WIRE_CONTRACT_ID], named.as_ref());
        self.following = Followed::Read(named);
        // docs/spec/sync/auth/switch.yaml, InPlace
        let path = RemoteFunction::parse(protocol::IDENTITY)?.into_udf_path();
        self.read_args(waiter, path, args, None)?;
        Ok(())
    }

    /// docs/spec/sync/drift.yaml, Diverged
    fn named(&self) -> RemoteResult<Named> {
        let replica = ReplicaId::decode(self.store.replica()?);
        self.store.step(Partition, |store| {
            let fields = store.fields();
            let writer = match (fields.writer()?, &replica) {
                (Some(writer), _) => writer,
                (None, Some(replica)) => replica.writer(),
                (None, None) => return Ok(None),
            };
            Ok(Some((writer, fields.acked()?)))
        })
    }

    /// docs/spec/sync/reclaim.yaml, Taken; docs/spec/sync/drift.yaml, Diverged
    pub(crate) fn follow(&mut self, through: bool) -> RemoteResult<()> {
        if !self.ops.watching() {
            self.following = Followed::Owed(self.following.take());
            return Ok(());
        }
        let named = self.named()?;
        let moved = match (&named, self.following.named()) {
            (Some((writer, at)), Some((was, at_was))) => writer != was || (through && at != at_was),
            (named, was) => named.is_some() != was.is_some(),
        };
        if moved {
            self.subscribe(Waiter::Stamp, named)?;
        }
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Identified
    pub(crate) fn stood(&mut self) -> RemoteResult<()> {
        if let Followed::Owed(_) = self.following {
            self.follow(false)?;
            self.following = Followed::Read(self.following.take());
        }
        Ok(())
    }

    /// docs/spec/sync/contracts.yaml, Said
    pub(crate) fn said(&mut self) -> RemoteResult<()> {
        if self.contract.is_none() {
            self.contract = Some(self.base.subscribe_serialized(
                RemoteFunction::parse(protocol::WIRE)?.into_udf_path(),
                protocol::contract_args(),
            ));
        }
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Identified
    pub(crate) fn pull(
        &mut self,
        (function, args): protocol::Pulled,
    ) -> RemoteResult<SubscriberId> {
        self.said()?;
        Ok(self.base.subscribe(function.into_udf_path(), args))
    }

    /// docs/spec/sync/contracts.yaml, Said; docs/spec/sync/upgrade.yaml, Envelope, Held
    pub(crate) fn contract_refused(&self) -> Option<RemoteError> {
        let result = self.base.latest_results().get(&self.contract?)?;
        let FunctionResult::Value(value) = result else {
            return contract_failure(protocol::WIRE, result).map(|_| unanswered(result));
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
                .unwrap_or_else(|| function_result_error(protocol::IDENTITY, result)));
        };
        let value = &value.value()?;
        let accepted = parse_identity_response(value, &[CURRENT_WIRE_CONTRACT_ID])?;
        Ok((accepted, parse_deployment(value)?))
    }

    /// docs/spec/sync/remote.yaml, Identified
    pub(crate) fn deployment(&self, deployment: &Value) -> RemoteResult<()> {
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

impl Driver {
    /// docs/spec/sync/auth/switch.yaml, Paused
    pub(super) const fn authenticating(&self) -> bool {
        !matches!(self.identity, Identity::Accepted)
    }

    /// docs/spec/sync/replication.yaml, Mismatch
    pub(super) const fn mismatched(&self) -> bool {
        matches!(
            self.identity,
            Identity::Paused {
                deployment: Deployment::Mismatched,
                ..
            } | Identity::Unaccepted {
                deployment: Deployment::Mismatched,
                ..
            }
        )
    }

    /// docs/spec/sync/auth/switch.yaml, `InPlace`
    pub(super) fn authenticate(&mut self, call: u64, provider: Option<u32>) -> RemoteResult<()> {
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
    pub(super) fn pause(&mut self) {
        if let Identity::Accepted = self.identity {
            self.identity = Identity::open(false);
        }
        self.pushes.rebind();
        self.uploads.rebind();
        self.hosted.rebind(&mut self.session);
        let lanes = self
            .session
            .ops
            .lanes()
            .map(|(request, _)| request)
            .collect::<Vec<_>>();
        self.session.base.withhold(lanes);
    }

    /// docs/spec/sync/auth/switch.yaml, Refreshed
    pub(super) fn refreshed(&mut self) -> RemoteResult<()> {
        self.pause();
        // docs/spec/sync/link.yaml, Requests
        self.unreachable();
        self.session.reopen()?;
        self.identify()
    }

    /// docs/spec/sync/auth/switch.yaml, `InPlace`
    pub(super) fn identify(&mut self) -> RemoteResult<()> {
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

    /// docs/spec/sync/replication.yaml, Unaccepted
    pub(super) fn identified(
        &mut self,
        subscriber: SubscriberId,
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        let unaccepted = self
            .session
            .base
            .latest_results()
            .get(&subscriber)
            .is_none_or(|result| Session::identity_answer(result).is_err());
        self.identity = match std::mem::replace(&mut self.identity, Identity::Accepted) {
            Identity::Paused { held, deployment } | Identity::Unaccepted { held, deployment }
                if unaccepted =>
            {
                Identity::Unaccepted { held, deployment }
            }
            Identity::Paused { held, deployment } | Identity::Unaccepted { held, deployment } => {
                Identity::Paused { held, deployment }
            }
            Identity::Accepted => Identity::Accepted,
        };
        if unaccepted {
            self.pushes.forget(&mut self.session, tick)?;
        }
        Ok(())
    }

    pub(super) fn adopt(&mut self, call: u64, result: &FunctionResult) -> RemoteResult<Next> {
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

    pub(super) fn accept(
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
        if accepted {
            let held = match std::mem::replace(&mut self.identity, Identity::Accepted) {
                Identity::Paused { held, .. } | Identity::Unaccepted { held, .. } => Some(held),
                Identity::Accepted => None,
            };
            if let Some(signed) = Signed::of(&self.identity) {
                self.pushes.resend(signed, &mut self.session)?;
            }
            if let Some(held) = held {
                if !self.session.refused() {
                    self.session.base.resume();
                }
                return Ok(Next::Parked(held.into()));
            }
        }
        Ok(Next::Parked(VecDeque::new()))
    }

    pub(super) fn unpark(
        &mut self,
        held: &mut VecDeque<Parked>,
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        while let Some((waiter, result, at)) = held.front() {
            self.continued(*waiter, result.clone(), *at, tick)?;
            held.pop_front();
        }
        // docs/spec/files/upload.yaml, Partitioned
        self.uploads.rebind();
        Ok(())
    }
}

/// docs/spec/sync/remote.yaml, Identified
fn parse_identity_response(
    answer: &Value,
    expected_contract_ids: &[&str],
) -> RemoteResult<AcceptedIdentity> {
    let received = answer.get("contractId").and_then(Value::as_str);
    let Some(contract_id) = received.filter(|received| expected_contract_ids.contains(received))
    else {
        let received = received.unwrap_or("missing");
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
        .unwrap_or(EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY)
        .to_owned();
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
        contract_id: contract_id.to_owned(),
    })
}

/// docs/spec/sync/remote.yaml, Identified
pub(super) fn parse_deployment(answer: &Value) -> RemoteResult<Value> {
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

/// docs/spec/sync/auth/switch.yaml, Refetch
fn lifetime(token: &str) -> Option<f64> {
    let payload = token.split('.').nth(1)?;
    let bytes = URL_SAFE_NO_PAD.decode(payload.trim_end_matches('=')).ok()?;
    let claims = storage::json::object(std::str::from_utf8(&bytes).ok()?).ok()?;
    let claim = |name: &str| claims.get(name)?.get().parse::<f64>().ok();
    let lifetime = claim("exp")? - claim("iat")?;
    (lifetime > 2.0).then_some(lifetime)
}

/// docs/spec/runtime/kernel.yaml, Admitted
pub(crate) fn unnamed(token: &Result<Option<String>, String>) -> bool {
    matches!(token, Ok(token) if token.as_deref().is_none_or(str::is_empty))
}

/// docs/spec/sync/upgrade.yaml, Held
#[cold]
#[optimize(size)]
#[inline(never)]
fn held(wire: Option<&str>, behind: Behind) -> RemoteError {
    RemoteError::mismatch(
        format!(
            "{} contract names the deployment's wire {}, not this build's {CURRENT_WIRE_CONTRACT_ID}",
            protocol::WIRE,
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
        format!("{} answers no envelope: {message}", protocol::WIRE),
        Said::Envelope(Behind::Deployment),
    )
}

/// docs/spec/sync/upgrade.yaml, Behind
fn behind(deployment: Option<&str>) -> Behind {
    let Some(deployment) = deployment else {
        return Behind::Deployment;
    };
    match release(deployment)
        .zip(release(RELEASE))
        .map(|(deployment, device)| deployment.cmp(&device))
    {
        Some(Ordering::Greater) => Behind::Device,
        Some(Ordering::Less) => Behind::Deployment,
        Some(Ordering::Equal) | None => Behind::Neither,
    }
}

type Release<'a> = ([u64; 3], bool, Vec<Result<u64, &'a str>>);

/// docs/spec/sync/upgrade.yaml, Behind
fn release(text: &str) -> Option<Release<'_>> {
    let (version, build) = text
        .split_once('+')
        .map_or((text, None), |(version, build)| (version, Some(build)));
    if build.is_some_and(|build| !build.split('.').all(identifier)) {
        return None;
    }
    let (core, pre) = version
        .split_once('-')
        .map_or((version, None), |(core, pre)| (core, Some(pre)));
    let ids = pre
        .into_iter()
        .flat_map(|pre| pre.split('.'))
        .map(|part| {
            if !identifier(part) {
                None
            } else if part.bytes().all(|byte| byte.is_ascii_digit()) {
                numeric(part).map(Ok)
            } else {
                Some(Err(part))
            }
        })
        .collect::<Option<Vec<_>>>()?;
    let mut parts = core.split('.').map(numeric);
    let core = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some((core, pre.is_none(), ids))
}

fn identifier(part: &str) -> bool {
    !part.is_empty()
        && part
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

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
                format!(
                    "{} identity is not one this build speaks: {message}",
                    protocol::IDENTITY
                ),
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

fn convex_error_code(data: &Value) -> Option<&str> {
    match data {
        Value::Object(fields) => match fields.get("code") {
            Some(Value::String(code)) => Some(code.as_str()),
            _ => None,
        },
        _ => None,
    }
}
