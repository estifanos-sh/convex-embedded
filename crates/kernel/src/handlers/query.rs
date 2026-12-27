//! docs/spec/runtime/dispatch.yaml, Streamed, Port

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;
use std::sync::Arc;

use storage::query::{Expression, FieldPath};
use storage::{Bound, Budget, ColValue, Order, Plan, TableDef, TablePlacement};
use value::{Object, Tag, Value, Writer};

use super::convert::{at, expression};
use super::meter::{End, Interval, Proves};
use super::page::measured;
use super::search::Search;
use super::session::{Fault, Session, authored, count, invalid, page_fault, system, text};
use super::state::Buffer;
use super::system::SystemRead;
use super::tracker::{Match, ReadWindow, Tracker};

/// docs/spec/runtime/dispatch.yaml, Streamed
const CREATION_INDEX: &str = "by_creation_time";

/// docs/spec/runtime/dispatch.yaml, Streamed
pub(super) fn order_fields(fields: &[String]) -> Vec<String> {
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

/// docs/spec/runtime/dispatch.yaml, Cursored
pub(crate) fn key_in(row: &[u8], fields: &[String]) -> Result<Vec<ColValue>, value::Refusal> {
    if row.first() != Some(&Tag::OBJECT) {
        return Err(value::Reader::new(row).refusal_at(0, "a document"));
    }
    let document = value::Entries::new(row)?;
    fields
        .iter()
        .map(|field| {
            let value = match FieldPath::spelled(field) {
                Ok(path) => encoded_at(document.clone(), path)?
                    .map(Value::decode)
                    .transpose()?,
                Err(_) => None,
            };
            Ok(ColValue::from(value))
        })
        .collect()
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
        match (path.peek(), value.first()) {
            (None, _) => return Ok(Some(value)),
            (Some(_), Some(&Tag::OBJECT)) => fields = value::Entries::new(value)?,
            (Some(_), _) => break,
        }
    }
    Ok(None)
}

/// docs/spec/runtime/dispatch.yaml, Tracked, Ends
pub(super) type Edge<'a> = Option<(&'a ColValue, bool)>;

/// docs/spec/runtime/dispatch.yaml, Streamed
pub(super) struct Selection<'a> {
    pub(super) table: &'a str,
    pub(super) order: Order,
    pub(super) filters: &'a [Expression],
    pub(super) index: Option<&'a Index>,
}

impl<'a> Selection<'a> {
    pub(super) fn fields(&self) -> &'a [String] {
        self.index.map_or(&[], |index| &index.fields)
    }

    pub(super) fn bounds(&self) -> &'a [Bound] {
        self.index.map_or(&[], |index| &index.bounds)
    }

    pub(super) fn index_name(&self) -> &'a str {
        self.index.map_or(CREATION_INDEX, |index| &index.name)
    }

    pub(super) fn matching(&self) -> Match {
        Match {
            fields: self.fields().to_vec(),
            bounds: self.bounds().to_vec(),
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Systems
    pub(super) fn admits(&self, document: &Object) -> bool {
        let fields = self.fields();
        self.bounds().iter().enumerate().all(|(index, bound)| {
            fields
                .get(index)
                .is_some_and(|field| bound.holds(&ColValue::of(at(document, field))))
        }) && self
            .filters
            .iter()
            .all(|filter| filter.passes(document).unwrap_or(false))
    }

    /// docs/spec/runtime/dispatch.yaml, Tracked, Ends
    pub(super) fn ends(&self) -> (Edge<'a>, Edge<'a>) {
        let (lower, upper) = self.bounds().first().map_or((None, None), edges);
        match self.order {
            Order::Asc => (lower, upper),
            Order::Desc => (upper, lower),
        }
    }

    /// docs/spec/sync/pages.yaml, Stand
    pub(super) fn equal(&self) -> Vec<ColValue> {
        self.bounds()
            .iter()
            .map_while(|bound| match bound {
                Bound::Eq { value } => Some(value.clone()),
                Bound::Range { .. } => None,
            })
            .collect()
    }

    /// docs/spec/runtime/dispatch.yaml, Tracked
    pub(super) fn between(
        &self,
        start: Option<&Vec<ColValue>>,
        stop: Option<Vec<ColValue>>,
    ) -> Interval {
        let prefix = self.equal();
        let range = match self.bounds().last() {
            Some(range @ Bound::Range { .. }) => edges(range),
            _ => (None, None),
        };
        let edge = |held: Edge<'_>, outward: i8| {
            let mut key = prefix.clone();
            let side = held.map_or(outward, |(value, inclusive)| {
                key.push(value.clone());
                if inclusive { outward } else { -outward }
            });
            End { key, side }
        };
        let (lower, upper) = (edge(range.0, -1), edge(range.1, 1));
        let side = match self.order {
            Order::Asc => 1,
            Order::Desc => -1,
        };
        let start = start.map(|key| End {
            key: key.clone(),
            side,
        });
        let stop = stop.map(|key| End { key, side });
        let (from, to) = match self.order {
            Order::Asc => (start, stop),
            Order::Desc => (stop, start),
        };
        Interval {
            lower: from.unwrap_or(lower),
            upper: to.unwrap_or(upper),
        }
    }
}

