//! A stub of the core behind the handler port, enough of Convex's database for the device pack's
//! `ctx` (`packages/embedded/src/runtime/context/port.ts`): rows in memory by id, each table's ids
//! in insertion order, index ranges over the fields the harness declares, Convex's filter
//! expressions (`storage::query`), streams, pages, a naive search, logged lines, and the effects a
//! run awaits, which the harness completes.

use std::cmp::Ordering;
use std::collections::HashMap;

use runtime::{Answer, Effect, Outcome, Port, RunId};
use storage::query::{Arithmetic, Comparison, Expression, FieldPath, compare};
use value::{Object, Value};

/// The port's operations (`port.ts`, `Op`).
mod op {
    pub(super) const GET: u32 = 0;
    pub(super) const STREAM: u32 = 1;
    pub(super) const NEXT: u32 = 2;
    pub(super) const CLEANUP: u32 = 3;
    pub(super) const PAGE: u32 = 4;
    pub(super) const COUNT: u32 = 5;
    pub(super) const NORMALIZE: u32 = 6;
    pub(super) const IDENTITY: u32 = 7;
    pub(super) const FILE_URL: u32 = 8;
    pub(super) const FILE_METADATA: u32 = 9;
    pub(super) const FUNCTION_METADATA: u32 = 11;
    pub(super) const TRANSACTION_METRICS: u32 = 12;
    pub(super) const DEPLOYMENT_METADATA: u32 = 13;
    pub(super) const SNAPSHOT: u32 = 14;
    pub(super) const REQUEST_METADATA: u32 = 15;
    pub(super) const INSERT: u32 = 16;
    pub(super) const PATCH: u32 = 17;
    pub(super) const REPLACE: u32 = 18;
    pub(super) const DELETE: u32 = 19;
    pub(super) const SCHEDULE: u32 = 20;
    pub(super) const CANCEL: u32 = 21;
    pub(super) const FILE_DELETE: u32 = 22;
    pub(super) const UPLOAD_URL: u32 = 23;
    pub(super) const NEST: u32 = 24;
    pub(super) const UNNEST: u32 = 25;
    pub(super) const REWIND: u32 = 26;
    pub(super) const LOG: u32 = 27;
    pub(super) const SIGN_JWT: u32 = 35;
    pub(super) const RETURNED: u32 = 42;
}

/// How a run ended, as the harness reports it.
#[derive(Debug, Clone)]
pub(crate) enum Settled {
    Returned(Value),
    Threw {
        name: String,
        message: String,
        data: Option<Value>,
    },
    Exceeded(String),
}

/// An effect a run awaits, which the harness completes.
#[derive(Debug, Clone)]
pub(crate) struct Parked {
    pub(crate) effect: Effect,
    pub(crate) op: u32,
    pub(crate) argument: Value,
}

/// One port call and its answer, which the V8 replay answers the same calls with.
#[derive(Debug, Clone)]
pub(crate) struct Traced {
    pub(crate) verb: &'static str,
    pub(crate) op: u32,
    pub(crate) argument: Value,
    pub(crate) answer: Result<Value, String>,
}

type Rows = HashMap<String, (String, Object)>;
type Tables = HashMap<String, Vec<String>>;

#[derive(Default)]
pub(crate) struct Stub {
    rows: Rows,
    tables: Tables,
    /// Each index's fields, by `table.index`.
    pub(crate) indexes: HashMap<String, Vec<FieldPath>>,
    streams: HashMap<u64, Vec<Value>>,
    /// The rows and tables as each open nested call found them, which a nested mutation that
    /// throws restores.
    savepoints: Vec<(Rows, Tables)>,
    next: u64,
    answer: Vec<u8>,
    failure: String,
    /// The wall clock the run reads, which a new row's creation time is taken from.
    pub(crate) now_ms: f64,
    pub(crate) settled: Vec<(RunId, Settled)>,
    pub(crate) logs: Vec<String>,
    pub(crate) waiting: Vec<Parked>,
    pub(crate) trace: Option<Vec<Traced>>,
    /// The Convex path of the function the harness runs, which its metadata names.
    pub(crate) function: String,
    /// The functions now running, outermost first. A query function holds whether it read a page,
    /// itself or through a query it called, since Convex allows it one; a mutation holds none.
    pub(crate) frames: Vec<Option<bool>>,
}

fn text(value: &str) -> Value {
    Value::String(value.to_owned())
}

fn field<'v>(value: &'v Value, name: &str) -> Option<&'v Value> {
    match value {
        Value::Object(object) => object.get(name),
        _ => None,
    }
}

