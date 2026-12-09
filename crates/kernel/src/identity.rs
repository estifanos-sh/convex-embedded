//! Identity admission: which application identity each token provider runs calls and watches as,
//! and when it may. The core numbers one provider for each client that
//! arrives; the host sets its source (Convex's `setAuth`, or `clearAuth` when it has none) and
//! answers the token reads the core asks for; the core admits the identity the source names, from
//! the store or from the deployment's negotiation, gates the provider's calls and watches on it,
//! reports `onChange` once per source, and judges which provider the replication session takes
//! its tokens from (`remote::Claims`).

mod token;

use std::collections::{BTreeMap, BTreeSet};

use binding::CoreEffect;
use remote::{AcceptedIdentity, Claims, Operations};
use storage::{EmbeddedStore, StorageError};
use value::Value;

use crate::calls::{Calls, Gate, Tenure};
use crate::outbox::Outbox;
use crate::reads::Tally;
use crate::watches::Watches;

use self::token::Subject;

/// What an admission step reads and moves: the store, the core's table of operations, and the
/// queues its decisions reach.
pub(crate) struct Stage<'a> {
    pub(crate) store: &'a EmbeddedStore,
    pub(crate) operations: &'a mut Operations,
    pub(crate) calls: &'a mut Calls,
    pub(crate) outbox: &'a mut Outbox,
    pub(crate) watches: &'a mut Watches,
    pub(crate) tally: &'a Tally,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    /// No source set yet: the provider runs as the identity the store holds.
    Unset,
    /// The provider's token is being read; `forced` once its first read answered no one.
    Asked {
        op: u32,
        forced: bool,
    },
    /// The provider names no one: the store is moved to the signed-out partition.
    SignedOut,
    /// The identity it names is the deployment's to accept.
    Awaited,
    /// No deployment can accept the identity it names.
    Offline,
    Admitted,
}

struct Provider {
    hosted: bool,
    state: State,
    source: Source,
}

/// docs/spec/sync/auth/switch.yaml, Refused
#[derive(Default)]
struct Source {
    /// The sources set on it so far; a session's negotiation names the one it read for.
    generation: u32,
    named: bool,
    /// Who its last token named.
    subject: Option<Subject>,
    refused: bool,
    /// The partition the deployment's negotiation last accepted it into.
    accepted: Option<String>,
    /// What `onChange` last reported.
    reported: Option<bool>,
}

impl Provider {
    /// Whether the store standing in `key`, held by `identity`, is this provider's own: the one
    /// its token names, or signed out for a provider that names no one.
    fn owns(&self, key: &str, identity: Option<&Value>) -> bool {
        if self.source.accepted.as_deref() == Some(key) {
            return true;
        }
        match identity {
            None => !self.source.named || self.source.refused,
            Some(identity) => {
                self.source.named
                    && self
                        .source
                        .subject
                        .as_ref()
                        .is_some_and(|subject| subject.names(identity))
            }
        }
    }
}

pub(crate) struct Identity {
    providers: BTreeMap<u32, Provider>,
    /// The number the next client that arrives is given.
    next: u32,
    claims: Claims,
    /// The providers whose source names no one, waiting to move the store to the signed-out
    /// partition: what a turn's `progress` runs, without a walk of every provider.
    signing: BTreeSet<u32>,
    /// The partition of the identity no one holds, which a provider that names no one moves the
    /// store to.
    signed_out: String,
    #[cfg(feature = "counters")]
    visits: u64,
}

impl Identity {
    pub(crate) fn new(signed_out: String) -> Self {
        Self {
            providers: BTreeMap::new(),
            next: 0,
            claims: Claims::default(),
            signing: BTreeSet::new(),
            signed_out,
            #[cfg(feature = "counters")]
            visits: 0,
        }
    }

    /// Numbers past the providers of the instance `ended`, which a reopened core enters again.
    pub(crate) const fn follow(&mut self, ended: &Self) {
        self.next = ended.next;
    }

    /// A client arrived: the number its calls and watches are made as.
    pub(crate) fn arrive(&mut self, hosted: bool, stage: &mut Stage<'_>) -> u32 {
        self.next = self.next.wrapping_add(1).max(1);
        let provider = self.next;
        self.enter(provider, hosted, stage);
        provider
    }

