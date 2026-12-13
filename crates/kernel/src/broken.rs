//! docs/spec/runtime/kernel.yaml, Broken

use binding::Failure;
use storage::StorageError;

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
    Reread(Failure),
    Broken(Failure),
    Unanswered(Failure),
}

impl Broken {
    /// docs/spec/runtime/kernel.yaml, Broken
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) fn fail(&mut self, failure: Failure) {
        if matches!(
            self.state,
            State::Sound | State::Unread(_) | State::Reread(_)
        ) {
            self.state = State::Broken(failure);
        }
    }

    /// docs/spec/runtime/kernel.yaml, Broken; docs/spec/storage/end.md, Failed
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) fn unread(&mut self, error: StorageError) {
        if !error.rereads() {
            return self.fail(error.into());
        }
        self.reread(error.into());
    }

    /// docs/spec/runtime/kernel.yaml, Broken, Leased; docs/spec/storage/end.md, Failed
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) fn reread(&mut self, failure: Failure) {
        self.state = match std::mem::take(&mut self.state) {
            State::Sound => State::Unread(failure),
            State::Reread(first) => State::Broken(first),
            held => held,
        };
    }

    /// docs/spec/runtime/kernel.yaml, Broken, Owes
    pub(crate) fn turned(&mut self) -> Option<Failure> {
        match std::mem::take(&mut self.state) {
            State::Unread(failure) => {
                self.state = State::Reread(failure.clone());
                Some(failure)
            }
            State::Reread(_) => None,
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
