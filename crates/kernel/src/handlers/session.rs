//! The core's half of the handler port, for one run: every read the handler makes answered from
//! the store and what the run staged, every write staged or refused, every effect it awaits
//! recorded for the core to perform (`packages/embedded/src/runtime/context/port.ts`).

use std::borrow::Cow;
use std::fmt::Write as _;
use std::sync::Arc;

use binding::Failure;
use runtime::{Answer, Answered, Effect, Outcome, Port, Rejected, RunId, Thrown};
use storage::{
    Built, EmbeddedStore, Filing, JobCompletion, RunWrite, ScheduledFunctionKind, ScheduledJob,
    StorageError, TableDef, TablePlacement,
};
use value::{Entropy, Limits, Object, Reader, Tag, Time, Value, Writer};

use crate::files::Urls;

use super::ids::Ids;
use super::meter::{Metric, Room};
use super::registry::{EMBEDDED_PREFIX, Placement, Registry, Scope, canonical};
use super::state::{Buffer, Finished, State};
use crate::sealer::Unread;

/// What a run reaches of the core beyond its own state.
pub(crate) struct Env<'a> {
    pub(crate) store: &'a EmbeddedStore,
    pub(crate) registry: &'a Registry,
    pub(crate) ids: &'a mut Ids,
    pub(crate) urls: &'a mut Urls,
    pub(crate) entropy: &'a mut Entropy,
    pub(crate) now: Time,
    /// The keyrings a membership insert is judged by, and the keys a sealed file's URL is opened
    /// under (docs/spec/fields/sealed.yaml, Served).
    pub(crate) sealer: &'a mut crate::sealer::Sealer,
    /// The sealing stream, which a key the device's own act mints is drawn from.
    pub(crate) sealing: &'a mut seal::Entropy,
    pub(crate) names: &'a mut value::Names,
}

/// An effect the handler awaits, which the core performs and completes.
pub(crate) struct Requested {
    pub(crate) effect: Effect,
    pub(crate) op: u32,
    pub(crate) argument: Value,
}

pub(crate) struct Session<'a, 'e> {
    pub(crate) env: &'a mut Env<'e>,
    pub(crate) state: &'a mut State,
    pub(crate) requests: Vec<Requested>,
    answer: Vec<u8>,
    row: Vec<u8>,
    failure: Option<Fault>,
}

/// The port's operations (`runtime/context/port.ts`, `Op`).
pub(crate) mod op {
    pub(crate) const GET: u32 = 0;
    pub(crate) const STREAM: u32 = 1;
    pub(crate) const NEXT: u32 = 2;
    pub(crate) const CLEANUP: u32 = 3;
    pub(crate) const PAGE: u32 = 4;
    pub(crate) const COUNT: u32 = 5;
    pub(crate) const NORMALIZE: u32 = 6;
    pub(crate) const IDENTITY: u32 = 7;
    pub(crate) const FILE_URL: u32 = 8;
    pub(crate) const FILE_METADATA: u32 = 9;
    pub(crate) const ENVIRONMENT: u32 = 10;
    pub(crate) const FUNCTION_METADATA: u32 = 11;
    pub(crate) const TRANSACTION_METRICS: u32 = 12;
    pub(crate) const DEPLOYMENT_METADATA: u32 = 13;
    pub(crate) const SNAPSHOT: u32 = 14;
    pub(crate) const REQUEST_METADATA: u32 = 15;
    pub(crate) const INSERT: u32 = 16;
    pub(crate) const PATCH: u32 = 17;
    pub(crate) const REPLACE: u32 = 18;
    pub(crate) const DELETE: u32 = 19;
    pub(crate) const SCHEDULE: u32 = 20;
    pub(crate) const CANCEL: u32 = 21;
    pub(crate) const FILE_DELETE: u32 = 22;
    pub(crate) const UPLOAD_URL: u32 = 23;
    pub(crate) const NEST: u32 = 24;
    pub(crate) const UNNEST: u32 = 25;
    pub(crate) const REWIND: u32 = 26;
    pub(crate) const LOG: u32 = 27;
    pub(crate) const TABLES: u32 = 28;
    pub(crate) const BUILT: u32 = 30;
    pub(crate) const DISCLOSE: u32 = 31;
    pub(crate) const REVISION: u32 = 32;
    pub(crate) const FILE_STORE: u32 = 33;
    pub(crate) const FILE_GET: u32 = 34;
    pub(crate) const SIGN_JWT: u32 = 35;
    pub(crate) const KEYS: u32 = 36;
}

/// A page the store answered that is not its rows.
#[cold]
#[optimize(size)]
#[inline(never)]
pub(crate) fn page_fault(refusal: &value::Refusal) -> Fault {
    fault(
        "EMBEDDED_INVARIANT",
        &format!(
            "the store answered a page that is not its rows: {}",
            refusal.expected
        ),
    )
}

/// A port operation's answer: a value, or its encoding already written.
enum Reply {
    Value(Value),
    Encoded(Vec<u8>),
    /// An object's encoding and the row the engine sets on it as its `row`.
    Row(Vec<u8>, Vec<u8>),
}

/// A write's document as it arrived: each top-level field's name and its value's bytes, nothing
/// built.
struct Document<'a> {
    bytes: &'a [u8],
    fields: Vec<(&'a str, &'a [u8])>,
    removed: bool,
}

impl<'a> Document<'a> {
    /// The document `bytes` encode, refused in Convex's words when they encode no object
    /// (convex-backend `insert`, `replace`, `PatchValue::from_uncommitted_json`).
    fn object(method: &str, bytes: &'a [u8]) -> Result<Self, Fault> {
        if bytes.first() == Some(&Tag::OBJECT) {
            return Ok(Self::read(bytes));
        }
        Err(fault(
            "EMBEDDED_INVALID_ARGUMENT",
            &format!("Invalid argument `value` for `db.{method}`: Value must be an Object"),
        ))
    }

    fn read(bytes: &'a [u8]) -> Self {
        let mut input = Reader::new(bytes);
        let mut fields = Vec::new();
        let mut read = || -> Result<(), value::Refusal> {
            if input.byte()? != Tag::OBJECT {
                return Err(input.refusal_at(0, "an object"));
            }
            for _ in 0..input.count()? {
                let name = input.text()?;
                fields.push((name, Value::span(&mut input)?));
            }
            input.finish()
        };
        if read().is_err() {
            fields.clear();
        }
        Self {
            bytes,
            fields,
            removed: false,
        }
    }

    fn has(&self, name: &str) -> bool {
        self.fields.iter().any(|(held, _)| *held == name)
    }

    fn first(&self) -> Option<&str> {
        self.fields.first().map(|(name, _)| *name)
    }

    fn remove(&mut self, name: &str) -> Option<&'a [u8]> {
        let at = self.fields.iter().position(|(held, _)| *held == name)?;
        self.removed = true;
        Some(self.fields.remove(at).1)
    }

    /// The document's encoding: the bytes it arrived as while it holds every field they do.
    fn encode(&self) -> Cow<'a, [u8]> {
        if !self.removed && !self.fields.is_empty() {
            return Cow::Borrowed(self.bytes);
        }
        let mut out = Writer::new();
        out.byte(Tag::OBJECT);
        out.count(self.fields.len());
        for (name, value) in &self.fields {
            out.str(name);
            out.raw(value);
        }
        Cow::Owned(out.finish())
    }
}

/// Where `db.get` reads: a row of a table, or what it answers without reading one.
enum Located {
    /// The row's table and the id the store files it under: a row this device minted is read
    /// under it, staged by this run or written before its mapping, while another replica's
    /// lineage whose row has not landed misses, and a query's miss waits on that id
    /// (docs/spec/storage/ids.md, Unlanded).
    Row(Arc<TableDef>, String),
    /// What it answers, encoded.
    Answered(Vec<u8>),
}

/// A failure on a run's path, boxed so the hot `Result`s of the port stay small.
pub(crate) type Fault = Box<Failure>;

/// A refusal in the lexicon's words: the code, then the message.
#[cold]
#[optimize(size)]
#[inline(never)]
pub(crate) fn fault(code: &str, message: &str) -> Fault {
    Box::new(Failure::coded(code, message))
}

/// Whether `table` is one of Convex's system tables, which `db.system` reads alone: the embedded
/// component's tables, prefixed with `_` as the store holds them, are not.
pub(crate) fn system(table: &str) -> bool {
    table.starts_with('_') && !table.starts_with(EMBEDDED_PREFIX)
}

#[cold]
#[optimize(size)]
#[inline(never)]
pub(crate) fn invalid(message: &str) -> Fault {
    typed(StorageError::Convex(message.to_owned()))
}

/// A file a held row names whose bytes the device has not installed (docs/spec/files/reads.yaml,
/// Pending): online the run's watch loads until they land, never answering the deployment's copy.
#[cold]
#[optimize(size)]
#[inline(never)]
fn pending_file(storage_id: &str) -> Fault {
    typed(StorageError::Pending(format!("file {storage_id}")))
}

#[cold]
#[optimize(size)]
#[inline(never)]
pub(crate) fn unsupported(message: &str) -> Fault {
    fault("EMBEDDED_UNSUPPORTED", message)
}

/// Convex's refusal of an id no table's id spells (convex-backend `with_argument_error`, the id's
/// decode error under `ArgName("id")`).
#[cold]
#[optimize(size)]
#[inline(never)]
fn undecodable(method: &str, id: &str) -> Fault {
    let reason = value::Hosted::read(id)
        .err()
        .map_or_else(String::new, |reason| reason.to_string());
    fault(
        "EMBEDDED_INVALID_ARGUMENT",
        &format!("Invalid argument `id` for `db.{method}`: {reason}"),
    )
}

