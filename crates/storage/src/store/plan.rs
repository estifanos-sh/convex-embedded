//! The device's query executor: one call walks a plan's index range, lays a mutation's staged rows
//! over the store's, counts each row as the index yields it (`maximumRowsRead`, `maximumBytesRead`
//! and the transaction's read limits, before any filter, as convex-backend's `index_range.rs`
//! `start_next` counts), evaluates Convex's filter expression on it, and hands on only the rows
//! every filter passes. A rejected row never leaves the store.

use std::cmp::Ordering;

use rustc_hash::FxHashSet;

use super::documents::{doc_scan, doc_scan_run, reading, TableRuntime};
use super::{Arc, ColValue, StorageError, Txn, DEFAULT_READ_PAGE, READ_CAP};
use crate::data::{Data, Fields, Records};
use crate::keyspace::documents::Found;
use crate::query::Filters;
use crate::types::{Order, Page, Plan, PlanAnswer};

/// The collaborative fields a read renders: those its filters read, as a filter reads them,
/// waiting on one the device has not caught up on; besides them, those the run builds, for the
/// run's `reader`; and of the first, in ascending order, those the run does not build, which its
/// rows leave out for the handler's first read to build.
struct Rendering {
    /// The top-level fields the read's filters read, in ascending order.
    read: Vec<String>,
    filtered: Vec<crate::types::MergeFieldDef>,
    built: Vec<crate::types::MergeFieldDef>,
    reader: super::dirty::Reader,
    unbuilt: Vec<Arc<str>>,
}

impl Rendering {
    fn new(table: &crate::types::TableDef, plan: &Plan) -> Self {
        let (built, reader) = reading(table, plan.merge.as_deref());
        let mut paths = Vec::new();
        for filter in &plan.filters {
            filter.fields(&mut paths);
        }
        let mut read: Vec<String> = paths.iter().map(|path| path.root().to_owned()).collect();
        read.sort_unstable();
        read.dedup();
        let reads = |field: &crate::types::MergeFieldDef| {
            let root = field.field.split('.').next().unwrap_or(&field.field);
            read.binary_search_by(|held| held.as_str().cmp(root))
                .is_ok()
        };
        let filtered: Vec<_> = table
            .merge_fields
            .iter()
            .filter(|field| reads(field))
            .cloned()
            .collect();
        let mut unbuilt: Vec<Arc<str>> = (filtered.iter())
            .filter(|field| !built.iter().any(|held| held.field == field.field))
            .map(|field| Arc::from(field.field.as_str()))
            .collect();
        unbuilt.sort_unstable();
        let built = built.into_iter().filter(|field| !reads(field)).collect();
        Self {
            read,
            filtered,
            built,
            reader,
            unbuilt,
        }
    }

    const fn is_empty(&self) -> bool {
        self.filtered.is_empty() && self.built.is_empty()
    }
}

/// What the walk holds of a store row beside its bytes.
#[derive(Clone, Copy)]
enum Body<'b> {
    /// Nothing: no filter reads the row and the read renders none of its fields.
    Stored,
    /// The fields its filters read, and its size.
    Picked(&'b Fields, usize),
    /// Its rendered collaborative fields it hands on, the size of those it leaves out, and the
    /// fields its filters read.
    Rendered {
        set: &'b [(String, value::Value)],
        aside: usize,
        filtered: Option<&'b Fields>,
    },
}

/// Two keys in the walk's order, compared column by column as the index orders them.
fn compare_keys(left: &[ColValue], right: &[ColValue], order: Order) -> Ordering {
    let ascending = left
        .iter()
        .zip(right)
        .map(|(left, right)| left.encode_key().cmp(&right.encode_key()))
        .find(|order| order.is_ne())
        .unwrap_or(Ordering::Equal);
    match order {
        Order::Asc => ascending,
        Order::Desc => ascending.reverse(),
    }
}

enum Next {
    Go,
    Stop,
}

/// What a plan read reads each chunk of rows with.
#[derive(Clone, Copy)]
struct Reading<'r> {
    runtime: &'r TableRuntime,
    rendering: &'r Rendering,
    shadowed: &'r FxHashSet<&'r str>,
    replicated: bool,
}

/// Where a row the walk reads stands: a staged row by its index, or a store row by its chunk and
/// its place in it, which a page splitting at its middle row reads the key of once the walk ends.
#[derive(Clone, Copy)]
enum Place {
    Staged(usize),
    Store(usize, usize),
}

