//! The application's calls: which may run now, in what order, and where the store stands while
//! they do (sans-IO §2.2, lane P4a). Their handlers run on the host until lane Q moves them into
//! the core; the core decides when a call may begin and the host ends it. An exclusive call (a
//! write, or anything that moves the store) runs alone, in the order it arrived; a shared one (a
//! query) runs beside every other. A call that needs the store in a partition waits for the host
//! to enter it, so a call never runs against the identity it was not made as.

use std::collections::{BTreeSet, VecDeque};

use binding::{CoreAnswer, CoreInput, Stand};

use crate::outbox::Outbox;

struct Standing {
    key: String,
    token: Option<String>,
}

struct Waiting {
    call: u32,
    exclusive: bool,
    stand: Stand,
}

#[derive(Default)]
pub(crate) struct Calls {
    stands: Option<Standing>,
    /// How many times the store has moved to another partition: a shared call that spans a move
    /// read two partitions and runs again.
    moves: u32,
    /// Calls whose partition the store is not in, until the host enters it.
    blocked: Vec<Waiting>,
    /// Exclusive calls whose partition holds, in arrival order, for the one running.
    queued: VecDeque<Waiting>,
    exclusive: Option<u32>,
    shared: BTreeSet<u32>,
}

impl Calls {
    /// Takes one of the host's inputs that concerns the calls; any other is not theirs. A call
    /// after the store began to close is refused: what the application asked before it still runs.
    pub(crate) fn take(&mut self, input: CoreInput, open: bool, outbox: &mut Outbox) {
        match input {
            CoreInput::Call {
                call,
                exclusive,
                stand,
            } => {
                if open {
                    self.arrive(
                        Waiting {
                            call,
                            exclusive,
                            stand,
                        },
                        outbox,
                    );
                } else {
                    outbox.settle(call, ended());
                }
            }
            CoreInput::Done { call } => {
                if self.exclusive == Some(call) {
                    self.exclusive = None;
                } else {
                    self.shared.remove(&call);
                }
            }
            CoreInput::Abandon { call } => {
                self.shared.remove(&call);
                if let Some(at) = self
                    .blocked
                    .iter()
                    .position(|waiting| waiting.call == call && !waiting.exclusive)
                {
                    self.blocked.remove(at);
                }
            }
            CoreInput::Enter { call, key, token } => {
                self.enter(key, token, outbox);
                outbox.settle(call, CoreAnswer::Done);
            }
            _ => {}
        }
    }

    /// Grants the exclusive call whose turn it is, and, once the store is closing and nothing
    /// holds it, refuses the calls still waiting for a partition that nothing can now enter.
    pub(crate) fn serve(&mut self, open: bool, outbox: &mut Outbox) {
        while self.exclusive.is_none() {
            let Some(waiting) = self.queued.pop_front() else {
                break;
            };
            if self.serves(&waiting.stand) {
                self.exclusive = Some(waiting.call);
                outbox.settle(waiting.call, self.granted());
            } else if matches!(waiting.stand, Stand::Partition { .. }) {
                outbox.settle(waiting.call, CoreAnswer::Left);
            } else {
                self.blocked.push(waiting);
            }
        }
        if !open && self.exclusive.is_none() && self.queued.is_empty() {
            for waiting in self.blocked.drain(..) {
                outbox.settle(waiting.call, ended());
            }
        }
    }

    /// Whether no exclusive call runs or waits its turn: the store may close.
    pub(crate) fn quiet(&self) -> bool {
        self.exclusive.is_none() && self.queued.is_empty() && self.blocked.is_empty()
    }

    /// Whether no exclusive call runs: work of the core's own may take the store alone.
    pub(crate) const fn alone(&self) -> bool {
        self.exclusive.is_none()
    }

    /// The partition the store stands in, once the host entered one.
    pub(crate) fn partition(&self) -> Option<&str> {
        self.stands.as_ref().map(|standing| standing.key.as_str())
    }

    pub(crate) fn serves(&self, stand: &Stand) -> bool {
        match stand {
            Stand::Any => true,
            Stand::Identity { token } => self
                .stands
                .as_ref()
                .is_some_and(|standing| standing.token == *token),
            Stand::Partition { key } => self
                .stands
                .as_ref()
                .is_some_and(|standing| standing.key == *key),
        }
    }

    /// The partition the store stands in, once the host entered one.
    pub(crate) fn key(&self) -> Option<&str> {
        self.stands.as_ref().map(|standing| standing.key.as_str())
    }

    pub(crate) const fn moves(&self) -> u32 {
        self.moves
    }

    fn granted(&self) -> CoreAnswer {
        CoreAnswer::Granted { moves: self.moves }
    }

    fn arrive(&mut self, waiting: Waiting, outbox: &mut Outbox) {
        if !self.serves(&waiting.stand) {
            if matches!(waiting.stand, Stand::Partition { .. }) {
                outbox.settle(waiting.call, CoreAnswer::Left);
            } else {
                self.blocked.push(waiting);
            }
        } else if waiting.exclusive {
            self.queued.push_back(waiting);
        } else {
            self.shared.insert(waiting.call);
            outbox.settle(waiting.call, self.granted());
        }
    }

    fn enter(&mut self, key: String, token: Option<String>, outbox: &mut Outbox) {
        if self
            .stands
            .as_ref()
            .is_some_and(|standing| standing.key != key)
        {
            self.moves = self.moves.wrapping_add(1);
        }
        self.stands = Some(Standing { key, token });
        for waiting in std::mem::take(&mut self.blocked) {
            self.arrive(waiting, outbox);
        }
    }
}

#[cold]
#[inline(never)]
fn ended() -> CoreAnswer {
    crate::failed(&binding::Failure::from(storage::StorageError::Ended))
}
