use std::{collections::HashSet, sync::Arc};

use imbl::{HashMap as PersistentMap, HashSet as PersistentSet, OrdMap as PersistentOrdMap};

use super::{
    order::{Chunk, Cursor, Item, Order},
    text::ScalarKey,
    TextSegment,
};

#[cfg(test)]
use super::order::CHUNK_MAX;

#[derive(Clone)]
pub(super) struct OrderEntry {
    segment: TextSegment,
    visible: usize,
}

impl Item for OrderEntry {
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
    order: Order<OrderEntry>,
    locations: PersistentMap<Arc<str>, PersistentOrdMap<u16, u128>>,
}

impl TextOrder {
    pub(super) fn replace(
        &mut self,
        segments: &[TextSegment],
        visible_inserts: &PersistentSet<String>,
        retracted: &PersistentMap<ScalarKey, usize>,
    ) {
        let entries = segments
            .iter()
            .cloned()
            .map(|segment| OrderEntry {
                visible: Self::visible(&segment, visible_inserts, retracted),
                segment,
            })
            .collect::<Vec<_>>();
        let mut locations = PersistentMap::new();
        self.order
            .replace(&entries, &mut |chunk| Self::index(&mut locations, chunk));
        self.locations = locations;
    }

    pub(super) fn insert_after(
        &mut self,
        predecessor: Option<&ScalarKey>,
        segment: TextSegment,
        visible_inserts: &PersistentSet<String>,
        retracted: &PersistentMap<ScalarKey, usize>,
    ) -> usize {
        let visible = Self::visible(&segment, visible_inserts, retracted);
        let entry = OrderEntry { segment, visible };
        let label = predecessor.map(|predecessor| {
            Self::label(&self.locations, predecessor).expect("ordered scalar has a chunk")
        });
        let Self { order, locations } = self;
        let mut index = |chunk: &Chunk<OrderEntry>| Self::index(locations, chunk);
        if order.is_empty() {
            order.seed(entry, &mut index);
            return 0;
        }
        let (Some(predecessor), Some(label)) = (predecessor, label) else {
            let label = order.first().expect("ordered text has chunks").label;
            return order.edit(label, |entries| entries.insert(0, entry), &mut index);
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
                    let source = entries[at].segment.clone();
                    entries[at].segment.last = offset;
                    entries[at].visible =
                        Self::visible(&entries[at].segment, visible_inserts, retracted);
                    let right = TextSegment {
                        insert: Arc::clone(&source.insert),
                        first: offset + 1,
                        last: source.last,
                        depth: source.depth + usize::from(offset + 1 - source.first),
                    };
                    entries.insert(
                        at + 1,
                        OrderEntry {
                            visible: Self::visible(&right, visible_inserts, retracted),
                            segment: right,
                        },
                    );
                }
                entries.insert(at + 1, entry);
            },
            &mut index,
        )
    }

    pub(super) fn refresh_insert(
        &mut self,
        insert: &str,
        visible_inserts: &PersistentSet<String>,
        retracted: &PersistentMap<ScalarKey, usize>,
    ) {
        let Some(starts) = self.locations.get(insert) else {
            return;
        };
        let labels = starts.values().copied().collect::<HashSet<_>>();
        let Self { order, locations } = self;
        for label in labels {
            order.edit(
                label,
                |entries| {
                    for entry in entries.iter_mut() {
                        if entry.segment.insert.as_ref() == insert {
                            entry.visible =
                                Self::visible(&entry.segment, visible_inserts, retracted);
                        }
                    }
                },
                &mut |chunk| Self::index(locations, chunk),
            );
        }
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
            insert: Arc::clone(&last.insert),
            offset: last.last,
        })
    }

    pub(super) fn segments(&self) -> Vec<TextSegment> {
        self.order
            .chunks()
            .into_iter()
            .flat_map(|chunk| {
                chunk
                    .entries
                    .iter()
                    .map(|entry| entry.segment.clone())
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    pub(super) fn position(&self, start: usize) -> TextOrderPosition<'_> {
        self.order.position(start)
    }

    pub(super) fn next<'a>(
        &'a self,
        position: &mut TextOrderPosition<'a>,
    ) -> Option<&'a TextSegment> {
        self.order.next(position).map(|entry| &entry.segment)
    }

    pub(super) fn length(&self) -> usize {
        self.order.length()
    }

    pub(super) fn visible_before(
        &self,
        key: &ScalarKey,
        visible_inserts: &PersistentSet<String>,
        retracted: &PersistentMap<ScalarKey, usize>,
    ) -> Option<usize> {
        let label = Self::label(&self.locations, key)?;
        let chunk = self.order.find(label)?;
        let mut before = self.order.prefix(label);
        for entry in &chunk.entries {
            let segment = &entry.segment;
            if segment.contains(key) {
                if entry.visible == usize::from(segment.last - segment.first) + 1 {
                    before += usize::from(key.offset - segment.first);
                } else if entry.visible > 0 && segment.first < key.offset {
                    before += Self::visible(
                        &TextSegment {
                            insert: Arc::clone(&segment.insert),
                            first: segment.first,
                            last: key.offset - 1,
                            depth: segment.depth,
                        },
                        visible_inserts,
                        retracted,
                    );
                }
                return Some(before);
            }
            before += entry.visible;
        }
        None
    }

    pub(super) fn scalar(
        &self,
        index: usize,
        retracted: &PersistentMap<ScalarKey, usize>,
    ) -> Option<ScalarKey> {
        let position = self.position(index);
        let entry = position.current?.entries.get(position.entry)?;
        let segment = &entry.segment;
        let offset = if entry.visible == usize::from(segment.last - segment.first) + 1 {
            segment.first + u16::try_from(position.skip).ok()?
        } else {
            (segment.first..=segment.last)
                .filter(|offset| {
                    !retracted.contains_key(&ScalarKey {
                        insert: Arc::clone(&segment.insert),
                        offset: *offset,
                    })
                })
                .nth(position.skip)?
        };
        Some(ScalarKey {
            insert: Arc::clone(&segment.insert),
            offset,
        })
    }

    fn label(
        locations: &PersistentMap<Arc<str>, PersistentOrdMap<u16, u128>>,
        key: &ScalarKey,
    ) -> Option<u128> {
        locations
            .get(&key.insert)?
            .range(..=key.offset)
            .next_back()
            .map(|(_, label)| *label)
    }

    fn visible(
        segment: &TextSegment,
        visible_inserts: &PersistentSet<String>,
        retracted: &PersistentMap<ScalarKey, usize>,
    ) -> usize {
        if !visible_inserts.contains(segment.insert.as_ref()) {
            return 0;
        }
        let length = usize::from(segment.last - segment.first) + 1;
        length
            - (segment.first..=segment.last)
                .filter(|offset| {
                    retracted.contains_key(&ScalarKey {
                        insert: Arc::clone(&segment.insert),
                        offset: *offset,
                    })
                })
                .count()
    }

    fn index(
        locations: &mut PersistentMap<Arc<str>, PersistentOrdMap<u16, u128>>,
        chunk: &Chunk<OrderEntry>,
    ) {
        for entry in &chunk.entries {
            if locations
                .get(&entry.segment.insert)
                .and_then(|starts| starts.get(&entry.segment.first))
                == Some(&chunk.label)
            {
                continue;
            }
            locations
                .entry(Arc::clone(&entry.segment.insert))
                .or_default()
                .insert(entry.segment.first, chunk.label);
        }
    }
}

