//! docs/spec/runtime/dispatch.yaml, Streamed, Port

use std::cmp::Ordering;
use std::collections::VecDeque;
use std::sync::Arc;

use storage::query::FieldPath;
use storage::{Bound, Budget, ColValue, Order, PageLimits, Plan, SearchSpec, TableDef};
use value::{Limits, Minted, Object, Tag, Value, Writer};

use super::convert::{at, expression};
use super::cursor::{self, Answer, Cursor, Journal, Options, Position};
use super::meter::{End, Interval, JOBS, Proves};
use super::session::{Fault, Session, authored, count, given, invalid, page_fault, system, text};
use super::state::{Buffer, Search, SearchInputs, Stream, SystemRead};
use super::tracker::Match;

/// docs/spec/runtime/dispatch.yaml, Streamed
const CREATION_INDEX: &str = "by_creation_time";

fn order_of(value: Option<&str>) -> Order {
    if value == Some("desc") {
        Order::Desc
    } else {
        Order::Asc
    }
}

/// docs/spec/runtime/dispatch.yaml, Streamed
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

fn key_of(document: &Object, fields: &[String]) -> Vec<ColValue> {
    fields
        .iter()
        .map(|field| ColValue::of(at(document, field)))
        .collect()
}

/// docs/spec/runtime/dispatch.yaml, Cursored
type Current<'a, E> = dyn FnMut(&str) -> Result<Option<Vec<ColValue>>, E> + 'a;

/// docs/spec/sync/pages.yaml, Stand
pub(crate) fn stored_key(
    row: Option<(Vec<u8>, usize)>,
    fields: &[String],
) -> Result<Option<Vec<ColValue>>, storage::StorageError> {
    row.map(|(row, _)| key_in(&row, fields))
        .transpose()
        .map_err(|refusal| storage::StorageError::corrupt("a stored row", refusal.to_string()))
}

/// docs/spec/queries/watches.yaml, Rebuilt
#[derive(Clone, Copy)]
enum Took {
    All,
    /// docs/spec/queries/watches.yaml, Rebuilt
    Left(usize),
    Unsaid,
}

/// docs/spec/sync/pages.yaml, Stand
pub(crate) fn stood<E>(
    key: Vec<ColValue>,
    fields: &[String],
    current: &mut Current<'_, E>,
) -> Result<Vec<ColValue>, E> {
    let Some(ColValue::Text(row_id)) = key.last() else {
        return Ok(key);
    };
    let Some(current) = current(row_id)? else {
        return Ok(key);
    };
    let (mut left, mut right) = (Vec::new(), Vec::new());
    let stands = fields.iter().enumerate().all(|(at, field)| {
        matches!(field.as_str(), "_creationTime" | "_id")
            || match (current.get(at), key.get(at)) {
                (None, None) => true,
                (Some(now), Some(then)) => {
                    left.clear();
                    right.clear();
                    now.write_key(&mut left);
                    then.write_key(&mut right);
                    left == right
                }
                _ => false,
            }
    });
    Ok(if stands { current } else { key })
}

/// docs/spec/runtime/dispatch.yaml, Cursored
pub(crate) fn key_in(row: &[u8], fields: &[String]) -> Result<Vec<ColValue>, value::Refusal> {
    if row.first() != Some(&Tag::OBJECT) {
        return Err(value::Reader::new(row).refusal_at(0, "a document"));
    }
    let document = value::Entries::new(row)?;
    let mut key = Vec::with_capacity(fields.len());
    for field in fields {
        let value = match FieldPath::spelled(field) {
            Ok(path) => encoded_at(document.clone(), path)?
                .map(Value::decode)
                .transpose()?,
            Err(_) => None,
        };
        key.push(ColValue::from(value));
    }
    Ok(key)
}

fn encoded_at<'a, 'p>(
    mut fields: value::Entries<'a>,
    path: impl Iterator<Item = &'p str>,
) -> Result<Option<&'a [u8]>, value::Refusal> {
    let mut path = path.peekable();
    while let Some(segment) = path.next() {
        let Some((_, value)) = fields.find(|(name, _)| *name == segment) else {
            return Ok(None);
        };
        if path.peek().is_none() {
            return Ok(Some(value));
        }
        if value.first() != Some(&Tag::OBJECT) {
            return Ok(None);
        }
        fields = value::Entries::new(value)?;
    }
    Ok(None)
}

fn compare_keys(a: &[ColValue], b: &[ColValue], order: Order) -> Ordering {
    for (left, right) in a.iter().zip(b) {
        let ordered = left.compare(right);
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

/// docs/spec/runtime/dispatch.yaml, Streamed
fn matches_bounds(document: &Object, fields: &[String], bounds: &[Bound]) -> bool {
    bounds.iter().enumerate().all(|(index, bound)| {
        let Some(field) = fields.get(index) else {
            return false;
        };
        bound.holds(&ColValue::of(at(document, field)))
    })
}

/// docs/spec/runtime/dispatch.yaml, Streamed
struct Range<'a> {
    index: &'a str,
    fields: &'a [String],
}

/// docs/spec/runtime/dispatch.yaml, Streamed
struct Side<'v> {
    value: Option<&'v Value>,
    inclusive: bool,
}

