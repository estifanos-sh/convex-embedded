//! docs/spec/fields/held.yaml, Reranked

use crate::error::StorageError;
use crate::held::record::Dot;
use crate::held::view::lost;
use rustc_hash::FxHashSet;
use sequence::chunk::fold::Content;
use sequence::chunk::keyed::{self, Slot};
use sequence::chunk::op::Op;
use sequence::chunk::rank::Rank as Framed;
use std::ops::Bound;
use std::sync::Arc;

use super::{Containers, Draft, Layer, Rank, rejoin};

type Named = (usize, Arc<[u8]>);

impl Containers {
    /// docs/spec/sync/peers.yaml, Folded
    pub(super) fn reranked(
        &mut self,
        dot: Dot,
        was: Option<Framed>,
        from: Rank,
    ) -> Result<(), StorageError> {
        self.unkeep();
        if self.unpassed(dot, from) {
            self.folds.unpassed += 1;
            return Ok(());
        }
        if was.is_none() && self.reframe(dot)? {
            self.folds.reframed += 1;
            return Ok(());
        }
        if !self.rerank(dot, was)? {
            self.folds.items.tighten.insert(dot);
        }
        Ok(())
    }

    /// docs/spec/fields/held.yaml, Reranked
    fn unpassed(&self, dot: Dot, from: Rank) -> bool {
        let Some(record) = self.pending(dot) else {
            return false;
        };
        let to = self.rank(record);
        if !self.quiet() || self.refold.stale() {
            return false;
        }
        let (low, high) = if from < to { (from, to) } else { (to, from) };
        let passed = low != high
            && self
                .ranks
                .range((Bound::Excluded((low, dot)), Bound::Excluded((high, dot))))
                .next()
                .is_some();
        !passed
            && record
                .edits
                .iter()
                .flat_map(|edited| &edited.ops)
                .all(Op::unranked)
    }

    /// docs/spec/fields/held.yaml, Reranked
    pub(super) fn quiet(&self) -> bool {
        self.landed.is_empty()
            && self.replaced.is_empty()
            && self.added.is_empty()
            && self.retired.is_empty()
            && self.reshaped.is_empty()
            && self.was.is_empty()
            && self.dirty.is_empty()
            && self.folds.items.tighten.is_empty()
    }

    /// docs/spec/fields/held.yaml, Reranked
    fn reframe(&mut self, dot: Dot) -> Result<bool, StorageError> {
        let Some(record) = self.pending(dot) else {
            return Ok(false);
        };
        let to = self.rank(record);
        if record.framing().is_none()
            || !self.quiet()
            || self.refold.stale()
            || self
                .ranks
                .range((Bound::Excluded((to, dot)), Bound::Unbounded))
                .next()
                .is_some()
            || !self.resets(record)?
        {
            return Ok(false);
        }
        self.alone(dot)
    }

