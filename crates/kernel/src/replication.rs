//! docs/spec/runtime/kernel.yaml, Supervised; docs/spec/patterns.yaml, Readable

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use binding::{CoreAnswer, CoreEffect, Failure, RemoteOptions, ReplicationPhase, Status, Upgrade};
use remote::push::RejectionCode;
use remote::{
    Behind, Halt, RemoteConfig, RemoteError, RemoteMutationOutcome, RemoteMutationSettlement,
    RemoteWork, Said, TickEvent,
};
use storage::Queued;
use value::Entropy;

use crate::calls::CallId;
use crate::client::{Caller, Client, ClientState, Negotiation, Owner, Read, Report, exited};
use crate::journal::Asker;
use crate::life::Life;
use crate::open::Open;
use crate::sealer::Seen;
use crate::tabs::Receipt;
use crate::turn::Turn;
use crate::{done, failed};

/// docs/spec/runtime/dispatch.yaml, Reach
#[derive(Clone, PartialEq, Default)]
pub(crate) enum Reach {
    #[default]
    Unreplicated,
    Reachable,
    /// docs/spec/mutations/online.yaml, Offline
    Redialed,
    /// docs/spec/mutations/online.yaml, Offline
    Lost,
    /// docs/spec/mutations/online.yaml, Offline
    Missed,
    Offline,
    Failed,
    /// docs/spec/sync/replication.yaml, Terminal
    Refused(Failure),
}

impl Reach {
    /// docs/spec/runtime/dispatch.yaml, Reach
    const fn online(&self) -> bool {
        matches!(self, Self::Reachable | Self::Redialed)
    }

    /// docs/spec/mutations/online.yaml, Offline
    const fn reaches(&self) -> bool {
        matches!(self, Self::Reachable | Self::Lost)
    }

    const fn replicates(&self) -> bool {
        !matches!(self, Self::Unreplicated)
    }
}

/// docs/spec/sync/upgrade.yaml, Held
#[derive(Default)]
enum Lane {
    #[default]
    Current,
    /// docs/spec/sync/replication.yaml, Mismatch
    Held { failure: Failure, behind: Behind },
}

/// docs/spec/runtime/kernel.yaml, Supervised; docs/spec/sync/status.yaml, States
#[derive(Default)]
enum Config {
    #[default]
    Unset,
    Set {
        options: RemoteOptions,
        /// docs/spec/sync/replication.yaml, Terminal
        terminal: Option<Failure>,
    },
    /// docs/spec/runtime/dispatch.yaml, Reach
    Stopped { terminal: Option<Failure> },
}

impl Config {
    const fn options(&self) -> Option<&RemoteOptions> {
        match self {
            Self::Set { options, .. } => Some(options),
            Self::Unset | Self::Stopped { .. } => None,
        }
    }

    /// docs/spec/sync/replication.yaml, Terminal
    const fn terminal(&self) -> Option<&Failure> {
        match self {
            Self::Set { terminal, .. } | Self::Stopped { terminal } => terminal.as_ref(),
            Self::Unset => None,
        }
    }

    /// docs/spec/mutations/online.yaml, Offline
    const fn answerable(&self) -> bool {
        matches!(
            self,
            Self::Set { terminal: None, .. } | Self::Stopped { terminal: None }
        )
    }

    /// docs/spec/sync/replication.yaml, Terminal
    fn end(&mut self, failure: Option<Failure>) {
        if let Self::Set { terminal, .. } | Self::Stopped { terminal } = self {
            *terminal = failure;
        }
    }

    /// docs/spec/sync/status.yaml, States; docs/spec/runtime/dispatch.yaml, Reach
    fn stop(&mut self) {
        if let Self::Set { terminal, .. } = self {
            *self = Self::Stopped {
                terminal: terminal.take(),
            };
        }
    }
}

#[derive(Default)]
pub(crate) struct Replication {
    config: Config,
    /// docs/spec/runtime/kernel.yaml, Listened
    schema: Option<String>,
    /// docs/spec/runtime/kernel.yaml, Supervised
    holder: Option<(u32, u32)>,
    attach: Attach,
    /// docs/spec/runtime/kernel.yaml, Supervised
    owed: bool,
    progress: bool,
    pending: Option<RemoteWork>,
    fault: Option<Fault>,
    wire: Lane,
    connections: u32,
    status: Option<Status>,
    /// docs/spec/sync/push.yaml, Queued; docs/spec/storage/lsm.yaml, Versioned
    queued: Option<(([u8; 16], u64), Queued)>,
    #[cfg(feature = "counters")]
    sessions: u64,
    /// docs/spec/runtime/dispatch.yaml, Reach
    reach: Reach,
    /// docs/spec/runtime/kernel.yaml, Supervised; docs/spec/sync/hosted.yaml, Logs
    pub(crate) authors: BTreeMap<String, u32>,
    /// docs/spec/runtime/kernel.yaml, Supervised
    pub(crate) authoring: BTreeMap<CallId, (String, u32)>,
    /// docs/spec/runtime/kernel.yaml, Admitted
    pub(crate) session_token: Option<String>,
    /// docs/spec/sync/keys.yaml, Resealed
    pub(crate) resealing: Option<(String, Option<Seen>)>,
    /// docs/spec/sync/keys.yaml, Told
    pub(crate) telling: Option<(String, Option<Seen>)>,
}

