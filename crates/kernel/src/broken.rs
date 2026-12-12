//! docs/spec/runtime/kernel.yaml, Broken

use binding::Failure;

/// docs/spec/runtime/kernel.yaml, Broken
#[derive(Default)]
pub(crate) struct Broken {
    state: State,
}

#[derive(Default)]
enum State {
    #[default]
    Sound,
    Broken(Failure),
}

impl Broken {
    /// docs/spec/runtime/kernel.yaml, Broken
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) fn fail(&mut self, failure: Failure) {
        if matches!(self.state, State::Sound) {
            self.state = State::Broken(failure);
        }
    }

    /// docs/spec/storage/close.md, Steps
    pub(crate) fn is(&self, failure: &Failure) -> bool {
        matches!(&self.state, State::Broken(held) if held == failure)
    }

    /// docs/spec/runtime/kernel.yaml, Reopened; docs/spec/storage/close.md, Steps
    pub(crate) fn clear(&mut self) {
        self.state = State::Sound;
    }

    /// docs/spec/runtime/kernel.yaml, Broken
    pub(crate) fn take(&mut self) -> Option<Failure> {
        match std::mem::take(&mut self.state) {
            State::Sound => None,
            State::Broken(failure) => Some(failure),
        }
    }
}
