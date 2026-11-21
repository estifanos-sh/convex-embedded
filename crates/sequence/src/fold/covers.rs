use std::collections::BTreeMap;

pub(super) type Cover = (u32, u32);

struct Segment {
    len: u32,
    covers: Vec<Cover>,
}

/// The held ranges over each node, as segments of handles sharing one ascending list: a range
/// over one insert's text costs a segment, not a list a node.
#[derive(Default)]
pub(super) struct Covers(BTreeMap<u32, Segment>);

impl Covers {
    pub(super) fn get(&self, node: u32) -> &[Cover] {
        self.0
            .range(..=node)
            .next_back()
            .filter(|(first, segment)| node - **first < segment.len)
            .map_or(&[], |(_, segment)| &segment.covers)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn split(&mut self, at: u32) {
        let Some((first, segment)) = self.0.range_mut(..at).next_back() else {
            return;
        };
        let end = *first + segment.len;
        if at >= end {
            return;
        }
        let tail = Segment {
            len: end - at,
            covers: segment.covers.clone(),
        };
        segment.len = at - *first;
        self.0.insert(at, tail);
    }

    fn join(&mut self, at: u32) {
        let Some((first, before)) = self.0.range(..at).next_back() else {
            return;
        };
        let first = *first;
        if first + before.len != at
            || self
                .0
                .get(&at)
                .is_none_or(|after| after.covers != before.covers)
        {
            return;
        }
        if let Some(after) = self.0.remove(&at)
            && let Some(before) = self.0.get_mut(&first)
        {
            before.len += after.len;
        }
    }

    fn firsts(&self, first: u32, end: u32) -> Vec<u32> {
        self.0.range(first..end).map(|(at, _)| *at).collect()
    }

    /// The covers over `first..first + len` replaced by `covers`.
    pub(super) fn set(&mut self, (first, len): (u32, u32), covers: Vec<Cover>) {
        let end = first + len;
        self.split(first);
        self.split(end);
        for at in self.firsts(first, end) {
            self.0.remove(&at);
        }
        if !covers.is_empty() {
            self.0.insert(first, Segment { len, covers });
        }
        self.join(first);
        self.join(end);
    }

    pub(super) fn take(&mut self, node: u32) -> Vec<Cover> {
        self.split(node);
        self.split(node + 1);
        self.0
            .remove(&node)
            .map_or_else(Vec::new, |segment| segment.covers)
    }

    /// `cover` added over `first..first + len`.
    pub(super) fn add(&mut self, (first, len): (u32, u32), cover: Cover) {
        let end = first + len;
        self.split(first);
        self.split(end);
        let mut at = first;
        for start in self.firsts(first, end) {
            if start > at {
                self.0.insert(
                    at,
                    Segment {
                        len: start - at,
                        covers: vec![cover],
                    },
                );
            }
            let Some(segment) = self.0.get_mut(&start) else {
                continue;
            };
            if let Err(slot) = segment.covers.binary_search(&cover) {
                segment.covers.insert(slot, cover);
            }
            at = start + segment.len;
        }
        if end > at {
            self.0.insert(
                at,
                Segment {
                    len: end - at,
                    covers: vec![cover],
                },
            );
        }
        self.mend(first, end);
    }

    /// `cover` taken off `first..first + len`.
    pub(super) fn remove(&mut self, (first, len): (u32, u32), cover: Cover) {
        let end = first + len;
        self.split(first);
        self.split(end);
        for start in self.firsts(first, end) {
            let Some(segment) = self.0.get_mut(&start) else {
                continue;
            };
            if let Ok(slot) = segment.covers.binary_search(&cover) {
                segment.covers.remove(slot);
            }
            if segment.covers.is_empty() {
                self.0.remove(&start);
            }
        }
        self.mend(first, end);
    }

    fn mend(&mut self, first: u32, end: u32) {
        let mut seams = self.firsts(first, end);
        seams.push(end);
        for at in seams {
            self.join(at);
        }
    }
}
