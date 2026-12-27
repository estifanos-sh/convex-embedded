//! docs/spec/runtime/kernel.yaml, Broken

use binding::Failure;
use storage::{EmbeddedStore, Owed, StorageError};

/// docs/spec/runtime/kernel.yaml, Broken
#[derive(Default)]
pub(crate) struct Broken {
    state: State,
}

/// docs/spec/runtime/kernel.yaml, Broken
#[derive(Default)]
enum State {
    #[default]
    Sound,
    Unread(Failure),
    Broken(Failure),
    Unanswered(Failure),
}

/// docs/spec/storage/close.md, Ended
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refusal {
    Closed,
    Ended,
}

impl Refusal {
    /// docs/spec/storage/close.md, Ended
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) const fn error(self) -> StorageError {
        match self {
            Self::Closed => StorageError::Closed,
            Self::Ended => StorageError::Ended,
        }
    }
}

/// docs/spec/storage/close.md, Ended
pub(crate) const fn refused(exit: &Result<(), StorageError>) -> Refusal {
    match exit {
        Err(StorageError::Closed) => Refusal::Closed,
        _ => Refusal::Ended,
    }
}

/// docs/spec/runtime/kernel.yaml, Broken; docs/spec/storage/close.md, Ended
pub(crate) enum Attempt<P> {
    Landed(P),
    Failed(StorageError),
    /// docs/spec/storage/lifecycle.yaml, Stepped
    Joined(StorageError),
    Refused(Refusal),
}

