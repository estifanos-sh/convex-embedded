//! docs/spec/runtime/kernel.yaml, Stored; docs/spec/storage/close.md, Shared

use std::collections::VecDeque;

use binding::{CoreAnswer, CoreEffect, Failure};
use storage::StorageError;

use crate::life::Life;
use crate::open::Open;
use crate::reconcile::Unsettled;
use crate::turn::Turn;
use crate::{done, failed};

/// docs/spec/runtime/kernel.yaml, Stored
#[derive(Default)]
pub(crate) struct Asks {
    /// docs/spec/storage/close.md, Shared
    pub(crate) flushes: Vec<u32>,
    pub(crate) stored: VecDeque<Stored>,
    pub(crate) closes: Vec<u32>,
}

/// docs/spec/runtime/kernel.yaml, Stored
pub(crate) enum Stored {
    Fence {
        call: u32,
        floor: Option<String>,
        leader: String,
    },
    Reset {
        call: u32,
    },
}

impl Asks {
    /// docs/spec/sync/auth/partitions.yaml, Clear
    pub(crate) fn clearing(&self) -> bool {
        self.stored
            .iter()
            .any(|ask| matches!(ask, Stored::Reset { .. }))
    }
}

impl Open {
    /// docs/spec/runtime/kernel.yaml, Dispatched; docs/spec/storage/migration.md, Units
    pub(crate) const fn copying(&self, life: &Life) -> bool {
        life.is_open() && self.install.installing()
    }

    /// docs/spec/runtime/kernel.yaml, Stored
    pub(crate) fn admit(
        &mut self,
        turn: &mut Turn<'_>,
        step: &storage::Step<'_>,
    ) -> Result<(), StorageError> {
        let installed = self.handlers.is_some();
        let before = self.calls.moves();
        let admitted = self.judged(turn, |identity, stage| {
            identity
                .sync(false, step, stage)
                .and_then(|()| {
                    if installed {
                        identity.progress(step, stage)
                    } else {
                        Ok(())
                    }
                })
                .and_then(|()| identity.settle(step, stage))
        });
        self.entered(turn, before);
        admitted
    }

    /// docs/spec/runtime/kernel.yaml, Stored; docs/spec/storage/migration.md, Units; docs/spec/storage/end.md, Sync
    pub(crate) fn serve(&mut self, turn: &mut Turn<'_>) {
        let ended = matches!(turn.life, Life::Fenced { .. } | Life::Closed { .. });
        while let Some(ask) = self.asks.stored.pop_front() {
            // docs/spec/storage/migration.md, Units; docs/spec/storage/outbox.md, Restored
            if matches!(ask, Stored::Reset { .. })
                && (self.copying(turn.life) || self.reconciling(turn.life))
            {
                self.asks.stored.push_front(ask);
                break;
            }
            let (call, answer) = match ask {
                Stored::Fence {
                    call,
                    floor,
                    leader,
                } => (
                    call,
                    if ended {
                        Err(turn.life.refused())
                    } else {
                        turn.stored(&mut |store| {
                            let fence = store.lifecycle().floor(floor.as_deref())?;
                            Ok((fence, store.writes().receipt().owners()?))
                        })
                    }
                    .map(|(fence, owners)| {
                        for client in self.tabs.scope.begin(fence.clone(), leader.clone(), owners) {
                            turn.out.effect(&CoreEffect::Attend { client });
                        }
                        CoreAnswer::Fenced { fence }
                    }),
                ),
                Stored::Reset { call } => (
                    call,
                    if ended {
                        Err(turn.life.refused())
                    } else {
                        let anchors = self.peers.cleared();
                        turn.stored(&mut |store| store.identity().clear(&anchors))
                    }
                    .map(|()| {
                        self.schedule.cleared();
                        let rereads = self.watches.cleared((
                            turn.out,
                            &mut turn.budget.broken,
                            &mut self.sealer,
                        ));
                        self.tally.reread(rereads);
                        self.restart();
                        turn.out.cleared(false);
                        self.carry(turn);
                        CoreAnswer::Done
                    }),
                ),
            };
            turn.out
                .stored(call, answer.unwrap_or_else(|error| failed(&error.into())));
        }
        if !self.asks.flushes.is_empty() {
            let answer = match turn.life {
                Life::Fenced { .. } => Ok(()),
                Life::Closed { .. } => Err(turn.life.refused()),
                Life::Open | Life::Halted { .. } => self.edge(turn),
            };
            // docs/spec/storage/end.md, Sync
            if matches!(answer, Err(StorageError::CommitIndeterminate(_))) && turn.store.ended() {
                for call in std::mem::take(&mut self.asks.flushes) {
                    self.unsettle(turn, Unsettled::Flush(call));
                }
                return;
            }
            let answer = answer.map_err(Failure::from);
            for call in std::mem::take(&mut self.asks.flushes) {
                turn.out.stored(call, done(answer.clone()));
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Stored, Fenced; docs/spec/storage/durability.md, Edges, Marker
    pub(crate) fn edge(&mut self, turn: &mut Turn<'_>) -> Result<(), StorageError> {
        let copying = self.copying(turn.life);
        turn.stored(&mut |store| {
            if !copying {
                store.writes().receipt().flush()?;
            }
            store.identity().edge()
        })
    }
}

impl Turn<'_> {
    /// docs/spec/storage/maintenance.md, Called; docs/spec/runtime/calls.yaml, Visible
    pub(crate) fn hidden(&mut self) {
        if let Err(error) = self.stored(&mut |store| store.lifecycle().hidden()) {
            self.out.effect(&CoreEffect::Trace {
                span: "store.hidden".to_owned(),
                failure: Failure::from(error),
            });
        }
    }
}
