//! docs/spec/runtime/kernel.yaml, Recorded; docs/spec/storage/lifecycle.yaml, Stepped

use binding::CoreAnswer;
use storage::{Owed, StorageError};
use value::Value;

use crate::broken::{self, Broken, Took};
use crate::calls::CallId;
use crate::client::ClientState;
use crate::handlers::{Commit, Wrote};
use crate::open::Open;
use crate::outbox::On;
use crate::turn::Turn;
use crate::{failed, indeterminate};

/// docs/spec/runtime/kernel.yaml, Recorded
pub(crate) struct Tail {
    pub(crate) settles: Option<(CallId, CoreAnswer)>,
    pub(crate) commit: Owed<Commit>,
}

impl Tail {
    pub(crate) const fn new(commit: Commit, settles: Option<(CallId, CoreAnswer)>) -> Self {
        Self {
            settles,
            commit: Owed::Fresh(commit),
        }
    }
}

/// docs/spec/runtime/kernel.yaml, Recorded
pub(crate) struct Read {
    /// docs/spec/sync/peers.yaml, Ranked
    images: Vec<Option<Value>>,
    /// docs/spec/sync/keys.yaml, Ordered
    seq: Option<i64>,
    /// docs/spec/sync/keys.yaml, Owed; docs/spec/sync/sealer.yaml, Owes
    hosts: crate::sealer::Hosts,
}

/// docs/spec/runtime/kernel.yaml, Recorded; docs/spec/sync/peers.yaml, Ranked; docs/spec/sync/keys.yaml, Ordered
fn read(
    store: &storage::Step<'_>,
    sealer: &crate::sealer::Sealer,
    commit: &Commit,
) -> Result<Read, StorageError> {
    let (ranked, queued, removed, moved): (&[_], _, &[_], &[_]) = match &commit.wrote {
        Wrote::Run {
            rendered,
            queued,
            removed,
            moved,
            ..
        } => (&rendered.rows, *queued, removed, moved),
        Wrote::Effect => (&[], None, &[], &[]),
    };
    let images = ranked
        .iter()
        .map(|(table, id)| {
            crate::handlers::ids::at(store, table, id, |doc| store.documents().image(doc))
        })
        .collect::<Result<_, _>>()?;
    let seq = queued
        .filter(|_| sealer.binds())
        .map(storage::CommitSeq::cast_signed);
    let hosts = sealer.hosts(store, &commit.change.rows, removed, moved)?;
    Ok(Read { images, seq, hosts })
}

/// docs/spec/runtime/kernel.yaml, Recorded; docs/spec/queries/watches.yaml, Rerun; docs/spec/sync/peers.yaml, Ranked
fn reranked(
    change: &mut binding::WatchChange,
    ranked: Vec<(String, String)>,
    images: Vec<Option<Value>>,
) {
    for ((table, id), doc) in ranked.into_iter().zip(images) {
        match change
            .rows
            .iter_mut()
            .find(|row| row.table == table && row.id == id)
        {
            Some(row) => row.doc = doc,
            None => change.rows.push(binding::WatchedDoc {
                table,
                id,
                doc,
                fields: None,
            }),
        }
    }
}

impl Open {
    /// docs/spec/runtime/kernel.yaml, Recorded; docs/spec/storage/lifecycle.yaml, Stepped; docs/spec/sync/keys.yaml, Borne
    pub(crate) fn land(&mut self, turn: &mut Turn<'_>) {
        self.reseal(turn);
        self.told(turn);
        // docs/spec/sync/keys.yaml, Borne
        if !self.calls.landings.is_empty()
            && let ClientState::Active(client) = &mut self.client
        {
            client.keyrings(
                turn.now,
                (
                    turn.store,
                    &mut *turn.out,
                    &mut self.watches,
                    &mut turn.budget.broken,
                    &mut self.sealer,
                ),
            );
        }
        while let Some(Tail { settles, commit }) = self.calls.landings.pop_front() {
            let mut lent = &self.sealer;
            match turn
                .budget
                .broken
                .step(turn.store, commit, &mut lent, |commit, sealer, step| {
                    read(step, sealer, commit)
                }) {
                Took::Landed(commit, read) => self.landed(turn, settles, commit, read),
                Took::Owed(commit) | Took::Refused { owed: commit, .. } => {
                    self.calls.landings.push_front(Tail { settles, commit });
                    return;
                }
                // docs/spec/runtime/kernel.yaml, Broken, Recorded
                Took::Answer(_) | Took::Broke => {
                    if let Some((call, answer)) = settles {
                        self.settle(turn, call, answer);
                    }
                }
            }
        }
    }