/// Convex's refusal of an id of another table than the call names (convex-backend
/// `check_table_name`).
#[cold]
#[optimize(size)]
#[inline(never)]
fn mismatch(method: &str, table: &str, actual: &str) -> Fault {
    fault(
        "EMBEDDED_INVALID_ARGUMENT",
        &format!(
            "Invalid argument `id` for `db.{method}`: expected to be an Id<\"{table}\">, got Id<\"{actual}\"> instead."
        ),
    )
}

#[cold]
#[optimize(size)]
#[inline(never)]
pub(crate) fn typed(error: StorageError) -> Fault {
    Box::new(error.into())
}

pub(crate) fn text<'v>(value: &'v Value, name: &str) -> Option<&'v str> {
    value.get(name).and_then(Value::as_str)
}

/// Whether `value` holds the field `name` as something other than `null`.
pub(crate) fn given<'v>(value: &'v Value, name: &str) -> Option<&'v Value> {
    value.get(name).filter(|held| !matches!(held, Value::Null))
}

pub(crate) fn count(value: Option<&Value>) -> Option<usize> {
    match value {
        Some(Value::Float64(n)) if *n >= 0.0 && n.fract() == 0.0 => Some(*n as usize),
        Some(Value::Int64(n)) if *n >= 0 => usize::try_from(*n).ok(),
        _ => None,
    }
}

impl<'a, 'e> Session<'a, 'e> {
    pub(crate) fn new(env: &'a mut Env<'e>, state: &'a mut State) -> Self {
        Self {
            env,
            state,
            requests: Vec::new(),
            answer: Vec::new(),
            row: Vec::new(),
            failure: None,
        }
    }

    /// The definition of `table`. A table of the deployment's own is the deployment's to reach
    /// (`deployment`); a name in no schema is unknown.
    pub(crate) fn def(&mut self, table: &str) -> Result<Arc<TableDef>, Fault> {
        match self.env.store.table(table) {
            Ok(def) => Ok(def),
            Err(_) if self.env.registry.hosts(table) => {
                Err(self.deployment(&format!("non-replicated table {table}")))
            }
            Err(_) => Err(fault(
                "EMBEDDED_INVALID_ARGUMENT",
                &format!("unknown table: {table}"),
            )),
        }
    }

    /// A reach of what only the deployment holds, `what`: a replicated mutation's commits nothing
    /// and is the deployment's to decide, whatever its handler does with the refusal, as a withheld
    /// row's is (docs/spec/mutations/replay.yaml, Deployment); a local function's and a query's
    /// are refused as the deployment refuses them.
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn deployment(&mut self, what: &str) -> Fault {
        if self.state.device {
            return unsupported(&format!("Local functions cannot access {what}."));
        }
        if !self.state.mutation {
            return unsupported(&format!("Replicated functions cannot access {what}."));
        }
        self.state.forwarded = true;
        typed(StorageError::Pending(format!(
            "{what}, which the deployment holds"
        )))
    }

    /// Refuses a table the function's placement may not reach.
    pub(crate) fn view(&self, def: &TableDef) -> Result<(), Fault> {
        if !self.state.device && def.placement != TablePlacement::Replicated {
            return Err(unsupported(&format!(
                "Replicated functions cannot access device table {}.",
                def.name
            )));
        }
        Ok(())
    }

    /// The length of the hosted ids a table's rows hold, which a document is measured with.
    pub(crate) fn hosted(&mut self, def: &TableDef) -> Result<usize, Fault> {
        if def.placement != TablePlacement::Replicated {
            return Ok(Limits::SHORTEST_ID);
        }
        if let Some(&length) = self.state.hosted.get(&def.name) {
            return Ok(length);
        }
        let length = self
            .env
            .store
            .id()
            .hosted()
            .length(&def.name)
            .map_err(typed)?;
        self.state.hosted.insert(def.name.clone(), length);
        Ok(length)
    }

    /// The id the row `id` of `table` names is filed under, or `None` when no mapping knows it.
    pub(crate) fn mapped(
        &self,
        table: &str,
        id: value::RowId<'_>,
    ) -> Result<Option<String>, Fault> {
        Ok(
            match self.env.store.id().resolve(table, id).map_err(typed)? {
                Filing::Unbound { .. } => None,
                filing => Some(filing.into_id()),
            },
        )
    }

    /// A document's size as Convex counts it, its `_id` the hosted id its table's rows hold.
    pub(crate) fn measure(&mut self, def: &TableDef, document: &Object) -> Result<usize, Fault> {
        let hosted = self.hosted(def)?;
        let id_length = document
            .get("_id")
            .and_then(Value::as_str)
            .map_or(hosted, str::len);
        Ok((document.size() + hosted).saturating_sub(id_length))
    }

    /// docs/spec/queries/watches.yaml, Fields
    pub(crate) fn unread(&mut self, def: &TableDef, error: StorageError) -> Fault {
        if matches!(error, StorageError::Pending(_)) {
            self.state.tracker.table(&def.name);
            for field in &def.merge_fields {
                self.state.tracker.read(&def.name, &field.field);
            }
        }
        typed(error)
    }

    /// Whether the row `id` belongs to `table`: an id minted for it, or a hosted id, which only
    /// `table`'s own mapping answers as a row id.
    fn belongs(table: &str, id: value::RowId<'_>, def: &TableDef) -> bool {
        id.table()
            .is_none_or(|minted| minted == table || minted == def.name)
    }

    /// docs/spec/mutations/nested.yaml, Serial
    fn framed(&self, argument: &Value) -> Option<(Scope, bool)> {
        let at = count(argument.get("frame"))?;
        let frames = &self.state.frames;
        let caller = frames.get(at).filter(|_| at + 1 < frames.len())?;
        let mutation = frames[at + 1..]
            .iter()
            .find_map(|frame| frame.stale.as_ref().map(|(mutation, _)| *mutation))
            .unwrap_or(self.state.mutation);
        Some((caller.scope, mutation))
    }

    fn op(&mut self, op: u32, argument: &Value, document: &[u8]) -> Result<Reply, Fault> {
        let Some((scope, mutation)) = self.framed(argument) else {
            let embedded = self
                .state
                .top()
                .is_some_and(|frame| frame.scope == Scope::Embedded);
            return self.scoped(op, argument, document, embedded);
        };
        let running = std::mem::replace(&mut self.state.mutation, mutation);
        let reply = self.scoped(op, argument, document, scope == Scope::Embedded);
        self.state.mutation = running;
        reply
    }

    fn scoped(
        &mut self,
        op: u32,
        argument: &Value,
        document: &[u8],
        embedded: bool,
    ) -> Result<Reply, Fault> {
        let scoped;
        let argument = if embedded {
            scoped = Self::prefixed(op, argument);
            &scoped
        } else {
            argument
        };
        match op {
            op::GET => {
                return self
                    .got(argument)
                    .map(|(answer, row)| Reply::Row(answer, row));
            }
            op::NEXT => return self.next(argument).map(Reply::Encoded),
            op::PAGE => return self.page(argument).map(Reply::Encoded),
            _ => {}
        }
        Ok(Reply::Value(match op {
            op::STREAM => self.stream(argument)?,
            op::CLEANUP => self.cleanup(argument)?,
            op::COUNT => self.count_rows(argument)?,
            op::NORMALIZE => self.normalize(argument)?,
            op::IDENTITY => self.state.identity.clone().unwrap_or(Value::Null),
            op::FILE_URL => self.file_url(argument)?,
            op::FILE_METADATA => self.file_metadata(argument)?,
            op::ENVIRONMENT => Value::Null,
            op::FUNCTION_METADATA => self.function_metadata(),
            op::TRANSACTION_METRICS => self.state.meter.metrics(),
            op::DEPLOYMENT_METADATA => self.deployment_metadata()?,
            op::SNAPSHOT => self.snapshot()?,
            op::REQUEST_METADATA => self.request_metadata(),
            op::INSERT => self.insert(argument, document)?,
            op::PATCH => self.patch(argument, document)?,
            op::REPLACE => self.replace(argument, document)?,
            op::DELETE => self.delete(argument)?,
            op::SCHEDULE => self.schedule(argument)?,
            op::CANCEL => self.cancel(argument)?,
            op::FILE_DELETE => self.file_delete(argument)?,
            op::UPLOAD_URL => self.upload_url(),
            op::NEST => self.nest(argument)?,
            op::UNNEST => self.unnest(argument)?,
            op::REWIND => self.rewind()?,
            op::LOG => {
                self.state.logs += 1;
                Value::Null
            }
            op::TABLES => self.tables(),
            op::BUILT => self.built(argument)?,
            op::DISCLOSE => self.disclose(argument),
            op::REVISION => self.revision(argument)?,
            op::FILE_STORE => self.file_store(argument)?,
            op::FILE_GET => self.file_get(argument)?,
            op::KEYS => self.keys(argument)?,
            op::SIGN_JWT => return Err(self.deployment("ctx.auth.signJwt(), the deployment's key")),
            _ => {
                return Err(fault(
                    "EMBEDDED_INVARIANT",
                    &format!("no port operation {op}"),
                ));
            }
        }))
    }

    /// Whether the running function is the application's, whose rows a push names; the embedded
    /// component's are the device's alone.
    pub(super) fn root(&self) -> bool {
        self.state
            .top()
            .is_none_or(|frame| frame.scope == Scope::Root)
    }

