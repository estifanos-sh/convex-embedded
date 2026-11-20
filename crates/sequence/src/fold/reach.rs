use std::sync::Arc;

use rustc_hash::FxHashMap;

use crate::op::Path;

use super::rows::NONE;

struct Set {
    paths: Arc<[Path]>,
    rows: u32,
}

/// The texts and lists each row reached, in path order. A row names one of the distinct path
/// sets by its slot, so the rows of one text share a single set; a set no row names is freed.
#[derive(Default)]
pub(super) struct Reach {
    of: Vec<u32>,
    sets: Vec<Set>,
    index: FxHashMap<Arc<[Path]>, u32>,
    free: Vec<u32>,
}

impl Reach {
    pub(super) fn get(&self, row: u32) -> &[Path] {
        match self.of.get(row as usize).copied() {
            Some(set) if set != NONE => self
                .sets
                .get(set as usize)
                .map_or(&[], |held| &held.paths[..]),
            _ => &[],
        }
    }

    pub(super) fn add(&mut self, row: u32, path: &Path) {
        let held = self.get(row);
        let Err(at) = held.binary_search(path) else {
            return;
        };
        let mut paths = Vec::with_capacity(held.len() + 1);
        paths.extend_from_slice(&held[..at]);
        paths.push(path.clone());
        paths.extend_from_slice(&held[at..]);
        let set = self.intern(paths);
        self.name(row, set);
    }

    pub(super) fn take(&mut self, row: u32) -> Vec<Path> {
        let paths = self.get(row).to_vec();
        self.name(row, NONE);
        paths
    }

    pub(super) fn retain(&mut self, keep: &dyn Fn(u32) -> bool) {
        for (row, at) in (0u32..).zip(0..self.of.len()) {
            if self.of[at] != NONE && !keep(row) {
                self.name(row, NONE);
            }
        }
    }

    fn intern(&mut self, paths: Vec<Path>) -> u32 {
        if let Some(set) = self.index.get(&paths[..]) {
            return *set;
        }
        let paths: Arc<[Path]> = Arc::from(paths);
        let held = Set {
            paths: Arc::clone(&paths),
            rows: 0,
        };
        let set = if let Some(set) = self.free.pop() {
            self.sets[set as usize] = held;
            set
        } else {
            self.sets.push(held);
            u32::try_from(self.sets.len() - 1).unwrap_or(NONE)
        };
        self.index.insert(paths, set);
        set
    }

    fn name(&mut self, row: u32, set: u32) {
        let at = row as usize;
        if self.of.len() <= at {
            if set == NONE {
                return;
            }
            self.of.resize(at + 1, NONE);
        }
        let was = std::mem::replace(&mut self.of[at], set);
        if was == set {
            return;
        }
        if let Some(held) = self.sets.get_mut(set as usize) {
            held.rows += 1;
        }
        if let Some(held) = self.sets.get_mut(was as usize) {
            held.rows -= 1;
            if held.rows == 0 {
                let paths = std::mem::replace(&mut held.paths, Arc::from([]));
                self.index.remove(&paths);
                self.free.push(was);
            }
        }
    }
}
