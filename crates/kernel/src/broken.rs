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

/// docs/spec/runtime/kernel.yaml, Broken
#[must_use]
pub(crate) enum Took<I, P> {
    Landed(I, P),
    Owed(Owed<I>),
    Broke,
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

    /// docs/spec/runtime/kernel.yaml, Broken; docs/spec/storage/end.md, Failed
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) fn unread(&mut self, error: StorageError) {
        self.noted(Err(error));
    }

    /// docs/spec/runtime/kernel.yaml, Broken, Owes; docs/spec/storage/lifecycle.yaml, Owed
    pub(crate) fn step<I, L, P>(
        &mut self,
        store: &EmbeddedStore,
        owed: Owed<I>,
        lent: &mut L,
        read: impl FnOnce(&I, &mut L, &storage::Step<'_>) -> Result<P, StorageError>,
    ) -> Took<I, P> {
        let mut read = Some(read);
        let mut answer = None;
        let exit = store.step(&mut |step| {
            if let Some(read) = read.take() {
                answer = Some(read(owed.input(), lent, step)?);
            }
            Ok(())
        });
        match exit.and_then(|()| answer.ok_or(StorageError::Ended)) {
            Ok(answer) => Took::Landed(owed.into_input(), answer),
            Err(error) => self.owe(owed, error).map_or(Took::Broke, Took::Owed),
        }
    }

    /// docs/spec/storage/lifecycle.yaml, Owed
    pub(crate) fn read<P>(
        &mut self,
        store: &EmbeddedStore,
        slot: &mut Owed<()>,
        read: impl FnOnce(&EmbeddedStore) -> Result<P, StorageError>,
    ) -> Option<P> {
        let answer = read(store);
        self.slot(slot, answer)
    }

    pub(crate) fn slot<P>(
        &mut self,
        slot: &mut Owed<()>,
        answer: Result<P, StorageError>,
    ) -> Option<P> {
        let owed = std::mem::replace(slot, Owed::Fresh(()));
        match answer {
            Ok(answer) => Some(answer),
            Err(error) => {
                if let Some(again) = self.owe(owed, error) {
                    *slot = again;
                }
                None
            }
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
                    self.noted(Ok(first));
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
    fn noted(&mut self, error: Result<&StorageError, StorageError>) {
        let failure = match error {
            Ok(first) => Failure::from(first.clone()),
            Err(error) if error.rereads() => Failure::from(error),
            Err(error) => return self.fail(error.into()),
        };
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