    /// The argument of a port operation as the store names its tables: an embedded component
    /// function addresses its own tables by their names, and the store holds them under a prefix.
    #[inline(never)]
    fn prefixed(op: u32, argument: &Value) -> Value {
        let Value::Object(fields) = argument else {
            return argument.clone();
        };
        let mut fields = fields.clone();
        let prefix = |name: &str| format!("{EMBEDDED_PREFIX}{name}");
        match op {
            op::GET
            | op::COUNT
            | op::NORMALIZE
            | op::INSERT
            | op::PATCH
            | op::REPLACE
            | op::DELETE
                if let Some(table) = text(argument, "table") =>
            {
                fields.insert("table", Value::String(prefix(table)));
            }
            op::STREAM | op::PAGE if let Some(Value::Object(query)) = argument.get("query") => {
                let mut query = query.clone();
                if let Some(Value::Object(source)) = query.get("source") {
                    let mut source = source.clone();
                    for field in ["tableName", "indexName"] {
                        if let Some(name) = source.get(field).and_then(Value::as_str) {
                            source.insert(field, Value::String(prefix(name)));
                        }
                    }
                    query.insert("source", Value::Object(source));
                }
                fields.insert("query", Value::Object(query));
            }
            _ => {}
        }
        Value::Object(fields)
    }

