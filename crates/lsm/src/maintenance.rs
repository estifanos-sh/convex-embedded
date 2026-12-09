use crate::Error;
use crate::engine::{Engine, STEP, State, Step};

/// Where the engine stands in its life: open to commits, closing toward the target its close
/// captured, or closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
// docs/spec/storage/lifecycle.yaml, Engine
pub enum Phase {
    Open,
    /// The generation and offset of the log's end when close was called: every commit up to it
    /// is durable, and no commit lands past it.
    Fenced {
        target: (u64, u64),
    },
    Closed,
}

/// docs/spec/storage/close.md, Terminal; docs/spec/storage/end.md, Failed
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stage {
    Open,
    Fenced { target: (u64, u64) },
    Closed,
    Ended,
}

impl Stage {
    const fn phase(self) -> Phase {
        match self {
            Self::Open => Phase::Open,
            Self::Fenced { target } => Phase::Fenced { target },
            Self::Closed | Self::Ended => Phase::Closed,
        }
    }
}

/// How far maintenance lags the commits that called for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Pressure {
    None,
    /// Commits owe work under way or called for that steps have not yet done.
    Soft,
    /// The log passed its backlog: the work owed is all due, and a commit pays its share of the
    /// frozen log's fold at once while that fold is owed.
    Hard,
}

/// What the maintenance machine holds: its debt and extent, the log a crash would replay, and
/// the pressure they make.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Load {
    /// Work commits accrued that maintenance has not done.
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
        Ok(self.load(&state))
    }

    fn load(&self, state: &State) -> Load {
        let backlog = self.engine.options().backlog;
        let log = state.log.size();
        let extent = self.engine.pending(state);
        let pressure = if log > backlog {
            Pressure::Hard
        } else if (state.debt > 0 && extent > 0) || Engine::clearing(state) {
            Pressure::Soft
        } else {
            Pressure::None
        };
        Load {
            debt: state.debt,
            extent,
            log,
            pressure,
            phase: state.stage.phase(),
            files: self.engine.bound(state),
        }
    }

    /// Decides whether the host runs a step. A commit's wake while a step it handed out has not
    /// run answers `None`, so a host that queues each step at its queue's tail runs every job
    /// queued before it first. An idle host has no step queued, so its wake may take one even if
    /// a step handed out earlier was never run. A commit calls for a step under pressure; an idle host takes one only while work is
    /// under way or called for: idleness finishes work already owed and never creates any
    /// (docs/spec/storage/maintenance.md, Called).
    pub fn wake(&self, wake: Wake) -> Result<Next, Error> {
        let mut state = self.engine.state()?;
        let load = self.load(&state);
        let closing = matches!(load.phase, Phase::Fenced { .. });
        let due = match wake {
            _ if load.phase == Phase::Closed => false,
            _ if closing => true,
            Wake::Commit => load.pressure > Pressure::None,
            Wake::Idle => load.extent > 0,
        };
        if !due || (state.asked.handed() && wake == Wake::Commit) {
            return Ok(Next::None);
        }
        state.asked = state.asked.hand();
        let budget = match wake {
            Wake::Idle => STEP,
            Wake::Commit => usize::try_from(load.debt)
                .unwrap_or(usize::MAX)
                .clamp(1, STEP),
        };
        Ok(Next::Step { budget })
    }

    /// One bounded step of about `budget` bytes of work, or of the debt when that is more, up to
    /// the most a step does. Steps run one at a time; a step holds the engine's state only to
    /// read what it slices and to publish what it finished, so a commit, a read or a wake beside
    /// it waits on a publish at most.
    pub fn step(&self, budget: usize) -> Result<Step, Error> {
        self.engine.step(budget)
    }

    /// Captures the log's end as the close target and makes every commit to it durable; later
    /// commits answer `Fenced`, and steps drain the fold to the target and finish the merges
    /// under way. Answers the target.
    pub fn close(&self) -> Result<(u64, u64), Error> {
        let mut state = self.engine.state()?;
        self.engine.close_capture(&mut state)
    }
}
