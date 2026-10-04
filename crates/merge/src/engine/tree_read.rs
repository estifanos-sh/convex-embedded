use crate::hash::{HashMap, HashSet};

use super::MaterializedTreeEntry;
use crate::token::PositionAffinity;

#[derive(Default)]
pub struct TreeRead {
    pub(super) entries: Vec<MaterializedTreeEntry>,
    nodes: HashMap<crate::NodeId, usize>,
    rendered: HashSet<String>,
    roots: Vec<usize>,
    children: HashMap<String, Vec<usize>>,
    root_positions: HashMap<String, (usize, bool)>,
    positions: HashMap<String, HashMap<String, (usize, bool)>>,
    #[cfg(any(test, feature = "testkit"))]
    pub(super) visits: std::sync::atomic::AtomicUsize,
}

impl TreeRead {
    pub(super) fn new(
        entries: Vec<MaterializedTreeEntry>,
        order: HashMap<Option<&str>, Vec<(&str, bool)>>,
    ) -> Self {
        let mut nodes = HashMap::default();
        let rendered = entries.iter().map(|entry| entry.node_id.clone()).collect();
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
        let mut root_positions = HashMap::default();
        let mut positions = HashMap::default();
        for (parent, placements) in order {
            let mut before = 0;
            let mut indexed = HashMap::default();
            for (id, visible) in placements {
                indexed.entry(id.to_owned()).or_insert((before, visible));
                before += usize::from(visible);
            }
            match parent {
                Some(parent) => {
                    positions.insert(parent.to_owned(), indexed);
                }
                None => root_positions = indexed,
            }
        }
        Self {
            entries,
            nodes,
            rendered,
            roots,
            children,
            root_positions,
            positions,
            #[cfg(any(test, feature = "testkit"))]
            visits: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    /// Whether the node named `node` renders.
    pub(super) fn renders(&self, node: &str) -> bool {
        self.rendered.contains(node)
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

    pub(super) fn children(&self, parent: Option<&str>) -> &[usize] {
        match parent {
            Some(parent) => self.children.get(parent).map_or(&[][..], Vec::as_slice),
            None => self.roots.as_slice(),
        }
    }

    pub(super) fn entry(&self, index: usize) -> &MaterializedTreeEntry {
        #[cfg(any(test, feature = "testkit"))]
        self.visits
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        &self.entries[index]
    }

    #[cfg_attr(feature = "testkit", visibility::make(pub))]
    pub(super) fn position(
        &self,
        parent: Option<&str>,
        anchor: &str,
        affinity: PositionAffinity,
    ) -> Option<usize> {
        let positions = match parent {
            Some(parent) => self.positions.get(parent)?,
            None => &self.root_positions,
        };
        let (before, visible) = positions.get(anchor)?;
        Some(before + usize::from(affinity == PositionAffinity::Left && *visible))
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