/// docs/spec/runtime/dispatch.yaml, Tracked, Ends
fn edges(bound: &Bound) -> (Edge<'_>, Edge<'_>) {
    match bound {
        Bound::Eq { value } => (Some((value, true)), Some((value, true))),
        Bound::Range {
            lower,
            lower_inclusive,
            upper,
            upper_inclusive,
        } => (
            lower.as_ref().map(|key| (key, *lower_inclusive)),
            upper.as_ref().map(|key| (key, *upper_inclusive)),
        ),
    }
}

/// docs/spec/runtime/dispatch.yaml, Streamed
pub(super) struct Index {
    pub(super) name: String,
    pub(super) fields: Vec<String>,
    pub(super) bounds: Vec<Bound>,
}

/// docs/spec/runtime/dispatch.yaml, Streamed
pub(crate) struct Stream {
    pub(super) head: Head,
    pub(super) source: Box<dyn Source>,
}

/// docs/spec/runtime/dispatch.yaml, Streamed
pub(super) struct Head {
    pub(super) def: Arc<TableDef>,
    pub(super) order: Order,
    pub(super) filters: Vec<Expression>,
    /// docs/spec/queries/watches.yaml, Rebuilt
    pub(super) filtered: String,
    pub(super) limit: Option<usize>,
    pub(super) hint: usize,
    pub(super) buffer: Buffer,
    pub(super) emitted: usize,
    pub(super) exhausted: bool,
}

impl Head {
    pub(super) fn selection<'a>(&'a self, index: Option<&'a Index>) -> Selection<'a> {
        Selection {
            table: &self.def.name,
            order: self.order,
            filters: &self.filters,
            index,
        }
    }
}

/// docs/spec/runtime/dispatch.yaml, Streamed, Searched, Systems
pub(super) trait Source {
    fn index(&self) -> Option<&Index> {
        None
    }

    /// docs/spec/runtime/dispatch.yaml, Cursored
    fn sign(&self, head: &Head, out: &mut String) {
        let selection = head.selection(self.index());
        out.push_str(",\"index\":");
        match selection.index {
            None => out.push_str("null"),
            Some(index) => storage::json::write_text(&index.name, out),
        }
        out.push_str(match head.order {
            Order::Asc => ",\"order\":\"asc\",\"bounds\":[",
            Order::Desc => ",\"order\":\"desc\",\"bounds\":[",
        });
        for (at, bound) in selection.bounds().iter().enumerate() {
            if at > 0 {
                out.push(',');
            }
            match bound {
                Bound::Eq { value } => {
                    out.push_str("[\"eq\",");
                    column(value.value(), out);
                }
                Bound::Range {
                    lower,
                    lower_inclusive,
                    upper,
                    upper_inclusive,
                } => {
                    out.push_str("[\"range\"");
                    for (held, inclusive) in [(lower, lower_inclusive), (upper, upper_inclusive)] {
                        out.push(',');
                        column(held.as_ref().and_then(ColValue::value), out);
                        out.push_str(match (held, inclusive) {
                            (None, _) => ",null",
                            (Some(_), true) => ",true",
                            (Some(_), false) => ",false",
                        });
                    }
                }
            }
            out.push(']');
        }
        out.push_str("]}");
    }

