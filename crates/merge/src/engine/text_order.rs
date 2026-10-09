use crate::hash::HashSet;

use imbl::OrdMap as PersistentOrdMap;

use crate::hash::{PersistentMap, PersistentSet};

use crate::OperationId;

use super::{
    order::{Chunk, Cursor, Index, Item, Order},
    text::ScalarKey,
    text_walk::TextWalk,
    TextSegment,
};

#[derive(Clone)]
pub(super) struct OrderEntry {
    pub(super) segment: TextSegment,
    visible: usize,
}

impl Item for OrderEntry {
    /// A text's paged projection rewrites every chunk an edit writes, so a chunk of many long
    /// runs would make each keystroke in it rewrite them all.
    const CHUNK_WEIGHT: usize = 4096;

    fn weight(&self) -> usize {
        self.visible
    }

    fn depth(&self) -> usize {
        self.segment.depth
    }
}

pub(super) type TextOrderPosition<'a> = Cursor<'a, OrderEntry>;

/// A text's scalar runs in document order, each located by its insert and first offset.
#[derive(Clone, Default)]
pub(super) struct TextOrder {
    pub(super) order: Order<OrderEntry>,
    locations: PersistentMap<OperationId, PersistentOrdMap<u16, u128>>,
    /// What changed since a projection of this order was last recorded; `None` until one is, so
    /// a text no projection reads records nothing.
    unprojected: Option<Unprojected>,
}

impl TextOrder {
    pub(super) fn insert_after(
        &mut self,
        predecessor: Option<&ScalarKey>,
        segment: &TextSegment,
        visible_inserts: &PersistentSet<OperationId>,
        retracted: &PersistentMap<ScalarKey, usize>,
    ) -> usize {
        let mut pieces = Self::pieces(segment, retracted)
            .into_iter()
            .map(|segment| OrderEntry {
                visible: Self::visible(&segment, visible_inserts, retracted),
                segment,
            });
        let entry = pieces.next().expect("a segment has a piece");
        let rest = pieces.collect::<Vec<_>>();
        let label = predecessor.map(|predecessor| {
            Self::label(&self.locations, predecessor).expect("ordered scalar has a chunk")
        });
        let Self {
            order,
            locations,
            unprojected,
            ..
        } = self;
        let mut index = Indexed {
            locations,
            unprojected: unprojected.as_mut(),
        };
        if order.is_empty() {
            order.seed(entry, &mut index);
            let label = order.first().expect("seeded order has a chunk").label;
            return order.edit(label, |entries| entries.extend(rest), &mut index);
        }
        let (Some(predecessor), Some(label)) = (predecessor, label) else {
            let label = order.first().expect("ordered text has chunks").label;
            return order.edit(
                label,
                |entries| {
                    entries.splice(0..0, std::iter::once(entry).chain(rest));
                },
                &mut index,
            );
        };
        let chunk = order.find(label).expect("located order chunk");
        let at = chunk
            .entries
            .iter()
            .position(|held| held.segment.contains(predecessor))
            .expect("ordered scalar has a segment");
        let held = &chunk.entries[at].segment;
        let split = (predecessor.offset < held.last).then_some(predecessor.offset);
        order.edit(
            label,
            |entries| {
                if let Some(offset) = split {
                    Self::cut_entry(entries, at, offset + 1, visible_inserts, retracted);
                }
                entries.splice(at + 1..=at, std::iter::once(entry).chain(rest));
            },
            &mut index,
        )
    }

    pub(super) fn refresh_insert(
        &mut self,
        insert: &OperationId,
        visible_inserts: &PersistentSet<OperationId>,
        retracted: &PersistentMap<ScalarKey, usize>,
    ) {
        let Some(starts) = self.locations.get(insert) else {
            return;
        };
        let labels = starts.values().copied().collect::<HashSet<_>>();
        let Self {
            order,
            locations,
            unprojected,
            ..
        } = self;
        for label in labels {
            order.edit(
                label,
                |entries| {
                    for entry in entries.iter_mut() {
                        if entry.segment.insert == *insert {
                            entry.visible =
                                Self::visible(&entry.segment, visible_inserts, retracted);
                        }
                    }
                },
                &mut Indexed {
                    locations,
                    unprojected: unprojected.as_mut(),
                },
            );
        }
    }

