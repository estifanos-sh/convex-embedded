/// A set of handles as runs `(first, len)`, ascending, apart and never touching: a mark or a range
/// over one insert's text holds one run however long the text.
#[derive(Default)]
pub(super) struct Runs(Vec<(u32, u32)>);

impl Runs {
    fn at(&self, node: u32) -> Option<usize> {
        let at = self
            .0
            .partition_point(|(first, _)| *first <= node)
            .checked_sub(1)?;
        let (first, len) = self.0[at];
        (node - first < len).then_some(at)
    }

    pub(super) fn contains(&self, node: u32) -> bool {
        self.at(node).is_some()
    }

    pub(super) fn add(&mut self, first: u32, len: u32) {
        let end = first + len;
        let low = self.0.partition_point(|(at, held)| at + held < first);
        let high = self.0.partition_point(|(at, _)| *at <= end);
        if low == high {
            self.0.insert(low, (first, len));
            return;
        }
        let start = first.min(self.0[low].0);
        let (last, held) = self.0[high - 1];
        let stop = end.max(last + held);
        self.0[low] = (start, stop - start);
        self.0.drain(low + 1..high);
    }

    /// The nodes `first..first + len` taken out.
    pub(super) fn cut(&mut self, first: u32, len: u32) {
        let end = first + len;
        let low = self.0.partition_point(|(at, held)| at + held <= first);
        let high = self.0.partition_point(|(at, _)| *at < end);
        if low >= high {
            return;
        }
        let (start, _) = self.0[low];
        let (last, held) = self.0[high - 1];
        let before = (start < first).then(|| (start, first - start));
        let after = (last + held > end).then(|| (end, last + held - end));
        self.0.splice(low..high, before.into_iter().chain(after));
    }

    /// The runs that end past `node`, ascending.
    pub(super) fn after(&self, node: u32) -> impl Iterator<Item = (u32, u32)> + '_ {
        let at = self.0.partition_point(|(first, len)| first + len <= node);
        self.0[at..].iter().copied()
    }

    pub(super) fn remove(&mut self, node: u32) {
        let Some(at) = self.at(node) else {
            return;
        };
        let (first, len) = self.0[at];
        let end = first + len;
        match (node == first, node + 1 == end) {
            (true, true) => {
                self.0.remove(at);
            }
            (true, false) => self.0[at] = (first + 1, len - 1),
            (false, true) => self.0[at] = (first, len - 1),
            (false, false) => {
                self.0[at] = (first, node - first);
                self.0.insert(at + 1, (node + 1, end - node - 1));
            }
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = (u32, u32)> + '_ {
        self.0.iter().copied()
    }
}
