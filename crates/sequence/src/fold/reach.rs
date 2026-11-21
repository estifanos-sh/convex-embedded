use std::collections::{BTreeMap, BTreeSet};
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
/// A row's first path interns its set at once; a row gaining another is open, its set its own,
/// until `seal` interns it once: a record reaching `k` containers costs O(k log k), never a copy
/// and hash of its set per op.
#[derive(Default)]
pub(super) struct Reach {
    of: Vec<u32>,
    sets: Vec<Set>,
    index: FxHashMap<Arc<[Path]>, u32>,
    free: Vec<u32>,
    open: BTreeMap<u32, BTreeSet<Path>>,
}

impl Reach {
    pub(super) fn get(&self, row: u32) -> impl Iterator<Item = &Path> {
        let open = self.open.get(&row);
        let held = if open.is_some() {
            &[][..]
        } else {
            self.held(row)
        };
        held.iter().chain(open.into_iter().flatten())
    }

    pub(super) fn add(&mut self, row: u32, path: &Path) {
        if let Some(open) = self.open.get_mut(&row) {
            if !open.contains(path) {
                open.insert(path.clone());
            }
            return;
        }
        let held = self.held(row);
        if held.binary_search(path).is_ok() {
            return;
        }
        if held.is_empty() {
            let set = self.intern(vec![path.clone()]);
            self.name(row, set);
            return;
        }
        let mut open: BTreeSet<Path> = held.iter().cloned().collect();
        open.insert(path.clone());
        self.open.insert(row, open);
    }

    pub(super) fn seal(&mut self) {
        for (row, open) in std::mem::take(&mut self.open) {
            let set = self.intern(open.into_iter().collect());
            self.name(row, set);
        }
    }

    pub(super) fn take(&mut self, row: u32) -> Vec<Path> {
        let paths = match self.open.remove(&row) {
            Some(open) => open.into_iter().collect(),
            None => self.held(row).to_vec(),
        };
        self.name(row, NONE);
        paths
    }

    pub(super) fn retain(&mut self, keep: &dyn Fn(u32) -> bool) {
        self.open.retain(|row, _| keep(*row));
        for (row, at) in (0u32..).zip(0..self.of.len()) {
            if self.of[at] != NONE && !keep(row) {
                self.name(row, NONE);
            }
        }
    }

    fn held(&self, row: u32) -> &[Path] {
        match self.of.get(row as usize).copied() {
            Some(set) if set != NONE => self
                .sets
                .get(set as usize)
                .map_or(&[], |held| &held.paths[..]),
            _ => &[],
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
