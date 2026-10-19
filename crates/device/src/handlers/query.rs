//! A handler's queries: Convex's serialized query (`device/context/query.ts`) planned over the
//! store's executor, the rows a mutation staged laid over the store's, iterated a row at a time
//! (`queryStreamNext`) or read a page at a time (`queryPage`).

use std::cmp::Ordering;
use std::collections::VecDeque;
use std::sync::Arc;

use storage::{Bound, Budget, ColValue, Order, PageLimits, Plan, SearchSpec, StagedRow, TableDef};
use value::{Limits, Object, Value};

use super::convert::{self, at, col, expression};
use super::cursor::{self, Answer, Cursor, Journal, Options, Position};
use super::meter::{End, Interval};
use super::session::{count, fault, given, invalid, system, text, typed, Session};
use super::state::{Search, Stream};
use super::tracker::Match;

/// The creation-order index every table has: a read that names no index walks it.
const CREATION_INDEX: &str = "by_creation_time";

fn order_of(value: Option<&str>) -> Order {
    if value == Some("desc") {
        Order::Desc
    } else {
        Order::Asc
    }
}

/// The columns of an order key: the index's fields, then the creation time and id that make every
/// index a total order.
fn order_fields(fields: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for field in fields
        .iter()
        .map(String::as_str)
        .chain(["_creationTime", "_id"])
    {
        if !out.iter().any(|held| held == field) {
            out.push(field.to_owned());
        }
    }
    out
}

fn key_of(document: &Object, fields: &[String]) -> Result<Vec<ColValue>, String> {
    fields
        .iter()
        .map(|field| col(at(document, field)))
        .collect()
}

fn compare_keys(a: &[ColValue], b: &[ColValue], order: Order) -> Ordering {
    for (left, right) in a.iter().zip(b) {
        let ordered = left.encode_key().cmp(&right.encode_key());
        if ordered != Ordering::Equal {
            return if order == Order::Desc {
                ordered.reverse()
            } else {
                ordered
            };
        }
    }
    Ordering::Equal
}

/// Whether `document` falls within every bound, each over the index field at its position.
fn matches_bounds(document: &Object, fields: &[String], bounds: &[Bound]) -> bool {
    bounds.iter().enumerate().all(|(index, bound)| {
        let Some(field) = fields.get(index) else {
            return false;
        };
        let Ok(held) = col(at(document, field)) else {
            return false;
        };
        let compare = |bound: &ColValue| held.encode_key().cmp(&bound.encode_key());
        match bound {
            Bound::Eq { value } => compare(value) == Ordering::Equal,
            Bound::Range {
                lower,
                lower_inclusive,
                upper,
                upper_inclusive,
            } => {
                let low = lower.as_ref().is_none_or(|lower| match compare(lower) {
                    Ordering::Less => false,
                    Ordering::Equal => *lower_inclusive,
                    Ordering::Greater => true,
                });
                let high = upper.as_ref().is_none_or(|upper| match compare(upper) {
                    Ordering::Greater => false,
                    Ordering::Equal => *upper_inclusive,
                    Ordering::Less => true,
                });
                low && high
            }
        }
    })
}

/// The store's bounds for an index: equalities on its leading fields, then at most one range.
fn bounds_of(fields: &[String], range: &[Value]) -> Result<Vec<Bound>, String> {
    let mut out = Vec::new();
    let mut at = 0;
    for field in fields {
        let Some(first) = range.get(at) else { break };
        let path = text(first, "fieldPath").unwrap_or("");
        if path != field {
            return Err(fault(
                "EMBEDDED_INVALID_ARGUMENT",
                &format!("index range field {path} does not match index field {field}"),
            ));
        }
        if text(first, "type") == Some("Eq") {
            out.push(Bound::Eq {
                value: col(first.get("value")).map_err(|message| invalid(&message))?,
            });
            at += 1;
            continue;
        }
        let (mut lower, mut upper) = (None, None);
        while let Some(current) = range.get(at) {
            if text(current, "fieldPath") != Some(field.as_str()) {
                break;
            }
            let held = col(current.get("value")).map_err(|message| invalid(&message))?;
            match text(current, "type") {
                Some(kind @ ("Gt" | "Gte")) => {
                    if lower.is_some() {
                        return Err(invalid(&format!("duplicate lower bound on {field}")));
                    }
                    lower = Some((held, kind == "Gte"));
                }
                Some(kind @ ("Lt" | "Lte")) => {
                    if upper.is_some() {
                        return Err(invalid(&format!("duplicate upper bound on {field}")));
                    }
                    upper = Some((held, kind == "Lte"));
                }
                _ => {
                    return Err(invalid(&format!(
                        "equality bound follows range bound on {field}"
                    )))
                }
            }
            at += 1;
        }
        out.push(Bound::Range {
            lower_inclusive: lower.as_ref().is_some_and(|(_, inclusive)| *inclusive),
            lower: lower.map(|(held, _)| held),
            upper_inclusive: upper.as_ref().is_some_and(|(_, inclusive)| *inclusive),
            upper: upper.map(|(held, _)| held),
        });
        break;
    }
    if let Some(unused) = range.get(at) {
        let path = text(unused, "fieldPath").unwrap_or("");
        return Err(invalid(&format!(
            "index range field {path} is not usable by this index"
        )));
    }
    Ok(out)
}

