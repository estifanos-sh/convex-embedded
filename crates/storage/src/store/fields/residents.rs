//! docs/spec/fields/log.yaml

use std::collections::BTreeSet;

use rustc_hash::{FxHashMap, FxHashSet};
use sequence::fold::Fold;

use super::placed;
use crate::keyspace::fields::FieldPlace;
use crate::types::RemoteMember;

#[derive(Default)]
pub(crate) struct Residents {
    pub(super) folds: FxHashMap<Vec<u8>, Fold>,
    pub(super) touched: FxHashSet<Vec<u8>>,
    pub(super) written: FxHashSet<Vec<u8>>,
    pub(super) answering: FxHashSet<Vec<u8>>,
    pub(super) wanted: FxHashSet<FieldPlace>,
    /// docs/spec/sync/peers.yaml, Offered
    pub(in crate::store) roomed: placed::Offered,
    pub(super) changed: FxHashSet<FieldPlace>,
    pub(super) left: FxHashSet<FieldPlace>,
    /// docs/spec/fields/log.yaml, Unlisted
    unlisted: FxHashMap<RemoteMember, i64>,
    unlisting: BTreeSet<(i64, RemoteMember)>,
    /// docs/spec/storage/fields/cost.md, Resident
    pub(super) reading: FxHashSet<Vec<u8>>,
    pub(super) named: FxHashSet<Vec<u8>>,
    pub(super) shadows: FxHashMap<Vec<u8>, Shadow>,
}

/// docs/spec/mutations/revisions.yaml, Shown
pub(super) struct Shadow {
    pub(super) from: u64,
    pub(super) limit: u64,
    pub(super) fold: Fold,
}

impl Residents {
    pub(in crate::store) fn clear(&mut self) {
        self.folds.clear();
        self.shadows.clear();
        self.touched.clear();
        self.written.clear();
        self.answering.clear();
    }

    pub(crate) fn resident(&self) -> usize {
        self.folds.len()
    }

    pub(crate) fn reads(&self) -> usize {
        self.reading.len()
    }

    /// docs/spec/storage/end.md, Failed
    pub(crate) fn told(&mut self) {
        self.changed.clear();
        self.left.clear();
    }

    pub(in crate::store) fn forget(&mut self) {
        self.clear();
        self.unlisted.clear();
        self.unlisting.clear();
    }

    pub(super) fn unlist(&mut self, member: RemoteMember, at: i64) {
        match self.unlisted.get(&member) {
            Some(held) if *held >= at => return,
            Some(held) => {
                self.unlisting.remove(&(*held, member.clone()));
            }
            None => {}
        }
        self.unlisting.insert((at, member.clone()));
        self.unlisted.insert(member, at);
    }

    pub(super) fn unlisted_through(&self, through: i64) -> Vec<(i64, RemoteMember)> {
        let end = (
            through.saturating_add(1),
            RemoteMember {
                table: String::new(),
                server_document_id: String::new(),
            },
        );
        self.unlisting.range(..end).cloned().collect()
    }

    pub(super) fn settled(&mut self, due: Vec<(i64, RemoteMember)>) {
        for entry in due {
            if self.unlisting.remove(&entry) {
                self.unlisted.remove(&entry.1);
            }
        }
    }

    pub(super) fn put(&mut self, key: Vec<u8>, fold: Fold) {
        self.touched.insert(key.clone());
        self.folds.insert(key, fold);
    }

    pub(super) fn leave(&mut self, key: &[u8]) {
        self.folds.remove(key);
        self.shadows.remove(key);
        self.touched.remove(key);
        self.written.remove(key);
        self.answering.remove(key);
        self.named.remove(key);
    }

    pub(super) fn working(&self, key: &[u8]) -> bool {
        self.written.contains(key) || self.answering.contains(key)
    }
}