impl Range<'_> {
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn twice(kind: &str, field: &str, compared: &str, value: Option<&Value>) -> Fault {
        let value = value.map_or_else(|| "undefined".to_owned(), ToString::to_string);
        invalid(&format!(
            "Already defined {kind} bound in index range. Can't add \"{field}\" {compared} {value}."
        ))
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn apart(&self, first: &str, second: &str) -> Fault {
        invalid(&format!(
            "Upper and lower bounds in `range` can only be applied to a single index field. This query against index {} attempted to set a range bound on both \"{first}\" and \"{second}\". Consider using `filter` instead. See https://docs.convex.dev/using/indexes for more info.",
            self.index
        ))
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn unindexed(&self, field: &str) -> Fault {
        invalid(&format!(
            "The index range included a comparison with \"{field}\", but {} with fields {} doesn't index this field. For more information see https://docs.convex.dev/using/indexes.",
            self.index,
            quoted(self.fields.iter().map(String::as_str)),
        ))
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn unordered(&self, used: &[usize], wrong: usize) -> Fault {
        invalid(&format!(
            "Tried to query index {} but the query didn't use the index fields in order.\nIndex fields: {}\nQuery fields: {}\nFirst incorrect field: \"{}\"\nFor more information see https://docs.convex.dev/using/indexes.",
            self.index,
            quoted(self.fields.iter().map(String::as_str)),
            quoted(used.iter().map(|rank| self.fields[*rank].as_str())),
            self.fields[wrong],
        ))
    }

    fn rank(&self, field: &str) -> Result<usize, Fault> {
        self.fields
            .iter()
            .position(|held| held == field)
            .ok_or_else(|| self.unindexed(field))
    }

    /// docs/spec/runtime/dispatch.yaml, Streamed
    fn bounds(&self, range: &[Value]) -> Result<Vec<Bound>, Fault> {
        let mut equal: Vec<(&str, Option<&Value>)> = Vec::new();
        let mut ranged: Option<&str> = None;
        let (mut lower, mut upper) = (None, None);
        for given in range {
            let field = text(given, "fieldPath").unwrap_or("");
            let value = given.get("value");
            let (side, kind, compared, inclusive) = match text(given, "type") {
                Some("Gt") => (&mut lower, "lower", ">", false),
                Some("Gte") => (&mut lower, "lower", ">=", true),
                Some("Lt") => (&mut upper, "upper", "<", false),
                Some("Lte") => (&mut upper, "upper", "<=", true),
                _ => {
                    if let Some((_, held)) = equal.iter().find(|(held, _)| *held == field) {
                        return Err(Self::twice("equality", field, "==", *held));
                    }
                    equal.push((field, value));
                    continue;
                }
            };
            if side.is_some() {
                return Err(Self::twice(kind, field, compared, value));
            }
            if let Some(first) = ranged.filter(|first| *first != field) {
                return Err(self.apart(first, field));
            }
            ranged = Some(field);
            *side = Some(Side { value, inclusive });
        }
        if let Some((field, held)) = equal.iter().find(|(field, _)| ranged == Some(*field)) {
            return Err(Self::twice("inequality", field, "==", *held));
        }
        equal.sort_by_key(|(field, _)| *field);
        let mut ranks = Vec::with_capacity(equal.len() + 1);
        for (field, value) in &equal {
            ranks.push((self.rank(field)?, *value));
        }
        ranks.sort_by_key(|(rank, _)| *rank);
        let mut used: Vec<usize> = ranks.iter().map(|(rank, _)| *rank).collect();
        if let Some(field) = ranged {
            used.push(self.rank(field)?);
        }
        if let Some((_, wrong)) = used.iter().enumerate().find(|(at, rank)| at != *rank) {
            return Err(self.unordered(&used, *wrong));
        }
        let mut out: Vec<Bound> = ranks
            .iter()
            .map(|(_, value)| Bound::Eq {
                value: ColValue::of(*value),
            })
            .collect();
        if ranged.is_some() {
            let column = |side: &Side<'_>| ColValue::of(side.value);
            out.push(Bound::Range {
                lower_inclusive: lower.as_ref().is_some_and(|side| side.inclusive),
                lower: lower.as_ref().map(column),
                upper_inclusive: upper.as_ref().is_some_and(|side| side.inclusive),
                upper: upper.as_ref().map(column),
            });
        }
        Ok(out)
    }
}

fn quoted<'f>(fields: impl Iterator<Item = &'f str>) -> String {
    format!("{:?}", fields.collect::<Vec<_>>())
}

fn signature(stream: &Stream) -> String {
    let mut out = String::from("{\"table\":");
    storage::json::write_text(&stream.def.name, &mut out);
    if let Some(search) = &stream.search {
        out.push_str(",\"search\":");
        storage::json::write_text(&search.index, &mut out);
        out.push_str(",\"query\":");
        storage::json::write_text(&search.query, &mut out);
        out.push_str(",\"filters\":[");
        for (at, (field, held)) in search.filters.iter().enumerate() {
            if at > 0 {
                out.push(',');
            }
            out.push('[');
            storage::json::write_text(field, &mut out);
            out.push(',');
            out.push('[');
            storage::json::write(held, &mut out);
            out.push(']');
            out.push(']');
        }
        out.push_str("]}");
        return out;
    }
    out.push_str(",\"index\":");
    match &stream.index {
        None => out.push_str("null"),
        Some(index) => storage::json::write_text(index, &mut out),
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
        let column = |held: &ColValue, out: &mut String| {
            out.push('[');
            if let Some(value) = held.value() {
                storage::json::write(&value, out);
            }
            out.push(']');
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

/// docs/spec/sync/pages.yaml, Stand
fn nearest(stream: &Stream, ends: &[Arc<str>]) -> Option<Vec<ColValue>> {
    ends.iter()
        .filter_map(|end| Cursor::decode(end)?.key())
        .min_by(|a, b| compare_keys(a, b, stream.order))
}

/// docs/spec/runtime/dispatch.yaml, Searched
type Ranked<'r> = (Object, Option<&'r [u8]>);

/// docs/spec/runtime/dispatch.yaml, Cursored, Pinned
struct Pinned<'a> {
    pins: &'a super::state::Pins,
}

impl Journal for Pinned<'_> {
    fn pinned(&self, key: &str) -> Option<String> {
        match &self.pins.ends {
            super::state::Ends::Unpinned => None,
            super::state::Ends::Copied(end) => Some((**end).to_owned()),
            super::state::Ends::Named(ends) => {
                Some((*ends.get(&super::cursor::digest(key))?.text).to_owned())
            }
        }
    }

    fn anchor(&self, pin: &str) -> Option<String> {
        self.pins.starts.get(pin).map(|start| (**start).to_owned())
    }
}

impl Session<'_, '_> {
    /// docs/spec/runtime/dispatch.yaml, Streamed
    #[expect(
        clippy::too_many_lines,
        reason = "one arm for each source type Convex serializes"
    )]
    fn source(&mut self, query: &Value) -> Result<Stream, Fault> {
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
                vector_indexes: Vec::new(),
                staged_vectors: Vec::new(),
                scope: None,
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
            filtered: String::new(),
            proves: None,
            given: Buffer::default(),
            before: None,
            limit: None,
            search: None,
            after: None,
            last: None,
            buffer: Buffer::default(),
            hint: 1,
            emitted: 0,
            exhausted: false,
            tracked: false,
            system_read: SystemRead::default(),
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
                        return Err(invalid(&format!("Index {}.{index} not found.", def.name)));
                    };
                    stream.index = Some(index.to_owned());
                    stream.index_fields.clone_from(&declared.fields);
                }
                stream.bounds = Range {
                    index: text(source, "indexName").unwrap_or(""),
                    fields: &stream.index_fields,
                }
                .bounds(range)?;
            }
            "Search" => {
                let index = text(source, "indexName")
                    .and_then(|name| name.split_once('.').map(|(_, index)| index))
                    .unwrap_or("");
                if !def.search_indexes.iter().any(|held| held.name == index) {
                    return Err(invalid(&format!("Index {}.{index} not found.", def.name)));
                }
                let mut search = Search {
                    index: index.to_owned(),
                    query: String::new(),
                    filters: Vec::new(),
                    after: None,
                    until: None,
                    resumed: false,
                    inputs: None,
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
                stream.filters.push(expression(filter).map_err(authored)?);
                storage::json::write(filter, &mut stream.filtered);
            } else if let Some(limit) = operator.get("limit") {
                let limit = count(Some(limit))
                    .ok_or_else(|| invalid("limit: n must be a non-negative integer"))?;
                stream.limit = Some(stream.limit.map_or(limit, |held| held.min(limit)));
            }
        }
        // docs/spec/mutations/online.yaml, Crossed
        self.state.tracker.unvouched |=
            !stream.system && stream.def.placement == storage::TablePlacement::Replicated;
        Ok(stream)
    }

    /// docs/spec/runtime/dispatch.yaml, Tracked
    fn track(&mut self, stream: &Stream, windowed: bool) {
        if stream.system {
            self.state.tracker.table(system_key(&stream.def.name));
            return;
        }
        let matching = Match {
            fields: stream.index_fields.clone(),
            bounds: stream.bounds.clone(),
        };
        let table = &stream.def.name;
        match (stream.bounds.first(), stream.index_fields.first()) {
            _ if windowed => {}
            (Some(Bound::Eq { value }), Some(field)) => {
                self.state
                    .tracker
                    .scan(table, matching, field, value.clone());
            }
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

    #[inline(never)]
    pub(super) fn stream(&mut self, argument: &Value) -> Result<Value, Fault> {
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

    /// docs/spec/runtime/dispatch.yaml, Streamed
    #[inline(never)]
    pub(super) fn next(
        &mut self,
        argument: &Value,
    ) -> Result<(Vec<u8>, Option<runtime::Handed>), Fault> {
        let id = count(argument.get("stream")).ok_or_else(|| invalid("names its stream"))? as u64;
        let mut stream = self
            .state
            .streams
            .remove(&id)
            .ok_or_else(|| invalid("This query is closed and can't emit any more values."))?;
        let all = argument.get("all").and_then(Value::as_bool) == Some(true);
        if all {
            stream.hint = usize::MAX;
        }
        // docs/spec/queries/watches.yaml, Rebuilt
        stream.before.clone_from(&stream.last);
        let filled = self.fill(&mut stream);
        let done = filled.is_err() || stream.exhausted;
        let ended = match &filled {
            Err(_) => Some(Took::Unsaid),
            Ok(()) => (all && stream.exhausted).then_some(Took::All),
        };
        // docs/spec/queries/watches.yaml, Unreturned
        if argument.get("unique").and_then(Value::as_bool) == Some(true)
            && !self.state.mutation
            && !stream.system
            && stream.def.placement == storage::TablePlacement::Replicated
        {
            self.state.tracker.unmatched |= !self.matched(&stream)?;
        }
        let answer = filled.map(|()| {
            let rows = &stream.buffer;
            let write = |out: &mut Writer| {
                out.byte(Tag::OBJECT);
                out.count(2);
                out.str("done");
                out.byte(if done { Tag::TRUE } else { Tag::FALSE });
                out.str("rows");
                rows.write_rows(out);
            };
            let mut measure = Writer::measure();
            write(&mut measure);
            let mut out = Writer::with_capacity(measure.size());
            write(&mut out);
            let handed = rows.handing();
            stream.given = std::mem::take(&mut stream.buffer);
            (out.finish(), handed)
        });
        if let Some(took) = ended {
            self.finish_stream(&stream, took)?;
        } else {
            self.state.streams.insert(id, stream);
        }
        answer
    }

    #[inline(never)]
    pub(super) fn cleanup(&mut self, argument: &Value) -> Result<Value, Fault> {
        let id = count(argument.get("stream")).ok_or_else(|| invalid("names its stream"))? as u64;
        if let Some(stream) = self.state.streams.remove(&id) {
            let took = match count(argument.get("unread")) {
                None => Took::All,
                Some(unread) => Took::Left(unread),
            };
            self.finish_stream(&stream, took)?;
        }
        Ok(Value::Null)
    }

    /// docs/spec/runtime/dispatch.yaml, Streamed
    pub(crate) fn close_streams(&mut self) -> Result<(), Fault> {
        let open: Vec<Stream> = self
            .state
            .streams
            .drain()
            .map(|(_, stream)| stream)
            .collect();
        for stream in &open {
            self.finish_stream(stream, Took::Unsaid)?;
        }
        Ok(())
    }

    /// docs/spec/runtime/dispatch.yaml, Tracked
    fn finish_stream(&mut self, stream: &Stream, took: Took) -> Result<(), Fault> {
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
            .map_err(authored)?;
        let through = |key: Option<Vec<ColValue>>| key.map(|key| between(stream, None, Some(key)));
        // docs/spec/queries/watches.yaml, Rebuilt
        let ended = stream.exhausted && stream.limit.is_none_or(|limit| stream.emitted < limit);
        let Some(interval) = walked(stream, None, ended) else {
            return Ok(());
        };
        let (walk, proved) = match took {
            Took::All => (interval.clone(), Some(interval)),
            Took::Unsaid => (interval, through(stream.before.clone())),
            Took::Left(unread) => {
                let last = (stream.given.len().checked_sub(unread + 1))
                    .and_then(|at| stream.given.rows().nth(at));
                let taken = last
                    .map(|row| key_in(row, &order_fields(&stream.index_fields)))
                    .transpose()
                    .map_err(|refusal| page_fault(&refusal))?;
                match through(taken.or_else(|| stream.before.clone())) {
                    Some(taken) => (taken.clone(), Some(taken)),
                    None => return Ok(()),
                }
            }
        };
        self.walk(
            stream,
            &walk,
            proved.as_ref(),
            stream.proves.unwrap_or(Proves::Nothing),
        )
    }

    /// docs/spec/queries/watches.yaml, Rebuilt
    fn walk(
        &mut self,
        stream: &Stream,
        walk: &Interval,
        covers: Option<&Interval>,
        proves: Proves,
    ) -> Result<(), Fault> {
        let index = stream.index.as_deref().unwrap_or(CREATION_INDEX);
        (self.state.meter)
            .walk(
                &stream.def.name,
                (index, &stream.filtered),
                walk,
                covers.map(|covers| (covers, proves)),
            )
            .map_err(authored)
    }

    /// docs/spec/runtime/dispatch.yaml, Streamed
    fn fill(&mut self, stream: &mut Stream) -> Result<(), Fault> {
        loop {
            if !stream.buffer.is_empty() {
                return Ok(());
            }
            if stream.exhausted || stream.limit == Some(0) {
                stream.exhausted = true;
                return Ok(());
            }
            self.fetch(stream)?;
        }
    }

    /// docs/spec/queries/watches.yaml, Unreturned
    fn matched(&self, stream: &Stream) -> Result<bool, Fault> {
        let mut rows = stream.buffer.rows();
        let row = match (rows.next(), rows.next()) {
            (None, _) => return Ok(false),
            (Some(_), Some(_)) => return Ok(true),
            (Some(row), None) => row,
        };
        let row = Value::decode(row).map_err(|refusal| page_fault(&refusal))?;
        let id = row.get("_id").and_then(Value::as_str).unwrap_or_default();
        let sent = (self.env.store.remote().doc())
            .sent(&stream.def.name, id)
            .map_err(authored)?;
        Ok(matches!(sent, Some(Value::Object(sent)) if Self::admits(stream, &sent)))
    }

    /// docs/spec/queries/watches.yaml, Rebuilt
    pub(super) fn meet(&mut self, def: &TableDef, whole: bool) -> Result<Proves, Fault> {
        if self.state.mutation || self.state.based {
            return Ok(Proves::Whole);
        }
        let written = &mut |table: &str| {
            Ok(def.placement == storage::TablePlacement::Replicated
                && (self.env.store.remote().settled()).unreleased(&[table])?)
        };
        (self.state.meter.meet(&def.name, whole, written)).map_err(authored)
    }

    fn plan_of(&mut self, stream: &Stream, take: usize) -> Result<Plan, Fault> {
        let staged = self.state.mutation || self.state.based;
        let (rows, bytes) = self.state.meter.residual();
        Ok(Plan {
            table: stream.def.name.clone(),
            index: stream.index.clone(),
            bounds: (!stream.bounds.is_empty()).then(|| stream.bounds.clone()),
            order: stream.order,
            after: stream.after.clone(),
            filters: stream.filters.clone(),
            declared: stream
                .def
                .merge_fields
                .iter()
                .map(|field| field.field.clone())
                .collect(),
            run: staged.then(|| order_fields(&stream.index_fields)),
            take,
            page: None,
            end: None,
            budget: Budget { rows, bytes },
            hosted: self.hosted(&stream.def)?,
        })
    }

    /// docs/spec/runtime/dispatch.yaml, Streamed
    fn fetch(&mut self, stream: &mut Stream) -> Result<(), Fault> {
        #[cfg(feature = "counters")]
        let _phase = storage::Phase::enter("page fetch");
        if stream.system {
            return self.fetch_system(stream);
        }
        if stream.search.is_some() {
            return self.fetch_search(stream);
        }
        if stream.proves.is_none() {
            let whole = stream.limit.is_none() && stream.hint == usize::MAX;
            stream.proves = Some(self.meet(&stream.def, whole)?);
        }
        let limit = stream.limit.unwrap_or(usize::MAX);
        let take = stream.hint.min(limit - stream.emitted).max(1);
        let plan = self.plan_of(stream, take)?;
        #[cfg(feature = "counters")]
        let read_phase = storage::Phase::enter("page plan read");
        let read = self.env.store.doc().plan().read(&plan);
        #[cfg(feature = "counters")]
        drop(read_phase);
        let mut answer = read.map_err(|error| self.unread(&stream.def, error))?;
        self.state
            .meter
            .rows(&stream.def.name, answer.read, answer.bytes)
            .map_err(authored)?;
        self.state.tracker.read_range(stream.index.is_some());
        for field in &answer.disclosed {
            self.state.tracker.read(&stream.def.name, field);
        }
        self.state
            .tracker
            .unnamed(std::mem::take(&mut answer.unnamed));
        let fields = stream.def.merge_fields.len();
        if self.state.mutation && fields > 0 && self.state.meter.replaying() {
            let mut id = String::new();
            for document in answer.rows.iter() {
                let id = document
                    .id(&mut id)
                    .map_err(|refusal| page_fault(&refusal))?;
                self.state
                    .meter
                    .held(&stream.def.name, id)
                    .map_err(authored)?;
            }
        }
        let rows = self.read_rows(&stream.def, answer.rows)?;
        let count = rows.len();
        stream.buffer.append(rows);
        if answer.after.is_some() {
            stream.after.clone_from(&answer.after);
        }
        if answer.last.is_some() {
            stream.last.clone_from(&answer.last);
        }
        stream.emitted += count;
        if answer.exhausted || stream.emitted >= limit {
            stream.exhausted = true;
        }
        stream.hint = stream.hint.saturating_mul(2);
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Reads
    fn read_rows(&mut self, def: &TableDef, rows: storage::Objects) -> Result<Buffer, Fault> {
        #[cfg(feature = "counters")]
        let _phase = storage::Phase::enter("page rows");
        let mutation = self.state.mutation;
        let mut id = String::new();
        for document in rows.iter().filter(|document| mutation || document.stored) {
            let id = document
                .id(&mut id)
                .map_err(|refusal| page_fault(&refusal))?;
            self.state.tracker.doc(&def.name, id);
        }
        let mut rows = Buffer::adopt(rows);
        Self::hand(def, &mut rows)?;
        self.place(&def.name, &rows)?;
        Ok(rows)
    }

    /// docs/spec/runtime/dispatch.yaml, Streamed
    #[inline(never)]
    pub(super) fn count_rows(&mut self, argument: &Value) -> Result<Value, Fault> {
        let table = text(argument, "table").unwrap_or("");
        let def = self.def(table)?;
        self.view(&def)?;
        self.state.tracker.table(&def.name);
        self.state.tracker.foreign = true;
        // docs/spec/mutations/online.yaml, Crossed
        self.state.tracker.unvouched |= def.placement == storage::TablePlacement::Replicated;
        let mut total = self
            .env
            .store
            .doc()
            .count()
            .read(&def.name)
            .map_err(authored)?;
        if self.state.mutation {
            total += self.env.store.run().delta(&def.name).map_err(authored)?;
        }
        Ok(Value::Float64(total as f64))
    }

    /// docs/spec/runtime/dispatch.yaml, Searched; docs/spec/search/consistency.yaml, Watch
    fn fetch_search(&mut self, stream: &mut Stream) -> Result<(), Fault> {
        let limit = stream.limit.unwrap_or(usize::MAX);
        let want = stream
            .hint
            .min(limit.saturating_sub(stream.emitted))
            .clamp(1, Limits::SEARCH_RESULTS);
        let held = stream
            .search
            .as_mut()
            .and_then(|search| search.inputs.take());
        let mut inputs = match held {
            Some(inputs) => inputs,
            None => self.search_inputs(stream)?,
        };
        let Some(search) = stream.search.as_mut() else {
            return Ok(());
        };
        let spec = SearchSpec {
            table: stream.def.name.clone(),
            index: search.index.clone(),
            query: search.query.clone(),
            filters: std::mem::take(&mut inputs.filters),
            filter_values: Some(&inputs.values),
            staged: inputs
                .staged
                .iter()
                .map(|(id, time, bytes)| storage::SearchRow {
                    id: id.clone(),
                    creation_time: *time,
                    fields: bytes,
                })
                .collect(),
            deleted: std::mem::take(&mut inputs.deleted),
            after: search.after.take(),
            until: search.until.clone(),
        };
        let ranked = self
            .env
            .store
            .doc()
            .search()
            .read(&spec, want)
            .map_err(authored)?;
        let stood = spec.after;
        inputs.filters = spec.filters;
        inputs.deleted = spec.deleted;
        self.state.tracker.table(&stream.def.name);
        self.state.tracker.read_range(false);
        let rows = Self::ranked_rows(&ranked, &inputs.staged, want)?;
        search.inputs = Some(inputs);
        let examined = want.min(ranked.hits.len());
        search.after = examined
            .checked_sub(1)
            .and_then(|last| ranked.hits.get(last))
            .cloned()
            .or(stood);
        let mut kept = Buffer::default();
        for (document, bytes) in rows {
            let size = self.measure(&stream.def, &document)?;
            let id = document
                .get("_id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            self.state
                .meter
                .point(&stream.def.name, &id)
                .map_err(authored)?;
            self.state
                .meter
                .read(&stream.def.name, size)
                .map_err(authored)?;
            self.state.tracker.doc(&stream.def.name, &id);
            let passes = stream
                .filters
                .iter()
                .all(|filter| filter.passes(&document).unwrap_or(false));
            if !passes {
                continue;
            }
            match bytes {
                Some(bytes) => kept.row(bytes),
                None => kept.row(&Value::Object(document).encode()),
            }
        }
        Self::hand(&stream.def, &mut kept)?;
        self.place(&stream.def.name, &kept)?;
        stream.emitted += kept.len();
        stream.buffer.append(kept);
        let ended = ranked.hits.len() <= want;
        if ended || stream.emitted >= limit {
            if !ended || !ranked.capped || search.resumed || stream.emitted >= limit {
                stream.exhausted = true;
            } else {
                return Err(scanned_too_many());
            }
        }
        stream.hint = stream.hint.saturating_mul(2);
        Ok(())
    }

    /// docs/spec/runtime/dispatch.yaml, Searched
    fn ranked_rows<'r>(
        ranked: &'r storage::SearchRanked,
        staged: &[(String, f64, Vec<u8>)],
        want: usize,
    ) -> Result<Vec<Ranked<'r>>, Fault> {
        let mut stored = ranked.rows.iter();
        let mut overlay: rustc_hash::FxHashMap<&str, (f64, &[u8])> =
            rustc_hash::FxHashMap::default();
        for (id, time, bytes) in staged {
            overlay.insert(id, (*time, bytes.as_slice()));
        }
        let mut rows = Vec::new();
        for hit in ranked.hits.iter().take(want) {
            if let Some((time, bytes)) = overlay.remove(hit.id.as_str())
                && let Ok(Value::Object(mut fields)) = Value::decode(bytes)
            {
                fields.insert("_id", Value::String(hit.id.clone()));
                fields.insert("_creationTime", Value::Float64(time));
                rows.push((fields, None));
                continue;
            }
            let Some(document) = stored.next() else {
                continue;
            };
            match Value::decode(document.bytes).map_err(|refusal| page_fault(&refusal))? {
                Value::Object(fields) => rows.push((fields, Some(document.bytes))),
                _ => {
                    return Err(page_fault(
                        &value::Reader::new(document.bytes).refusal_at(0, "a document"),
                    ));
                }
            }
        }
        Ok(rows)
    }

    /// docs/spec/runtime/dispatch.yaml, Searched
    fn search_inputs(&self, stream: &Stream) -> Result<SearchInputs, Fault> {
        let mut inputs = SearchInputs {
            filters: Vec::new(),
            values: Vec::new(),
            staged: Vec::new(),
            deleted: Vec::new(),
        };
        let Some(search) = &stream.search else {
            return Ok(inputs);
        };
        let mut values = Object::new();
        for (at, (field, held)) in search.filters.iter().enumerate() {
            inputs.filters.push(field.clone());
            values.insert(format!("f{at}"), held.clone());
        }
        inputs.values = Value::Object(values).encode();
        if self.state.mutation {
            let overlay = self
                .env
                .store
                .run()
                .overlay(&stream.def.name)
                .map_err(authored)?;
            for row in overlay.rows {
                inputs.staged.push((
                    row.id,
                    row.creation_time,
                    Value::Object(row.fields).encode(),
                ));
            }
            inputs.deleted = overlay.deleted;
            inputs.staged.sort_unstable_by(|a, b| a.0.cmp(&b.0));
            inputs.deleted.sort_unstable();
        }
        Ok(inputs)
    }

    /// docs/spec/runtime/dispatch.yaml, Cursored
    /// docs/spec/queries/pagination.yaml, Paginated
    #[expect(
        clippy::too_many_lines,
        reason = "one pass from cursor to answer, its steps in Convex's order"
    )]
    #[inline(never)]
    pub(super) fn page(
        &mut self,
        argument: &Value,
    ) -> Result<(Vec<u8>, Option<runtime::Handed>), Fault> {
        #[cfg(feature = "counters")]
        let _phase = storage::Phase::enter("page");
        let arguments =
            |reason: String| invalid(&format!("Invalid arguments for `queryPage`: {reason}"));
        for name in ["cursor", "endCursor"] {
            if let Some(held) = given(argument, name).filter(|held| held.as_str().is_none()) {
                return Err(arguments(format!(
                    "invalid type: {}, expected a string",
                    unexpected(held)
                )));
            }
        }
        let size = match argument.get("pageSize") {
            Some(Value::Float64(size)) if *size < 0.0 => {
                return Err(invalid(&format!(
                    "`options.numItems` must be a positive number. Received `{}`.",
                    storage::json::numeral(*size)
                )));
            }
            None => {
                return Err(invalid(
                    "`options.numItems` must be a positive number. Received `undefined`.",
                ));
            }
            held => sized(held)
                .map_err(arguments)?
                .ok_or_else(|| arguments("invalid type: null, expected usize".to_owned()))?,
        };
        let rows = sized(argument.get("maximumRowsRead")).map_err(arguments)?;
        let bytes = sized(argument.get("maximumBytesRead")).map_err(arguments)?;
        let query = argument
            .get("query")
            .ok_or_else(|| invalid("a page names its query"))?;
        let mut stream = self.source(query)?;
        if size == 0 {
            return Err(invalid("Must request at least 1 document while paginating"));
        }
        if self.state.meter.limited() && size > Limits::DOCUMENTS_READ {
            return Err(invalid(&format!("Requested too many items: {size}")));
        }
        if rows == Some(0) || bytes == Some(0) {
            return Err(invalid(
                "maximumRowsRead and maximumBytesRead must be greater than 0",
            ));
        }
        let options = Options { rows, bytes };
        if self.state.spent() {
            return Err(invalid(
                "This query function ran multiple paginated queries. Convex only supports a single paginated query in each query function.",
            ));
        }
        self.state.spend();
        if stream.search.is_some() {
            return self.page_search(&mut stream, argument, size, options);
        }
        let fields = order_fields(&stream.index_fields);
        let scope = cursor::scope("query", &signature(&stream));
        let pins = self.state.pins.clone();
        let journal = Pinned { pins: &pins };
        let mut answer = Answer::open(
            given(argument, "cursor").and_then(Value::as_str),
            given(argument, "endCursor").and_then(Value::as_str),
            &scope,
            &journal,
        )
        .map_err(|message| invalid(&message))?;
        let equal: Vec<ColValue> = stream
            .bounds
            .iter()
            .map_while(|bound| match bound {
                Bound::Eq { value } => Some(value.clone()),
                Bound::Range { .. } => None,
            })
            .collect();
        // docs/spec/runtime/dispatch.yaml, Copied
        answer.start = answer
            .start
            .map(|start| start.named(&scope, &fields, &equal));
        if let Some(end) = answer.end.take() {
            let named = end.scope.is_none();
            let end = end.named(&scope, &fields, &equal);
            if named {
                answer.end_cursor = Some(end.encode());
            }
            answer.end = Some(end);
        }
        let paged =
            |this: &mut Self, continue_cursor: &str, done: bool, window: Option<(usize, bool)>| {
                let device = this.state.device;
                this.state.tracker.pages.push(super::tracker::Paged {
                    key: answer.key.clone(),
                    continue_cursor: continue_cursor.to_owned(),
                    is_done: done,
                    pinned: answer.pinned(),
                    fields: fields.clone(),
                    equal: equal.clone(),
                    scope: scope.clone(),
                    window,
                    split: super::state::Split {
                        status: pins.split.status.clone().filter(|_| !device),
                        cursor: None,
                    },
                });
            };
        if answer.start.as_ref().is_some_and(Cursor::is_end) {
            let continue_cursor = answer
                .end_cursor
                .clone()
                .unwrap_or_else(|| Answer::provisional(&scope, &answer.key));
            paged(self, &continue_cursor, true, None);
            return Ok(page_answer(
                &Buffer::default(),
                true,
                &continue_cursor,
                None,
                None,
            ));
        }
        // docs/spec/sync/pages.yaml, Stand
        let unplaced = answer.start.as_ref().is_some_and(Cursor::is_unplaced)
            || answer
                .end
                .as_ref()
                .is_some_and(|end| end.is_start() || end.is_unplaced());
        if unplaced {
            let continue_cursor = answer
                .end_cursor
                .clone()
                .unwrap_or_else(|| Answer::provisional(&scope, &answer.key));
            paged(self, &continue_cursor, false, None);
            return Ok(page_answer(
                &Buffer::default(),
                false,
                &continue_cursor,
                None,
                None,
            ));
        }
        let after = match answer.start.as_ref().filter(|start| !start.is_start()) {
            None => None,
            Some(start) => {
                let next = nearest(&stream, &pins.from);
                Some(self.standing(&stream, start, next, &fields)?)
            }
        };
        let end_key = match &answer.end {
            Some(end) if !end.is_end() => {
                let next = nearest(&stream, &pins.bounds);
                Some(self.standing(&stream, end, next, &fields)?)
            }
            _ => None,
        };
        self.track(&stream, true);
        stream.after.clone_from(&after);
        let take = if answer.end.is_none() {
            size.min(stream.limit.unwrap_or(usize::MAX))
        } else {
            stream.limit.unwrap_or(usize::MAX)
        };
        let whole = answer.end.is_some() && stream.limit.is_none();
        let proves = self.meet(&stream.def, whole)?;
        let mut plan = self.plan_of(&stream, take)?;
        let (rows, bytes) = self.state.meter.paged_residual();
        plan.budget = Budget { rows, bytes };
        plan.page = Some(PageLimits {
            rows: options.rows,
            bytes: options.bytes,
            pinned: answer.end.is_some(),
        });
        plan.end.clone_from(&end_key);
        let read = if stream.limit == Some(0) {
            None
        } else {
            #[cfg(feature = "counters")]
            let _read = storage::Phase::enter("page plan read");
            let read = self.env.store.doc().plan().read(&plan);
            Some(read.map_err(|error| self.unread(&stream.def, error))?)
        };
        let (rows, last_key, last, middle, cut, exhausted, scanned) = match read {
            None => (Buffer::default(), None, None, None, false, true, (0, 0)),
            Some(mut read) => {
                self.state
                    .meter
                    .paged(&stream.def.name, read.read, read.bytes)
                    .map_err(authored)?;
                self.state.tracker.read_range(stream.index.is_some());
                for field in &read.disclosed {
                    self.state.tracker.read(&stream.def.name, field);
                }
                self.state
                    .tracker
                    .unnamed(std::mem::take(&mut read.unnamed));
                let last_key = match (read.cut, read.rows.iter().last()) {
                    (false, Some(row)) => {
                        Some(key_in(row.bytes, &fields).map_err(|refusal| page_fault(&refusal))?)
                    }
                    _ => None,
                };
                (
                    self.read_rows(&stream.def, read.rows)?,
                    last_key,
                    read.last,
                    read.middle,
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
                .map_err(authored)?;
            self.walk(&stream, interval, (!cut).then_some(interval), proves)?;
        }
        let window = (self.state.tracker.windows(), stream.order == Order::Desc);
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
        let returned = rows.len();
        let kept_key = if cut { last } else { last_key };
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
        let status = options.status(
            self.state.meter.limited(),
            cut,
            scanned.0,
            scanned.1,
            returned,
        );
        paged(self, &continue_cursor, done, Some(window));
        // docs/spec/sync/pages.yaml, Sealed
        let split = if self.state.device {
            entries(middle).map(|position| Cursor::at(&scope, position).encode())
        } else {
            pins.split
                .cursor
                .as_deref()
                .zip(self.state.tracker.pages.last())
                .and_then(|(split, read)| read.split_at(split))
                .map(|at| at.encode())
        };
        if let Some(read) = self.state.tracker.pages.last_mut() {
            read.split.cursor.clone_from(&split);
            if self.state.device || cut {
                read.split.status = status.map(str::to_owned);
            }
        }
        #[cfg(feature = "counters")]
        let _answer = storage::Phase::enter("page answer");
        Ok(page_answer(
            &rows,
            done,
            &continue_cursor,
            split.as_deref(),
            status,
        ))
    }

    /// docs/spec/runtime/dispatch.yaml, Cursored
    fn standing(
        &mut self,
        stream: &Stream,
        cursor: &Cursor,
        next: Option<Vec<ColValue>>,
        fields: &[String],
    ) -> Result<Vec<ColValue>, Fault> {
        #[cfg(feature = "counters")]
        let _phase = storage::Phase::enter("page standing");
        // docs/spec/sync/pages.yaml, Stand
        let next = next.filter(|_| !cursor.past.is_empty());
        for hosted in cursor.past.iter().rev() {
            let Some(id) = value::RowId::decode(hosted) else {
                continue;
            };
            let Some(local) = self.mapped(&stream.def.name, id)? else {
                continue;
            };
            self.state.tracker.doc(&stream.def.name, &local);
            let Some(current) = self.current(&stream.def, &local, fields)? else {
                continue;
            };
            if let Some(sent) =
                self.sent(stream, (cursor, next.as_deref()), &local, current, fields)?
            {
                return Ok(sent);
            }
        }
        stood(cursor.key().unwrap_or_default(), fields, &mut |id| {
            let filed = match value::RowId::decode(id) {
                Some(row) => self.mapped(&stream.def.name, row)?,
                None => None,
            };
            self.current(&stream.def, filed.as_deref().unwrap_or(id), fields)
        })
    }

    /// docs/spec/runtime/dispatch.yaml, Cursored
    fn current(
        &mut self,
        def: &TableDef,
        id: &str,
        fields: &[String],
    ) -> Result<Option<Vec<ColValue>>, Fault> {
        let Some((row, _)) = self
            .env
            .store
            .doc()
            .row(&def.name, id)
            .map_err(|error| self.unread(def, error))?
        else {
            return Ok(None);
        };
        key_in(&row, fields)
            .map(Some)
            .map_err(|refusal| page_fault(&refusal))
    }

    /// docs/spec/sync/pages.yaml, Stand
    fn sent(
        &self,
        stream: &Stream,
        (cursor, next): (&Cursor, Option<&[ColValue]>),
        local: &str,
        current: Vec<ColValue>,
        fields: &[String],
    ) -> Result<Option<Vec<ColValue>>, Fault> {
        let Some(Value::Object(base)) = self
            .env
            .store
            .remote()
            .doc()
            .base(&stream.def.name, local)
            .map_err(authored)?
        else {
            return Ok(None);
        };
        let sent: Vec<ColValue> = fields
            .iter()
            .zip(current.into_iter().zip(key_of(&base, fields)))
            .map(|(field, (now, sent))| if field == "_id" { now } else { sent })
            .collect();
        let inside = stream
            .bounds
            .iter()
            .zip(&sent)
            .all(|(bound, held)| bound.holds(held));
        let past = cursor
            .key()
            .is_none_or(|stand| compare_keys(&sent, &stand, stream.order) == Ordering::Greater);
        let before =
            next.is_none_or(|next| compare_keys(&sent, next, stream.order) == Ordering::Less);
        Ok((inside && past && before).then_some(sent))
    }

    /// docs/spec/runtime/dispatch.yaml, Tracked
    fn track_window(
        &mut self,
        stream: &Stream,
        fields: &[String],
        after: Option<&Vec<ColValue>>,
        cut: Option<Vec<ColValue>>,
    ) {
        // docs/spec/queries/pagination.yaml, Reached
        self.state.tracker.range(
            &stream.def.name,
            stream.index.as_deref().unwrap_or(CREATION_INDEX),
            fields.to_vec(),
            between(stream, after, cut),
            Match {
                fields: stream.index_fields.clone(),
                bounds: stream.bounds.clone(),
            },
        );
    }

    /// docs/spec/runtime/dispatch.yaml, Searched
    fn page_search(
        &mut self,
        stream: &mut Stream,
        argument: &Value,
        size: usize,
        options: Options,
    ) -> Result<(Vec<u8>, Option<runtime::Handed>), Fault> {
        let scope = cursor::scope("query", &signature(stream));
        let pins = self.state.pins.clone();
        let journal = Pinned { pins: &pins };
        let answer = Answer::open(
            given(argument, "cursor").and_then(Value::as_str),
            given(argument, "endCursor").and_then(Value::as_str),
            &scope,
            &journal,
        )
        .map_err(|message| invalid(&message))?;
        let _ = options;
        if answer.start.as_ref().is_some_and(Cursor::is_end) {
            let continue_cursor = answer
                .end_cursor
                .clone()
                .unwrap_or_else(|| Answer::provisional(&scope, &answer.key));
            return Ok(page_answer(
                &Buffer::default(),
                true,
                &continue_cursor,
                None,
                None,
            ));
        }
        // docs/spec/search/rank.yaml, Cursor
        let [after, until] = [answer.start.as_ref(), answer.end.as_ref()].map(|cursor| {
            cursor
                .and_then(Cursor::key)
                .map(|key| stand(key).ok_or_else(|| invalid("Failed to parse cursor")))
                .transpose()
        });
        let (after, until) = (after?, until?);
        if let Some(search) = stream.search.as_mut() {
            // docs/spec/search/rank.yaml, Candidates
            search.resumed = after.is_some();
            search.after = after;
            search.until = until;
        }
        // docs/spec/queries/pagination.yaml, Pass
        if !answer.pinned() {
            stream.limit = Some(stream.limit.unwrap_or(usize::MAX).min(size));
        }
        stream.hint = usize::MAX;
        while !stream.exhausted && stream.limit != Some(0) {
            self.fetch(stream)?;
        }
        let rows = &stream.buffer;
        let exhausted = answer.pinned() || rows.len() < size;
        let last = stream
            .search
            .as_ref()
            .and_then(|search| search.after.as_ref());
        let continue_cursor = match last.filter(|_| !exhausted) {
            None => Answer::provisional(&scope, &answer.key),
            Some(last) => Cursor::at(
                &scope,
                vec![
                    ("$score".to_owned(), ColValue::Real(f64::from(last.score))),
                    (
                        "_creationTime".to_owned(),
                        ColValue::Real(last.creation_time),
                    ),
                    ("_id".to_owned(), ColValue::Text(last.id.clone())),
                ],
            )
            .encode(),
        };
        Ok(page_answer(
            rows,
            answer.is_done(exhausted),
            &answer.end_cursor.unwrap_or(continue_cursor),
            None,
            None,
        ))
    }

    /// docs/spec/runtime/dispatch.yaml, Systems
    fn fetch_system(&mut self, stream: &mut Stream) -> Result<(), Fault> {
        let limit = stream.limit.unwrap_or(usize::MAX);
        let take = stream.hint.min(limit - stream.emitted).max(1);
        let fields = order_fields(&stream.index_fields);
        let mut read = std::mem::take(&mut stream.system_read);
        let outcome = self.system_emit(stream, &mut read, &fields, take);
        let done = read.walked
            && read.ahead.is_empty()
            && read.staged.as_ref().is_none_or(VecDeque::is_empty);
        stream.system_read = read;
        outcome?;
        if done || stream.emitted >= limit {
            stream.exhausted = true;
        }
        Ok(())
    }

    /// docs/spec/runtime/dispatch.yaml, Systems
    fn system_emit(
        &mut self,
        stream: &mut Stream,
        read: &mut SystemRead,
        fields: &[String],
        take: usize,
    ) -> Result<(), Fault> {
        if read.staged.is_none() {
            read.staged = Some(self.system_staged(stream, fields));
            Self::system_seek(stream, read);
        }
        for _ in 0..take {
            if read.ahead.is_empty() && !read.walked {
                self.system_walk(stream, read, take)?;
            }
            let staged = read.staged.as_mut();
            let ahead_first = match (read.ahead.front(), staged.as_ref().and_then(|s| s.front())) {
                (None, None) => break,
                (Some(_), None) => true,
                (None, Some(_)) => false,
                (Some(a), Some(b)) => {
                    compare_keys(
                        &key_of(&a.document, fields),
                        &key_of(&b.document, fields),
                        stream.order,
                    ) != Ordering::Greater
                }
            };
            let row = if ahead_first {
                read.ahead.pop_front()
            } else {
                staged.and_then(VecDeque::pop_front)
            };
            let Some(row) = row else { break };
            stream.buffer.row(&row.bytes);
            stream.emitted += 1;
        }
        Ok(())
    }

    /// docs/spec/runtime/dispatch.yaml, Systems
    fn admits(stream: &Stream, document: &Object) -> bool {
        matches_bounds(document, &stream.index_fields, &stream.bounds)
            && stream
                .filters
                .iter()
                .all(|filter| filter.passes(document).unwrap_or(false))
    }

    /// docs/spec/runtime/dispatch.yaml, Systems; docs/spec/storage/reads.md, System
    fn system_seek(stream: &Stream, read: &mut SystemRead) {
        let (Some((edge, inclusive)), _) = ends(stream) else {
            return;
        };
        let created = stream.index_fields.first().map(String::as_str) != Some("_id");
        let ascending = stream.order == Order::Asc;
        match (created, edge) {
            (true, ColValue::Real(time)) if !time.is_nan() => {
                let time = match (ascending, inclusive) {
                    (true, true) => time.ceil(),
                    (true, false) => time.floor() + 1.0,
                    (false, true) => time.floor(),
                    (false, false) => time.ceil() - 1.0,
                };
                read.time = Some(time as i64);
                read.inclusive = true;
            }
            (false, ColValue::Text(id)) => {
                read.id = Some(id.clone());
                read.inclusive = inclusive;
            }
            (_, edge) => {
                let row = if created {
                    ColValue::Real(0.0)
                } else {
                    ColValue::Text(String::new())
                };
                read.walked = match edge.compare(&row) {
                    Ordering::Greater => ascending,
                    _ => !ascending,
                };
            }
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Systems
    fn system_taken(stream: &Stream, written: Written, read: &mut SystemRead) -> bool {
        if Self::system_beyond(stream, &written.document) {
            return true;
        }
        if Self::admits(stream, &written.document) {
            read.ahead.push_back(written);
        }
        false
    }

    /// docs/spec/runtime/dispatch.yaml, Systems
    fn system_beyond(stream: &Stream, document: &Object) -> bool {
        let (_, Some((edge, inclusive))) = ends(stream) else {
            return false;
        };
        let Some(held) = stream
            .index_fields
            .first()
            .map(|field| ColValue::of(at(document, field)))
        else {
            return false;
        };
        match (held.compare(edge), stream.order) {
            (Ordering::Greater, Order::Asc) | (Ordering::Less, Order::Desc) => true,
            (Ordering::Equal, _) => !inclusive,
            _ => false,
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Systems
    fn system_staged(&self, stream: &Stream, fields: &[String]) -> VecDeque<Written> {
        let effects = &self.state.effects;
        let rows: Vec<Vec<u8>> = match stream.def.name.as_str() {
            "_scheduled_functions" => effects
                .schedules
                .iter()
                .map(|job| self.job_row(job))
                .collect(),
            "_storage" => effects
                .files
                .iter()
                .filter(|(file, _)| !effects.deletes.contains(&file.storage_id))
                .filter_map(|(file, _)| file_row(file))
                .collect(),
            _ => Vec::new(),
        };
        let mut staged: Vec<Written> = rows
            .into_iter()
            .filter_map(Written::decode)
            .filter(|written| Self::admits(stream, &written.document))
            .collect();
        staged.sort_by(|a, b| {
            compare_keys(
                &key_of(&a.document, fields),
                &key_of(&b.document, fields),
                stream.order,
            )
        });
        staged.into()
    }

    /// docs/spec/runtime/dispatch.yaml, Systems
    fn system_walk(
        &mut self,
        stream: &Stream,
        read: &mut SystemRead,
        take: usize,
    ) -> Result<(), Fault> {
        let created = stream.index_fields.first().map(String::as_str) != Some("_id");
        while read.ahead.is_empty() && !read.walked {
            let walk = storage::Walk {
                created,
                order: stream.order,
                limit: take,
                time: read.time,
                id: read.id.as_deref(),
                inclusive: read.inclusive,
            };
            let mut at = None;
            let mut count = 0;
            let mut beyond = false;
            match stream.def.name.as_str() {
                "_storage" => {
                    for file in self.env.store.file().page(&walk).map_err(authored)? {
                        count += 1;
                        at = file
                            .created_time
                            .map(|time| (time, file.storage_id.clone()));
                        if self.state.effects.deletes.contains(&file.storage_id) {
                            continue;
                        }
                        let Some(written) = file_row(&file).and_then(Written::decode) else {
                            continue;
                        };
                        if Self::system_taken(stream, written, read) {
                            beyond = true;
                            break;
                        }
                    }
                }
                "_scheduled_functions" => {
                    for job in self.env.store.schedule().page(&walk).map_err(authored)? {
                        count += 1;
                        at = Some((job.created_time, job.job_id.clone()));
                        let Some(written) = Written::decode(self.job_row(&job)) else {
                            continue;
                        };
                        if Self::system_taken(stream, written, read) {
                            beyond = true;
                            break;
                        }
                    }
                }
                table => return Err(unknown_table(table)),
            }
            read.walked = beyond || count < take;
            if let Some((time, id)) = at {
                read.time = Some(time);
                read.id = Some(id);
                read.inclusive = false;
            }
        }
        Ok(())
    }

    pub(super) fn system_get(&mut self, table: Option<&str>, id: &str) -> Result<Vec<u8>, Fault> {
        #[cfg(feature = "counters")]
        let _phase = storage::Phase::enter("system get");
        let named_id = value::RowId::decode(id);
        let named = table.or_else(|| named_id.and_then(value::RowId::table));
        if let Some(table) = named
            && !system(table)
        {
            return Err(invalid("User tables cannot be accessed with db.system."));
        }
        let (both, one);
        let candidates: &[&str] = if let Some(held) = named {
            one = [held];
            &one
        } else {
            both = ["_storage", "_scheduled_functions"];
            &both
        };
        for &candidate in candidates {
            let (filing, mapped);
            let local: &str = match named_id {
                Some(minted @ value::RowId::Minted { table: owner, .. }) => {
                    filing = self
                        .env
                        .store
                        .id()
                        .resolve(owner, minted)
                        .map_err(authored)?;
                    filing.id()
                }
                Some(hosted) => {
                    let Some(local) = self.mapped(candidate, hosted)? else {
                        // docs/spec/files/reads.yaml, Uninstalled
                        if candidate == "_storage" {
                            if !self.state.mutation {
                                self.state.tracker.doc(candidate, id);
                            }
                            self.unfiled(id, id)?;
                        }
                        continue;
                    };
                    mapped = local;
                    &mapped
                }
                None => continue,
            };
            if !self.state.mutation {
                self.state.tracker.doc(system_key(candidate), local);
            }
            self.state.meter.point(candidate, local).map_err(authored)?;
            if let Some(row) = self.system_row(candidate, local)? {
                if candidate == JOBS {
                    self.state.meter.arguments(local).map_err(authored)?;
                }
                return Ok(row);
            }
            if candidate == "_storage" {
                self.unfiled(local, id)?;
            }
        }
        Ok(vec![Tag::NULL])
    }

    /// docs/spec/runtime/dispatch.yaml, Systems
    fn system_row(&self, table: &str, local: &str) -> Result<Option<Vec<u8>>, Fault> {
        Ok(match table {
            "_storage" if self.state.effects.deletes.contains(local) => None,
            "_storage" => match self.state.effects.files.get(local) {
                Some((file, _)) => file_row(file),
                None => self
                    .env
                    .store
                    .file()
                    .read(local)
                    .map_err(authored)?
                    .as_ref()
                    .and_then(file_row),
            },
            "_scheduled_functions" => match self.state.effects.schedules.get(local) {
                Some(job) => Some(self.job_row(job)),
                None => self
                    .env
                    .store
                    .schedule()
                    .read(local)
                    .map_err(authored)?
                    .map(|job| self.job_row(&job)),
            },
            _ => return Err(unknown_table(table)),
        })
    }

    /// docs/spec/runtime/dispatch.yaml, Systems
    fn job_row(&self, job: &storage::ScheduledJob) -> Vec<u8> {
        let canceled = self.state.effects.cancels.get(&job.job_id);
        let (state, updated) = match canceled {
            Some(cancel) if job.state == storage::ScheduledState::Pending => {
                ("canceled", cancel.now_ms)
            }
            _ => (state_name(job.state), job.updated_time),
        };
        let settled = matches!(state, "success" | "failed" | "canceled");
        let failed = (state == "failed").then(|| job.error.as_deref().unwrap_or_default());
        let path = super::registry::path(&job.name);
        let write = |out: &mut Writer| {
            out.byte(Tag::OBJECT);
            out.count(6 + usize::from(settled));
            out.str("_creationTime");
            Value::Float64(job.created_time as f64).write(out);
            out.str("_id");
            string(out, &job.job_id);
            out.str("args");
            out.byte(Tag::ARRAY);
            out.count(1);
            job.args.write(out);
            if settled {
                out.str("completedTime");
                Value::Float64(updated as f64).write(out);
            }
            out.str("name");
            out.byte(Tag::STRING);
            out.count(path.iter().map(|part| part.len()).sum());
            for part in path {
                out.raw(part.as_bytes());
            }
            out.str("scheduledTime");
            Value::Float64(job.due_time as f64).write(out);
            out.str("state");
            out.byte(Tag::OBJECT);
            out.count(1 + usize::from(failed.is_some()));
            if let Some(error) = failed {
                out.str("error");
                string(out, error);
            }
            out.str("kind");
            string(out, state);
        };
        written(&write)
    }
}

/// docs/spec/runtime/dispatch.yaml, Systems
pub(super) struct Written {
    document: Object,
    bytes: Vec<u8>,
}

impl Written {
    fn decode(bytes: Vec<u8>) -> Option<Self> {
        match Value::decode(&bytes).ok()? {
            Value::Object(document) => Some(Self { document, bytes }),
            _ => None,
        }
    }
}

/// docs/spec/runtime/dispatch.yaml, Systems
fn written(write: &dyn Fn(&mut Writer)) -> Vec<u8> {
    let mut measure = Writer::measure();
    write(&mut measure);
    let mut out = Writer::with_capacity(measure.size());
    write(&mut out);
    out.finish()
}

/// docs/spec/runtime/dispatch.yaml, Systems
fn string(out: &mut Writer, text: &str) {
    if let Some(id) = Minted::decode(text) {
        id.write(out);
    } else {
        out.byte(Tag::STRING);
        out.str(text);
    }
}

fn state_name(state: storage::ScheduledState) -> &'static str {
    match state {
        storage::ScheduledState::Pending => "pending",
        storage::ScheduledState::InProgress { .. } => "inProgress",
        storage::ScheduledState::Complete => "success",
        storage::ScheduledState::Failed => "failed",
        storage::ScheduledState::Canceled => "canceled",
    }
}

fn sha256_base64(hex: &str) -> String {
    use base64::Engine as _;
    value::Hex::decode(hex).map_or_else(String::new, |bytes| {
        base64::engine::general_purpose::STANDARD.encode(bytes)
    })
}

/// docs/spec/runtime/dispatch.yaml, Systems
fn system_key(table: &str) -> &str {
    if table == "_scheduled_functions" {
        "_scheduled_jobs"
    } else {
        table
    }
}

/// docs/spec/search/rank.yaml, Cursor
#[expect(
    clippy::cast_possible_truncation,
    reason = "the cursor wrote an f32 score as f64, which narrows back exactly"
)]
fn stand(key: Vec<ColValue>) -> Option<storage::SearchHit> {
    match <[ColValue; 3]>::try_from(key).ok()? {
        [
            ColValue::Real(score),
            ColValue::Real(creation_time),
            ColValue::Text(id),
        ] => Some(storage::SearchHit {
            id,
            score: score as f32,
            creation_time,
        }),
        _ => None,
    }
}

/// docs/spec/runtime/dispatch.yaml, Cursored
fn page_answer(
    rows: &Buffer,
    done: bool,
    continue_cursor: &str,
    split: Option<&str>,
    status: Option<&'static str>,
) -> (Vec<u8>, Option<runtime::Handed>) {
    let text = |out: &mut Writer, text: Option<&str>| match text {
        Some(text) => {
            out.byte(Tag::STRING);
            out.str(text);
        }
        None => out.byte(Tag::NULL),
    };
    let write = |out: &mut Writer| {
        out.byte(Tag::OBJECT);
        out.count(5);
        out.str("continueCursor");
        text(out, Some(continue_cursor));
        out.str("isDone");
        out.byte(if done { Tag::TRUE } else { Tag::FALSE });
        out.str("page");
        rows.write_rows(out);
        out.str("pageStatus");
        text(out, status);
        out.str("splitCursor");
        text(out, split);
    };
    let mut measure = Writer::measure();
    write(&mut measure);
    let mut out = Writer::with_capacity(measure.size());
    write(&mut out);
    (out.finish(), rows.handing())
}

/// docs/spec/runtime/dispatch.yaml, Tracked, Ends
type Edge<'a> = Option<(&'a ColValue, bool)>;

/// docs/spec/runtime/dispatch.yaml, Tracked, Ends
fn ends(stream: &Stream) -> (Edge<'_>, Edge<'_>) {
    let (lower, upper) = match stream.bounds.first() {
        Some(Bound::Eq { value }) => (Some((value, true)), Some((value, true))),
        Some(Bound::Range {
            lower,
            lower_inclusive,
            upper,
            upper_inclusive,
        }) => (
            lower.as_ref().map(|key| (key, *lower_inclusive)),
            upper.as_ref().map(|key| (key, *upper_inclusive)),
        ),
        None => (None, None),
    };
    match stream.order {
        Order::Asc => (lower, upper),
        Order::Desc => (upper, lower),
    }
}

/// docs/spec/runtime/dispatch.yaml, Tracked, Ends
fn bound_interval(bounds: &[Bound]) -> Interval {
    match bounds.first() {
        Some(Bound::Range {
            lower,
            lower_inclusive,
            upper,
            upper_inclusive,
        }) => Interval {
            lower: lower.as_ref().map_or(End::FIRST, |key| End {
                key: vec![key.clone()],
                side: if *lower_inclusive { -1 } else { 1 },
            }),
            upper: upper.as_ref().map_or(End::LAST, |key| End {
                key: vec![key.clone()],
                side: if *upper_inclusive { 1 } else { -1 },
            }),
        },
        _ => Interval::default(),
    }
}

/// docs/spec/runtime/dispatch.yaml, Tracked
fn walked(stream: &Stream, after: Option<&Vec<ColValue>>, exhausted: bool) -> Option<Interval> {
    let last = stream.last.as_ref();
    if !exhausted && last.is_none() {
        return None;
    }
    Some(between(
        stream,
        after,
        if exhausted { None } else { last.cloned() },
    ))
}

/// docs/spec/runtime/dispatch.yaml, Tracked
fn between(
    stream: &Stream,
    start: Option<&Vec<ColValue>>,
    stop: Option<Vec<ColValue>>,
) -> Interval {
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
    let start = start.map(|key| End {
        key: key.clone(),
        side,
    });
    let stop = stop.map(|key| End { key, side });
    if descending {
        Interval {
            lower: stop.unwrap_or(lower),
            upper: start.unwrap_or(upper),
        }
    } else {
        Interval {
            lower: start.unwrap_or(lower),
            upper: stop.unwrap_or(upper),
        }
    }
}

/// docs/spec/runtime/dispatch.yaml, Systems; docs/spec/files/hosted.yaml, Dated
fn file_row(file: &storage::FileMetadata) -> Option<Vec<u8>> {
    let created = file.created_time?;
    let sha256 = sha256_base64(&file.sha256);
    let write = |out: &mut Writer| {
        out.byte(Tag::OBJECT);
        out.count(4 + usize::from(file.content_type.is_some()));
        out.str("_creationTime");
        Value::Float64(created as f64).write(out);
        out.str("_id");
        string(out, &file.storage_id);
        if let Some(content_type) = &file.content_type {
            out.str("contentType");
            string(out, content_type);
        }
        out.str("sha256");
        string(out, &sha256);
        out.str("size");
        Value::Float64(file.size as f64).write(out);
    };
    Some(written(&write))
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unknown_table(table: &str) -> Fault {
    invalid(&format!("unknown table: {table}"))
}

/// docs/spec/runtime/dispatch.yaml, Cursored
fn sized(held: Option<&Value>) -> Result<Option<usize>, String> {
    match held {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Float64(size)) if !size.is_finite() => Ok(None),
        Some(Value::Float64(size)) if size.fract() == 0.0 && *size < 0.0 => Err(format!(
            "invalid value: {}, expected usize",
            unexpected(&Value::Float64(*size))
        )),
        Some(Value::Float64(size)) if size.fract() == 0.0 => Ok(Some(*size as usize)),
        Some(Value::Int64(size)) => usize::try_from(*size)
            .map(Some)
            .map_err(|_| format!("invalid value: integer `{size}`, expected usize")),
        Some(other) => Err(format!(
            "invalid type: {}, expected usize",
            unexpected(other)
        )),
    }
}

/// docs/spec/runtime/dispatch.yaml, Cursored
#[cold]
#[optimize(size)]
#[inline(never)]
fn unexpected(held: &Value) -> String {
    match held {
        Value::Null => "null".to_owned(),
        Value::Float64(number) if number.fract() == 0.0 => format!("integer `{number}`"),
        Value::Float64(number) => format!("floating point `{number}`"),
        Value::Int64(number) => format!("integer `{number}`"),
        Value::Boolean(flag) => format!("boolean `{flag}`"),
        Value::String(text) => format!("string \"{text}\""),
        Value::Array(_) => "sequence".to_owned(),
        Value::Object(_) | Value::Bytes(_) | Value::CommitTs => "map".to_owned(),
    }
}

/// docs/spec/search/rank.yaml, Candidates
#[cold]
#[optimize(size)]
#[inline(never)]
fn scanned_too_many() -> Fault {
    invalid(&format!(
        "Search query scanned too many documents (fetched {}). Consider using a smaller limit, paginating the query, or using a filter field to limit the number of documents pulled from the search index.",
        Limits::SEARCH_RESULTS
    ))
}
