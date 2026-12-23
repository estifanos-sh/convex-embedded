//! docs/spec/storage/layout.md, Plan

use std::cmp::Ordering;
use std::collections::btree_map;
use std::ops::Bound as Edge;

use super::documents::{TableRuntime, doc_scan, doc_scan_run};
use super::run::{Ordered, Run, no_run};
use super::{ColValue, DEFAULT_READ_PAGE, READ_CAP, StorageError, Txn};
use crate::data::{Data, Fields};
use crate::keyspace::documents::Found;
use crate::objects::Objects;
use crate::query::Filters;
use crate::types::{Bound, Order, Plan, PlanAnswer};

struct Reads {
    read: Vec<String>,
}

impl Reads {
    fn new(plan: &Plan) -> Self {
        let mut paths = Vec::new();
        for filter in &plan.filters {
            filter.fields(&mut paths);
        }
        let mut read: Vec<String> = paths.iter().map(|path| path.root().to_owned()).collect();
        read.sort_unstable();
        read.dedup();
        Self { read }
    }
}

#[derive(Clone, Copy)]
enum Body<'b> {
    Stored,
    Picked(&'b Fields, usize),
}

fn compare_keys(left: &[Vec<u8>], right: &[Vec<u8>], order: Order) -> Ordering {
    let ascending = left
        .iter()
        .zip(right)
        .map(|(left, right)| left.cmp(right))
        .find(|order| order.is_ne())
        .unwrap_or(Ordering::Equal);
    match order {
        Order::Asc => ascending,
        Order::Desc => ascending.reverse(),
    }
}

fn encode_columns(columns: &[ColValue]) -> Key {
    columns.iter().map(ColValue::encode_key).collect()
}

enum Next {
    Go,
    Stop,
}

#[derive(Clone, Copy)]
struct Scanner<'r> {
    runtime: &'r TableRuntime,
    reads: &'r Reads,
    run: Option<&'r Run>,
}

impl Scanner<'_> {
    fn shadowed(&self, id: &str) -> bool {
        self.run
            .is_some_and(|run| run.stands_in(&self.runtime.def.name, id))
    }
}

type Key = Vec<Vec<u8>>;

fn span(
    bounds: &[Bound],
    after: Option<&[ColValue]>,
    order: Order,
) -> Option<(Edge<Key>, Edge<Key>)> {
    let mut prefix: Key = Vec::new();
    let (mut low, mut high) = (Edge::Unbounded, Edge::Unbounded);
    let beyond = |prefix: &[Vec<u8>], value: &ColValue| {
        let mut key = prefix.to_vec();
        let mut column = value.encode_key();
        column.push(0);
        key.push(column);
        key
    };
    for bound in bounds {
        match bound {
            Bound::Eq { value } => prefix.push(value.encode_key()),
            Bound::Range {
                lower,
                lower_inclusive,
                upper,
                upper_inclusive,
            } => {
                if let Some(lower) = lower {
                    low = Edge::Included(if *lower_inclusive {
                        let mut key = prefix.clone();
                        key.push(lower.encode_key());
                        key
                    } else {
                        beyond(&prefix, lower)
                    });
                }
                if let Some(upper) = upper {
                    high = Edge::Excluded(if *upper_inclusive {
                        beyond(&prefix, upper)
                    } else {
                        let mut key = prefix.clone();
                        key.push(upper.encode_key());
                        key
                    });
                }
            }
        }
    }
    if let (Edge::Unbounded, false) = (&low, prefix.is_empty()) {
        low = Edge::Included(prefix.clone());
    }
    if let (Edge::Unbounded, Some((last, before))) = (&high, prefix.split_last()) {
        let mut key = before.to_vec();
        let mut column = last.clone();
        column.push(0);
        key.push(column);
        high = Edge::Excluded(key);
    }
    if let Some(after) = after {
        let after = encode_columns(after);
        match order {
            Order::Asc => {
                if !matches!(&low, Edge::Included(key) | Edge::Excluded(key) if *key > after) {
                    low = Edge::Excluded(after);
                }
            }
            Order::Desc => {
                if !matches!(&high, Edge::Excluded(key) if *key <= after) {
                    high = Edge::Excluded(after);
                }
            }
        }
    }
    if let (Edge::Included(low) | Edge::Excluded(low), Edge::Excluded(high)) = (&low, &high)
        && low >= high
    {
        return None;
    }
    Some((low, high))
}

struct Buffered<'r> {
    run: &'r Run,
    order: &'r Ordered,
    rows: btree_map::Range<'r, Key, usize>,
    descending: bool,
    next: Option<(&'r Key, usize)>,
}

