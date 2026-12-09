//! Own records whose rank moved, folded again by the names they touched.

use crate::error::StorageError;
use crate::held::record::Dot;
use crate::held::view::lost;
use rustc_hash::FxHashSet;
use sequence::SAFE;
use sequence::chunk::fold::Content;
use sequence::chunk::keyed::{self, Slot};
use sequence::chunk::op::Op;
use sequence::chunk::rank::{PRINCIPAL, Rank as Framed};
use std::sync::Arc;

use super::{Containers, Draft, rejoin};

/// A name of a keyed container, by the container's place.
type Named = (usize, Arc<[u8]>);

impl Containers {
    /// docs/spec/sync/peers.yaml, Chain, Stamp: own records `moved`, each framed at the rank
    /// beside it before its chain or stamp moved it, fold again at their ranks now. One whose
    /// every edit is a keyed container's folds by name ([`Self::rerank`]); every other folds
    /// again with the records that read what it read, in one refresh for them all.
    pub(super) fn reranked(&mut self, moved: &[(Dot, Option<Framed>)]) -> Result<(), StorageError> {
        if moved.is_empty() {
            return Ok(());
        }
        self.unkeep();
        let mut rest = Vec::new();
        for &(dot, was) in moved {
            if !self.rerank(dot, was)? {
                rest.push(dot);
            }
        }
        if rest.is_empty() {
            return Ok(());
        }
        self.folds.items.tighten.extend(rest);
        self.fresh()
    }

    /// `lean/Embedded/Rerank.lean`: record `dot`, which folded framed at `was` and ranks higher
    /// now, folded again by name. Where each of its ops only adds to a name that every pending
    /// record only adds to, and the floor there admits it at both ranks alike, nothing moves
    /// (`rerank_sums`). Otherwise the names it touched are put back to the head's, with every
    /// name a record touching one of them touches, and those records alone fold again over the
    /// view in rank order (`rerank_names`); at a name every one of them only reset, only the top
    /// reset joins (`top_decides`). A record the fine index does not hold at a name
    /// folded nothing there: the head's floor, which the rank-ordered fold meets as well, skipped
    /// it, or a reset ranked above it, which that fold folds after it, overwrote it. Answers false,
    /// having moved nothing, where a record reaches a container other than a keyed one, strips a
    /// prefix, or ranks no higher than it did.
    fn rerank(&mut self, dot: Dot, was: Option<Framed>) -> Result<bool, StorageError> {
        let Some(record) = self.pending(dot) else {
            return Ok(true);
        };
        let (Some(was), Some(now)) = (was, self.framing(record)) else {
            return Ok(false);
        };
        if !now.admits(Some(&was)) || self.touched(record)?.is_none() {
            return Ok(false);
        }
        self.fresh()?;
        let Some(record) = self.pending(dot) else {
            return Ok(true);
        };
        if self.summed(record, was, now)? {
            self.folds.summed += 1;
            return Ok(true);
        }
        let Some(queue) = self.touched(record)? else {
            return Ok(false);
        };
        let mut records: FxHashSet<Dot> = FxHashSet::default();
        records.insert(dot);
        let count = self.refold(queue, records, Some(now.principal))?;
        if let Some(count) = count {
            self.folds.reranked += count;
        }
        Ok(count.is_some())
    }

    /// `lean/Embedded/Rerank.lean`, `depart_names`: `record`, which left pending, leaves the
    /// view by name. Where its every edit is a keyed container's, the view stands folded with
    /// nothing landed since, and the head holds the floor the view holds at each name it
    /// touched, the names it touched are put back to the head's, with every name a record
    /// touching one of them touches, and those records alone fold again over the view in rank
    /// order. The floors decide which records the fine index holds at a name: one a floor
    /// skipped there folded nothing and is not held, and folds nothing again where the head
    /// holds that floor. Answers false, having moved nothing, otherwise.
    pub(super) fn departed(&mut self, record: &Draft) -> Result<bool, StorageError> {
        if self.refold.stale()
            || !self.landed.is_empty()
            || !self.replaced.is_empty()
            || !self.added.is_empty()
            || !self.retired.is_empty()
            || !self.reshaped.is_empty()
            || self.was.iter().any(Option::is_some)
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
        Ok(self.refold(queue, FxHashSet::default(), None)?.is_some())
    }

