//! docs/spec/runtime/kernel.yaml, Admitted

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

/// docs/spec/runtime/kernel.yaml, Admitted
pub(crate) struct Stage<'a> {
    pub(crate) store: &'a EmbeddedStore,
    pub(crate) broken: &'a mut crate::broken::Broken,
    pub(crate) operations: &'a mut Operations,
    pub(crate) calls: &'a mut Calls,
    pub(crate) outbox: &'a mut Outbox,
    pub(crate) watches: &'a mut Watches,
    pub(crate) tally: &'a Tally,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    /// docs/spec/runtime/kernel.yaml, Admitted
    Unset,
    /// docs/spec/runtime/kernel.yaml, Admitted
    Asked {
        op: u32,
        forced: bool,
    },
    /// docs/spec/runtime/kernel.yaml, Admitted
    SignedOut,
    /// docs/spec/runtime/kernel.yaml, Admitted
    Awaited,
    /// docs/spec/runtime/kernel.yaml, Admitted
    Offline,
    /// docs/spec/sync/replication.yaml, Unaccepted
    Unaccepted,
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
    /// docs/spec/runtime/kernel.yaml, Admitted
    generation: u32,
    named: bool,
    /// docs/spec/runtime/kernel.yaml, Admitted
    subject: Option<Subject>,
    refused: bool,
    /// docs/spec/runtime/kernel.yaml, Admitted
    accepted: Option<String>,
    /// docs/spec/runtime/kernel.yaml, Admitted
    reported: Option<bool>,
}

impl Provider {
    /// docs/spec/runtime/kernel.yaml, Admitted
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

/// docs/spec/runtime/kernel.yaml, Admitted; docs/spec/storage/end.md, Failed
struct Unadmitted {
    session: Option<(u32, u32)>,
    authenticated: bool,
}

pub(crate) struct Identity {
    providers: BTreeMap<u32, Provider>,
    /// docs/spec/runtime/kernel.yaml, Admitted; docs/spec/storage/end.md, Failed
    unadmitted: Vec<Unadmitted>,
    /// docs/spec/runtime/kernel.yaml, Admitted
    next: u32,
    claims: Claims,
    /// docs/spec/runtime/kernel.yaml, Admitted
    signing: BTreeSet<u32>,
    /// docs/spec/runtime/kernel.yaml, Admitted
    signed_out: String,
    #[cfg(feature = "counters")]
    visits: u64,
}

impl Identity {
    pub(crate) fn new(signed_out: String) -> Self {
        Self {
            providers: BTreeMap::new(),
            unadmitted: Vec::new(),
            next: 0,
            claims: Claims::default(),
            signing: BTreeSet::new(),
            signed_out,
            #[cfg(feature = "counters")]
            visits: 0,
        }
    }

    /// docs/spec/runtime/kernel.yaml, Admitted
    pub(crate) const fn follow(&mut self, ended: &Self) {
        self.next = ended.next;
    }

    /// docs/spec/runtime/kernel.yaml, Admitted
    pub(crate) fn arrive(&mut self, hosted: bool, stage: &mut Stage<'_>) -> u32 {
        self.next = self.next.wrapping_add(1).max(1);
        let provider = self.next;
        self.enter(provider, hosted, stage);
        provider
    }

    /// docs/spec/runtime/kernel.yaml, Admitted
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

    /// docs/spec/runtime/kernel.yaml, Admitted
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

    /// docs/spec/runtime/kernel.yaml, Supervised; docs/spec/sync/auth/claims.yaml, Shown
    pub(crate) fn show(&mut self, provider: u32, visible: bool) -> Option<bool> {
        self.claims.show(provider, visible)
    }

    /// docs/spec/runtime/kernel.yaml, Admitted
    pub(crate) fn retire(
        &mut self,
        provider: u32,
        calls: &mut Calls,
        store: (&EmbeddedStore, &mut crate::broken::Broken),
        outbox: &mut Outbox,
    ) -> bool {
        if self.providers.remove(&provider).is_some() {
            calls.forget(provider, store, outbox);
        }
        self.signing.remove(&provider);
        self.claims.leave(provider)
    }

    /// docs/spec/runtime/kernel.yaml, Admitted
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

    /// docs/spec/runtime/kernel.yaml, Supervised
    pub(crate) fn moved(&mut self) -> bool {
        self.claims.moved()
    }

    /// docs/spec/runtime/kernel.yaml, Supervised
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

    /// docs/spec/runtime/kernel.yaml, Admitted
    pub(crate) fn token(
        &mut self,
        provider: u32,
        op: u32,
        result: Result<Option<String>, String>,
        mismatched: bool,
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
                self.judge(provider, mismatched, stage);
            }
            Err(_) => {
                entry.source.subject = None;
                self.judge(provider, mismatched, stage);
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Admitted
    fn judge(&mut self, provider: u32, mismatched: bool, stage: &mut Stage<'_>) {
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
        } else if entry.hosted && mismatched {
            self.unaccept(provider, stage);
        } else if entry.hosted {
            entry.state = State::Awaited;
        } else {
            entry.state = State::Offline;
            gate(&mut self.claims, provider, Gate::Offline, stage);
            let rereads = stage.watches.reread(Some(provider), stage.outbox);
            stage.tally.reread(rereads);
        }
    }