fn signature(stream: &Stream) -> String {
    let mut out = String::from("{\"table\":");
    convert::text_json(&stream.def.name, &mut out);
    if let Some(search) = &stream.search {
        out.push_str(",\"search\":");
        convert::text_json(&search.index, &mut out);
        out.push_str(",\"query\":");
        convert::text_json(&search.query, &mut out);
        out.push_str(",\"filters\":[");
        for (at, (field, held)) in search.filters.iter().enumerate() {
            if at > 0 {
                out.push(',');
            }
            out.push('[');
            convert::text_json(field, &mut out);
            out.push(',');
            if matches!(held, Value::CommitTs) {
                out.push_str("[\"commitTs\"]");
            } else {
                out.push('[');
                convert::json(held, &mut out);
                out.push(']');
            }
            out.push(']');
        }
        out.push_str("]}");
        return out;
    }
    out.push_str(",\"index\":");
    match &stream.index {
        None => out.push_str("null"),
        Some(index) => convert::text_json(index, &mut out),
    }
    out.push_str(",\"order\":");
    out.push_str(if stream.order == Order::Desc {
        "\"desc\""
    } else {
        "\"asc\""
    });
    out.push_str(",\"bounds\":[");
    for (at, bound) in stream.bounds.iter().enumerate() {
        if at > 0 {
            out.push(',');
        }
        let column = |held: &ColValue, out: &mut String| match held {
            ColValue::Undefined => out.push_str("[]"),
            ColValue::PendingCommitTs => out.push_str("[\"commitTs\"]"),
            held => {
                out.push('[');
                match cursor_value(held) {
                    Some(value) => convert::json(&value, out),
                    None => out.push_str("null"),
                }
                out.push(']');
            }
        };
        match bound {
            Bound::Eq { value } => {
                out.push_str("[\"eq\",");
                column(value, &mut out);
                out.push(']');
            }
            Bound::Range {
                lower,
                lower_inclusive,
                upper,
                upper_inclusive,
            } => {
                out.push_str("[\"range\",");
                column(lower.as_ref().unwrap_or(&ColValue::Undefined), &mut out);
                out.push_str(if lower.is_some() && *lower_inclusive {
                    ",true,"
                } else if lower.is_some() {
                    ",false,"
                } else {
                    ",null,"
                });
                column(upper.as_ref().unwrap_or(&ColValue::Undefined), &mut out);
                out.push_str(if upper.is_some() && *upper_inclusive {
                    ",true"
                } else if upper.is_some() {
                    ",false"
                } else {
                    ",null"
                });
                out.push(']');
            }
        }
    }
    out.push_str("]}");
    out
}

fn cursor_value(held: &ColValue) -> Option<Value> {
    Some(match held {
        ColValue::Undefined | ColValue::PendingCommitTs => return None,
        ColValue::Null => Value::Null,
        ColValue::Text(text) => Value::String(text.clone()),
        ColValue::Real(number) => Value::Float64(*number),
        ColValue::Integer(number) => Value::Int64(*number),
        ColValue::Bool(flag) => Value::Boolean(*flag),
    })
}

/// A watch's journal over the pins a run was handed.
struct Pinned<'a> {
    pins: &'a super::state::Pins,
    anchored: &'a mut Vec<String>,
}

impl Journal for Pinned<'_> {
    fn pinned(&self, key: &str) -> Option<String> {
        self.pins.ends.get(key).cloned()
    }

    fn anchor(&mut self, pin: &str) -> Option<String> {
        self.anchored.push(pin.to_owned());
        self.pins.starts.get(pin).cloned()
    }
}