    fn answer_with(&mut self, op: u32, args: &[u8]) -> Answer<'_> {
        let (argument, document) = Self::argument(op, args, self.env.names);
        match self.op(op, &argument, document) {
            Ok(Reply::Value(value)) => {
                self.answer = value.encode();
                Ok(Answered {
                    value: &self.answer,
                    row: None,
                })
            }
            Ok(Reply::Encoded(answer)) => {
                self.answer = answer;
                Ok(Answered {
                    value: &self.answer,
                    row: None,
                })
            }
            Ok(Reply::Row(answer, row)) => {
                self.answer = answer;
                self.row = row;
                Ok(Answered {
                    value: &self.answer,
                    row: Some(&self.row),
                })
            }
            Err(failure) => Err(rejected(self.failure.insert(failure))),
        }
    }

    /// A port operation's argument, decoded but for a write's document, its `value`, which stays
    /// the bytes it arrived in: it crosses into the store as them, never built.
    fn argument<'b>(op: u32, args: &'b [u8], names: &mut value::Names) -> (Value, &'b [u8]) {
        if !matches!(op, op::INSERT | op::PATCH | op::REPLACE) {
            return (Value::decode_with(args, names).unwrap_or(Value::Null), &[]);
        }
        let mut input = Reader::new(args);
        let mut argument = Object::new();
        let mut document: &[u8] = &[];
        let mut read = || -> Result<(), value::Refusal> {
            if input.byte()? != Tag::OBJECT {
                return Err(input.refusal_at(0, "an object"));
            }
            for _ in 0..input.count()? {
                let name = input.text()?;
                if name == "value" {
                    document = Value::span(&mut input)?;
                } else {
                    argument.insert(name, Value::read(&mut input)?);
                }
            }
            input.finish()
        };
        match read() {
            Ok(()) => (Value::Object(argument), document),
            Err(_) => (Value::Null, &[]),
        }
    }

    pub(super) fn get(&mut self, argument: &Value) -> Result<Value, Fault> {
        match self.locate(argument)? {
            Located::Answered(row) => Value::decode(&row).map_err(|refusal| page_fault(&refusal)),
            Located::Row(def, local) => match self.row_of(&def, &local)? {
                Some(row) => Value::decode(&row).map_err(|refusal| page_fault(&refusal)),
                None => Ok(Value::Null),
            },
        }
    }

    /// `db.get`'s answer, encoded: `{ table, unbuilt }`, the table the core found the row in,
    /// which a hosted id does not spell, and what `hand` says of it, and the row the engine sets
    /// on it as `row`, handed on as the store read it, never written again.
    #[inline(never)]
    fn got(&mut self, argument: &Value) -> Result<(Vec<u8>, Vec<u8>), Fault> {
        #[cfg(feature = "counters")]
        let _phase = storage::Phase::enter("get");
        let mut handed = Buffer::default();
        let (row, table) = match self.locate(argument)? {
            Located::Row(def, local) => match self.row_of(&def, &local)? {
                Some(row) => {
                    let end = row.len();
                    handed.replace(row, vec![end]);
                    Self::hand(&def, &mut handed)?;
                    (None, Some(def))
                }
                None => (Some(vec![Tag::NULL]), Some(def)),
            },
            Located::Answered(row) => (Some(row), None),
        };
        #[cfg(feature = "counters")]
        let _answer = storage::Phase::enter("get answer");
        let write = |out: &mut Writer| {
            out.byte(Tag::OBJECT);
            out.count(2);
            out.str("table");
            match &table {
                Some(def) => {
                    out.byte(Tag::STRING);
                    out.str(&def.name);
                }
                None => out.byte(Tag::NULL),
            }
            out.str("unbuilt");
            handed.write_unbuilt(out);
        };
        let mut measured = Writer::measure();
        write(&mut measured);
        let mut out = Writer::with_capacity(measured.size());
        write(&mut out);
        Ok((out.finish(), row.unwrap_or_else(|| handed.bytes())))
    }

    /// The row `db.get` names, or what it answers without one.
    fn locate(&mut self, argument: &Value) -> Result<Located, Fault> {
        let id = text(argument, "id").ok_or_else(|| invalid("get names an id"))?;
        let given_system = argument.get("system").and_then(Value::as_bool) == Some(true);
        let Some(row) = value::RowId::decode(id) else {
            return Err(undecodable(
                if given_system { "system.get" } else { "get" },
                id,
            ));
        };
        let named = given(argument, "table").and_then(Value::as_str);
        if given_system {
            return self.system_get(named, id).map(Located::Answered);
        }
        let minted = row.table();
        let numbered = match named.or(minted) {
            Some(_) => None,
            None => self.env.store.id().owner(row).map_err(typed)?,
        };
        let table = named.or(minted).or(numbered.as_deref()).unwrap_or("");
        if table.is_empty() {
            // docs/spec/storage/ids.md, Unlanded
            if !self.state.mutation {
                self.state.tracker.unnamed(vec![id.to_owned()]);
            }
            self.state.tracker.read_point(false, None);
            return Ok(Located::Answered(vec![Tag::NULL]));
        }
        if system(table) {
            return Err(fault(
                "EMBEDDED_INVALID_ARGUMENT",
                "System tables can only be accessed with db.system.",
            ));
        }
        let def = self.def(table)?;
        self.view(&def)?;
        self.state.meter.point(&def.name, id).map_err(typed)?;
        let local = if minted.is_none() {
            let Some(local) = self.mapped(&def.name, row)? else {
                self.foreign("get", named, row)?;
                if !self.state.mutation {
                    self.state.tracker.doc(&def.name, id);
                }
                self.state.tracker.read_point(false, None);
                if self
                    .env
                    .store
                    .remote()
                    .doc()
                    .named(&def.name, id)
                    .map_err(typed)?
                {
                    self.withhold(&def.name, id)?;
                }
                return Ok(Located::Answered(vec![Tag::NULL]));
            };
            local
        } else if Self::belongs(table, row, &def) {
            let filing = self
                .env
                .store
                .id()
                .resolve(minted.unwrap_or_default(), row)
                .map_err(typed)?;
            if matches!(filing, Filing::Unbound { .. }) {
                self.state.tracker.unnamed(vec![id.to_owned()]);
            }
            filing.into_id()
        } else {
            return Err(mismatch("get", table, minted.unwrap_or_default()));
        };
        Ok(Located::Row(def, local))
    }

    fn unstored(&self, table: &str, id: &str) -> Result<bool, Fault> {
        self.env
            .store
            .remote()
            .doc()
            .unstored(table, id)
            .map_err(typed)
    }

    /// A read or write naming a row a held page withholds: a query's run answers nothing offline
    /// (docs/spec/queries/watches.yaml, Named), and a mutation's commits nothing, whatever its
    /// handler does with the refusal (docs/spec/fields/disclosure.yaml, Withheld).
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn withhold(&mut self, table: &str, id: &str) -> Result<(), Fault> {
        self.state.tracker.unreturned = true;
        if !self.state.mutation {
            return Ok(());
        }
        self.state.forwarded = true;
        Err(typed(StorageError::Pending(format!("{table} row {id}"))))
    }

    /// `written`, a row of `failed` a held page withholds refused as one.
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn unwritten(&mut self, write: &RunWrite, failed: StorageError) -> Fault {
        let (RunWrite::Patch { table, id, .. }
        | RunWrite::Replace { table, id, .. }
        | RunWrite::Delete { table, id, .. }) = write
        else {
            return typed(failed);
        };
        match self.unstored(table, id) {
            Ok(true) => self
                .withhold(table, id)
                .map_or_else(|fault| fault, |()| typed(failed)),
            _ => typed(failed),
        }
    }

    /// The row `id` of `def` as this run reads it, encoded and charged; `None` when no row holds
    /// it. A mutation reads through what it staged, with every collaborative field built; a query
    /// reads the stored row's bytes, building no document.
    fn row_of(&mut self, def: &Arc<TableDef>, id: &str) -> Result<Option<Vec<u8>>, Fault> {
        #[cfg(feature = "counters")]
        let _phase = storage::Phase::enter("get row_of");
        if self.state.mutation {
            let read = self.written(def, id)?;
            if read.is_some() {
                self.state.tracker.doc(&def.name, id);
            }
            return Ok(read);
        }
        self.state.tracker.doc(&def.name, id);
        let stored = self
            .env
            .store
            .doc()
            .row(&def.name, id)
            .map_err(|error| self.unread(def, error))?;
        self.state.tracker.read_point(stored.is_some(), Some(id));
        let Some((row, fields)) = stored else {
            if self.unstored(&def.name, id)? {
                self.withhold(&def.name, id)?;
            }
            return Ok(None);
        };
        let size = storage::DocumentSize::sized(fields, self.hosted(def)?);
        self.state.meter.read(&def.name, size).map_err(typed)?;
        Ok(Some(row))
    }

    /// docs/spec/sync/keys.yaml, Added: a membership write this device owes an entry for, refused
    /// while the deployment would decide the call or before this device holds its keys.
    fn owing(&mut self, table: &str, write: &str) -> Result<(), Fault> {
        self.state.members = true;
        if self.state.forwarded {
            return Err(typed(StorageError::Pending(format!(
                "{write} {table} while the deployment would decide the call"
            ))));
        }
        if self.env.sealer.keyless() {
            return Err(typed(StorageError::Pending(format!(
                "{write} {table} before this device holds its keys"
            ))));
        }
        Ok(())
    }

    /// docs/spec/sync/keys.yaml, Added: a patch (`unset` named) or replace of the held membership
    /// row `id` of `def` to `fields` that names another user or audience than the row does as this
    /// run reads it, kept as the row stood before this run first moved it; a write to a row this
    /// device does not hold is the deployment's to decide.
    fn moving(
        &mut self,
        def: &TableDef,
        id: &str,
        fields: &Document<'_>,
        unset: Option<&[String]>,
    ) -> Result<(), Fault> {
        let Some(named) = self.env.sealer.named(&def.name) else {
            return Ok(());
        };
        if !self.state.mutation {
            return Ok(());
        }
        let Some(current) = self.written(def, id)? else {
            return Ok(());
        };
        let current = Value::decode(&current).map_err(|refusal| page_fault(&refusal))?;
        let moves = named.iter().any(|name| {
            let held = current.get(name);
            match fields.fields.iter().find(|(field, _)| *field == name) {
                Some((_, bytes)) => Value::decode(bytes).ok().as_ref() != held,
                None => held.is_some() && unset.is_none_or(|unset| unset.contains(name)),
            }
        });
        if !moves {
            return Ok(());
        }
        self.owing(&def.name, "a write to")?;
        if !self
            .state
            .moved
            .iter()
            .any(|(table, row, _)| *table == def.name && row == id)
        {
            self.state
                .moved
                .push((def.name.clone(), id.to_owned(), current));
        }
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Departed: the row `id` of `def` as it stood before the run first
    /// wrote an audience field of a sealed field of it, by a replace or a patch setting or unsetting
    /// one, which the run's commit seals again to where it moved.
    fn audienced(
        &mut self,
        def: &TableDef,
        id: &str,
        patched: Option<(&Document<'_>, &[String])>,
    ) -> Result<(), Fault> {
        if !self.state.mutation
            || self
                .state
                .audienced
                .iter()
                .any(|(table, row, _, _)| *table == def.name && row == id)
        {
            return Ok(());
        }
        let audiences = self.env.sealer.audienced(&def.name);
        let writes = match patched {
            None => !audiences.is_empty(),
            Some((fields, unset)) => audiences.iter().any(|audience| {
                fields.fields.iter().any(|(field, _)| field == audience)
                    || unset.iter().any(|field| field == audience)
            }),
        };
        if !writes {
            return Ok(());
        }
        let Some(read) = self.env.store.run().read(&def.name, id).map_err(typed)? else {
            return Ok(());
        };
        let before = Value::decode(&read.row).map_err(|refusal| page_fault(&refusal))?;
        let root = self.root();
        self.state
            .audienced
            .push((def.name.clone(), id.to_owned(), before, root));
        Ok(())
    }

    /// The row `id` of `def` as a mutation reads it, through what it staged, with every
    /// collaborative field built, charged, in the value encoding.
    fn written(&mut self, def: &TableDef, id: &str) -> Result<Option<Vec<u8>>, Fault> {
        let Some(read) = self.env.store.run().read(&def.name, id).map_err(typed)? else {
            if self.unstored(&def.name, id)? {
                self.withhold(&def.name, id)?;
            }
            return Ok(None);
        };
        self.state
            .meter
            .rows(&def.name, 1, read.size)
            .map_err(typed)?;
        self.state.meter.held(&def.name, id).map_err(typed)?;
        Ok(Some(read.row))
    }

    #[inline(never)]
    fn normalize(&mut self, argument: &Value) -> Result<Value, Fault> {
        let table = text(argument, "table").unwrap_or("");
        let id = text(argument, "id").unwrap_or("");
        let is_system = system(table);
        let def = if is_system {
            None
        } else {
            match self.env.store.table(table) {
                Ok(def) => Some(def),
                Err(_) => return Ok(Value::Null),
            }
        };
        let name = def.as_ref().map_or(table, |def| def.name.as_str());
        let row = value::RowId::decode(id);
        let Some(row @ value::RowId::Hosted { number: held, .. }) = row else {
            return Ok(match row {
                Some(row @ value::RowId::Minted { table: minted, .. })
                    if minted == table || minted == name =>
                {
                    let filing = self.env.store.id().resolve(minted, row).map_err(typed)?;
                    let replicated = def
                        .as_ref()
                        .is_none_or(|def| def.placement == TablePlacement::Replicated);
                    if !replicated || !matches!(filing, Filing::Unbound { .. }) {
                        return Ok(Value::String(filing.into_id()));
                    }
                    if self.minted_here(minted, id) {
                        return Ok(Value::String(filing.into_id()));
                    }
                    if is_system {
                        return Ok(Value::Null);
                    }
                    // docs/spec/storage/ids.md, Normalize
                    let behind = match value::Minted::decode(id) {
                        Some(minted_id) => self
                            .env
                            .store
                            .id()
                            .hosted()
                            .behind(name, &minted_id)
                            .map_err(typed)?,
                        None => None,
                    };
                    if behind.is_none() {
                        self.state.tracker.table(name);
                    }
                    Value::String(behind.unwrap_or_else(|| filing.into_id()))
                }
                _ => Value::Null,
            });
        };
        let ids = self.env.store.id();
        let number = ids.hosted().number(name).map_err(typed)?;
        let owner = match number {
            Some(_) => None,
            None => ids.owner(row).map_err(typed)?,
        };
        if number.is_some_and(|number| number != held) || owner.is_some_and(|owner| owner != name) {
            return Ok(Value::Null);
        }
        Ok(Value::String(
            self.mapped(name, row)?.unwrap_or_else(|| id.to_owned()),
        ))
    }

    /// Whether this run minted `id` of `table`: a row it inserted, a file it stored or a job it
    /// scheduled, none filed before its commit.
    fn minted_here(&self, table: &str, id: &str) -> bool {
        self.state.mutation
            && match table {
                "_storage" => self.state.effects.files.contains(id),
                "_scheduled_functions" => self.state.effects.schedules.contains(id),
                _ => self.env.store.run().minted(table, id),
            }
    }

    fn function_metadata(&self) -> Value {
        let name = self.state.top().map_or_default(|frame| frame.name.as_str());
        let mut out = Object::new();
        out.insert("name", Value::String(canonical(name).to_owned()));
        out.insert("componentPath", Value::String(String::new()));
        Value::Object(out)
    }

    #[inline(never)]
    fn deployment_metadata(&self) -> Result<Value, Fault> {
        match self.env.store.deployment().read().map_err(typed)? {
            Some(held) => Ok(held),
            None => Err(fault(
                "EMBEDDED_OFFLINE",
                "The device has not connected to its deployment yet, so it does not know the deployment's metadata.",
            )),
        }
    }

    #[inline(never)]
    fn snapshot(&mut self) -> Result<Value, Fault> {
        let at = if let Some(at) = self.state.snapshot {
            at
        } else {
            let at = self.env.store.clock().commit().map_err(typed)?;
            self.state.snapshot = Some(at);
            at
        };
        Ok(Value::Int64(at))
    }

    fn request_metadata(&self) -> Value {
        let mut out = Object::new();
        out.insert("ip", Value::Null);
        out.insert("userAgent", Value::Null);
        out.insert("requestId", Value::String(self.state.request_id.clone()));
        out.insert(
            "scheduledFunctionId",
            self.state.job.clone().map_or(Value::Null, Value::String),
        );
        out.insert(
            "authToken",
            self.state.token.clone().map_or(Value::Null, Value::String),
        );
        Value::Object(out)
    }

    /// Each table whose rows carry collaborative fields, with those fields and whether a row may
    /// lack them.
    fn tables(&self) -> Value {
        let mut out = Object::new();
        for def in self.env.store.tables() {
            if def.merge_fields.is_empty() || def.name.starts_with('_') {
                continue;
            }
            let fields = def
                .merge_fields
                .iter()
                .map(|field| {
                    let mut entry = Object::new();
                    entry.insert("field", Value::String(field.field.clone()));
                    entry.insert("optional", Value::Boolean(field.optional));
                    Value::Object(entry)
                })
                .collect();
            out.insert(def.name.as_str(), Value::Array(fields));
        }
        Value::Object(out)
    }

    /// Hands `rows` of `def` to a handler (`Disclosure.watch`), each the value encoding of its
    /// document: a key the row lacks of a required field stands in the row as `null`, where a row holding the field holds it, and `rows` flags which
    /// keys stand so, row by row, each row's keys in name order (docs/spec/fields/disclosure.yaml,
    /// Absent). The store's own tables declare none to the handler (`tables`).
    pub(crate) fn hand(def: &TableDef, rows: &mut Buffer) -> Result<(), Fault> {
        rows.width = 0;
        if def.merge_fields.is_empty() || def.name.starts_with('_') {
            return Ok(());
        }
        let mut roots: Vec<(&str, Vec<&str>, bool)> = Vec::new();
        for field in &def.merge_fields {
            let key = field.field.as_str();
            match roots.binary_search_by(|(root, _, _)| (*root).cmp(key)) {
                Ok(at) => {
                    roots[at].1.push(&field.field);
                    roots[at].2 &= field.optional;
                }
                Err(at) => roots.insert(at, (key, vec![field.field.as_str()], field.optional)),
            }
        }
        let width = roots.len();
        let count = rows.len();
        let mut holds = vec![false; count * width];
        let mut unbuilt = vec![false; count * width];
        for (index, row) in rows.rows().enumerate() {
            if row.first() != Some(&Tag::OBJECT) {
                continue;
            }
            Self::held_keys(row, &roots, &mut holds[index * width..])
                .map_err(|refusal| page_fault(&refusal))?;
            for (place, (_, _, optional)) in roots.iter().enumerate() {
                unbuilt[index * width + place] = !*optional && !holds[index * width + place];
            }
        }
        if unbuilt.contains(&true) {
            // Each null its name and tag, and a row's count at most a byte longer.
            let nulls: usize = unbuilt
                .iter()
                .zip(roots.iter().cycle())
                .filter(|(flag, _)| **flag)
                .map(|(_, (root, _, _))| Writer::width(root.len() as u64) + root.len() + 2)
                .sum();
            let held: usize = rows.rows().map(<[u8]>::len).sum();
            let mut bytes = Vec::with_capacity(held + nulls);
            let mut ends = Vec::with_capacity(count);
            for (index, row) in rows.rows().enumerate() {
                let flags = &unbuilt[index * width..(index + 1) * width];
                if flags.contains(&true) {
                    Self::with_nulls(row, &roots, flags, &mut bytes)
                        .map_err(|refusal| page_fault(&refusal))?;
                } else {
                    bytes.extend_from_slice(row);
                }
                ends.push(bytes.len());
            }
            rows.replace(bytes, ends);
        }
        rows.width = width;
        rows.unbuilt = unbuilt;
        Ok(())
    }

    /// Marks in `holds` each of `roots` the document `row` encodes holds as a top-level key;
    /// answers its `_id`.
    fn held_keys(
        row: &[u8],
        roots: &[(&str, Vec<&str>, bool)],
        holds: &mut [bool],
    ) -> Result<(), value::Refusal> {
        let mut input = Reader::new(row);
        input.byte()?;
        let mut place = 0;
        for _ in 0..input.count()? {
            let name = input.text()?;
            while roots.get(place).is_some_and(|(root, _, _)| *root < name) {
                place += 1;
            }
            if roots.get(place).is_some_and(|(root, _, _)| *root == name) {
                holds[place] = true;
            }
            Value::skip(&mut input)?;
        }
        Ok(())
    }

    /// Appends the document `row` encodes to `out` with each of `roots` that `flags` marks
    /// standing in it as `null`, in name order among its fields.
    fn with_nulls(
        row: &[u8],
        roots: &[(&str, Vec<&str>, bool)],
        flags: &[bool],
        bytes: &mut Vec<u8>,
    ) -> Result<(), value::Refusal> {
        let mut input = Reader::new(row);
        input.byte()?;
        let count = input.count()?;
        let mut nulls = roots
            .iter()
            .zip(flags)
            .filter(|(_, flag)| **flag)
            .map(|((root, _, _), _)| *root)
            .peekable();
        let name = |bytes: &mut Vec<u8>, name: &str| {
            Writer::varint(bytes, name.len() as u64);
            bytes.extend_from_slice(name.as_bytes());
        };
        bytes.push(Tag::OBJECT);
        Writer::varint(
            bytes,
            (count + flags.iter().filter(|flag| **flag).count()) as u64,
        );
        for _ in 0..count {
            let held = input.text()?;
            let value = Value::span(&mut input)?;
            while let Some(root) = nulls.next_if(|root| *root < held) {
                name(bytes, root);
                bytes.push(Tag::NULL);
            }
            name(bytes, held);
            bytes.extend_from_slice(value);
        }
        for root in nulls {
            name(bytes, root);
            bytes.push(Tag::NULL);
        }
        input.finish()
    }

    /// The value of the top-level key holding `fields` in each row `ids` and `times` name, with
    /// them built: `at` the index in `ids` of each row holding one, `values` its value, and
    /// `pending` the index of each row beside `read`, the one the handler read, holding a field
    /// the device lacks.
    #[inline(never)]
    fn built(&mut self, argument: &Value) -> Result<Value, Fault> {
        let table = text(argument, "table").unwrap_or("");
        let ids = argument
            .get("ids")
            .and_then(Value::as_array)
            .unwrap_or_default();
        let times = argument
            .get("times")
            .and_then(Value::as_array)
            .unwrap_or_default();
        let rows: Vec<(String, f64)> = ids
            .iter()
            .zip(times)
            .filter_map(|(id, time)| match (id, time) {
                (Value::String(id), Value::Float64(time)) => Some((id.clone(), *time)),
                _ => None,
            })
            .collect();
        let fields: Vec<String> = argument
            .get("fields")
            .and_then(Value::as_array)
            .map_or_else(Vec::new, |items| {
                items
                    .iter()
                    .filter_map(|item| item.as_str().map(str::to_owned))
                    .collect()
            });
        let root = fields.first().map_or_default(String::as_str);
        let builds = self
            .env
            .store
            .doc()
            .built(table, &rows, text(argument, "read"), root, &fields)
            .map_err(typed)?;
        self.state.tracker.unnamed(builds.unnamed);
        let built = builds.built;
        let mut at = Vec::with_capacity(built.len());
        let mut values = Vec::with_capacity(built.len());
        let mut pending = Vec::new();
        for (index, built) in built.into_iter().enumerate() {
            match built {
                Built::Held(value) => {
                    at.push(Value::Float64(index as f64));
                    values.push(value);
                }
                Built::Pending => pending.push(Value::Float64(index as f64)),
                Built::Absent => {}
            }
        }
        let mut out = Object::new();
        out.insert("at", Value::Array(at));
        out.insert("values", Value::Array(values));
        out.insert("pending", Value::Array(pending));
        Ok(Value::Object(out))
    }

    /// Records that the handler read collaborative `field` of `table`.
    #[inline(never)]
    fn disclose(&mut self, argument: &Value) -> Value {
        if let (Some(table), Some(field)) = (text(argument, "table"), text(argument, "field")) {
            self.state.tracker.read(table, field);
        }
        Value::Null
    }

    fn room(&self) -> Room {
        self.state.meter.room()
    }

    /// Stages one write, charging what it read and left.
    fn stage(
        &mut self,
        def: &TableDef,
        write: &RunWrite,
        value: &[u8],
        reads: bool,
        deferred: bool,
    ) -> Result<(), Fault> {
        let mut cost = vec![(Metric::DocumentsWritten, 1)];
        if reads {
            cost.push((Metric::DocumentsRead, 1));
        }
        self.state.meter.reserve(&cost).map_err(typed)?;
        let room = self.room();
        let written = self
            .env
            .store
            .run()
            .write(
                write,
                storage::RunRoom {
                    read: room.read,
                    written: room.written,
                },
                value,
            )
            .map_err(|failed| self.unwritten(write, failed))?;
        if reads {
            self.state
                .meter
                .rows(&def.name, 1, written.read)
                .map_err(typed)?;
        }
        self.state.meter.write(written.written).map_err(typed)?;
        let named = match write {
            RunWrite::Insert { .. } => self.env.store.named(&def.name).map_err(typed)?,
            _ => false,
        };
        let meter = &mut self.state.meter;
        match write {
            RunWrite::Insert { id, .. } => {
                meter
                    .inserted(&def.name, id, written.written, named)
                    .map_err(typed)?;
                meter.merged(&def.name, id, written.written, &written.merged, false)
            }
            RunWrite::Delete { id, .. } => meter.deleted(&def.name, id, def.merge_fields.len()),
            RunWrite::Patch { id, .. } | RunWrite::Replace { id, .. } => meter.rewritten(
                &def.name,
                id,
                written.read,
                written.written,
                &written.merged,
                deferred && !written.presence,
                !def.merge_fields.is_empty(),
            ),
        }
        .map_err(typed)
    }

    #[inline(never)]
    fn insert(&mut self, argument: &Value, document: &[u8]) -> Result<Value, Fault> {
        let table = text(argument, "table").unwrap_or("");
        if system(table) {
            return Err(fault(
                "EMBEDDED_INVALID_ARGUMENT",
                "System tables (prefixed with `_`) are read-only.",
            ));
        }
        let fields = Document::object("insert", document)?;
        let def = self.def(table)?;
        self.view(&def)?;
        if fields.has("_id") {
            return Err(fault(
                "EMBEDDED_INVALID_ARGUMENT",
                "insert: document must not contain the system field \"_id\"",
            ));
        }
        if fields.has("_creationTime") {
            return Err(fault(
                "EMBEDDED_INVALID_ARGUMENT",
                "insert: document must not contain the system field \"_creationTime\"",
            ));
        }
        if self.state.device && def.placement == TablePlacement::Replicated {
            return Err(unsupported(&format!(
                "Local functions cannot insert replicated table {table}."
            )));
        }
        if self.state.mutation && self.env.sealer.membership(&def.name) {
            self.state.members = true;
            if self.state.forwarded {
                return Err(typed(StorageError::Pending(format!(
                    "an insert into {table} while the deployment would decide the call"
                ))));
            }
            if self.env.sealer.keyless() {
                return Err(typed(StorageError::Pending(format!(
                    "an insert into {table} before this device holds its keys"
                ))));
            }
        }
        let id = self.env.ids.fresh(table);
        let write = RunWrite::Insert {
            table: def.name.clone(),
            id: id.clone(),
            root: self.root(),
        };
        self.stage(&def, &write, &fields.encode(), false, false)?;
        Ok(Value::String(id))
    }

    /// The device's id for the row a write names, or `None` when no mapping knows it.
    fn target(
        &self,
        def: &TableDef,
        id: &str,
        row: Option<value::RowId<'_>>,
    ) -> Result<Option<String>, Fault> {
        match row {
            Some(row @ value::RowId::Minted { table, .. }) => Ok(Some(
                self.env
                    .store
                    .id()
                    .resolve(table, row)
                    .map_err(typed)?
                    .into_id(),
            )),
            Some(row) => self.mapped(&def.name, row),
            None => Ok(Some(id.to_owned())),
        }
    }

    /// Refuses a write naming a row no mapping knows that a held page withholds.
    fn unnamed(&mut self, table: &str, id: &str) -> Result<(), Fault> {
        if self
            .env
            .store
            .remote()
            .doc()
            .named(table, id)
            .map_err(typed)?
        {
            self.withhold(table, id)?;
        }
        Ok(())
    }

    /// The table and id a write names: `table` when the call named it, else the id's own.
    fn named<'v>(&self, method: &str, argument: &'v Value) -> Result<(String, &'v str), Fault> {
        let id = text(argument, "id").ok_or_else(|| invalid("a write names an id"))?;
        let Some(row) = value::RowId::decode(id) else {
            return Err(undecodable(method, id));
        };
        let table = match given(argument, "table")
            .and_then(Value::as_str)
            .or_else(|| row.table())
        {
            Some(table) => table.to_owned(),
            None => self
                .env
                .store
                .id()
                .owner(row)
                .map_err(typed)?
                .unwrap_or_default(),
        };
        Ok((table, id))
    }

    /// Refuses as Convex does a hosted id the store files under another table than the one the
    /// call names; asked only once the id named no row of that table.
    fn foreign(
        &self,
        method: &str,
        named: Option<&str>,
        row: value::RowId<'_>,
    ) -> Result<(), Fault> {
        let Some(named) = named else {
            return Ok(());
        };
        match self.env.store.id().owner(row).map_err(typed)? {
            Some(actual) if actual != named => Err(mismatch(method, named, &actual)),
            _ => Ok(()),
        }
    }

    /// Takes the system fields out of a write's fields, which name the row it writes: `_id` here,
    /// answering `_creationTime` as the time it must match.
    fn system(method: &str, fields: &mut Document<'_>, id: &str) -> Result<Option<f64>, Fault> {
        if let Some(named) = fields.remove("_id") {
            let named = Value::decode(named).unwrap_or(Value::Null);
            if named.as_str() != Some(id) {
                let shown = named.as_str().unwrap_or("");
                return Err(fault(
                    "EMBEDDED_INVALID_ARGUMENT",
                    &format!("{method}: \"_id\" ({shown}) does not match the document id {id}"),
                ));
            }
        }
        match fields.remove("_creationTime").map(Value::decode) {
            None => Ok(None),
            Some(Ok(Value::Float64(time))) => Ok(Some(time)),
            Some(_) => Err(fault(
                "EMBEDDED_INVALID_ARGUMENT",
                &format!("{method}: \"_creationTime\" does not match the stored document"),
            )),
        }
    }

    #[inline(never)]
    fn patch(&mut self, argument: &Value, document: &[u8]) -> Result<Value, Fault> {
        let (table, named) = self.named("patch", argument)?;
        if system(&table) {
            return Err(fault(
                "EMBEDDED_INVALID_ARGUMENT",
                "System tables can only be accessed with db.system.",
            ));
        }
        let def = self.def(&table)?;
        self.view(&def)?;
        let row = value::RowId::decode(named);
        let Some(id) = self.target(&def, named, row)? else {
            if let Some(row) = row {
                self.foreign(
                    "patch",
                    given(argument, "table").and_then(Value::as_str),
                    row,
                )?;
            }
            self.unnamed(&def.name, named)?;
            return Err(fault(
                "EMBEDDED_INVALID_ARGUMENT",
                &format!("Update on nonexistent document ID {named}"),
            ));
        };
        if let Some(row) = row.filter(|row| !Self::belongs(&table, *row, &def)) {
            return Err(mismatch("patch", &table, row.table().unwrap_or_default()));
        }
        let mut fields = Document::object("patch", document)?;
        let time = Self::system("patch", &mut fields, &id)?;
        if self.state.device && def.placement == TablePlacement::Replicated {
            let field = fields.first().unwrap_or("");
            return Err(unsupported(&format!(
                "Local functions cannot write replicated field {}.{field}.",
                def.name
            )));
        }
        let unset: Vec<String> =
            argument
                .get("unset")
                .and_then(Value::as_array)
                .map_or_else(Vec::new, |names| {
                    names
                        .iter()
                        .filter_map(|name| name.as_str().map(str::to_owned))
                        .collect()
                });
        self.state.meter.point(&def.name, &id).map_err(typed)?;
        self.moving(&def, &id, &fields, Some(&unset))?;
        self.audienced(&def, &id, Some((&fields, &unset)))?;
        let deferred = fields
            .fields
            .iter()
            .map(|(name, _)| *name)
            .chain(unset.iter().map(String::as_str))
            .all(|name| def.merge_fields.iter().any(|merged| merged.field == name));
        let write = RunWrite::Patch {
            table: def.name.clone(),
            id,
            unset,
            time,
            root: self.root(),
        };
        self.stage(&def, &write, &fields.encode(), true, deferred)?;
        Ok(Value::Null)
    }

    #[inline(never)]
    fn replace(&mut self, argument: &Value, document: &[u8]) -> Result<Value, Fault> {
        let (table, named) = self.named("replace", argument)?;
        let def = self.def(&table)?;
        self.view(&def)?;
        let row = value::RowId::decode(named);
        let Some(id) = self.target(&def, named, row)? else {
            if let Some(row) = row {
                self.foreign(
                    "replace",
                    given(argument, "table").and_then(Value::as_str),
                    row,
                )?;
            }
            self.unnamed(&def.name, named)?;
            return Err(fault(
                "EMBEDDED_INVALID_ARGUMENT",
                &format!("Replace on nonexistent document ID {named}"),
            ));
        };
        if let Some(row) = row.filter(|row| !Self::belongs(&table, *row, &def)) {
            return Err(mismatch("replace", &table, row.table().unwrap_or_default()));
        }
        let mut fields = Document::object("replace", document)?;
        let time = Self::system("replace", &mut fields, &id)?;
        if self.state.device && def.placement == TablePlacement::Replicated {
            return Err(unsupported(&format!(
                "Local functions cannot replace replicated table {table}."
            )));
        }
        self.state.meter.point(&def.name, &id).map_err(typed)?;
        self.moving(&def, &id, &fields, None)?;
        self.audienced(&def, &id, None)?;
        let write = RunWrite::Replace {
            table: def.name.clone(),
            id,
            time,
            root: self.root(),
        };
        self.stage(&def, &write, &fields.encode(), true, false)?;
        Ok(Value::Null)
    }

    #[inline(never)]
    fn delete(&mut self, argument: &Value) -> Result<Value, Fault> {
        let (table, named) = self.named("delete", argument)?;
        let def = self.def(&table)?;
        let row = value::RowId::decode(named);
        let Some(id) = self.target(&def, named, row)? else {
            if let Some(row) = row {
                self.foreign(
                    "delete",
                    given(argument, "table").and_then(Value::as_str),
                    row,
                )?;
            }
            self.unnamed(&def.name, named)?;
            return Err(fault(
                "EMBEDDED_INVALID_ARGUMENT",
                &format!("Delete on nonexistent document ID {named}"),
            ));
        };
        if self.state.device && def.placement == TablePlacement::Replicated {
            return Err(unsupported(&format!(
                "Local functions cannot delete replicated table {table}."
            )));
        }
        if let Some(row) = row.filter(|row| !Self::belongs(&table, *row, &def)) {
            return Err(mismatch("delete", &table, row.table().unwrap_or_default()));
        }
        self.state.meter.point(&def.name, &id).map_err(typed)?;
        if self.state.mutation && self.env.sealer.membership(&def.name) {
            self.owing(&table, "a delete from")?;
            let moved = self
                .state
                .moved
                .iter()
                .position(|(moved, row, _)| *moved == def.name && *row == id)
                .map(|at| self.state.moved.swap_remove(at).2);
            let before = match moved {
                Some(before) => Some(before),
                None => self
                    .written(&def, &id)?
                    .map(|before| Value::decode(&before))
                    .transpose()
                    .map_err(|refusal| page_fault(&refusal))?,
            };
            if let Some(before) = before {
                self.state.removed.push((def.name.clone(), before));
            }
        }
        let write = RunWrite::Delete {
            table: def.name.clone(),
            id,
            root: self.root(),
        };
        self.stage(&def, &write, &[], true, false)?;
        Ok(Value::Null)
    }

    /// What a `schedule` of `name` is, refused where a function may not schedule it. A
    /// deployment's function the pack names is scheduled as any other: the device holds the job
    /// and never runs it, and the record's replay schedules it on the deployment
    /// (docs/spec/mutations/scheduler.yaml, Named).
    fn kind_of(&self, name: &str) -> Result<ScheduledFunctionKind, Fault> {
        let registry = &self.env.registry;
        let (kind, placement) = match registry.get(canonical(name)) {
            Some(function) => (function.kind, Some(function.placement)),
            None => (
                registry
                    .hosted(canonical(name))
                    .ok_or_else(|| super::missing(name))?,
                None,
            ),
        };
        let caller = self.state.top().map(|frame| frame.placement);
        if caller != Some(Placement::Local) && placement == Some(Placement::Local) {
            return Err(fault(
                "EMBEDDED_INVALID_ARGUMENT",
                &format!("{name} is a local function and cannot be scheduled."),
            ));
        }
        let kind = match kind {
            runtime::Kind::Mutation => ScheduledFunctionKind::Mutation,
            runtime::Kind::Action => ScheduledFunctionKind::Action,
            runtime::Kind::Query => {
                return Err(fault(
                    "EMBEDDED_INVALID_ARGUMENT",
                    &format!("{name} cannot be scheduled locally."),
                ));
            }
        };
        if caller == Some(Placement::Local) && placement != Some(Placement::Local) {
            return Err(fault(
                "EMBEDDED_INVALID_ARGUMENT",
                &format!(
                    "{name} is not a local function: a local function schedules local functions."
                ),
            ));
        }
        Ok(kind)
    }

    #[inline(never)]
    fn schedule(&mut self, argument: &Value) -> Result<Value, Fault> {
        let name = text(argument, "name")
            .ok_or_else(|| unsupported("A scheduled function is named by its path."))?;
        let kind = self.kind_of(name)?;
        let ts = match argument.get("ts") {
            Some(Value::Float64(ts)) => *ts,
            _ => {
                return Err(invalid(
                    "The invoke time must be a Date or a finite timestamp",
                ));
            }
        };
        let args = match argument.get("args") {
            Some(args @ Value::Object(_)) => args.clone(),
            _ => Value::Object(Object::new()),
        };
        let now = self.env.now.now_ms();
        let job = ScheduledJob {
            job_id: self.env.ids.fresh("_scheduled_functions"),
            kind,
            name: name.to_owned(),
            args,
            #[expect(clippy::cast_possible_truncation, reason = "a time in milliseconds")]
            due_time: (ts * 1000.0).trunc() as i64,
            state: storage::ScheduledState::Pending,
            created_time: now,
            updated_time: now,
            error: None,
        };
        self.state.meter.schedule(&job.args).map_err(typed)?;
        let id = job.job_id.clone();
        self.state.effects.schedules.push(&id, job);
        Ok(Value::String(id))
    }

    #[inline(never)]
    fn cancel(&mut self, argument: &Value) -> Result<Value, Fault> {
        let id = text(argument, "id").ok_or_else(|| invalid("cancel names a job"))?;
        if self.state.mutation && self.state.job.as_deref() == Some(id) {
            return Err(invalid("A mutation cannot cancel itself"));
        }
        self.state.effects.cancels.push(
            id,
            JobCompletion {
                job_id: id.to_owned(),
                now_ms: self.env.now.now_ms(),
            },
        );
        Ok(Value::Null)
    }

    /// The device's id for a file `storage_id` names, by the id this device minted or the hosted
    /// id it maps to.
    fn local_file<'s>(&self, row: Option<value::RowId<'s>>) -> Result<Option<Filing<'s>>, Fault> {
        row.map(|id| self.env.store.id().resolve("_storage", id))
            .transpose()
            .map_err(typed)
    }

    fn file_metadata_of(
        &mut self,
        storage_id: &str,
    ) -> Result<Option<storage::FileMetadata>, Fault> {
        if let Some((metadata, _)) = self.state.effects.files.get(storage_id) {
            return Ok((!self.state.effects.deletes.contains(storage_id)).then(|| metadata.clone()));
        }
        let row = value::RowId::decode(storage_id);
        let filing = self.local_file(row)?;
        let local = filing.as_ref().map_or(storage_id, Filing::id);
        if !self.state.mutation {
            self.state.tracker.doc("_storage", local);
            if local != storage_id {
                self.state.tracker.doc("_storage", storage_id);
            }
        }
        if self.state.effects.deletes.contains(local) {
            return Ok(None);
        }
        let metadata = self.env.store.file().read(local).map_err(typed)?;
        if metadata.is_none() {
            self.unheld(local, storage_id)?;
        }
        Ok(metadata)
    }

    /// Refuses a read of a file the device holds no metadata of while a held row names it, whose
    /// bytes are on their way: it is pending.
    pub(super) fn unheld(&mut self, local: &str, storage_id: &str) -> Result<(), Fault> {
        if self
            .env
            .store
            .download()
            .read(local)
            .map_err(typed)?
            .is_none()
        {
            return Ok(());
        }
        self.state.tracker.waiting = true;
        Err(pending_file(storage_id))
    }

    #[inline(never)]
    fn file_url(&mut self, argument: &Value) -> Result<Value, Fault> {
        let storage_id = text(argument, "storageId").unwrap_or("");
        let Some(metadata) = self.file_metadata_of(storage_id)? else {
            return Ok(Value::Null);
        };
        let opening = match self.env.sealer.opening(self.env.store, &metadata) {
            Ok(opening) => opening,
            Err(Unread::Loading) => {
                self.state.tracker.waiting = true;
                return Err(pending_file(storage_id));
            }
            Err(Unread::Refused(failure)) => {
                self.state.tracker.opened = true;
                return Err(Box::new(failure));
            }
        };
        self.state.tracker.opened |= opening.is_some();
        Ok(match self.env.urls.directory() {
            Some(directory) => exported(self.env.store, directory, &metadata, opening)?,
            None => Value::String(format!(
                "http://convex-embedded.local/__convex_embedded/file/{}",
                metadata.storage_id
            )),
        })
    }

    #[inline(never)]
    fn file_metadata(&mut self, argument: &Value) -> Result<Value, Fault> {
        let storage_id = text(argument, "storageId").unwrap_or("");
        Ok(match self.file_metadata_of(storage_id)? {
            None => Value::Null,
            Some(metadata) => {
                let mut out = Object::new();
                out.insert("storageId", Value::String(metadata.storage_id));
                out.insert("sha256", Value::String(metadata.sha256));
                out.insert("size", Value::Float64(metadata.size as f64));
                if let Some(content_type) = metadata.content_type {
                    out.insert("contentType", Value::String(content_type));
                }
                Value::Object(out)
            }
        })
    }

    #[inline(never)]
    fn file_delete(&mut self, argument: &Value) -> Result<Value, Fault> {
        let storage_id = text(argument, "storageId").unwrap_or("");
        if self.state.effects.files.contains(storage_id) {
            if self.state.effects.deletes.contains(storage_id) {
                return Err(fault(
                    "EMBEDDED_INVALID_ARGUMENT",
                    &format!("File {storage_id} not found"),
                ));
            }
            self.state
                .effects
                .deletes
                .push(storage_id, storage_id.to_owned());
            return Ok(Value::Null);
        }
        let local = self
            .local_file(value::RowId::decode(storage_id))?
            .map_or_else(|| storage_id.to_owned(), Filing::into_id);
        let gone = self.state.effects.deletes.contains(&local)
            || self.env.store.file().read(&local).map_err(typed)?.is_none();
        if gone {
            return Err(fault(
                "EMBEDDED_INVALID_ARGUMENT",
                &format!("File {storage_id} not found"),
            ));
        }
        self.state.effects.deletes.push(&local, local.clone());
        Ok(Value::Null)
    }

    /// `ctx.storage.store` in a mutation: the file, under an id the device mints, joins what the
    /// run's commit stores, so a mutation that throws stores nothing (docs/spec/files/storage.yaml, Stored).
    #[inline(never)]
    fn file_store(&mut self, argument: &Value) -> Result<Value, Fault> {
        let Some(Value::Bytes(bytes)) = argument.get("bytes") else {
            return Err(fault(
                "EMBEDDED_INVALID_ARGUMENT",
                "store() expects a Blob.",
            ));
        };
        let mut hasher = value::Hasher::new(value::Domain::FILE);
        hasher.fixed(bytes);
        let sha256 = hasher.finish();
        if let Some(expected) = text(argument, "sha256") {
            let actual = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, sha256);
            if expected != actual {
                return Err(fault(
                    "EMBEDDED_INVALID_ARGUMENT",
                    &format!("Sha256 mismatch. Expected: {expected} Actual: {actual}"),
                ));
            }
        }
        self.state.meter.stored(bytes.len()).map_err(typed)?;
        let mut bits = [0; 16];
        bits.copy_from_slice(&self.env.entropy.read()[..16]);
        let storage_id = value::Minted {
            table: "_storage",
            bits,
        }
        .text();
        let now = self.env.now.now_ms();
        let metadata = storage::FileMetadata {
            storage_id: storage_id.clone(),
            sha256: value::Hex::encode(&sha256),
            size: i64::try_from(bytes.len()).unwrap_or(i64::MAX),
            content_type: text(argument, "contentType")
                .filter(|held| !held.is_empty())
                .map(str::to_owned),
            source: None,
            created_time: now,
            updated_time: now,
        };
        let ordinal = u32::try_from(self.state.effects.files.len()).unwrap_or(u32::MAX);
        let frame = self.state.frame();
        if let Some(replay) = &mut self.state.replay {
            replay.files.push(storage::push::File {
                ordinal,
                storage_id: storage_id.clone(),
                frame,
            });
        }
        self.state
            .effects
            .files
            .push(&storage_id, (metadata, bytes.clone()));
        Ok(Value::String(storage_id))
    }

    /// `ctx.storage.get` in a mutation: a file the run stored answers the bytes it holds; any
    /// other is read from the store, its bytes counted once, as Convex counts a download.
    #[inline(never)]
    fn file_get(&mut self, argument: &Value) -> Result<Value, Fault> {
        let storage_id = text(argument, "storageId").unwrap_or("");
        if let Some((metadata, bytes)) = self.state.effects.files.get(storage_id) {
            if self.state.effects.deletes.contains(storage_id) {
                return Ok(Value::Null);
            }
            return Ok(blob(bytes.clone(), metadata.content_type.clone()));
        }
        let Some(metadata) = self.file_metadata_of(storage_id)? else {
            return Ok(Value::Null);
        };
        if !self.state.fetched.contains(&metadata.storage_id) {
            let size = usize::try_from(metadata.size).unwrap_or(usize::MAX);
            self.state.meter.fetched(size).map_err(typed)?;
            self.state.fetched.insert(metadata.storage_id.clone());
        }
        file_bytes(self.env.store, &metadata)
    }

    #[inline(never)]
    fn upload_url(&mut self) -> Value {
        let token = self
            .env
            .urls
            .token(self.env.entropy, &self.state.partition, self.env.now);
        self.state.effects.uploads += 1;
        Value::String(format!(
            "http://convex-embedded.local/__convex_embedded/upload/{token}"
        ))
    }
}

