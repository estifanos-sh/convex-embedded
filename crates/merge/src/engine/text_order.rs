use crate::hash::HashSet;
#[cfg(any(test, feature = "testkit"))]
use std::sync::Arc;

use imbl::OrdMap as PersistentOrdMap;

use crate::hash::{PersistentMap, PersistentSet};

use crate::OperationId;

use super::{
    order::{Chunk, Cursor, Index, Item, Order},
    text::ScalarKey,
    text_walk::TextWalk,
    TextSegment,
};

#[cfg(test)]
use super::order::CHUNK_MAX;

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
    #[cfg(any(test, feature = "testkit"))]
    pub(super) work: Arc<super::text_work::TextWork>,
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
        #[cfg(any(test, feature = "testkit"))]
        self.work.visit(at + 1);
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
        #[cfg(any(test, feature = "testkit"))]
        let examined = position.examined;
        let segment = self.order.next(position).map(|entry| &entry.segment);
        #[cfg(any(test, feature = "testkit"))]
        self.work.visit(position.examined - examined);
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
            #[cfg(any(test, feature = "testkit"))]
            self.work.visit(1);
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

#[cfg(test)]
mod tests {
    use sha2::{Digest as _, Sha256};

    use crate::OperationId;

    use crate::hash::{PersistentMap as HashMap, PersistentSet as HashSet};

    use super::{
        Indexed, Item as _, OrderEntry, PersistentMap, PersistentSet, ScalarKey, TextOrder,
        TextSegment, CHUNK_MAX,
    };

    /// The insertion a test names `name`.
    fn named(name: &str) -> OperationId {
        let digest = Sha256::digest(name.as_bytes());
        let mut actor = [0; 16];
        actor.copy_from_slice(&digest[..16]);
        actor[0] |= 1;
        let group = crate::GroupId::of(actor, 0).expect("a nonzero actor");
        OperationId::of(group, 0)
    }

    /// An order of `segments` laid out whole, as a test builds one.
    fn laid(
        segments: &[TextSegment],
        visible_inserts: &PersistentSet<OperationId>,
        retracted: &PersistentMap<ScalarKey, usize>,
    ) -> TextOrder {
        let entries = segments
            .iter()
            .flat_map(|segment| TextOrder::pieces(segment, retracted))
            .map(|segment| OrderEntry {
                visible: TextOrder::visible(&segment, visible_inserts, retracted),
                segment,
            })
            .collect::<Vec<_>>();
        let mut order = TextOrder::default();
        let mut locations = PersistentMap::default();
        order.order.replace(
            &entries,
            &mut Indexed {
                locations: &mut locations,
                unprojected: order.unprojected.as_mut(),
            },
        );
        order.locations = locations;
        order
    }

    #[test]
    fn visible_continuation_skips_zero_weight_subtrees() {
        for count in [1_024, 16_384] {
            let segments = (0..count)
                .map(|index| TextSegment {
                    insert: named(&format!("insert:{index}")),
                    first: 0,
                    last: 0,
                    depth: index,
                })
                .collect::<Vec<_>>();
            let visible = [named("insert:0"), named(&format!("insert:{}", count - 1))]
                .into_iter()
                .collect();
            let order = laid(&segments, &visible, &HashMap::default());
            let mut position = order.position(0);
            assert_eq!(order.next(&mut position).unwrap().insert, named("insert:0"));
            assert_eq!(
                order.next(&mut position).unwrap().insert,
                named(&format!("insert:{}", count - 1))
            );
            assert!(order.next(&mut position).is_none());
            println!(
                "visible continuation: retained={count}, examined={}",
                position.examined
            );
            assert!(position.examined <= CHUNK_MAX * 2 + 16);
        }
    }

    #[test]
    fn subtree_boundaries_cross_chunks_and_split_insertion_runs() {
        let mut segments = (0..CHUNK_MAX * 3)
            .map(|index| TextSegment {
                insert: named(&format!("chain:{index}")),
                first: 0,
                last: 0,
                depth: index,
            })
            .collect::<Vec<_>>();
        segments.extend([
            TextSegment {
                insert: named("root"),
                first: 0,
                last: 0,
                depth: 0,
            },
            TextSegment {
                insert: named("child"),
                first: 0,
                last: 1,
                depth: 1,
            },
            TextSegment {
                insert: named("root"),
                first: 1,
                last: 2,
                depth: 1,
            },
            TextSegment {
                insert: named("tail"),
                first: 0,
                last: 0,
                depth: 3,
            },
            TextSegment {
                insert: named("next"),
                first: 0,
                last: 0,
                depth: 0,
            },
        ]);
        let order = laid(&segments, &HashSet::default(), &HashMap::default());
        for index in 0..CHUNK_MAX * 3 {
            let key = ScalarKey {
                insert: named(&format!("chain:{index}")),
                offset: 0,
            };
            let last = order.subtree_last(&key).expect("subtree end");
            assert_eq!(last.insert, named("chain:191"));
            assert_eq!(last.offset, 0);
        }
        for (insert, offset, expected_insert, expected_offset) in [
            ("root", 0, "tail", 0),
            ("root", 1, "tail", 0),
            ("root", 2, "tail", 0),
            ("child", 0, "child", 1),
            ("child", 1, "child", 1),
            ("tail", 0, "tail", 0),
            ("next", 0, "next", 0),
        ] {
            let last = order
                .subtree_last(&ScalarKey {
                    insert: named(insert),
                    offset,
                })
                .expect("subtree end");
            assert_eq!(
                (last.insert, last.offset),
                (named(expected_insert), expected_offset)
            );
        }
    }

