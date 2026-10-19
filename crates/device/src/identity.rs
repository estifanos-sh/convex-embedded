//! Identity admission: which application identity each token provider runs calls and watches as,
//! and when it may (sans-IO §2.2, lane P4c). The host installs a provider (Convex's `setAuth`, or
//! `clearAuth` when it has no source) and answers the token reads the core asks for; the core
//! admits the identity the provider names, from the store or from the deployment's negotiation,
//! gates the provider's calls and watches on it, and reports `onChange` once per provider.

mod token;

use std::collections::BTreeMap;

use binding::CoreEffect;
use remote::{AcceptedIdentity, Operations};
use storage::{EmbeddedStore, StorageError};
use value::Value;

use crate::calls::{Calls, Gate, Standing};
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
    /// The provider's token is being read; `forced` once its first read answered no one.
    Reading {
        op: u32,
        forced: bool,
    },
    /// The provider names no one: the store is moved to the signed-out partition.
    Signing,
    /// The identity it names is the deployment's to accept.
    Waiting,
    /// No deployment can accept the identity it names.
    Offline,
    Admitted,
}

struct Provider {
    source: bool,
    hosted: bool,
    state: State,
    /// Who its last token named.
    subject: Option<Subject>,
    /// It names no one, or the deployment refused its token.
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
        if self.accepted.as_deref() == Some(key) {
            return true;
        }
        match identity {
            None => !self.source || self.refused,
            Some(identity) => {
                self.source
                    && self
                        .subject
                        .as_ref()
                        .is_some_and(|subject| subject.names(identity))
            }
        }
    }
}

pub(crate) struct Identity {
    providers: BTreeMap<u32, Provider>,
    /// The partition of the identity no one holds, which a provider that names no one moves the
    /// store to.
    signed_out: String,
}

impl Identity {
    pub(crate) const fn new(signed_out: String) -> Self {
        Self {
            providers: BTreeMap::new(),
            signed_out,
        }
    }

    /// The host installed `provider`, which replaces `replaces`. What waited on the old one waits
    /// on the new; a `clearAuth` reports the old one signed out.
    pub(crate) fn install(
        &mut self,
        provider: u32,
        source: bool,
        replaces: Option<u32>,
        hosted: bool,
        stage: &mut Stage<'_>,
    ) {
        if provider == 0 || self.providers.contains_key(&provider) {
            return;
        }
        if let Some(old) = replaces {
            if let Some(gone) = self.providers.remove(&old) {
                if !source && gone.source && gone.reported != Some(false) {
                    stage.outbox.effect(&CoreEffect::Identity {
                        provider: old,
                        authenticated: false,
                    });
                }
            }
            stage.calls.replace(old, provider);
        }
        let begun = if source {
            Self::ask(provider, false, stage)
                .map_or(State::Waiting, |op| State::Reading { op, forced: false })
        } else {
            State::Signing
        };
        self.providers.insert(
            provider,
            Provider {
                source,
                hosted,
                state: begun,
                subject: None,
                refused: false,
                accepted: None,
                reported: None,
            },
        );
        stage.calls.gate(provider, Gate::Waiting, stage.outbox);
    }

    /// The host dropped `provider`: what waited on it is left, and nothing of it is kept.
    pub(crate) fn retire(&mut self, provider: u32, calls: &mut Calls, outbox: &mut Outbox) {
        if self.providers.remove(&provider).is_some() {
            calls.forget(provider, outbox);
        }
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
        let State::Reading {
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
                    .map_or(State::Waiting, |op| State::Reading { op, forced: true });
            }
            Ok(None) => {
                entry.refused = true;
                entry.state = State::Signing;
            }
            Ok(Some(token)) => {
                entry.subject = Subject::of(&token);
                self.judge(provider, stage);
            }
            Err(_) => {
                entry.subject = None;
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
                    .subject
                    .as_ref()
                    .is_some_and(|subject| subject.names(identity))
            });
        if named {
            self.admit(provider, true, true, stage);
        } else if entry.hosted {
            entry.state = State::Waiting;
        } else {
            entry.state = State::Offline;
            stage.calls.gate(provider, Gate::Offline, stage.outbox);
        }
    }

    /// The deployment accepted `accepted` for the session `session` authenticates with. A session
    /// that names no one while its provider has a source is the deployment refusing that token.
    pub(crate) fn negotiated(
        &mut self,
        session: Option<u32>,
        accepted: &AcceptedIdentity,
        stage: &mut Stage<'_>,
    ) -> Result<(), StorageError> {
        let provider = session.filter(|provider| self.providers.contains_key(provider));
        if let Some(entry) = provider.and_then(|provider| self.providers.get_mut(&provider)) {
            if accepted.identity.is_none() && entry.source {
                entry.refused = true;
            }
            entry.accepted = Some(accepted.identity_key.clone());
        }
        self.sync(true, stage)?;
        if let Some(provider) = provider {
            if self
                .providers
                .get(&provider)
                .is_some_and(|entry| entry.state != State::Admitted)
            {
                self.admit(provider, accepted.identity.is_some(), true, stage);
            }
        }
        Ok(())
    }

    /// Notices a move of the store to another partition, whoever made it, or, with `refresh`, a
    /// change of the identity the partition holds. A move is judged for every provider and runs
    /// every watch again.
    pub(crate) fn sync(
        &mut self,
        refresh: bool,
        stage: &mut Stage<'_>,
    ) -> Result<(), StorageError> {
        if !refresh && stage.store.identity().key() == stage.calls.standing().key {
            return Ok(());
        }
        let mut read = Err(StorageError::Ended);
        stage
            .store
            .job(&mut |store| read = store.identity().read())?;
        let (key, identity) = read?;
        let moved = stage.calls.stood(Standing {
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
        if stage.calls.exclusive_busy() || stage.store.gate().held() {
            return Ok(());
        }
        let signing: Vec<u32> = self
            .providers
            .iter()
            .filter(|(_, entry)| entry.state == State::Signing)
            .map(|(provider, _)| *provider)
            .collect();
        if signing.is_empty() {
            return Ok(());
        }
        let mut written = Err(StorageError::Ended);
        stage
            .store
            .job(&mut |store| written = store.identity().write(&self.signed_out, None))?;
        written?;
        self.sync(true, stage)?;
        for provider in signing {
            if self
                .providers
                .get(&provider)
                .is_some_and(|entry| entry.state == State::Signing)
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
            .filter(|(_, entry)| !matches!(entry.state, State::Reading { .. } | State::Signing))
            .map(|(provider, entry)| (*provider, entry.owns(&key, identity.as_ref())))
            .collect();
        for (provider, owned) in settled {
            if owned {
                self.admit(provider, authenticated, false, stage);
            } else if let Some(entry) = self.providers.get_mut(&provider) {
                if entry.state == State::Admitted {
                    entry.state = State::Waiting;
                    stage.calls.gate(provider, Gate::Waiting, stage.outbox);
                }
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
        entry.state = State::Admitted;
        let report = entry.source && entry.reported != Some(authenticated);
        if report {
            entry.reported = Some(authenticated);
        }
        stage.calls.gate(provider, Gate::Admitted, stage.outbox);
        if reread && !was {
            let rereads = stage.watches.reread(Some(provider), stage.outbox);
            stage.tally.reread(rereads);
        }
        if report {
            stage.outbox.effect(&CoreEffect::Identity {
                provider,
                authenticated,
            });
        }
    }
}
