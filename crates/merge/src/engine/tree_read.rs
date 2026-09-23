use std::collections::HashMap;

use super::MaterializedTreeEntry;
use crate::token::PositionAffinity;

#[derive(Default)]
pub struct TreeRead {
    pub(super) entries: Vec<MaterializedTreeEntry>,
    nodes: HashMap<crate::NodeId, usize>,
    children: HashMap<Option<String>, Vec<usize>>,
    positions: HashMap<Option<String>, HashMap<String, (usize, bool)>>,
    #[cfg(test)]
    pub(super) visits: std::sync::atomic::AtomicUsize,
}

impl TreeRead {
    pub(super) fn new(
        entries: Vec<MaterializedTreeEntry>,
        order: HashMap<Option<&str>, Vec<(&str, bool)>>,
    ) -> Self {
        let mut nodes = HashMap::new();
        let mut children: HashMap<Option<String>, Vec<usize>> = HashMap::new();
        for (index, entry) in entries.iter().enumerate() {
            if let Some(node) = entry.production_node_id {
                nodes.insert(node, index);
            }
            children
                .entry(entry.parent_node_id.clone())
                .or_default()
                .push(index);
        }
        let positions = order
            .into_iter()
            .map(|(parent, placements)| {
                let mut before = 0;
                let mut positions = HashMap::new();
                for (id, visible) in placements {
                    positions.entry(id.to_owned()).or_insert((before, visible));
                    before += usize::from(visible);
                }
                (parent.map(str::to_owned), positions)
            })
            .collect();
        Self {
            entries,
            nodes,
            children,
            positions,
            #[cfg(test)]
            visits: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    #[must_use]
    pub fn get(&self, node: &crate::NodeId) -> Option<&MaterializedTreeEntry> {
        #[cfg(test)]
        self.visits
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.nodes.get(node).map(|index| &self.entries[*index])
    }

    pub fn list(
        &self,
        parent: Option<&str>,
        start: usize,
    ) -> impl ExactSizeIterator<Item = &MaterializedTreeEntry> + DoubleEndedIterator {
        self.children
            .get(&parent.map(str::to_owned))
            .map_or(&[][..], Vec::as_slice)
            .get(start..)
            .unwrap_or_default()
            .iter()
            .map(|index| {
                #[cfg(test)]
                self.visits
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                &self.entries[*index]
            })
    }

    pub(super) fn position(
        &self,
        parent: Option<&str>,
        anchor: &str,
        affinity: PositionAffinity,
    ) -> Option<usize> {
        let (before, visible) = self
            .positions
            .get(&parent.map(str::to_owned))?
            .get(anchor)?;
        Some(before + usize::from(affinity == PositionAffinity::Left && *visible))
    }
}