impl Session<'_, '_> {
    /// The stream a serialized query describes.
    #[expect(
        clippy::too_many_lines,
        reason = "one arm for each source type Convex serializes"
    )]
    fn source(&self, query: &Value) -> Result<Stream, String> {
        let source = query
            .get("source")
            .ok_or_else(|| invalid("a query names its source"))?;
        let kind = text(source, "type").unwrap_or("");
        let named = match kind {
            "FullTableScan" => text(source, "tableName").unwrap_or("").to_owned(),
            "IndexRange" | "Search" => text(source, "indexName")
                .unwrap_or("")
                .split('.')
                .next()
                .unwrap_or("")
                .to_owned(),
            _ => return Err(invalid("a query's source has no known type")),
        };
        let system = system(&named);
        let def = if system {
            Arc::new(TableDef {
                name: named,
                placement: storage::TablePlacement::Replicated,
                columns: Vec::new(),
                merge_fields: Vec::new(),
                document: None,
                indexes: Vec::new(),
                search_indexes: Vec::new(),
            })
        } else {
            let def = self.def(&named)?;
            self.view(&def)?;
            def
        };
        let mut stream = Stream {
            def: Arc::clone(&def),
            system,
            index: None,
            index_fields: Vec::new(),
            bounds: Vec::new(),
            order: order_of(text(source, "order")),
            filters: Vec::new(),
            limit: None,
            search: None,
            after: None,
            last: None,
            buffer: VecDeque::new(),
            staged: None,
            shadowed: Vec::new(),
            hint: 1,
            emitted: 0,
            exhausted: false,
            tracked: false,
            rows: None,
        };
        match kind {
            "IndexRange" => {
                let index = text(source, "indexName")
                    .and_then(|name| name.split_once('.').map(|(_, index)| index))
                    .unwrap_or("");
                let range: &[Value] = source.get("range").and_then(Value::as_array).unwrap_or(&[]);
                if system {
                    stream.index = Some(index.to_owned());
                    stream.index_fields = vec![if index == "by_id" {
                        "_id".to_owned()
                    } else {
                        "_creationTime".to_owned()
                    }];
                } else {
                    let declared = def.indexes.iter().find(|held| held.name == index);
                    let Some(declared) = declared else {
                        return Err(fault(
                            "EMBEDDED_INVALID_ARGUMENT",
                            &format!("unknown index {index} on table {}", def.name),
                        ));
                    };
                    stream.index = (index != CREATION_INDEX).then(|| index.to_owned());
                    stream.index_fields.clone_from(&declared.fields);
                }
                stream.bounds = bounds_of(&stream.index_fields, range)?;
            }
            "Search" => {
                let index = text(source, "indexName")
                    .and_then(|name| name.split_once('.').map(|(_, index)| index))
                    .unwrap_or("");
                if !def.search_indexes.iter().any(|held| held.name == index) {
                    return Err(fault(
                        "EMBEDDED_INVALID_ARGUMENT",
                        &format!("unknown search index {index} on table {}", def.name),
                    ));
                }
                let mut search = Search {
                    index: index.to_owned(),
                    query: String::new(),
                    filters: Vec::new(),
                    taken: 0,
                };
                for filter in source
                    .get("filters")
                    .and_then(Value::as_array)
                    .unwrap_or(&[])
                {
                    let field = text(filter, "fieldPath").unwrap_or("").to_owned();
                    match text(filter, "type") {
                        Some("Search") => {
                            text(filter, "value")
                                .unwrap_or("")
                                .clone_into(&mut search.query);
                        }
                        _ => search
                            .filters
                            .push((field, filter.get("value").cloned().unwrap_or(Value::Null))),
                    }
                }
                if search.filters.len() > Limits::SEARCH_FILTERS {
                    return Err(invalid(&format!(
                        "a search query takes at most {} filter expressions",
                        Limits::SEARCH_FILTERS
                    )));
                }
                stream.order = Order::Desc;
                stream.search = Some(search);
            }
            _ => {
                stream.index_fields = Vec::new();
            }
        }
        for operator in query
            .get("operators")
            .and_then(Value::as_array)
            .unwrap_or(&[])
        {
            if let Some(filter) = operator.get("filter") {
                stream.filters.push(
                    expression(filter)
                        .map_err(|message| typed(storage::StorageError::Convex(message)))?,
                );
            } else if let Some(limit) = operator.get("limit") {
                let limit = count(Some(limit))
                    .ok_or_else(|| invalid("limit: n must be a non-negative integer"))?;
                stream.limit = Some(stream.limit.map_or(limit, |held| held.min(limit)));
            }
        }
        Ok(stream)
    }

    /// Records the reads a stream makes, as its watch matches commits against them.
    fn track(&mut self, stream: &Stream, windowed: bool) {
        if stream.system {
            self.state.tracker.table(&system_key(&stream.def.name));
            return;
        }
        let matching = Match {
            fields: stream.index_fields.clone(),
            bounds: stream.bounds.clone(),
        };
        let table = &stream.def.name;
        match (stream.bounds.first(), stream.index_fields.first()) {
            (Some(Bound::Eq { value }), Some(field)) => {
                self.state
                    .tracker
                    .scan(table, matching, field, value.clone());
            }
            _ if windowed => {}
            (Some(Bound::Range { .. }), _) => {
                self.state.tracker.range(
                    table,
                    stream.index.as_deref().unwrap_or(CREATION_INDEX),
                    order_fields(&stream.index_fields),
                    bound_interval(&stream.bounds),
                    matching,
                );
            }
            _ => self.state.tracker.table(table),
        }
    }

    pub(super) fn stream(&mut self, argument: &Value) -> Result<Value, String> {
        let query = argument
            .get("query")
            .ok_or_else(|| invalid("a stream names its query"))?;
        let mut stream = self.source(query)?;
        if stream.search.is_none() {
            self.track(&stream, false);
        }
        stream.tracked = true;
        self.state.next_stream += 1;
        let id = self.state.next_stream;
        self.state.streams.insert(id, stream);
        Ok(Value::Float64(id as f64))
    }

    pub(super) fn next(&mut self, argument: &Value) -> Result<Value, String> {
        let id = count(argument.get("stream")).ok_or_else(|| invalid("names its stream"))? as u64;
        let mut stream = self
            .state
            .streams
            .remove(&id)
            .ok_or_else(|| invalid("This query is closed and can't emit any more values."))?;
        let row = self.take_row(&mut stream);
        let done = matches!(row, Ok(None));
        if done || row.is_err() {
            self.finish_stream(&stream)?;
        } else {
            self.state.streams.insert(id, stream);
        }
        let mut out = Object::new();
        if let Some(row) = row? {
            out.insert("value", row);
            out.insert("done", Value::Boolean(false));
        } else {
            out.insert("value", Value::Null);
            out.insert("done", Value::Boolean(true));
        }
        Ok(Value::Object(out))
    }

    pub(super) fn cleanup(&mut self, argument: &Value) -> Result<Value, String> {
        let id = count(argument.get("stream")).ok_or_else(|| invalid("names its stream"))? as u64;
        if let Some(stream) = self.state.streams.remove(&id) {
            self.finish_stream(&stream)?;
        }
        Ok(Value::Null)
    }

    /// Ends every stream still open: the handler returned without closing them.
    pub(crate) fn close_streams(&mut self) -> Result<(), String> {
        let open: Vec<Stream> = self
            .state
            .streams
            .drain()
            .map(|(_, stream)| stream)
            .collect();
        for stream in &open {
            self.finish_stream(stream)?;
        }
        Ok(())
    }

    /// Files the keys a stream walked, once it ends.
    fn finish_stream(&mut self, stream: &Stream) -> Result<(), String> {
        if stream.system || stream.search.is_some() {
            return Ok(());
        }
        let Some(interval) = walked(stream, None, stream.exhausted) else {
            return Ok(());
        };
        self.state
            .meter
            .range(
                &stream.def.name,
                stream.index.as_deref().unwrap_or(CREATION_INDEX),
                &interval,
            )
            .map_err(typed)
    }

    fn take_row(&mut self, stream: &mut Stream) -> Result<Option<Value>, String> {
        loop {
            if let Some(row) = stream.buffer.pop_front() {
                return Ok(Some(row));
            }
            if stream.exhausted || stream.limit == Some(0) {
                stream.exhausted = true;
                return Ok(None);
            }
            self.fetch(stream)?;
        }
    }

    /// The staged rows of the stream's table inside its range and past `after`, in its order.
    fn staged(&self, stream: &mut Stream) -> Result<(), String> {
        if stream.staged.is_some() {
            return Ok(());
        }
        let mut staged = Vec::new();
        if self.state.mutation && !stream.system {
            let overlay = self
                .env
                .store
                .run()
                .overlay(&stream.def.name)
                .map_err(typed)?;
            let fields = order_fields(&stream.index_fields);
            for row in overlay.rows {
                let mut document = row.fields.clone();
                document.insert("_id", Value::String(row.id.clone()));
                document.insert("_creationTime", Value::Float64(row.creation_time));
                if !matches_bounds(&document, &stream.index_fields, &stream.bounds) {
                    continue;
                }
                let key = key_of(&document, &fields).map_err(|message| invalid(&message))?;
                staged.push(StagedRow {
                    id: row.id,
                    creation_time: row.creation_time,
                    fields: row.fields,
                    key,
                });
            }
            let order = stream.order;
            staged.sort_by(|a, b| compare_keys(&a.key, &b.key, order));
            stream.shadowed = overlay.shadowed;
            stream.shadowed.extend(overlay.deleted);
        }
        stream.staged = Some(staged);
        Ok(())
    }

    fn plan_of(
        &self,
        stream: &Stream,
        take: usize,
        staged: Vec<StagedRow>,
    ) -> Result<Plan, String> {
        let (rows, bytes) = self.state.meter.residual();
        Ok(Plan {
            table: stream.def.name.clone(),
            index: stream.index.clone(),
            bounds: (!stream.bounds.is_empty()).then(|| stream.bounds.clone()),
            order: stream.order,
            after: stream.after.clone(),
            merge: if self.state.mutation {
                None
            } else {
                Some(Vec::new())
            },
            filters: stream.filters.clone(),
            declared: stream
                .def
                .merge_fields
                .iter()
                .map(|field| field.field.clone())
                .collect(),
            staged,
            shadowed: stream.shadowed.clone(),
            take,
            page: None,
            end: None,
            budget: Budget { rows, bytes },
            hosted: self.hosted(&stream.def)?,
        })
    }

    /// Reads the next chunk of a stream into its buffer.
    fn fetch(&mut self, stream: &mut Stream) -> Result<(), String> {
        if stream.system {
            return self.fetch_system(stream);
        }
        if stream.search.is_some() {
            return self.fetch_search(stream);
        }
        self.staged(stream)?;
        let limit = stream.limit.unwrap_or(usize::MAX);
        let take = stream.hint.min(limit - stream.emitted).max(1);
        let handed: Vec<StagedRow> = stream.staged.clone().unwrap_or_default();
        let plan = self.plan_of(stream, take, handed.clone())?;
        let answer = self.env.store.doc().plan().read(&plan).map_err(typed)?;
        let documents = self.documents(&answer.page)?;
        self.state
            .meter
            .rows(&stream.def.name, answer.read, answer.bytes)
            .map_err(typed)?;
        self.state.tracker.read_range(stream.index.is_some());
        for field in &answer.disclosed {
            self.state.tracker.read(&stream.def.name, field);
        }
        let mut stored = documents.into_iter();
        let mut rows = 0;
        for source in &answer.order {
            let document = if *source == 0 {
                stored.next()
            } else {
                handed.get(*source as usize - 1).map(|row| {
                    let mut document = row.fields.clone();
                    document.insert("_id", Value::String(row.id.clone()));
                    document.insert("_creationTime", Value::Float64(row.creation_time));
                    document
                })
            };
            let Some(document) = document else {
                return Err(fault(
                    "EMBEDDED_INVARIANT",
                    &format!(
                        "the {} plan handed on a row it did not read",
                        stream.def.name
                    ),
                ));
            };
            if *source == 0 {
                if let Some(id) = document.get("_id").and_then(Value::as_str) {
                    self.state.tracker.doc(&stream.def.name, id);
                }
            }
            stream.buffer.push_back(Value::Object(document));
            rows += 1;
        }
        if let Some(staged) = &mut stream.staged {
            staged.drain(..answer.staged.min(staged.len()));
        }
        if answer.after.is_some() {
            stream.after.clone_from(&answer.after);
        }
        if answer.last.is_some() {
            stream.last.clone_from(&answer.last);
        }
        stream.emitted += rows;
        if answer.exhausted || stream.emitted >= limit {
            stream.exhausted = true;
        }
        stream.hint = stream.hint.saturating_mul(2);
        Ok(())
    }

    /// The count of a table's rows, which a read charges nothing for.
    pub(super) fn count_rows(&mut self, argument: &Value) -> Result<Value, String> {
        let table = text(argument, "table").unwrap_or("");
        let def = self.def(table)?;
        self.view(&def)?;
        self.state.tracker.table(&def.name);
        self.state.tracker.foreign = true;
        let mut total = self
            .env
            .store
            .doc()
            .count()
            .read(&storage::CountSpec {
                table: def.name.clone(),
                index: None,
                bounds: None,
            })
            .map_err(typed)?
            .unwrap_or(0);
        if self.state.mutation {
            let overlay = self.env.store.run().overlay(&def.name).map_err(typed)?;
            for row in &overlay.rows {
                if row.fresh {
                    total += 1;
                }
            }
            for id in &overlay.deleted {
                let held = overlay.shadowed.contains(id);
                if held {
                    total -= 1;
                }
            }
        }
        Ok(Value::Float64(total as f64))
    }

    /// A search's ranked rows, a chunk at a time.
    fn fetch_search(&mut self, stream: &mut Stream) -> Result<(), String> {
        let limit = stream.limit.unwrap_or(usize::MAX);
        let want = stream
            .hint
            .max(stream.emitted + 1)
            .min(limit)
            .min(Limits::SEARCH_RESULTS);
        let (spec_filters, filter_bytes, staged_bytes, deleted) = self.search_inputs(stream)?;
        let Some(search) = stream.search.as_mut() else {
            return Ok(());
        };
        let staged_rows: Vec<storage::SearchRow<'_>> = staged_bytes
            .iter()
            .map(|(id, time, bytes)| storage::SearchRow {
                id: id.clone(),
                creation_time: *time,
                fields: bytes,
            })
            .collect();
        let spec = SearchSpec {
            table: stream.def.name.clone(),
            index: search.index.clone(),
            query: search.query.clone(),
            filters: spec_filters,
            filter_values: Some(&filter_bytes),
            after: None,
            staged: staged_rows,
            deleted,
        };
        let ranked = self
            .env
            .store
            .doc()
            .search()
            .read(&spec, want, (!self.state.mutation).then_some(&[][..]))
            .map_err(typed)?;
        self.state.tracker.table(&stream.def.name);
        self.state.tracker.read_range(false);
        let mut stored = self.documents(&ranked.page)?.into_iter();
        let mut overlay: rustc_hash::FxHashMap<String, Object> = rustc_hash::FxHashMap::default();
        for (id, time, bytes) in &staged_bytes {
            if let Ok(Value::Object(mut fields)) = Value::decode(bytes) {
                fields.insert("_id", Value::String(id.clone()));
                fields.insert("_creationTime", Value::Float64(*time));
                overlay.insert(id.clone(), fields);
            }
        }
        let mut rows = Vec::new();
        for id in ranked.ids.iter().take(want) {
            let document = overlay.remove(id).or_else(|| stored.next());
            let Some(document) = document else { continue };
            rows.push(document);
        }
        let from = search.taken.min(rows.len());
        let mut kept = 0;
        for document in rows.into_iter().skip(from) {
            let size = self.measure(&stream.def, &document)?;
            let id = document
                .get("_id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            self.state
                .meter
                .point(&stream.def.name, &id)
                .map_err(typed)?;
            self.state
                .meter
                .read(&stream.def.name, size)
                .map_err(typed)?;
            self.state.tracker.doc(&stream.def.name, &id);
            search.taken += 1;
            let passes = stream
                .filters
                .iter()
                .all(|filter| filter.passes(&document).unwrap_or(false));
            if !passes {
                continue;
            }
            stream.buffer.push_back(Value::Object(document));
            kept += 1;
        }
        stream.emitted += kept;
        let ranked_all = ranked.ids.len() <= want;
        if (ranked_all && search.taken >= ranked.ids.len()) || stream.emitted >= limit {
            if !ranked_all || !ranked.capped || stream.emitted >= limit {
                stream.exhausted = true;
            } else {
                return Err(invalid(&format!(
                    "Search query scanned too many documents (fetched {}). Consider using a smaller limit, paginating the query, or using a filter field to limit the number of documents pulled from the search index.",
                    Limits::SEARCH_RESULTS
                )));
            }
        }
        stream.hint = stream.hint.saturating_mul(2);
        Ok(())
    }

    /// The pieces of a search read: its filter fields, their values' encoding, and the rows a
    /// mutation staged and deleted.
    #[expect(clippy::type_complexity, reason = "the four inputs of one store read")]
    fn search_inputs(
        &self,
        stream: &Stream,
    ) -> Result<
        (
            Vec<String>,
            Vec<u8>,
            Vec<(String, f64, Vec<u8>)>,
            Vec<String>,
        ),
        String,
    > {
        let Some(search) = &stream.search else {
            return Ok((Vec::new(), Vec::new(), Vec::new(), Vec::new()));
        };
        let mut values = Object::new();
        let mut fields = Vec::new();
        for (at, (field, held)) in search.filters.iter().enumerate() {
            fields.push(field.clone());
            values.insert(format!("f{at}"), held.clone());
        }
        let (mut staged, mut deleted) = (Vec::new(), Vec::new());
        if self.state.mutation {
            let overlay = self
                .env
                .store
                .run()
                .overlay(&stream.def.name)
                .map_err(typed)?;
            for row in overlay.rows {
                staged.push((
                    row.id,
                    row.creation_time,
                    Value::Object(row.fields).encode(),
                ));
            }
            deleted = overlay.deleted;
        }
        Ok((fields, Value::Object(values).encode(), staged, deleted))
    }

    /// One page of a query, as Convex's `queryPage` answers it.
    #[expect(
        clippy::too_many_lines,
        reason = "one pass from cursor to answer, its steps in Convex's order"
    )]
    pub(super) fn page(&mut self, argument: &Value) -> Result<Value, String> {
        if self.state.paged {
            return Err(invalid("This query or mutation function ran multiple paginated queries. Convex only supports a single paginated query in each function."));
        }
        let query = argument
            .get("query")
            .ok_or_else(|| invalid("a page names its query"))?;
        let mut stream = self.source(query)?;
        let size = match argument.get("pageSize") {
            Some(Value::Float64(size)) if *size >= 0.0 => *size,
            other => {
                let shown = match other {
                    Some(Value::Float64(size)) => size.to_string(),
                    _ => "undefined".to_owned(),
                };
                return Err(invalid(&format!(
                    "`options.numItems` must be a positive number. Received `{shown}`."
                )));
            }
        };
        if size.fract() != 0.0 {
            return Err(invalid("paginate: n must be a non-negative integer"));
        }
        let size = size as usize;
        if size == 0 {
            return Err(invalid("Must request at least 1 document while paginating"));
        }
        if size > Limits::DOCUMENTS_READ {
            return Err(invalid(&format!("Requested too many items: {size}")));
        }
        let limit_of = |name: &str| -> Result<Option<usize>, String> {
            match given(argument, name) {
                None => Ok(None),
                Some(Value::Float64(held)) if *held > 0.0 && held.fract() == 0.0 => {
                    Ok(Some(*held as usize))
                }
                Some(_) => Err(invalid(
                    "maximumRowsRead and maximumBytesRead must be greater than 0",
                )),
            }
        };
        let options = Options {
            rows: limit_of("maximumRowsRead")?,
            bytes: limit_of("maximumBytesRead")?,
        };
        self.state.paged = true;
        if stream.search.is_some() {
            return self.page_search(&mut stream, argument, size, options);
        }
        let fields = order_fields(&stream.index_fields);
        let scope = cursor::scope("query", &signature(&stream));
        let pins = self.state.pins.clone();
        let mut journal = Pinned {
            pins: &pins,
            anchored: &mut self.state.anchored,
        };
        let answer = Answer::open(
            given(argument, "cursor").and_then(Value::as_str),
            given(argument, "endCursor").and_then(Value::as_str),
            &scope,
            &mut journal,
        )
        .map_err(|message| fault("EMBEDDED_INVALID_ARGUMENT", &message))?;
        let paged = |this: &mut Self, continue_cursor: &str, done: bool| {
            this.state.tracker.pages.push(super::tracker::Paged {
                key: answer.key.clone(),
                continue_cursor: continue_cursor.to_owned(),
                is_done: done,
                pinned: answer.pinned(),
                fields: fields.clone(),
                scope: scope.clone(),
            });
        };
        if answer.start.as_ref().is_some_and(Cursor::is_end) {
            let continue_cursor = answer
                .end_cursor
                .clone()
                .unwrap_or_else(|| Answer::provisional(&scope, &answer.key));
            paged(self, &continue_cursor, true);
            return Ok(page_value(Vec::new(), true, &continue_cursor, None, None));
        }
        let after = match &answer.start {
            None => None,
            Some(start) => Some(self.standing(&stream, start, &fields)?),
        };
        let end_key = match &answer.end {
            Some(end) if !end.is_end() => Some(self.standing(&stream, end, &fields)?),
            _ => None,
        };
        let windowed = stream
            .bounds
            .first()
            .is_none_or(|bound| !matches!(bound, Bound::Eq { .. }));
        self.track(&stream, windowed);
        stream.after.clone_from(&after);
        self.staged(&mut stream)?;
        let take = if answer.end.is_none() {
            size.min(stream.limit.unwrap_or(usize::MAX))
        } else {
            stream.limit.unwrap_or(usize::MAX)
        };
        let handed: Vec<StagedRow> = stream
            .staged
            .clone()
            .unwrap_or_default()
            .into_iter()
            .filter(|row| {
                after.as_ref().is_none_or(|after| {
                    compare_keys(&row.key, after, stream.order) == Ordering::Greater
                })
            })
            .collect();
        let mut plan = self.plan_of(&stream, take, handed.clone())?;
        plan.page = Some(PageLimits {
            rows: options.rows,
            bytes: options.bytes,
            pinned: answer.end.is_some(),
        });
        plan.end.clone_from(&end_key);
        let read = if stream.limit == Some(0) {
            None
        } else {
            Some(self.env.store.doc().plan().read(&plan).map_err(typed)?)
        };
        let (rows, last, middle, cut, exhausted, scanned) = match &read {
            None => (Vec::new(), None, None, false, true, (0, 0)),
            Some(read) => {
                self.state
                    .meter
                    .rows(&stream.def.name, read.read, read.bytes)
                    .map_err(typed)?;
                self.state.tracker.read_range(stream.index.is_some());
                for field in &read.disclosed {
                    self.state.tracker.read(&stream.def.name, field);
                }
                let mut stored = self.documents(&read.page)?.into_iter();
                let mut rows = Vec::new();
                for source in &read.order {
                    let document = if *source == 0 {
                        stored.next()
                    } else {
                        handed.get(*source as usize - 1).map(|row| {
                            let mut document = row.fields.clone();
                            document.insert("_id", Value::String(row.id.clone()));
                            document.insert("_creationTime", Value::Float64(row.creation_time));
                            document
                        })
                    };
                    if let Some(document) = document {
                        if *source == 0 {
                            if let Some(id) = document.get("_id").and_then(Value::as_str) {
                                self.state.tracker.doc(&stream.def.name, id);
                            }
                        }
                        rows.push(document);
                    }
                }
                (
                    rows,
                    read.last.clone(),
                    read.middle.clone(),
                    read.cut,
                    read.exhausted,
                    (read.read, read.scanned),
                )
            }
        };
        let walked_to = walked(&stream, after.as_ref(), exhausted);
        if let Some(interval) = &walked_to {
            self.state
                .meter
                .range(
                    &stream.def.name,
                    stream.index.as_deref().unwrap_or(CREATION_INDEX),
                    interval,
                )
                .map_err(typed)?;
        }
        if windowed {
            self.track_window(
                &stream,
                &fields,
                after.as_ref(),
                end_key.clone().or_else(|| {
                    if exhausted || last.is_none() {
                        None
                    } else {
                        last.clone()
                    }
                }),
            );
        }
        let returned = rows.len();
        let kept_key = if cut {
            last
        } else {
            rows.last()
                .map(|document| key_of(document, &fields))
                .transpose()
                .map_err(|message| invalid(&message))?
        };
        let entries = |key: Option<Vec<ColValue>>| -> Option<Position> {
            key.map(|key| {
                key.into_iter()
                    .enumerate()
                    .map(|(at, col)| (fields.get(at).cloned().unwrap_or_default(), col))
                    .collect()
            })
        };
        let continue_cursor = answer.continued(exhausted, entries(kept_key));
        let done = answer.is_done(exhausted);
        let status = options.status(cut, scanned.0, scanned.1, returned);
        paged(self, &continue_cursor, done);
        let split = entries(middle).map(|position| Cursor::at(&scope, position).encode());
        Ok(page_value(
            rows.into_iter().map(Value::Object).collect(),
            done,
            &continue_cursor,
            split,
            status,
        ))
    }

    /// Where `cursor` stands: at its row's key now, while the row keeps the values the cursor read
    /// there, else at the key the cursor holds.
    fn standing(
        &self,
        stream: &Stream,
        cursor: &Cursor,
        fields: &[String],
    ) -> Result<Vec<ColValue>, String> {
        let key = cursor.key().unwrap_or_default();
        let Some(ColValue::Text(row_id)) = key.last() else {
            return Ok(key);
        };
        let Some(row) = self.stored(&stream.def, row_id)? else {
            return Ok(key);
        };
        let current = key_of(&row, fields).map_err(|message| invalid(&message))?;
        let stands = fields.iter().enumerate().all(|(at, field)| {
            field == "_creationTime"
                || current.get(at).map(ColValue::encode_key)
                    == key.get(at).map(ColValue::encode_key)
        });
        Ok(if stands { current } else { key })
    }

    /// Tracks a page's window: the keys past its start up to the key it stops at.
    fn track_window(
        &mut self,
        stream: &Stream,
        fields: &[String],
        after: Option<&Vec<ColValue>>,
        cut: Option<Vec<ColValue>>,
    ) {
        let bound = bound_interval(&stream.bounds);
        let side = if stream.order == Order::Desc { -1 } else { 1 };
        let start = after.map(|key| End {
            key: key.clone(),
            side,
        });
        let stop = cut.map(|key| End { key, side });
        let interval = if stream.order == Order::Desc {
            Interval {
                lower: stop.or(bound.lower),
                upper: start.or(bound.upper),
            }
        } else {
            Interval {
                lower: start.or(bound.lower),
                upper: stop.or(bound.upper),
            }
        };
        self.state.tracker.range(
            &stream.def.name,
            stream.index.as_deref().unwrap_or(CREATION_INDEX),
            fields.to_vec(),
            interval,
            Match {
                fields: stream.index_fields.clone(),
                bounds: stream.bounds.clone(),
            },
        );
    }

    /// One page of a search: its ranked rows past the cursor.
    fn page_search(
        &mut self,
        stream: &mut Stream,
        argument: &Value,
        size: usize,
        options: Options,
    ) -> Result<Value, String> {
        let fields = vec![
            "$score".to_owned(),
            "_creationTime".to_owned(),
            "_id".to_owned(),
        ];
        let scope = cursor::scope("query", &signature(stream));
        let pins = self.state.pins.clone();
        let mut journal = Pinned {
            pins: &pins,
            anchored: &mut self.state.anchored,
        };
        let answer = Answer::open(
            given(argument, "cursor").and_then(Value::as_str),
            given(argument, "endCursor").and_then(Value::as_str),
            &scope,
            &mut journal,
        )
        .map_err(|message| fault("EMBEDDED_INVALID_ARGUMENT", &message))?;
        let _ = options;
        if answer.start.as_ref().is_some_and(Cursor::is_end) {
            let continue_cursor = answer
                .end_cursor
                .clone()
                .unwrap_or_else(|| Answer::provisional(&scope, &answer.key));
            return Ok(page_value(Vec::new(), true, &continue_cursor, None, None));
        }
        let skip = answer
            .start
            .as_ref()
            .and_then(Cursor::key)
            .map_or(0, |key| match key.first() {
                Some(ColValue::Real(skipped)) => *skipped as usize,
                _ => 0,
            });
        let mut rows = Vec::new();
        let mut seen = 0usize;
        stream.limit = Some(stream.limit.unwrap_or(usize::MAX).min(skip + size));
        while let Some(row) = self.take_row(stream)? {
            seen += 1;
            if seen > skip {
                rows.push(row);
            }
            if rows.len() >= size {
                break;
            }
        }
        let exhausted = rows.len() < size;
        let continue_cursor = if exhausted {
            Answer::provisional(&scope, &answer.key)
        } else {
            Cursor::at(
                &scope,
                vec![(
                    "$score".to_owned(),
                    ColValue::Real((skip + rows.len()) as f64),
                )],
            )
            .encode()
        };
        let _ = fields;
        Ok(page_value(
            rows,
            answer.is_done(exhausted),
            &answer.end_cursor.unwrap_or(continue_cursor),
            None,
            None,
        ))
    }

    /// A system table's rows are not stored by this runtime's index.
    fn fetch_system(&mut self, stream: &mut Stream) -> Result<(), String> {
        let rows = match stream.rows.take() {
            Some(rows) => rows,
            None => self.system_rows(stream)?,
        };
        stream.rows = Some(rows);
        let limit = stream.limit.unwrap_or(usize::MAX);
        if let Some(rows) = stream.rows.as_mut() {
            while stream.emitted < limit {
                let Some(row) = rows.pop_front() else { break };
                stream.buffer.push_back(row);
                stream.emitted += 1;
            }
            if rows.is_empty() || stream.emitted >= limit {
                stream.exhausted = true;
            }
        }
        Ok(())
    }

    /// Every row of a system table that the stream's range and filters admit, in its order.
    fn system_rows(&mut self, stream: &Stream) -> Result<VecDeque<Value>, String> {
        let mut documents = self.system_documents(&stream.def.name)?;
        let fields = order_fields(&stream.index_fields);
        documents.retain(|document| {
            matches_bounds(document, &stream.index_fields, &stream.bounds)
                && stream
                    .filters
                    .iter()
                    .all(|filter| filter.passes(document).unwrap_or(false))
        });
        let order = stream.order;
        documents.sort_by(|a, b| match (key_of(a, &fields), key_of(b, &fields)) {
            (Ok(a), Ok(b)) => compare_keys(&a, &b, order),
            _ => Ordering::Equal,
        });
        Ok(documents.into_iter().map(Value::Object).collect())
    }

    pub(super) fn system_get(&mut self, table: Option<&str>, id: &str) -> Result<Value, String> {
        let named = table.or_else(|| super::ids::owner(id));
        if let Some(table) = named {
            if !system(table) {
                return Err(fault(
                    "EMBEDDED_INVALID_ARGUMENT",
                    "User tables cannot be accessed with db.system.",
                ));
            }
        }
        for candidate in named.map_or_else(
            || vec!["_storage", "_scheduled_functions"],
            |held| vec![held],
        ) {
            let local = if super::ids::owner(id).is_some() {
                id.to_owned()
            } else {
                match self.mapped(candidate, id)? {
                    Some(local) => local,
                    None => continue,
                }
            };
            self.state.tracker.table(&system_key(candidate));
            let found = self
                .system_documents(candidate)?
                .into_iter()
                .find(|document| document.get("_id").and_then(Value::as_str) == Some(&local));
            if let Some(found) = found {
                return Ok(Value::Object(found));
            }
        }
        Ok(Value::Null)
    }

    /// Every document of a virtual system table, as Convex renders it.
    fn system_documents(&mut self, table: &str) -> Result<Vec<Object>, String> {
        let mut out = Vec::new();
        match table {
            "_storage" => {
                let mut after: Option<(i64, String)> = None;
                loop {
                    let walk = storage::Walk {
                        created: true,
                        order: Order::Asc,
                        limit: 256,
                        time: after.as_ref().map(|(time, _)| *time),
                        id: after.as_ref().map(|(_, id)| id.as_str()),
                    };
                    let files = self.env.store.file().page(&walk).map_err(typed)?;
                    let last = files.len() == walk.limit;
                    for file in &files {
                        if self.state.effects.deletes.contains(&file.storage_id) {
                            continue;
                        }
                        let mut document = Object::new();
                        document.insert("_id", Value::String(file.storage_id.clone()));
                        document.insert("_creationTime", Value::Float64(file.created_time as f64));
                        document.insert("sha256", Value::String(sha256_base64(&file.sha256)));
                        document.insert("size", Value::Float64(file.size as f64));
                        if let Some(content_type) = &file.content_type {
                            document.insert("contentType", Value::String(content_type.clone()));
                        }
                        out.push(document);
                    }
                    match files.last() {
                        Some(file) if last => {
                            after = Some((file.created_time, file.storage_id.clone()));
                        }
                        _ => break,
                    }
                }
            }
            "_scheduled_functions" => {
                let mut after: Option<(i64, String)> = None;
                loop {
                    let walk = storage::Walk {
                        created: true,
                        order: Order::Asc,
                        limit: 256,
                        time: after.as_ref().map(|(time, _)| *time),
                        id: after.as_ref().map(|(_, id)| id.as_str()),
                    };
                    let jobs = self.env.store.schedule().page(&walk).map_err(typed)?;
                    let last = jobs.len() == walk.limit;
                    for job in &jobs {
                        out.push(self.job_document(job));
                    }
                    match jobs.last() {
                        Some(job) if last => {
                            after = Some((job.created_time, job.job_id.clone()));
                        }
                        _ => break,
                    }
                }
                for job in &self.state.effects.schedules {
                    out.push(self.job_document(job));
                }
            }
            _ => {
                return Err(fault(
                    "EMBEDDED_INVALID_ARGUMENT",
                    &format!("unknown table: {table}"),
                ))
            }
        }
        Ok(out)
    }

    fn job_document(&self, job: &storage::ScheduledJob) -> Object {
        let canceled = self
            .state
            .effects
            .cancels
            .iter()
            .find(|cancel| cancel.job_id == job.job_id);
        let (state, updated) = match canceled {
            Some(cancel) if job.state == storage::ScheduledState::Pending => {
                ("canceled", cancel.now_ms)
            }
            _ => (state_name(job.state), job.updated_time),
        };
        let settled = matches!(state, "success" | "failed" | "canceled");
        let mut document = Object::new();
        document.insert("_id", Value::String(job.job_id.clone()));
        document.insert("_creationTime", Value::Float64(job.created_time as f64));
        document.insert("name", Value::String(udf_path(&job.name)));
        document.insert("args", Value::Array(vec![job.args.clone()]));
        document.insert("scheduledTime", Value::Float64(job.due_time as f64));
        if settled {
            document.insert("completedTime", Value::Float64(updated as f64));
        }
        let mut kind = Object::new();
        kind.insert("kind", Value::String(state.to_owned()));
        if state == "failed" {
            kind.insert(
                "error",
                Value::String(job.error.clone().unwrap_or_default()),
            );
        }
        document.insert("state", Value::Object(kind));
        document
    }
}

