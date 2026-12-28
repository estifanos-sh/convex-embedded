//! docs/spec/storage/layout.md, Plan

use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::{BTreeMap, btree_map};
use std::ops::{Bound as Edge, RangeBounds as _};

use value::Object;

use super::documents::{TableRuntime, doc_scan, doc_scan_run};
use super::run::{Ordered, Run, no_run};
use super::system::{Position, Record, Staged, System, columns};
use super::{Account, COUNT, ColValue, DEFAULT_READ_PAGE, READ_CAP, StorageError, Tally, Txn};
use crate::data::{Data, Fields};
use crate::keyspace::documents::Found;
use crate::objects::Objects;
use crate::query::Filters;
use crate::types::{Bound, Order, OverlayRow, Plan, PlanAnswer, Walk as KeyWalk};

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

/// docs/spec/runtime/limits/documents.yaml, Measured
#[derive(Default)]
enum Unresolved<'p> {
    #[default]
    None,
    Staged(Vec<&'p str>),
    Stored {
        tables: Vec<&'p str>,
        index: usize,
        body: Vec<u8>,
    },
}

impl<'p> Unresolved<'p> {
    fn tables(&self) -> &[&'p str] {
        match self {
            Self::None => &[],
            Self::Staged(tables) | Self::Stored { tables, .. } => tables,
        }
    }
}

/// docs/spec/runtime/limits/documents.yaml, Measured
enum Step<'p> {
    Go,
    Stop,
    Unmet(Vec<&'p str>),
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

/// docs/spec/runtime/dispatch.yaml, Systems
type Laid<'r> = (Cow<'r, str>, f64, Cow<'r, Object>);

trait Overlaid {
    fn row(&self, index: usize) -> Option<Laid<'_>>;
    fn columns(&self, key: &Key, index: usize) -> Result<Option<Vec<ColValue>>, StorageError>;
}

struct Ran<'r> {
    run: &'r Run,
    order: &'r Ordered,
}

impl Overlaid for Ran<'_> {
    fn row(&self, index: usize) -> Option<Laid<'_>> {
        let (id, creation_time, data) = self.run.staged(index)?;
        Some((Cow::Borrowed(id), creation_time, Cow::Borrowed(data)))
    }

    fn columns(&self, _: &Key, index: usize) -> Result<Option<Vec<ColValue>>, StorageError> {
        (self.run.staged(index))
            .map(|(id, creation_time, data)| self.order.key(id, creation_time, data))
            .transpose()
    }
}

/// docs/spec/runtime/dispatch.yaml, Systems
struct Records<'r>(&'r dyn Staged);

impl Overlaid for Records<'_> {
    fn row(&self, index: usize) -> Option<Laid<'_>> {
        let row = self.0.row(index)?;
        Some((
            Cow::Owned(row.id),
            row.creation_time,
            Cow::Owned(row.fields),
        ))
    }

    fn columns(&self, key: &Key, _: usize) -> Result<Option<Vec<ColValue>>, StorageError> {
        Ok(key
            .iter()
            .map(|column| ColValue::decode_key(column))
            .collect())
    }
}

struct Buffered<'r> {
    over: &'r dyn Overlaid,
    rows: btree_map::Range<'r, Key, usize>,
    descending: bool,
    next: Option<(&'r Key, usize)>,
}

impl<'r> Buffered<'r> {
    fn new(
        over: &'r dyn Overlaid,
        keys: &'r BTreeMap<Key, usize>,
        edges: (Edge<Key>, Edge<Key>),
        direction: Order,
    ) -> Self {
        Self {
            over,
            rows: keys.range(edges),
            descending: direction == Order::Desc,
            next: None,
        }
    }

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
    System(usize),
}

struct Walk<'p> {
    plan: &'p Plan,
    staging: Option<Buffered<'p>>,
    staged: Vec<(&'p Key, usize)>,
    end: Option<Key>,
    tally: &'p mut Tally,
    account: Account,
    probe: Key,
    filters: Filters<'p>,
    answer: PlanAnswer,
    rows: Objects,
    emitted: usize,
    scanned: usize,
    at: Place,
    places: Vec<Place>,
    keys: Vec<Vec<ColValue>>,
    stopped: bool,
    after: Option<Vec<ColValue>>,
    after_at: Option<usize>,
    last: Option<Place>,
    measure: crate::walk::Measure<'p>,
    unresolved: Unresolved<'p>,
}

