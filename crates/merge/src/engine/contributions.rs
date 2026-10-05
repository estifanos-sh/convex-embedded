//! The contributions one slot retains — a cell, or one map key — with the maximal ones indexed
//! apart, so a page of either costs O(log H + page) and a contribution's disposition never depends
//! on which page it lands on.
//!
//! Both orders run by descending priority. A contribution's author saw only groups below it in
//! priority (a group's height exceeds every height it merged), and what an author saw is closed
//! under causality, so the maximal set is the live contributions no higher maximal one saw.

use std::sync::Arc;

use imbl::{OrdMap as PersistentOrdMap, Vector as PersistentVector};

use crate::hash::{PersistentMap, PersistentSet};

use super::order::{Chunk, Item, Order};
use super::{OpKey, OpRef, Priority};

#[cfg(test)]
thread_local! {
    /// Causal comparisons the link searches made on this thread: counted work for cost gates.
    pub(super) static SAW: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(super) fn saw(later: &OpRef, earlier: &OpRef) -> bool {
    #[cfg(test)]
    SAW.with(|count| count.set(count.get() + 1));
    later.saw(earlier)
}

#[derive(Clone)]
pub(super) struct Contribution {
    priority: Priority,
    pub(super) op: OpRef,
}

impl Item for Contribution {
    fn weight(&self) -> usize {
        1
    }

    fn depth(&self) -> usize {
        0
    }
}

#[derive(Clone, Default)]
pub(super) struct Contributions {
    retained: Order<Contribution>,
    maximal: Order<Contribution>,
    /// Each actor's contributions by ascending priority. An actor's groups are sequential, so
    /// what one saw of an actor is a prefix of that actor's list, and the ones that saw a given
    /// contribution are a suffix: each search is a bisection, never a walk of the history.
    actors: PersistentOrdMap<Arc<str>, PersistentVector<OpRef>>,
    /// What directly replaced each contribution, and what each one directly replaced.
    replacers: PersistentMap<OpKey, PersistentOrdMap<Priority, OpRef>>,
    replaced: PersistentMap<OpKey, Vec<OpRef>>,
    /// Contributions released once: only one of these can return beneath a contribution that saw
    /// it, since causal delivery brings nothing an author saw after what it wrote.
    departed: PersistentSet<OpKey>,
}

impl Contributions {
    pub(super) fn retain(&mut self, op: &OpRef) {
        insert(&mut self.retained, op);
        let own = self.actors.entry(Arc::clone(&op.group.actor)).or_default();
        let priority = op.priority();
        let at = bisect(own.len(), |index| own[index].priority() < priority);
        if own.get(at).is_none_or(|held| held.key() != op.key()) {
            own.insert(at, op.clone());
        }
        self.link(op);
        if self.departed.remove(&op.key()).is_some() {
            for above in self.first_seers(op) {
                self.unlink(&above);
                self.link(&above);
            }
        }
    }

    pub(super) fn release(&mut self, op: &OpRef) {
        remove(&mut self.retained, &op.priority());
        if let Some(own) = self.actors.get_mut(&op.group.actor) {
            let priority = op.priority();
            let at = bisect(own.len(), |index| own[index].priority() < priority);
            if own.get(at).is_some_and(|held| held.key() == op.key()) {
                own.remove(at);
            }
            if own.is_empty() {
                self.actors.remove(&op.group.actor);
            }
        }
        self.unlink(op);
        let above: Vec<OpRef> = self
            .replacers
            .remove(&op.key())
            .map_or_default(|replacers| replacers.values().cloned().collect());
        for replacer in &above {
            self.unlink(replacer);
            self.link(replacer);
        }
        self.departed.insert(op.key());
    }

    /// The contributions `op` directly replaced: per actor, the latest one it saw, less any other
    /// such one saw. Costs the slot's actors times the log of each one's history.
    fn direct(&self, op: &OpRef) -> Vec<OpRef> {
        let priority = op.priority();
        let latest: Vec<&OpRef> = self
            .actors
            .values()
            .filter_map(|own| {
                let below = bisect(own.len(), |index| own[index].priority() < priority);
                let seen = bisect(below, |index| saw(op, &own[index]));
                seen.checked_sub(1).map(|index| &own[index])
            })
            .collect();
        latest
            .iter()
            .filter(|candidate| {
                !latest
                    .iter()
                    .any(|other| other.key() != candidate.key() && other.saw(candidate))
            })
            .map(|candidate| (*candidate).clone())
            .collect()
    }

    /// Per actor, the earliest contribution above `op` that saw it: the only ones that can have
    /// replaced it directly.
    fn first_seers(&self, op: &OpRef) -> Vec<OpRef> {
        let priority = op.priority();
        self.actors
            .values()
            .filter_map(|own| {
                let above = bisect(own.len(), |index| own[index].priority() <= priority);
                let unseen =
                    above + bisect(own.len() - above, |index| !saw(&own[above + index], op));
                own.get(unseen).cloned()
            })
            .collect()
    }

    fn link(&mut self, op: &OpRef) {
        let direct = self.direct(op);
        for replaced in &direct {
            self.replacers
                .entry(replaced.key())
                .or_default()
                .insert(op.priority(), op.clone());
        }
        self.replaced.insert(op.key(), direct);
    }

    fn unlink(&mut self, op: &OpRef) {
        for replaced in self.replaced.remove(&op.key()).unwrap_or_default() {
            if let Some(replacers) = self.replacers.get_mut(&replaced.key()) {
                replacers.remove(&op.priority());
                if replacers.is_empty() {
                    self.replacers.remove(&replaced.key());
                }
            }
        }
    }

    /// `op` joins the live contributions: it is maximal unless a maximal one saw it, and it
    /// displaces every maximal one it saw. Costs the conflict's width, not the slot's history.
    pub(super) fn live(&mut self, op: &OpRef) {
        let maximal = entries(&self.maximal);
        if maximal.iter().any(|entry| saw(&entry.op, op)) {
            return;
        }
        for entry in maximal.iter().filter(|entry| saw(op, &entry.op)) {
            remove(&mut self.maximal, &entry.priority);
        }
        insert(&mut self.maximal, op);
    }

    /// `op` leaves the live contributions, `live` being those that remain, by descending priority.
    /// Only a maximal one's departure can expose another, and then the maximal set is derived
    /// again from the live ones: an undo pays the slot's history, a read never does.
    pub(super) fn dead<'a>(&mut self, op: &OpRef, live: impl Iterator<Item = &'a OpRef>) {
        if !remove(&mut self.maximal, &op.priority()) {
            return;
        }
        let mut rebuilt: Vec<Contribution> = Vec::new();
        for candidate in live {
            if candidate.key() == op.key() {
                continue;
            }
            if !rebuilt.iter().any(|entry| saw(&entry.op, candidate)) {
                rebuilt.push(Contribution {
                    priority: candidate.priority(),
                    op: candidate.clone(),
                });
            }
        }
        self.maximal = Order::default();
        if !rebuilt.is_empty() {
            self.maximal
                .replace(&rebuilt, &mut |_: &Chunk<Contribution>| {});
        }
    }

    /// `op` leaves a slot whose retained contributions are all live: placements, which a
    /// retraction takes out whole rather than one by one.
    pub(super) fn leave(&mut self, op: &OpRef) {
        self.release(op);
        if self.maximal(op) {
            let live: Vec<OpRef> = entries(&self.retained)
                .into_iter()
                .map(|entry| entry.op)
                .collect();
            self.dead(op, live.iter());
        }
    }

    pub(super) fn maximal(&self, op: &OpRef) -> bool {
        find(&self.maximal, &op.priority()).is_some()
    }

    pub(super) fn holds(&self, op: &OpRef) -> bool {
        find(&self.retained, &op.priority()).is_some()
    }

    /// How many contributions the listing holds, and the `limit` of them from `offset`.
    pub(super) fn page(&self, maximal: bool, offset: usize, limit: usize) -> (usize, Vec<OpRef>) {
        let order = if maximal {
            &self.maximal
        } else {
            &self.retained
        };
        let length = order.length();
        if offset >= length || limit == 0 {
            return (length, Vec::new());
        }
        let mut cursor = order.position(offset);
        let mut page = Vec::with_capacity(limit.min(length - offset));
        while page.len() < limit {
            let Some(entry) = order.next(&mut cursor) else {
                break;
            };
            page.push(entry.op.clone());
        }
        (length, page)
    }

    /// A placement slot's conflict: nothing once a retraction took its element or node out, and
    /// otherwise its maximal placements with the one it renders at, which a placement the
    /// projection refused may have seen. Costs the conflict's width only when it adds that one.
    pub(super) fn conflict(
        &self,
        retracted: bool,
        current: Option<&OpRef>,
        offset: usize,
        limit: usize,
    ) -> (usize, Vec<OpRef>) {
        if retracted {
            return (0, Vec::new());
        }
        match current {
            Some(current) if !self.maximal(current) => {
                let mut conflict: Vec<OpRef> = entries(&self.maximal)
                    .into_iter()
                    .map(|entry| entry.op)
                    .collect();
                let priority = current.priority();
                let at = conflict.partition_point(|op| op.priority() > priority);
                conflict.insert(at, current.clone());
                let length = conflict.len();
                (
                    length,
                    conflict.into_iter().skip(offset).take(limit).collect(),
                )
            }
            _ => self.page(true, offset, limit),
        }
    }

    /// The contributions that directly replaced `op`: each saw it, and saw no other contribution
    /// that saw it. How many, and the `limit` of them from `offset`, by descending priority.
    pub(super) fn replacers(&self, op: &OpRef, offset: usize, limit: usize) -> (usize, Vec<OpRef>) {
        let Some(replacers) = self.replacers.get(&op.key()) else {
            return (0, Vec::new());
        };
        let page = replacers
            .values()
            .rev()
            .skip(offset)
            .take(limit)
            .cloned()
            .collect();
        (replacers.len(), page)
    }

    /// Walk work a page of `limit` from `offset` costs: chunks and entries examined.
    #[cfg(test)]
    pub(super) fn page_work(&self, maximal: bool, offset: usize, limit: usize) -> usize {
        let order = if maximal {
            &self.maximal
        } else {
            &self.retained
        };
        let mut cursor = order.position(offset);
        for _ in 0..limit {
            if order.next(&mut cursor).is_none() {
                break;
            }
        }
        cursor.examined
    }
}