    /// docs/spec/runtime/dispatch.yaml, Tracked
    fn track(&self, _: &Head, _: &mut Tracker) {}

    /// docs/spec/runtime/dispatch.yaml, Tracked, Systems
    fn paged(&self, _: &Head, _: &mut Tracker) {}

    fn fetch(&mut self, session: &mut Session<'_, '_>, head: &mut Head) -> Result<(), Fault>;

    /// docs/spec/queries/watches.yaml, Rebuilt
    fn resume(&mut self) {}

    /// docs/spec/queries/watches.yaml, Rebuilt
    fn give(&mut self, _: Buffer) {}

    /// docs/spec/runtime/dispatch.yaml, Tracked; docs/spec/queries/watches.yaml, Rebuilt
    fn finish(&self, _: &mut Session<'_, '_>, _: &Head, _: Took) -> Result<(), Fault> {
        Ok(())
    }

    /// docs/spec/queries/pagination.yaml, Pass
    fn ranked(&mut self) -> Option<&mut Search> {
        None
    }
}

/// docs/spec/runtime/dispatch.yaml, Streamed
struct Walk {
    index: Option<Index>,
    after: Option<Vec<ColValue>>,
    last: Option<Vec<ColValue>>,
    /// docs/spec/queries/watches.yaml, Rebuilt
    coverage: Option<Coverage>,
}

/// docs/spec/queries/watches.yaml, Rebuilt
struct Coverage {
    proves: Proves,
    given: Buffer,
    before: Option<Vec<ColValue>>,
}

impl Source for Walk {
    fn index(&self) -> Option<&Index> {
        self.index.as_ref()
    }