/// docs/spec/runtime/kernel.yaml, Broken; docs/spec/storage/close.md, Ended
pub(crate) fn run<I, L, P>(
    store: &EmbeddedStore,
    input: &I,
    lent: &mut L,
    read: impl FnOnce(&I, &mut L, &storage::Step<'_>) -> Result<P, StorageError>,
) -> Attempt<P> {
    let mut read = Some(read);
    let mut answer = None;
    let mut joined = false;
    let exit = store.step(&mut |step| {
        if let Some(read) = read.take() {
            joined = step.joined();
            answer = Some(read(input, lent, step)?);
        }
        Ok(())
    });
    if read.is_some() {
        return Attempt::Refused(refused(&exit));
    }
    match exit.and_then(|()| answer.ok_or(StorageError::Ended)) {
        Ok(answer) => Attempt::Landed(answer),
        Err(error) if joined => Attempt::Joined(error),
        Err(error) => Attempt::Failed(error),
    }
}

/// docs/spec/storage/lifecycle.yaml, Stepped
pub(crate) fn stepped<P>(
    store: &EmbeddedStore,
    read: impl FnOnce(&storage::Step<'_>) -> Result<P, StorageError>,
) -> Result<P, StorageError> {
    match run(store, &(), &mut (), |(), (), step| read(step)) {
        Attempt::Landed(answer) => Ok(answer),
        Attempt::Failed(error) | Attempt::Joined(error) => Err(error),
        Attempt::Refused(reason) => Err(reason.error()),
    }
}

/// docs/spec/runtime/kernel.yaml, Broken; docs/spec/storage/end.md, Failed
#[derive(Clone, Copy)]
pub(crate) enum Asked {
    Nobody,
    Somebody,
}

/// docs/spec/runtime/kernel.yaml, Broken; docs/spec/storage/close.md, Ended
#[must_use]
pub(crate) enum Took<I, P> {
    Landed(I, P),
    Owed(Owed<I>),
    /// docs/spec/storage/end.md, Failed
    Answer(StorageError),
    Broke,
    Refused {
        owed: Owed<I>,
        reason: Refusal,
    },
}

impl Broken {
    /// docs/spec/runtime/kernel.yaml, Broken
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) fn fail(&mut self, failure: Failure) {
        if matches!(self.state, State::Sound | State::Unread(_)) {
            self.state = State::Broken(failure);
        }
    }

    /// docs/spec/runtime/kernel.yaml, Broken, Owes; docs/spec/storage/lifecycle.yaml, Owed
    pub(crate) fn finish<I, P>(
        &mut self,
        asked: Asked,
        owed: Owed<I>,
        attempt: Attempt<P>,
    ) -> Took<I, P> {
        match attempt {
            Attempt::Landed(answer) => Took::Landed(owed.into_input(), answer),
            Attempt::Refused(reason) => Took::Refused { owed, reason },
            // docs/spec/storage/lifecycle.yaml, Stepped
            Attempt::Joined(error) => match asked {
                Asked::Somebody => Took::Answer(error),
                Asked::Nobody => Took::Owed(owed),
            },
            Attempt::Failed(error) => self.asked(asked, owed, error),
        }
    }

    /// docs/spec/runtime/kernel.yaml, Broken, Owes; docs/spec/storage/lifecycle.yaml, Owed
    pub(crate) fn step<I, L, P>(
        &mut self,
        store: &EmbeddedStore,
        owed: Owed<I>,
        lent: &mut L,
        read: impl FnOnce(&I, &mut L, &storage::Step<'_>) -> Result<P, StorageError>,
    ) -> Took<I, P> {
        self.asked_step(store, Asked::Nobody, owed, lent, read)
    }

    /// docs/spec/runtime/kernel.yaml, Broken; docs/spec/storage/end.md, Failed
    pub(crate) fn asked_step<I, L, P>(
        &mut self,
        store: &EmbeddedStore,
        asked: Asked,
        owed: Owed<I>,
        lent: &mut L,
        read: impl FnOnce(&I, &mut L, &storage::Step<'_>) -> Result<P, StorageError>,
    ) -> Took<I, P> {
        let attempt = run(store, owed.input(), lent, read);
        self.finish(asked, owed, attempt)
    }

    /// docs/spec/runtime/kernel.yaml, Broken; docs/spec/storage/end.md, Failed
    pub(crate) fn own<P>(
        &mut self,
        store: &EmbeddedStore,
        asked: Asked,
        slot: &mut Owed<()>,
        read: impl FnOnce(&storage::Step<'_>) -> Result<P, StorageError>,
    ) -> Result<Result<P, Refusal>, Option<StorageError>> {
        let owed = std::mem::replace(slot, Owed::Fresh(()));
        match self.asked_step(store, asked, owed, &mut (), |(), (), step| read(step)) {
            Took::Landed((), answer) => Ok(Ok(answer)),
            Took::Owed(again) => {
                *slot = again;
                Err(None)
            }
            Took::Refused {
                owed: again,
                reason,
            } => {
                *slot = again;
                Ok(Err(reason))
            }
            Took::Answer(error) => Err(Some(error)),
            Took::Broke => Err(Some(StorageError::Ended)),
        }
    }

    /// docs/spec/storage/end.md, Failed
    pub(crate) fn held<P>(
        owned: Result<Result<P, Refusal>, Option<StorageError>>,
    ) -> Result<P, Option<StorageError>> {
        match owned {
            Ok(Ok(answer)) => Ok(answer),
            Ok(Err(reason)) => Err(Some(reason.error())),
            Err(unanswered) => Err(unanswered),
        }
    }

    /// docs/spec/storage/end.md, Failed
    fn asked<I, P>(&mut self, asked: Asked, owed: Owed<I>, error: StorageError) -> Took<I, P> {
        match asked {
            Asked::Somebody => Took::Answer(error),
            Asked::Nobody => self.owe(owed, error).map_or(Took::Broke, Took::Owed),
        }
    }

    /// docs/spec/storage/lifecycle.yaml, Owed
    pub(crate) fn read<P>(
        &mut self,
        store: &EmbeddedStore,
        slot: &mut Owed<()>,
        read: impl FnOnce(&storage::Step<'_>) -> Result<P, StorageError>,
    ) -> Option<P> {
        let owed = std::mem::replace(slot, Owed::Fresh(()));
        match self.step(store, owed, &mut (), |(), (), step| read(step)) {
            Took::Landed((), answer) => Some(answer),
            Took::Owed(owed) | Took::Refused { owed, .. } => {
                *slot = owed;
                None
            }
            Took::Answer(_) | Took::Broke => None,
        }
    }

    /// docs/spec/storage/lifecycle.yaml, Owed
    pub(crate) fn owe<I>(&mut self, owed: Owed<I>, error: StorageError) -> Option<Owed<I>> {
        // docs/spec/storage/end.md, Failed
        if !error.rereads() {
            self.fail(error.into());
            return None;
        }
        match owed.unread(error) {
            Ok(again) => {
                if let Owed::Again { first, .. } = &again {
                    self.noted(&Failure::from(first.clone()));
                }
                Some(again)
            }
            Err(first) => {
                self.fail(first.into());
                None
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Broken
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) fn noted(&mut self, failure: &Failure) {
        let failure = failure.clone();
        self.state = match std::mem::take(&mut self.state) {
            State::Sound => State::Unread(failure),
            State::Unread(first) => State::Broken(first),
            held => held,
        };
    }

    /// docs/spec/runtime/kernel.yaml, Broken, Owes
    pub(crate) fn turned(&mut self) -> Option<Failure> {
        match std::mem::take(&mut self.state) {
            State::Unread(failure) => Some(failure),
            held => {
                self.state = held;
                None
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Broken
    pub(crate) fn answer(&mut self, released: bool) -> Option<Failure> {
        match std::mem::take(&mut self.state) {
            State::Broken(failure) if released => {
                self.state = State::Unanswered(failure);
                None
            }
            State::Broken(failure) | State::Unanswered(failure) => Some(failure),
            held => {
                self.state = held;
                None
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Broken, Leased
    pub(crate) const fn broke(&self) -> bool {
        matches!(self.state, State::Broken(_) | State::Unanswered(_))
    }

    /// docs/spec/runtime/kernel.yaml, Owes
    pub(crate) const fn owed(&self) -> bool {
        matches!(self.state, State::Unanswered(_))
    }

    /// docs/spec/storage/close.md, Steps
    pub(crate) fn is(&self, failure: &Failure) -> bool {
        matches!(&self.state, State::Broken(held) | State::Unanswered(held) if held == failure)
    }

    /// docs/spec/runtime/kernel.yaml, Reopened; docs/spec/storage/close.md, Steps
    pub(crate) fn clear(&mut self) {
        self.state = State::Sound;
    }
}

/// docs/spec/runtime/kernel.yaml, Broken
#[derive(Default)]
pub(crate) struct Budgets {
    pub(crate) broken: Broken,
    pub(crate) slots: Slots,
}

/// docs/spec/storage/lifecycle.yaml, Owed
pub(crate) struct Slots {
    pub(crate) admit: Owed<()>,
    pub(crate) keep: Owed<()>,
    pub(crate) withheld: Owed<()>,
    pub(crate) turned: Owed<()>,
    pub(crate) linked: Owed<()>,
    pub(crate) present: Owed<()>,
    pub(crate) flush: Owed<()>,
    pub(crate) anchor: Owed<()>,
    pub(crate) unit: Owed<()>,
    pub(crate) posted: Owed<()>,
    pub(crate) found: Owed<()>,
    pub(crate) counted: Owed<()>,
    pub(crate) driven: Owed<()>,
    pub(crate) keys: Owed<()>,
    pub(crate) peer_offline: Owed<()>,
    pub(crate) peer_carry: Owed<()>,
    pub(crate) peer_turn: Owed<()>,
    pub(crate) peer_drain: Owed<()>,
    pub(crate) peer_report: Owed<()>,
    pub(crate) opened: Owed<()>,
    pub(crate) install: Owed<()>,
    pub(crate) hosted: Owed<()>,
    /// docs/spec/runtime/kernel.yaml, Decided
    pub(crate) handed: Owed<()>,
    /// docs/spec/mutations/online.yaml, Barrier
    pub(crate) low: Owed<()>,
    /// docs/spec/mutations/online.yaml, Barrier
    pub(crate) plain: Owed<()>,
    /// docs/spec/runtime/kernel.yaml, Mapped
    pub(crate) mapped: Owed<()>,
    /// docs/spec/runtime/kernel.yaml, Sessioned, Mapped
    pub(crate) watched: Owed<()>,
    pub(crate) stored: Owed<()>,
    pub(crate) file: Owed<()>,
    /// docs/spec/runtime/kernel.yaml, Slotted
    pub(crate) slot: Owed<()>,
    /// docs/spec/mutations/online.yaml, Woken
    pub(crate) woken: Owed<()>,
}

impl Default for Slots {
    fn default() -> Self {
        Self {
            admit: Owed::Fresh(()),
            keep: Owed::Fresh(()),
            withheld: Owed::Fresh(()),
            turned: Owed::Fresh(()),
            linked: Owed::Fresh(()),
            present: Owed::Fresh(()),
            flush: Owed::Fresh(()),
            anchor: Owed::Fresh(()),
            unit: Owed::Fresh(()),
            posted: Owed::Fresh(()),
            found: Owed::Fresh(()),
            counted: Owed::Fresh(()),
            driven: Owed::Fresh(()),
            keys: Owed::Fresh(()),
            peer_offline: Owed::Fresh(()),
            peer_carry: Owed::Fresh(()),
            peer_turn: Owed::Fresh(()),
            peer_drain: Owed::Fresh(()),
            peer_report: Owed::Fresh(()),
            opened: Owed::Fresh(()),
            install: Owed::Fresh(()),
            hosted: Owed::Fresh(()),
            handed: Owed::Fresh(()),
            low: Owed::Fresh(()),
            plain: Owed::Fresh(()),
            mapped: Owed::Fresh(()),
            watched: Owed::Fresh(()),
            stored: Owed::Fresh(()),
            file: Owed::Fresh(()),
            slot: Owed::Fresh(()),
            woken: Owed::Fresh(()),
        }
    }
}