    /// Files the provider `provider` of a client that arrived, its calls running as the identity
    /// the store holds until its first source.
    pub(crate) fn enter(&mut self, provider: u32, hosted: bool, stage: &mut Stage<'_>) {
        self.providers.insert(
            provider,
            Provider {
                hosted,
                state: State::Unset,
                source: Source::default(),
            },
        );
        self.claims.arrive(provider, hosted);
        gate(&mut self.claims, provider, Gate::Admitted, stage);
    }

    /// The application set the source of `provider`, its `generation`th: what was admitted under
    /// the one before is withdrawn: its calls wait for the identity this one names, and its
    /// watches run again, reading loading until it is admitted, on every host alike. A provider
    /// no client holds is not set.
    pub(crate) fn set(
        &mut self,
        provider: u32,
        source: bool,
        fresh: bool,
        generation: Option<u32>,
        stage: &mut Stage<'_>,
    ) -> Option<u32> {
        let entry = self.providers.get_mut(&provider)?;
        entry.source = Source {
            generation: generation.unwrap_or_else(|| entry.source.generation.wrapping_add(1)),
            named: source,
            ..Source::default()
        };
        let next = if source {
            Self::ask(provider, false, stage)
                .map_or(State::Awaited, |op| State::Asked { op, forced: false })
        } else {
            State::SignedOut
        };
        enter_state(&mut self.signing, provider, entry, next);
        let generation = entry.source.generation;
        self.claims.set(provider, fresh);
        gate(&mut self.claims, provider, Gate::Awaited, stage);
        let rereads = stage.watches.reread(Some(provider), stage.outbox);
        stage.tally.reread(rereads);
        Some(generation)
    }

    /// The page of `provider` was shown or hidden: only where its claim ranks moves, so a token
    /// the session asked of it is asked of the new holder once the turn judges it
    /// (docs/spec/sync/auth/claims.yaml, Shown). Whether a hide was stamped, which a reopen keeps,
    /// or none where nothing moved.
    pub(crate) fn show(&mut self, provider: u32, visible: bool) -> Option<bool> {
        self.claims.show(provider, visible)
    }

    /// The client of `provider` left: what waited on it is left, and nothing of it is kept.
    /// Answers whether it was the last client that replicates.
    pub(crate) fn retire(&mut self, provider: u32, calls: &mut Calls, outbox: &mut Outbox) -> bool {
        if self.providers.remove(&provider).is_some() {
            calls.forget(provider, outbox);
        }
        self.signing.remove(&provider);
        self.claims.leave(provider)
    }

    /// What a call or watch made as `provider` is made as: none before its first source, when it
    /// runs as the identity the store holds.
    pub(crate) fn made_as(&self, provider: u32) -> u32 {
        match self.providers.get(&provider) {
            Some(entry) if entry.state == State::Unset => 0,
            _ => provider,
        }
    }

    #[cfg(feature = "counters")]
    pub(crate) fn visits(&self) -> u64 {
        self.visits + self.claims.visits()
    }

    #[cfg(feature = "counters")]
    fn visit(&mut self, count: u64) {
        self.visits += count;
    }

    /// Whether a client arrived, set its source, was shown or hidden, or left since the holder
    /// was last judged.
    pub(crate) fn moved(&mut self) -> bool {
        self.claims.moved()
    }

    /// The provider the replication session takes its tokens from, and the generation of the
    /// source it reads; none while no replicating client set one.
    pub(crate) fn holder(&mut self) -> Option<(u32, u32)> {
        let provider = self.claims.holder()?;
        self.providers
            .get(&provider)
            .map(|entry| (provider, entry.source.generation))
    }

    fn ask(provider: u32, forced: bool, stage: &mut Stage<'_>) -> Option<u32> {
        let op = stage.operations.admission(provider).ok()?;
        stage.outbox.effect(&CoreEffect::Auth {
            op,
            provider,
            force_refresh_token: forced,
        });
        Some(op)
    }

