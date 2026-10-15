//! Eg-walker's replay (Gentle & Kleppmann, *Collaborative Text Editing with Eg-walker*, `EuroSys`
//! 2025, §3.2–3.6): walk events in log order, retreating and advancing the items of the events
//! between the current version and each event's parents, then apply the event, placing an
//! insertion by `FugueMax` (Weidner, Gentle & Kleppmann, *The Art of the Fugue*, Def. 4 and §IV;
//! the reference's `YjsMod`) and emitting it transformed to the end version. Two items concurrently
//! inserted with the same left origin and right parent are ordered by sequence, the earlier
//! first: the sequence replaces Fugue's replica id, and an event with no sequence yet is the last.
//!
//! The port follows `josephg/eg-walker-reference` (`src/index.ts`, BSD-2-Clause) item for item,
//! on runs: a run of items shares a state, and an insertion's later items have the item before
//! them as left origin, so a scan past concurrent items takes a run at a time. Siblings under one
//! left origin and right parent are indexed by rank, so an insertion into a gap many concurrent
//! insertions share starts its scan past the last that ranks before it, never at the first.

use std::collections::BTreeMap;

use crate::graph::Lv;
use crate::history::Side;
use crate::log::{Edit, Run};
use crate::siblings::Siblings;
use crate::source::Source;
use crate::tree::{Count, Span, Tree, INSERTED, NONE, NOT_YET, PLACEHOLDER};

/// One operation of the end version's text: what a replay emits.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Out<C> {
    Insert { pos: u32, content: Vec<C> },
    Delete { pos: u32, len: u32 },
}

/// The items a run of deletion events deleted: events `start..start + len` deleted items from
/// `first` up when `forward`, else from `first` down.
#[derive(Clone, Copy, Debug)]
struct Target {
    len: u32,
    first: Lv,
    forward: bool,
}

/// What a replay learns its placeholder's length from: the branch's content, whose length a
/// first replay compares the placeholder's excess against, or the content at the common version
/// itself, as the sequenced log stores each prefix's length. `Root` names a log whose every event
/// stands past one placeholder of that length: the replay starts from it and replays every event,
/// with no walk back to find a common version (one writer's branch, as protocol v19 §4.4 reads it).
/// `Rooted` is `Branch` for a log whose empty version holds `root` items, as a replica that
/// installed a snapshot and authored on it holds its events.
#[derive(Clone, Copy, Debug)]
pub enum Length {
    Branch(usize),
    Rooted { shown: usize, root: u32 },
    Common(u32),
    Root(u32),
}

/// A replay's state: its transient order, the insertions it placed under each left origin and
/// right parent, what each deletion it applied deleted, and the version it stands at.
pub struct Walker {
    tree: Tree,
    /// Each placed insertion that does not continue the event before it, by left origin and
    /// right parent: siblings under one pair stand in the order in rank order, since each was
    /// placed among the others by rank and every one was concurrent with the next.
    siblings: BTreeMap<(Lv, Lv), Siblings>,
    targets: BTreeMap<Lv, Target>,
    version: Vec<Lv>,
}

/// Push `start..end` onto a list of ranges visited from the highest down.
fn push_reversed(list: &mut Vec<(Lv, Lv)>, start: Lv, end: Lv) {
    if let Some(last) = list.last_mut() {
        if last.0 == end {
            last.0 = start;
            return;
        }
    }
    list.push((start, end));
}

impl Walker {
    /// A replay standing at `version`, over a text of at most `len` elements there.
    #[must_use]
    pub fn new(version: Vec<Lv>, len: u32) -> Self {
        Self {
            tree: Tree::placeholder(len),
            siblings: BTreeMap::new(),
            targets: BTreeMap::new(),
            version,
        }
    }

    #[must_use]
    pub const fn tree(&self) -> &Tree {
        &self.tree
    }