fn string<'v>(value: &'v Value, name: &str) -> Option<&'v str> {
    match field(value, name) {
        Some(Value::String(text)) => Some(text),
        _ => None,
    }
}

fn object(fields: Vec<(&str, Value)>) -> Value {
    Value::Object(fields.into_iter().collect::<Object>())
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a page size, a limit or a stream's number is a small non-negative number"
)]
fn count(value: Option<&Value>) -> Option<usize> {
    match value {
        Some(Value::Float64(n)) if *n >= 0.0 => Some(*n as usize),
        Some(Value::Int64(n)) if *n >= 0 => Some(*n as usize),
        _ => None,
    }
}

/// A filter expression as the shim serializes it (`expression.ts`).
fn expression(value: &Value) -> Result<Expression, String> {
    let Value::Object(node) = value else {
        return Err("an expression is an object".to_owned());
    };
    let (key, operand) = node.iter().next().ok_or("an empty expression")?;
    let pair = |operand: &Value| -> Result<(Box<Expression>, Box<Expression>), String> {
        match operand {
            Value::Array(items) if items.len() == 2 => Ok((
                Box::new(expression(&items[0])?),
                Box::new(expression(&items[1])?),
            )),
            _ => Err(format!("{key} takes two operands")),
        }
    };
    let list = |operand: &Value| -> Result<Vec<Expression>, String> {
        match operand {
            Value::Array(items) => items.iter().map(expression).collect(),
            _ => Err(format!("{key} takes a list")),
        }
    };
    let comparison = |kind| pair(operand).map(|(l, r)| Expression::Compare(kind, l, r));
    let arithmetic = |kind| pair(operand).map(|(l, r)| Expression::Arithmetic(kind, l, r));
    match key {
        "$eq" => comparison(Comparison::Eq),
        "$neq" => comparison(Comparison::Neq),
        "$lt" => comparison(Comparison::Lt),
        "$lte" => comparison(Comparison::Lte),
        "$gt" => comparison(Comparison::Gt),
        "$gte" => comparison(Comparison::Gte),
        "$add" => arithmetic(Arithmetic::Add),
        "$sub" => arithmetic(Arithmetic::Sub),
        "$mul" => arithmetic(Arithmetic::Mul),
        "$div" => arithmetic(Arithmetic::Div),
        "$mod" => arithmetic(Arithmetic::Mod),
        "$neg" => Ok(Expression::Neg(Box::new(expression(operand)?))),
        "$not" => Ok(Expression::Not(Box::new(expression(operand)?))),
        "$and" => Ok(Expression::And(list(operand)?)),
        "$or" => Ok(Expression::Or(list(operand)?)),
        "$field" => match operand {
            Value::String(path) => FieldPath::decode(path)
                .map(Expression::Field)
                .map_err(|refused| refused.message),
            _ => Err("$field takes a path".to_owned()),
        },
        "$literal" => Ok(Expression::Literal(Some(operand.clone()))),
        "$undefined" => Ok(Expression::Literal(None)),
        _ => Err(format!("no expression {key}")),
    }
}

const MULTIPLE_PAGES: &str = "This query function ran multiple paginated queries. Convex only supports a single paginated query in each query function.";

impl Stub {
    /// Whether the function now running is a query that read its page already.
    fn spent(&self) -> bool {
        self.frames.last() == Some(&Some(true))
    }

    fn spend(&mut self) {
        if let Some(Some(paged)) = self.frames.last_mut() {
            *paged = true;
        }
    }

    /// Ends the function now running: a query that read a page spends its caller's one.
    fn unnest(&mut self) -> Result<(), String> {
        if self.frames.pop() == Some(Some(true)) {
            if self.spent() {
                return Err(MULTIPLE_PAGES.to_owned());
            }
            self.spend();
        }
        Ok(())
    }

    /// A stub whose new rows are created at `now_ms`.
    pub(crate) fn new(now_ms: f64) -> Self {
        Self {
            now_ms,
            ..Self::default()
        }
    }