impl<'p> Walk<'p> {
    fn new(
        plan: &'p Plan,
        staging: Option<Buffered<'p>>,
        measure: crate::walk::Measure<'p>,
        (tally, account): (&'p mut Tally, Account),
    ) -> Self {
        Self {
            plan,
            staging,
            staged: Vec::new(),
            end: plan.end.as_deref().map(encode_columns),
            tally,
            account,
            probe: Key::new(),
            filters: Filters::new(&plan.filters, &plan.declared),
            answer: PlanAnswer::default(),
            rows: Objects::default(),
            emitted: 0,
            scanned: 0,
            at: Place::Staged(0),
            places: Vec::new(),
            keys: Vec::new(),
            stopped: false,
            after: plan.after.clone(),
            after_at: None,
            last: None,
            measure,
            unresolved: Unresolved::None,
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
        let size = crate::DocumentSize::sized(size, 0) + plan.hosted;
        self.answer.read += 1;
        self.scanned += size;
        self.last = Some(self.at);
        if plan.page.is_some() {
            self.places.push(self.at);
        }
        self.tally.read(self.account, 1, size)?;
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
        let over = staging.over;
        let Some((key, index)) = staging.next.take() else {
            return Ok(Next::Go);
        };
        let Some((id, creation_time, fields)) = over.row(index) else {
            return Ok(Next::Go);
        };
        let ids = self.measure.object(&fields);
        let tables = self.measure.unknown(&ids);
        if !tables.is_empty() {
            self.unresolved = Unresolved::Staged(tables);
            if let Some(staging) = &mut self.staging {
                staging.next = Some((key, index));
            }
            return Ok(Next::Stop);
        }
        let read = self.answer.read;
        self.at = Place::Staged(self.staged.len());
        let next = self.visit(
            Some(key),
            &id,
            creation_time,
            fields.size() - self.measure.excess(&ids),
            Some(&fields),
            |walk| walk.rows.staged(&id, creation_time, &fields),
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

    /// docs/spec/runtime/dispatch.yaml, Systems
    fn record(
        &mut self,
        columns: Vec<ColValue>,
        key: &Key,
        row: &OverlayRow,
    ) -> Result<Next, StorageError> {
        if let Next::Stop = self.staged_before(Some(key))? {
            return Ok(Next::Stop);
        }
        let read = self.answer.read;
        self.at = Place::System(self.keys.len());
        let next = self.visit(
            Some(key),
            &row.id,
            row.creation_time,
            row.fields.size(),
            Some(&row.fields),
            |walk| walk.rows.staged(&row.id, row.creation_time, &row.fields),
        )?;
        if self.answer.read > read {
            self.after = Some(columns.clone());
        }
        self.keys.push(columns);
        Ok(next)
    }
}

impl Txn<'_> {
    pub(super) fn plan_read(
        &self,
        plan: &Plan,
        tally: &mut Tally,
        account: Account,
    ) -> Result<PlanAnswer, StorageError> {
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
        let ran = run.and_then(|(at, run)| {
            let order = run.order(at)?;
            Some(Ran { run, order })
        });
        let staging = ran.as_ref().and_then(|ran| {
            let edges = span(bounds, plan.after.as_deref(), plan.order)?;
            Some(Buffered::new(ran, &ran.order.rows, edges, plan.order))
        });
        let measure = crate::walk::Measure::new(runtime.walk.as_deref());
        let mut walk = Walk::new(plan, staging, measure, (tally, account));
        let mut chunk = plan.take.clamp(1, DEFAULT_READ_PAGE);
        let mut kept: Vec<Found> = Vec::new();
        let read: Vec<&str> = reads.read.iter().map(String::as_str).collect();
        loop {
            scan.after.clone_from(&walk.after);
            let place = kept.len();
            let reading = Scanner {
                runtime: &runtime,
                run: ran.as_ref().map(|ran| ran.run),
            };
            let (found, done) =
                self.plan_chunk(&reading, &mut walk, (&scan, &read), chunk, place)?;
            let bodies = found.read;
            #[cfg(feature = "counters")]
            crate::FETCHED.fetch_add(bodies as u64, std::sync::atomic::Ordering::Relaxed);
            let more = found.hits.len() > bodies;
            if let Some(at) = walk.after_at.take() {
                walk.after = Some(found.columns(&found.hits[at])?);
            }
            kept.push(found);
            let resumed = match kept.last() {
                Some(found) => self.resume(&reading, &mut walk, found, place, &read)?,
                None => None,
            };
            match resumed {
                Some(true) => break,
                Some(false) => continue,
                None => {}
            }
            if done {
                break;
            }
            if !more {
                while walk.ahead().is_some() {
                    if let Next::Stop = walk.staged()?
                        && matches!(self.learned(&mut walk)?, Unresolved::None)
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
        // docs/spec/runtime/dispatch.yaml, Metered
        walk.tally.read(walk.account, 0, 0)?;
        Self::plan_answer(walk, &kept)
    }

    /// docs/spec/runtime/dispatch.yaml, Systems
    pub(super) fn system_read(
        &self,
        system: System,
        plan: &Plan,
        staged: &dyn Staged,
    ) -> Result<PlanAnswer, StorageError> {
        let bounds = plan.bounds.as_deref().unwrap_or(&[]);
        let created = plan.index.as_deref() != Some("by_id");
        let records = Records(staged);
        let measure = crate::walk::Measure::new(None);
        // docs/spec/runtime/dispatch.yaml, Metered
        let apart = &mut Tally::new([u64::MAX; COUNT]);
        let charged = (apart, Account::Handler);
        let Some(edges) = span(bounds, plan.after.as_deref(), plan.order) else {
            return Self::plan_answer(Walk::new(plan, None, measure, charged), &[]);
        };
        let staging = staged
            .placed()
            .map(|placed| Buffered::new(&records, placed.keys(created), edges.clone(), plan.order));
        let mut walk = Walk::new(plan, staging, measure, charged);
        let (low, high) = &edges;
        let short_of_the_end = match plan.order {
            Order::Asc => (Edge::Unbounded, high.as_ref()),
            Order::Desc => (low.as_ref(), Edge::Unbounded),
        };
        let mut from = Position::seek(bounds, plan.after.as_deref(), plan.order, created);
        let mut chunk = plan.take.clamp(1, DEFAULT_READ_PAGE);
        'walk: while let Some(at) = from.take() {
            let page = KeyWalk {
                created,
                order: plan.order,
                time: at.time,
                id: at.id.as_deref(),
                inclusive: at.inclusive,
                limit: chunk,
            };
            let records = self.system_records(system, &page, staged)?;
            from = (records.last())
                .filter(|_| records.len() == chunk)
                .map(|last| Position {
                    time: last.time,
                    id: Some(last.id.clone()),
                    inclusive: false,
                });
            chunk = (chunk * 2).min(READ_CAP);
            for Record { id, row, .. } in records {
                let Some(row) = row else {
                    continue;
                };
                let columns = columns(created, row.creation_time, &id);
                let key = encode_columns(&columns);
                if !short_of_the_end.contains(&&key) {
                    break 'walk;
                }
                if edges.contains(&key)
                    && let Next::Stop = walk.record(columns, &key, &row)?
                {
                    break 'walk;
                }
            }
        }
        while !walk.stopped && walk.ahead().is_some() {
            walk.staged()?;
        }
        Self::plan_answer(walk, &[])
    }

    /// docs/spec/runtime/limits/documents.yaml, Measured
    fn resume(
        &self,
        reading: &Scanner<'_>,
        walk: &mut Walk<'_>,
        found: &Found,
        place: usize,
        read: &[&str],
    ) -> Result<Option<bool>, StorageError> {
        loop {
            match self.learned(walk)? {
                Unresolved::None => return Ok(None),
                Unresolved::Staged(_) => return Ok(Some(false)),
                Unresolved::Stored { index, body, .. } => {
                    let step =
                        Self::plan_stored(reading, walk, found, (place, index, true), &body, read)?;
                    if let Some(at) = walk.after_at.take() {
                        walk.after = Some(found.columns(&found.hits[at])?);
                    }
                    match step {
                        Step::Go => return Ok(Some(false)),
                        Step::Stop => return Ok(Some(true)),
                        Step::Unmet(tables) => {
                            walk.unresolved = Unresolved::Stored {
                                tables,
                                index,
                                body,
                            };
                        }
                    }
                }
            }
        }
    }

    /// docs/spec/runtime/limits/documents.yaml, Measured
    fn learned<'p>(&self, walk: &mut Walk<'p>) -> Result<Unresolved<'p>, StorageError> {
        let unresolved = std::mem::take(&mut walk.unresolved);
        for table in unresolved.tables() {
            walk.measure.learn(table, self.hosted_length(table)?);
        }
        Ok(unresolved)
    }

    fn plan_chunk(
        &self,
        reading: &Scanner<'_>,
        walk: &mut Walk<'_>,
        (scan, read): (&crate::keyspace::documents::Scan, &[&str]),
        chunk: usize,
        place: usize,
    ) -> Result<(Found, bool), StorageError> {
        let mut done = false;
        let found = doc_scan_run(
            self,
            reading.runtime,
            scan.clone(),
            chunk + 1,
            chunk,
            &mut |found, index, stored| {
                Ok(
                    match Self::plan_stored(
                        reading,
                        walk,
                        found,
                        (place, index, false),
                        stored,
                        read,
                    )? {
                        Step::Go => true,
                        Step::Stop => {
                            done = true;
                            false
                        }
                        Step::Unmet(tables) => {
                            #[cfg(feature = "counters")]
                            crate::PENDED.fetch_add(
                                stored.len() as u64,
                                std::sync::atomic::Ordering::Relaxed,
                            );
                            walk.unresolved = Unresolved::Stored {
                                tables,
                                index,
                                body: stored.to_vec(),
                            };
                            false
                        }
                    },
                )
            },
        )?;
        Ok((found, done))
    }

    /// docs/spec/runtime/limits/documents.yaml, Measured
    fn plan_stored<'p>(
        reading: &Scanner<'_>,
        walk: &mut Walk<'p>,
        found: &Found,
        (place, index, keyed): (usize, usize, bool),
        stored: &[u8],
        read: &[&str],
    ) -> Result<Step<'p>, StorageError> {
        let hit = &found.hits[index];
        let mut probe = std::mem::take(&mut walk.probe);
        let key = if walk.compares() {
            if !keyed {
                found.write_keys(hit, &mut probe)?;
            }
            Some(probe.as_slice())
        } else {
            None
        };
        let step = match walk.staged_before(key)? {
            Next::Stop => match std::mem::take(&mut walk.unresolved) {
                Unresolved::Staged(tables) => Step::Unmet(tables),
                Unresolved::None | Unresolved::Stored { .. } => Step::Stop,
            },
            Next::Go => {
                let id = found.id(hit);
                let picked = if !walk.plan.filters.is_empty() && !reading.shadowed(id) {
                    Some(reading.runtime.layout.data.pick(stored, read)?)
                } else {
                    None
                };
                let body = match &picked {
                    Some((fields, size)) => Body::Picked(fields, *size),
                    None => Body::Stored,
                };
                Self::plan_row(reading, walk, (found, key), (place, index), stored, body)?
            }
        };
        walk.probe = probe;
        Ok(step)
    }

    fn plan_row<'p>(
        reading: &Scanner<'_>,
        walk: &mut Walk<'p>,
        (found, key): (&Found, Option<&[Vec<u8>]>),
        (place, index): (usize, usize),
        stored: &[u8],
        body: Body<'_>,
    ) -> Result<Step<'p>, StorageError> {
        let Scanner { runtime, .. } = *reading;
        let data = &runtime.layout.data;
        let hit = &found.hits[index];
        let id = found.id(hit);
        if reading.shadowed(id) {
            walk.after_at = Some(index);
            return Ok(Step::Go);
        }
        let ids = data.references(stored, &walk.measure)?;
        let tables = walk.measure.unknown(&ids);
        if !tables.is_empty() {
            return Ok(Step::Unmet(tables));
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
        if !handed {
            walk.rows.truncate(mark);
        }
        written?;
        if walk.answer.read > read {
            walk.after_at = Some(index);
        }
        Ok(match next {
            Next::Stop => Step::Stop,
            Next::Go => Step::Go,
        })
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
            keys,
            stopped,
            after,
            last,
            ..
        } = walk;
        let staged_columns = |key: &Key, index: usize| {
            (staging.as_ref()).map_or(Ok(None), |staging| staging.over.columns(key, index))
        };
        let key = |place: Place| -> Result<Option<Vec<ColValue>>, StorageError> {
            match place {
                Place::Staged(at) => staged
                    .get(at)
                    .map_or(Ok(None), |&(key, index)| staged_columns(key, index)),
                Place::Store(chunk, at) => kept
                    .get(chunk)
                    .and_then(|found| Some((found, found.hits.get(at)?)))
                    .map(|(found, hit)| found.columns(hit))
                    .transpose(),
                Place::System(at) => Ok(keys.get(at).cloned()),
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
            (_, Some(&(key, index))) => staged_columns(key, index)?,
            (after, None) => after,
        };
        answer.disclosed = filters.disclosed();
        answer.rows = rows;
        Ok(answer)
    }
}