    /// docs/spec/runtime/dispatch.yaml, Tracked
    fn track(&self, head: &Head, tracker: &mut Tracker) {
        let selection = head.selection(self.index.as_ref());
        let table = selection.table;
        match (selection.bounds().first(), selection.fields().first()) {
            (Some(Bound::Eq { value }), Some(field)) => {
                tracker.scan(table, selection.matching(), field, value);
            }
            (Some(Bound::Range { .. }), _) => tracker.range(ReadWindow {
                table: table.to_owned(),
                index: selection.index_name().to_owned(),
                fields: order_fields(selection.fields()),
                range: selection.between(None, None),
                r#match: selection.matching(),
            }),
            _ => tracker.table(table),
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Streamed
    fn fetch(&mut self, session: &mut Session<'_, '_>, head: &mut Head) -> Result<(), Fault> {
        let whole = head.limit.is_none() && head.hint == usize::MAX;
        let limit = head.limit.unwrap_or(usize::MAX);
        let take = head.hint.min(limit - head.emitted).max(1);
        if self.coverage.is_none() {
            self.coverage = Some(Coverage {
                proves: session.meet(&head.def, whole)?,
                given: Buffer::default(),
                before: None,
            });
        }
        let selection = head.selection(self.index.as_ref());
        let plan = session.plan_of(&head.def, &selection, self.after.clone(), take)?;
        #[cfg(feature = "counters")]
        let read_phase = storage::Phase::enter("page plan read");
        let read = session.env.store.documents().plan(&plan);
        #[cfg(feature = "counters")]
        drop(read_phase);
        let mut answer = read.map_err(|error| session.unread(&head.def, error))?;
        session
            .state
            .meter
            .rows(&head.def.name, answer.read, answer.bytes)
            .map_err(authored)?;
        session.disclosed(&head.def, &answer.disclosed, &mut answer.unnamed);
        let rows = session.read_rows(&head.def, answer.rows)?;
        head.emitted += rows.len();
        head.buffer.append(rows);
        if answer.after.is_some() {
            self.after.clone_from(&answer.after);
        }
        if answer.last.is_some() {
            self.last.clone_from(&answer.last);
        }
        head.exhausted |= answer.exhausted || head.emitted >= limit;
        head.hint = head.hint.saturating_mul(2);
        Ok(())
    }

    fn resume(&mut self) {
        if let Some(coverage) = &mut self.coverage {
            coverage.before.clone_from(&self.last);
        }
    }

    fn give(&mut self, rows: Buffer) {
        if let Some(coverage) = &mut self.coverage {
            coverage.given = rows;
        }
    }

    fn finish(&self, session: &mut Session<'_, '_>, head: &Head, took: Took) -> Result<(), Fault> {
        let selection = head.selection(self.index.as_ref());
        let through =
            |key: Option<Vec<ColValue>>| key.map(|key| selection.between(None, Some(key)));
        let walked = |exhausted: bool| {
            if exhausted {
                Some(selection.between(None, None))
            } else {
                through(self.last.clone())
            }
        };
        let Some(interval) = walked(head.exhausted) else {
            return Ok(());
        };
        session
            .state
            .meter
            .range(selection.table, selection.index_name(), &interval)
            .map_err(authored)?;
        let ended = head.exhausted && head.limit.is_none_or(|limit| head.emitted < limit);
        let Some(interval) = walked(ended) else {
            return Ok(());
        };
        let (before, given, proves) = self
            .coverage
            .as_ref()
            .map_or((None, None, Proves::Nothing), |met| {
                (met.before.as_ref(), Some(&met.given), met.proves)
            });
        let (walk, covers) = match took {
            Took::All => (interval.clone(), Some(interval)),
            Took::Unsaid => (interval, through(before.cloned())),
            Took::Left(unread) => {
                let taken = given
                    .and_then(|given| {
                        let last = given.len().checked_sub(unread + 1)?;
                        given.rows().nth(last)
                    })
                    .map(|row| key_in(row, &order_fields(selection.fields())))
                    .transpose()
                    .map_err(|refusal| page_fault(&refusal))?;
                match through(taken.or_else(|| before.cloned())) {
                    Some(taken) => (taken.clone(), Some(taken)),
                    None => return Ok(()),
                }
            }
        };
        session.walk(head, &selection, &walk, covers.as_ref(), proves);
        Ok(())
    }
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

fn quoted<'f>(fields: impl Iterator<Item = &'f str>) -> String {
    format!("{:?}", fields.collect::<Vec<_>>())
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
        let mut equal: BTreeMap<&str, Option<&Value>> = BTreeMap::new();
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
                    match equal.entry(field) {
                        Entry::Occupied(held) => {
                            return Err(Self::twice("equality", field, "==", *held.get()));
                        }
                        Entry::Vacant(free) => free.insert(value),
                    };
                    continue;
                }
            };
            match (
                side.replace(Side { value, inclusive }),
                ranged.replace(field),
            ) {
                (Some(_), _) => return Err(Self::twice(kind, field, compared, value)),
                (None, Some(first)) if first != field => return Err(self.apart(first, field)),
                (None, _) => {}
            }
        }
        if let Some((field, held)) = ranged.and_then(|field| equal.get_key_value(field)) {
            return Err(Self::twice("inequality", field, "==", *held));
        }
        let mut ranks = equal
            .iter()
            .map(|(field, value)| Ok((self.rank(field)?, *value)))
            .collect::<Result<Vec<_>, Fault>>()?;
        ranks.sort_by_key(|(rank, _)| *rank);
        let mut used: Vec<usize> = ranks.iter().map(|(rank, _)| *rank).collect();
        if let Some(field) = ranged {
            used.push(self.rank(field)?);
        }
        if let Some((_, wrong)) = used.iter().enumerate().find(|(at, rank)| at != *rank) {
            return Err(self.unordered(&used, *wrong));
        }
        let column = |side: &Side<'_>| ColValue::of(side.value);
        let ranged = ranged.map(|_| Bound::Range {
            lower_inclusive: lower.as_ref().is_some_and(|side| side.inclusive),
            lower: lower.as_ref().map(column),
            upper_inclusive: upper.as_ref().is_some_and(|side| side.inclusive),
            upper: upper.as_ref().map(column),
        });
        Ok(ranks
            .iter()
            .map(|(_, value)| Bound::Eq {
                value: ColValue::of(*value),
            })
            .chain(ranged)
            .collect())
    }
}

