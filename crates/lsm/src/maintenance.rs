use crate::Error;
use crate::engine::{Engine, Handed, Hide, Running, STEP, Step};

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
        let mut life = self.engine.life.borrow_mut();
        Ok(match life.running()? {
            Some((phase, running)) => self.load(phase, running),
            None => Load {
                debt: 0,
                extent: 0,
                log: 0,
                pressure: Pressure::None,
                phase: Phase::Closed,
                files: self.engine.bound(),
            },
        })
    }

    fn load(&self, phase: Phase, running: &Running) -> Load {
        let backlog = self.engine.options().backlog;
        let extent = self.engine.pending(phase, running);
        let pressure = if Engine::backlog(running) > backlog {
            Pressure::Hard
        } else if (running.debt > 0 && extent > 0) || Engine::clearing(phase, running) {
            Pressure::Soft
        } else {
            Pressure::None
        };
        Load {
            debt: running.debt,
            extent,
            log: running.log.size(),
            pressure,
            phase,
            files: self.engine.bound(),
        }
    }

    /// docs/spec/storage/maintenance.md, Called
    pub fn hidden(&self) -> Result<(), Error> {
        let mut life = self.engine.life.borrow_mut();
        if let Some((_, running)) = life.running()?
            && !running.live.is_empty()
        {
            running.hide = Hide::Asked;
        }
        Ok(())
    }

    /// docs/spec/storage/maintenance.md, Called, Unit
    pub fn called(&self) -> Result<bool, Error> {
        let mut life = self.engine.life.borrow_mut();
        Ok(matches!(life.running()?, Some((phase, running))
            if running.hide == Hide::Asked && Engine::idles(phase, running)))
    }

    /// docs/spec/storage/lsm.yaml, Woken
    pub fn wake(&self, wake: Wake) -> Result<Next, Error> {
        let mut life = self.engine.life.borrow_mut();
        let Some((phase, running)) = life.running()? else {
            return Ok(Next::None);
        };
        let load = self.load(phase, running);
        let due = phase != Phase::Open
            || match wake {
                Wake::Commit => load.pressure > Pressure::None,
                Wake::Idle => {
                    load.extent > 0
                        || std::mem::replace(&mut running.hide, Hide::Unasked) == Hide::Asked
                            && self.engine.idled(phase, running)?
                }
            };
        if !due || (running.asked.step == Handed::Handed && wake == Wake::Commit) {
            return Ok(Next::None);
        }
        running.asked.step = Handed::Handed;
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
        self.engine.close_capture()
    }
}
