use std::sync::Arc;

use rustc_hash::{FxHashMap, FxHashSet};
use value::{Digest, DocId, Hosted, Minted, Object, QueryKey, Value};

/// docs/spec/sync/pages.yaml, Unchanged
#[derive(Default)]
pub(super) struct Printed {
    rows: FxHashMap<(QueryKey, Digest), (DocId, Arc<Object>)>,
    docs: FxHashMap<DocId, Kept>,
    named: FxHashMap<Box<str>, FxHashSet<DocId>>,
}

#[derive(Default)]
struct Kept {
    prints: Vec<(QueryKey, Digest)>,
    ids: FxHashSet<Box<str>>,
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
        if let Some(at) = kept.prints.iter().position(|(held, _)| *held == query) {
            let replaced = kept.prints.swap_remove(at);
            self.rows.remove(&replaced);
        }
        kept.prints.push((query, print));
        for (name, value) in shown.iter() {
            ids(name, value, &mut |id| {
                if !kept.ids.contains(id) {
                    kept.ids.insert(id.into());
                    self.named.entry(id.into()).or_default().insert(doc);
                }
            });
        }
        self.rows.insert((query, print), (doc, shown));
    }

    /// docs/spec/sync/pages.yaml, Rewritten
    pub(super) fn rewritten(&mut self, doc: DocId) {
        let Some(kept) = self.docs.remove(&doc) else {
            return;
        };
        for print in kept.prints {
            self.rows.remove(&print);
        }
        for id in kept.ids {
            if let Some(docs) = self.named.get_mut(&id) {
                docs.remove(&doc);
                if docs.is_empty() {
                    self.named.remove(&id);
                }
            }
        }
    }

    /// docs/spec/sync/pages.yaml, Rewritten
    pub(super) fn renamed(&mut self, id: &str) {
        let docs: Vec<DocId> = self.named.get(id).into_iter().flatten().copied().collect();
        for doc in docs {
            self.rewritten(doc);
        }
    }

    pub(super) fn clear(&mut self) {
        self.rows.clear();
        self.docs.clear();
        self.named.clear();
    }
}

fn ids(name: &str, value: &Value, found: &mut dyn FnMut(&str)) {
    named(name, found);
    match value {
        Value::String(text) => named(text, found),
        Value::Array(items) => items.iter().for_each(|item| ids("", item, found)),
        Value::Object(fields) => {
            for (name, value) in fields.iter() {
                ids(name, value, found);
            }
        }
        _ => {}
    }
}

fn named(text: &str, found: &mut dyn FnMut(&str)) {
    if Minted::decode(text).is_some() || Hosted::decode(text).is_some() {
        found(text);
    }
}