impl Port for Session<'_, '_> {
    fn read(&mut self, op: u32, args: &[u8]) -> Answer<'_> {
        self.answer_with(op, args)
    }

    fn write(&mut self, op: u32, args: &[u8]) -> Answer<'_> {
        self.answer_with(op, args)
    }

    fn effect(&mut self, op: u32, args: &[u8], effect: Effect) -> Result<(), Rejected<'_>> {
        let argument = Value::decode(args).unwrap_or(Value::Null);
        self.requests.push(Requested {
            effect,
            op,
            argument,
        });
        Ok(())
    }

    fn finish(&mut self, _run: RunId, outcome: Outcome<'_>) {
        #[cfg(feature = "counters")]
        let _phase = storage::Phase::enter("finish");
        self.state.finished = Some(match outcome {
            Outcome::Returned(bytes) => Finished::Returned(bytes.to_vec()),
            Outcome::Threw(thrown) => Finished::Threw(Box::new(thrown_failure(&thrown))),
            Outcome::Exceeded(message) => Finished::Exceeded(message.to_owned()),
        });
    }
}

/// A file as `ctx.storage.get` answers it: `{ bytes, contentType }`.
fn blob(bytes: Vec<u8>, content_type: Option<String>) -> Value {
    let mut out = Object::new();
    out.insert("bytes", Value::Bytes(bytes));
    out.insert(
        "contentType",
        content_type.map_or(Value::Null, Value::String),
    );
    Value::Object(out)
}

