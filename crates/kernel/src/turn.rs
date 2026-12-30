//! docs/spec/runtime/kernel.yaml, Turn

use std::sync::Arc;

use binding::CoreAnswer;
use storage::{EmbeddedStore, Owed, StorageError};
use value::{Entropy, Time};

use crate::broken::{self, Budgets, Refusal, Slots, Took};
use crate::calls::CallId;
use crate::client::Arrived;
use crate::identity::{Identity, Stage};
use crate::journal::Asker;
use crate::life::Life;
use crate::open::Open;
use crate::outbox::Outbox;
use crate::quoted::Recorded;
use crate::{Core, failed};

/// docs/spec/runtime/kernel.yaml, Turn
pub(crate) struct Turn<'t> {
    pub(crate) now: Time,
    pub(crate) store: &'t EmbeddedStore,
    pub(crate) out: &'t mut Outbox,
    pub(crate) budget: &'t mut Budgets,
    pub(crate) life: &'t mut Life,
    pub(crate) entropy: &'t mut Entropy,
}

/// docs/spec/runtime/kernel.yaml, Turn, Driven
pub struct Effects<'a> {
    pub(crate) frames: Vec<Arrived<'a>>,
}

/// docs/spec/runtime/kernel.yaml, Broken
pub(crate) struct Broke;