/// The first index in `0..length` where `before` stops holding; `before` holds on a prefix.
fn bisect(length: usize, before: impl Fn(usize) -> bool) -> usize {
    let (mut low, mut high) = (0, length);
    while low < high {
        let middle = low + (high - low) / 2;
        if before(middle) {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    low
}

fn entries(order: &Order<Contribution>) -> Vec<Contribution> {
    let mut cursor = order.position(0);
    let mut entries = Vec::new();
    while let Some(entry) = order.next(&mut cursor) {
        entries.push(entry.clone());
    }
    entries
}

/// Descending priority: an entry sorts before `priority` when it outranks it.
fn seek(order: &Order<Contribution>, priority: &Priority) -> Option<(u128, usize)> {
    order.seek(|entry| priority.cmp(&entry.priority))
}

fn find(order: &Order<Contribution>, priority: &Priority) -> Option<(u128, usize)> {
    let (label, at) = seek(order, priority)?;
    order
        .find(label)?
        .entries
        .get(at)
        .filter(|entry| entry.priority == *priority)
        .map(|_| (label, at))
}

fn insert(order: &mut Order<Contribution>, op: &OpRef) {
    let entry = Contribution {
        priority: op.priority(),
        op: op.clone(),
    };
    if find(order, &entry.priority).is_some() {
        return;
    }
    let Some((label, at)) = seek(order, &entry.priority) else {
        order.seed(entry, &mut |_: &Chunk<Contribution>| {});
        return;
    };
    order.edit(
        label,
        |entries| entries.insert(at, entry),
        &mut |_: &Chunk<Contribution>| {},
    );
}

fn remove(order: &mut Order<Contribution>, priority: &Priority) -> bool {
    let Some((label, at)) = find(order, priority) else {
        return false;
    };
    order.edit(
        label,
        |entries| {
            entries.remove(at);
        },
        &mut |_: &Chunk<Contribution>| {},
    );
    true
}

#[cfg(test)]
mod tests {
    use crate::hash::HashSet;
    use std::sync::Arc;

    use super::super::{
        state::{CellState, MapState},
        Closure, Disposition, GroupRecord, OpRef,
    };
    use crate::protocol::{CanonicalValue, Operation};

    /// An assignment in its own group by `actor` at `height`, whose author saw exactly `saw`.
    fn assign(counter: usize, height: usize, actor: u8, saw: &[&OpRef]) -> OpRef {
        let group = format!("group:{actor}:{counter}");
        OpRef {
            group: Arc::new(GroupRecord {
                id: Arc::from(group.as_str()),
                actor: Arc::from(format!("{actor:02x}").repeat(16)),
                counter: Arc::from(counter.to_string()),
                actor_key: None,
                counter_number: None,
                identity: None,
                height,
                sequence: counter,
                dependencies: Vec::new(),
                operations: vec![Operation::CellAssign {
                    id: format!("{group}:0"),
                    container_id: String::new(),
                    value: CanonicalValue::Integer {
                        value: counter.to_string(),
                    },
                }],
                closure: Closure::Explicit(
                    saw.iter()
                        .flat_map(|op| {
                            let Closure::Explicit(seen) = &op.group.closure else {
                                unreachable!("every fixture group spells its closure")
                            };
                            seen.iter().cloned().chain([Arc::clone(&op.group.id)])
                        })
                        .collect::<HashSet<_>>(),
                ),
            }),
            ordinal: 0,
        }
    }

    fn map_assign(op: &OpRef, key: &str) -> OpRef {
        let mut record = GroupRecord {
            id: Arc::clone(&op.group.id),
            actor: Arc::clone(&op.group.actor),
            counter: Arc::clone(&op.group.counter),
            actor_key: None,
            counter_number: None,
            identity: None,
            height: op.group.height,
            sequence: op.group.sequence,
            dependencies: Vec::new(),
            operations: Vec::new(),
            closure: Closure::Explicit(match &op.group.closure {
                Closure::Explicit(seen) => seen.clone(),
                _ => HashSet::default(),
            }),
        };
        record.operations.push(Operation::MapAssign {
            id: op.id().to_owned(),
            container_id: String::new(),
            key: key.to_owned(),
            value: CanonicalValue::Null,
        });
        OpRef {
            group: Arc::new(record),
            ordinal: 0,
        }
    }

    fn ids(page: &[OpRef]) -> Vec<String> {
        page.iter().map(|op| op.id().to_owned()).collect()
    }

    #[test]
    fn concurrent_assignments_are_incomparable_maximal_contributions() {
        let root = assign(0, 0, 9, &[]);
        let ops: Vec<OpRef> = (1..=3).map(|actor| assign(1, 1, actor, &[&root])).collect();
        let mut cell = CellState::default();
        cell.add(&root);
        for op in &ops {
            cell.add(op);
        }
        let (total, maximal) = cell.contributions().page(true, 0, 64);
        assert_eq!(total, 3);
        assert_eq!(
            ids(&maximal),
            ids(&[ops[2].clone(), ops[1].clone(), ops[0].clone()])
        );
        assert_eq!(cell.disposition(&ops[2]), Some(Disposition::Current));
        assert_eq!(cell.disposition(&ops[1]), Some(Disposition::Concurrent));
        assert_eq!(cell.disposition(&ops[0]), Some(Disposition::Concurrent));
        assert_eq!(cell.disposition(&root), Some(Disposition::Replaced));
        assert_eq!(cell.contributions().page(false, 0, 64).0, 4);
    }

    #[test]
    fn a_resolution_covers_what_it_saw_and_an_unseen_third_stays_unresolved() {
        let left = assign(0, 0, 1, &[]);
        let right = assign(0, 0, 2, &[]);
        let third = assign(0, 0, 3, &[]);
        let resolution = assign(1, 1, 4, &[&left, &right]);
        let mut cell = CellState::default();
        for op in [&left, &right, &third, &resolution] {
            cell.add(op);
        }
        let (total, maximal) = cell.contributions().page(true, 0, 64);
        assert_eq!(total, 2);
        assert_eq!(ids(&maximal), ids(&[resolution.clone(), third.clone()]));
        assert_eq!(cell.disposition(&left), Some(Disposition::Replaced));
        assert_eq!(cell.disposition(&right), Some(Disposition::Replaced));
        assert_eq!(cell.disposition(&third), Some(Disposition::Concurrent));

        cell.remove(&resolution);
        assert_eq!(
            cell.contributions().page(true, 0, 64).0,
            3,
            "undoing the resolution resurrects the conflict it resolved"
        );
        assert_eq!(cell.disposition(&resolution), None);
        cell.add(&resolution);
        assert_eq!(cell.contributions().page(true, 0, 64).0, 2);
    }

    #[test]
    fn concurrent_resolutions_are_themselves_a_conflict() {
        let left = assign(0, 0, 1, &[]);
        let right = assign(0, 0, 2, &[]);
        let first = assign(1, 1, 3, &[&left, &right]);
        let second = assign(1, 1, 4, &[&left, &right]);
        let mut cell = CellState::default();
        for op in [&left, &right, &first, &second] {
            cell.add(op);
        }
        let (total, maximal) = cell.contributions().page(true, 0, 64);
        assert_eq!(total, 2);
        assert_eq!(ids(&maximal), ids(&[second.clone(), first.clone()]));
    }

    #[test]
    fn more_than_a_page_of_candidates_pages_exactly_with_independent_dispositions() {
        let root = assign(0, 0, 200, &[]);
        let ops: Vec<OpRef> = (0..100_u8)
            .map(|actor| assign(1, 1, actor, &[&root]))
            .collect();
        let mut cell = CellState::default();
        cell.add(&root);
        for op in &ops {
            cell.add(op);
        }
        let mut listed = Vec::new();
        let mut offset = 0;
        loop {
            let (total, page) = cell.contributions().page(true, offset, 64);
            assert_eq!(total, 100);
            if page.is_empty() {
                break;
            }
            offset += page.len();
            listed.extend(page);
        }
        let mut expected = ops.clone();
        expected.reverse();
        assert_eq!(ids(&listed), ids(&expected));
        for (index, op) in listed.iter().enumerate() {
            let alone = cell.contributions().page(true, index, 1).1;
            assert_eq!(ids(&alone), ids(std::slice::from_ref(op)));
            let expected = if index == 0 {
                Disposition::Current
            } else {
                Disposition::Concurrent
            };
            assert_eq!(cell.disposition(op), Some(expected));
        }
        let (total, all) = cell.contributions().page(false, 64, 64);
        assert_eq!(total, 101);
        assert_eq!(all.len(), 37);
        assert_eq!(cell.disposition(&root), Some(Disposition::Replaced));
    }

    #[test]
    fn a_retracted_map_assignment_leaves_the_conflict_and_a_restored_one_rejoins_it() {
        let left = map_assign(&assign(0, 0, 1, &[]), "title");
        let right = map_assign(&assign(0, 0, 2, &[]), "title");
        let retract_id = "retract".to_owned();
        let retract = OpRef {
            group: Arc::new(GroupRecord {
                id: Arc::from("group:retract"),
                actor: Arc::from("03".repeat(16)),
                counter: Arc::from("1"),
                actor_key: None,
                counter_number: None,
                identity: None,
                height: 1,
                sequence: 3,
                dependencies: Vec::new(),
                operations: vec![Operation::MapRetract {
                    id: retract_id,
                    container_id: String::new(),
                    key: "title".to_owned(),
                }],
                closure: Closure::Explicit(HashSet::default()),
            }),
            ordinal: 0,
        };
        let mut map = MapState::default();
        map.add(&left, &[]);
        map.add(&right, &[]);
        assert_eq!(map.contributions("title").unwrap().page(true, 0, 64).0, 2);
        map.add(&retract, &[right.id().to_owned()]);
        assert_eq!(map.disposition(&right), Some(Disposition::Retracted));
        assert_eq!(map.disposition(&left), Some(Disposition::Current));
        assert_eq!(map.contributions("title").unwrap().page(true, 0, 64).0, 1);
        assert_eq!(map.contributions("title").unwrap().page(false, 0, 64).0, 2);
        map.remove(&retract);
        assert_eq!(map.disposition(&right), Some(Disposition::Current));
        assert_eq!(map.disposition(&left), Some(Disposition::Concurrent));
    }

    /// Each assignment saw the one before it: a hot cell with a deep history and no conflict.
    fn chain(history: usize) -> (CellState, Vec<OpRef>) {
        let mut cell = CellState::default();
        let mut ops: Vec<OpRef> = Vec::with_capacity(history);
        for index in 0..history {
            let op = {
                let mut op = assign(index, index, 1, &[]);
                let record = Arc::get_mut(&mut op.group).expect("fresh group");
                record.closure = Closure::Prefix;
                op
            };
            cell.add(&op);
            ops.push(op);
        }
        (cell, ops)
    }

    /// Counted walk work of the deepest page, not wall time: O(log H + page).
    #[test]
    fn a_page_costs_the_log_of_the_history_plus_the_page_at_4k_and_100k() {
        let mut work = Vec::new();
        for history in [4_096, 100_000] {
            let (cell, ops) = chain(history);
            let contributions = cell.contributions();
            assert_eq!(contributions.page(true, 0, 64).0, 1);
            assert_eq!(
                cell.disposition(&ops[history - 1]),
                Some(Disposition::Current)
            );
            assert_eq!(cell.disposition(&ops[0]), Some(Disposition::Replaced));
            let deep = history - 64;
            let page = contributions.page(false, deep, 64).1;
            assert_eq!(page.len(), 64);
            assert_eq!(page[63].id(), ops[0].id());
            work.push(contributions.page_work(false, deep, 64));
        }
        assert!(work[0] <= 64 + 24, "4k page examined {}", work[0]);
        assert!(work[1] <= 64 + 24, "100k page examined {}", work[1]);
        assert!(
            work[1] <= work[0] + 8,
            "100k page grew with history: {work:?}"
        );
    }

    fn replacers(cell: &CellState, op: &OpRef) -> Vec<String> {
        ids(&cell.contributions().replacers(op, 0, 64).1)
    }

    #[test]
    fn replacement_links_name_only_direct_replacers() {
        let root = assign(0, 0, 1, &[]);
        let left = assign(1, 1, 2, &[&root]);
        let right = assign(1, 1, 3, &[&root]);
        let join = assign(2, 2, 4, &[&left, &right]);
        let skip = assign(3, 3, 5, &[&root, &left]);
        let mut cell = CellState::default();
        for op in [&root, &left, &right, &join, &skip] {
            cell.add(op);
        }
        assert_eq!(replacers(&cell, &root), ids(&[right.clone(), left.clone()]));
        assert_eq!(replacers(&cell, &left), ids(&[skip.clone(), join.clone()]));
        assert_eq!(replacers(&cell, &right), ids(std::slice::from_ref(&join)));
        assert_eq!(replacers(&cell, &join), Vec::<String>::new());
        let (count, first) = cell.contributions().replacers(&left, 1, 1);
        assert_eq!((count, ids(&first)), (2, ids(std::slice::from_ref(&join))));

        cell.remove(&left);
        assert_eq!(
            replacers(&cell, &root),
            ids(&[skip.clone(), right.clone()]),
            "an undone replacer hands its links to what replaced it"
        );
        cell.add(&left);
        assert_eq!(replacers(&cell, &root), ids(&[right.clone(), left.clone()]));
        assert_eq!(replacers(&cell, &left), ids(&[skip, join]));
    }

    #[test]
    fn a_link_costs_the_slot_actors_not_its_history() {
        let (cell, ops) = chain(100_000);
        assert_eq!(
            replacers(&cell, &ops[500]),
            ids(std::slice::from_ref(&ops[501]))
        );
        assert_eq!(replacers(&cell, &ops[99_999]), Vec::<String>::new());
    }

    /// Counted causal comparisons, not wall time: undoing a maximal contribution derives the
    /// maximal set again from the live ones, at most the live history times the conflict's width,
    /// and undoing one that is not maximal never rebuilds.
    #[test]
    fn an_undo_of_a_maximal_contribution_rebuilds_in_the_live_history_times_the_width() {
        for history in [4_096, 100_000] {
            let (mut cell, ops) = chain(history);
            let late = assign(history, 0, 2, &[]);
            cell.add(&late);
            assert_eq!(cell.contributions().page(true, 0, 64).0, 2);
            super::SAW.with(|count| count.set(0));
            cell.remove(&ops[history - 1]);
            let rebuilt = super::SAW.with(std::cell::Cell::get);
            assert_eq!(
                ids(&cell.contributions().page(true, 0, 64).1),
                ids(&[ops[history - 2].clone(), late.clone()])
            );
            super::SAW.with(|count| count.set(0));
            cell.remove(&ops[history / 2]);
            let unmaximal = super::SAW.with(std::cell::Cell::get);
            println!("undo at {history}: maximal {rebuilt}, not maximal {unmaximal}");
            assert!(
                rebuilt <= 2 * history,
                "a maximal undo compared {rebuilt} at {history}"
            );
            assert!(
                unmaximal <= 64,
                "an undo of a replaced contribution compared {unmaximal} at {history}"
            );
        }
    }

    #[test]
    fn a_redo_relinks_in_the_log_of_each_actors_history() {
        let (mut cell, ops) = chain(100_000);
        let late = assign(100_000, 0, 2, &[]);
        cell.add(&late);
        cell.remove(&late);
        super::SAW.with(|count| count.set(0));
        cell.add(&late);
        let work = super::SAW.with(std::cell::Cell::get);
        assert_eq!(cell.disposition(&late), Some(Disposition::Concurrent));
        assert_eq!(replacers(&cell, &late), Vec::<String>::new());
        assert_eq!(
            replacers(&cell, &ops[0]),
            ids(std::slice::from_ref(&ops[1]))
        );
        assert!(work <= 64, "a redo compared {work} contributions");
    }

    /// A placement in its own group by `actor` at `height`, whose author saw exactly `saw`.
    fn placement(
        operation: Operation,
        counter: usize,
        height: usize,
        actor: u8,
        saw: &[&OpRef],
    ) -> OpRef {
        let mut op = assign(counter, height, actor, saw);
        let record = Arc::get_mut(&mut op.group).expect("fresh group");
        let id = format!("{}:0", record.id);
        record.operations = vec![match operation {
            Operation::SequenceInsert {
                container_id,
                element_id,
                after_position_id,
                value,
                ..
            } => Operation::SequenceInsert {
                id,
                container_id,
                element_id,
                after_position_id,
                value,
            },
            Operation::SequenceMove {
                container_id,
                element_id,
                after_position_id,
                ..
            } => Operation::SequenceMove {
                id,
                container_id,
                element_id,
                after_position_id,
            },
            Operation::TreeInsert {
                container_id,
                node_id,
                parent_node_id,
                after_position_id,
                value,
                ..
            } => Operation::TreeInsert {
                id,
                container_id,
                node_id,
                parent_node_id,
                after_position_id,
                value,
            },
            Operation::TreeMove {
                container_id,
                node_id,
                parent_node_id,
                after_position_id,
                ..
            } => Operation::TreeMove {
                id,
                container_id,
                node_id,
                parent_node_id,
                after_position_id,
            },
            other => other,
        }];
        op
    }

    fn sequence_insert(element: &str) -> Operation {
        Operation::SequenceInsert {
            id: String::new(),
            container_id: String::new(),
            element_id: element.to_owned(),
            after_position_id: None,
            value: CanonicalValue::Null,
        }
    }

    fn sequence_move(element: &str) -> Operation {
        Operation::SequenceMove {
            id: String::new(),
            container_id: String::new(),
            element_id: element.to_owned(),
            after_position_id: None,
        }
    }

    fn tree_insert(node: &str) -> Operation {
        Operation::TreeInsert {
            id: String::new(),
            container_id: String::new(),
            node_id: node.to_owned(),
            parent_node_id: None,
            after_position_id: None,
            value: CanonicalValue::Null,
        }
    }

    fn tree_move(node: &str, parent: &str) -> Operation {
        Operation::TreeMove {
            id: String::new(),
            container_id: String::new(),
            node_id: node.to_owned(),
            parent_node_id: Some(parent.to_owned()),
            after_position_id: None,
        }
    }

    #[test]
    fn concurrent_sequence_moves_are_one_elements_conflict() {
        let insert = placement(sequence_insert("e"), 0, 0, 1, &[]);
        let element = "e".to_owned();
        let left = placement(sequence_move(&element), 1, 1, 2, &[&insert]);
        let right = placement(sequence_move(&element), 1, 1, 3, &[&insert]);
        let mut state = super::super::sequence::SequenceState::default();
        for op in [&insert, &left, &right] {
            state.add(op);
        }
        let held = state
            .contributions(&element)
            .expect("the element's placements");
        assert_eq!(held.page(true, 0, 64).0, 2);
        assert_eq!(held.page(false, 0, 64).0, 3);
        assert_eq!(state.disposition(&right), Some(Disposition::Current));
        assert_eq!(state.disposition(&left), Some(Disposition::Concurrent));
        assert_eq!(state.disposition(&insert), Some(Disposition::Replaced));
        state.remove(&right);
        assert_eq!(state.disposition(&left), Some(Disposition::Current));
        assert_eq!(state.disposition(&right), None);
    }

    fn sequence_move_after(element: &str, anchor: &OpRef) -> Operation {
        Operation::SequenceMove {
            id: String::new(),
            container_id: String::new(),
            element_id: element.to_owned(),
            after_position_id: Some(anchor.id().to_owned()),
        }
    }

    #[test]
    fn a_placement_whose_anchor_left_the_field_is_discarded_until_it_returns() {
        let anchor = placement(sequence_insert("a"), 0, 0, 1, &[]);
        let insert = placement(sequence_insert("e"), 0, 0, 2, &[]);
        let element = "e".to_owned();
        let stranded = placement(
            sequence_move_after(&element, &anchor),
            1,
            1,
            3,
            &[&anchor, &insert],
        );
        let mut state = super::super::sequence::SequenceState::default();
        for op in [&anchor, &insert, &stranded] {
            state.add(op);
        }
        assert_eq!(state.disposition(&stranded), Some(Disposition::Current));
        state.remove(&anchor);
        assert_eq!(state.disposition(&stranded), Some(Disposition::Discarded));
        assert_eq!(
            state.disposition(&insert),
            Some(Disposition::Replaced),
            "what the stranded move saw stays replaced"
        );
        let held = state
            .contributions(&element)
            .expect("the element's placements");
        assert_eq!(
            ids(&held.page(true, 0, 64).1),
            ids(std::slice::from_ref(&stranded)),
            "a stranded placement no live placement saw stays maximal"
        );
        assert!(
            state
                .entries()
                .iter()
                .all(|entry| entry.element_id != element),
            "the element renders at no stranded placement"
        );
        state.add(&anchor);
        assert_eq!(state.disposition(&stranded), Some(Disposition::Current));
    }

    #[test]
    fn a_move_of_an_element_no_insert_introduces_is_discarded() {
        let insert = placement(sequence_insert("e"), 0, 0, 1, &[]);
        let element = "e".to_owned();
        let moved = placement(sequence_move(&element), 1, 1, 2, &[&insert]);
        let mut state = super::super::sequence::SequenceState::default();
        for op in [&insert, &moved] {
            state.add(op);
        }
        state.remove(&insert);
        assert_eq!(state.disposition(&moved), Some(Disposition::Discarded));
    }

    #[test]
    fn a_placement_the_cycle_law_refused_is_discarded() {
        let a = placement(tree_insert("a"), 0, 0, 1, &[]);
        let b = placement(tree_insert("b"), 1, 0, 2, &[]);
        let (a_node, b_node) = ("a".to_owned(), "b".to_owned());
        let a_under_b = placement(tree_move(&a_node, &b_node), 2, 1, 3, &[&a, &b]);
        let b_under_a = placement(tree_move(&b_node, &a_node), 3, 1, 4, &[&a, &b]);
        let mut state = super::super::tree::TreeState::default();
        for op in [&a, &b, &a_under_b, &b_under_a] {
            state.add(op);
        }
        let discarded: Vec<String> = state
            .discarded()
            .into_iter()
            .map(|(op, _)| op.id().to_owned())
            .collect();
        assert_eq!(
            discarded.len(),
            1,
            "the cycle law refuses one of the two moves"
        );
        let (refused, kept, refused_insert, kept_insert) = if discarded[0] == a_under_b.id() {
            (&a_under_b, &b_under_a, &a, &b)
        } else {
            (&b_under_a, &a_under_b, &b, &a)
        };
        assert_eq!(state.disposition(refused), Some(Disposition::Discarded));
        assert_eq!(state.disposition(kept), Some(Disposition::Current));
        assert_eq!(
            state.disposition(refused_insert),
            Some(Disposition::Current),
            "the refused node renders at its next candidate"
        );
        assert_eq!(state.disposition(kept_insert), Some(Disposition::Replaced));
        let held = state.contributions(&b_node).expect("b's placements");
        assert_eq!(held.page(false, 0, 64).0, 2);
        let refused_node = if refused_insert.id() == a.id() {
            &a_node
        } else {
            &b_node
        };
        let (retracted, current) = state.placing(refused_node);
        let conflict = state
            .contributions(refused_node)
            .expect("the refused node's placements")
            .conflict(retracted, current.as_ref(), 0, 64)
            .1;
        assert_eq!(
            ids(&conflict),
            ids(&[refused.clone(), refused_insert.clone()]),
            "the placement the node renders at stays in its conflict beside the refused one"
        );
    }

    /// Counted walk work of an element's deepest page of placements: O(log H + page).
    #[test]
    fn a_page_of_one_elements_placements_costs_the_log_of_its_history() {
        let insert = placement(sequence_insert("e"), 0, 0, 1, &[]);
        let element = "e".to_owned();
        let mut state = super::super::sequence::SequenceState::default();
        state.add(&insert);
        let mut previous = insert;
        for counter in 1..100_000 {
            let next = placement(sequence_move(&element), counter, counter, 1, &[]);
            let mut next = next;
            Arc::get_mut(&mut next.group).expect("fresh group").closure = Closure::Prefix;
            state.add(&next);
            previous = next;
        }
        let held = state
            .contributions(&element)
            .expect("the element's placements");
        assert_eq!(held.page(true, 0, 64).0, 1);
        assert_eq!(state.disposition(&previous), Some(Disposition::Current));
        let work = held.page_work(false, 100_000 - 64, 64);
        assert!(work <= 64 + 24, "a deep page examined {work}");
    }
}