/// The walk's running tally.
struct Walk<'p> {
    plan: &'p Plan,
    filters: Filters<'p>,
    answer: PlanAnswer,
    rows: Records,
    emitted: usize,
    /// The bytes the page's limits count: each row as the device holds it.
    scanned: usize,
    /// The place of the row being visited, and of every row the walk read.
    at: Place,
    places: Vec<Place>,
    stopped: bool,
    /// Where the store's walk stands, which the next chunk and execution resume past, and the hit
    /// of the chunk being walked that moved it, whose key it takes when the chunk ends.
    after: Option<Vec<ColValue>>,
    after_at: Option<usize>,
    /// The row the walk read last.
    last: Option<Place>,
    /// The store rows handed on, whose versions a replicated table's page carries.
    ids: Vec<(usize, usize)>,
}

impl<'p> Walk<'p> {
    fn new(plan: &'p Plan) -> Self {
        Self {
            plan,
            filters: Filters::new(&plan.filters, &plan.declared),
            answer: PlanAnswer::default(),
            rows: Records::default(),
            emitted: 0,
            scanned: 0,
            at: Place::Staged(0),
            places: Vec::new(),
            stopped: false,
            after: plan.after.clone(),
            after_at: None,
            last: None,
            ids: Vec::new(),
        }
    }

    /// Whether a row's key decides anything: the walk compares it with its end, or with the
    /// staged rows still ahead. A key nothing compares is never built.
    fn compares(&self) -> bool {
        self.plan.end.is_some() || self.answer.staged < self.plan.staged.len()
    }

    /// Whether the page's limits stop it before another row.
    fn spent(&self) -> bool {
        let Some(limits) = self.plan.page else {
            return false;
        };
        !limits.pinned
            && self.answer.read > 0
            && (limits.rows.is_some_and(|rows| self.answer.read >= rows)
                || limits.bytes.is_some_and(|bytes| self.scanned >= bytes))
    }

    /// Visits one row in walk order; `Stop` once the walk ends before or at it.
    /// `size` is the row's fields' size; `fields` the row built, which a walk with no filter
    /// leaves unbuilt.
    fn visit(
        &mut self,
        key: Option<&[ColValue]>,
        id: &str,
        creation_time: f64,
        size: usize,
        fields: Option<&Fields>,
        hand: impl FnOnce(&mut Self),
    ) -> Result<Next, StorageError> {
        let plan = self.plan;
        if plan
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
        if let Some(fields) = fields {
            if !self
                .filters
                .passes(id, creation_time, fields)
                .map_err(|refused| StorageError::Convex(refused.0))?
            {
                return Ok(Next::Go);
            }
        }
        hand(self);
        self.emitted += 1;
        if self.emitted >= plan.take {
            self.stopped = true;
            return Ok(Next::Stop);
        }
        Ok(Next::Go)
    }

    /// Hands on the store's row `id`, created at `creation_time` and stored as `bytes`.
    fn hand(
        &mut self,
        data: &Data,
        id: &str,
        creation_time: f64,
        bytes: &[u8],
    ) -> Result<(), StorageError> {
        data.row(&mut self.rows, id, creation_time, bytes)?;
        self.answer.order.push(0);
        Ok(())
    }

    /// Visits the next staged row.
    fn staged(&mut self) -> Result<Next, StorageError> {
        let plan = self.plan;
        let at = self.answer.staged;
        let Some(row) = plan.staged.get(at) else {
            return Ok(Next::Go);
        };
        let read = self.answer.read;
        self.at = Place::Staged(at);
        let next = self.visit(
            Some(&row.key),
            &row.id,
            row.creation_time,
            row.fields.size(),
            Some(&row.fields),
            |walk| {
                walk.answer
                    .order
                    .push(u32::try_from(at + 1).unwrap_or(u32::MAX));
            },
        )?;
        if self.answer.read > read {
            self.answer.staged = at + 1;
        }
        Ok(next)
    }