    /// The host answered the token read `op` of `provider`. As Convex's client judges it, a token
    /// that is null and then null again after a forced refresh names no one.
    pub(crate) fn token(
        &mut self,
        provider: u32,
        op: u32,
        result: Result<Option<String>, String>,
        stage: &mut Stage<'_>,
    ) {
        let Some(entry) = self.providers.get_mut(&provider) else {
            return;
        };
        let result = result.map(|token| token.filter(|token| !token.is_empty()));
        let State::Asked {
            op: reading,
            forced,
        } = entry.state
        else {
            return;
        };
        if reading != op {
            return;
        }
        match result {
            Ok(None) if !forced => {
                entry.state = Self::ask(provider, true, stage)
                    .map_or(State::Awaited, |op| State::Asked { op, forced: true });
            }
            Ok(None) => {
                entry.source.refused = true;
                enter_state(&mut self.signing, provider, entry, State::SignedOut);
            }
            Ok(Some(token)) => {
                entry.source.subject = Subject::of(&token);
                self.judge(provider, stage);
            }
            Err(_) => {
                entry.source.subject = None;
                self.judge(provider, stage);
            }
        }
    }

    /// A token read says who the provider names: the identity the store already holds, if it is
    /// that one, is admitted offline; any other is the deployment's to accept, or refused.
    fn judge(&mut self, provider: u32, stage: &mut Stage<'_>) {
        let Some(entry) = self.providers.get_mut(&provider) else {
            return;
        };
        let named = stage
            .calls
            .standing()
            .identity
            .as_ref()
            .is_some_and(|identity| {
                entry
                    .source
                    .subject
                    .as_ref()
                    .is_some_and(|subject| subject.names(identity))
            });
        if named {
            self.admit(provider, true, true, stage);
        } else if entry.hosted {
            entry.state = State::Awaited;
        } else {
            entry.state = State::Offline;
            gate(&mut self.claims, provider, Gate::Offline, stage);
            let rereads = stage.watches.reread(Some(provider), stage.outbox);
            stage.tally.reread(rereads);
        }
    }

    /// The deployment accepted `accepted` for the session `session` authenticates with, a provider
    /// and the source of it the session read for: one the application has since set again is
    /// not this source's. A session that names no one while its provider has a source is the
    /// deployment refusing that token.
    pub(crate) fn negotiated(
        &mut self,
        session: Option<(u32, u32)>,
        accepted: &AcceptedIdentity,
        stage: &mut Stage<'_>,
    ) -> Result<(), StorageError> {
        let provider = session
            .filter(|(provider, generation)| {
                self.providers
                    .get(provider)
                    .is_some_and(|entry| entry.source.generation == *generation)
            })
            .map(|(provider, _)| provider);
        if let Some(entry) = provider.and_then(|provider| self.providers.get_mut(&provider)) {
            if accepted.identity.is_none() && entry.source.named {
                entry.source.refused = true;
            }
            entry.source.accepted = Some(accepted.identity_key.clone());
        }
        self.sync(true, stage)?;
        if let Some(provider) = provider
            && self
                .providers
                .get(&provider)
                .is_some_and(|entry| entry.state != State::Admitted)
        {
            self.admit(provider, accepted.identity.is_some(), true, stage);
        }
        Ok(())
    }

    /// docs/spec/sync/auth/switch.yaml, Refused
    pub(crate) fn refuses(&self, (provider, generation): (u32, u32)) -> bool {
        self.providers
            .get(&provider)
            .is_some_and(|entry| entry.source.generation == generation && entry.source.refused)
    }

    /// docs/spec/sync/auth/switch.yaml, Refused
    pub(crate) fn refused(&mut self, session: Option<(u32, u32)>, stage: &mut Stage<'_>) {
        let Some(provider) = session.and_then(|(provider, generation)| {
            self.providers
                .get(&provider)
                .is_some_and(|entry| entry.source.generation == generation)
                .then_some(provider)
        }) else {
            return;
        };
        if self
            .providers
            .get(&provider)
            .is_some_and(|entry| entry.state == State::Admitted)
        {
            self.report(provider, false, stage);
        }
    }

    /// Notices a move of the store to another partition, whoever made it, or, with `refresh`, a
    /// change of the identity the partition holds. A move is judged for every provider and runs
    /// every watch again.
    pub(crate) fn sync(
        &mut self,
        refresh: bool,
        stage: &mut Stage<'_>,
    ) -> Result<(), StorageError> {
        if !refresh && stage.store.identity().named(&stage.calls.standing().key) {
            return Ok(());
        }
        let mut read = Err(StorageError::Ended);
        stage
            .store
            .job(&mut |store| read = store.identity().read())?;
        let (key, identity) = read?;
        let moved = stage.calls.stood(Tenure {
            key: key.clone(),
            identity,
        });
        if moved {
            stage.outbox.effect(&CoreEffect::Moved { key });
            self.verify(stage);
            let rereads = stage.watches.reread(None, stage.outbox);
            stage.tally.reread(rereads);
        }
        Ok(())
    }