    /// docs/spec/fields/held.yaml, Reranked
    pub(super) fn resets(&self, record: &Draft) -> Result<bool, StorageError> {
        for edited in &record.edits {
            let Some(at) = self.slot(&edited.address) else {
                return Ok(false);
            };
            let held = self.at(at)?;
            for op in &edited.ops {
                let reset = match op {
                    Op::Set { .. } => true,
                    Op::Keyed {
                        item: None,
                        path,
                        edit,
                    } => {
                        held.content == Content::Keyed
                            && keyed::resets_one(&held.kind, path, edit)
                                .map_err(crate::fields::engine)?
                    }
                    _ => false,
                };
                if !reset {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    /// docs/spec/fields/held.yaml, Reranked
    pub(super) fn admitted(&self, burst: &[(Rank, Dot)]) -> Result<bool, StorageError> {
        let mut seen: FxHashSet<Named> = FxHashSet::default();
        for (_, dot) in burst {
            let Some(record) = self.pending(*dot) else {
                return Ok(false);
            };
            let Some(framing) = record.framing() else {
                return Ok(false);
            };
            for edited in &record.edits {
                let Some(at) = self.slot(&edited.address) else {
                    return Ok(false);
                };
                let kind = &self.at(at)?.kind;
                for (place, op) in edited.ops.iter().enumerate() {
                    let Op::Keyed {
                        item: None,
                        path,
                        edit,
                    } = op
                    else {
                        return Ok(false);
                    };
                    let reset = keyed::resets(kind, path, edit).map_err(crate::fields::engine)?;
                    let Some((name, _)) = reset.filter(|_| path.len() == 1) else {
                        return Ok(false);
                    };
                    if !seen.insert((at, Arc::clone(&name))) {
                        continue;
                    }
                    let floor = self.slot_at(at, &name).and_then(|slot| slot.floor);
                    let place = u32::try_from(place).unwrap_or(u32::MAX);
                    if !framing.at(place).admits(floor.as_ref()) {
                        return Ok(false);
                    }
                }
            }
        }
        Ok(true)
    }

    /// docs/spec/fields/held.yaml, Reranked
    pub(super) fn alone(&mut self, dot: Dot) -> Result<bool, StorageError> {
        self.unnote(dot);
        let mut view = std::mem::take(&mut self.view);
        let mut traced = self.traces.take().unwrap_or_default();
        traced.empty();
        let folded = match self.pending(dot) {
            Some(record) => self.fold_into(
                &Layer::new(),
                &Layer::new(),
                &mut view,
                &[record],
                &mut traced,
            ),
            None => Ok(None),
        };
        self.view = view;
        self.refold.mark(folded.is_err() || traced.blocked > 0);
        folded?;
        self.folds.records += 1;
        self.note(&traced);
        let blocked = traced.blocked > 0;
        self.recycle(traced);
        Ok(!blocked)
    }

    /// docs/spec/fields/held.yaml, Reranked
    fn rerank(&mut self, dot: Dot, was: Option<Framed>) -> Result<bool, StorageError> {
        let Some(record) = self.pending(dot) else {
            return Ok(true);
        };
        let Some(now) = record.framing() else {
            return Ok(false);
        };
        let Some(was) = was else {
            self.fresh()?;
            let Some(record) = self.pending(dot) else {
                return Ok(true);
            };
            let summed = self.summed(record, None, now)?;
            self.folds.summed += u64::from(summed);
            return Ok(summed);
        };
        if !now.admits(Some(&was)) || self.touched(record)?.is_none() {
            return Ok(false);
        }
        self.fresh()?;
        let Some(record) = self.pending(dot) else {
            return Ok(true);
        };
        if self.summed(record, Some(was), now)? {
            self.folds.summed += 1;
            return Ok(true);
        }
        let Some(queue) = self.touched(record)? else {
            return Ok(false);
        };
        let mut records: FxHashSet<Dot> = FxHashSet::default();
        records.insert(dot);
        let count = self.refold(queue, records)?;
        if let Some(count) = count {
            self.folds.reranked += count;
        }
        Ok(count.is_some())
    }

    /// docs/spec/fields/held.yaml, Reranked
    pub(super) fn departed(&mut self, record: &Draft) -> Result<bool, StorageError> {
        if self.refold.stale()
            || !self.landed.is_empty()
            || !self.replaced.is_empty()
            || !self.added.is_empty()
            || !self.retired.is_empty()
            || !self.reshaped.is_empty()
            || !self.was.is_empty()
        {
            return Ok(false);
        }
        if self.stuck(record)? {
            return Ok(true);
        }
        let Some(queue) = self.touched(record)? else {
            return Ok(false);
        };
        for (at, name) in &queue {
            let floor = |slot: Option<&Slot>| slot.and_then(|slot| slot.floor);
            if floor(self.slot_at(*at, name)) != floor(self.head_slot(*at, name)) {
                return Ok(false);
            }
        }
        Ok(self.refold(queue, FxHashSet::default())?.is_some())
    }

    /// docs/spec/fields/held.yaml, Reranked
    fn stuck(&self, record: &Draft) -> Result<bool, StorageError> {
        let Some(framed) = record.framing() else {
            return Ok(false);
        };
        let rank = self.rank(record);
        for edited in &record.edits {
            let Some(at) = self.slot(&edited.address) else {
                return Ok(false);
            };
            if self.containers.get(&at).map(|held| &held.content) != Some(&Content::Keyed) {
                return Ok(false);
            }
            let kind = self
                .containers
                .get(&at)
                .map(|held| &held.kind)
                .ok_or_else(|| lost("container"))?;
            for (place, op) in edited.ops.iter().enumerate() {
                let Op::Keyed {
                    item: None,
                    path,
                    edit,
                } = op
                else {
                    return Ok(false);
                };
                let Some((name, _)) =
                    keyed::reaches(kind, path, edit).map_err(crate::fields::engine)?
                else {
                    return Ok(false);
                };
                let place = u32::try_from(place).unwrap_or(u32::MAX);
                let floor = self.head_slot(at, &name).and_then(|slot| slot.floor);
                if floor.is_none_or(|floor| floor.principal != framed.principal)
                    || framed.at(place).admits(floor.as_ref())
                {
                    return Ok(false);
                }
                let below = self
                    .fine
                    .touchers(at, &name)
                    .filter_map(|dot| self.pending(dot))
                    .filter(|other| self.rank(other) < rank);
                for other in below {
                    if other.framing().is_none() {
                        return Ok(false);
                    }
                }
            }
        }
        Ok(true)
    }

    /// docs/spec/fields/held.yaml, Reranked
    fn refold(
        &mut self,
        mut queue: Vec<Named>,
        mut records: FxHashSet<Dot>,
    ) -> Result<Option<u64>, StorageError> {
        let mut names: FxHashSet<Named> = queue.iter().cloned().collect();
        while let Some((at, name)) = queue.pop() {
            if !self.fine.whole(at) {
                return Ok(None);
            }
            let touching: Vec<Dot> = self.fine.touchers(at, &name).collect();
            for other in touching {
                if !records.insert(other) {
                    continue;
                }
                let Some(more) = self
                    .pending(other)
                    .map(|record| self.touched(record))
                    .transpose()?
                else {
                    continue;
                };
                let Some(more) = more else {
                    return Ok(None);
                };
                for named in more {
                    if names.insert(named.clone()) {
                        queue.push(named);
                    }
                }
            }
        }
        for &other in &records {
            self.unnote(other);
        }
        for (at, name) in &names {
            self.restore(*at, name)?;
        }
        let mut view = std::mem::take(&mut self.view);
        let mut traced = self.traces.take().unwrap_or_default();
        traced.empty();
        let mut order: Vec<&Draft> = records
            .iter()
            .filter_map(|dot| self.pending(*dot))
            .collect();
        order.sort_by_key(|record| (self.rank(record), record.dot()));
        let count = order.len() as u64;
        let folded = self.fold_into(&Layer::new(), &Layer::new(), &mut view, &order, &mut traced);
        drop(order);
        self.view = view;
        self.refold.mark(folded.is_err());
        folded?;
        self.folds.records += count;
        self.note(&traced);
        self.recycle(traced);
        Ok(Some(count))
    }

    pub(super) fn touched(&self, record: &Draft) -> Result<Option<Vec<Named>>, StorageError> {
        let mut out = Vec::new();
        for edited in &record.edits {
            let Some(at) = self.slot(&edited.address) else {
                return Ok(None);
            };
            if self.containers.get(&at).map(|held| &held.content) != Some(&Content::Keyed) {
                return Ok(None);
            }
            let kind = self
                .containers
                .get(&at)
                .map(|held| &held.kind)
                .ok_or_else(|| lost("container"))?;
            for op in &edited.ops {
                let Op::Keyed {
                    item: None,
                    path,
                    edit,
                } = op
                else {
                    return Ok(None);
                };
                let Some(names) = keyed::names(kind, path, edit).map_err(crate::fields::engine)?
                else {
                    return Ok(None);
                };
                out.extend(names.into_iter().map(|name| (at, self.shared(at, &name))));
            }
        }
        Ok(Some(out))
    }

    /// docs/spec/fields/held.yaml, Reranked
    fn summed(
        &self,
        record: &Draft,
        was: Option<Framed>,
        now: Framed,
    ) -> Result<bool, StorageError> {
        for edited in &record.edits {
            let Some(at) = self.slot(&edited.address) else {
                return Ok(false);
            };
            let kind = self
                .containers
                .get(&at)
                .map(|held| &held.kind)
                .ok_or_else(|| lost("container"))?;
            for (place, op) in edited.ops.iter().enumerate() {
                let Op::Keyed {
                    item: None,
                    path,
                    edit,
                } = op
                else {
                    return Ok(false);
                };
                let heads = keyed::names(kind, path, edit).map_err(crate::fields::engine)?;
                let reached = keyed::reaches(kind, path, edit).map_err(crate::fields::engine)?;
                let (Some(heads), Some((name, Some(_)))) = (heads, reached) else {
                    return Ok(false);
                };
                if heads.len() != 1 || !self.fine.sums(at, &name) {
                    return Ok(false);
                }
                let place = u32::try_from(place).unwrap_or(u32::MAX);
                let floor = self.slot_at(at, &name).and_then(|slot| slot.floor);
                if was.is_none_or(|was| was.at(place).admits(floor.as_ref()))
                    != now.at(place).admits(floor.as_ref())
                {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    fn head_slot(&self, at: usize, name: &[u8]) -> Option<&Slot> {
        let head = self.containers.get(&at).map(|held| &held.head)?;
        let number = head.directory.find(name).ok()?;
        head.slots.get(&number)?.slot(name)
    }

    fn slot_at(&self, at: usize, name: &[u8]) -> Option<&Slot> {
        let (view, head) = (
            self.view.get(&at)?,
            self.containers.get(&at).map(|held| &held.head)?,
        );
        let directory = if view.directory.shelves().is_empty() {
            &head.directory
        } else {
            &view.directory
        };
        let number = directory.find(name).ok()?;
        view.slots
            .get(&number)
            .or_else(|| head.slots.get(&number))?
            .slot(name)
    }

    fn restore(&mut self, at: usize, name: &Arc<[u8]>) -> Result<(), StorageError> {
        let head = &self
            .containers
            .get(&at)
            .ok_or_else(|| lost("container"))?
            .head;
        let view = self.view.entry(at).or_default();
        let directory = if view.directory.shelves().is_empty() {
            &head.directory
        } else {
            &view.directory
        };
        let Ok(number) = directory.find(name) else {
            return Ok(());
        };
        let Some(slots) = view.slots.get_mut(&number) else {
            return Ok(());
        };
        let landed = head
            .directory
            .find(name)
            .ok()
            .and_then(|number| head.slots.get(&number))
            .and_then(|slots| slots.slot(name));
        rejoin(
            slots,
            landed,
            Arc::clone(name),
            landed.and_then(|slot| slot.value.clone()),
        );
        self.shifted.set(true);
        Ok(())
    }
}
