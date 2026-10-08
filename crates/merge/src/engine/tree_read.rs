use crate::hash::HashMap;

use super::MaterializedTreeEntry;

#[derive(Default)]
pub struct TreeRead {
    pub(super) entries: Vec<MaterializedTreeEntry>,
    nodes: HashMap<crate::NodeId, usize>,
    roots: Vec<usize>,
    children: HashMap<String, Vec<usize>>,
    #[cfg(any(test, feature = "testkit"))]
    pub(super) visits: std::sync::atomic::AtomicUsize,
}

impl TreeRead {
    pub(super) fn new(entries: Vec<MaterializedTreeEntry>) -> Self {
        let mut nodes = HashMap::default();
        let mut roots = Vec::new();
        let mut children: HashMap<String, Vec<usize>> = HashMap::default();
        for (index, entry) in entries.iter().enumerate() {
            if let Some(node) = entry.production_node_id {
                nodes.insert(node, index);
            }
            match entry.parent_node_id.as_deref() {
                Some(parent) => children.entry(parent.to_owned()).or_default().push(index),
                None => roots.push(index),
            }
        }
        Self {
            entries,
            nodes,
            roots,
            children,
            #[cfg(any(test, feature = "testkit"))]
            visits: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    #[must_use]
    pub fn get(&self, node: &crate::NodeId) -> Option<&MaterializedTreeEntry> {
        #[cfg(any(test, feature = "testkit"))]
        self.visits
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.nodes.get(node).map(|index| &self.entries[*index])
    }

    pub fn list(
        &self,
        parent: Option<&str>,
        start: usize,
    ) -> impl ExactSizeIterator<Item = &MaterializedTreeEntry> + DoubleEndedIterator {
        let children = match parent {
            Some(parent) => self.children.get(parent).map_or(&[][..], Vec::as_slice),
            None => self.roots.as_slice(),
        };
        children
            .get(start..)
            .unwrap_or_default()
            .iter()
            .map(|index| {
                #[cfg(any(test, feature = "testkit"))]
                self.visits
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                &self.entries[*index]
            })
    }
}

#[cfg(feature = "testkit")]
impl TreeRead {
    #[must_use]
    pub fn entries(&self) -> &[MaterializedTreeEntry] {
        &self.entries
    }

    #[must_use]
    pub fn visits(&self) -> &std::sync::atomic::AtomicUsize {
        &self.visits
    }
}