    /// Runs the providers whose identity is the signed-out one: the store moves to that partition
    /// once nothing exclusive holds it, and they are admitted there.
    pub(crate) fn progress(&mut self, stage: &mut Stage<'_>) -> Result<(), StorageError> {
        if stage.store.gate().held() {
            return Ok(());
        }
        if self.signing.is_empty() {
            return Ok(());
        }
        let signing: Vec<u32> = self.signing.iter().copied().collect();
        #[cfg(feature = "counters")]
        self.visit(signing.len() as u64);
        let mut written = Err(StorageError::Ended);
        stage
            .store
            .job(&mut |store| written = store.identity().write(&self.signed_out, None, None))?;
        written?;
        self.sync(true, stage)?;
        for provider in signing {
            if self
                .providers
                .get(&provider)
                .is_some_and(|entry| entry.state == State::SignedOut)
            {
                self.admit(provider, false, true, stage);
            }
        }
        Ok(())
    }

    /// The store moved: a provider whose own identity it holds is admitted, and one whose it left
    /// waits until the store returns to it or its next provider settles.
    fn verify(&mut self, stage: &mut Stage<'_>) {
        let key = stage.calls.standing().key.clone();
        let identity = stage.calls.identity();
        let authenticated = identity.is_some();
        let settled: Vec<(u32, bool)> = self
            .providers
            .iter()
            .filter(|(_, entry)| {
                !matches!(
                    entry.state,
                    State::Unset | State::Asked { .. } | State::SignedOut
                )
            })
            .map(|(provider, entry)| (*provider, entry.owns(&key, identity.as_ref())))
            .collect();
        for (provider, owned) in settled {
            if owned {
                self.admit(provider, authenticated, false, stage);
            } else if let Some(entry) = self.providers.get_mut(&provider)
                && entry.state == State::Admitted
            {
                entry.state = State::Awaited;
                gate(&mut self.claims, provider, Gate::Awaited, stage);
            }
        }
    }

    /// Runs the provider as the identity the store holds: its calls begin and its watches read
    /// again, and `onChange` reports, once, whether that is an identity (`authenticated`).
    fn admit(&mut self, provider: u32, authenticated: bool, reread: bool, stage: &mut Stage<'_>) {
        let Some(entry) = self.providers.get_mut(&provider) else {
            return;
        };
        let was = entry.state == State::Admitted;
        enter_state(&mut self.signing, provider, entry, State::Admitted);
        gate(&mut self.claims, provider, Gate::Admitted, stage);
        if reread && !was {
            let rereads = stage.watches.reread(Some(provider), stage.outbox);
            stage.tally.reread(rereads);
        }
        self.report(provider, authenticated, stage);
    }

    fn report(&mut self, provider: u32, authenticated: bool, stage: &mut Stage<'_>) {
        let Some(entry) = self.providers.get_mut(&provider) else {
            return;
        };
        if entry.source.named && entry.source.reported != Some(authenticated) {
            entry.source.reported = Some(authenticated);
            stage.outbox.effect(&CoreEffect::Identity {
                provider,
                authenticated,
            });
        }
    }
}

/// Moves `entry`, the provider `provider`, to `state`, keeping `signing` the providers that sign
/// out.
fn enter_state(signing: &mut BTreeSet<u32>, provider: u32, entry: &mut Provider, state: State) {
    if state == State::SignedOut {
        signing.insert(provider);
    } else if entry.state == State::SignedOut {
        signing.remove(&provider);
    }
    entry.state = state;
}

/// Gates the calls made as `provider`, and ranks its claim on the session by whether the store
/// now serves it.
fn gate(claims: &mut Claims, provider: u32, gate: Gate, stage: &mut Stage<'_>) {
    stage.calls.gate(provider, gate, stage.outbox);
    claims.serve(provider, gate == Gate::Admitted);
}
