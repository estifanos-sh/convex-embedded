//! docs/spec/sync/sealer.yaml, Holdings, Asked

use std::collections::{BTreeMap, BTreeSet};

use value::Digest;

type Name = (String, String);

/// docs/spec/sync/sealer.yaml, Holdings
#[derive(Debug, Default)]
struct Filed {
    last: Option<Name>,
    /// docs/spec/sync/sealer.yaml, Asked
    all: BTreeSet<Name>,
}

/// docs/spec/sync/sealer.yaml, Holdings
#[derive(Debug, Default)]
pub(super) struct Rows {
    of: BTreeMap<Digest, Filed>,
}

impl Rows {
    pub(super) fn get(&self, root: &Digest) -> Option<&Name> {
        self.of.get(root)?.last.as_ref()
    }

    pub(super) fn contains_key(&self, root: &Digest) -> bool {
        self.get(root).is_some()
    }

    /// docs/spec/sync/sealer.yaml, Asked
    pub(super) fn holding(&self, root: &Digest) -> impl Iterator<Item = &Name> {
        self.of.get(root).into_iter().flat_map(|filed| &filed.all)
    }

    pub(super) fn insert(&mut self, root: Digest, name: Name) {
        let filed = self.of.entry(root).or_default();
        filed.all.insert(name.clone());
        filed.last = Some(name);
    }

    pub(super) fn release(&mut self, root: &Digest, name: &Name) {
        let Some(filed) = self.of.get_mut(root) else {
            return;
        };
        filed.all.remove(name);
        filed.last.take_if(|last| last == name);
        if filed.all.is_empty() {
            self.of.remove(root);
        }
    }
}