    /// Visits every staged row before `key` in walk order; `key` is the row's whenever a staged
    /// row is ahead.
    fn staged_before(&mut self, key: Option<&[ColValue]>) -> Result<Next, StorageError> {
        while let Some(row) = self.plan.staged.get(self.answer.staged) {
            if key.is_none_or(|key| compare_keys(&row.key, key, self.plan.order).is_ge()) {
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
    /// Executes `plan` from one snapshot.
    pub(super) fn plan_read(&self, plan: &Plan) -> Result<PlanAnswer, StorageError> {
        let runtime = self.store().runtime(&plan.table)?;
        let bounds = plan.bounds.as_deref().unwrap_or(&[]);
        let (mut scan, filter) = doc_scan(
            &runtime,
            plan.index.as_deref(),
            bounds,
            plan.order == Order::Desc,
        )?;
        scan.budget = self.driver.step_bytes();
        let rendering = Rendering::new(&runtime.def, plan);
        let shadowed: FxHashSet<&str> = plan.shadowed.iter().map(String::as_str).collect();
        let reading = Reading {
            runtime: &runtime,
            rendering: &rendering,
            shadowed: &shadowed,
            replicated: runtime.def.placement == crate::types::TablePlacement::Replicated,
        };
        let mut walk = Walk::new(plan);
        let mut chunk = plan
            .take
            .saturating_add(shadowed.len())
            .clamp(1, DEFAULT_READ_PAGE);
        // What each chunk found, without its bodies, kept for the keys the answer names.
        let mut kept: Vec<Found> = Vec::new();
        loop {
            scan.after.clone_from(&walk.after);
            let (found, done) = self.plan_chunk(
                &reading,
                &mut walk,
                &scan,
                filter.as_deref(),
                chunk,
                kept.len(),
            )?;
            let bodies = found.read;
            let more = found.hits.len() > bodies;
            if let Some(at) = walk.after_at.take() {
                walk.after = Some(found.columns(&found.hits[at])?);
            }
            kept.push(found);
            if done {
                break;
            }
            if !more {
                while walk.answer.staged < plan.staged.len() {
                    if let Next::Stop = walk.staged()? {
                        break;
                    }
                }
                break;
            }
            // A chunk whose bodies the store step's bytes cut short read index entries it never
            // used: the next reads as many as the step held. One every filter thinned reads
            // twice as many.
            chunk = if bodies < chunk {
                bodies.max(1)
            } else {
                (chunk * 2).min(READ_CAP)
            };
        }
        self.plan_answer(&runtime, walk, &kept)
    }

    /// Reads the chunk `place` of the read, `chunk` rows past where the walk stands, walking each
    /// row as its body is read; what it found, and whether the walk ended in it. A row whose
    /// collaborative fields the read renders is walked once the chunk's rows are rendered.
    fn plan_chunk(
        &self,
        reading: &Reading<'_>,
        walk: &mut Walk<'_>,
        scan: &crate::keyspace::documents::Scan,
        filter: Option<&[crate::types::Bound]>,
        chunk: usize,
        place: usize,
    ) -> Result<(Found, bool), StorageError> {
        let Reading {
            runtime,
            rendering,
            shadowed,
            ..
        } = *reading;
        let data = &runtime.layout.data;
        let filtered = !walk.plan.filters.is_empty();
        let read: Vec<&str> = rendering.read.iter().map(String::as_str).collect();
        let mut done = false;
        if rendering.is_empty() {
            // A walk hands each row on as it is stored, so it builds none but the fields its
            // filters read: it reads each row's size off its bytes.
            let found = doc_scan_run(
                self,
                runtime,
                scan.clone(),
                filter,
                chunk + 1,
                chunk,
                &mut |found, index, stored| {
                    let picked = if filtered && !shadowed.contains(found.id(&found.hits[index])) {
                        Some(data.pick(stored, &read)?)
                    } else {
                        None
                    };
                    let body = match &picked {
                        Some((fields, size)) => Body::Picked(fields, *size),
                        None => Body::Stored,
                    };
                    done = Self::plan_row(reading, walk, found, (place, index), stored, body)?;
                    Ok(!done)
                },
            )?;
            return Ok((found, done));
        }
        let mut stored = Vec::new();
        let found = doc_scan_run(
            self,
            runtime,
            scan.clone(),
            filter,
            chunk + 1,
            chunk,
            &mut |found, index, bytes| {
                if !shadowed.contains(found.id(&found.hits[index])) {
                    stored.push((index, bytes.to_vec()));
                }
                Ok(true)
            },
        )?;
        let mut stored = stored.into_iter().peekable();
        for index in 0..found.read {
            let Some((_, bytes)) = stored.next_if(|(at, _)| *at == index) else {
                if Self::plan_row(reading, walk, &found, (place, index), &[], Body::Stored)? {
                    return Ok((found, true));
                }
                continue;
            };
            let id = found.id(&found.hits[index]);
            let table = &runtime.def;
            let given =
                self.rendered(table, &rendering.filtered, id, super::dirty::Reader::Caller)?;
            let mut set = self.rendered(table, &rendering.built, id, rendering.reader)?;
            let mut aside = 0;
            for (name, value) in &given {
                if rendering
                    .unbuilt
                    .binary_search_by(|held| (**held).cmp(name))
                    .is_ok()
                {
                    aside += name.len() + 1 + value.size();
                } else {
                    set.push((name.clone(), value.clone()));
                }
            }
            let fields = if filtered {
                let (mut fields, _) = data.pick(&bytes, &read)?;
                Data::set(&mut fields, given);
                Some(fields)
            } else {
                None
            };
            let body = Body::Rendered {
                set: &set,
                aside,
                filtered: fields.as_ref(),
            };
            if Self::plan_row(reading, walk, &found, (place, index), &bytes, body)? {
                return Ok((found, true));
            }
        }
        Ok((found, false))
    }

    /// Walks the store row `found` holds at `index` of the chunk `place`, stored as `stored`,
    /// with what `body` holds of it. Whether the walk ended at it.
    fn plan_row(
        reading: &Reading<'_>,
        walk: &mut Walk<'_>,
        found: &Found,
        (place, index): (usize, usize),
        stored: &[u8],
        body: Body<'_>,
    ) -> Result<bool, StorageError> {
        let Reading {
            runtime,
            shadowed,
            replicated,
            ..
        } = *reading;
        let data = &runtime.layout.data;
        let hit = &found.hits[index];
        let id = found.id(hit);
        let key = walk.compares().then(|| found.columns(hit)).transpose()?;
        if let Next::Stop = walk.staged_before(key.as_deref())? {
            return Ok(true);
        }
        if shadowed.contains(id) {
            walk.after_at = Some(index);
            return Ok(false);
        }
        // A row no filter picked from is copied into the answer as it is measured, and cut from
        // it again when the walk does not hand it on: one walk of its bytes, not two. A filtered
        // row is measured as its filters' fields are picked from it, and copied only once it
        // passes.
        let mark = walk.rows.mark();
        let (size, copied, fields) = match body {
            Body::Picked(fields, size) => (size, false, Some(fields)),
            Body::Stored => (
                data.row(&mut walk.rows, id, hit.creation_time, stored)?,
                true,
                None,
            ),
            Body::Rendered {
                set,
                aside,
                filtered,
            } => (
                data.row_with(&mut walk.rows, id, hit.creation_time, stored, set)? + aside,
                true,
                filtered,
            ),
        };
        let read = walk.answer.read;
        let mut written = Ok(());
        let mut handed = false;
        walk.at = Place::Store(place, index);
        let next = walk.visit(
            key.as_deref(),
            id,
            hit.creation_time,
            size,
            fields,
            |walk| {
                handed = true;
                written = if copied {
                    walk.answer.order.push(0);
                    Ok(())
                } else {
                    walk.hand(data, id, hit.creation_time, stored)
                };
                if replicated {
                    walk.ids.push((place, index));
                }
            },
        )?;
        if !handed {
            walk.rows.truncate(mark);
        }
        written?;
        if walk.answer.read > read {
            walk.after_at = Some(index);
        }
        Ok(matches!(next, Next::Stop))
    }

    fn plan_answer(
        &self,
        runtime: &TableRuntime,
        walk: Walk<'_>,
        kept: &[Found],
    ) -> Result<PlanAnswer, StorageError> {
        let Walk {
            plan,
            filters,
            mut answer,
            rows,
            scanned,
            places,
            stopped,
            after,
            last,
            ids,
            ..
        } = walk;
        // The key of the row at `place`, which the walk read.
        let key = |place: Place| -> Result<Option<Vec<ColValue>>, StorageError> {
            match place {
                Place::Staged(at) => Ok(plan.staged.get(at).map(|row| row.key.clone())),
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
        answer.after = after;
        answer.disclosed = filters.disclosed();
        let held: Vec<&str> = ids
            .iter()
            .filter_map(|&(chunk, at)| {
                let found = kept.get(chunk)?;
                Some(found.id(found.hits.get(at)?))
            })
            .collect();
        answer.page = Page {
            shape: self.store().shape_id(&runtime.layout.data),
            rows: rows.finish(),
            next: None,
            versions: self.page_versions(&runtime.def.name, &held)?,
        };
        Ok(answer)
    }
}