    /// The item ranges the deletion events `start..end` deleted.
    fn deleted(&self, start: Lv, end: Lv) -> Vec<(Lv, u32)> {
        let mut out = Vec::new();
        let first = self
            .targets
            .range(..=start)
            .next_back()
            .map_or(start, |(at, _)| *at);
        for (at, target) in self.targets.range(first..end) {
            let lo = start.max(*at);
            let hi = end.min(at + target.len);
            if lo >= hi {
                continue;
            }
            let offset = lo - at;
            let len = hi - lo;
            if target.forward {
                out.push((target.first + offset, len));
            } else {
                out.push((target.first - offset - len + 1, len));
            }
        }
        out
    }

    fn shift<C: Clone>(&mut self, log: &dyn Source<C>, start: Lv, end: Lv, delta: i32) {
        let mut pieces = Vec::new();
        log.pieces(start, end, |run, from, to| {
            pieces.push((
                run.start + from,
                run.start + to,
                matches!(run.edit, Edit::Insert { .. }),
            ));
        });
        if delta < 0 {
            pieces.reverse();
        }
        for (from, to, insert) in pieces {
            if insert {
                self.tree
                    .modify(from, to - from, &mut |span| span.cur += delta);
            } else {
                for (target, len) in self.deleted(from, to) {
                    self.tree.modify(target, len, &mut |span| span.cur += delta);
                }
            }
        }
    }

    /// Apply events `start..end`, emitting each transformed to the end version when `out` is
    /// given.
    fn apply<C: Clone>(
        &mut self,
        log: &dyn Source<C>,
        start: Lv,
        end: Lv,
        mut out: Option<&mut Vec<Out<C>>>,
    ) {
        let mut pieces = Vec::new();
        log.pieces(start, end, |run, from, to| {
            pieces.push((run.start, from, to));
        });
        for (run_start, from, to) in pieces {
            let run = log.run(run_start);
            match &run.edit {
                Edit::Insert { pos, content } => {
                    let content = &content[from as usize..to as usize];
                    let emitted = self.insert(log, run_start + from, pos + from, to - from);
                    if let Some(out) = out.as_deref_mut() {
                        out.push(Out::Insert {
                            pos: emitted,
                            content: content.to_vec(),
                        });
                    }
                }
                Edit::Delete { pos, forward, .. } => {
                    let len = to - from;
                    let low = if *forward { *pos } else { pos - (to - 1) };
                    self.delete(
                        run_start,
                        *pos,
                        *forward,
                        from,
                        low,
                        len,
                        out.as_deref_mut(),
                    );
                }
            }
        }
    }