    /// docs/spec/sync/replication.yaml, Unaccepted
    pub(crate) fn mismatched(&mut self, stage: &mut Stage<'_>) {
        let awaited: Vec<u32> = self
            .providers
            .iter()
            .filter(|(_, entry)| entry.hosted && entry.state == State::Awaited)
            .map(|(provider, _)| *provider)
            .collect();
        for provider in awaited {
            self.unaccept(provider, stage);
        }
    }

    /// docs/spec/sync/replication.yaml, Unaccepted; docs/spec/sync/auth/admit.yaml, Reported
    fn unaccept(&mut self, provider: u32, stage: &mut Stage<'_>) {
        let Some(entry) = self.providers.get_mut(&provider) else {
            return;
        };
        entry.state = State::Unaccepted;
        let named = entry.source.subject.is_some();
        gate(&mut self.claims, provider, Gate::Offline, stage);
        let rereads = stage.watches.reread(Some(provider), stage.outbox);
        stage.tally.reread(rereads);
        self.report(provider, named, stage);
    }

    /// docs/spec/sync/replication.yaml, Unaccepted
    pub(crate) fn accepted(&mut self, stage: &mut Stage<'_>) {
        let unaccepted: Vec<u32> = self
            .providers
            .iter()
            .filter(|(_, entry)| entry.state == State::Unaccepted)
            .map(|(provider, _)| *provider)
            .collect();
        for provider in unaccepted {
            if let Some(entry) = self.providers.get_mut(&provider) {
                entry.state = State::Awaited;
            }
            gate(&mut self.claims, provider, Gate::Awaited, stage);
            let rereads = stage.watches.reread(Some(provider), stage.outbox);
            stage.tally.reread(rereads);
        }
    }

    /// docs/spec/runtime/kernel.yaml, Admitted; docs/spec/storage/end.md, Failed
    pub(crate) fn accept(&mut self, session: Option<(u32, u32)>, accepted: &AcceptedIdentity) {
        let session = session.filter(|(provider, generation)| {
            self.providers
                .get(provider)
                .is_some_and(|entry| entry.source.generation == *generation)
        });
        if let Some(entry) = session.and_then(|(provider, _)| self.providers.get_mut(&provider)) {
            if accepted.identity.is_none() && entry.source.named {
                entry.source.refused = true;
            }
            entry.source.accepted = Some(accepted.identity_key.clone());
        }
        self.unadmitted.push(Unadmitted {
            session,
            authenticated: accepted.identity.is_some(),
        });
    }

    /// docs/spec/runtime/kernel.yaml, Admitted; docs/spec/storage/end.md, Failed
    pub(crate) fn settle(
        &mut self,
        step: &storage::Step<'_>,
        stage: &mut Stage<'_>,
    ) -> Result<(), StorageError> {
        if self.unadmitted.is_empty() {
            return Ok(());
        }
        self.sync(true, step, stage)?;
        for Unadmitted {
            session,
            authenticated,
        } in std::mem::take(&mut self.unadmitted)
        {
            let Some((provider, generation)) = session else {
                continue;
            };
            if self.providers.get(&provider).is_some_and(|entry| {
                entry.source.generation == generation && entry.state != State::Admitted
            }) {
                self.admit(provider, authenticated, true, stage);
            }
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
            .is_some_and(|entry| matches!(entry.state, State::Admitted | State::Unaccepted))
        {
            self.report(provider, false, stage);
        }
    }

    /// docs/spec/runtime/kernel.yaml, Admitted
    pub(crate) fn sync(
        &mut self,
        refresh: bool,
        step: &storage::Step<'_>,
        stage: &mut Stage<'_>,
    ) -> Result<(), StorageError> {
        if !refresh && stage.store.standing().named(&stage.calls.standing().key) {
            return Ok(());
        }
        // docs/spec/storage/lifecycle.yaml, Stepped
        let (key, identity) = step.identity().read()?;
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

    /// docs/spec/runtime/kernel.yaml, Admitted
    pub(crate) fn progress(
        &mut self,
        step: &storage::Step<'_>,
        stage: &mut Stage<'_>,
    ) -> Result<(), StorageError> {
        if stage.store.gate().held() {
            return Ok(());
        }
        if self.signing.is_empty() {
            return Ok(());
        }
        let signing: Vec<u32> = self.signing.iter().copied().collect();
        #[cfg(feature = "counters")]
        self.visit(signing.len() as u64);
        // docs/spec/storage/lifecycle.yaml, Stepped
        step.identity().write(&self.signed_out, None, None)?;
        self.sync(true, step, stage)?;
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

    /// docs/spec/runtime/kernel.yaml, Admitted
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

    /// docs/spec/runtime/kernel.yaml, Admitted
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

/// docs/spec/runtime/kernel.yaml, Admitted
fn enter_state(signing: &mut BTreeSet<u32>, provider: u32, entry: &mut Provider, state: State) {
    if state == State::SignedOut {
        signing.insert(provider);
    } else if entry.state == State::SignedOut {
        signing.remove(&provider);
    }
    entry.state = state;
}

/// docs/spec/runtime/kernel.yaml, Admitted
fn gate(claims: &mut Claims, provider: u32, gate: Gate, stage: &mut Stage<'_>) {
    stage.calls.gate(
        provider,
        gate,
        (stage.store, &mut *stage.broken),
        stage.outbox,
    );
    claims.serve(provider, gate == Gate::Admitted);
}
