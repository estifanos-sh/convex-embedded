pub(super) struct CycleForest {
    parent: Vec<usize>,
    size: Vec<usize>,
}

impl CycleForest {
    pub(super) fn new(size: usize) -> Self {
        Self {
            parent: (0..size).collect(),
            size: vec![1; size],
        }
    }

    fn root(&mut self, mut node: usize, visits: &mut usize) -> usize {
        while self.parent[node] != node {
            *visits += 1;
            self.parent[node] = self.parent[self.parent[node]];
            node = self.parent[node];
        }
        node
    }

    pub(super) fn connect(&mut self, node: usize, parent: usize, visits: &mut usize) -> bool {
        // Each component has one node without a selected parent, and the caller connects only it.
        let mut left = self.root(node, visits);
        let mut right = self.root(parent, visits);
        if left == right {
            return false;
        }
        if self.size[left] < self.size[right] {
            std::mem::swap(&mut left, &mut right);
        }
        self.parent[right] = left;
        self.size[left] += self.size[right];
        true
    }
}