    /// Place `len` items from `id` at `pos` of the current version; answers their place at the
    /// end version. A `pos` past the version's end places them at its end: an own record replays
    /// on every own record sequenced past its base, which can hold deletions its author never saw
    /// (a record its view left out as doomed that merged after all), as a deletion there drops
    /// the items the version already deleted.
    fn insert<C: Clone>(&mut self, log: &dyn Source<C>, id: Lv, pos: u32, len: u32) -> u32 {
        let pos = u32::try_from(self.tree.count(Count::Cur)).map_or(pos, |cur| pos.min(cur));
        let before = pos
            .checked_sub(1)
            .and_then(|last| self.tree.locate(Count::Cur, u64::from(last)));
        let (cursor, left) = match before {
            Some(before) => {
                let span = self.tree.span(before);
                (self.tree.after(before), span.id + before.item)
            }
            None => (self.tree.start(), NONE),
        };
        let known = self.tree.before(Count::Known, cursor);
        let right = if known < self.tree.count(Count::Known) {
            self.tree
                .locate(Count::Known, known)
                .map_or(NONE, |at| self.tree.span(at).id + at.item)
        } else {
            NONE
        };
        let mut end = self.tree.before(Count::End, cursor);
        let mut dest = cursor;
        let concurrent = self
            .tree
            .item(cursor)
            .is_some_and(|at| self.tree.span(at).cur == NOT_YET);
        let rank = log.rank(id);
        if concurrent {
            let left_rank = self.tree.rank(left);
            let right_rank = self.tree.rank_right(right);
            let mut scan = cursor;
            let mut scan_end = end;
            // Every item from the cursor to the last sibling ranking before the new item is in the
            // left origin's subtree and concurrent with it, so the scan passes them without
            // stopping, and nothing it carries survives passing a sibling: it resumes past it.
            if let Some(at) = self
                .sibling(log, id, left, right)
                .and_then(|sibling| self.tree.find(sibling))
            {
                scan = self.tree.past(at);
                scan_end = self.tree.before(Count::End, scan);
                dest = scan;
                end = scan_end;
            }
            let mut scanning = false;
            while let Some(other) = self.tree.item(scan) {
                let held = *self.tree.span(other);
                if held.cur != NOT_YET {
                    break;
                }
                // An origin shared with the new item has its rank: no walk up the tree. Concurrent
                // insertions into one gap all share both, so a scan past them costs a comparison
                // each.
                let origin = held.left_at(other.item);
                let other_left = if origin == left {
                    left_rank
                } else {
                    self.tree.rank(origin)
                };
                if other_left < left_rank {
                    break;
                }
                if other_left == left_rank {
                    let other_right = if held.right == right {
                        right_rank
                    } else {
                        self.tree.rank_right(held.right)
                    };
                    if other_right == right_rank && rank < log.rank(held.id + other.item) {
                        break;
                    }
                    scanning = other_right < right_rank;
                }
                if !held.end {
                    scan_end += u64::from(held.len - other.item);
                }
                scan = self.tree.past(other);
                if !scanning {
                    dest = scan;
                    end = scan_end;
                }
            }
        }
        if left.checked_add(1) != Some(id) {
            self.siblings.entry((left, right)).or_default().add(log, id);
        }
        self.tree.insert(
            dest,
            Span {
                id,
                len,
                left,
                right,
                cur: INSERTED,
                end: false,
            },
        );
        u32::try_from(end).unwrap_or(u32::MAX)
    }

    /// The last sibling under `left` and `right` ranking before `id`: a listed insertion, or the
    /// item after `left` in its run, which has `left` as its left origin without being listed.
    fn sibling<C: Clone>(&self, log: &dyn Source<C>, id: Lv, left: Lv, right: Lv) -> Option<Lv> {
        let rank = log.rank(id);
        let listed = self
            .siblings
            .get(&(left, right))
            .and_then(|siblings| siblings.floor(log, id));
        let next = left.checked_add(1).filter(|next| {
            self.tree.find(*next).is_some_and(|at| {
                let span = self.tree.span(at);
                span.left_at(at.item) == left && span.right == right
            }) && log.rank(*next) < rank
        });
        match (listed, next) {
            (Some(listed), Some(next)) => Some(if log.rank(listed) < log.rank(next) {
                next
            } else {
                listed
            }),
            (listed, next) => listed.or(next),
        }
    }

    /// Delete `len` items at current positions `low..low + len`: events `from..` of the run at
    /// `run_start`, which deletes at `pos`, forward or backward.
    #[expect(clippy::too_many_arguments, reason = "a deletion piece's whole place")]
    fn delete<C: Clone>(
        &mut self,
        run_start: Lv,
        pos: u32,
        forward: bool,
        from: u32,
        low: u32,
        len: u32,
        mut out: Option<&mut Vec<Out<C>>>,
    ) {
        let mut done = 0;
        while done < len {
            let Some(at) = self.tree.locate(Count::Cur, u64::from(low)) else {
                return;
            };
            let span = *self.tree.span(at);
            let taken = (len - done).min(span.len - at.item);
            let first = span.id + at.item;
            if !span.end {
                if let Some(out) = out.as_deref_mut() {
                    let end = self.tree.before(Count::End, at);
                    out.push(Out::Delete {
                        pos: u32::try_from(end).unwrap_or(u32::MAX),
                        len: taken,
                    });
                }
            }
            self.tree.modify(first, taken, &mut |span| {
                span.cur = 1;
                span.end = true;
            });
            if forward {
                self.targets.insert(
                    run_start + from + done,
                    Target {
                        len: taken,
                        first,
                        forward: true,
                    },
                );
            } else {
                // Positions `low + done ..` were deleted by the run's events from `pos − position`.
                let highest = low + done + taken - 1;
                self.targets.insert(
                    run_start + (pos - highest),
                    Target {
                        len: taken,
                        first: first + taken - 1,
                        forward: false,
                    },
                );
            }
            done += taken;
        }
    }