impl TextSegment {
    fn contains(&self, key: &ScalarKey) -> bool {
        self.insert == key.insert && self.first <= key.offset && key.offset <= self.last
    }
}

#[cfg(test)]
mod tests {
    use std::{sync::Arc, time::Instant};

    use imbl::{HashMap, HashSet};

    use super::{ScalarKey, TextOrder, TextSegment, CHUNK_MAX};

    #[test]
    fn visible_continuation_skips_zero_weight_subtrees() {
        for count in [1_024, 16_384] {
            let segments = (0..count)
                .map(|index| TextSegment {
                    insert: Arc::from(format!("insert:{index}")),
                    first: 0,
                    last: 0,
                    depth: index,
                })
                .collect::<Vec<_>>();
            let visible = [String::from("insert:0"), format!("insert:{}", count - 1)]
                .into_iter()
                .collect();
            let mut order = TextOrder::default();
            order.replace(&segments, &visible, &HashMap::new());
            let mut position = order.position(0);
            assert_eq!(
                order.next(&mut position).unwrap().insert.as_ref(),
                "insert:0"
            );
            assert_eq!(
                order.next(&mut position).unwrap().insert.as_ref(),
                format!("insert:{}", count - 1)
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
                insert: Arc::from(format!("chain:{index}")),
                first: 0,
                last: 0,
                depth: index,
            })
            .collect::<Vec<_>>();
        segments.extend([
            TextSegment {
                insert: Arc::from("root"),
                first: 0,
                last: 0,
                depth: 0,
            },
            TextSegment {
                insert: Arc::from("child"),
                first: 0,
                last: 1,
                depth: 1,
            },
            TextSegment {
                insert: Arc::from("root"),
                first: 1,
                last: 2,
                depth: 1,
            },
            TextSegment {
                insert: Arc::from("tail"),
                first: 0,
                last: 0,
                depth: 3,
            },
            TextSegment {
                insert: Arc::from("next"),
                first: 0,
                last: 0,
                depth: 0,
            },
        ]);
        let mut order = TextOrder::default();
        order.replace(&segments, &HashSet::new(), &HashMap::new());
        for index in 0..CHUNK_MAX * 3 {
            let key = ScalarKey {
                insert: Arc::from(format!("chain:{index}")),
                offset: 0,
            };
            let last = order.subtree_last(&key).expect("subtree end");
            assert_eq!(last.insert.as_ref(), "chain:191");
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
                    insert: Arc::from(insert),
                    offset,
                })
                .expect("subtree end");
            assert_eq!(
                (last.insert.as_ref(), last.offset),
                (expected_insert, expected_offset)
            );
        }
    }

    #[test]
    fn visible_ranks_cross_hidden_chunks_and_retracted_run_boundaries() {
        let segments = (0..CHUNK_MAX * 3)
            .map(|index| TextSegment {
                insert: Arc::from(format!("run:{index}")),
                first: 0,
                last: 3,
                depth: 0,
            })
            .collect::<Vec<_>>();
        let first = &segments[0].insert;
        let last = &segments[CHUNK_MAX * 3 - 1].insert;
        let mut visible = HashSet::from_iter([first.to_string(), last.to_string()]);
        let retracted = HashMap::from_iter([
            (
                ScalarKey {
                    insert: Arc::clone(first),
                    offset: 1,
                },
                1,
            ),
            (
                ScalarKey {
                    insert: Arc::clone(first),
                    offset: 3,
                },
                1,
            ),
            (
                ScalarKey {
                    insert: Arc::clone(last),
                    offset: 0,
                },
                1,
            ),
            (
                ScalarKey {
                    insert: Arc::clone(last),
                    offset: 2,
                },
                1,
            ),
        ]);
        let mut order = TextOrder::default();
        order.replace(&segments, &visible, &retracted);
        let held = order.clone();
        let expected = [(first, 0), (first, 2), (last, 1), (last, 3)];
        for (index, (insert, offset)) in expected.into_iter().enumerate() {
            let key = order.scalar(index, &retracted).expect("visible scalar");
            assert_eq!((&key.insert, key.offset), (insert, offset));
            assert_eq!(
                order.visible_before(&key, &visible, &retracted),
                Some(index)
            );
        }
        let hidden = ScalarKey {
            insert: Arc::clone(&segments[CHUNK_MAX].insert),
            offset: 2,
        };
        assert_eq!(order.visible_before(&hidden, &visible, &retracted), Some(2));
        assert!(order.scalar(4, &retracted).is_none());

        visible.remove(first.as_ref());
        order.refresh_insert(first, &visible, &retracted);
        let key = order.scalar(0, &retracted).expect("remaining scalar");
        assert_eq!((&key.insert, key.offset), (last, 1));
        assert_eq!(order.visible_before(&hidden, &visible, &retracted), Some(0));
        assert_eq!(
            held.scalar(0, &retracted).expect("held scalar").insert,
            *first
        );
    }

    fn measure(base: usize, insertions: usize, middle: bool) -> (u128, usize) {
        let segments = (0..base)
            .map(|index| TextSegment {
                insert: Arc::from(format!("base:{index}")),
                first: 0,
                last: 0,
                depth: 0,
            })
            .collect::<Vec<_>>();
        let mut order = TextOrder::default();
        order.replace(&segments, &HashSet::new(), &HashMap::new());
        let predecessor = middle.then(|| ScalarKey {
            insert: Arc::clone(&segments[base / 2].insert),
            offset: 0,
        });
        let started = Instant::now();
        let mut relabeled = 0;
        for index in 0..insertions {
            relabeled += order.insert_after(
                predecessor.as_ref(),
                TextSegment {
                    insert: Arc::from(format!("insert:{index}")),
                    first: 0,
                    last: 0,
                    depth: 0,
                },
                &HashSet::new(),
                &HashMap::new(),
            );
        }
        (started.elapsed().as_micros(), relabeled)
    }

    fn densest(base: usize, insertions: usize) -> (u128, usize, usize) {
        let segments = (0..base)
            .map(|index| TextSegment {
                insert: Arc::from(format!("base:{index}")),
                first: 0,
                last: 0,
                depth: 0,
            })
            .collect::<Vec<_>>();
        let mut order = TextOrder::default();
        order.replace(&segments, &HashSet::new(), &HashMap::new());
        let mut predecessor = ScalarKey {
            insert: Arc::clone(&segments[base / 2].insert),
            offset: 0,
        };
        let started = Instant::now();
        let mut total = 0;
        let mut widest = 0;
        for index in 0..insertions {
            let spread = order.insert_after(
                Some(&predecessor),
                TextSegment {
                    insert: Arc::from(format!("dense:{index}")),
                    first: 0,
                    last: 0,
                    depth: 0,
                },
                &HashSet::new(),
                &HashMap::new(),
            );
            total += spread;
            widest = widest.max(spread);
            if spread > 0 {
                let chunks = order.order.chunks();
                let dense = chunks
                    .windows(2)
                    .min_by_key(|pair| pair[1].label - pair[0].label)
                    .expect("multiple order chunks");
                let segment = &dense[0].entries.last().expect("chunk entry").segment;
                predecessor = ScalarKey {
                    insert: Arc::clone(&segment.insert),
                    offset: segment.last,
                };
            }
        }
        (started.elapsed().as_micros(), total, widest)
    }

    #[test]
    #[ignore = "release order-maintenance measurement"]
    fn repeated_front_and_middle_insertions_relabel_bounded_local_windows() {
        let small_front = measure(10_000, 10_000, false);
        let large_front = measure(100_000, 100_000, false);
        let small_middle = measure(10_000, 10_000, true);
        let large_middle = measure(100_000, 100_000, true);
        let dense = densest(100_000, 100_000);
        println!(
            "same-gap order: front 10k={}us/{} labels 100k={}us/{} labels | middle 10k={}us/{} labels 100k={}us/{} labels | densest 100k={}us/{} labels max {}",
            small_front.0,
            small_front.1,
            large_front.0,
            large_front.1,
            small_middle.0,
            small_middle.1,
            large_middle.0,
            large_middle.1,
            dense.0,
            dense.1,
            dense.2
        );
        // Relabels are amortized, not windowed: one may span most of the order, but together
        // they stay a fraction of the insertions (see `Order::spread`).
        assert!(large_front.1 < 100_000 / 4);
        assert!(large_middle.1 < 100_000 / 4);
        assert!(dense.1 < 100_000 / 4);
        assert!(large_front.0 * 10_000 < small_front.0.max(1) * 100_000 * 4);
        assert!(large_middle.0 * 10_000 < small_middle.0.max(1) * 100_000 * 4);
    }
}