/// docs/spec/sync/status.yaml, States
/// docs/spec/sync/replication.yaml, Attach
#[derive(Default)]
enum Attach {
    #[default]
    Detached,
    Asked(Hold),
    /// docs/spec/sync/status.yaml, States
    Reopened,
    /// docs/spec/sync/status.yaml, States
    Reasked(Hold),
    Attached {
        hold: Hold,
        moves: Option<u32>,
    },
}

/// docs/spec/sync/replication.yaml, Thrown
#[derive(Default)]
struct Hold {
    failing: Option<Failure>,
    diagnostic: Diagnostic,
}

/// docs/spec/runtime/kernel.yaml, Supervised
#[derive(Default)]
enum Diagnostic {
    #[default]
    Unset,
    Held(Failure),
    /// docs/spec/storage/end.md, Failed
    Once(Failure),
}

/// docs/spec/sync/status.yaml, States
struct Fault {
    failure: Failure,
    count: u32,
}

impl Hold {
    fn diagnose(&mut self, pulled: bool, latest: Option<Failure>) -> bool {
        if pulled {
            self.diagnostic = Diagnostic::Held(latest.unwrap_or_else(diagnosed));
            return false;
        }
        let once = latest.is_some();
        self.diagnostic = latest.map_or(Diagnostic::Unset, Diagnostic::Once);
        once
    }

    /// docs/spec/storage/end.md, Failed
    fn reported(&mut self) {
        if matches!(self.diagnostic, Diagnostic::Once(_)) {
            self.diagnostic = Diagnostic::Unset;
        }
    }
}

impl Attach {
    const fn hold(&mut self) -> Option<&mut Hold> {
        match self {
            Self::Detached | Self::Reopened => None,
            Self::Asked(hold) | Self::Reasked(hold) | Self::Attached { hold, .. } => Some(hold),
        }
    }
}

impl Replication {
    /// docs/spec/queries/watches.yaml, Connected
    #[cfg(feature = "counters")]
    pub(crate) const fn online(&self) -> bool {
        self.reach.online()
    }

    /// docs/spec/runtime/kernel.yaml, Supervised
    pub(crate) const fn attached(&self) -> bool {
        matches!(self.attach, Attach::Attached { .. })
    }

    /// docs/spec/sync/peers.yaml, Carried
    pub(crate) const fn up(&self, connected: bool) -> bool {
        connected && self.attached() && !self.mismatched()
    }

    /// docs/spec/runtime/kernel.yaml, Supervised; docs/spec/sync/peers.yaml, Gated
    /// docs/spec/sync/upgrade.yaml, Dependency
    pub(crate) fn runtime(&self) -> Option<(&str, &str)> {
        (self.schema.as_deref()).map(|schema| (storage::CURRENT_LINK_CONTRACT_ID, schema))
    }

    /// docs/spec/runtime/kernel.yaml, Supervised
    pub(crate) fn owe(&mut self) {
        self.owed = true;
        self.progress = true;
        self.pending = None;
    }

    /// docs/spec/sync/replication.yaml, Unaccepted
    pub(crate) const fn mismatched(&self) -> bool {
        matches!(self.wire, Lane::Held { .. })
    }

    /// docs/spec/sync/upgrade.yaml, Behind
    const fn upgrade(&self) -> Upgrade {
        match self.wire {
            Lane::Current => Upgrade::Current,
            Lane::Held {
                behind: Behind::Device,
                ..
            } => Upgrade::Update,
            Lane::Held {
                behind: Behind::Deployment,
                ..
            } => Upgrade::Deploy,
            Lane::Held {
                behind: Behind::Neither,
                ..
            } => Upgrade::Rebuild,
        }
    }

    /// docs/spec/sync/status.yaml, Paused
    fn paused(&self) -> Option<remote::Paused> {
        self.pending.as_ref()?.paused
    }

    /// docs/spec/patterns.yaml, Readable; docs/spec/sync/status.yaml, Failed
    fn failed(&self, closed: bool) -> Option<Failure> {
        self.config.terminal().filter(|_| !closed).map(connection)
    }

    /// docs/spec/patterns.yaml, Readable; docs/spec/sync/replication.yaml, Terminal
    fn refused(&self) -> Option<&Failure> {
        self.config
            .terminal()
            .filter(|failure| failure.code.as_deref() != Some("EMBEDDED_INVARIANT"))
    }

    fn queued(&self) -> bool {
        self.pending.as_ref().is_none_or(|pending| {
            pending.inflight > 0
                || pending.mutations > 0
                || pending.scope > 0
                || pending.settlements > 0
                || pending.uploads > 0
        })
    }

    fn held(&self) -> Option<&Failure> {
        match &self.attach {
            Attach::Detached | Attach::Reopened => None,
            Attach::Asked(hold) | Attach::Reasked(hold) | Attach::Attached { hold, .. } => {
                match &hold.diagnostic {
                    Diagnostic::Held(failure) | Diagnostic::Once(failure) => Some(failure),
                    Diagnostic::Unset => hold.failing.as_ref(),
                }
            }
        }
    }

    /// docs/spec/sync/status.yaml, States
    const fn reopened(&self) -> bool {
        matches!(self.attach, Attach::Reopened | Attach::Reasked(_))
    }