/// docs/spec/runtime/dispatch.yaml, Cursored
pub(super) fn column(held: Option<Value>, out: &mut String) {
    out.push('[');
    if let Some(value) = held {
        storage::json::write(&value, out);
    }
    out.push(']');
}

/// docs/spec/queries/watches.yaml, Rebuilt
#[derive(Clone, Copy)]
pub(super) enum Took {
    All,
    Left(usize),
    Unsaid,
}

impl Session<'_, '_> {
    /// docs/spec/runtime/dispatch.yaml, Streamed
    pub(super) fn source(&mut self, query: &Value) -> Result<Stream, Fault> {
        let source = query
            .get("source")
            .ok_or_else(|| invalid("a query names its source"))?;
        let full = text(source, "indexName").unwrap_or("");
        let dotted = full.split_once('.').unwrap_or((full, ""));
        let (table, index, search) = match text(source, "type") {
            Some("FullTableScan") => (text(source, "tableName").unwrap_or(""), None, false),
            Some("IndexRange") => (dotted.0, Some(dotted.1), false),
            Some("Search") => (dotted.0, Some(dotted.1), true),
            _ => return Err(invalid("a query's source has no known type")),
        };
        let system = system(table);
        let def = if system {
            Arc::new(TableDef {
                name: table.to_owned(),
                placement: TablePlacement::Replicated,
                merge_fields: Vec::new(),
                document: None,
                indexes: Vec::new(),
                search_indexes: Vec::new(),
                vector_indexes: Vec::new(),
                staged_vectors: Vec::new(),
                scope: None,
            })
        } else {
            let def = self.def(table)?;
            self.view(&def)?;
            def
        };
        let mut order = match text(source, "order") {
            Some("desc") => Order::Desc,
            _ => Order::Asc,
        };
        let read: Box<dyn Source> = if search {
            order = Order::Desc;
            Box::new(Search::decode(&def, index.unwrap_or(""), source)?)
        } else {
            let index = index
                .map(|name| Self::indexed(&def, system, name, source))
                .transpose()?;
            if system {
                Box::new(SystemRead::new(table, index))
            } else {
                Box::new(Walk {
                    index,
                    after: None,
                    last: None,
                    coverage: None,
                })
            }
        };
        let mut head = Head {
            def,
            order,
            filters: Vec::new(),
            filtered: String::new(),
            limit: None,
            hint: 1,
            buffer: Buffer::default(),
            emitted: 0,
            exhausted: false,
        };
        for operator in query
            .get("operators")
            .and_then(Value::as_array)
            .unwrap_or(&[])
        {
            match (operator.get("filter"), operator.get("limit")) {
                (Some(filter), _) => {
                    head.filters.push(expression(filter).map_err(authored)?);
                    storage::json::write(filter, &mut head.filtered);
                }
                (None, Some(limit)) => {
                    let limit = count(Some(limit))
                        .ok_or_else(|| invalid("limit: n must be a non-negative integer"))?;
                    head.limit = Some(head.limit.map_or(limit, |held| held.min(limit)));
                }
                (None, None) => {}
            }
        }
        // docs/spec/mutations/online.yaml, Crossed
        self.state.reads.tracker.unvouched |=
            !system && head.def.placement == TablePlacement::Replicated;
        Ok(Stream { head, source: read })
    }

    /// docs/spec/runtime/dispatch.yaml, Streamed, Systems
    fn indexed(def: &TableDef, system: bool, name: &str, source: &Value) -> Result<Index, Fault> {
        let fields = if system {
            vec![match name {
                "by_id" => "_id".to_owned(),
                _ => "_creationTime".to_owned(),
            }]
        } else {
            def.indexes
                .iter()
                .find(|held| held.name == name)
                .ok_or_else(|| invalid(&format!("Index {}.{name} not found.", def.name)))?
                .fields
                .clone()
        };
        let range = source.get("range").and_then(Value::as_array).unwrap_or(&[]);
        let bounds = Range {
            index: text(source, "indexName").unwrap_or(""),
            fields: &fields,
        }
        .bounds(range)?;
        Ok(Index {
            name: name.to_owned(),
            fields,
            bounds,
        })
    }