    /// Whether the replay placed or applied event `version`: what it can retreat.
    fn holds<C: Clone>(&self, run: &Run<C>, version: Lv) -> bool {
        match run.edit {
            Edit::Insert { .. } => self.tree.find(version).is_some(),
            Edit::Delete { .. } => !self.deleted(version, version + 1).is_empty(),
        }
    }

    /// Walk events `start..end` in log order: move to each piece's parents, then apply it.
    /// Answers false, stopping before the piece, when a piece stands behind the version the
    /// replay began at: an event it would retreat is one it never placed. Within a piece of the
    /// log, each event stands on the one before, so the lowest tells.
    pub fn traverse<C: Clone>(
        &mut self,
        log: &dyn Source<C>,
        start: Lv,
        end: Lv,
        mut out: Option<&mut Vec<Out<C>>>,
    ) -> bool {
        let mut pieces = Vec::new();
        log.history().pieces(start, end, |from, to, parents| {
            pieces.push((from, to, parents.to_vec()));
        });
        for (from, to, parents) in pieces {
            let (retreat, advance) = log.history().diff(&self.version, &parents);
            let mut held = true;
            for (lo, hi) in &retreat {
                log.pieces(*lo, *hi, |run, from, _| {
                    held = held && self.holds(run, run.start + from);
                });
            }
            if !held {
                return false;
            }
            for (lo, hi) in retreat.iter().rev() {
                self.shift(log, *lo, *hi, -1);
            }
            for (lo, hi) in &advance {
                self.shift(log, *lo, *hi, 1);
            }
            self.apply(log, from, to, out.as_deref_mut());
            self.version = vec![to - 1];
        }
        true
    }

    /// Walk the events of `ranges` without emitting, in a topological order that follows each
    /// chain to its end before turning to another: after a piece, the piece standing on its last
    /// event alone goes next, else the lowest piece left. Any topological order reaches the same
    /// state (Eg-walker §3.2); this one retreats and advances a writer's work once per switch,
    /// where log order would at every interleaved record.
    fn replay<C: Clone>(&mut self, log: &dyn Source<C>, ranges: &[(Lv, Lv)]) {
        let mut pieces: Vec<(Lv, Lv)> = Vec::new();
        let mut children: BTreeMap<Lv, Vec<usize>> = BTreeMap::new();
        for (start, end) in ranges {
            log.history().pieces(*start, *end, |from, to, parents| {
                if let [parent] = parents {
                    children.entry(*parent).or_default().push(pieces.len());
                }
                pieces.push((from, to));
            });
        }
        let mut done = vec![false; pieces.len()];
        let mut lowest = 0;
        let mut current: Option<usize> = None;
        for _ in 0..pieces.len() {
            let next = current
                .and_then(|at| children.get(&(pieces[at].1 - 1)))
                .and_then(|list| list.iter().copied().find(|child| !done[*child]));
            let pick = next.unwrap_or_else(|| {
                while done[lowest] {
                    lowest += 1;
                }
                lowest
            });
            let (from, to) = pieces[pick];
            self.traverse(log, from, to, None);
            done[pick] = true;
            current = Some(pick);
        }
    }