    /// A new row of `table`, its system fields set; its id.
    pub(crate) fn insert(&mut self, table: &str, value: Value) -> String {
        self.next += 1;
        let id = format!("{}{:026}", table.len(), self.next);
        let mut row = match value {
            Value::Object(fields) => fields,
            _ => Object::new(),
        };
        row.insert("_id", Value::String(id.clone()));
        #[expect(
            clippy::cast_precision_loss,
            reason = "a row counter stays far below 2^53"
        )]
        let at = self.now_ms + self.next as f64 / 1000.0;
        row.insert("_creationTime", Value::Float64(at));
        self.rows.insert(id.clone(), (table.to_owned(), row));
        self.tables
            .entry(table.to_owned())
            .or_default()
            .push(id.clone());
        id
    }

    pub(crate) fn row(&self, id: &str) -> Option<Value> {
        self.rows.get(id).map(|(_, row)| Value::Object(row.clone()))
    }

    fn table_of(query: &Value) -> Result<(String, Option<String>), String> {
        let source = field(query, "source").ok_or("a query names its source")?;
        match string(source, "type") {
            Some("FullTableScan") => Ok((
                string(source, "tableName").unwrap_or_default().to_owned(),
                None,
            )),
            Some("IndexRange" | "Search") => {
                let index = string(source, "indexName").unwrap_or_default();
                let table = index.split('.').next().unwrap_or_default().to_owned();
                Ok((table, Some(index.to_owned())))
            }
            _ => Err("a query's source has no known type".to_owned()),
        }
    }

    /// Every row `query` reads, in its order, through its operators.
    fn run_query(&self, query: &Value) -> Result<Vec<Value>, String> {
        let source = field(query, "source").ok_or("a query names its source")?;
        let (table, index) = Self::table_of(query)?;
        let ids = self.tables.get(&table).map_or(&[][..], Vec::as_slice);
        let mut rows: Vec<&Object> = ids
            .iter()
            .filter_map(|id| self.rows.get(id).map(|(_, row)| row))
            .collect();
        let descending = matches!(string(source, "order"), Some("desc"));
        match string(source, "type") {
            Some("IndexRange") => {
                let name = index.unwrap_or_default();
                let fields = self.index_fields(&name)?;
                rows.sort_by(|a, b| {
                    for path in &fields {
                        let ordering = compare(path.within(a), path.within(b));
                        if ordering != Ordering::Equal {
                            return ordering;
                        }
                    }
                    Ordering::Equal
                });
                if let Some(Value::Array(bounds)) = field(source, "range") {
                    rows.retain(|row| bounds.iter().all(|bound| within(row, bound)));
                }
            }
            Some("Search") => {
                if let Some(Value::Array(filters)) = field(source, "filters") {
                    rows.retain(|row| filters.iter().all(|filter| matches(row, filter)));
                }
            }
            _ => {}
        }
        if descending {
            rows.reverse();
        }
        let mut out: Vec<Value> = rows
            .into_iter()
            .map(|row| Value::Object(row.clone()))
            .collect();
        if let Some(Value::Array(operators)) = field(query, "operators") {
            for operator in operators {
                if let Some(filter) = field(operator, "filter") {
                    let filter = expression(filter)?;
                    let mut kept = Vec::with_capacity(out.len());
                    for row in out {
                        let Value::Object(fields) = &row else {
                            continue;
                        };
                        if filter.passes(fields).map_err(|refused| refused.message)? {
                            kept.push(row);
                        }
                    }
                    out = kept;
                } else if let Some(limit) = count(field(operator, "limit")) {
                    out.truncate(limit);
                }
            }
        }
        Ok(out)
    }

    fn index_fields(&self, name: &str) -> Result<Vec<FieldPath>, String> {
        let creation = FieldPath::decode("_creationTime").map_err(|refused| refused.message)?;
        if name.ends_with(".by_creation_time") {
            return Ok(vec![creation]);
        }
        if name.ends_with(".by_id") {
            return Ok(vec![
                FieldPath::decode("_id").map_err(|refused| refused.message)?,
            ]);
        }
        let mut fields = self
            .indexes
            .get(name)
            .cloned()
            .ok_or_else(|| format!("Index {name} not found."))?;
        fields.push(creation);
        Ok(fields)
    }

    #[expect(clippy::too_many_lines, reason = "one case an op of the port's table")]
    fn read_op(&mut self, op: u32, argument: &Value) -> Result<Value, String> {
        Ok(match op {
            op::GET => {
                let id = string(argument, "id").ok_or("get names an id")?;
                object(vec![("row", self.row(id).unwrap_or(Value::Null))])
            }
            op::STREAM => {
                let query = field(argument, "query").ok_or("a stream names its query")?;
                let rows = self.run_query(query)?;
                self.next += 1;
                self.streams.insert(self.next, rows);
                #[expect(clippy::cast_precision_loss, reason = "a stream counter is small")]
                Value::Float64(self.next as f64)
            }
            op::NEXT | op::CLEANUP => {
                let stream = count(field(argument, "stream")).ok_or("names its stream")? as u64;
                if op == op::CLEANUP {
                    self.streams.remove(&stream);
                    return Ok(Value::Null);
                }
                let rows = self.streams.remove(&stream).ok_or("no such stream")?;
                object(vec![
                    ("rows", Value::Array(rows)),
                    ("done", Value::Boolean(true)),
                ])
            }
            op::PAGE => {
                if self.spent() {
                    return Err(MULTIPLE_PAGES.to_owned());
                }
                self.spend();
                let query = field(argument, "query").ok_or("a page names its query")?;
                let rows = self.run_query(query)?;
                let from = match field(argument, "cursor") {
                    Some(Value::String(cursor)) => cursor.parse::<usize>().unwrap_or(rows.len()),
                    _ => 0,
                };
                let size = count(field(argument, "pageSize")).unwrap_or(0);
                let to = (from + size).min(rows.len());
                let page = rows.get(from..to).map_or_default(<[Value]>::to_vec);
                object(vec![
                    ("page", Value::Array(page)),
                    ("isDone", Value::Boolean(to >= rows.len())),
                    ("continueCursor", text(&to.to_string())),
                    ("splitCursor", text(&from.midpoint(to).to_string())),
                    ("pageStatus", Value::Null),
                ])
            }
            op::COUNT => {
                let table = string(argument, "table").unwrap_or_default();
                #[expect(clippy::cast_precision_loss, reason = "a row count is small")]
                Value::Float64(self.tables.get(table).map_or_default(Vec::len) as f64)
            }
            op::NORMALIZE => {
                let id = string(argument, "id").unwrap_or_default();
                let table = string(argument, "table").unwrap_or_default();
                match self.rows.get(id) {
                    Some((held, _)) if held == table => text(id),
                    _ => Value::Null,
                }
            }
            // docs/spec/sync/pages.yaml, Unreturned
            op::IDENTITY | op::FILE_URL | op::FILE_METADATA | op::RETURNED => Value::Null,
            op::FUNCTION_METADATA => object(vec![
                ("name", text(&self.function)),
                ("componentPath", text("")),
            ]),
            op::TRANSACTION_METRICS | op::REQUEST_METADATA => object(vec![]),
            op::DEPLOYMENT_METADATA => object(vec![("name", text("device"))]),
            op::SNAPSHOT => Value::Int64(0),
            op::NEST => {
                self.frames
                    .push((string(argument, "kind") == Some("query")).then_some(false));
                self.savepoints
                    .push((self.rows.clone(), self.tables.clone()));
                object(vec![
                    (
                        "name",
                        field(argument, "name").cloned().unwrap_or(Value::Null),
                    ),
                    (
                        "args",
                        field(argument, "args").cloned().unwrap_or(Value::Null),
                    ),
                ])
            }
            op::UNNEST => {
                self.savepoints.pop();
                self.unnest()?;
                field(argument, "result").cloned().unwrap_or(Value::Null)
            }
            op::REWIND => {
                self.frames.pop();
                if let Some((rows, tables)) = self.savepoints.pop() {
                    self.rows = rows;
                    self.tables = tables;
                }
                Value::Null
            }
            op::LOG => {
                // Convex keeps a function's first 255 lines and then one line saying the rest
                // were dropped.
                let level = string(argument, "level").unwrap_or("LOG");
                let line = string(argument, "text").unwrap_or_default();
                match self.logs.len() {
                    0..255 => self.logs.push(format!("[{level}] {line}")),
                    255 => self.logs.push(
                        "[ERROR] Log overflow (maximum 256). Remaining log lines omitted."
                            .to_owned(),
                    ),
                    _ => {}
                }
                Value::Null
            }
            // docs/spec/errors/unsupported.yaml, Jwt
            op::SIGN_JWT if matches!(self.frames.last(), Some(Some(_))) => {
                return Err(
                    "signJwt() can't be called from a query. Call it from a mutation or action."
                        .to_owned(),
                );
            }
            _ => return Err(format!("no read {op}")),
        })
    }

    fn write_op(&mut self, op: u32, argument: &Value) -> Result<Value, String> {
        Ok(match op {
            op::INSERT => {
                let table = string(argument, "table").ok_or("insert names a table")?;
                let value = field(argument, "value").cloned().unwrap_or(Value::Null);
                text(&self.insert(table, value))
            }
            op::PATCH | op::REPLACE => {
                let id = string(argument, "id")
                    .ok_or("a write names an id")?
                    .to_owned();
                let Some((_, row)) = self.rows.get_mut(&id) else {
                    return Err(format!("Update on nonexistent document ID {id}"));
                };
                let system = [row.get("_id").cloned(), row.get("_creationTime").cloned()];
                if op == op::REPLACE {
                    *row = Object::new();
                }
                if let Some(Value::Object(fields)) = field(argument, "value") {
                    for (name, value) in fields.iter() {
                        row.insert(name, value.clone());
                    }
                }
                if let Some(Value::Array(unset)) = field(argument, "unset") {
                    for name in unset {
                        if let Value::String(name) = name {
                            row.remove(name);
                        }
                    }
                }
                let [id_value, creation] = system;
                if let Some(value) = id_value {
                    row.insert("_id", value);
                }
                if let Some(value) = creation {
                    row.insert("_creationTime", value);
                }
                Value::Null
            }
            op::DELETE => {
                let id = string(argument, "id")
                    .ok_or("delete names an id")?
                    .to_owned();
                if let Some((table, _)) = self.rows.remove(&id)
                    && let Some(ids) = self.tables.get_mut(&table)
                {
                    ids.retain(|held| *held != id);
                }
                Value::Null
            }
            op::SCHEDULE => {
                self.next += 1;
                text(&format!("job{}", self.next))
            }
            op::CANCEL | op::FILE_DELETE => Value::Null,
            op::UPLOAD_URL => text("https://upload.invalid/"),
            _ => self.read_op(op, argument)?,
        })
    }

    fn answer(&mut self, verb: &'static str, op: u32, args: &[u8]) -> Answer<'_> {
        let argument = Value::decode(args).unwrap_or(Value::Null);
        let answered = if verb == "write" {
            self.write_op(op, &argument)
        } else {
            self.read_op(op, &argument)
        };
        if let Some(trace) = &mut self.trace {
            trace.push(Traced {
                verb,
                op,
                argument,
                answer: answered.clone(),
            });
        }
        match answered {
            Ok(value) => {
                self.answer = value.encode();
                Ok(runtime::Answered {
                    value: &self.answer,
                    row: None,
                    handed: None,
                })
            }
            Err(message) => {
                self.failure = message;
                Err(runtime::Rejected {
                    name: None,
                    code: None,
                    refusal: None,
                    message: &self.failure,
                    data: None,
                })
            }
        }
    }
}