    /// docs/spec/runtime/kernel.yaml, Reopened; docs/spec/sync/status.yaml, States, Facts;
    /// docs/spec/mutations/online.yaml, Offline
    pub(crate) fn follow(&mut self, ended: &mut Self) {
        self.config = std::mem::take(&mut ended.config);
        self.config.end(None);
        self.attach = Attach::Reopened;
        self.connections = ended.connections;
        self.schema.clone_from(&ended.schema);
    }

    fn fault(&self) -> Option<&Failure> {
        self.fault.as_ref().map(|fault| &fault.failure)
    }

    fn repeated(&self) -> bool {
        self.fault.as_ref().is_some_and(|fault| fault.count > 1)
    }

    fn fail(&mut self, failure: Failure) {
        let count = self
            .fault
            .as_ref()
            .map_or(1, |fault| fault.count.saturating_add(1));
        self.fault = Some(Fault { failure, count });
    }
}

impl Open {
    /// docs/spec/runtime/kernel.yaml, Supervised
    #[inline(never)]
    pub(crate) fn start(&mut self, turn: &mut Turn<'_>, call: Asker, options: RemoteOptions) {
        if !turn.life.is_open() {
            let refused = failed(&turn.life.refused().into());
            return self.answer(turn, call, refused);
        }
        let config = match RemoteConfig::try_from(options.clone()) {
            Ok(config) => config,
            Err(failure) => {
                return self.answer(turn, call, failed(&failure));
            }
        };
        if let Some(Err(failure)) = self
            .handlers
            .as_ref()
            .map(|handlers| handlers.skew(&options))
        {
            return self.answer(turn, call, failed(&failure));
        }
        if let Err(failure) = self.sealer.label(&options.label) {
            return self.answer(turn, call, failed(&failure));
        }
        self.slot.deploy(config.deployment_url.origin().to_owned());
        self.replication.config.end(None);
        self.replication.schema = Some(options.schema_hash.clone());
        self.hosted.stir();
        if self.replication.config.options() != Some(&options) {
            // docs/spec/sync/upgrade.yaml, Held
            if (self.replication.config.options()).is_none_or(|before| before.url != options.url) {
                self.replication.wire = Lane::Current;
            }
            self.replication.config = Config::Set {
                options,
                terminal: None,
            };
            self.rejudge(turn);
            self.restart();
        }
        self.answer(turn, call, CoreAnswer::Done);
    }

    /// docs/spec/sync/replication.yaml, Terminal
    pub(crate) fn network(&mut self, online: bool) {
        if online
            && !self.client.operations().online()
            && self.replication.config.terminal().is_some()
        {
            self.replication.config.end(None);
            self.hosted.stir();
        }
    }

    pub(crate) const fn options(&self) -> Option<&RemoteOptions> {
        self.replication.config.options()
    }

    /// docs/spec/runtime/kernel.yaml, Supervised
    pub(crate) const fn terminal(&self) -> Option<&Failure> {
        self.replication.config.terminal()
    }

