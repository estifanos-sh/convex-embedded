//! The replication supervisor, the one owner of whether the store replicates and where that
//! stands (docs/spec/sync/replication.yaml). It starts the client the host's `start` asks
//! for, reads the identity the deployment accepts, pulls on each local commit, reconnect and
//! drained upload, and starts the client again after a failure once the reconnect clock lets it,
//! after the store moved partition, and under options that differ. The session takes its tokens
//! from the provider the core judges holds it (`remote::Claims`), and authenticates in place when
//! that provider, or its source, changes. From the same facts it derives the one `status` every
//! host reports and the reachability the watches answer by.

use std::collections::BTreeSet;
use std::sync::Arc;

use binding::{CoreAnswer, CoreEffect, Failure, RemoteOptions, ReplicationPhase, Status};
use remote::push::RejectionCode;
use remote::{
    Halt, RemoteConfig, RemoteError, RemoteMutationOutcome, RemoteMutationSettlement, RemoteWork,
    TickEvent,
};
use storage::{EmbeddedStore, Queued};
use value::{Entropy, Time};

use crate::client::{Caller, Client, Negotiation, Owner, Read, Report, exited};
use crate::watches::Link;
use crate::{ClientState, Core, done, failed};

#[derive(Default)]
pub(crate) struct Replication {
    /// What the host's last `start` asked to replicate with; none until one, and after `stop`.
    options: Option<RemoteOptions>,
    /// The provider the session takes its tokens from, and which of its sources.
    holder: Option<(u32, u32)>,
    attach: Attach,
    /// A pull owed to the client, and whether local writes wait for it.
    owed: bool,
    progress: bool,
    pending: Option<RemoteWork>,
    /// The uploads the last turn left queued: a turn that drained some pulls again for the rest.
    uploads: Option<usize>,
    fault: Option<Fault>,
    terminal: Option<Failure>,
    /// docs/spec/sync/replication.yaml, Mismatch
    mismatched: Option<Failure>,
    connections: u32,
    status: Option<Status>,
    /// docs/spec/mutations/online.yaml, Offline
    missed: bool,
    #[cfg(feature = "counters")]
    sessions: u64,
}

/// docs/spec/sync/status.yaml, States
/// docs/spec/sync/replication.yaml, Attach
#[derive(Default)]
enum Attach {
    #[default]
    Detached,
    Asked(Hold),
    Attached {
        hold: Hold,
        moves: Option<u32>,
    },
}

/// docs/spec/sync/replication.yaml, Thrown
#[derive(Default)]
struct Hold {
    failing: Option<Failure>,
    diagnostic: Option<Failure>,
}

/// docs/spec/sync/status.yaml, States
struct Fault {
    failure: Failure,
    count: u32,
}

impl Hold {
    fn diagnose(&mut self, pulled: bool, latest: Option<Failure>) -> bool {
        if pulled {
            self.diagnostic = Some(latest.unwrap_or_else(diagnosed));
            return false;
        }
        let cleared = latest.is_some();
        self.diagnostic = latest;
        cleared
    }
}

impl Attach {
    const fn hold(&mut self) -> Option<&mut Hold> {
        match self {
            Self::Detached => None,
            Self::Asked(hold) | Self::Attached { hold, .. } => Some(hold),
        }
    }
}

impl Replication {
    /// Whether the session's identity read answered the partition the store stands in.
    pub(crate) const fn attached(&self) -> bool {
        matches!(self.attach, Attach::Attached { .. })
    }

    /// The wire contract and schema the started replication speaks, which a session's links speak
    /// too (docs/spec/sync/peers.yaml, Gated).
    pub(crate) fn runtime(&self) -> Option<(&str, &str)> {
        self.options
            .as_ref()
            .map(|options| (options.contract_id.as_str(), options.schema_hash.as_str()))
    }

    /// A local commit: the next pull drains what it queued, and nothing is known idle until a
    /// turn says so.
    pub(crate) fn owe(&mut self) {
        self.owed = true;
        self.progress = true;
        self.pending = None;
    }

