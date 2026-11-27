pub(super) const SHIFT: u32 = 8;
pub(super) const BLOCK: usize = 1 << SHIFT;

/// The row each handle belongs to, in blocks of `BLOCK` handles: only the last block ever
/// reallocates, so placing one handle copies at most one block however many handles are held.
#[derive(Default)]
pub(super) struct Handles(Vec<Vec<u32>>);

impl Handles {
    pub(super) fn new(first: u32) -> Self {
        Self(vec![vec![first]])
    }

    pub(super) fn len(&self) -> usize {
        self.0
            .last()
            .map_or_default(|last| (self.0.len() - 1) * BLOCK + last.len())
    }

    pub(super) fn get(&self, node: u32) -> u32 {
        self.0[node as usize >> SHIFT][node as usize & (BLOCK - 1)]
    }

    pub(super) fn set(&mut self, node: u32, row: u32) {
        self.0[node as usize >> SHIFT][node as usize & (BLOCK - 1)] = row;
    }

    /// Handles `start..end` to `row`, the ones past `len` appended.
    pub(super) fn fill(&mut self, start: usize, end: usize, row: u32) {
        let mut len = self.len();
        while len < end {
            if len.is_multiple_of(BLOCK) {
                self.0.push(Vec::new());
            }
            if let Some(last) = self.0.last_mut() {
                let take = (end - len).min(BLOCK - last.len());
                last.resize(last.len() + take, row);
                len += take;
            }
        }
        let mut at = start;
        while at < end {
            let stop = end.min((at | (BLOCK - 1)) + 1);
            self.0[at >> SHIFT][at & (BLOCK - 1)..=(stop - 1) & (BLOCK - 1)].fill(row);
            at = stop;
        }
    }
}