/// The bytes of the file `metadata` describes, as `ctx.storage.get` answers them, or `null` when
/// the store holds none.
pub(crate) fn file_bytes(
    store: &EmbeddedStore,
    metadata: &storage::FileMetadata,
) -> Result<Value, Fault> {
    let Some(body) = store.file().body(&metadata.sha256).map_err(typed)? else {
        return Ok(Value::Null);
    };
    let mut bytes = Vec::with_capacity(usize::try_from(body.size).unwrap_or(0));
    let chunks = body
        .size
        .div_ceil(u64::try_from(body.chunk.max(1)).unwrap_or(1));
    for index in 0..chunks {
        let index = u32::try_from(index)
            .map_err(|_| fault("EMBEDDED_INVARIANT", "a file of too many chunks"))?;
        if !store
            .file()
            .read_chunk(body.content, index, &mut bytes, &mut |_, _| {})
            .map_err(typed)?
        {
            return Ok(Value::Null);
        }
    }
    Ok(blob(bytes, metadata.content_type.clone()))
}

/// The `file://` URL of the bytes of the file `metadata` describes, written once to a file named
/// by their digest in `directory` through a sibling renamed over it when whole (docs/spec/files/
/// reads.md, Local), or `null` when the store holds none.
fn exported(
    store: &EmbeddedStore,
    directory: &str,
    metadata: &storage::FileMetadata,
    opening: Option<crate::sealer::Opening>,
) -> Result<Value, Fault> {
    let path = std::path::Path::new(directory).join(&metadata.sha256);
    if !path.exists() {
        let Some(body) = store.file().body(&metadata.sha256).map_err(typed)? else {
            return Ok(Value::Null);
        };
        std::fs::create_dir_all(directory).map_err(|error| unwritten(&error))?;
        let partial = path.with_extension("partial");
        let whole = if let Some(mut opening) = opening {
            let chunks = opening.size().div_ceil(body.chunk.max(1) as u64);
            write_chunks(&partial, chunks, 0, &mut |index, out| {
                opening.read(store, index, out)
            })
        } else {
            let chunks = body.size.div_ceil(body.chunk.max(1) as u64);
            write_chunks(&partial, chunks, storage::CHUNK_ROOM, &mut |index, out| {
                out.resize(storage::CHUNK_ROOM, 0);
                store
                    .file()
                    .read_chunk(body.content, index, out, &mut |_, _| {})
            })
        };
        if !matches!(whole, Ok(true)) {
            #[expect(
                clippy::unused_result_ok,
                reason = "the call returns its own failure; a partial file is never read as whole, \
                    and the next write of the path replaces it"
            )]
            std::fs::remove_file(&partial).ok();
            return whole.map(|_| Value::Null);
        }
        std::fs::rename(&partial, &path).map_err(|error| unwritten(&error))?;
    }
    let mut url = String::from("file://");
    for byte in path.to_string_lossy().bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'-' | b'.' | b'_' | b'~') {
            url.push(char::from(byte));
        } else {
            #[expect(clippy::unused_result_ok, reason = "writing to a String never fails")]
            write!(url, "%{byte:02X}").ok();
        }
    }
    Ok(Value::String(url))
}