    /// A replay of `ranges`, every event `branch` holds past the common version `common`, standing
    /// on a placeholder exactly as long as the content at `common`. That length is what the
    /// replay learns: a first replay over a placeholder of an upper bound (an event per element)
    /// shows the bound's excess past `shown`, the content at `branch`, and a second replays over
    /// the exact one. A placeholder past the content is not inert: an insertion at the end takes
    /// it as right parent, and `FugueMax` then orders it otherwise than at the true end.
    fn stand<C: Clone>(
        log: &dyn Source<C>,
        common: Vec<Lv>,
        ranges: &[(Lv, Lv)],
        branch: &[Lv],
        length: Length,
    ) -> Self {
        let (shown, root) = match length {
            Length::Common(exact) | Length::Root(exact) => {
                let mut walker = Self::new(common, exact);
                walker.replay(log, ranges);
                return walker;
            }
            Length::Branch(shown) => (shown, 0),
            Length::Rooted { shown, root } => (shown, root),
        };
        let bound = root
            + if common.is_empty() {
                0
            } else {
                branch.iter().max().map_or(0, |max| max + 1)
            };
        let mut walker = Self::new(common.clone(), bound);
        walker.replay(log, ranges);
        let extra = walker.tree.count(Count::End).saturating_sub(shown as u64);
        if extra == 0 {
            return walker;
        }
        let exact = bound - u32::try_from(extra).unwrap_or(bound);
        let mut walker = Self::new(common, exact);
        walker.replay(log, ranges);
        walker
    }

    /// Merge the events of `merge` a branch at `branch` lacks into it, its placeholder's length
    /// learned from `length`, as `build` does. Answers the merged version.
    pub fn merge<C: Clone>(
        log: &dyn Source<C>,
        branch: &[Lv],
        length: Length,
        merge: &[Lv],
        out: &mut Vec<Out<C>>,
    ) -> Vec<Lv> {
        Self::build(log, branch, length, merge, out);
        let mut both = branch.to_vec();
        both.extend_from_slice(merge);
        log.history().dominators(&both)
    }

    /// Continue this replay, which holds every event a branch at `branch` holds past its base,
    /// with the events of `merge` the branch lacks, emitting each transformed to the branch's
    /// text: the cost of the events it brings and of what they retreat and advance, never of the
    /// history behind them. Answers false when one stands behind the replay's base; the replay is
    /// then spent, and `out` holds part of the merge.
    pub fn advance<C: Clone>(
        &mut self,
        log: &dyn Source<C>,
        branch: &[Lv],
        merge: &[Lv],
        out: &mut Vec<Out<C>>,
    ) -> bool {
        let (_, fresh) = log.history().diff(branch, merge);
        fresh
            .iter()
            .all(|(start, end)| self.traverse(log, *start, *end, Some(out)))
    }

    /// The replay of a merge of `merge` into a branch at `branch`, its placeholder's length
    /// learned from `length`: replay from their common version, with a placeholder for the text
    /// there, the events only the branch holds (and those both hold) without emitting, then the
    /// new ones, emitting each transformed to the branch's text.
    pub fn build<C: Clone>(
        log: &dyn Source<C>,
        branch: &[Lv],
        length: Length,
        merge: &[Lv],
        out: &mut Vec<Out<C>>,
    ) -> Self {
        let mut fresh = Vec::new();
        let mut conflicts = Vec::new();
        let common = if matches!(length, Length::Root(_)) {
            fresh = log.history().diff(branch, merge).1;
            let first = fresh.first().map_or(log.history().next(), |range| range.0);
            if first > 0 {
                conflicts.push((0, first));
            }
            Vec::new()
        } else {
            let common = log
                .history()
                .conflicting(branch, merge, |start, end, side| {
                    if side == Side::B {
                        push_reversed(&mut fresh, start, end);
                    } else {
                        push_reversed(&mut conflicts, start, end);
                    }
                });
            fresh.reverse();
            conflicts.reverse();
            common
        };
        let mut walker = Self::stand(log, common, &conflicts, branch, length);
        for (start, end) in fresh {
            walker.traverse(log, start, end, Some(out));
        }
        walker
    }

