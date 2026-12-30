//! docs/spec/runtime/kernel.yaml, Admitted

mod token;

use std::collections::{BTreeMap, BTreeSet};

use binding::{CoreEffect, Reported, Sourced};
use remote::{AcceptedIdentity, Claims, Operations};
use storage::{EmbeddedStore, StorageError};
use value::Value;

use crate::calls::{Calls, Gate, Tenure};
use crate::outbox::Outbox;
use crate::reads::Tally;
use crate::sealer::Sealer;
use crate::watches::Watches;

pub(crate) use self::token::Subject;

/// docs/spec/patterns.yaml, Subject
pub(crate) enum Heard<'a> {
    Replaced,
    Unread,
    Named(Option<&'a Subject>),
}

/// docs/spec/runtime/kernel.yaml, Admitted
pub(crate) struct Stage<'a> {
    pub(crate) store: &'a EmbeddedStore,
    pub(crate) broken: &'a mut crate::broken::Broken,
    pub(crate) operations: &'a mut Operations,
    pub(crate) calls: &'a mut Calls,
    pub(crate) outbox: &'a mut Outbox,
    pub(crate) sealer: &'a mut Sealer,
    pub(crate) watches: &'a mut Watches,
    pub(crate) tally: &'a Tally,
}

impl Stage<'_> {
    fn gate(&mut self, provider: u32, views: bool) {
        self.watches.gate(
            provider,
            views,
            (&mut *self.outbox, &mut *self.broken, &mut *self.sealer),
        );
    }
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
    named: Named,
    /// docs/spec/runtime/kernel.yaml, Admitted
    accepted: Option<String>,
    /// docs/spec/runtime/kernel.yaml, Admitted
    opened: Option<String>,
}

/// docs/spec/runtime/kernel.yaml, Admitted; docs/spec/sync/auth/switch.yaml, Refused
#[derive(Default)]
enum Named {
    #[default]
    Unnamed,
    Named {
        /// docs/spec/runtime/kernel.yaml, Gated
        read: Read,
        refused: bool,
        /// docs/spec/runtime/kernel.yaml, Admitted
        reported: Option<bool>,
        /// docs/spec/runtime/kernel.yaml, Admitted; docs/spec/sync/status.yaml, Paused
        waits: bool,
    },
}

/// docs/spec/runtime/kernel.yaml, Gated
#[derive(Clone, Default)]
enum Read {
    #[default]
    Unread,
    Failed,
    Named(Option<Subject>),
    /// docs/spec/sync/auth/switch.yaml, Refused
    Given(storage::Maker),
}

impl Named {
    const fn subject(&self) -> Option<&Subject> {
        match self {
            Self::Named {
                read: Read::Named(Some(subject)),
                ..
            } => Some(subject),
            _ => None,
        }
    }

    const fn read(&mut self) -> Option<&mut Read> {
        match self {
            Self::Named { read, .. } => Some(read),
            Self::Unnamed => None,
        }
    }

    const fn refused(&self) -> bool {
        matches!(self, Self::Named { refused: true, .. })
    }

    fn refuse(&mut self) {
        if let Self::Named { refused, .. } = self {
            *refused = true;
        }
    }
}