    #[inline(never)]
    pub(super) fn stream(&mut self, argument: &Value) -> Result<Value, Fault> {
        let query = argument
            .get("query")
            .ok_or_else(|| invalid("a stream names its query"))?;
        let stream = self.source(query)?;
        (stream.source).track(&stream.head, &mut self.state.reads.tracker);
        self.state.reads.next_stream += 1;
        let id = self.state.reads.next_stream;
        self.state.reads.streams.insert(id, stream);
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
            .reads
            .streams
            .remove(&id)
            .ok_or_else(|| invalid("This query is closed and can't emit any more values."))?;
        let all = argument.get("all").and_then(Value::as_bool) == Some(true);
        if all {
            stream.head.hint = usize::MAX;
        }
        // docs/spec/queries/watches.yaml, Rebuilt
        stream.source.resume();
        let filled = self.fill(&mut stream);
        let done = filled.is_err() || stream.head.exhausted;
        let ended = match &filled {
            Err(_) => Some(Took::Unsaid),
            Ok(()) => (all && stream.head.exhausted).then_some(Took::All),
        };
        // docs/spec/queries/watches.yaml, Unreturned
        if argument.get("unique").and_then(Value::as_bool) == Some(true)
            && !self.writing()
            && !system(&stream.head.def.name)
            && stream.head.def.placement == TablePlacement::Replicated
        {
            self.state.reads.tracker.unmatched |= !self.matched(&stream)?;
        }
        let answer = filled.map(|()| {
            let rows = std::mem::take(&mut stream.head.buffer);
            let out = measured(&|out: &mut Writer| {
                out.byte(Tag::OBJECT);
                out.count(2);
                out.str("done");
                out.byte(if done { Tag::TRUE } else { Tag::FALSE });
                out.str("rows");
                rows.write_rows(out);
            });
            let handed = rows.handing();
            stream.source.give(rows);
            (out, handed)
        });
        match ended {
            Some(took) => stream.source.finish(self, &stream.head, took)?,
            None => {
                self.state.reads.streams.insert(id, stream);
            }
        }
        answer
    }

    #[inline(never)]
    pub(super) fn cleanup(&mut self, argument: &Value) -> Result<Value, Fault> {
        let id = count(argument.get("stream")).ok_or_else(|| invalid("names its stream"))? as u64;
        if let Some(stream) = self.state.reads.streams.remove(&id) {
            let took = count(argument.get("unread")).map_or(Took::All, Took::Left);
            stream.source.finish(self, &stream.head, took)?;
        }
        Ok(Value::Null)
    }

    /// docs/spec/runtime/dispatch.yaml, Streamed
    pub(crate) fn close_streams(&mut self) -> Result<(), Fault> {
        let open: Vec<Stream> = self
            .state
            .reads
            .streams
            .drain()
            .map(|(_, stream)| stream)
            .collect();
        for stream in &open {
            stream.source.finish(self, &stream.head, Took::Unsaid)?;
        }
        Ok(())
    }

    /// docs/spec/queries/watches.yaml, Rebuilt
    pub(super) fn walk(
        &mut self,
        head: &Head,
        selection: &Selection<'_>,
        walk: &Interval,
        covers: Option<&Interval>,
        proves: Proves,
    ) {
        self.state.meter.walk(
            &head.def.name,
            (selection.index_name(), &head.filtered),
            walk,
            covers.map(|covers| (covers, proves)),
        );
    }

    /// docs/spec/runtime/dispatch.yaml, Streamed
    fn fill(&mut self, stream: &mut Stream) -> Result<(), Fault> {
        let head = &mut stream.head;
        while head.buffer.is_empty() {
            if head.exhausted || head.limit == Some(0) {
                head.exhausted = true;
                break;
            }
            #[cfg(feature = "counters")]
            let _phase = storage::Phase::enter("page fetch");
            stream.source.fetch(self, head)?;
        }
        Ok(())
    }

