//! The application's calls: which may run now, in what order, and where the store stands while
//! they do (sans-IO §2.2, lane P4a). Their handlers run on the host until lane Q moves them into
//! the core; the core decides when a call may begin and the host ends it. An exclusive call (a
//! write, or anything that moves the store) runs alone, in the order it arrived; a shared one (a
//! query) runs beside every other. A call made as a token provider waits until the core admits
//! the identity that provider names, so a call never runs against an identity it was not made as.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use binding::{CoreAnswer, CoreInput, Stand};
use value::Value;

use crate::outbox::Outbox;

/// Where the store stands: the partition it holds, and the identity that partition was accepted for.
pub(crate) struct Standing {
    pub(crate) key: String,
    pub(crate) identity: Option<Value>,
}

/// Whether the identity a token provider names is admitted: its calls wait for it, run, or are
/// refused offline.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Gate {
    Waiting,
    Admitted,
    Offline,
}

enum Verdict {
    Serve,
    Wait,
    Left,
    Offline,
}

struct Waiting {
    call: u32,
    exclusive: bool,
    stand: Stand,
}

pub(crate) struct Calls {
    stands: Standing,
    /// How many times the store has moved to another partition: a shared call that spans a move
    /// read two partitions and runs again.
    moves: u32,
    gates: BTreeMap<u32, Gate>,
    /// Calls whose provider's identity is not admitted yet.
    blocked: Vec<Waiting>,
    /// Exclusive calls whose partition holds, in arrival order, for the one running.
    queued: VecDeque<Waiting>,
    exclusive: Option<u32>,
    shared: BTreeSet<u32>,
}

impl Calls {
    pub(crate) const fn new(stands: Standing) -> Self {
        Self {
            stands,
            moves: 0,
            gates: BTreeMap::new(),
            blocked: Vec::new(),
            queued: VecDeque::new(),
            exclusive: None,
            shared: BTreeSet::new(),
        }
    }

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
            match self.verdict(&waiting.stand) {
                Verdict::Serve => {
                    self.exclusive = Some(waiting.call);
                    outbox.settle(waiting.call, self.granted());
                }
                Verdict::Wait => self.blocked.push(waiting),
                Verdict::Left => outbox.settle(waiting.call, CoreAnswer::Left),
                Verdict::Offline => outbox.settle(waiting.call, offline()),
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

    /// The partition the store stands in.
    pub(crate) fn partition(&self) -> &str {
        self.stands.key.as_str()
    }

    /// Lets go of every call: the core is freed without them.
    pub(crate) fn clear(&mut self) {
        self.blocked.clear();
        self.queued.clear();
        self.exclusive = None;
        self.shared.clear();
    }

    /// Whether an exclusive call is granted and not yet done: nothing may move the store under it.
    pub(crate) const fn exclusive_busy(&self) -> bool {
        self.exclusive.is_some()
    }

    pub(crate) fn serves(&self, stand: &Stand) -> bool {
        matches!(self.verdict(stand), Verdict::Serve)
    }

    pub(crate) const fn moves(&self) -> u32 {
        self.moves
    }

    pub(crate) const fn standing(&self) -> &Standing {
        &self.stands
    }

    /// The identity the store stands in, as the partition it holds was accepted for.
    pub(crate) fn identity(&self) -> Option<Value> {
        self.stands.identity.clone()
    }

    /// The store stands in `stands`; whether that is another partition than it stood in.
    pub(crate) fn stood(&mut self, stands: Standing) -> bool {
        let moved = self.stands.key != stands.key;
        if moved {
            self.moves = self.moves.wrapping_add(1);
        }
        self.stands = stands;
        moved
    }

    /// Sets whether `provider`'s identity is admitted, and lets the calls waiting on it begin or
    /// be refused.
    pub(crate) fn gate(&mut self, provider: u32, gate: Gate, outbox: &mut Outbox) {
        self.gates.insert(provider, gate);
        if gate == Gate::Waiting {
            return;
        }
        for waiting in std::mem::take(&mut self.blocked) {
            self.arrive(waiting, outbox);
        }
    }

    /// `provider` is gone: what waited on it is judged again, and is left.
    pub(crate) fn forget(&mut self, provider: u32, outbox: &mut Outbox) {
        self.gates.remove(&provider);
        for waiting in std::mem::take(&mut self.blocked) {
            self.arrive(waiting, outbox);
        }
    }

    /// `old` is replaced by `new`: what waited on one waits on the other.
    pub(crate) fn replace(&mut self, old: u32, new: u32) {
        self.gates.remove(&old);
        for waiting in self.blocked.iter_mut().chain(self.queued.iter_mut()) {
            if let Stand::Provider { provider } = &mut waiting.stand {
                if *provider == old {
                    *provider = new;
                }
            }
        }
    }

    fn verdict(&self, stand: &Stand) -> Verdict {
        match stand {
            Stand::Any => Verdict::Serve,
            Stand::Provider { provider } => match self.gates.get(provider) {
                Some(Gate::Admitted) => Verdict::Serve,
                Some(Gate::Waiting) => Verdict::Wait,
                Some(Gate::Offline) => Verdict::Offline,
                None => Verdict::Left,
            },
            Stand::Partition { key } => {
                if self.stands.key == *key {
                    Verdict::Serve
                } else {
                    Verdict::Left
                }
            }
        }
    }

    fn granted(&self) -> CoreAnswer {
        CoreAnswer::Granted {
            moves: self.moves,
            identity: self.identity(),
        }
    }

    fn arrive(&mut self, waiting: Waiting, outbox: &mut Outbox) {
        match self.verdict(&waiting.stand) {
            Verdict::Serve if waiting.exclusive => self.queued.push_back(waiting),
            Verdict::Serve => {
                self.shared.insert(waiting.call);
                outbox.settle(waiting.call, self.granted());
            }
            Verdict::Wait => self.blocked.push(waiting),
            Verdict::Left => outbox.settle(waiting.call, CoreAnswer::Left),
            Verdict::Offline => outbox.settle(waiting.call, offline()),
        }
    }
}

#[cold]
#[inline(never)]
fn ended() -> CoreAnswer {
    crate::failed(&binding::Failure::from(storage::StorageError::Ended))
}

/// A call made as a provider naming an identity this device has not accepted, with no deployment
/// configured to accept it, is refused as any work that needs the deployment is.
#[cold]
#[inline(never)]
pub(crate) fn offline() -> CoreAnswer {
    crate::failed(&binding::Failure(
        "[convex-embedded:EMBEDDED_OFFLINE] The token provider names an identity this device has not accepted, and no deployment is configured to accept it."
            .to_owned(),
    ))
}