impl Provider {
    /// docs/spec/runtime/kernel.yaml, Admitted
    fn owns(&self, key: &str, identity: Option<&Value>) -> bool {
        if self.source.accepted.as_deref() == Some(key) {
            return true;
        }
        match identity {
            None => match &self.source.named {
                Named::Unnamed => true,
                Named::Named { refused, .. } => *refused,
            },
            Some(identity) => self
                .source
                .named
                .subject()
                .is_some_and(|subject| subject.names(identity)),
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
    /// docs/spec/runtime/kernel.yaml, Gated
    resumed: BTreeMap<u32, (u32, Read, bool, Option<String>)>,
    /// docs/spec/runtime/kernel.yaml, Admitted; docs/spec/storage/end.md, Failed
    unadmitted: Vec<Unadmitted>,
    /// docs/spec/runtime/kernel.yaml, Admitted
    next: u32,
    claims: Claims,
    /// docs/spec/runtime/kernel.yaml, Admitted
    signed_out: String,
    reports: Reports,
    #[cfg(feature = "counters")]
    visits: u64,
}

/// docs/spec/sync/status.yaml, Paused; docs/spec/runtime/kernel.yaml, Admitted
#[derive(Default)]
struct Reports {
    moved: BTreeSet<u32>,
    admitted: BTreeSet<u32>,
    judged: Option<(String, Option<Value>)>,
}

impl Identity {
    pub(crate) fn new(signed_out: String) -> Self {
        Self {
            providers: BTreeMap::new(),
            resumed: BTreeMap::new(),
            unadmitted: Vec::new(),
            next: 0,
            claims: Claims::default(),
            signed_out,
            reports: Reports::default(),
            #[cfg(feature = "counters")]
            visits: 0,
        }
    }

    /// docs/spec/mutations/revisions.yaml, Called
    pub(crate) fn signed_out(&self) -> &str {
        &self.signed_out
    }

    /// docs/spec/runtime/kernel.yaml, Admitted, Gated
    pub(crate) fn follow(&mut self, ended: &Self) {
        self.next = ended.next;
        self.resumed = ended
            .providers
            .iter()
            .filter_map(|(provider, entry)| match &entry.source.named {
                Named::Named {
                    read,
                    refused,
                    reported,
                    ..
                } => {
                    let given = *refused
                        && matches!(entry.state, State::SignedOut | State::Admitted)
                        && *reported != Some(true);
                    let opened = entry.source.opened.clone();
                    Some((
                        *provider,
                        (entry.source.generation, read.clone(), given, opened),
                    ))
                }
                Named::Unnamed => None,
            })
            .collect();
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
        self.reports.moved.insert(provider);
        self.claims.arrive(provider, hosted);
        self.gate(provider, Gate::Admitted, stage);
    }

    /// docs/spec/runtime/kernel.yaml, Admitted
    pub(crate) fn set(
        &mut self,
        provider: u32,
        sourced: Sourced,
        fresh: bool,
        generation: Option<u32>,
        stage: &mut Stage<'_>,
    ) -> Option<u32> {
        let source = sourced != Sourced::None;
        let entry = self.providers.get_mut(&provider)?;
        self.reports.moved.insert(provider);
        let generation = generation.unwrap_or_else(|| entry.source.generation.wrapping_add(1));
        let (read, refused, opened) = self
            .resumed
            .remove(&provider)
            .filter(|(held, ..)| *held == generation)
            .map_or((Read::Unread, false, None), |(_, read, refused, opened)| {
                (read, refused, opened)
            });
        entry.source = Source {
            generation,
            named: if source {
                Named::Named {
                    read,
                    refused,
                    reported: None,
                    waits: false,
                }
            } else {
                Named::Unnamed
            },
            opened: (sourced == Sourced::Opening)
                .then(|| opened.unwrap_or_else(|| stage.calls.standing().key.clone())),
            ..Source::default()
        };
        // docs/spec/sync/status.yaml, Paused
        if source && !refused {
            stage.outbox.effect(&CoreEffect::Identity {
                provider,
                reported: Reported::Account { waits: false },
            });
        }
        let next = if source && !refused {
            Self::ask(provider, false, stage)
                .map_or(State::Awaited, |op| State::Asked { op, forced: false })
        } else {
            State::SignedOut
        };
        entry.state = next;
        let generation = entry.source.generation;
        self.claims.set(provider, fresh);
        self.gate(provider, Gate::Awaited, stage);
        stage.calls.end_unread(
            (provider, source),
            (stage.store, &mut *stage.broken),
            stage.outbox,
        );
        if !source {
            stage.calls.named(
                (provider, generation),
                None,
                &self.named(),
                (stage.store, &mut *stage.broken),
                stage.outbox,
            );
        }
        let rereads = stage.watches.reread(Some(provider));
        stage.tally.reread(rereads);
        Some(generation)
    }

    /// docs/spec/runtime/kernel.yaml, Admitted
    fn gate(&mut self, provider: u32, gate: Gate, stage: &mut Stage<'_>) {
        stage.calls.gate(
            provider,
            gate,
            (stage.store, &mut *stage.broken),
            stage.outbox,
        );
        let views = gate == Gate::Admitted || self.guesses(provider, stage.calls);
        stage.gate(provider, views);
        self.claims.serve(provider, gate == Gate::Admitted);
    }

    /// docs/spec/runtime/kernel.yaml, Admitted
    fn guesses(&self, provider: u32, calls: &Calls) -> bool {
        self.providers
            .get(&provider)
            .is_some_and(|entry| entry.source.opened.as_ref() == Some(&calls.standing().key))
            && matches!(
                self.account(provider, calls.identity().as_ref()),
                Some(crate::calls::Account::Guessed { .. })
            )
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
            self.reports.moved.insert(provider);
            calls.forget(provider, &self.named(), store, outbox);
        }
        self.claims.leave(provider)
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    pub(crate) fn named(&self) -> Vec<(u32, Subject)> {
        self.providers
            .iter()
            .filter_map(|(provider, entry)| {
                Some((*provider, entry.source.named.subject()?.clone()))
            })
            .collect()
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    pub(crate) fn account(
        &self,
        provider: u32,
        held: Option<&Value>,
    ) -> Option<crate::calls::Account> {
        let entry = self
            .providers
            .get(&provider)
            .filter(|entry| entry.state != State::Unset)?;
        let generation = entry.source.generation;
        let unread = crate::calls::Account::Unread {
            provider,
            generation,
        };
        Some(match &entry.source.named {
            Named::Named {
                read: Read::Named(Some(subject)),
                ..
            } => crate::calls::Account::Named(subject.clone()),
            Named::Named {
                read: Read::Failed, ..
            } if !matches!(entry.state, State::Asked { .. }) => held
                .and_then(Subject::decode)
                .map_or(unread, |subject| crate::calls::Account::Guessed {
                    provider,
                    generation,
                    subject,
                }),
            Named::Unnamed
            | Named::Named {
                read: Read::Named(None),
                ..
            } => crate::calls::Account::Nobody,
            Named::Named { .. } => unread,
        })
    }

    /// docs/spec/sync/auth/switch.yaml, Refused
    pub(crate) fn given(&self, provider: u32) -> Option<&storage::Maker> {
        match &self.providers.get(&provider)?.source.named {
            Named::Named {
                read: Read::Given(maker),
                ..
            } => Some(maker),
            _ => None,
        }
    }

    /// docs/spec/runtime/kernel.yaml, Admitted
    pub(crate) fn made_as(&self, provider: u32) -> u32 {
        match self.providers.get(&provider) {
            Some(entry) if entry.state == State::Unset => 0,
            _ => provider,
        }
    }

    #[cfg(feature = "counters")]
    fn visit(&mut self, count: u64) {
        self.visits += count;
    }

    /// docs/spec/runtime/kernel.yaml, Supervised
    pub(crate) fn moved(&mut self) -> bool {
        self.claims.moved()
    }

    /// docs/spec/patterns.yaml, Subject
    pub(crate) fn heard(&self, (provider, generation): (u32, u32)) -> Heard<'_> {
        let Some(entry) = self
            .providers
            .get(&provider)
            .filter(|entry| entry.source.generation == generation)
        else {
            return Heard::Replaced;
        };
        match &entry.source.named {
            Named::Named {
                read: Read::Unread | Read::Failed,
                ..
            } => Heard::Unread,
            // docs/spec/sync/auth/switch.yaml, Refused
            named => Heard::Named(named.subject()),
        }
    }

    /// docs/spec/runtime/kernel.yaml, Supervised
    pub(crate) fn holder(&mut self) -> Option<(u32, u32)> {
        let provider = self.claims.holder()?;
        self.providers
            .get(&provider)
            .map(|entry| (provider, entry.source.generation))
    }

    /// docs/spec/sync/auth/switch.yaml, Reconnect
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
        (result, deployed): (Result<Option<String>, String>, bool),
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
        self.reports.moved.insert(provider);
        match result {
            Ok(None) if !forced => {
                entry.state = Self::ask(provider, true, stage)
                    .map_or(State::Awaited, |op| State::Asked { op, forced: true });
            }
            Ok(None) => {
                if let Some(read) = entry.source.named.read() {
                    *read = Read::Named(None);
                }
                entry.source.named.refuse();
                entry.state = State::SignedOut;
                let generation = entry.source.generation;
                self.named_by((provider, generation), None, stage);
            }
            Ok(Some(token)) => {
                if let Some(read) = entry.source.named.read() {
                    *read = Read::Named(Subject::of(&token));
                }
                let subject = entry.source.named.subject().cloned();
                let generation = entry.source.generation;
                self.named_by((provider, generation), subject.as_ref(), stage);
                self.judge(provider, deployed, stage);
            }
            Err(_) => {
                if let Some(read @ Read::Unread) = entry.source.named.read() {
                    *read = Read::Failed;
                }
                self.judge(provider, deployed, stage);
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    pub(crate) fn linked(
        &mut self,
        (provider, generation): (u32, u32),
        (forced, token): (bool, Option<&str>),
        stage: &mut Stage<'_>,
    ) {
        if token.is_none() && !forced {
            return;
        }
        let Some(read) = self
            .providers
            .get_mut(&provider)
            .filter(|entry| entry.source.generation == generation)
            .and_then(|entry| entry.source.named.read())
        else {
            return;
        };
        let subject = token.and_then(Subject::of);
        let renamed = !matches!(read, Read::Named(before) if *before == subject);
        *read = Read::Named(subject.clone());
        self.reports.moved.insert(provider);
        self.named_by((provider, generation), subject.as_ref(), stage);
        if renamed {
            self.renamed(provider, stage);
        }
    }

    /// docs/spec/runtime/kernel.yaml, Admitted
    fn renamed(&mut self, provider: u32, stage: &mut Stage<'_>) {
        let key = stage.calls.standing().key.clone();
        let identity = stage.calls.identity();
        let Some(entry) = self.providers.get_mut(&provider) else {
            return;
        };
        entry.source.accepted = None;
        for unadmitted in &mut self.unadmitted {
            unadmitted.session = unadmitted.session.filter(|(of, _)| *of != provider);
        }
        if entry.state != State::Admitted {
            let views = self.guesses(provider, stage.calls);
            stage.gate(provider, views);
        } else if !entry.owns(&key, identity.as_ref()) {
            entry.state = State::Awaited;
            self.gate(provider, Gate::Awaited, stage);
        }
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    fn named_by(&self, source: (u32, u32), subject: Option<&Subject>, stage: &mut Stage<'_>) {
        stage.calls.named(
            source,
            subject,
            &self.named(),
            (stage.store, &mut *stage.broken),
            stage.outbox,
        );
    }

    /// docs/spec/runtime/kernel.yaml, Admitted; docs/spec/sync/replication.yaml, Unaccepted
    fn judge(&mut self, provider: u32, deployed: bool, stage: &mut Stage<'_>) {
        let Some(entry) = self.providers.get_mut(&provider) else {
            return;
        };
        self.reports.moved.insert(provider);
        let named = stage
            .calls
            .standing()
            .identity
            .as_ref()
            .is_some_and(|identity| {
                entry
                    .source
                    .named
                    .subject()
                    .is_some_and(|subject| subject.names(identity))
            });
        if named {
            self.admit(provider, true, true, stage);
        } else if entry.hosted && deployed {
            entry.state = State::Awaited;
            let views = self.guesses(provider, stage.calls);
            stage.gate(provider, views);
        } else {
            entry.state = State::Offline;
            self.gate(provider, Gate::Offline, stage);
            let rereads = stage.watches.reread(Some(provider));
            stage.tally.reread(rereads);
        }
    }

    /// docs/spec/runtime/kernel.yaml, Admitted, Gated
    pub(crate) fn rejudge(&mut self, deployed: bool, stage: &mut Stage<'_>) {
        let (from, to, judged) = if deployed {
            (State::Offline, State::Awaited, Gate::Awaited)
        } else {
            (State::Awaited, State::Offline, Gate::Offline)
        };
        let moving: Vec<u32> = self
            .providers
            .iter()
            .filter(|(_, entry)| entry.hosted && entry.state == from)
            .map(|(provider, _)| *provider)
            .collect();
        for provider in moving {
            if let Some(entry) = self.providers.get_mut(&provider) {
                entry.state = to;
            }
            self.reports.moved.insert(provider);
            self.gate(provider, judged, stage);
            let rereads = stage.watches.reread(Some(provider));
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
        if let Some((provider, entry)) = session.and_then(|(provider, _)| {
            self.providers
                .get_mut(&provider)
                .map(|entry| (provider, entry))
        }) {
            self.reports.moved.insert(provider);
            if accepted.identity.is_none() {
                entry.source.named.refuse();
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
        self.providers.get(&provider).is_some_and(|entry| {
            entry.source.generation == generation && entry.source.named.refused()
        })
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
        let held = stage.calls.identity();
        let Some(entry) = self.providers.get_mut(&provider) else {
            return;
        };
        self.reports.moved.insert(provider);
        entry.source.accepted = None;
        let admitted = entry.state == State::Admitted;
        let given = entry.source.named.subject().cloned();
        let own = given
            .as_ref()
            .is_some_and(|subject| held.as_ref().is_some_and(|held| subject.names(held)));
        if let Some(account) = given.as_ref().map(Subject::record)
            && let Some(read) = entry.source.named.read()
        {
            // docs/spec/mutations/revisions.yaml, Called
            *read = Read::Given(match stage.calls.held().get(&account) {
                Some(partition) => storage::Maker::Held(partition.clone()),
                None => storage::Maker::Unheld {
                    account,
                    signed_out: self.signed_out.clone(),
                },
            });
        }
        stage.calls.given_up(
            provider,
            given.as_ref(),
            (stage.store, &mut *stage.broken),
            stage.outbox,
        );
        // docs/spec/runtime/kernel.yaml, Admitted
        if own {
            entry.source.named.refuse();
            entry.state = State::SignedOut;
            self.gate(provider, Gate::Awaited, stage);
        }
        if admitted {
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
        if !refresh && stage.store.identity().named(&stage.calls.standing().key) {
            return Ok(());
        }
        // docs/spec/storage/lifecycle.yaml, Stepped
        let (key, identity) = step.identity().read()?;
        // docs/spec/storage/outbox.md, Refused
        let standing = stage.calls.standing();
        if standing.key == key && standing.identity != identity {
            let filed: Vec<(String, String)> =
                (step.lifecycle().outbox().file_refused()?.into_iter())
                    .map(|row| (row.table, row.document_id))
                    .collect();
            stage.watches.placed(&filed);
        }
        if standing.key != key {
            stage
                .watches
                .cleared((&mut *stage.outbox, &mut *stage.broken, &mut *stage.sealer));
        }
        let moved = stage.calls.stood(
            Tenure {
                key: key.clone(),
                identity,
            },
            (stage.store, &mut *stage.broken),
            stage.outbox,
        );
        if moved {
            stage.outbox.effect(&CoreEffect::Moved { key });
            self.verify(stage);
            let rereads = stage.watches.reread(None);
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
        if stage.store.lifecycle().gated() {
            return Ok(());
        }
        let signing: Vec<u32> = self
            .providers
            .iter()
            .filter(|(_, entry)| entry.state == State::SignedOut)
            .map(|(provider, _)| *provider)
            .collect();
        if signing.is_empty() {
            return Ok(());
        }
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
                self.reports.moved.insert(provider);
                self.gate(provider, Gate::Awaited, stage);
            } else {
                let views = self.guesses(provider, stage.calls);
                stage.gate(provider, views);
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Admitted
    fn admit(&mut self, provider: u32, authenticated: bool, reread: bool, stage: &mut Stage<'_>) {
        let Some(entry) = self.providers.get_mut(&provider) else {
            return;
        };
        if !authenticated {
            stage.calls.end_unread(
                (provider, false),
                (stage.store, &mut *stage.broken),
                stage.outbox,
            );
        }
        let was = entry.state == State::Admitted;
        entry.state = State::Admitted;
        self.reports.moved.insert(provider);
        self.gate(provider, Gate::Admitted, stage);
        if reread && !was {
            let rereads = stage.watches.reread(Some(provider));
            stage.tally.reread(rereads);
        }
        self.report(provider, authenticated, stage);
    }

    fn report(&mut self, provider: u32, authenticated: bool, stage: &mut Stage<'_>) {
        let Some(entry) = self.providers.get_mut(&provider) else {
            return;
        };
        if let Named::Named { reported, .. } = &mut entry.source.named
            && *reported != Some(authenticated)
        {
            *reported = Some(authenticated);
            stage.outbox.effect(&CoreEffect::Identity {
                provider,
                reported: Reported::Signed { authenticated },
            });
        }
    }

    /// docs/spec/runtime/kernel.yaml, Admitted; docs/spec/sync/status.yaml, Paused
    pub(crate) fn waits(&mut self, stage: &mut Stage<'_>) -> bool {
        let standing = (stage.calls.standing().key.clone(), stage.calls.identity());
        let moved = std::mem::take(&mut self.reports.moved);
        let read = !moved.is_empty();
        let was = !self.reports.admitted.is_empty();
        for provider in &moved {
            if self
                .providers
                .get(provider)
                .is_some_and(|entry| entry.state == State::Admitted)
            {
                self.reports.admitted.insert(*provider);
            } else {
                self.reports.admitted.remove(provider);
            }
        }
        let held = !self.reports.admitted.is_empty();
        let every = held != was || self.reports.judged.as_ref() != Some(&standing);
        #[cfg(feature = "counters")]
        let examined = moved.len();
        let revisit = if every {
            self.providers.keys().copied().collect()
        } else {
            moved
        };
        #[cfg(feature = "counters")]
        self.visit(u64::try_from(examined + revisit.len()).unwrap_or(u64::MAX));
        let (key, identity) = self.reports.judged.insert(standing);
        for provider in revisit {
            let Some(entry) = self.providers.get_mut(&provider) else {
                continue;
            };
            let account =
                held && entry.state == State::Awaited && !entry.owns(key, identity.as_ref());
            let Named::Named { waits, .. } = &mut entry.source.named else {
                continue;
            };
            if *waits == account {
                continue;
            }
            *waits = account;
            stage.outbox.effect(&CoreEffect::Identity {
                provider,
                reported: Reported::Account { waits: account },
            });
        }
        read
    }
}