/// Whether `row` falls within one index range bound `{ type, fieldPath, value? }`.
fn within(row: &Object, bound: &Value) -> bool {
    let Some(path) = string(bound, "fieldPath").and_then(|path| FieldPath::decode(path).ok())
    else {
        return false;
    };
    let ordering = compare(path.within(row), field(bound, "value"));
    match string(bound, "type") {
        Some("Eq") => ordering == Ordering::Equal,
        Some("Gt") => ordering == Ordering::Greater,
        Some("Gte") => ordering != Ordering::Less,
        Some("Lt") => ordering == Ordering::Less,
        Some("Lte") => ordering != Ordering::Greater,
        _ => false,
    }
}

/// Whether `row` matches one search filter: every term of a search in its field, or an equal
/// field.
fn matches(row: &Object, filter: &Value) -> bool {
    let Some(path) = string(filter, "fieldPath").and_then(|path| FieldPath::decode(path).ok())
    else {
        return false;
    };
    match string(filter, "type") {
        Some("Search") => {
            let Some(Value::String(found)) = path.within(row) else {
                return false;
            };
            let found = found.to_lowercase();
            string(filter, "value")
                .unwrap_or_default()
                .to_lowercase()
                .split_whitespace()
                .all(|term| found.contains(term))
        }
        Some("Eq") => compare(path.within(row), field(filter, "value")) == Ordering::Equal,
        _ => false,
    }
}