    /// Render the content at `version`, an earlier version than `head` (whose content is
    /// `content`; `length` as `merge` takes it), from the head: replay what `head` holds past their common version, step back to
    /// `version`, and read each item visible there. An item placed before the replay began is read
    /// from the head's content where the head still shows it, and from the deletion that removed
    /// it otherwise. `None` when such a deletion kept no content.
    #[must_use]
    pub fn render<C: Clone>(
        log: &dyn Source<C>,
        head: &[Lv],
        content: &[C],
        length: Length,
        version: &[Lv],
    ) -> Option<Vec<C>> {
        let mut walker = Self::standing(log, head, length, version);
        walker.at(log, content, version)
    }

    /// The replay `render` steps back from: what `head` holds past its common version with
    /// `version`. Read at `version` (`Walker::at`) and then at later versions whose events it
    /// placed (`Walker::forward`), it renders each at the cost of the events between them, never
    /// of the head's history again.
    #[must_use]
    pub fn standing<C: Clone>(
        log: &dyn Source<C>,
        head: &[Lv],
        length: Length,
        version: &[Lv],
    ) -> Self {
        let mut spans = Vec::new();
        let common = if matches!(length, Length::Root(_)) {
            let next = log.history().next();
            if next > 0 {
                spans.push((0, next));
            }
            Vec::new()
        } else {
            let common = log.history().conflicting(head, version, |start, end, _| {
                push_reversed(&mut spans, start, end);
            });
            spans.reverse();
            common
        };
        Self::stand(log, common, &spans, head, length)
    }

    /// The content at `version`, the replay stepped there from where it stands, `content` being
    /// the content of the head it was replayed from.
    pub fn at<C: Clone>(
        &mut self,
        log: &dyn Source<C>,
        content: &[C],
        version: &[Lv],
    ) -> Option<Vec<C>> {
        let (retreat, advance) = log.history().diff(&self.version, version);
        self.step(log, content, version, &retreat, &advance)
    }

    /// The content at `version`, a version past the one the replay stands at whose every event
    /// past it the replay placed: an outer `None` when it is not one, and a fresh replay is due.
    /// It costs the events between the two versions, never the head's history.
    pub fn forward<C: Clone>(
        &mut self,
        log: &dyn Source<C>,
        content: &[C],
        version: &[Lv],
    ) -> Option<Option<Vec<C>>> {
        let (retreat, advance) = log.history().diff(&self.version, version);
        if !retreat.is_empty() {
            return None;
        }
        let mut held = true;
        for (lo, hi) in &advance {
            log.pieces(*lo, *hi, |run, from, _| {
                held = held && self.holds(run, run.start + from);
            });
        }
        held.then(|| self.step(log, content, version, &retreat, &advance))
    }

    fn step<C: Clone>(
        &mut self,
        log: &dyn Source<C>,
        content: &[C],
        version: &[Lv],
        retreat: &[(Lv, Lv)],
        advance: &[(Lv, Lv)],
    ) -> Option<Vec<C>> {
        for (lo, hi) in retreat.iter().rev() {
            self.shift(log, *lo, *hi, -1);
        }
        for (lo, hi) in advance {
            self.shift(log, *lo, *hi, 1);
        }
        self.version = version.to_vec();
        let mut removed: BTreeMap<Lv, Lv> = BTreeMap::new();
        for (start, target) in &self.targets {
            for step in 0..target.len {
                let id = if target.forward {
                    target.first + step
                } else {
                    target.first - step
                };
                if id >= PLACEHOLDER {
                    removed.insert(id, start + step);
                }
            }
        }
        let mut out = Vec::new();
        let mut end = 0usize;
        for span in self.tree.spans() {
            for step in 0..span.len {
                let id = span.id + step;
                if span.cur == INSERTED {
                    let element = if id < PLACEHOLDER {
                        log.inserted(id)?
                    } else if span.end {
                        log.deleted(*removed.get(&id)?)?
                    } else {
                        content.get(end)?.clone()
                    };
                    out.push(element);
                }
                if !span.end {
                    end += 1;
                }
            }
        }
        Some(out)
    }
}
