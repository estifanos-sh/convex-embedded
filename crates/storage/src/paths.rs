//! Dotted field paths compiled once into a trie, so a walk over an object steps through its
//! fields and a level of the trie side by side instead of testing every path at every field.

use std::sync::Arc;

use value::Value;

use crate::data::Fields;

/// One level of a path trie: the names at this level in ascending order, and for each whether
/// the path ends there (the whole field) or what continues beneath it.
#[derive(Clone, Debug, Default)]
pub(crate) struct Paths {
    names: Vec<Arc<str>>,
    nodes: Vec<Node>,
}

#[derive(Clone, Debug)]
enum Node {
    Whole,
    Under(Paths),
}

impl Paths {
    /// The trie of `paths`: sorted by their segments first, so every name lands after the last
    /// of its level and building costs the sort.
    pub(crate) fn new<'a>(paths: impl IntoIterator<Item = &'a str>) -> Self {
        let mut split: Vec<Vec<&str>> = paths
            .into_iter()
            .map(|path| path.split('.').collect())
            .collect();
        split.sort_unstable();
        split.dedup();
        let mut trie = Self::default();
        for segments in &split {
            trie.add(segments);
        }
        trie
    }

    fn add(&mut self, segments: &[&str]) {
        let Some((head, rest)) = segments.split_first() else {
            return;
        };
        if self.names.last().is_none_or(|last| **last != **head) {
            self.names.push(Arc::from(*head));
            self.nodes.push(if rest.is_empty() {
                Node::Whole
            } else {
                Node::Under(Self::default())
            });
        }
        let Some(node) = self.nodes.last_mut() else {
            return;
        };
        match node {
            // A field dropped whole drops every path inside it.
            Node::Whole => {}
            Node::Under(_) if rest.is_empty() => *node = Node::Whole,
            Node::Under(under) => under.add(rest),
        }
    }

    /// Whether every path is one top-level field, whose names [`Self::names`] are.
    pub(crate) fn flat(&self) -> bool {
        self.nodes.iter().all(|node| matches!(node, Node::Whole))
    }

    pub(crate) fn names(&self) -> &[Arc<str>] {
        &self.names
    }

    /// A copy of `fields` without the values at these paths, each left out rather than copied
    /// and removed: the object's fields and this level's names walked side by side.
    pub(crate) fn without(&self, fields: &Fields) -> Fields {
        let mut at = 0;
        let mut out = Vec::with_capacity(fields.len());
        for (name, value) in fields.iter() {
            while self.names.get(at).is_some_and(|held| **held < *name) {
                at += 1;
            }
            let node =
                (self.names.get(at).is_some_and(|held| **held == *name)).then(|| &self.nodes[at]);
            match (node, value) {
                (Some(Node::Whole), _) => {}
                (Some(Node::Under(under)), Value::Object(child)) => {
                    out.push((name, Value::Object(under.without(child))));
                }
                _ => out.push((name, value.clone())),
            }
        }
        out.into_iter().collect()
    }
}