    /// docs/spec/runtime/kernel.yaml, Supervised
    #[inline(never)]
    pub(crate) fn stop(&mut self, turn: &mut Turn<'_>, call: u32) {
        self.replication.config.stop();
        self.rejudge(turn);
        self.hosted.stir();
        // docs/spec/runtime/kernel.yaml, Loaded
        self.calls.landed();
        match &self.client {
            ClientState::Active(_) => self.stop_client(Caller::Host(CallId::Made(call))),
            ClientState::Idle(_) => {
                self.settle(turn, CallId::Made(call), done(Ok(())));
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Supervised
    pub(crate) fn idle(&mut self, turn: &mut Turn<'_>) {
        self.replication.config.stop();
        self.rejudge(turn);
        self.hosted.stir();
        // docs/spec/runtime/kernel.yaml, Loaded
        self.calls.landed();
        self.restart();
    }

    /// docs/spec/runtime/kernel.yaml, Admitted, Gated
    fn rejudge(&mut self, turn: &mut Turn<'_>) {
        let deployed = self.configured();
        self.judged(turn, |identity, stage| identity.rejudge(deployed, stage));
    }

    /// docs/spec/runtime/kernel.yaml, Supervised
    pub(crate) fn hold(&mut self, turn: &mut Turn<'_>) {
        if !self.identity.moved() {
            return;
        }
        let holder = self.identity.holder();
        let before = self.replication.holder;
        if holder == before {
            return;
        }
        self.replication.holder = holder;
        if holder.map(|(provider, _)| provider) != before.map(|(provider, _)| provider) {
            turn.out.effect(&CoreEffect::Holder {
                provider: holder.map(|(provider, _)| provider),
            });
        }
        match (holder, &mut self.client) {
            (Some(_), ClientState::Active(client)) if client.running() => {
                client.authenticate(holder);
            }
            (None, _) if before.is_some() => self.restart(),
            _ => {}
        }
    }

    /// docs/spec/runtime/kernel.yaml, Supervised
    pub(crate) fn restart(&mut self) {
        if matches!(&self.client, ClientState::Active(client) if client.running()) {
            self.stop_client(Caller::Nobody);
        }
    }

    /// docs/spec/sync/driver.yaml, Installed
    /// docs/spec/sync/replication.yaml, Identity
    fn wanted(&self, life: &Life) -> bool {
        self.replication.config.options().is_some()
            && life.is_open()
            && self.handlers.is_some()
            && self.replication.config.terminal().is_none()
            && (self.replication.holder.is_some() || self.calls.standing().identity.is_none())
    }

    /// docs/spec/runtime/kernel.yaml, Supervised
    pub(crate) fn pulling(&self) -> bool {
        self.replication.owed
            && !matches!(self.replication.attach, Attach::Detached | Attach::Reopened)
            && matches!(&self.client, ClientState::Active(client) if client.running())
    }

    /// docs/spec/mutations/online.yaml, Offline
    pub(crate) const fn answerable(&self) -> bool {
        self.replication.config.answerable()
    }

    /// docs/spec/runtime/kernel.yaml, Supervised
    pub(crate) const fn configured(&self) -> bool {
        self.replication.config.options().is_some()
    }

    /// docs/spec/runtime/kernel.yaml, Admitted
    pub(crate) const fn halted(&self) -> bool {
        matches!(self.replication.config, Config::Stopped { .. })
    }

    /// docs/spec/runtime/kernel.yaml, Supervised
    pub(crate) fn startable(&mut self, turn: &Turn<'_>) -> bool {
        let wanted = self.wanted(turn.life);
        match &mut self.client {
            ClientState::Idle(operations) => wanted && operations.startable(turn.now),
            ClientState::Active(_) => false,
        }
    }

    /// docs/spec/runtime/kernel.yaml, Supervised
    pub(crate) fn resumes(&self, life: &Life) -> Option<f64> {
        match &self.client {
            ClientState::Idle(operations) if self.wanted(life) => operations.resumes(),
            ClientState::Idle(_) | ClientState::Active(_) => None,
        }
    }

    /// docs/spec/runtime/kernel.yaml, Supervised; docs/spec/sync/auth/switch.yaml, Paused
    #[inline(never)]
    pub(crate) fn supervise(&mut self, turn: &mut Turn<'_>) {
        self.retire(turn);
        if self.startable(turn) {
            self.open_client(turn);
        }
        self.tell_barrier(turn);
        let moves = self.calls.moves();
        let replication = &mut self.replication;
        let ClientState::Active(client) = &mut self.client else {
            return;
        };
        if !client.running() || matches!(replication.attach, Attach::Detached | Attach::Reopened) {
            return;
        }
        if matches!(replication.attach, Attach::Attached { moves: Some(attached), .. } if attached != moves)
        {
            client.stop(Caller::Nobody);
            return;
        }
        if !replication.owed {
            return;
        }
        replication.owed = false;
        let progress = replication.progress && client.connected();
        if progress {
            replication.progress = false;
        }
        client.pull(progress);
    }

    /// docs/spec/runtime/kernel.yaml, Barred
    fn tell_barrier(&mut self, turn: &mut Turn<'_>) {
        let ClientState::Active(client) = &mut self.client else {
            return;
        };
        if self.hosted.barred() {
            client.bar(
                turn.now,
                self.hosted.barrier(),
                (
                    turn.store,
                    &mut *turn.out,
                    &mut self.watches,
                    &mut turn.budget.broken,
                    &mut self.sealer,
                ),
            );
        }
    }

    /// docs/spec/mutations/settlement.yaml, Started
    fn open_client(&mut self, turn: &mut Turn<'_>) {
        let Some(options) = self.replication.config.options().cloned() else {
            return;
        };
        let drawn = Entropy::new(turn.entropy.read());
        let mismatched = self.replication.mismatched();
        let ClientState::Idle(operations) = &mut self.client else {
            return;
        };
        let holder = self
            .replication
            .holder
            .filter(|&holder| !self.identity.refuses(holder));
        let opened = Client::open(
            options,
            holder,
            Arc::clone(&self.store),
            drawn,
            turn.now,
            operations,
            mismatched,
        );
        match opened {
            Ok(mut client) => {
                client.answers();
                self.client = ClientState::Active(client);
                self.sealer.unhanded();
                self.peers.rooms.unhanded();
                self.replication.attach = match self.replication.attach {
                    Attach::Reopened | Attach::Reasked(_) => Attach::Reasked(Hold::default()),
                    Attach::Detached | Attach::Asked(_) | Attach::Attached { .. } => {
                        Attach::Asked(Hold::default())
                    }
                };
                #[cfg(feature = "counters")]
                {
                    self.replication.sessions += 1;
                }
                if let ClientState::Active(client) = &mut self.client {
                    for command in self.watches.commands() {
                        client.command(command);
                    }
                }
                self.hosted.started();
            }
            Err(failure) => {
                operations.refused(turn.now, turn.entropy);
                self.replication.fail(failure);
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Supervised
    fn retire(&mut self, turn: &mut Turn<'_>) {
        if !matches!(&self.client, ClientState::Active(client) if client.ended() && !client.owed())
        {
            return;
        }
        if let ClientState::Active(client) = std::mem::take(&mut self.client) {
            self.client = ClientState::Idle(client.retire());
        }
        self.replication.attach = match self.replication.attach {
            Attach::Reopened | Attach::Reasked(_) => Attach::Reopened,
            Attach::Detached | Attach::Asked(_) | Attach::Attached { .. } => Attach::Detached,
        };
        self.down(turn);
    }

    /// docs/spec/runtime/kernel.yaml, Supervised; docs/spec/sync/hosted.yaml, Logs
    fn print(&mut self, turn: &mut Turn<'_>, logs: Vec<(Owner, remote::sync::Logged)>) {
        for (owner, logged) in logs {
            let providers: Vec<Option<u32>> = match owner {
                Owner::Provider(provider) => vec![provider],
                Owner::Record {
                    worker: Some(client),
                    ..
                } => self
                    .tabs
                    .scope
                    .provider(&client)
                    .map(Some)
                    .into_iter()
                    .collect(),
                Owner::Record {
                    mutation,
                    worker: None,
                } => self
                    .replication
                    .authors
                    .get(&mutation)
                    .map(|provider| Some(*provider))
                    .into_iter()
                    .collect(),
                Owner::Page(key) => self
                    .watches
                    .holders(&key)
                    .flat_map(|watch| turn.out.fan.clients(watch))
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .map(Some)
                    .collect(),
            };
            for provider in providers {
                let logged = logged.clone();
                turn.out
                    .effect(&binding::CoreEffect::Log { provider, logged });
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Return; docs/spec/storage/outbox.md, Hidden
    fn shared(&mut self, turn: &mut Turn<'_>, settlement: &RemoteMutationSettlement) {
        let rejected = matches!(settlement.outcome, RemoteMutationOutcome::Rejected(_));
        // docs/spec/storage/outbox.md, Hidden
        self.watches
            .replied(&settlement.mutation_id, (rejected, settlement.committed_at));
        if let Some(principal) = settlement.framed {
            self.peers.settled(
                turn.store,
                (principal, &settlement.mutation_id),
                (rejected, &settlement.rooms),
            );
        }
        let moved = self.peers.drive(
            turn.store,
            self.client.active().and_then(Client::paged),
            &mut turn.budget.broken,
        );
        self.rendered(turn, moved);
    }

    /// docs/spec/sync/peers.yaml, Switched
    fn changed(&mut self, turn: &mut Turn<'_>, row: &remote::ChangedRow) {
        self.hosted.mapped(&row.table, &row.id);
        self.sealer
            .changed(turn.store, &mut turn.budget.broken, row);
        if !row.fields.is_empty() {
            return;
        }
        let unseated = self.slot.unseats(turn.store);
        self.peers
            .landed(turn.store, (&row.table, &row.id), (true, unseated));
    }

    /// docs/spec/sync/peers.yaml, Switched
    fn unroomed(&mut self, turn: &mut Turn<'_>) {
        let moved = self.peers.drive(
            turn.store,
            self.client.active().and_then(Client::paged),
            &mut turn.budget.broken,
        );
        self.rendered(turn, moved);
    }

    /// docs/spec/sync/peers.yaml, Switched, Frame
    fn roomed(&mut self, turn: &Turn<'_>, row: &storage::RowKey, released: bool) {
        let unseated = self.slot.unseats(turn.store);
        self.peers.landed(
            turn.store,
            (&row.table, &row.document_id),
            (released, unseated),
        );
    }

    #[expect(clippy::too_many_lines, reason = "one report, one block a field")]
    pub(crate) fn reported(&mut self, turn: &mut Turn<'_>, report: Report) {
        let Report {
            tick,
            connections,
            identities,
            refused,
            exit,
            unsent,
            actions,
            logs,
            answers,
        } = report;
        self.hosted.returned(actions);
        self.hosted.unsent(unsent);
        self.print(turn, logs);
        for (mutation, client, answer) in answers {
            self.receipts(turn, Receipt::answer(client, mutation, answer));
        }
        self.replication.connections = self.replication.connections.saturating_add(connections);
        if let Some(tick) = tick {
            let before = self
                .replication
                .pending
                .as_ref()
                .map_or_default(|pending| pending.uploads);
            let uploads = tick.pending.as_ref().map(|pending| pending.uploads);
            // docs/spec/runtime/kernel.yaml, Supervised; docs/spec/queries.yaml, Created
            let began = before == 0 && uploads.is_some_and(|uploads| uploads > 0);
            let settled = uploads.is_some_and(|uploads| uploads < before);
            self.watches.remote(
                &tick,
                settled,
                (&mut *turn.out, &mut turn.budget.broken, &mut self.sealer),
            );
            for event in &tick.events {
                match event {
                    TickEvent::Row(row) => {
                        self.changed(turn, row);
                        self.calls.landed();
                    }
                    // docs/spec/sync/pages.yaml, Applied
                    TickEvent::Kept(row) | TickEvent::Landed(row) => self.roomed(turn, row, true),
                    TickEvent::Paged(row) => self.roomed(turn, row, false),
                    TickEvent::Settlement(settlement) => {
                        self.shared(turn, settlement);
                        self.sealer.settled(settlement.commit_seq);
                        self.replication.authors.remove(&settlement.mutation_id);
                        self.hosted.settled();
                        for (table, id, _) in &settlement.mapped {
                            self.hosted.mapped(table, id);
                        }
                        let at = self.watches.sequence();
                        turn.out.replayed(
                            (turn.store, &mut turn.budget.broken, &mut self.sealer),
                            &settlement.mutation_id,
                            refusal(settlement),
                            at,
                        );
                    }
                    _ => {}
                }
            }
            self.unroomed(turn);
            let replication = &mut self.replication;
            if tick.placed > 0 || tick.pending.is_some() {
                self.hosted.settled();
            }
            if tick.reconnected {
                replication.owed = true;
            }
            // docs/spec/patterns.yaml, Subject
            if tick.told {
                self.hosted.told();
            }
            if settled {
                self.hosted.uploaded();
            }
            if let Some(pending) = &tick.pending {
                if pending.uploads > 0 && (began || settled) {
                    replication.owe();
                }
                replication.pending = Some(pending.clone());
            }
            let latest = tick.events.iter().rev().find_map(|event| match event {
                TickEvent::Diagnostic(cause) => Some(Failure::coded(
                    cause.code.as_deref().unwrap_or("EMBEDDED_REPLICATION"),
                    cause.message.clone(),
                )),
                _ => None,
            });
            let pulled = tick.pull_diagnostics > 0;
            let hold = replication.attach.hold();
            // docs/spec/runtime/kernel.yaml, Supervised
            if hold.is_some_and(|hold| hold.diagnose(pulled, latest)) {
                self.report(turn, false);
            }
            self.ticked(turn, tick);
        }
        let before = self.calls.moves();
        for negotiation in identities {
            self.identified(turn, negotiation);
        }
        if refused.is_some() {
            self.signed_out(turn, refused);
        }
        self.entered(turn, before);
        if exit.is_some() {
            self.hosted.stir();
        }
        if let Some(Err(exit)) = exit {
            let failure = exited(&exit);
            match exit.ending {
                Halt::Reset => {
                    if let Err(failure) = self.reset_under(turn) {
                        self.end(turn, failure);
                    }
                }
                Halt::Transient => self.replication.fail(failure),
                Halt::Mismatch(said) => self.mismatch(failure, said),
                Halt::Terminal if self.replication.config.terminal().is_none() => {
                    self.end(turn, failure);
                }
                Halt::Terminal => {}
            }
        }
    }

    /// docs/spec/sync/replication.yaml, Thrown
    fn identified(&mut self, turn: &mut Turn<'_>, negotiation: Negotiation) {
        let Negotiation { provider, answer } = negotiation;
        let error = match answer {
            Read::Failed(failure) => {
                if let Some(hold) = self.replication.attach.hold() {
                    hold.failing = Some(failure);
                }
                return;
            }
            Read::Accepted(accepted) => {
                self.negotiated(turn, provider, std::slice::from_ref(&accepted));
                if matches!(
                    std::mem::take(&mut self.replication.wire),
                    Lane::Held { .. }
                ) {
                    self.hosted.stir();
                }
                let replication = &mut self.replication;
                let hold = match std::mem::take(&mut replication.attach) {
                    Attach::Detached => return,
                    Attach::Reopened => {
                        replication.attach = Attach::Reopened;
                        return;
                    }
                    Attach::Asked(hold) | Attach::Reasked(hold) => {
                        replication.fault = None;
                        replication.owe();
                        hold
                    }
                    Attach::Attached { hold, .. } => hold,
                };
                // docs/spec/runtime/kernel.yaml, Supervised
                replication.attach = Attach::Attached {
                    hold: Hold {
                        failing: None,
                        ..hold
                    },
                    moves: None,
                };
                return;
            }
            Read::Ended(error) => error,
        };
        if matches!(error, RemoteError::Exited(_) | RemoteError::Closed) {
            // docs/spec/runtime/kernel.yaml, Supervised
            return;
        }
        let ending = Halt::of(&error);
        let failure = Failure::from(error);
        if let Halt::Mismatch(said) = ending {
            self.mismatch(failure, said);
        } else if ending == Halt::Terminal {
            if self.replication.config.terminal().is_none() {
                self.end(turn, failure);
            }
        } else {
            if matches!(
                self.replication.attach,
                Attach::Asked(_) | Attach::Reasked(_)
            ) {
                self.replication.fail(failure);
            }
            self.restart();
        }
    }

    /// docs/spec/runtime/kernel.yaml, Supervised; docs/spec/sync/replication.yaml, Terminal
    fn end(&mut self, turn: &mut Turn<'_>, failure: Failure) {
        turn.out.effect(&CoreEffect::Terminal {
            failure: failure.clone(),
        });
        self.replication.config.end(Some(failure));
        self.hosted.refused();
        // docs/spec/runtime/kernel.yaml, Loaded
        self.calls.landed();
        self.restart();
    }

    /// docs/spec/sync/replication.yaml, Mismatch, Unaccepted
    fn mismatch(&mut self, failure: Failure, said: Said) {
        let behind = match (&self.replication.wire, said) {
            (_, Said::Envelope(behind)) => behind,
            (Lane::Held { behind, .. }, Said::Refusal) => *behind,
            (Lane::Current, Said::Refusal) => Behind::Neither,
        };
        if !matches!(&self.replication.wire, Lane::Held { failure: held, behind: was } if *held == failure && *was == behind)
        {
            self.replication.wire = Lane::Held { failure, behind };
            self.hosted.stir();
        }
    }

    /// docs/spec/runtime/kernel.yaml, Supervised
    pub(crate) fn settled_turn(&mut self, turn: &mut Turn<'_>) {
        let moves = self.calls.moves();
        if let Attach::Attached {
            moves: attached @ None,
            ..
        } = &mut self.replication.attach
        {
            *attached = Some(moves);
        }
        self.retire(turn);
        self.report(turn, true);
    }

    /// docs/spec/patterns.yaml, Readable
    fn unreached(&self, attached: bool) -> Option<Failure> {
        let ClientState::Active(client) = &self.client else {
            return None;
        };
        (!attached && !client.ended() && self.replication.fault.is_none() && client.drops() > 1)
            .then(|| {
                Failure::from(RemoteError::Transport(format!(
                    "the session is not connected: {}",
                    client.last_close_reason()
                )))
            })
    }

    /// docs/spec/mutations/online.yaml, Offline
    fn missed(&self) -> bool {
        let ClientState::Active(client) = &self.client else {
            return false;
        };
        !client.ended()
            && !client.connected()
            && (client.drops() > 0 || !client.operations().online())
    }

    /// docs/spec/mutations/online.yaml, Deployment
    pub(crate) const fn reaches(&self) -> bool {
        self.replication.reach.reaches()
    }

    /// docs/spec/runtime/dispatch.yaml, Reach, Scoped
    pub(crate) const fn replicates(&self) -> bool {
        self.replication.reach.replicates()
    }

    /// docs/spec/runtime/dispatch.yaml, Reach; docs/spec/mutations/online.yaml, Offline
    fn reach(&self, link: Reach) -> Reach {
        if !self.schedule.replicates() {
            return Reach::Unreplicated;
        }
        if let Some(refused) = self.replication.refused() {
            return Reach::Refused(refused.clone());
        }
        match (link, self.missed()) {
            (Reach::Reachable, true) => Reach::Redialed,
            (Reach::Lost, true) => Reach::Missed,
            (link, _) => link,
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Reach
    pub(crate) fn relinked(&mut self, life: &Life) {
        let (_, _, link) = self.ladder(life);
        self.relink(link);
    }

    /// docs/spec/runtime/dispatch.yaml, Reach; docs/spec/mutations/online.yaml, Deployment
    pub(crate) fn relink(&mut self, link: Reach) {
        let reached = self.reaches();
        let reach = self.reach(link);
        if reach.online() != self.replication.reach.online() {
            self.watches.online(reach.online());
        }
        self.replication.reach = reach;
        if reached != self.reaches() {
            self.calls.landed();
            self.hosted.settled();
            self.hosted.keyed();
        }
    }

    /// docs/spec/sync/status.yaml, States
    fn shut(&self, life: &Life) -> (bool, bool) {
        let options = self.replication.config.options().is_some();
        let reopen = options && !life.is_open() && life.reopening();
        (reopen, (!options || !life.is_open()) && !reopen)
    }

    /// docs/spec/sync/status.yaml, States; docs/spec/queries/watches.yaml, Connected
    pub(crate) fn ladder(&self, life: &Life) -> (ReplicationPhase, Option<Failure>, Reach) {
        let replication = &self.replication;
        let (connected, renewing, dropped) = match &self.client {
            ClientState::Active(client) if !client.ended() => {
                (client.connected(), client.renewing(), client.drops() > 0)
            }
            ClientState::Active(_) | ClientState::Idle(_) => (false, false, false),
        };
        let (reopen, closed) = self.shut(life);
        let attached = replication.attached();
        if matches!(replication.config, Config::Unset) {
            // docs/spec/runtime/dispatch.yaml, Reach
            (ReplicationPhase::Unopened, None, Reach::Reachable)
        } else if reopen {
            (ReplicationPhase::Offline, None, Reach::Offline)
        } else if closed {
            (ReplicationPhase::Closed, None, Reach::Failed)
        } else if let Some(ended) = replication.config.terminal() {
            (ReplicationPhase::Error, Some(ended.clone()), Reach::Failed)
        } else if replication.mismatched() {
            // docs/spec/sync/upgrade.yaml, Shown
            (ReplicationPhase::Offline, None, Reach::Failed)
        } else if !self.client.operations().online() {
            (ReplicationPhase::Offline, None, Reach::Offline)
        } else if let Some(held) = replication.held() {
            (ReplicationPhase::Error, Some(held.clone()), Reach::Failed)
        } else if attached && (connected || renewing) {
            // docs/spec/sync/driver.yaml, Dial
            (ReplicationPhase::Online, None, Reach::Reachable)
        } else if attached {
            (ReplicationPhase::Offline, None, Reach::Lost)
        } else if let Some(fault) = replication.fault().filter(|_| replication.repeated()) {
            (ReplicationPhase::Error, Some(fault.clone()), Reach::Failed)
        } else if let Some(unreached) = self.unreached(attached) {
            (ReplicationPhase::Error, Some(unreached), Reach::Lost)
        } else if replication.reopened() {
            // docs/spec/sync/status.yaml, States
            (ReplicationPhase::Offline, None, Reach::Lost)
        } else if dropped && !connected && !renewing {
            // docs/spec/runtime/dispatch.yaml, Reach
            (ReplicationPhase::Unopened, None, Reach::Lost)
        } else {
            (ReplicationPhase::Unopened, None, Reach::Reachable)
        }
    }

    /// docs/spec/runtime/kernel.yaml, Supervised; docs/spec/patterns.yaml, Readable;
    /// docs/spec/storage/end.md, Failed
    fn report(&mut self, turn: &mut Turn<'_>, reach: bool) {
        if matches!(self.replication.config, Config::Unset) {
            return;
        }
        let read = self.replication.queued;
        let queued =
            (turn.budget.broken).read(turn.store, &mut turn.budget.slots.counted, |step| {
                let version = step.writes().version()?;
                if let Some((at, queued)) = read
                    && version == at
                {
                    return Ok((version, queued));
                }
                Ok((version, step.writes().inflight()?))
            });
        if let Some((version, queued)) = queued {
            self.replication.queued = Some((version, queued));
            self.status(turn, queued, reach);
        }
    }

    /// docs/spec/runtime/kernel.yaml, Supervised
    fn status(&mut self, turn: &mut Turn<'_>, queued: Queued, reach: bool) {
        let replication = &self.replication;
        let (connected, (session, actions, oldest), live) = match &self.client {
            ClientState::Active(client) if !client.ended() => {
                (client.connected(), client.inflight(), true)
            }
            ClientState::Active(_) | ClientState::Idle(_) => (false, (0, 0, None), false),
        };
        // docs/spec/patterns.yaml, Readable
        let (mutations, held) = self.hosted.waiting();
        let inflight = queued
            .count
            .saturating_add(session)
            .saturating_add(mutations);
        let actions = actions.saturating_add(held);
        #[expect(
            clippy::cast_precision_loss,
            reason = "a wall time in milliseconds is exact in an f64 until the year 287396"
        )]
        let since = queued.since.map(|at| at as f64);
        let oldest = [oldest, since, self.hosted.oldest()]
            .into_iter()
            .flatten()
            .reduce(f64::min);
        let online = self.client.operations().online();
        let retries = self.client.operations().retries();
        let (reopen, closed) = self.shut(turn.life);
        let (phase, failure, link) = self.ladder(turn.life);
        let status = Status {
            phase,
            queued: replication.queued(),
            failure,
            is_web_socket_connected: connected,
            has_inflight_requests: inflight + actions > 0,
            time_of_oldest_inflight_request: oldest,
            has_ever_connected: replication.connections > 0,
            connection_count: replication.connections,
            // docs/spec/patterns.yaml, Readable
            connection_retries: retries.max(u32::from(!online)),
            inflight_mutations: u32::try_from(inflight).unwrap_or(u32::MAX),
            inflight_actions: u32::try_from(actions).unwrap_or(u32::MAX),
            upgrade: if closed {
                Upgrade::Current
            } else {
                replication.upgrade()
            },
            ended: replication.failed(closed),
            paused: replication.paused().filter(|_| live && !closed && !reopen),
        };
        if replication.status.as_ref() != Some(&status) {
            self.moved(turn, status);
        }
        if let Some(hold) = self.replication.attach.hold() {
            hold.reported();
        }
        if reach {
            self.relink(link);
        }
    }

    /// docs/spec/fields/sealed.yaml, Quoted
    fn unquoted(&self, settlement: &mut RemoteMutationSettlement) {
        let handlers = self.handlers.as_ref();
        if let Some(cause) = &mut settlement.cause
            && handlers.is_none_or(|handlers| handlers.declares(&settlement.function))
        {
            let code = settlement.outcome.code().unwrap_or("EMBEDDED_REJECTED");
            *cause = remote::RemoteMutationCause {
                code: Some(code.to_owned()),
                message: code.to_owned(),
            };
        }
    }

    /// docs/spec/sync/status.yaml, Emitted
    fn ticked(&mut self, turn: &mut Turn<'_>, mut tick: remote::RemoteTick) {
        for event in &mut tick.events {
            if let TickEvent::Settlement(settlement) = event {
                self.unquoted(settlement);
            }
        }
        let reconnected = tick.reconnected;
        let hosted = std::mem::take(&mut tick.hosted);
        let tick: binding::Tick = tick.into();
        if let Some(mut trace) = turn.out.traced() {
            trace.tick(&tick, reconnected, &hosted);
        }
        turn.out.effect(&CoreEffect::Tick { tick });
    }

    fn moved(&mut self, turn: &mut Turn<'_>, status: Status) {
        if let Some(mut trace) = turn.out.traced() {
            trace.status(&status);
        }
        turn.out.effect(&CoreEffect::Status {
            status: status.clone(),
        });
        self.replication.status = Some(status);
    }
}

/// docs/spec/patterns.yaml, Readable; docs/spec/sync/replication.yaml, Terminal
#[cold]
#[optimize(size)]
#[inline(never)]
fn connection(failure: &Failure) -> Failure {
    const NARROWER: [&str; 7] = [
        "EMBEDDED_COMMIT_INDETERMINATE",
        "EMBEDDED_STORE_ENDED",
        "EMBEDDED_STORE_INCOMPATIBLE",
        "EMBEDDED_DESYNC",
        "EMBEDDED_PROTOCOL_MISMATCH",
        "EMBEDDED_STORAGE",
        "EMBEDDED_INVARIANT",
    ];
    let code = failure
        .code
        .as_deref()
        .filter(|code| NARROWER.contains(code))
        .unwrap_or("EMBEDDED_REPLICATION");
    Failure::coded(code, failure.message.clone())
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn diagnosed() -> Failure {
    Failure::coded(
        "EMBEDDED_REPLICATION",
        "Remote pull result could not be applied. Replication is blocked until the authoritative result changes.",
    )
}

/// docs/spec/storage/end.md, Watches
fn refusal(settlement: &RemoteMutationSettlement) -> Option<CoreAnswer> {
    let RemoteMutationOutcome::Rejected(code) = settlement.outcome else {
        return None;
    };
    if matches!(code, RejectionCode::Reclaimed) {
        return Some(crate::failed(&crate::indeterminate().into()));
    }
    let failure = settlement.cause.as_ref().map_or_else(
        || Failure::coded(code.as_str(), code.as_str()),
        |cause| {
            Failure::coded(
                cause.code.as_deref().unwrap_or(code.as_str()),
                cause.message.clone(),
            )
        },
    );
    Some(failed(&failure))
}
