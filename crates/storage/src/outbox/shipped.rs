#![expect(clippy::unused_self, reason = "docs/engineering/shape.yaml, Types")]

use super::file::Taken;

#[derive(Default)]
pub(super) struct Probe {}

#[derive(Default)]
pub(super) struct Count {}

impl Count {
    pub(super) const fn add(&self, _: u64) {}

    pub(super) const fn get(&self) -> u64 {
        0
    }
}

pub(super) struct Phase;

impl Phase {
    pub(super) const fn enter(_: &'static str) -> Self {
        Self
    }
}

impl Drop for Phase {
    fn drop(&mut self) {}
}

pub(super) const fn grown(_: &mut Vec<u8>, _: usize) {}

impl Probe {
    pub(super) const fn naming() {}

    pub(super) const fn sought(&self) {}

    pub(super) const fn begun(&mut self, _: u64) {}

    pub(super) const fn late(&mut self, _: u64) {}

    pub(super) const fn taken(&mut self, _: Taken<'_>) {}

    pub(super) const fn unwatch(&mut self) {}

    pub(super) const fn unstaged(&mut self) -> bool {
        false
    }

    pub(super) const fn uncut(&self) -> bool {
        false
    }

    pub(super) const fn tear(&mut self, _: &dyn lsm::File, _: u64, _: u64) -> bool {
        false
    }

    pub(super) const fn faulted(&mut self, _: &dyn lsm::File, _: u64, _: u64) -> bool {
        false
    }
}
