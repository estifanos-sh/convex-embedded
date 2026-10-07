use crate::engine::{Engine, Step};
use crate::Error;

/// Where the engine stands in its life: open to commits, closing toward the target its close
/// captured, or closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Open,
    /// The generation and offset of the log's end when close was called: every commit up to it
    /// is durable, and no commit lands past it.
    Closing {
        target: (u64, u64),
    },
    Closed,
}

/// How far maintenance lags the commits that called for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Pressure {
    None,
    /// The log reached half its backlog, or commits paid for work not yet done.
    Soft,
    /// The log passed its backlog: commits pay twice their pace until its fold catches up.
    Hard,
}

/// What the maintenance machine holds: its debt and extent, the log a crash would replay, and
/// the pressure they make.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Load {
    /// Work commits paid for that maintenance has not done.
    pub debt: u64,
    /// Bytes of fold and merge work under way or called for.
    pub extent: u64,
    /// Bytes of the current log.
    pub log: u64,
    pub pressure: Pressure,
    pub phase: Phase,
    /// The segments and merge outputs a fold may add to, at the store's depth.
    pub files: usize,
}

/// Why a host wakes the machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wake {
    /// A commit landed.
    Commit,
    /// The host's queue drained.
    Idle,
}

/// What the machine asks of the host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    None,
    /// Queue one step of `budget` at the tail of the store's jobs.
    Step {
        budget: usize,
    },
}

/// The engine's one maintenance state machine: it decides from its debt and extent, never a
/// timer, whether a host runs a step, and hands out at most one step at a time.
pub struct Maintenance<'e> {
    engine: &'e Engine,
}

impl<'e> Maintenance<'e> {
    pub(crate) fn new(engine: &'e Engine) -> Self {
        Self { engine }
    }

    pub fn read(&self) -> Result<Load, Error> {
        let state = self.engine.state()?;
        let backlog = self.engine.options().backlog;
        let log = state.log.size();
        let extent = Engine::pending(&state);
        let pressure = if log > backlog {
            Pressure::Hard
        } else if log >= backlog / 2 || (state.debt > 0 && extent > 0) {
            Pressure::Soft
        } else {
            Pressure::None
        };
        Ok(Load {
            debt: state.debt,
            extent,
            log,
            pressure,
            phase: state.phase,
            files: self.engine.bound(&state),
        })
    }

    /// Decides whether the host runs a step. A commit's wake while a step it handed out has not
    /// run answers `None`, so a host that queues each step at its queue's tail runs every job
    /// queued before it first. An idle host has no step queued, so its wake may take one even if
    /// a step handed out earlier was never run. A commit calls for a step under pressure; an idle host takes one while work is
    /// under way or called for, or while the log is worth folding.
    pub fn wake(&self, wake: Wake) -> Result<Next, Error> {
        let load = self.read()?;
        let backlog = self.engine.options().backlog;
        let most = usize::try_from(backlog / 16).unwrap_or(usize::MAX).max(1);
        let least = (most / 4).max(1);
        let closing = matches!(load.phase, Phase::Closing { .. });
        let due = match wake {
            _ if load.phase == Phase::Closed => false,
            _ if closing => true,
            Wake::Commit => load.pressure > Pressure::None,
            Wake::Idle => load.extent > 0 || load.log >= backlog / 8,
        };
        let mut state = self.engine.state()?;
        if !due || (state.stepping && wake == Wake::Commit) {
            return Ok(Next::None);
        }
        state.stepping = true;
        let budget = match wake {
            Wake::Idle => most,
            Wake::Commit => usize::try_from(load.debt)
                .unwrap_or(usize::MAX)
                .clamp(least, most),
        };
        Ok(Next::Step { budget })
    }

    /// One bounded step of at most about `budget` bytes of work.
    pub fn step(&self, budget: usize) -> Result<Step, Error> {
        let mut state = self.engine.state()?;
        self.engine.step_locked(&mut state, budget)
    }

    /// Steps until nothing is left to fold or merge, folding the log however small: the store an
    /// idle host's steps reach once its log is worth folding, for a test that needs it now.
    #[cfg(feature = "testkit")]
    pub fn drain(&self) -> Result<(), Error> {
        loop {
            let budget = match self.wake(Wake::Idle)? {
                Next::Step { budget } => budget,
                Next::None => 1,
            };
            let step = self.step(budget)?;
            if step.work == 0 && step.remaining == 0 {
                return Ok(());
            }
        }
    }

    /// Captures the log's end as the close target and makes every commit to it durable; later
    /// commits answer `Closing`, and steps drain the fold to the target. Answers the target.
    pub fn close(&self) -> Result<(u64, u64), Error> {
        let mut state = self.engine.state()?;
        Engine::close_capture(&mut state)
    }

    /// Captures the log's end as a fence target and returns once the log is synced to it; a
    /// fence waits behind no maintenance, since a step and a fence are each one job.
    pub fn fence(&self) -> Result<(u64, u64), Error> {
        let mut state = self.engine.state()?;
        let target = (state.manifest.generation, state.log.next());
        let synced = state.log.sync();
        if synced.is_err() {
            state.ended = true;
        }
        synced.map(|()| target)
    }
}