    #[test]
    fn visible_ranks_cross_hidden_chunks_and_retracted_run_boundaries() {
        let segments = (0..CHUNK_MAX * 3)
            .map(|index| TextSegment {
                insert: named(&format!("run:{index}")),
                first: 0,
                last: 3,
                depth: 0,
            })
            .collect::<Vec<_>>();
        let first = segments[0].insert;
        let last = segments[CHUNK_MAX * 3 - 1].insert;
        let mut visible = HashSet::from_iter([first, last]);
        let retracted = HashMap::from_iter([
            (
                ScalarKey {
                    insert: first,
                    offset: 1,
                },
                1,
            ),
            (
                ScalarKey {
                    insert: first,
                    offset: 3,
                },
                1,
            ),
            (
                ScalarKey {
                    insert: last,
                    offset: 0,
                },
                1,
            ),
            (
                ScalarKey {
                    insert: last,
                    offset: 2,
                },
                1,
            ),
        ]);
        let mut order = laid(&segments, &visible, &retracted);
        let held = order.clone();
        let expected = [(first, 0), (first, 2), (last, 1), (last, 3)];
        for (index, (insert, offset)) in expected.into_iter().enumerate() {
            let key = order.scalar(index).expect("visible scalar");
            assert_eq!((key.insert, key.offset), (insert, offset));
            assert_eq!(order.visible_before(&key), Some(index));
        }
        let hidden = ScalarKey {
            insert: segments[CHUNK_MAX].insert,
            offset: 2,
        };
        assert_eq!(order.visible_before(&hidden), Some(2));
        assert!(order.scalar(4).is_none());

        visible.remove(&first);
        order.refresh_insert(&first, &visible, &retracted);
        let key = order.scalar(0).expect("remaining scalar");
        assert_eq!((key.insert, key.offset), (last, 1));
        assert_eq!(order.visible_before(&hidden), Some(0));
        assert_eq!(held.scalar(0).expect("held scalar").insert, first);
    }

    /// Long runs appended one after another split their chunks by visible weight, never past
    /// `CHUNK_WEIGHT` across more than one run, and a walk from any run visits every segment in
    /// order, forward and back, across the chunks they split into.
    #[test]
    fn heavy_runs_split_by_weight_and_walk_across_chunks() {
        let mut order = TextOrder::default();
        let mut visible = HashSet::default();
        let mut previous: Option<ScalarKey> = None;
        let runs = 12;
        for index in 0..runs {
            let insert = named(&format!("run:{index}"));
            visible.insert(insert);
            order.insert_after(
                previous.as_ref(),
                &TextSegment {
                    insert,
                    first: 0,
                    last: 999,
                    depth: index,
                },
                &visible,
                &HashMap::default(),
            );
            previous = Some(ScalarKey {
                insert,
                offset: 999,
            });
        }
        let chunks = order.chunks();
        assert!(
            chunks.len() > 1,
            "twelve thousand-scalar runs fill more than one chunk"
        );
        for (_, weight) in &chunks {
            assert!(
                *weight <= super::OrderEntry::CHUNK_WEIGHT,
                "a chunk weighs {weight}"
            );
        }
        assert_eq!(
            chunks.iter().map(|(_, weight)| weight).sum::<usize>(),
            runs * 1000
        );
        let names =
            |walk: super::TextWalk<'_>| walk.map(|segment| segment.insert).collect::<Vec<_>>();
        let key = |index: usize| ScalarKey {
            insert: named(&format!("run:{index}")),
            offset: 500,
        };
        for from in 0..runs {
            let forward = names(order.walk(&key(from), true));
            let back = names(order.walk(&key(from), false));
            assert_eq!(
                forward,
                (from..runs)
                    .map(|index| named(&format!("run:{index}")))
                    .collect::<Vec<_>>()
            );
            assert_eq!(
                back,
                (0..=from)
                    .rev()
                    .map(|index| named(&format!("run:{index}")))
                    .collect::<Vec<_>>()
            );
        }
    }
}
