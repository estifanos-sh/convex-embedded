//! The device's query executor: one call walks a plan's index range, lays a mutation's staged rows
//! over the store's, counts each row as the index yields it (`maximumRowsRead`, `maximumBytesRead`
//! and the transaction's read limits, before any filter, as convex-backend's `index_range.rs`
//! `start_next` counts), evaluates Convex's filter expression on it, and hands on only the rows
//! every filter passes. A rejected row never leaves the store.

use std::cmp::Ordering;

use rustc_hash::FxHashSet;

use super::documents::{doc_scan, doc_scan_run, page_merge_fields, TableRuntime};
use super::{ColValue, StorageError, Txn, DEFAULT_READ_PAGE, READ_CAP};
use crate::data::{Data, Fields, Records};
use crate::keyspace::documents::{Doc, Hit};
use crate::query::Filters;
use crate::types::{Order, Page, Plan, PlanAnswer};

/// The collaborative fields a read renders, and those of them its rows leave out: the run's, and
/// each a filter reads that the run has not built, which the filter reads as the row stands and
/// the row handed on builds on first read.
fn rendering(
    table: &crate::types::TableDef,
    plan: &Plan,
) -> (Vec<crate::types::MergeFieldDef>, crate::paths::Paths) {
    let built = page_merge_fields(table, plan.merge.as_deref());
    let mut paths = Vec::new();
    for filter in &plan.filters {
        filter.fields(&mut paths);
    }
    let roots: FxHashSet<&str> = paths.iter().map(|path| path.root()).collect();
    let unbuilt: Vec<_> = (table.merge_fields.iter())
        .filter(|field| roots.contains(field.field.split('.').next().unwrap_or(&field.field)))
        .filter(|field| !built.iter().any(|held| held.field == field.field))
        .cloned()
        .collect();
    let paths = crate::paths::Paths::new(unbuilt.iter().map(|field| field.field.as_str()));
    let mut rendered = built;
    rendered.extend(unbuilt);
    (rendered, paths)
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

/// Sets `slot` to `key`, reusing what it holds.
fn set(slot: &mut Option<Vec<ColValue>>, key: &[ColValue]) {
    match slot {
        Some(held) => key.clone_into(held),
        None => *slot = Some(key.to_vec()),
    }
}

/// The most text the rows `hits` holds can write to a page: each row's id and its stored bytes.
fn text(hits: &[(Hit, Option<Doc>)]) -> usize {
    hits.iter()
        .map(|(hit, doc)| hit.id().len() + doc.as_ref().map_or(0, |doc| doc.data.len()))
        .sum()
}

#[cold]
#[inline(never)]
fn unread() -> StorageError {
    StorageError::Invariant("a plan read a row without its document".to_owned())
}

enum Next {
    Go,
    Stop,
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
    keys: Vec<Vec<ColValue>>,
    stopped: bool,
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
            keys: Vec::new(),
            stopped: false,
        }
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
        key: &[ColValue],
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
            .is_some_and(|end| compare_keys(key, end, plan.order).is_gt())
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
        set(&mut self.answer.last, key);
        if plan.page.is_some() {
            self.keys.push(key.to_vec());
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

    /// Hands on the store's row `hit` names, stored as `bytes`.
    fn hand(&mut self, data: &Data, hit: &Hit, bytes: &[u8]) -> Result<(), StorageError> {
        data.row(&mut self.rows, hit.id(), hit.creation_time, bytes)?;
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
        let next = self.visit(
            &row.key,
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

    /// Visits every staged row before `key` in walk order.
    fn staged_before(&mut self, key: &[ColValue]) -> Result<Next, StorageError> {
        while let Some(row) = self.plan.staged.get(self.answer.staged) {
            if compare_keys(&row.key, key, self.plan.order).is_ge() {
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
        let (rendered, unbuilt) = rendering(&runtime.def, plan);
        let shadowed: FxHashSet<&str> = plan.shadowed.iter().map(String::as_str).collect();
        let mut walk = Walk::new(plan);
        let mut after = plan.after.clone();
        let mut chunk = plan
            .take
            .saturating_add(shadowed.len())
            .clamp(1, DEFAULT_READ_PAGE);
        let replicated = runtime.def.placement == crate::types::TablePlacement::Replicated;
        let mut ids: Vec<String> = Vec::new();
        'store: loop {
            scan.after.clone_from(&after);
            let hits = doc_scan_run(
                self,
                &runtime,
                scan.clone(),
                filter.as_deref(),
                chunk + 1,
                chunk,
            )?;
            let bodies = hits
                .iter()
                .take(chunk)
                .take_while(|(_, doc)| doc.is_some())
                .count();
            // A walk with no filter and nothing to render hands each row on as it is stored, so it
            // builds none: it reads each row's size off its bytes.
            let built = !rendered.is_empty() || !plan.filters.is_empty();
            let docs = if built {
                self.plan_rows(&runtime, &rendered, &shadowed, &hits[..bodies])?
            } else {
                Vec::new()
            };
            walk.rows.reserve(text(&hits[..bodies]));
            let mut decoded = docs.into_iter().map(|(_, fields)| fields);
            for (hit, doc) in &hits[..bodies] {
                if let Next::Stop = walk.staged_before(&hit.columns)? {
                    break 'store;
                }
                if shadowed.contains(hit.id()) {
                    set(&mut after, &hit.columns);
                    continue;
                }
                let doc = doc.as_ref().ok_or_else(unread)?;
                let (fields, size) = if built {
                    let fields = decoded.next().ok_or_else(unread)?;
                    let size = fields.size();
                    (Some(fields), size)
                } else {
                    (None, runtime.layout.data.measure(&doc.data)?)
                };
                let read = walk.answer.read;
                let mut written = Ok(());
                let next = walk.visit(
                    &hit.columns,
                    hit.id(),
                    hit.creation_time,
                    size,
                    fields.as_ref(),
                    |walk| {
                        written = match &fields {
                            Some(fields) if !rendered.is_empty() => walk.hand(
                                &runtime.layout.data,
                                hit,
                                &runtime.layout.data.encode_without(fields, &unbuilt),
                            ),
                            _ => walk.hand(&runtime.layout.data, hit, &doc.data),
                        };
                        if replicated {
                            ids.push(hit.id().to_owned());
                        }
                    },
                )?;
                written?;
                if walk.answer.read > read {
                    set(&mut after, &hit.columns);
                }
                if let Next::Stop = next {
                    break 'store;
                }
            }
            if hits.len() <= bodies {
                while walk.answer.staged < plan.staged.len() {
                    if let Next::Stop = walk.staged()? {
                        break 'store;
                    }
                }
                break;
            }
            chunk = (chunk * 2).min(READ_CAP);
        }
        self.plan_answer(&runtime, walk, after, &ids)
    }

    /// The fields of the rows `hits` holds that no staged row shadows, with the collaborative
    /// fields `rendered` names built.
    fn plan_rows(
        &self,
        runtime: &TableRuntime,
        rendered: &[crate::types::MergeFieldDef],
        shadowed: &FxHashSet<&str>,
        hits: &[(Hit, Option<Doc>)],
    ) -> Result<Vec<(String, Fields)>, StorageError> {
        let mut docs = Vec::with_capacity(hits.len());
        for (hit, doc) in hits {
            if shadowed.contains(hit.id()) {
                continue;
            }
            let Some(doc) = doc else { continue };
            docs.push((hit.id().to_owned(), runtime.layout.data.decode(&doc.data)?));
        }
        self.materialize_merge_rows_fields(
            &runtime.def,
            rendered,
            &mut docs,
            super::dirty::Reader::Caller,
        )?;
        Ok(docs)
    }

    fn plan_answer(
        &self,
        runtime: &TableRuntime,
        walk: Walk<'_>,
        after: Option<Vec<ColValue>>,
        ids: &[String],
    ) -> Result<PlanAnswer, StorageError> {
        let Walk {
            plan,
            filters,
            mut answer,
            rows,
            scanned,
            keys,
            stopped,
            ..
        } = walk;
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
            if keys.len() > 2 {
                answer.middle = keys.get(keys.len() / 2).cloned();
            }
        }
        answer.after = after;
        answer.disclosed = filters.disclosed();
        let held: Vec<&str> = ids.iter().map(String::as_str).collect();
        answer.page = Page {
            shape: self.store().shape_id(&runtime.layout.data),
            rows: rows.finish(),
            next: None,
            versions: self.page_versions(&runtime.def.name, &held)?,
        };
        Ok(answer)
    }
}