    #[cfg(feature = "counters")]
    pub(crate) const fn sessions(&self) -> u64 {
        self.sessions
    }

    fn ended(&self) -> Option<&Failure> {
        self.terminal.as_ref().or(self.mismatched.as_ref())
    }

    /// The failure replication ended by as the status carries it, none once stopped
    /// (docs/spec/sync/status.yaml, Failed).
    fn failed(&self, closed: bool) -> Option<Failure> {
        self.terminal.as_ref().filter(|_| !closed).map(connection)
    }

    /// The failure every hosted watch answers: the terminal one, never a fault of the driver's
    /// own (docs/spec/queries/watches.yaml, Faulted).
    fn refused(&self) -> Option<&Failure> {
        self.terminal
            .as_ref()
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

    /// docs/spec/fields/log.yaml, Wedged
    pub(crate) fn wedged(&self) -> Option<&remote::Wedged> {
        self.pending.as_ref()?.wedged.as_deref()
    }

    fn held(&self) -> Option<&Failure> {
        match &self.attach {
            Attach::Detached => None,
            Attach::Asked(hold) | Attach::Attached { hold, .. } => {
                hold.diagnostic.as_ref().or(hold.failing.as_ref())
            }
        }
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

fn queued(store: &EmbeddedStore, failure: &mut Option<Failure>) -> Queued {
    match store.remote().pending().queued() {
        Ok(queued) => queued,
        Err(error) => {
            failure.get_or_insert_with(|| error.into());
            Queued::default()
        }
    }
}

impl Core {
    /// Takes the host's `start`, answered once taken: options that differ from the running
    /// session's restart it under them, and a start after a terminal end replicates again.
    #[inline(never)]
    pub(crate) fn start(&mut self, call: u32, options: RemoteOptions) {
        if !self.is_open() {
            return self
                .outbox
                .settle(call, failed(&Failure::from(self.refused())));
        }
        let config = match RemoteConfig::try_from(options.clone()) {
            Ok(config) => config,
            Err(failure) => return self.outbox.settle(call, failed(&failure)),
        };
        if let Some(Err(failure)) = self
            .handlers
            .as_ref()
            .map(|handlers| handlers.skew(&options))
        {
            return self.outbox.settle(call, failed(&failure));
        }
        if let Err(failure) = self.outbox.sealer.label(&options.label) {
            return self.outbox.settle(call, failed(&failure));
        }
        self.slot.deploy(config.deployment_url.origin().to_owned());
        self.replication.terminal = None;
        self.hosted.stir();
        if self.replication.options.as_ref() != Some(&options) {
            self.replication.options = Some(options);
            self.restart();
        }
        self.outbox.settle(call, CoreAnswer::Done);
    }

    /// docs/spec/sync/replication.yaml, Terminal
    pub(crate) fn network(&mut self, online: bool) {
        if online && !self.operations().online() && self.replication.terminal.is_some() {
            self.replication.terminal = None;
            self.hosted.stir();
        }
    }

    pub(crate) const fn options(&self) -> Option<&RemoteOptions> {
        self.replication.options.as_ref()
    }

    /// The failure replication ended by, which every answer that waits on the deployment is.
    pub(crate) const fn terminal(&self) -> Option<&Failure> {
        self.replication.terminal.as_ref()
    }

    /// Takes the host's `stop`, answered once the client has ended.
    #[inline(never)]
    pub(crate) fn stop(&mut self, call: u32) {
        self.replication.options = None;
        self.hosted.stir();
        match &self.client {
            ClientState::Active(_) => self.stop_client(Caller::Host(call)),
            ClientState::Idle(_) => self.outbox.settle(call, done(Ok(()))),
        }
    }

    /// The last client that replicates left: replication stops as the host's `stop` does.
    pub(crate) fn idle(&mut self) {
        self.journal.stopped();
        self.replication.options = None;
        self.hosted.stir();
        self.restart();
    }

    /// Judges the provider the session takes its tokens from where a client arrived, set its
    /// source, was admitted or withdrawn, or left. A new holder, or a new source of it,
    /// authenticates the running session; with none left, a session under a provider ends, and
    /// the next starts only where the store is signed out.
    pub(crate) fn hold(&mut self) {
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
            self.outbox.effect(&CoreEffect::Holder {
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

    /// Ends the running client, which the next turn lets go of and starts again.
    pub(crate) fn restart(&mut self) {
        if matches!(&self.client, ClientState::Active(client) if client.running()) {
            self.stop_client(Caller::Nobody);
        }
    }

    /// docs/spec/sync/driver.yaml, Installed
    fn wanted(&self) -> bool {
        self.replication.options.is_some()
            && self.is_open()
            && self.handlers.is_some()
            && self.replication.terminal.is_none()
            && (self.replication.holder.is_some() || self.calls.standing().identity.is_none())
    }

    /// Whether the running session is owed a pull, which the next run hands it.
    pub(crate) fn pulling(&self) -> bool {
        self.replication.owed
            && !matches!(self.replication.attach, Attach::Detached)
            && matches!(&self.client, ClientState::Active(client) if client.running())
    }

    /// Whether the host asked to replicate with a deployment.
    pub(crate) const fn configured(&self) -> bool {
        self.replication.options.is_some()
    }

    /// Whether a client should start now, which the host's next turn does.
    pub(crate) fn startable(&mut self, now: Time) -> bool {
        let wanted = self.wanted();
        match &mut self.client {
            ClientState::Idle(operations) => wanted && operations.startable(now),
            ClientState::Active(_) => false,
        }
    }

    /// The reconnect backoff a wanted start waits for.
    pub(crate) fn resumes(&self) -> Option<f64> {
        match &self.client {
            ClientState::Idle(operations) if self.wanted() => operations.resumes(),
            ClientState::Idle(_) | ClientState::Active(_) => None,
        }
    }

    /// Before the client's run: lets an ended client go, starts one when replication is wanted
    /// and the reconnect clock lets it, restarts one the store moved partition under, and hands
    /// the session the pull it owes, from its start (docs/spec/sync/auth/switch.yaml, Paused).
    #[inline(never)]
    pub(crate) fn supervise(&mut self, now: Time) {
        self.retire(now);
        if self.startable(now) {
            self.open_client(now);
        }
        let moves = self.calls.moves();
        let replication = &mut self.replication;
        let ClientState::Active(client) = &mut self.client else {
            return;
        };
        if !client.running() || matches!(replication.attach, Attach::Detached) {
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

    fn open_client(&mut self, now: Time) {
        let Some(options) = self.replication.options.clone() else {
            return;
        };
        let entropy = Entropy::new(self.entropy.read());
        let ClientState::Idle(operations) = &mut self.client else {
            return;
        };
        let holder = self
            .replication
            .holder
            .filter(|&holder| !self.identity.refuses(holder));
        match Client::open(
            options,
            holder,
            Arc::clone(&self.store),
            entropy,
            now,
            operations,
        ) {
            Ok(mut client) => {
                for input in self.posted.drain(..) {
                    client.give(input);
                }
                self.client = ClientState::Active(client);
                self.replication.attach = Attach::Asked(Hold::default());
                #[cfg(feature = "counters")]
                {
                    self.replication.sessions += 1;
                }
                self.watches.started();
                self.hosted.started();
            }
            Err(failure) => {
                operations.refused(now, &mut self.entropy);
                self.replication.fail(failure);
            }
        }
    }

    /// Lets go of a client that ended once the calls queued for it are answered; its operations
    /// wait for the next.
    fn retire(&mut self, now: Time) {
        if !matches!(&self.client, ClientState::Active(client) if client.ended() && !client.owed())
        {
            return;
        }
        if let ClientState::Active(client) = std::mem::take(&mut self.client) {
            self.client = ClientState::Idle(client.retire());
        }
        self.replication.attach = Attach::Detached;
        self.down(now);
    }

    /// Releases the console output of the answers to the clients that print it, each to its own
    /// provider and never to another (docs/spec/sync/hosted.yaml, Logs).
    fn print(&mut self, logs: Vec<(Owner, remote::sync::Logged)>) {
        for (owner, logged) in logs {
            let providers: Vec<Option<u32>> = match owner {
                Owner::Provider(provider) => vec![provider],
                Owner::Record {
                    worker: Some(client),
                    ..
                } => self.scope.provider(&client).map(Some).into_iter().collect(),
                Owner::Record {
                    mutation,
                    worker: None,
                } => self
                    .authors
                    .get(&mutation)
                    .map(|provider| Some(*provider))
                    .into_iter()
                    .collect(),
                Owner::Page(key) => self
                    .watches
                    .holders(&key)
                    .flat_map(|watch| self.outbox.fan.clients(watch))
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .map(Some)
                    .collect(),
            };
            for provider in providers {
                let logged = binding::Logged::from(logged.clone());
                self.outbox
                    .effect(&binding::CoreEffect::Log { provider, logged });
            }
        }
    }

    /// The deployment decided a record the session may hold back (docs/spec/sync/peers.yaml,
    /// Return).
    fn shared(&mut self, now: Time, settlement: &RemoteMutationSettlement) {
        let rejected = matches!(settlement.outcome, RemoteMutationOutcome::Rejected(_));
        let moved = self.peers.settled(settlement, rejected);
        self.rendered(now, moved);
    }

    /// A row the deployment.s answer landed: the keys see it. Only a whole row's landing switches it (Released): a
    /// feed's collaborative fields leave its plain fields as the room's render wrote them.
    fn changed(&mut self, now: Time, row: &remote::ChangedRow) {
        self.outbox.sealer.changed(&self.store, row);
        if !row.fields.is_empty() {
            return;
        }
        match self.peers.rooms.landed(&self.store, &row.table, &row.id) {
            Ok(moved) => {
                self.rendered(now, moved);
            }
            Err(error) => {
                self.failure.get_or_insert_with(|| error.into());
            }
        }
    }

    pub(crate) fn reported(&mut self, now: Time, report: Report) {
        let Report {
            tick,
            connections,
            identities,
            refused,
            exit,
            unsent,
            logs,
            answers,
        } = report;
        self.hosted.unsent(unsent);
        self.print(logs);
        for (mutation, client, answer) in answers {
            self.receipts(&mut |store| crate::handlers::keep(store, &client, &mutation, &answer));
        }
        self.replication.connections = self.replication.connections.saturating_add(connections);
        if let Some(tick) = tick {
            for event in &tick.events {
                match event {
                    TickEvent::Row(row) => {
                        self.hosted.mapped(&row.table, &row.id);
                        self.changed(now, row);
                        self.calls.landed();
                    }
                    TickEvent::Settlement(settlement) => {
                        self.shared(now, settlement);
                        self.authors.remove(&settlement.mutation_id);
                        self.hosted.settled();
                        for (table, id, _) in &settlement.mapped {
                            self.hosted.mapped(table, id);
                        }
                        let at = self.watches.sequence();
                        self.outbox
                            .replayed(&settlement.mutation_id, refusal(settlement), at);
                    }
                    _ => {}
                }
            }
            let replication = &mut self.replication;
            if tick.placed > 0 || !tick.pending.as_ref().is_none_or(RemoteWork::holds) {
                self.hosted.settled();
            }
            if tick.reconnected {
                replication.owed = true;
            }
            if let Some(pending) = &tick.pending {
                let uploads = pending.uploads;
                if replication.uploads.is_some_and(|before| uploads < before) {
                    self.hosted.uploaded();
                }
                if uploads > 0 && replication.uploads.is_none_or(|before| uploads < before) {
                    replication.owe();
                }
                replication.uploads = (uploads > 0).then_some(uploads);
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
            // A diagnostic a later turn of the same run already cleared is still reported once.
            if hold.is_some_and(|hold| hold.diagnose(pulled, latest)) {
                self.report(false);
                if let Some(hold) = self.replication.attach.hold() {
                    hold.diagnostic = None;
                }
            }
            self.ticked(tick);
        }
        let before = self.calls.moves();
        for negotiation in identities {
            self.identified(negotiation);
        }
        if refused.is_some() {
            self.signed_out(refused);
        }
        self.entered(before);
        if exit.is_some() {
            self.hosted.ended();
        }
        if let Some(Err(exit)) = exit {
            let failure = exited(&exit);
            match exit.ending {
                Halt::Reset => {
                    if let Err(failure) = self.reset_under() {
                        self.end(failure);
                    }
                }
                Halt::Transient => self.replication.fail(failure),
                Halt::Mismatch => self.mismatch(failure),
                Halt::Terminal if self.replication.terminal.is_none() => self.end(failure),
                Halt::Terminal => {}
            }
        }
    }

    /// docs/spec/sync/replication.yaml, Thrown
    fn identified(&mut self, negotiation: Negotiation) {
        let Negotiation { provider, answer } = negotiation;
        let error = match answer {
            Read::Failed(failure) => {
                if let Some(hold) = self.replication.attach.hold() {
                    hold.failing = Some(failure);
                }
                return;
            }
            Read::Accepted(accepted) => {
                self.negotiated(provider, std::slice::from_ref(&accepted));
                if self.replication.mismatched.take().is_some() {
                    self.hosted.stir();
                }
                let replication = &mut self.replication;
                let hold = match std::mem::take(&mut replication.attach) {
                    Attach::Detached => return,
                    Attach::Asked(hold) => {
                        replication.fault = None;
                        replication.owe();
                        hold
                    }
                    Attach::Attached { hold, .. } => hold,
                };
                // A session ends itself on an identity that moves the store.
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
            // The driver's end answers the read too, and is reported on its own.
            return;
        }
        let ending = Halt::of(&error);
        let failure = Failure::from(error);
        if ending == Halt::Mismatch {
            self.mismatch(failure);
        } else if ending == Halt::Terminal {
            if self.replication.terminal.is_none() {
                self.end(failure);
            }
        } else {
            if matches!(self.replication.attach, Attach::Asked(_)) {
                self.replication.fail(failure);
            }
            self.restart();
        }
    }

    /// Replication ends by `failure` until the host's next `start`.
    fn end(&mut self, failure: Failure) {
        self.outbox.effect(&CoreEffect::Ended {
            failure: failure.clone(),
        });
        self.replication.terminal = Some(failure);
        self.hosted.refused();
        self.restart();
    }

    /// docs/spec/sync/replication.yaml, Mismatch, Unaccepted
    fn mismatch(&mut self, failure: Failure) {
        if self.replication.mismatched.as_ref() != Some(&failure) {
            self.replication.mismatched = Some(failure);
            self.hosted.stir();
        }
    }

    /// After the turn: records the partition an attached session stands in, lets an ended client
    /// go, and reports the status and the watches' reachability where they moved.
    pub(crate) fn settled_turn(&mut self, now: Time) {
        let moves = self.calls.moves();
        if let Attach::Attached {
            moves: attached @ None,
            ..
        } = &mut self.replication.attach
        {
            *attached = Some(moves);
        }
        self.retire(now);
        self.report(true);
    }

    /// A session reading its first identity waits through its socket's failures, each a failed
    /// attempt in a row as a client that could not start is: from the second, why the last
    /// connection ended.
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
    pub(crate) fn reaches(&self) -> bool {
        self.watches.reachable() && !self.replication.missed
    }

    /// Emits the status where it moved and, with `reach`, moves the watches' reachability.
    fn report(&mut self, reach: bool) {
        let replication = &self.replication;
        if replication.options.is_none() && replication.status.is_none() {
            return;
        }
        let (connected, (session, actions, oldest)) = match &self.client {
            ClientState::Active(client) if !client.ended() => {
                (client.connected(), client.inflight())
            }
            ClientState::Active(_) | ClientState::Idle(_) => (false, (0, 0, None)),
        };
        // A write the device committed is in flight, as Convex counts a mutation, until the
        // deployment settles it, whether or not a session runs to carry it.
        let queued = queued(&self.store, &mut self.failure);
        // A mutation of the deployment's waiting for a session is in flight, as Convex counts one
        // its socket has not yet opened for.
        let inflight = queued
            .count
            .saturating_add(session)
            .saturating_add(self.hosted.waiting());
        #[expect(
            clippy::cast_precision_loss,
            reason = "a wall time in milliseconds is exact in an f64 until the year 287396"
        )]
        let since = queued.since.map(|at| at as f64);
        let oldest = match (oldest, since) {
            (Some(sent), Some(queued)) => Some(sent.min(queued)),
            (sent, queued) => sent.or(queued),
        };
        let online = self.operations().online();
        let retries = self.operations().retries();
        let attached = replication.attached();
        let reopen = replication.options.is_some() && !self.is_open() && self.reopening();
        let closed = (replication.options.is_none() || !self.is_open()) && !reopen;
        let unreached = self.unreached(attached);
        // docs/spec/sync/status.yaml, States
        let (phase, failure) = if reopen {
            (ReplicationPhase::Offline, None)
        } else if closed {
            (ReplicationPhase::Closed, None)
        } else if let Some(ended) = replication.ended() {
            (ReplicationPhase::Error, Some(ended))
        } else if !online {
            (ReplicationPhase::Offline, None)
        } else if let Some(held) = replication.held() {
            (ReplicationPhase::Error, Some(held))
        } else if attached && connected {
            (ReplicationPhase::Online, None)
        } else if attached {
            (ReplicationPhase::Offline, None)
        } else if replication.repeated() || unreached.is_some() {
            (
                ReplicationPhase::Error,
                replication.fault().or(unreached.as_ref()),
            )
        } else {
            (ReplicationPhase::Unopened, None)
        };
        // docs/spec/queries/watches.yaml, Connected
        let link = if reopen {
            Link::Offline
        } else if closed
            || replication.ended().is_some()
            || replication.held().is_some()
            || replication.fault.is_some()
        {
            Link::Failed
        } else if !online {
            Link::Offline
        } else if !connected && (attached || phase == ReplicationPhase::Error) {
            Link::Lost
        } else {
            Link::Reachable
        };
        let status = Status {
            phase,
            queued: replication.queued(),
            failure: failure.cloned(),
            is_web_socket_connected: connected,
            has_inflight_requests: inflight + actions > 0,
            time_of_oldest_inflight_request: oldest,
            has_ever_connected: replication.connections > 0,
            connection_count: replication.connections,
            // Convex's socket attempts and fails while the network is down, so a host reading
            // `ConnectionState` sees a retry; the core makes no attempt then and reports the one.
            connection_retries: retries.max(u32::from(!online)),
            inflight_mutations: u32::try_from(inflight).unwrap_or(u32::MAX),
            inflight_actions: u32::try_from(actions).unwrap_or(u32::MAX),
            mismatched: !closed && replication.mismatched.is_some(),
            ended: replication.failed(closed),
        };
        if replication.status.as_ref() != Some(&status) {
            self.moved(status);
        }
        if reach {
            let reached = self.reaches();
            self.watches.refuse(self.replication.refused());
            self.watches.link(link);
            self.replication.missed = self.missed();
            if reached != self.reaches() {
                self.calls.landed();
                self.hosted.settled();
            }
        }
    }

    /// docs/spec/sync/status.yaml, Emitted
    fn ticked(&mut self, mut tick: remote::RemoteTick) {
        let reconnected = tick.reconnected;
        let hosted = std::mem::take(&mut tick.hosted);
        let tick: binding::Tick = tick.into();
        if let Some(mut trace) = self.outbox.traced() {
            trace.tick(&tick, reconnected, &hosted);
        }
        self.outbox.effect(&CoreEffect::Tick { tick });
    }

    fn moved(&mut self, status: Status) {
        if let Some(mut trace) = self.outbox.traced() {
            trace.status(&status);
        }
        self.outbox.effect(&CoreEffect::Status {
            status: status.clone(),
        });
        self.replication.status = Some(status);
    }
}

/// The failure replication ended by as the connection state carries it: its own code where the
/// store's codes name one, `EMBEDDED_REPLICATION` for the rest (docs/spec/sync/replication.yaml,
/// Terminal).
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