impl Buffered<'_> {
    fn peek(&mut self) -> Option<&[Vec<u8>]> {
        if self.next.is_none() {
            let entry = if self.descending {
                self.rows.next_back()
            } else {
                self.rows.next()
            };
            if let Some((key, &index)) = entry {
                self.next = Some((key, index));
            }
        }
        self.next.map(|(key, _)| key.as_slice())
    }
}

#[derive(Clone, Copy)]
enum Place {
    Staged(usize),
    Store(usize, usize),
}

struct Walk<'p> {
    plan: &'p Plan,
    staging: Option<Buffered<'p>>,
    staged: Vec<(&'p Key, usize)>,
    end: Option<Key>,
    probe: Key,
    filters: Filters<'p>,
    answer: PlanAnswer,
    rows: Objects,
    emitted: usize,
    scanned: usize,
    at: Place,
    places: Vec<Place>,
    stopped: bool,
    after: Option<Vec<ColValue>>,
    after_at: Option<usize>,
    last: Option<Place>,
    measure: super::walk::Measure<'p>,
    /// docs/spec/runtime/limits/documents.yaml, Measured
    unknown: Vec<&'p str>,
}

impl<'p> Walk<'p> {
    fn new(
        plan: &'p Plan,
        staging: Option<Buffered<'p>>,
        measure: super::walk::Measure<'p>,
    ) -> Self {
        Self {
            plan,
            staging,
            staged: Vec::new(),
            end: plan.end.as_deref().map(encode_columns),
            probe: Key::new(),
            filters: Filters::new(&plan.filters, &plan.declared),
            answer: PlanAnswer::default(),
            rows: Objects::default(),
            emitted: 0,
            scanned: 0,
            at: Place::Staged(0),
            places: Vec::new(),
            stopped: false,
            after: plan.after.clone(),
            after_at: None,
            last: None,
            measure,
            unknown: Vec::new(),
        }
    }

    fn compares(&mut self) -> bool {
        self.end.is_some() || self.ahead().is_some()
    }

    fn ahead(&mut self) -> Option<&[Vec<u8>]> {
        self.staging.as_mut().and_then(Buffered::peek)
    }

    fn spent(&self) -> bool {
        let Some(limits) = self.plan.page else {
            return false;
        };
        !limits.pinned
            && self.answer.read > 0
            && (limits.rows.is_some_and(|rows| self.answer.read >= rows)
                || limits.bytes.is_some_and(|bytes| self.scanned >= bytes))
    }

    fn visit(
        &mut self,
        key: Option<&[Vec<u8>]>,
        id: &str,
        creation_time: f64,
        size: usize,
        fields: Option<&Fields>,
        hand: impl FnOnce(&mut Self),
    ) -> Result<Next, StorageError> {
        let plan = self.plan;
        if self
            .end
            .as_deref()
            .zip(key)
            .is_some_and(|(end, key)| compare_keys(key, end, plan.order).is_gt())
        {
            self.stopped = true;
            return Ok(Next::Stop);
        }
        if self.spent() {
            self.answer.cut = true;
            self.stopped = true;
            return Ok(Next::Stop);
        }
        let size = crate::DocumentSize::sized(size, 0);
        self.answer.read += 1;
        self.answer.bytes += size + plan.hosted;
        self.scanned += size + id.len();
        self.last = Some(self.at);
        if plan.page.is_some() {
            self.places.push(self.at);
        }
        if self.answer.read > plan.budget.rows || self.answer.bytes > plan.budget.bytes {
            self.stopped = true;
            return Ok(Next::Stop);
        }
        if let Some(fields) = fields
            && !self
                .filters
                .passes(id, creation_time, fields)
                .map_err(StorageError::from)?
        {
            return Ok(Next::Go);
        }
        hand(self);
        self.emitted += 1;
        if self.emitted >= plan.take {
            self.stopped = true;
            return Ok(Next::Stop);
        }
        Ok(Next::Go)
    }

    fn hand(
        &mut self,
        data: &Data,
        id: &str,
        creation_time: f64,
        bytes: &[u8],
    ) -> Result<(), StorageError> {
        data.row(&mut self.rows, id, creation_time, bytes)?;
        Ok(())
    }