/// Appends a file's chunk `index` to `out`: whether the store held it.
type Chunks<'a> = dyn FnMut(u32, &mut Vec<u8>) -> Result<bool, StorageError> + 'a;

/// Writes `chunks` chunks, each what `read` appends past its first `skip` bytes, to `path`:
/// whether the store held them all.
fn write_chunks(
    path: &std::path::Path,
    chunks: u64,
    skip: usize,
    read: &mut Chunks<'_>,
) -> Result<bool, Fault> {
    let mut file = std::fs::File::create(path).map_err(|error| unwritten(&error))?;
    let mut out = Vec::new();
    for index in 0..chunks {
        let index = u32::try_from(index)
            .map_err(|_| fault("EMBEDDED_INVARIANT", "a file of too many chunks"))?;
        out.clear();
        if !read(index, &mut out).map_err(typed)? {
            return Ok(false);
        }
        std::io::Write::write_all(&mut file, out.get(skip..).unwrap_or_default())
            .map_err(|error| unwritten(&error))?;
    }
    Ok(true)
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unwritten(error: &std::io::Error) -> Fault {
    fault("EMBEDDED_STORAGE", &format!("file export failed: {error}"))
}

/// What the engine throws a handler for `failure`.
fn rejected(failure: &Failure) -> Rejected<'_> {
    Rejected {
        name: thrown_name(failure),
        code: failure.code.as_deref(),
        refusal: failure.refusal.as_deref(),
        message: &failure.message,
        data: None,
    }
}

