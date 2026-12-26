//! docs/spec/fields/log.yaml

use std::collections::BTreeMap;

use rustc_hash::FxHashMap;
use sequence::fold::{Frontier, Pager, Row};
use sequence::{Kind, Writer};

use super::commit::Owned;
use super::faults::{corrupt, fed, refused_settled};
use super::filed::Filed;
use super::places::{at_place, known_covers};
use super::typed::Stop;
use super::values::{digest_of, empty, seeds};
use crate::error::StorageError;
use crate::fields::{Fed, Meta, Reach, Round, Tail};
use crate::keyspace::fields::{FieldPlace, Place};
use crate::store::Txn;
use crate::types::{CommitResult, RetainedRevision};

type Page = Vec<(Row, bool)>;

/// docs/spec/fields/log.yaml, Unrendered
pub(super) struct Tailed {
    field: String,
    up_to: Option<i64>,
    ended: bool,
    meta: Option<Meta>,
    /// docs/spec/fields/log.yaml, Unrendered
    taken: Option<Page>,
}

impl Txn<'_> {
    /// docs/spec/fields/feeds.yaml, Tail, Walked
    pub(in crate::store) fn fields_page_tails(
        &self,
        tails: &[crate::types::PageTail],
        out: &mut crate::types::RemotePageWriteResult,
    ) -> Result<(), StorageError> {
        if tails.is_empty() {
            return Ok(());
        }
        let identity = self.fields_identity();
        let mut rows: BTreeMap<(&str, &str), Vec<Tailed>> = BTreeMap::new();
        let mut fed_at: FxHashMap<FieldPlace, usize> = FxHashMap::default();
        for page in tails {
            let place = (page.table.clone(), page.row.clone(), page.field.clone());
            let at = at_place(&identity, &place);
            let held = self.driver.keys(&mut |keys| keys.field_meta_read(at))?;
            let covered = held
                .as_ref()
                .and_then(|meta| meta.cursor)
                .is_some_and(|cursor| page.tail.cursor.is_none_or(|end| end <= cursor));
            let past = held.as_ref().is_some_and(|meta| {
                meta.unlanded()
                    .is_some_and(|unlanded| page.up_to > unlanded.grant.up_to)
                    || meta
                        .round
                        .and_then(|round| round.bound)
                        .is_some_and(|bound| page.up_to > bound)
            });
            let dropped;
            let tail = if covered || past {
                dropped = Tail {
                    rows: Vec::new(),
                    prefix: 0,
                    cursor: None,
                    more: page.tail.more,
                };
                &dropped
            } else {
                if held.is_some() {
                    let pairs = self.id_name(&page.named)?;
                    out.filed.extend(pairs.filed);
                    out.paired.extend(pairs.hosted);
                    out.projection.committed.extend(pairs.renamed);
                }
                &page.tail
            };
            let (mut kept, mut taken) = (None, None);
            let (fed, committed) = self.fields_tail(
                &place,
                (tail, Some(page.up_to)),
                (&mut out.flipped, &mut out.projection.unprinted),
                (&mut kept, &mut taken),
            )?;
            out.tailed.extend(committed);
            if page.walked && page.tail.more && page.tail.rows.is_empty() {
                self.fields_unreached(&place, &mut out.projection.unprinted)?;
            }
            self.store().fields.lock().changed.insert(place.clone());
            rows.entry((&page.table, &page.row))
                .or_default()
                .push(Tailed {
                    field: page.field.clone(),
                    up_to: Some(page.up_to),
                    ended: !page.tail.more && matches!(fed, Fed::Applied { stalled: false, .. }),
                    meta: kept,
                    taken,
                });
            fed_at.insert(place.clone(), out.fed.len());
            out.fed.push((place, fed));
        }
        for (row, tailed) in rows {
            for (place, committed) in self.fields_row(row, tailed, Some(&mut out.flipped))? {
                if committed.is_empty() {
                    continue;
                }
                out.tailed.extend(committed);
                match fed_at.get(&place).and_then(|at| out.fed.get_mut(*at)) {
                    Some((_, Fed::Applied { moved, .. })) => *moved = true,
                    Some(_) => {}
                    None => out.fed.push((
                        place,
                        Fed::Applied {
                            moved: true,
                            stalled: false,
                        },
                    )),
                }
            }
        }
        self.fields_settled();
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Unrendered; docs/spec/fields/merge.yaml, Cut
    #[expect(
        clippy::too_many_lines,
        reason = "one row's round: its fields' reach, then each field's window, meta and render"
    )]
    pub(super) fn fields_row(
        &self,
        (table, row): (&str, &str),
        mut tailed: Vec<Tailed>,
        mut filing: Option<&mut Vec<RetainedRevision>>,
    ) -> Result<Vec<(FieldPlace, Vec<CommitResult>)>, StorageError> {
        let identity = self.fields_identity();
        let runtime = self.store().runtime(table)?;
        let mut landed = Vec::with_capacity(runtime.def.merge_fields.len());
        // docs/spec/sync/peers.yaml, Placed
        let last = tailed.len().saturating_sub(1);
        for def in &runtime.def.merge_fields {
            let tail = tailed
                .iter_mut()
                .enumerate()
                .find(|(_, tail)| tail.field == def.field);
            let fed = tail.as_ref().map(|(_, tail)| (tail.up_to, tail.ended));
            let place = (table.to_owned(), row.to_owned(), def.field.clone());
            let mut meta = None;
            if let Some((at, tail)) = tail
                && at == last
            {
                meta = tail.meta.take();
            }
            let taken = tailed
                .iter_mut()
                .filter(|tail| tail.field == def.field)
                .filter_map(|tail| tail.taken.take())
                .reduce(|mut page, more| {
                    page.extend(more);
                    page
                });
            if meta.is_none() {
                let at = at_place(&identity, &place);
                meta = self.driver.keys(&mut |keys| keys.field_meta_read(at))?;
            }
            if let Some(meta) = meta
                && meta.landed()
            {
                landed.push((place, meta, fed, taken));
            }
        }
        let pinned = landed
            .iter()
            .find_map(|(_, meta, ..)| meta.round.map(|round| round.bound));
        let joined = landed
            .iter()
            .filter(|(_, meta, ..)| meta.round.is_none())
            .filter_map(|(_, _, fed, _)| fed.and_then(|(up_to, _)| up_to))
            .max();
        let bound = pinned.flatten().max(joined);
        let filed = landed.iter().any(|(_, meta, fed, taken)| {
            fed.is_some()
                && (meta.rendered.is_some() || taken.as_ref().is_some_and(|page| !page.is_empty()))
        });
        let reach: Vec<Reach> = landed
            .iter()
            .map(|(_, meta, fed, _)| match *fed {
                Some((up_to, ended)) if ended && (up_to.is_none() || up_to == bound) => {
                    Reach::Reached
                }
                Some(_) => Reach::Short,
                None => match meta.round {
                    Some(round) => round.reach,
                    None if pinned.is_none() && !filed => Reach::Reached,
                    None => Reach::Unread,
                },
            })
            .collect();
        // docs/spec/fields/log.yaml, Unrendered
        let all = reach.iter().all(|reach| *reach == Reach::Reached)
            && (filing.is_some() || landed.iter().all(|(_, meta, ..)| meta.window.is_none()));
        let ended = all && pinned.is_some();
        let mut shown = Vec::new();
        let mut answered = false;
        let first = landed.first().map(|(place, ..)| place.clone());
        for ((place, mut meta, fed, taken), reach) in landed.into_iter().zip(reach) {
            let round = (!all).then_some(Round { bound, reach });
            let windowed = meta.window.is_some() || taken.is_some();
            let render = all && (meta.rendered.is_some() || windowed);
            let read = match (all, fed, meta.round) {
                (true, Some((up_to, _)), _) => up_to.or(bound).max(meta.read),
                (true, None, Some(_)) => bound.max(meta.read),
                _ => meta.read,
            };
            if meta.round == round && !render && meta.read == read && taken.is_none() {
                continue;
            }
            if meta.round.is_some() != round.is_some() {
                self.store().fields.lock().changed.insert(place.clone());
            }
            let mut committed = Vec::new();
            match (render, taken, filing.as_mut()) {
                (true, taken, Some(flipped)) if windowed => {
                    let kind = self.fields_kind(table, &place.2)?;
                    let Some(settled) = self.fields_window_file(
                        &place,
                        (&kind, &mut meta),
                        taken,
                        (&mut committed, flipped),
                    )?
                    else {
                        if !committed.is_empty() {
                            shown.push((place, committed));
                        }
                        continue;
                    };
                    answered |= settled;
                }
                (false, Some(taken), _) => self.fields_window_keep(&place, &mut meta, &taken)?,
                _ => {}
            }
            meta.read = read;
            meta.round = round;
            if render {
                meta.rendered = None;
            }
            let at = at_place(&identity, &place);
            self.driver
                .keys(&mut |keys| keys.field_meta_write(at, &meta))?;
            if render {
                let kind = self.fields_kind(table, &place.2)?;
                committed.extend(self.fields_render(&place, &kind)?);
                shown.push((place, committed));
            }
        }
        if ended && let Some(first) = first {
            let mut released = self.fields_unpinned(table, row)?;
            if !released.is_empty() {
                match shown.last_mut() {
                    Some((_, committed)) => committed.append(&mut released),
                    None => shown.push((first, released)),
                }
            }
        }
        if answered {
            self.fields_unfollow(table, row)?;
        }
        Ok(shown)
    }

    /// docs/spec/fields/merge.yaml, Holds
    fn fields_unpinned(&self, table: &str, row: &str) -> Result<Vec<CommitResult>, StorageError> {
        let runtime = self.store().runtime(table)?;
        let mut names = Vec::new();
        for def in &runtime.def.merge_fields {
            if def.held()? {
                names.push(crate::store::reference(table, row, &def.field));
            }
        }
        if names.is_empty() {
            return Ok(Vec::new());
        }
        let written = self.held_with(&names, &mut |holds| {
            for name in &names {
                if let Some(field) = holds.fields.get(name) {
                    field.stale();
                }
            }
            Ok(())
        })?;
        Ok(written.committed)
    }

    /// docs/spec/fields/merge.yaml, Holds
    pub(in crate::store) fn fields_holding(
        &self,
        table: &str,
        row: &str,
        at: Option<i64>,
    ) -> Result<bool, StorageError> {
        let identity = self.fields_identity();
        let runtime = self.store().runtime(table)?;
        let mut landed = Vec::new();
        for def in &runtime.def.merge_fields {
            let place = (table.to_owned(), row.to_owned(), def.field.clone());
            let key = at_place(&identity, &place);
            let Some(meta) = self.driver.keys(&mut |keys| keys.field_meta_read(key))? else {
                continue;
            };
            if !meta.landed() || !self.fields_read(&place)? {
                continue;
            }
            if meta.round.is_some() {
                return Ok(true);
            }
            landed.push((place, meta));
        }
        let Some(ts) = at else {
            return Ok(false);
        };
        if landed
            .iter()
            .all(|(_, meta)| meta.read.is_some_and(|read| read >= ts))
        {
            return Ok(false);
        }
        for (place, mut meta) in landed {
            meta.round = Some(Round {
                bound: Some(ts),
                reach: Reach::Unread,
            });
            let key = at_place(&identity, &place);
            self.driver
                .keys(&mut |keys| keys.field_meta_write(key, &meta))?;
            self.store().fields.lock().changed.insert(place);
        }
        Ok(true)
    }

    /// docs/spec/fields/log.yaml, Unrendered
    pub(in crate::store) fn fields_pinned(
        &self,
        table: &str,
        row: &str,
        ts: i64,
    ) -> Result<bool, StorageError> {
        let identity = self.fields_identity();
        let runtime = self.store().runtime(table)?;
        for def in &runtime.def.merge_fields {
            let place = (table.to_owned(), row.to_owned(), def.field.clone());
            let at = at_place(&identity, &place);
            let Some(meta) = self.driver.keys(&mut |keys| keys.field_meta_read(at))? else {
                continue;
            };
            if meta.landed()
                && meta
                    .round
                    .is_some_and(|round| round.bound.is_none_or(|bound| bound < ts))
                && self.fields_read(&place)?
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// docs/spec/fields/log.yaml, Unrendered; docs/spec/sync/reclaim.yaml, Wait, Fresh, Ahead
    fn fields_stop(
        &self,
        at: Place<'_>,
        page: &[(Row, bool)],
        (known, window): (&Frontier, Option<&crate::fields::Window>),
        (writer, writers): (Option<Writer>, &[Writer]),
    ) -> Result<Stop, StorageError> {
        let ours = |by: &Writer| Some(*by) == writer || writers.contains(by);
        let mut stop = Stop {
            at: None,
            owned: Vec::new(),
            stall: None,
        };
        if window.is_none() && !page.iter().any(|(row, _)| ours(&row.writer)) {
            return Ok(stop);
        }
        let mut known = known.clone();
        let mut through = 0;
        if let Some(window) = window {
            for (by, counter) in window.known.entries() {
                known.raise(*by, *counter);
            }
            through = writer.map_or_default(|own| window.known.get(&own));
        }
        let next = self.fields_replica()?.next;
        let mut answered = Vec::new();
        stop.owned.reserve(page.len());
        for (index, (row, refused)) in page.iter().enumerate() {
            if !ours(&row.writer) {
                stop.owned.push(None);
                if known.get(&row.writer) >= row.counter {
                    continue;
                }
                if !refused && !known_covers(&known, row) {
                    stop.stall = Some(index);
                    break;
                }
                known.raise(row.writer, row.counter);
                continue;
            }
            let entry = self.driver.keys(&mut |keys| {
                let Some(ordinal) = keys.field_own_read(at, &row.writer, row.counter)? else {
                    return Ok(None);
                };
                let deferred = keys.field_deferred_read(at, &row.writer, row.counter)?;
                Ok(Some((ordinal, deferred)))
            })?;
            let queued = entry.as_ref().map(|(_, deferred)| deferred.is_none());
            stop.owned.push(Some(entry));
            match queued {
                Some(true) => {
                    stop.at = Some(row.counter);
                    return Ok(stop);
                }
                Some(false) => {
                    if !refused && !known_covers(&known, row) {
                        stop.stall = Some(index);
                        break;
                    }
                    if Some(row.writer) == writer {
                        answered.push(row.counter);
                    }
                }
                None => {
                    if Some(row.writer) == writer && row.counter > next {
                        let held = self.driver.keys(&mut |keys| {
                            keys.field_own_after(at, &row.writer, through, answered.len() + 1)
                        })?;
                        if held.iter().any(|(counter, _)| !answered.contains(counter)) {
                            stop.at = Some(row.counter);
                            return Ok(stop);
                        }
                    }
                    if known.get(&row.writer) >= row.counter {
                        continue;
                    }
                    if !refused && !known_covers(&known, row) {
                        stop.stall = Some(index);
                        break;
                    }
                    known.raise(row.writer, row.counter);
                }
            }
        }
        Ok(stop)
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one transaction's steps, in the order the answer's rows take them"
    )]
    fn fields_tail(
        &self,
        place: &FieldPlace,
        (tail, up_to): (&Tail, Option<i64>),
        (flipped, unprinted): (&mut Vec<RetainedRevision>, &mut Vec<(String, [u8; 8])>),
        (kept, taken): (&mut Option<Meta>, &mut Option<Page>),
    ) -> Result<(Fed, Vec<CommitResult>), StorageError> {
        let identity = self.fields_identity();
        let at = at_place(&identity, place);
        let Some(mut meta) = self.driver.keys(&mut |keys| keys.field_meta_read(at))? else {
            return Ok((
                Fed::Applied {
                    moved: false,
                    stalled: false,
                },
                Vec::new(),
            ));
        };
        let writer = self.fields_replica()?.writer;
        let writers = self.replica_writers()?;
        let kind = self.fields_kind(&place.0, &place.2)?;
        let before = meta.known.clone();
        let mut stalled = false;
        let mut committed = Vec::new();
        let mut reading = Pager::default();
        #[cfg(feature = "counters")]
        let bases = crate::Phase::enter("feed: bases read");
        for held in &tail.rows {
            let named = Pager::writer(&held.row).map_err(|refusal| fed(&refusal))?;
            if !reading.holds(&named) {
                let base = self
                    .driver
                    .keys(&mut |keys| keys.field_base_read(at, &named))?;
                reading.load(named, base);
            }
        }
        #[cfg(feature = "counters")]
        drop(bases);
        #[cfg(feature = "counters")]
        let rows = crate::Phase::enter("feed: rows filed");
        let mut page = Vec::with_capacity(tail.rows.len());
        for held in &tail.rows {
            let Some(row) = reading.read(&held.row).map_err(|refusal| fed(&refusal))? else {
                stalled = true;
                break;
            };
            page.push((row.clone(), held.refused));
        }
        let stop = self.fields_stop(
            at,
            &page,
            (&meta.known, meta.window.as_ref()),
            (writer, &writers),
        )?;
        if let Some(counter) = stop.at {
            self.fields_risen(place, &before, &meta)?;
            return Ok((Fed::Wait(counter), committed));
        }
        // docs/spec/fields/log.yaml, Unrendered
        if meta.landed()
            && (meta.window.is_some()
                || stop
                    .owned
                    .iter()
                    .any(|entry| matches!(entry, Some(Some(_)))))
        {
            stalled |= stop.stall.is_some();
            if !stalled {
                if !self.fields_window_sown(at, &mut meta, &page)? {
                    self.fields_unsown(place)?;
                    return Ok((
                        Fed::Applied {
                            moved: false,
                            stalled: false,
                        },
                        committed,
                    ));
                }
                // docs/spec/sync/reclaim.yaml, Ahead
                for ((row, _), entry) in page.iter().zip(&stop.owned) {
                    if matches!(entry, Some(None)) && Some(row.writer) == writer {
                        self.fields_ahead(row)?;
                    }
                }
                meta.cursor = tail.cursor.max(meta.cursor);
                for (named, base) in reading.through(tail.prefix).entries() {
                    self.driver
                        .keys(&mut |keys| keys.field_base_write(at, named, base))?;
                }
                self.driver
                    .keys(&mut |keys| keys.field_meta_write(at, &meta))?;
                *taken = Some(page);
            }
            *kept = Some(meta);
            return Ok((
                Fed::Applied {
                    moved: false,
                    stalled,
                },
                committed,
            ));
        }
        let Some(filed) = self.fields_file_rows(
            place,
            (&kind, &mut meta),
            (page, stop.owned),
            (writer, &writers),
            (&mut committed, flipped),
        )?
        else {
            return Ok((
                Fed::Applied {
                    moved: false,
                    stalled: false,
                },
                committed,
            ));
        };
        let (mut moved, answered) = (filed.moved, filed.answered);
        stalled |= filed.stalled;
        #[cfg(feature = "counters")]
        drop(rows);
        #[cfg(feature = "counters")]
        let landing_phase = crate::Phase::enter("feed: bases written and landing");
        if !stalled {
            meta.cursor = tail.cursor.max(meta.cursor);
            for (named, base) in reading.through(tail.prefix).entries() {
                self.driver
                    .keys(&mut |keys| keys.field_base_write(at, named, base))?;
            }
        }
        let bound = match meta.unlanded() {
            Some(unlanded) => Some(unlanded.grant.up_to),
            None => self
                .driver
                .keys(&mut |keys| keys.field_grant_read(at))?
                .map(|grant| grant.up_to),
        };
        let current = bound.is_some() && bound == up_to;
        // docs/spec/fields/merge.yaml, Unlogged
        if !meta.landed()
            && !tail.more
            && current
            && meta.next == 0
            && !crate::store::held::holds(&kind)
        {
            let seeded = match meta.unlanded() {
                Some(unlanded) => !unlanded.opened && unlanded.base != digest_of(&empty(&kind)?),
                None => self
                    .doc_before(&place.0, &place.1)?
                    .and_then(|doc| doc.get(place.2.as_str()).cloned())
                    .map_or(Ok(None), |rendered| seeds(&kind, &rendered))?
                    .unwrap_or(false),
            };
            if seeded {
                self.driver
                    .keys(&mut |keys| keys.field_meta_write(at, &meta))?;
                return Ok((Fed::Unseeded, Vec::new()));
            }
        }
        let landing = !meta.landed() && !tail.more && current && !stalled;
        if landing {
            let unlanded = meta.land();
            let handed = unlanded.is_some();
            if !self.fields_compile(place, &kind, &mut meta, unlanded, unprinted)? {
                return Ok((
                    Fed::Applied {
                        moved: false,
                        stalled,
                    },
                    committed,
                ));
            }
            if handed {
                self.store().fields.lock().changed.insert(place.clone());
            }
        }
        if meta.landed() && self.fields_risen(place, &before, &meta)? {
            moved = true;
            if let Some(risen) = self.driver.keys(&mut |keys| keys.field_meta_read(at))? {
                meta = risen;
            }
        }
        #[cfg(feature = "counters")]
        drop(landing_phase);
        if meta.landed() && (moved || landing) {
            meta.rendered.get_or_insert(before);
        }
        self.driver
            .keys(&mut |keys| keys.field_meta_write(at, &meta))?;
        if answered {
            self.fields_unfollow(&place.0, &place.1)?;
        } else {
            *kept = Some(meta);
        }
        Ok((
            Fed::Applied {
                moved: landing || !committed.is_empty(),
                stalled,
            },
            committed,
        ))
    }

    /// docs/spec/fields/log.yaml, Born
    fn fields_file_rows(
        &self,
        place: &FieldPlace,
        (kind, meta): (&Kind, &mut Meta),
        (rows, mut owned): (Page, Vec<Option<Owned>>),
        (writer, writers): (Option<Writer>, &[Writer]),
        (committed, flipped): (&mut Vec<CommitResult>, &mut Vec<RetainedRevision>),
    ) -> Result<Option<Filed>, StorageError> {
        let identity = self.fields_identity();
        let at = at_place(&identity, place);
        let mut filed = Filed::default();
        let mut passing = None;
        let mut refiled: Vec<Writer> = Vec::new();
        for (index, (taken, refused)) in rows.into_iter().enumerate() {
            let row = &taken;
            if let Some((by, counter)) = passing.take() {
                meta.pass(writer, by, counter);
            }
            passing = Some((row.writer, row.counter));
            let read = owned
                .get_mut(index)
                .and_then(Option::take)
                .filter(|_| !refiled.contains(&row.writer));
            let entry = match read {
                Some(entry) => entry,
                None => self.driver.keys(&mut |keys| {
                    let Some(ordinal) = keys.field_own_read(at, &row.writer, row.counter)? else {
                        return Ok(None);
                    };
                    let deferred = keys.field_deferred_read(at, &row.writer, row.counter)?;
                    Ok(Some((ordinal, deferred)))
                })?,
            };
            if let Some((ordinal, deferred)) = entry {
                if !refused && !known_covers(&meta.known, row) {
                    filed.stalled = true;
                    break;
                }
                let after = meta.after(writer, row);
                let (by, counter) = (row.writer, row.counter);
                let (listed, kept) = self.fields_answered(
                    place,
                    kind,
                    ordinal,
                    (taken, after),
                    refused.then_some(crate::types::Rejection::Rejected),
                    deferred.as_ref(),
                )?;
                self.fields_unstood(at, meta, (&by, counter))?;
                self.fields_unretire(at, writer, meta)?;
                committed.extend(listed);
                flipped.extend(kept);
                filed.moved = true;
                filed.answered = true;
                continue;
            }
            if meta.seed.is_some() && row.writer == Writer::deployment() && row.counter == 1 {
                if !self.fields_sown(at, row)? {
                    self.fields_unsown(place)?;
                    return Ok(None);
                }
                meta.seed = None;
                self.store()
                    .sown
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
            let own = Some(row.writer) == writer;
            if meta.known.get(&row.writer) >= row.counter {
                if !(own || refused) {
                    continue;
                }
                let holds = self.fields_fold(place, kind, &mut |fold| {
                    Ok(fold.holds(&row.writer, row.counter))
                })?;
                if refused && holds {
                    return Err(refused_settled());
                }
                if holds || refused {
                    continue;
                }
            }
            if !refused && !known_covers(&meta.known, row) {
                filed.stalled = true;
                break;
            }
            if own {
                self.fields_ahead(row)?;
            }
            let by = row.writer;
            self.fields_take(place, kind, meta, taken, refused)?;
            if Some(by) == writer || writers.contains(&by) {
                refiled.push(by);
            }
            filed.moved = true;
        }
        if !filed.stalled
            && let Some((by, counter)) = passing
        {
            meta.pass(writer, by, counter);
        }
        Ok(Some(filed))
    }

    /// docs/spec/fields/log.yaml, Born
    fn fields_window_sown(
        &self,
        at: Place<'_>,
        meta: &mut Meta,
        page: &[(Row, bool)],
    ) -> Result<bool, StorageError> {
        if meta.seed.is_none() {
            return Ok(true);
        }
        let Some((seed, _)) = page
            .iter()
            .find(|(row, _)| row.writer == Writer::deployment() && row.counter == 1)
        else {
            return Ok(true);
        };
        if !self.fields_sown(at, seed)? {
            return Ok(false);
        }
        meta.seed = None;
        self.store()
            .sown
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(true)
    }

    /// docs/spec/fields/log.yaml, Unrendered, Born
    fn fields_window_file(
        &self,
        place: &FieldPlace,
        (kind, meta): (&Kind, &mut Meta),
        taken: Option<Page>,
        (committed, flipped): (&mut Vec<CommitResult>, &mut Vec<RetainedRevision>),
    ) -> Result<Option<bool>, StorageError> {
        let identity = self.fields_identity();
        let at = at_place(&identity, place);
        let pages = meta.window.take().map_or_default(|window| window.pages);
        let mut taken = taken.filter(|page| !page.is_empty());
        if pages == 0 && taken.is_none() {
            return Ok(Some(false));
        }
        let writer = self.fields_replica()?.writer;
        let writers = self.replica_writers()?;
        let before = meta.known.clone();
        let mut answered = false;
        for page in 0..=pages {
            let rows = if page < pages {
                self.driver
                    .keys(&mut |keys| keys.field_window_page(at, page))?
            } else {
                match taken.take() {
                    Some(rows) => rows,
                    None => break,
                }
            };
            let Some(filed) = self.fields_file_rows(
                place,
                (kind, meta),
                (rows, Vec::new()),
                (writer, &writers),
                (committed, flipped),
            )?
            else {
                return Ok(None);
            };
            if filed.stalled {
                return Err(corrupt("a window's row before a row its frontier names"));
            }
            answered |= filed.answered;
        }
        if pages > 0 {
            self.driver.keys(&mut |keys| keys.field_window_drop(at))?;
        }
        if self.fields_risen(place, &before, meta)?
            && let Some(risen) = self.driver.keys(&mut |keys| keys.field_meta_read(at))?
        {
            *meta = risen;
        }
        Ok(Some(answered))
    }

    /// docs/spec/fields/log.yaml, Unrendered
    fn fields_window_keep(
        &self,
        place: &FieldPlace,
        meta: &mut Meta,
        taken: &[(Row, bool)],
    ) -> Result<(), StorageError> {
        let identity = self.fields_identity();
        let at = at_place(&identity, place);
        let window = meta.window.get_or_insert_with(|| crate::fields::Window {
            pages: 0,
            known: Frontier::default(),
        });
        if taken.is_empty() {
            return Ok(());
        }
        let page = window.pages;
        for (index, (row, refused)) in (0_u64..).zip(taken) {
            self.driver
                .keys(&mut |keys| keys.field_window_write(at, (page, index), (row, *refused)))?;
            window.known.raise(row.writer, row.counter);
        }
        window.pages += 1;
        Ok(())
    }
}
