use std::sync::Arc;

use rustc_hash::FxHashMap;
use value::{Digest, DocId, Object, QueryKey};

/// docs/spec/sync/pages.yaml, Unchanged
#[derive(Default)]
pub(super) struct Printed {
    rows: FxHashMap<(QueryKey, Digest), (DocId, Arc<Object>)>,
    docs: FxHashMap<DocId, Vec<(QueryKey, Digest)>>,
}

impl Printed {
    pub(super) fn is_empty(&self) -> bool {
        self.docs.is_empty()
    }

    pub(super) fn row(&self, query: QueryKey, print: Digest) -> Option<(DocId, Arc<Object>)> {
        self.rows
            .get(&(query, print))
            .map(|(doc, shown)| (*doc, Arc::clone(shown)))
    }

    pub(super) fn keep(
        &mut self,
        (query, print): (QueryKey, Digest),
        doc: DocId,
        shown: Arc<Object>,
    ) {
        let kept = self.docs.entry(doc).or_default();
        if let Some(at) = kept.iter().position(|(held, _)| *held == query) {
            let replaced = kept.swap_remove(at);
            self.rows.remove(&replaced);
        }
        kept.push((query, print));
        self.rows.insert((query, print), (doc, shown));
    }

    /// docs/spec/sync/pages.yaml, Rewritten
    pub(super) fn rewritten(&mut self, doc: DocId) {
        for kept in self.docs.remove(&doc).into_iter().flatten() {
            self.rows.remove(&kept);
        }
    }

    pub(super) fn clear(&mut self) {
        self.rows.clear();
        self.docs.clear();
    }
}