    fn staged(&mut self) -> Result<Next, StorageError> {
        let Some(staging) = &mut self.staging else {
            return Ok(Next::Go);
        };
        staging.peek();
        let run = staging.run;
        let Some((key, index)) = staging.next.take() else {
            return Ok(Next::Go);
        };
        let Some((id, creation_time, fields)) = run.staged(index) else {
            return Ok(Next::Go);
        };
        let ids = self.measure.object(fields);
        self.unknown = self.measure.unknown(&ids);
        if !self.unknown.is_empty() {
            if let Some(staging) = &mut self.staging {
                staging.next = Some((key, index));
            }
            return Ok(Next::Stop);
        }
        let read = self.answer.read;
        self.at = Place::Staged(self.staged.len());
        let next = self.visit(
            Some(key),
            id,
            creation_time,
            fields.size() - self.measure.excess(&ids),
            Some(fields),
            |walk| walk.rows.staged(id, creation_time, fields),
        )?;
        if self.answer.read > read {
            self.staged.push((key, index));
        } else if let Some(staging) = &mut self.staging {
            staging.next = Some((key, index));
        }
        Ok(next)
    }

    fn staged_before(&mut self, key: Option<&[Vec<u8>]>) -> Result<Next, StorageError> {
        let order = self.plan.order;
        while let Some(next) = self.ahead() {
            if key.is_none_or(|key| compare_keys(next, key, order).is_ge()) {
                break;
            }
            if let Next::Stop = self.staged()? {
                return Ok(Next::Stop);
            }
        }
        Ok(Next::Go)
    }
}

