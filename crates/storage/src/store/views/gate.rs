use super::maintenance::StoreJob;
use super::scoped;

scoped! {
    /// The store's write path held for one author: while the gate stands, every job handed to
    /// [`Gate::run`] waits, in order, until [`Gate::delete`] runs it. A device mutation holds it
    /// for its run, so the replication client's jobs land before or after the run and never
    /// between its reads.
    Gate
}

impl Gate<'_> {
    /// Puts the gate up; one already standing keeps the jobs it holds.
    pub fn write(&self) {
        self.store.gate.lock().get_or_insert_with(Vec::new);
    }

    /// Takes the gate down and runs the jobs it held, in the order they came.
    pub fn delete(&self) {
        let held = self.store.gate.lock().take();
        for job in held.into_iter().flatten() {
            job(self.store);
        }
    }

    /// Runs `job` now, or once the gate standing is taken down.
    pub fn run(&self, job: StoreJob) {
        let mut gate = self.store.gate.lock();
        if let Some(held) = gate.as_mut() {
            held.push(job);
            return;
        }
        drop(gate);
        job(self.store);
    }
}
