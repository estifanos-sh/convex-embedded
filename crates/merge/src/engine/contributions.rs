//! The contributions one slot retains — a cell, or one map key — with the maximal ones indexed
//! apart, so a page of either costs O(log H + page) and a contribution's disposition never depends
//! on which page it lands on.
//!
//! Both orders run by descending priority. A contribution's author saw only groups below it in
//! priority (a group's height exceeds every height it merged), and what an author saw is closed
//! under causality, so the maximal set is the live contributions no higher maximal one saw.

use super::order::{Chunk, Item, Order};
use super::{OpRef, Priority};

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
}

impl Contributions {
    pub(super) fn retain(&mut self, op: &OpRef) {
        insert(&mut self.retained, op);
    }

    pub(super) fn release(&mut self, op: &OpRef) {
        remove(&mut self.retained, &op.priority());
    }

    /// `op` joins the live contributions: it is maximal unless a maximal one saw it, and it
    /// displaces every maximal one it saw. Costs the conflict's width, not the slot's history.
    pub(super) fn live(&mut self, op: &OpRef) {
        let maximal = entries(&self.maximal);
        if maximal.iter().any(|entry| entry.op.saw(op)) {
            return;
        }
        for entry in maximal.iter().filter(|entry| op.saw(&entry.op)) {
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
            if !rebuilt.iter().any(|entry| entry.op.saw(candidate)) {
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
        order.seed(entry, &mut |_| {});
        return;
    };
    order.edit(label, |entries| entries.insert(at, entry), &mut |_| {});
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
        &mut |_| {},
    );
    true
}

#[cfg(test)]
mod tests {
    use std::{collections::HashSet, sync::Arc};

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
                _ => HashSet::new(),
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
                closure: Closure::Explicit(HashSet::new()),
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
                let mut seen: HashSet<Arc<str>> = HashSet::new();
                if let Some(previous) = ops.last() {
                    seen.insert(Arc::clone(&previous.group.id));
                }
                let mut op = assign(index, index, 1, &[]);
                let record = Arc::get_mut(&mut op.group).expect("fresh group");
                record.closure = Closure::Explicit(seen);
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
}
