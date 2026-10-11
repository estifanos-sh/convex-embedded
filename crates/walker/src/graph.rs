//! The causal graph: every event's parents, stored as runs of events each standing on the one
//! before it. Its diff and conflict walks are those of Eg-walker's reference implementation
//! (`josephg/eg-walker-reference`, `src/causal-graph.ts`, BSD-2-Clause): a max-heap over local
//! versions that walks back from two frontiers until only their shared past is left.

use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap};

/// A local version: an event's index in the log, which is also its sequence.
pub type Lv = u32;

/// Event ranges `start..end`, ascending.
pub type Ranges = Vec<(Lv, Lv)>;

/// Events `start..end`, each standing on the one before it; the first on `parents`.
#[derive(Clone, Debug)]
struct Entry {
    start: Lv,
    end: Lv,
    parents: Vec<Lv>,
}

/// Which frontier's history an event is in, during a walk back from two.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Side {
    A = 0,
    B = 1,
    Shared = 2,
}

#[derive(Clone, Debug, Default)]
pub struct Graph {
    entries: Vec<Entry>,
    heads: Vec<Lv>,
}

/// A frontier being walked back, highest version first, as the reference's `TimePoint`.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Point {
    versions: Vec<Lv>,
    side: Side,
}

impl Ord for Point {
    fn cmp(&self, other: &Self) -> Ordering {
        for (at, version) in self.versions.iter().enumerate() {
            let Some(theirs) = other.versions.get(at) else {
                return Ordering::Greater;
            };
            match version.cmp(theirs) {
                Ordering::Equal => {}
                unequal => return unequal,
            }
        }
        if self.versions.len() < other.versions.len() {
            return Ordering::Less;
        }
        self.side.cmp(&other.side)
    }
}

impl PartialOrd for Point {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn descending(versions: &[Lv]) -> Vec<Lv> {
    let mut sorted = versions.to_vec();
    sorted.sort_unstable_by(|a, b| b.cmp(a));
    sorted
}

/// Queue `version` as held by `side`; one held by both sides is shared.
fn enqueue(
    sides: &mut HashMap<Lv, Side>,
    version: Lv,
    side: Side,
    queue: &mut BinaryHeap<Lv>,
    shared: &mut usize,
) {
    match sides.get(&version).copied() {
        None => {
            queue.push(version);
            sides.insert(version, side);
            if side == Side::Shared {
                *shared += 1;
            }
        }
        Some(held) if held != side && held != Side::Shared => {
            sides.insert(version, Side::Shared);
            *shared += 1;
        }
        Some(_) => {}
    }
}

/// Push `start..end` onto a list of ranges built from the highest down.
fn push_reversed(list: &mut Vec<(Lv, Lv)>, start: Lv, end: Lv) {
    if let Some(last) = list.last_mut() {
        if last.0 == end {
            last.0 = start;
            return;
        }
    }
    list.push((start, end));
}

impl Graph {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The next event's version.
    #[must_use]
    pub fn next(&self) -> Lv {
        self.entries.last().map_or(0, |entry| entry.end)
    }

    /// The frontier of every event.
    #[must_use]
    pub fn heads(&self) -> &[Lv] {
        &self.heads
    }

    /// Add `len` events, the first standing on `parents`; answers the first's version.
    pub fn add(&mut self, len: Lv, parents: &[Lv]) -> Lv {
        let start = self.next();
        let end = start + len;
        match self.entries.last_mut() {
            Some(last) if parents.len() == 1 && parents[0] + 1 == start && last.end == start => {
                last.end = end;
            }
            _ => self.entries.push(Entry {
                start,
                end,
                parents: parents.to_vec(),
            }),
        }
        self.heads.retain(|head| !parents.contains(head));
        self.heads.push(end - 1);
        self.heads.sort_unstable();
        self.debug_parents(parents, start);
        start
    }

    fn debug_parents(&self, parents: &[Lv], start: Lv) {
        debug_assert!(parents.iter().all(|parent| *parent < start));
        let _ = self;
    }

    fn entry(&self, version: Lv) -> &Entry {
        let at = self
            .entries
            .partition_point(|entry| entry.end <= version)
            .min(self.entries.len() - 1);
        &self.entries[at]
    }

    /// The parents of event `version`.
    #[must_use]
    pub fn parents(&self, version: Lv) -> Vec<Lv> {
        let entry = self.entry(version);
        if version > entry.start {
            vec![version - 1]
        } else {
            entry.parents.clone()
        }
    }

    /// Every entry's events and the parents its first stands on, in log order.
    pub fn entries(&self) -> impl Iterator<Item = (Lv, Lv, &[Lv])> {
        self.entries
            .iter()
            .map(|entry| (entry.start, entry.end, entry.parents.as_slice()))
    }

    /// The pieces of `start..end` that each stand on one set of parents, in order.
    pub fn pieces(&self, start: Lv, end: Lv, mut visit: impl FnMut(Lv, Lv, &[Lv])) {
        let mut at = start;
        while at < end {
            let entry = self.entry(at);
            let stop = entry.end.min(end);
            if at == entry.start {
                visit(at, stop, &entry.parents);
            } else {
                visit(at, stop, &[at - 1]);
            }
            at = stop;
        }
    }