    /// docs/spec/sync/keys.yaml, Told
    pub(crate) fn told(&mut self, turn: &mut Turn<'_>) {
        let ClientState::Active(client) = &mut self.client else {
            self.replication.telling = None;
            return;
        };
        // docs/spec/sync/keys.yaml, Told
        let told = client.told().filter(|_| self.sealer.online());
        let Some((mutation_id, seq, removals)) = told else {
            self.replication.telling = None;
            return;
        };
        let seen = self.sealer.seen();
        let unloadable = self.sealer.unloadable();
        if !unloadable
            && self
                .replication
                .telling
                .as_ref()
                .is_some_and(|(waiting, at)| *waiting == mutation_id && *at == seen)
        {
            return;
        }
        let declined = self.sealer.told(seq, &removals);
        self.replication.telling = declined.is_none().then_some((mutation_id, seen));
        let lent = (
            turn.store,
            &mut *turn.out,
            &mut self.watches,
            &mut turn.budget.broken,
            &mut self.sealer,
        );
        match declined {
            Some(declined) => client.answered_told(turn.now, declined, lent),
            // docs/spec/sync/sealer.yaml, Needed
            None => client.keyrings(turn.now, lent),
        }
    }

    /// docs/spec/sync/keys.yaml, Resealed
    pub(crate) fn reseal(&mut self, turn: &mut Turn<'_>) {
        let ClientState::Active(client) = &mut self.client else {
            self.replication.resealing = None;
            return;
        };
        let Some((mutation_id, reseals)) = client.resealing() else {
            self.replication.resealing = None;
            return;
        };
        let seen = self.sealer.seen();
        let unloadable = self.sealer.unloadable();
        if !unloadable
            && self
                .replication
                .resealing
                .as_ref()
                .is_some_and(|(waiting, at)| *waiting == mutation_id && *at == seen)
        {
            return;
        }
        let handlers = self.handlers.as_ref();
        let sealer = &mut self.sealer;
        let entropy = &mut self.sealing;
        let mut swaps = unloadable.then(Vec::new);
        let took = Broken::held(turn.own(
            broken::Asked::Nobody,
            |slots| &mut slots.stored,
            |step| {
                if swaps.is_some() {
                    return Ok(());
                }
                let writes = step.writes();
                let Some(push) = writes.resealing(&mutation_id)? else {
                    swaps = Some(Vec::new());
                    return Ok(());
                };
                let placed =
                    handlers.map_or_else(Vec::new, |handlers| handlers.placed(sealer, &push));
                swaps = sealer.reseal_push(step, entropy, placed, &reseals)?;
                if let Some(swaps) = swaps.as_ref().filter(|swaps| !swaps.is_empty()) {
                    writes.resealed(&mutation_id, swaps)?;
                }
                Ok(())
            },
        ));
        if took.is_err() {
            return;
        }
        self.replication.resealing = swaps.is_none().then(|| (mutation_id.clone(), seen));
        let lent = (
            turn.store,
            &mut *turn.out,
            &mut self.watches,
            &mut turn.budget.broken,
            &mut self.sealer,
        );
        if self.replication.resealing.is_some() {
            // docs/spec/sync/sealer.yaml, Needed
            client.keyrings(turn.now, lent);
        } else {
            client.resealed(turn.now, &mutation_id, lent);
        }
    }

    /// docs/spec/runtime/kernel.yaml, Recorded; docs/spec/storage/end.md, Watches; docs/spec/storage/close.md, Drained
    pub(crate) fn release_landings(&mut self, turn: &mut Turn<'_>, lost: bool) {
        self.recover(turn);
        while let Some(Tail { settles, commit }) = self.calls.landings.pop_front() {
            let commit = commit.into_input();
            let (queued, pushed) = match commit.wrote {
                Wrote::Run { queued, pushed, .. } => (queued, pushed),
                Wrote::Effect => (None, None),
            };
            if let Some(seq) = queued {
                self.watches.committed(seq);
            }
            let at = self.watches.moved(&commit.change);
            let Some((call, answer)) = settles else {
                continue;
            };
            if lost && pushed.is_none() {
                self.settle(turn, call, failed(&indeterminate().into()));
            } else {
                turn.out.settle_at(
                    (turn.store, &mut turn.budget.broken, &mut self.sealer),
                    call,
                    answer,
                    at,
                    On::Device(pushed),
                );
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Recorded; docs/spec/queries/watches.yaml, Landed
    pub(crate) fn landed(
        &mut self,
        turn: &mut Turn<'_>,
        settles: Option<(CallId, CoreAnswer)>,
        mut commit: Commit,
        read: Read,
    ) {
        let (pushed, queued, removed, moved, mut rendered) = match commit.wrote {
            Wrote::Run {
                pushed,
                queued,
                removed,
                moved,
                rendered,
            } => (pushed, queued, removed, moved, rendered),
            Wrote::Effect => Default::default(),
        };
        let ranked = std::mem::take(&mut rendered.rows);
        reranked(&mut commit.change, ranked, read.images);
        self.rendered(turn, rendered);
        self.sealer
            .committed(&read.hosts, read.seq, &commit.change.rows, &removed, &moved);
        if commit.scheduled {
            self.schedule.stale();
        }
        self.replication.owe();
        if let Some(seq) = queued {
            self.watches.committed(seq);
        }
        let at = self.watches.moved(&commit.change);
        let Some((call, answer)) = settles else {
            return;
        };
        if let (Some(mut trace), Some(mutation)) = (turn.out.traced(), pushed.as_deref()) {
            trace.applied(call, mutation);
        }
        turn.out.settle_at(
            (turn.store, &mut turn.budget.broken, &mut self.sealer),
            call,
            answer,
            at,
            On::Device(pushed),
        );
    }
}