/// The name of the `Error` a handler receives for `failure`, which crosses back as the name of
/// the failure it throws: Convex's where the failure names it, else, for a device code with no
/// Convex counterpart, the host's typed error's (docs/spec/errors/names.yaml, Embedded).
pub(crate) fn thrown_name(failure: &Failure) -> Option<&str> {
    const EMBEDDED: &str = "ConvexEmbeddedError";
    failure
        .name
        .as_deref()
        .or_else(|| failure.code.as_ref().map(|_| EMBEDDED))
}

/// The failure a handler's throw is: an application's `ConvexError` by its data, else the error's
/// own `name` beside the code its error carries (one of the device's own) or beside none (the
/// application's plain error). The name is the thrown error's, which is Convex's where Convex
/// throws the same error.
fn thrown_failure(thrown: &Thrown<'_>) -> Failure {
    if let Some(data) = thrown.data.and_then(|data| Value::decode(data).ok()) {
        return Failure {
            data: Some(data),
            ..Failure::plain(thrown.message)
        };
    }
    let name = Some(
        if thrown.name.is_empty() {
            "Error"
        } else {
            thrown.name
        }
        .to_owned(),
    );
    match thrown.code {
        Some(code) => Failure {
            refusal: thrown.refusal.map(str::to_owned),
            name,
            ..Failure::coded(code, thrown.message)
        },
        None => Failure {
            name,
            ..Failure::plain(thrown.message)
        },
    }
}