    /// The events only `a` holds and only `b` holds, as ascending ranges.
    #[must_use]
    pub fn diff(&self, a: &[Lv], b: &[Lv]) -> (Ranges, Ranges) {
        if a == b {
            return (Vec::new(), Vec::new());
        }
        let mut sides: HashMap<Lv, Side> = HashMap::new();
        let mut queue: BinaryHeap<Lv> = BinaryHeap::new();
        let mut shared = 0usize;
        for version in a {
            enqueue(&mut sides, *version, Side::A, &mut queue, &mut shared);
        }
        for version in b {
            enqueue(&mut sides, *version, Side::B, &mut queue, &mut shared);
        }
        let mut only_a = Vec::new();
        let mut only_b = Vec::new();
        let mut mark = |start: Lv, last: Lv, side: Side| match side {
            Side::A => push_reversed(&mut only_a, start, last + 1),
            Side::B => push_reversed(&mut only_b, start, last + 1),
            Side::Shared => {}
        };
        while queue.len() > shared {
            let Some(mut version) = queue.pop() else {
                break;
            };
            let Some(mut side) = sides.remove(&version) else {
                break;
            };
            if side == Side::Shared {
                shared -= 1;
            }
            let entry = self.entry(version);
            while let Some(&next) = queue.peek() {
                if next < entry.start {
                    break;
                }
                queue.pop();
                let Some(theirs) = sides.remove(&next) else {
                    continue;
                };
                if theirs == Side::Shared {
                    shared -= 1;
                }
                if theirs != side {
                    mark(next + 1, version, side);
                    version = next;
                    side = Side::Shared;
                }
            }
            mark(entry.start, version, side);
            let parents = entry.parents.clone();
            for parent in parents {
                enqueue(&mut sides, parent, side, &mut queue, &mut shared);
            }
        }
        only_a.reverse();
        only_b.reverse();
        (only_a, only_b)
    }

    /// Walk back from `a` and `b` to their latest common version, visiting every range on the
    /// way, highest first, with the side whose history holds it. Answers the common version.
    pub fn conflicting(&self, a: &[Lv], b: &[Lv], mut visit: impl FnMut(Lv, Lv, Side)) -> Vec<Lv> {
        let mut queue: BinaryHeap<Point> = BinaryHeap::new();
        queue.push(Point {
            versions: descending(a),
            side: Side::A,
        });
        queue.push(Point {
            versions: descending(b),
            side: Side::B,
        });
        loop {
            let Some(Point {
                mut versions,
                mut side,
            }) = queue.pop()
            else {
                return Vec::new();
            };
            if versions.is_empty() {
                return Vec::new();
            }
            while let Some(peek) = queue.peek() {
                if peek.versions != versions {
                    break;
                }
                if peek.side != side {
                    side = Side::Shared;
                }
                queue.pop();
            }
            if queue.is_empty() {
                versions.reverse();
                return versions;
            }
            for version in versions.iter().skip(1) {
                queue.push(Point {
                    versions: vec![*version],
                    side,
                });
            }
            let last = versions[0];
            let entry = self.entry(last);
            let start = entry.start;
            let mut end = last + 1;
            loop {
                let Some(peek) = queue.peek() else {
                    return vec![end - 1];
                };
                if peek.versions.first().is_some_and(|first| *first >= start) {
                    let Some(Point {
                        versions: theirs,
                        side: their_side,
                    }) = queue.pop()
                    else {
                        break;
                    };
                    let top = theirs[0];
                    if top + 1 < end {
                        visit(top + 1, end, side);
                        end = top + 1;
                    }
                    if their_side != side {
                        side = Side::Shared;
                    }
                    for version in theirs.iter().skip(1) {
                        queue.push(Point {
                            versions: vec![*version],
                            side: their_side,
                        });
                    }
                } else {
                    visit(start, end, side);
                    queue.push(Point {
                        versions: descending(&entry.parents),
                        side,
                    });
                    break;
                }
            }
        }
    }

    /// Whether `version` (a frontier) holds event `target`: a walk back from the frontier that
    /// stops at the first entry reaching down to it.
    #[must_use]
    pub fn contains(&self, version: &[Lv], target: Lv) -> bool {
        if version.contains(&target) {
            return true;
        }
        let mut queue: BinaryHeap<Lv> = version.iter().copied().filter(|v| *v > target).collect();
        while let Some(version) = queue.pop() {
            let entry = self.entry(version);
            if entry.start <= target {
                return true;
            }
            while queue.peek().is_some_and(|next| *next >= entry.start) {
                queue.pop();
            }
            for parent in &entry.parents {
                if *parent == target {
                    return true;
                }
                if *parent > target {
                    queue.push(*parent);
                }
            }
        }
        false
    }

    /// The minimal frontier of the union of `versions`: one walk back from them all, in which an
    /// input reached from a later one is dominated.
    #[must_use]
    pub fn dominators(&self, versions: &[Lv]) -> Vec<Lv> {
        let mut sorted = versions.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        match sorted.as_slice() {
            [] | [_] => return sorted,
            [low, high] => {
                return if self.contains(&[*high], *low) {
                    vec![*high]
                } else {
                    sorted
                };
            }
            _ => {}
        }
        // An input is encoded even, a version reached from one odd, so the two order together.
        let mut queue: BinaryHeap<u64> = sorted.iter().map(|v| u64::from(*v) * 2).collect();
        let mut remaining = sorted.len();
        let mut out = Vec::new();
        while remaining > 0 {
            let Some(encoded) = queue.pop() else {
                break;
            };
            let version = Lv::try_from(encoded >> 1).unwrap_or(Lv::MAX);
            if encoded % 2 == 0 {
                out.push(version);
                remaining -= 1;
            }
            let entry = self.entry(version);
            while queue
                .peek()
                .is_some_and(|next| *next >= u64::from(entry.start) * 2)
            {
                if queue.pop().is_some_and(|next| next % 2 == 0) {
                    remaining -= 1;
                }
            }
            for parent in &entry.parents {
                queue.push(u64::from(*parent) * 2 + 1);
            }
        }
        out.reverse();
        out
    }
}