fn state_name(state: storage::ScheduledState) -> &'static str {
    match state {
        storage::ScheduledState::Pending => "pending",
        storage::ScheduledState::Running { .. } => "inProgress",
        storage::ScheduledState::Complete => "success",
        storage::ScheduledState::Failed => "failed",
        storage::ScheduledState::Canceled => "canceled",
    }
}

/// A function name as convex-backend's `CanonicalizedUdfPath` spells it.
fn udf_path(name: &str) -> String {
    let (module, export) = name.split_once(':').unwrap_or((name, "default"));
    let file = module.rsplit('/').next().unwrap_or(module);
    let spelled = if file.rfind('.').is_some_and(|at| at > 0) {
        module.to_owned()
    } else {
        format!("{module}.js")
    };
    format!("{spelled}:{export}")
}

fn sha256_base64(hex: &str) -> String {
    use base64::Engine as _;
    value::Hex::decode(hex).map_or_else(String::new, |bytes| {
        base64::engine::general_purpose::STANDARD.encode(bytes)
    })
}

/// The table a commit names when a system table's rows change.
fn system_key(table: &str) -> String {
    if table == "_scheduled_functions" {
        "_scheduled_jobs".to_owned()
    } else {
        table.to_owned()
    }
}

fn page_value(
    rows: Vec<Value>,
    done: bool,
    continue_cursor: &str,
    split: Option<String>,
    status: Option<&'static str>,
) -> Value {
    let mut out = Object::new();
    out.insert("page", Value::Array(rows));
    out.insert("isDone", Value::Boolean(done));
    out.insert("continueCursor", Value::String(continue_cursor.to_owned()));
    out.insert("splitCursor", split.map_or(Value::Null, Value::String));
    out.insert(
        "pageStatus",
        status.map_or(Value::Null, |status| Value::String(status.to_owned())),
    );
    Value::Object(out)
}