    /// Where `key` stands in document order, hidden or shown: its chunk's label, its segment's
    /// index in the chunk, and its offset.
    pub(super) fn place(&self, key: &ScalarKey) -> Option<(u128, usize, u16)> {
        let label = Self::label(&self.locations, key)?;
        let at = self
            .order
            .find(label)?
            .entries
            .iter()
            .position(|entry| entry.segment.contains(key))?;
        Some((label, at, key.offset))
    }

    pub(super) fn subtree_last(&self, key: &ScalarKey) -> Option<ScalarKey> {
        let label = Self::label(&self.locations, key)?;
        let chunk = self.order.find(label)?;
        let at = chunk
            .entries
            .iter()
            .position(|entry| entry.segment.contains(key))?;
        let segment = &chunk.entries[at].segment;
        let depth = segment.depth + usize::from(key.offset - segment.first);
        let (label, at) = self.order.subtree_end(label, at, depth)?;
        let last = &self.order.find(label)?.entries[at].segment;
        Some(ScalarKey {
            insert: last.insert,
            offset: last.last,
        })
    }

    /// Every segment from the one holding `key` toward the text's end, or its start, hidden ones
    /// included.
    pub(super) fn walk(&self, key: &ScalarKey, forward: bool) -> TextWalk<'_> {
        let chunk = Self::label(&self.locations, key).and_then(|label| self.order.find(label));
        let at = chunk.and_then(|chunk| {
            chunk
                .entries
                .iter()
                .position(|entry| entry.segment.contains(key))
        });
        TextWalk::new(
            self,
            chunk.filter(|_| at.is_some()),
            at.unwrap_or_default(),
            forward,
        )
    }

    pub(super) fn position(&self, start: usize) -> TextOrderPosition<'_> {
        self.order.position(start)
    }

    pub(super) fn next<'a>(
        &'a self,
        position: &mut TextOrderPosition<'a>,
    ) -> Option<&'a TextSegment> {
        let segment = self.order.next(position).map(|entry| &entry.segment);
        segment
    }

    pub(super) fn length(&self) -> usize {
        self.order.length()
    }

    pub(super) fn visible_before(&self, key: &ScalarKey) -> Option<usize> {
        let label = Self::label(&self.locations, key)?;
        let chunk = self.order.find(label)?;
        let mut before = self.order.prefix(label);
        for entry in &chunk.entries {
            let segment = &entry.segment;
            if segment.contains(key) {
                if entry.visible > 0 {
                    before += usize::from(key.offset - segment.first);
                }
                return Some(before);
            }
            before += entry.visible;
        }
        None
    }

    pub(super) fn scalar(&self, index: usize) -> Option<ScalarKey> {
        let position = self.position(index);
        let segment = &position.current?.entries.get(position.entry)?.segment;
        Some(ScalarKey {
            insert: segment.insert,
            offset: segment.first + u16::try_from(position.skip).ok()?,
        })
    }

    /// Re-weigh the scalars `first..=last` of `insert` after their retraction changed, first
    /// splitting its segments wherever retraction now changes, so every segment stays wholly
    /// retracted or wholly not.
    pub(super) fn settle(
        &mut self,
        insert: &OperationId,
        (first, last): (u16, u16),
        visible_inserts: &PersistentSet<OperationId>,
        retracted: &PersistentMap<ScalarKey, usize>,
    ) {
        if !self.locations.contains_key(insert) {
            return;
        }
        let hidden = |offset: u16| {
            retracted.contains_key(&ScalarKey {
                insert: *insert,
                offset,
            })
        };
        let boundaries = std::iter::once(first)
            .chain((first + 1..=last).filter(|offset| hidden(*offset) != hidden(offset - 1)))
            .chain(last.checked_add(1))
            .collect::<Vec<_>>();
        for offset in boundaries {
            self.split(insert, offset, visible_inserts, retracted);
        }
        let labels = self.locations[insert]
            .range(first..=last)
            .map(|(_, label)| *label)
            .collect::<HashSet<_>>();
        let Self {
            order,
            locations,
            unprojected,
            ..
        } = self;
        for label in labels {
            order.edit(
                label,
                |entries| {
                    for entry in entries.iter_mut() {
                        let segment = &entry.segment;
                        if segment.insert == *insert && (first..=last).contains(&segment.first) {
                            entry.visible = Self::visible(segment, visible_inserts, retracted);
                        }
                    }
                },
                &mut Indexed {
                    locations,
                    unprojected: unprojected.as_mut(),
                },
            );
        }
    }

    /// Start a segment of `insert` at `offset`, unless one already does or no segment holds it.
    fn split(
        &mut self,
        insert: &OperationId,
        offset: u16,
        visible_inserts: &PersistentSet<OperationId>,
        retracted: &PersistentMap<ScalarKey, usize>,
    ) {
        let key = ScalarKey {
            insert: *insert,
            offset,
        };
        let Some(label) = Self::label(&self.locations, &key) else {
            return;
        };
        let Some(at) = self.order.find(label).and_then(|chunk| {
            chunk
                .entries
                .iter()
                .position(|entry| entry.segment.contains(&key) && entry.segment.first < offset)
        }) else {
            return;
        };
        let Self {
            order,
            locations,
            unprojected,
            ..
        } = self;
        order.edit(
            label,
            |entries| Self::cut_entry(entries, at, offset, visible_inserts, retracted),
            &mut Indexed {
                locations,
                unprojected: unprojected.as_mut(),
            },
        );
    }

    /// Cut entry `at` so a new entry starts at `offset` within it.
    fn cut_entry(
        entries: &mut Vec<OrderEntry>,
        at: usize,
        offset: u16,
        visible_inserts: &PersistentSet<OperationId>,
        retracted: &PersistentMap<ScalarKey, usize>,
    ) {
        let source = entries[at].segment.clone();
        let left = source.piece(source.first, offset - 1);
        let right = source.piece(offset, source.last);
        entries[at] = OrderEntry {
            visible: Self::visible(&left, visible_inserts, retracted),
            segment: left,
        };
        entries.insert(
            at + 1,
            OrderEntry {
                visible: Self::visible(&right, visible_inserts, retracted),
                segment: right,
            },
        );
    }

    /// `segment` cut wherever retraction changes along it.
    fn pieces(
        segment: &TextSegment,
        retracted: &PersistentMap<ScalarKey, usize>,
    ) -> Vec<TextSegment> {
        if retracted.is_empty() {
            return vec![segment.clone()];
        }
        let hidden = |offset: u16| {
            retracted.contains_key(&ScalarKey {
                insert: segment.insert,
                offset,
            })
        };
        let mut pieces = Vec::new();
        let mut first = segment.first;
        for offset in segment.first + 1..=segment.last {
            if hidden(offset) != hidden(offset - 1) {
                pieces.push(segment.piece(first, offset - 1));
                first = offset;
            }
        }
        pieces.push(segment.piece(first, segment.last));
        pieces
    }

    fn label(
        locations: &PersistentMap<OperationId, PersistentOrdMap<u16, u128>>,
        key: &ScalarKey,
    ) -> Option<u128> {
        locations
            .get(&key.insert)?
            .range(..=key.offset)
            .next_back()
            .map(|(_, label)| *label)
    }

    /// A segment is wholly retracted or wholly not, so its first scalar speaks for all of it.
    fn visible(
        segment: &TextSegment,
        visible_inserts: &PersistentSet<OperationId>,
        retracted: &PersistentMap<ScalarKey, usize>,
    ) -> usize {
        let hidden = !visible_inserts.contains(&segment.insert)
            || retracted.contains_key(&ScalarKey {
                insert: segment.insert,
                offset: segment.first,
            });
        if hidden {
            0
        } else {
            usize::from(segment.last - segment.first) + 1
        }
    }

    /// What changed since the last recorded projection; `None` before the first.
    pub(super) fn unprojected(&self) -> Option<&Unprojected> {
        self.unprojected.as_ref()
    }

    /// Where chunk `label` starts among the visible scalars, and how many it holds; `None` for a
    /// label the order no longer holds.
    pub(super) fn chunk(&self, label: u128) -> Option<(usize, usize)> {
        let chunk = self.order.find(label)?;
        Some((self.order.prefix(label), chunk.total))
    }

    /// Records every chunk from the one holding `from` through the one holding `to` as written;
    /// `None` reaches the text's first chunk, or its last.
    pub(super) fn touch(&mut self, from: Option<&ScalarKey>, to: Option<&ScalarKey>) {
        let Some(unprojected) = self.unprojected.as_mut() else {
            return;
        };
        let first = match from {
            Some(key) => Self::label(&self.locations, key),
            None => self.order.first().map(|chunk| chunk.label),
        };
        let Some(mut label) = first else { return };
        let last = to.and_then(|key| Self::label(&self.locations, key));
        loop {
            unprojected.written.insert(label);
            if last == Some(label) {
                return;
            }
            match self.order.after(label) {
                Some(next) => label = next.label,
                None => return,
            }
        }
    }

    /// Record that a projection of this order as it stands has been written.
    pub(super) fn projected(&mut self) {
        self.unprojected = Some(Unprojected::default());
    }

    /// Every chunk holding a visible scalar, in order: its label and its visible count.
    pub(super) fn chunks(&self) -> Vec<(u128, usize)> {
        self.order
            .chunks()
            .into_iter()
            .filter(|chunk| chunk.total > 0)
            .map(|chunk| (chunk.label, chunk.total))
            .collect()
    }

    fn index(
        locations: &mut PersistentMap<OperationId, PersistentOrdMap<u16, u128>>,
        unprojected: Option<&mut Unprojected>,
        chunk: &Chunk<OrderEntry>,
    ) {
        if let Some(unprojected) = unprojected {
            unprojected.written.insert(chunk.label);
        }
        for entry in &chunk.entries {
            if locations
                .get(&entry.segment.insert)
                .and_then(|starts| starts.get(&entry.segment.first))
                == Some(&chunk.label)
            {
                continue;
            }
            locations
                .entry(entry.segment.insert)
                .or_default()
                .insert(entry.segment.first, chunk.label);
        }
    }
}