/// docs/spec/runtime/kernel.yaml, Turn
pub(crate) type Work = fn(&mut Open, &mut Turn<'_>);

/// docs/spec/runtime/kernel.yaml, Broken
pub(crate) enum Decided<T> {
    Landed(T),
    Owed,
    Broke,
    Refused(Refusal),
}

impl<T> Decided<T> {
    pub(crate) fn landed(self) -> Option<T> {
        match self {
            Self::Landed(value) => Some(value),
            Self::Owed | Self::Broke | Self::Refused(_) => None,
        }
    }
}

impl Core {
    pub(crate) fn lend<T>(
        &mut self,
        now: Time,
        work: impl FnOnce(&mut Open, &mut Turn<'_>) -> T,
    ) -> T {
        let store = Arc::clone(&self.open.store);
        let mut turn = Turn {
            now,
            store: &store,
            out: &mut self.host.out,
            budget: &mut self.host.budgets,
            life: &mut self.life,
            entropy: &mut self.host.entropy,
        };
        work(&mut self.open, &mut turn)
    }
}

impl Turn<'_> {
    /// docs/spec/runtime/kernel.yaml, Reopened; docs/spec/storage/close.md, Steps
    pub(crate) fn spare(&mut self) {
        if self.spared() {
            self.budget.broken.clear();
        }
    }

    /// docs/spec/runtime/kernel.yaml, Broken; docs/spec/storage/end.md, Failed
    pub(crate) fn own<P>(
        &mut self,
        asked: broken::Asked,
        slot: fn(&mut Slots) -> &mut Owed<()>,
        read: impl FnOnce(&storage::Step<'_>) -> Result<P, StorageError>,
    ) -> Result<Result<P, Refusal>, Option<StorageError>> {
        self.budget
            .broken
            .own(self.store, asked, slot(&mut self.budget.slots), read)
    }

    /// docs/spec/runtime/kernel.yaml, Owned
    pub(crate) fn stored<T>(
        &mut self,
        work: &mut dyn FnMut(&storage::Step<'_>) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let mut answer = Err(StorageError::Ended);
        let took = broken::Broken::held(self.own(
            broken::Asked::Somebody,
            |slots| &mut slots.stored,
            |step| {
                answer = work(step);
                Ok(())
            },
        ));
        match took {
            Ok(()) => answer,
            Err(error) => Err(error.unwrap_or(StorageError::Ended)),
        }
    }

    /// docs/spec/runtime/kernel.yaml, Broken; docs/spec/storage/close.md, Steps
    pub(crate) fn broke(&self) -> bool {
        self.budget.broken.broke() && !self.spared()
    }

    /// docs/spec/runtime/kernel.yaml, Broken
    pub(crate) fn sound(&self) -> Result<(), Broke> {
        if self.broke() { Err(Broke) } else { Ok(()) }
    }

    /// docs/spec/runtime/kernel.yaml, Reopened; docs/spec/storage/close.md, Steps
    pub(crate) fn spared(&self) -> bool {
        self.life.ending()
            || !self.life.is_open() && self.budget.broken.is(&self.life.refused().into())
    }
}

impl Open {
    /// docs/spec/runtime/kernel.yaml, Turn, Broken
    pub(crate) fn staged(&mut self, turn: &mut Turn<'_>, stages: &[Work]) -> Result<(), Broke> {
        stages.iter().try_for_each(|stage| {
            turn.sound()?;
            stage(self, turn);
            Ok(())
        })
    }

    /// docs/spec/runtime/kernel.yaml, Released
    pub(crate) fn settle(&mut self, turn: &mut Turn<'_>, call: CallId, answer: CoreAnswer) {
        turn.out.settle(
            (turn.store, &mut turn.budget.broken, &mut self.sealer),
            call,
            answer,
        );
    }

    /// docs/spec/runtime/kernel.yaml, Reopened; docs/spec/storage/end.md, Stopped
    pub(crate) fn refuse(&mut self, turn: &mut Turn<'_>, call: CallId) {
        let refused = failed(&turn.life.refused().into());
        self.settle(turn, call, refused);
    }

    /// docs/spec/runtime/kernel.yaml, Journaled; docs/spec/storage/outbox.md, Reconcile
    pub(crate) fn answer(&mut self, turn: &mut Turn<'_>, asker: Asker, answer: CoreAnswer) {
        match asker {
            Asker::Host(call) => self.settle(turn, CallId::Made(call), answer),
            Asker::Replayed => turn.out.reopened(Recorded::of(&answer, false)),
        }
    }

    /// docs/spec/runtime/kernel.yaml, Admitted
    pub(crate) fn judged<T>(
        &mut self,
        turn: &mut Turn<'_>,
        judge: impl FnOnce(&mut Identity, &mut Stage<'_>) -> T,
    ) -> T {
        let mut stage = Stage {
            store: turn.store,
            broken: &mut turn.budget.broken,
            operations: self.client.operations_mut(),
            calls: &mut self.calls,
            outbox: turn.out,
            sealer: &mut self.sealer,
            watches: &mut self.watches,
            tally: &self.tally,
        };
        let judged = judge(&mut self.identity, &mut stage);
        // docs/spec/patterns.yaml, Subject
        if self.identity.waits(&mut stage) {
            self.hosted.told();
        }
        judged
    }

    /// docs/spec/runtime/kernel.yaml, Broken
    pub(crate) fn decide<T>(
        &mut self,
        turn: &mut Turn<'_>,
        slot: fn(&mut Slots) -> &mut Owed<()>,
        work: impl FnOnce(&mut Self, &mut Turn<'_>, &storage::Step<'_>) -> Result<T, StorageError>,
    ) -> Decided<T> {
        let owed = std::mem::replace(slot(&mut turn.budget.slots), Owed::Fresh(()));
        let store = turn.store;
        let attempt = broken::run(
            store,
            owed.input(),
            &mut (self, &mut *turn),
            |(), (open, turn), step| work(open, turn, step),
        );
        match turn
            .budget
            .broken
            .finish(broken::Asked::Nobody, owed, attempt)
        {
            Took::Landed((), answer) => Decided::Landed(answer),
            Took::Owed(owed) => {
                *slot(&mut turn.budget.slots) = owed;
                Decided::Owed
            }
            Took::Refused { owed, reason } => {
                *slot(&mut turn.budget.slots) = owed;
                Decided::Refused(reason)
            }
            Took::Answer(_) | Took::Broke => Decided::Broke,
        }
    }
}