    /// `lean/Embedded/Rerank.lean`, `fold_stuck`: whether `record` folded nothing over the view,
    /// so its leaving moves nothing there: each of its ops puts or sums a name of a keyed
    /// container whose floor in the head is of the principal it is framed by and admits it not,
    /// and every record ranked below it that touched that name is framed, so the floor it met
    /// there in rank order was the head's or one above it.
    fn stuck(&self, record: &Draft) -> Result<bool, StorageError> {
        let Some(framed) = self.framing(record) else {
            return Ok(false);
        };
        let rank = self.rank(record);
        for edited in &record.edits {
            let Some(at) = self
                .addresses
                .iter()
                .position(|held| *held == edited.address)
            else {
                return Ok(false);
            };
            if self.contents.get(at) != Some(&Content::Keyed) {
                return Ok(false);
            }
            let kind = self.kinds.get(at).ok_or_else(|| lost("container"))?;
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
                    if self.framing(other).is_none() {
                        return Ok(false);
                    }
                }
            }
        }
        Ok(true)
    }

    /// The names `queue` holds put back to the head's, with every name a record touching one of
    /// them touches, and `records` with every record touching one of those folded again over the
    /// view in rank order (`lean/Embedded/Rerank.lean`, `refold_names`); at a name every one of
    /// them only reset under `principal`, only the top reset joins (`top_decides`). Answers how
    /// many folded again, or none, having moved nothing, where a container scans.
    fn refold(
        &mut self,
        mut queue: Vec<Named>,
        mut records: FxHashSet<Dot>,
        principal: Option<[u8; PRINCIPAL]>,
    ) -> Result<Option<u64>, StorageError> {
        let mut names: FxHashSet<Named> = queue.iter().cloned().collect();
        while let Some((at, name)) = queue.pop() {
            if !self.fine.whole(at) {
                return Ok(None);
            }
            let touching: Vec<Dot> =
                match principal.and_then(|principal| self.top(at, &name, principal)) {
                    Some(top) => top,
                    None => self.fine.touchers(at, &name).collect(),
                };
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
        let folded = self.fold_into(&[], &[], &mut view, &order, &mut traced);
        drop(order);
        self.view = view;
        self.refold.mark(folded.is_err());
        folded?;
        self.folds.records += count;
        self.note(&traced);
        self.recycle(traced);
        Ok(Some(count))
    }

    /// Every name `record`'s ops touch, by keyed container: the heads they default and the
    /// entry they put, sum or take. None where an edit reaches another kind of container or an
    /// op strips a prefix, whose names are a range.
    pub(super) fn touched(&self, record: &Draft) -> Result<Option<Vec<Named>>, StorageError> {
        let mut out = Vec::new();
        for edited in &record.edits {
            let Some(at) = self
                .addresses
                .iter()
                .position(|held| *held == edited.address)
            else {
                return Ok(None);
            };
            if self.contents.get(at) != Some(&Content::Keyed) {
                return Ok(None);
            }
            let kind = self.kinds.get(at).ok_or_else(|| lost("container"))?;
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

    /// Whether every op of `record` only adds to a name every pending record only adds to,
    /// where no pending record strips a prefix and the floor at the name admits the op at `was`
    /// exactly when it does at `now` (`lean/Embedded/Rerank.lean`, `rerank_sums`).
    fn summed(&self, record: &Draft, was: Framed, now: Framed) -> Result<bool, StorageError> {
        for edited in &record.edits {
            let Some(at) = self
                .addresses
                .iter()
                .position(|held| *held == edited.address)
            else {
                return Ok(false);
            };
            let kind = self.kinds.get(at).ok_or_else(|| lost("container"))?;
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
                if was.at(place).admits(floor.as_ref()) != now.at(place).admits(floor.as_ref()) {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    /// `lean/Embedded/Rerank.lean`, `top_decides`: where every pending record that touched
    /// `name` in container `at` reset it, each framed by `principal`, whose floor, or none,
    /// stands there in the head, the records that reset it at the stamp of the floor the view
    /// holds there: the top reset among them, which leaves the name as every reset below it
    /// together with it would. None where a record added to it, read it or reset it unframed, or
    /// the view holds no floor of `principal` there.
    fn top(&self, at: usize, name: &[u8], principal: [u8; PRINCIPAL]) -> Option<Vec<Dot>> {
        let (first, last) = self.fine.reset_stamps(at, name)?;
        if first == 0 || last >= SAFE {
            return None;
        }
        let head = self.head.get(at)?;
        let landed = head
            .directory
            .find(name)
            .ok()
            .and_then(|number| head.slots.get(&number))
            .and_then(|slots| slots.slot(name))
            .and_then(|slot| slot.floor);
        if landed.is_some_and(|floor| floor.principal != principal) {
            return None;
        }
        let floor = self.slot_at(at, name)?.floor?;
        (floor.principal == principal).then(|| self.fine.reset_at(at, name, floor.stamp).collect())
    }

    /// Name `name`'s slot in container `at` as the head holds it.
    fn head_slot(&self, at: usize, name: &[u8]) -> Option<&Slot> {
        let head = self.head.get(at)?;
        let number = head.directory.find(name).ok()?;
        head.slots.get(&number)?.slot(name)
    }

    /// Name `name`'s slot in container `at` as the view shows it.
    fn slot_at(&self, at: usize, name: &[u8]) -> Option<&Slot> {
        let (view, head) = (self.view.get(at)?, self.head.get(at)?);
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

    /// Name `name` of container `at` put back in the view to the head's entry and floor.
    fn restore(&mut self, at: usize, name: &Arc<[u8]>) -> Result<(), StorageError> {
        let (Some(view), Some(head)) = (self.view.get_mut(at), self.head.get(at)) else {
            return Err(lost("container"));
        };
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