/// The chunks written and the labels taken out since a projection was last recorded.
#[derive(Clone, Default)]
pub(super) struct Unprojected {
    /// The labels of every chunk written: a projection's leaves under any other chunk still hold.
    pub(super) written: imbl::OrdSet<u128>,
    /// The labels taken out: a chunk emptied, or relabelled to a label of its own.
    pub(super) dropped: imbl::OrdSet<u128>,
}

/// The order's writes as a text records them: each chunk written indexes its segments and, once
/// a projection is recorded, marks its label written, and each label taken out dropped.
struct Indexed<'a> {
    locations: &'a mut PersistentMap<OperationId, PersistentOrdMap<u16, u128>>,
    unprojected: Option<&'a mut Unprojected>,
}

impl Index<OrderEntry> for Indexed<'_> {
    fn written(&mut self, chunk: &Chunk<OrderEntry>) {
        TextOrder::index(self.locations, self.unprojected.as_deref_mut(), chunk);
    }

    fn removed(&mut self, label: u128) {
        if let Some(unprojected) = self.unprojected.as_deref_mut() {
            unprojected.dropped.insert(label);
        }
    }
}

impl TextSegment {
    pub(super) fn contains(&self, key: &ScalarKey) -> bool {
        self.insert == key.insert && self.first <= key.offset && key.offset <= self.last
    }

    fn piece(&self, first: u16, last: u16) -> Self {
        Self {
            insert: self.insert,
            first,
            last,
            depth: self.depth + usize::from(first - self.first),
        }
    }
}