impl Txn<'_> {
    pub(super) fn plan_read(&self, plan: &Plan) -> Result<PlanAnswer, StorageError> {
        let runtime = self.store().runtime(&plan.table)?;
        let bounds = plan.bounds.as_deref().unwrap_or(&[]);
        let mut scan = doc_scan(
            &runtime,
            plan.index.as_deref(),
            bounds,
            plan.order == Order::Desc,
        )?;
        scan.budget = lsm::STEP;
        // docs/spec/queries/pagination.yaml, Reached
        scan.until.clone_from(&plan.end);
        let reads = Reads::new(plan);
        let mut held = plan.run.as_ref().map(|_| self.store().run.lock());
        let run = match (&plan.run, held.as_deref_mut()) {
            (Some(fields), Some(Some(run))) => Some((run.ordered(&plan.table, fields)?, &*run)),
            (Some(_), _) => return Err(no_run()),
            (None, _) => None,
        };
        let reading = Scanner {
            runtime: &runtime,
            reads: &reads,
            run: run.map(|(_, run)| run),
        };
        let staging = match run {
            Some((at, run)) => match (
                run.order(at),
                span(bounds, plan.after.as_deref(), plan.order),
            ) {
                (Some(order), Some(edges)) => Some(Buffered {
                    run,
                    order,
                    rows: order.rows.range(edges),
                    descending: plan.order == Order::Desc,
                    next: None,
                }),
                _ => None,
            },
            None => None,
        };
        let measure = super::walk::Measure::new(runtime.walk.as_deref());
        let mut walk = Walk::new(plan, staging, measure);
        let mut chunk = plan.take.clamp(1, DEFAULT_READ_PAGE);
        let mut kept: Vec<Found> = Vec::new();
        loop {
            scan.after.clone_from(&walk.after);
            let (found, done) = self.plan_chunk(&reading, &mut walk, &scan, chunk, kept.len())?;
            let bodies = found.read;
            #[cfg(feature = "counters")]
            crate::FETCHED.fetch_add(bodies as u64, std::sync::atomic::Ordering::Relaxed);
            let more = found.hits.len() > bodies;
            if let Some(at) = walk.after_at.take() {
                walk.after = Some(found.columns(&found.hits[at])?);
            }
            kept.push(found);
            if self.learned(&mut walk)? {
                continue;
            }
            if done {
                break;
            }
            if !more {
                while walk.ahead().is_some() {
                    if let Next::Stop = walk.staged()?
                        && !self.learned(&mut walk)?
                    {
                        break;
                    }
                }
                break;
            }
            chunk = if bodies < chunk {
                bodies.max(1)
            } else {
                (chunk * 2).min(READ_CAP)
            };
        }
        Self::plan_answer(walk, &kept)
    }

    /// docs/spec/runtime/limits/documents.yaml, Measured
    fn learned(&self, walk: &mut Walk<'_>) -> Result<bool, StorageError> {
        let unknown = std::mem::take(&mut walk.unknown);
        for table in &unknown {
            walk.measure.learn(table, self.hosted_length(table)?);
        }
        Ok(!unknown.is_empty())
    }

    fn plan_chunk(
        &self,
        reading: &Scanner<'_>,
        walk: &mut Walk<'_>,
        scan: &crate::keyspace::documents::Scan,
        chunk: usize,
        place: usize,
    ) -> Result<(Found, bool), StorageError> {
        let Scanner { runtime, reads, .. } = *reading;
        let data = &runtime.layout.data;
        let filtered = !walk.plan.filters.is_empty();
        let read: Vec<&str> = reads.read.iter().map(String::as_str).collect();
        let mut done = false;
        let found = doc_scan_run(
            self,
            runtime,
            scan.clone(),
            chunk + 1,
            chunk,
            &mut |found, index, stored| {
                let id = found.id(&found.hits[index]);
                let shadowed = reading.shadowed(id);
                let picked = if filtered && !shadowed {
                    Some(data.pick(stored, &read)?)
                } else {
                    None
                };
                let body = match &picked {
                    Some((fields, size)) => Body::Picked(fields, *size),
                    None => Body::Stored,
                };
                let stop = Self::plan_row(reading, walk, found, (place, index), stored, body)?;
                done = stop && walk.unknown.is_empty();
                Ok(!stop)
            },
        )?;
        Ok((found, done))
    }

    fn plan_row(
        reading: &Scanner<'_>,
        walk: &mut Walk<'_>,
        found: &Found,
        (place, index): (usize, usize),
        stored: &[u8],
        body: Body<'_>,
    ) -> Result<bool, StorageError> {
        let Scanner { runtime, .. } = *reading;
        let data = &runtime.layout.data;
        let hit = &found.hits[index];
        let id = found.id(hit);
        let mut probe = std::mem::take(&mut walk.probe);
        let key = if walk.compares() {
            found.write_keys(hit, &mut probe)?;
            Some(probe.as_slice())
        } else {
            None
        };
        if let Next::Stop = walk.staged_before(key)? {
            return Ok(true);
        }
        if reading.shadowed(id) {
            walk.after_at = Some(index);
            return Ok(false);
        }
        let ids = data.references(stored, &walk.measure)?;
        walk.unknown = walk.measure.unknown(&ids);
        if !walk.unknown.is_empty() {
            walk.probe = probe;
            return Ok(true);
        }
        let mark = walk.rows.mark();
        let (size, copied, fields) = match body {
            Body::Picked(fields, size) => (size, false, Some(fields)),
            Body::Stored => (
                data.row(&mut walk.rows, id, hit.creation_time, stored)?,
                true,
                None,
            ),
        };
        let size = size - walk.measure.excess(&ids);
        let read = walk.answer.read;
        let mut written = Ok(());
        let mut handed = false;
        walk.at = Place::Store(place, index);
        let next = walk.visit(key, id, hit.creation_time, size, fields, |walk| {
            handed = true;
            written = if copied {
                Ok(())
            } else {
                walk.hand(data, id, hit.creation_time, stored)
            };
        })?;
        walk.probe = probe;
        if !handed {
            walk.rows.truncate(mark);
        }
        written?;
        if walk.answer.read > read {
            walk.after_at = Some(index);
        }
        Ok(matches!(next, Next::Stop))
    }

    fn plan_answer(walk: Walk<'_>, kept: &[Found]) -> Result<PlanAnswer, StorageError> {
        let Walk {
            plan,
            staging,
            staged,
            filters,
            mut answer,
            rows,
            scanned,
            places,
            stopped,
            after,
            last,
            ..
        } = walk;
        let staged_columns = |index: usize| -> Result<Option<Vec<ColValue>>, StorageError> {
            staging
                .as_ref()
                .and_then(|staging| {
                    let (id, creation_time, data) = staging.run.staged(index)?;
                    Some(staging.order.key(id, creation_time, data))
                })
                .transpose()
        };
        let key = |place: Place| -> Result<Option<Vec<ColValue>>, StorageError> {
            match place {
                Place::Staged(at) => staged
                    .get(at)
                    .map_or(Ok(None), |&(_, index)| staged_columns(index)),
                Place::Store(chunk, at) => kept
                    .get(chunk)
                    .and_then(|found| Some((found, found.hits.get(at)?)))
                    .map(|(found, hit)| found.columns(hit))
                    .transpose(),
            }
        };
        answer.last = last.map(key).transpose()?.flatten();
        answer.exhausted = !stopped;
        answer.scanned = scanned;
        if let Some(limits) = plan.page {
            if answer.exhausted
                && !limits.pinned
                && answer.read > 0
                && limits.bytes.is_some_and(|bytes| scanned >= bytes)
            {
                answer.cut = true;
                answer.exhausted = false;
            }
            if places.len() > 2 {
                answer.middle = places
                    .get(places.len() / 2)
                    .copied()
                    .map(key)
                    .transpose()?
                    .flatten();
            }
        }
        answer.after = match (after, staged.last()) {
            (Some(after), Some((read, _)))
                if compare_keys(&encode_columns(&after), read, plan.order).is_ge() =>
            {
                Some(after)
            }
            (_, Some(&(_, index))) => staged_columns(index)?,
            (after, None) => after,
        };
        answer.disclosed = filters.disclosed();
        answer.rows = rows;
        Ok(answer)
    }
}