/// The keys the leading range bound admits, as an interval over the index's first field.
fn bound_interval(bounds: &[Bound]) -> Interval {
    match bounds.first() {
        Some(Bound::Range {
            lower,
            lower_inclusive,
            upper,
            upper_inclusive,
        }) => Interval {
            lower: lower.as_ref().map(|key| End {
                key: vec![key.clone()],
                side: if *lower_inclusive { -1 } else { 1 },
            }),
            upper: upper.as_ref().map(|key| End {
                key: vec![key.clone()],
                side: if *upper_inclusive { 1 } else { -1 },
            }),
        },
        _ => Interval::default(),
    }
}

/// The keys a read walked, as Convex files them: from its start to past the last row it read, or
/// to its range's end once it ran out; nothing when it read no row and did not run out.
fn walked(stream: &Stream, after: Option<&Vec<ColValue>>, exhausted: bool) -> Option<Interval> {
    let last = stream.last.as_ref();
    if !exhausted && last.is_none() {
        return None;
    }
    let mut prefix = Vec::new();
    let mut range = None;
    for bound in &stream.bounds {
        match bound {
            Bound::Eq { value } => prefix.push(value.clone()),
            Bound::Range { .. } => range = Some(bound),
        }
    }
    let (lower, upper) = match range {
        Some(Bound::Range {
            lower,
            lower_inclusive,
            upper,
            upper_inclusive,
        }) => (
            lower.as_ref().map_or_else(
                || End {
                    key: prefix.clone(),
                    side: -1,
                },
                |lower| {
                    let mut key = prefix.clone();
                    key.push(lower.clone());
                    End {
                        key,
                        side: if *lower_inclusive { -1 } else { 1 },
                    }
                },
            ),
            upper.as_ref().map_or_else(
                || End {
                    key: prefix.clone(),
                    side: 1,
                },
                |upper| {
                    let mut key = prefix.clone();
                    key.push(upper.clone());
                    End {
                        key,
                        side: if *upper_inclusive { 1 } else { -1 },
                    }
                },
            ),
        ),
        _ => (
            End {
                key: prefix.clone(),
                side: -1,
            },
            End {
                key: prefix,
                side: 1,
            },
        ),
    };
    let descending = stream.order == Order::Desc;
    let side = if descending { -1 } else { 1 };
    let start = after.map(|key| End {
        key: key.clone(),
        side,
    });
    let stop = if exhausted {
        None
    } else {
        last.map(|key| End {
            key: key.clone(),
            side,
        })
    };
    Some(if descending {
        Interval {
            lower: Some(stop.unwrap_or(lower)),
            upper: Some(start.unwrap_or(upper)),
        }
    } else {
        Interval {
            lower: Some(start.unwrap_or(lower)),
            upper: Some(stop.unwrap_or(upper)),
        }
    })
}