    /// docs/spec/queries/watches.yaml, Unreturned
    fn matched(&self, stream: &Stream) -> Result<bool, Fault> {
        let mut rows = stream.head.buffer.rows();
        let row = match (rows.next(), rows.next()) {
            (None, _) => return Ok(false),
            (Some(_), Some(_)) => return Ok(true),
            (Some(row), None) => row,
        };
        let row = Value::decode(row).map_err(|refusal| page_fault(&refusal))?;
        let id = row.get("_id").and_then(Value::as_str).unwrap_or_default();
        let sent = (self.env.store.writes())
            .sent(&stream.head.def.name, id)
            .map_err(authored)?;
        let selection = stream.head.selection(stream.source.index());
        Ok(sent.is_some_and(|sent| selection.admits(&sent)))
    }

    /// docs/spec/queries/watches.yaml, Rebuilt
    pub(super) fn meet(&mut self, def: &TableDef, whole: bool) -> Result<Proves, Fault> {
        if self.writing() {
            return Ok(Proves::Whole);
        }
        let written = &mut |table: &str| {
            Ok(def.placement == TablePlacement::Replicated
                && match self.env.store.names().table(table)? {
                    Some(table) => self.env.store.writes().unreleased(table)?,
                    None => false,
                })
        };
        (self.state.meter.meet(&def.name, whole, written)).map_err(authored)
    }

    pub(super) fn plan_of(
        &mut self,
        def: &TableDef,
        selection: &Selection<'_>,
        after: Option<Vec<ColValue>>,
        take: usize,
    ) -> Result<Plan, Fault> {
        let staged = self.writing();
        let (rows, bytes) = self.state.meter.residual();
        let bounds = selection.bounds();
        Ok(Plan {
            table: def.name.clone(),
            index: selection.index.map(|index| index.name.clone()),
            bounds: (!bounds.is_empty()).then(|| bounds.to_vec()),
            order: selection.order,
            after,
            filters: selection.filters.to_vec(),
            declared: def
                .merge_fields
                .iter()
                .map(|field| field.field.clone())
                .collect(),
            run: staged.then(|| order_fields(selection.fields())),
            take,
            page: None,
            end: None,
            budget: Budget { rows, bytes },
            hosted: self.hosted(def)?,
        })
    }

    /// docs/spec/runtime/dispatch.yaml, Tracked; docs/spec/storage/ids.md, Unnamed
    pub(super) fn disclosed(
        &mut self,
        def: &TableDef,
        fields: &[String],
        unnamed: &mut Vec<String>,
    ) {
        for field in fields {
            self.state.reads.tracker.read(&def.name, field);
        }
        self.state.reads.tracker.unnamed(std::mem::take(unnamed));
    }

    /// docs/spec/fields/log.yaml, Reads
    pub(super) fn read_rows(
        &mut self,
        def: &TableDef,
        rows: storage::Objects,
    ) -> Result<Buffer, Fault> {
        #[cfg(feature = "counters")]
        let _phase = storage::Phase::enter("page rows");
        let mutation = self.writing();
        let mut id = String::new();
        for document in rows.iter().filter(|document| mutation || document.stored) {
            let id = document
                .id(&mut id)
                .map_err(|refusal| page_fault(&refusal))?;
            self.state.reads.tracker.doc(&def.name, id);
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
        self.state.reads.tracker.table(&def.name);
        // docs/spec/mutations/online.yaml, Crossed
        self.state.reads.tracker.unvouched |= def.placement == TablePlacement::Replicated;
        let store = self.env.store;
        let mut total = (store.names().table(&def.name).map_err(authored)?)
            .map_or(Ok(0), |table| store.documents().count(table))
            .map_err(authored)?;
        if self.writing() {
            total += store.writes().run().delta(&def.name).map_err(authored)?;
        }
        Ok(Value::Float64(total as f64))
    }
}
