use crate::Error;
use crate::engine::{Engine, Hide, STEP, State, Step};

/// docs/spec/storage/lsm.yaml, Woken
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
// docs/spec/storage/lifecycle.yaml, Engine
pub enum Phase {
    Open,
    /// docs/spec/storage/lsm.yaml, Woken
    Fenced {
        target: (u64, u64),
    },
    Closed,
}

/// docs/spec/storage/lifecycle.yaml, Maintained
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

/// docs/spec/storage/lsm.yaml, Woken; docs/spec/storage/maintenance.md, Debt
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Pressure {
    None,
    /// docs/spec/storage/lsm.yaml, Woken; docs/spec/storage/maintenance.md, Debt
    Soft,
    /// docs/spec/storage/lsm.yaml, Woken; docs/spec/storage/maintenance.md, Debt
    Hard,
}

/// docs/spec/storage/lsm.yaml, Woken; docs/spec/storage/maintenance.md, Debt
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Load {
    /// docs/spec/storage/lsm.yaml, Woken; docs/spec/storage/maintenance.md, Debt
    pub debt: u64,
    /// docs/spec/storage/lsm.yaml, Woken; docs/spec/storage/maintenance.md, Debt
    pub extent: u64,
    /// docs/spec/storage/lsm.yaml, Woken; docs/spec/storage/maintenance.md, Debt
    pub log: u64,
    pub pressure: Pressure,
    pub phase: Phase,
    /// docs/spec/storage/lsm.yaml, Bounded
    pub files: usize,
}

/// docs/spec/storage/lsm.yaml, Woken
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wake {
    /// docs/spec/storage/lsm.yaml, Woken
    Commit,
    /// docs/spec/storage/lsm.yaml, Woken
    Idle,
}

/// docs/spec/storage/lsm.yaml, Woken
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    None,
    /// docs/spec/storage/lsm.yaml, Woken
    Step {
        budget: usize,
    },
}

/// docs/spec/storage/maintenance.md, Machine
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
        let pressure = if Engine::backlog(state) > backlog {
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

    /// docs/spec/storage/maintenance.md, Called
    pub fn hidden(&self) -> Result<(), Error> {
        self.engine.state()?.hidden();
        Ok(())
    }

    /// docs/spec/storage/maintenance.md, Called, Unit
    pub fn called(&self) -> Result<bool, Error> {
        let state = self.engine.state()?;
        Ok(state.hide == Hide::Asked && Engine::idles(&state))
    }

    /// docs/spec/storage/lsm.yaml, Woken
    pub fn wake(&self, wake: Wake) -> Result<Next, Error> {
        let mut state = self.engine.state()?;
        let load = self.load(&state);
        let closing = matches!(load.phase, Phase::Fenced { .. });
        let due = match wake {
            _ if load.phase == Phase::Closed => false,
            _ if closing => true,
            Wake::Commit => load.pressure > Pressure::None,
            Wake::Idle => {
                load.extent > 0
                    || std::mem::replace(&mut state.hide, Hide::Unasked) == Hide::Asked
                        && self.engine.idled(&mut state)?
            }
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

    /// docs/spec/storage/maintenance.md, Bounded, Locks
    pub fn step(&self, budget: usize) -> Result<Step, Error> {
        self.engine.step(budget)
    }

    /// docs/spec/storage/close.md, Target, Steps; docs/spec/storage/maintenance.md, Close
    pub fn close(&self) -> Result<(u64, u64), Error> {
        let mut state = self.engine.state()?;
        self.engine.close_capture(&mut state)
    }
}
