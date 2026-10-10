use super::maintenance::StoreJob;
use super::scoped;

scoped! {
    /// The store's write path held for its authors: while any holds the gate, every job handed
    /// to [`Gate::run`] waits, in order, until the last holder's [`Gate::delete`] runs it. A
    /// device mutation holds it for its run, so the replication client's jobs land before or
    /// after the run and never between its reads, however the runs overlap.
    Gate
}

/// The gate's holders, and the jobs it holds while any stand.
#[derive(Default)]
pub(crate) struct Held {
    holders: usize,
    jobs: Vec<StoreJob>,
}

impl Held {
    /// Whether a device mutation's run holds the gate.
    pub(crate) const fn held(&self) -> bool {
        self.holders > 0
    }
}

impl Gate<'_> {
    /// Adds a holder.
    pub fn write(&self) {
        self.store.gate.lock().holders += 1;
    }

    /// Removes a holder; the last one out runs the jobs the gate held, in the order they came,
    /// and ends the runs' hold on the fields they hydrated.
    pub fn delete(&self) {
        let jobs = {
            let mut gate = self.store.gate.lock();
            gate.holders = gate.holders.saturating_sub(1);
            if gate.holders > 0 {
                return;
            }
            std::mem::take(&mut gate.jobs)
        };
        for job in jobs {
            job(self.store);
        }
        self.store.read(|_| ());
    }

    /// Runs `job` now, or once the last holder leaves.
    pub fn run(&self, job: StoreJob) {
        let mut gate = self.store.gate.lock();
        if gate.holders > 0 {
            gate.jobs.push(job);
            return;
        }
        drop(gate);
        job(self.store);
    }
}