impl Port for Stub {
    fn read(&mut self, op: u32, args: &[u8]) -> Answer<'_> {
        self.answer("read", op, args)
    }

    fn write(&mut self, op: u32, args: &[u8]) -> Answer<'_> {
        self.answer("write", op, args)
    }

    fn effect(
        &mut self,
        op: u32,
        args: &[u8],
        effect: Effect,
    ) -> Result<(), runtime::Rejected<'_>> {
        let argument = Value::decode(args).unwrap_or(Value::Null);
        self.waiting.push(Parked {
            effect,
            op,
            argument,
        });
        Ok(())
    }

    fn finish(&mut self, run: RunId, outcome: Outcome<'_>) {
        let settled = match outcome {
            Outcome::Returned(bytes) => {
                Settled::Returned(Value::decode(bytes).unwrap_or(Value::Null))
            }
            Outcome::Threw(thrown) => Settled::Threw {
                name: thrown.name.to_owned(),
                message: thrown.message.to_owned(),
                data: thrown.data.and_then(|data| Value::decode(data).ok()),
            },
            Outcome::Exceeded(message) => Settled::Exceeded(message.to_owned()),
            Outcome::Nested => Settled::Exceeded(value::Large::nested()),
        };
        self.settled.push((run, settled));
    }
}
