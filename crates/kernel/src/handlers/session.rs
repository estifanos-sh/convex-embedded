//! docs/spec/runtime/dispatch.yaml, Port

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::Arc;

use binding::Failure;
use runtime::{Answer, Answered, Effect, Handed, Outcome, Port, Rejected, RunId, Stands, Thrown};
use storage::{
    Built, JobCompletion, Locus, RunWrite, ScheduledFunctionKind, ScheduledJob, StorageError,
    TableDef, TablePlacement,
};
use value::{Entropy, Limits, Object, Reader, Tag, Time, Value, Writer};

use crate::files::Urls;

use super::ids::Ids;
use super::meter::{FILES, JOBS, Metric, Room};
use super::registry::{EMBEDDED_PREFIX, Placement, Registry, Scope, canonical};
use super::state::{Buffer, Finished, State};
use crate::sealer::Unread;

/// docs/spec/runtime/dispatch.yaml, Port
pub(crate) struct Env<'a> {
    pub(crate) store: &'a storage::Step<'a>,
    pub(crate) registry: &'a Registry,
    pub(crate) ids: &'a mut Ids,
    pub(crate) urls: &'a mut Urls,
    pub(crate) entropy: &'a mut Entropy,
    pub(crate) now: Time,
    /// docs/spec/fields/sealed.yaml, Served
    pub(crate) sealer: &'a mut crate::sealer::Sealer,
    /// docs/spec/fields/sealed.yaml, Served
    pub(crate) served: BTreeMap<String, Result<Value, Fault>>,
    /// docs/spec/sync/keys.yaml, Entropy
    pub(crate) sealing: &'a mut seal::Entropy,
    pub(crate) names: &'a mut value::Names,
}

/// docs/spec/runtime/dispatch.yaml, Port
#[derive(Clone)]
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
    /// docs/spec/fields/disclosure.yaml, Accessors
    handed: Option<(Handed, &'static str)>,
    failure: Option<Fault>,
    /// docs/spec/mutations/replay.yaml, Deployment
    frame: usize,
}

/// docs/spec/runtime/dispatch.yaml, Port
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
    pub(crate) const BUILT: u32 = runtime::asked::BUILT;
    pub(crate) const DISCLOSE: u32 = runtime::asked::DISCLOSE;
    pub(crate) const REVISION: u32 = 32;
    pub(crate) const FILE_STORE: u32 = 33;
    pub(crate) const FILE_GET: u32 = 34;
    pub(crate) const SIGN_JWT: u32 = 35;
    pub(crate) const KEYS: u32 = 36;
    pub(crate) const OPEN: u32 = 37;
    pub(crate) const OPENED: u32 = 38;
    pub(crate) const FILE_CHUNK: u32 = 39;
    pub(crate) const HANDLE: u32 = 40;
    pub(crate) const AUDIT: u32 = 41;
    pub(crate) const RETURNED: u32 = 42;
}

/// docs/spec/runtime/dispatch.yaml, Unpacked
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

/// docs/spec/runtime/dispatch.yaml, Port
enum Reply {
    Value(Value),
    /// docs/spec/fields/disclosure.yaml, Accessors
    Encoded(Vec<u8>, Option<(Handed, &'static str)>),
    /// docs/spec/runtime/dispatch.yaml, Port
    Row(Vec<u8>, Option<Handed>),
}

/// docs/spec/runtime/dispatch.yaml, Port
pub(super) struct Document<'a> {
    bytes: &'a [u8],
    pub(super) fields: Vec<(&'a str, &'a [u8])>,
    removed: bool,
}

impl<'a> Document<'a> {
    /// docs/spec/runtime/dispatch.yaml, Port
    fn object(method: &str, bytes: &'a [u8]) -> Result<Self, Fault> {
        if bytes.first() == Some(&Tag::OBJECT) {
            return Ok(Self::read(bytes));
        }
        Err(invalid(&format!(
            "Invalid argument `value` for `db.{method}`: Value must be an Object"
        )))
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

    fn first(&self) -> Option<&str> {
        self.fields.first().map(|(name, _)| *name)
    }

    fn remove(&mut self, name: &str) -> Option<&'a [u8]> {
        let at = self.fields.iter().position(|(held, _)| *held == name)?;
        self.removed = true;
        Some(self.fields.remove(at).1)
    }

    /// docs/spec/runtime/dispatch.yaml, Port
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

/// docs/spec/runtime/dispatch.yaml, Located
enum Located {
    /// docs/spec/runtime/dispatch.yaml, Located; docs/spec/storage/ids.md, Unlanded
    Row(Arc<TableDef>, String),
    /// docs/spec/runtime/dispatch.yaml, Located
    Answered(Vec<u8>),
}

/// docs/spec/runtime/dispatch.yaml, Port
pub(crate) type Fault = Box<Failure>;

/// docs/spec/runtime/dispatch.yaml, Port
#[cold]
#[optimize(size)]
#[inline(never)]
pub(crate) fn fault(code: &str, message: &str) -> Fault {
    Box::new(Failure::coded(code, message))
}

/// docs/spec/runtime/dispatch.yaml, Reached
pub(crate) fn system(table: &str) -> bool {
    table.starts_with('_') && !table.starts_with(EMBEDDED_PREFIX)
}

#[cold]
#[optimize(size)]
#[inline(never)]
pub(crate) fn invalid(message: &str) -> Fault {
    authored(StorageError::Convex(message.to_owned()))
}

/// docs/spec/runtime/dispatch.yaml, Located; docs/spec/files/reads.yaml, Uninstalled
#[cold]
#[optimize(size)]
#[inline(never)]
fn pending_file(storage_id: &str) -> Fault {
    authored(StorageError::Unheld(format!("file {storage_id}")))
}

#[cold]
#[optimize(size)]
#[inline(never)]
pub(crate) fn unsupported(message: &str) -> Fault {
    fault("EMBEDDED_UNSUPPORTED", message)
}

/// docs/spec/runtime/dispatch.yaml, Located
fn uuid(text: &str) -> bool {
    text.len() == 36
        && text.bytes().enumerate().all(|(at, byte)| match at {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        })
}

/// docs/spec/runtime/dispatch.yaml, Located
#[cold]
#[optimize(size)]
#[inline(never)]
fn undecodable(method: &str, id: &str) -> Fault {
    let reason = value::Hosted::read(id)
        .err()
        .map_or_else(String::new, |reason| reason.to_string());
    invalid(&format!(
        "Invalid argument `id` for `db.{method}`: {reason}"
    ))
}

/// docs/spec/runtime/dispatch.yaml, Located
#[cold]
#[optimize(size)]
#[inline(never)]
fn mismatch(method: &str, table: &str, actual: &str) -> Fault {
    invalid(&format!(
        "Invalid argument `id` for `db.{method}`: expected to be an Id<\"{table}\">, got Id<\"{actual}\"> instead."
    ))
}

#[cold]
#[optimize(size)]
#[inline(never)]
pub(crate) fn authored(error: StorageError) -> Fault {
    Box::new(error.into())
}

pub(crate) fn text<'v>(value: &'v Value, name: &str) -> Option<&'v str> {
    value.get(name).and_then(Value::as_str)
}

/// docs/spec/runtime/dispatch.yaml, Port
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
            handed: None,
            failure: None,
            frame: 0,
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Reached
    pub(crate) fn def(&mut self, table: &str) -> Result<Arc<TableDef>, Fault> {
        match self.env.store.table(table) {
            Ok(def) => Ok(def),
            Err(_) => Err(self.deployment(&value::Reach::table(table))),
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Reached; docs/spec/mutations/replay.yaml, Deployment
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(super) fn deployment(&mut self, what: &str) -> Fault {
        if self.state.device {
            return unsupported(&value::Reach::local(what));
        }
        if !self.state.mutation || self.querying() {
            return unsupported(&value::Reach::replicated(what));
        }
        self.state.forwarded = true;
        authored(StorageError::Unheld(format!(
            "{what}, which the deployment holds"
        )))
    }

    /// docs/spec/errors/unsupported.yaml, Jwt
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn sign_jwt(&mut self) -> Fault {
        if self.querying() {
            return invalid(
                "signJwt() can't be called from a query. Call it from a mutation or action.",
            );
        }
        self.deployment("signJwt(), the deployment's key")
    }

    /// docs/spec/mutations/replay.yaml, Deployment
    fn querying(&self) -> bool {
        self.state
            .frames
            .get(self.frame)
            .and_then(|frame| self.env.registry.get(canonical(&frame.name)))
            .is_some_and(|function| function.kind == runtime::Kind::Query)
    }

    /// docs/spec/runtime/dispatch.yaml, Reached
    pub(crate) fn view(&self, def: &TableDef) -> Result<(), Fault> {
        if !self.state.device && def.placement != TablePlacement::Replicated {
            return Err(unsupported(&value::Reach::replicated(
                &value::Reach::table(&def.name),
            )));
        }
        Ok(())
    }

    /// docs/spec/runtime/dispatch.yaml, Reached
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
            .map_err(authored)?;
        self.state.hosted.insert(def.name.clone(), length);
        Ok(length)
    }

    /// docs/spec/runtime/dispatch.yaml, Located
    pub(crate) fn mapped(
        &self,
        table: &str,
        id: value::RowId<'_>,
    ) -> Result<Option<String>, Fault> {
        Ok(
            match self.env.store.id().resolve(table, id).map_err(authored)? {
                Locus::Unbound { .. } => None,
                filing => Some(filing.into_id()),
            },
        )
    }

    /// docs/spec/runtime/dispatch.yaml, Reached; docs/spec/runtime/limits/documents.yaml, Measured
    pub(crate) fn measure(&mut self, def: &TableDef, document: &Object) -> Result<usize, Fault> {
        let hosted = self.hosted(def)?;
        let id_length = document
            .get("_id")
            .and_then(Value::as_str)
            .map_or(hosted, str::len);
        let excess = self
            .env
            .store
            .id()
            .hosted()
            .excess(&def.name, document)
            .map_err(authored)?;
        Ok((document.size() + hosted).saturating_sub(id_length + excess))
    }

    /// docs/spec/queries/watches.yaml, Fields
    pub(crate) fn unread(&mut self, def: &TableDef, error: StorageError) -> Fault {
        if matches!(error, StorageError::Unheld(_)) {
            self.state.tracker.table(&def.name);
            for field in &def.merge_fields {
                self.state.tracker.read(&def.name, &field.field);
            }
        }
        authored(error)
    }

    /// docs/spec/runtime/dispatch.yaml, Located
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
        let top = self.state.frames.len().saturating_sub(1);
        self.frame = count(argument.get("frame")).map_or(top, |at| at.min(top));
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
                    .map(|(row, handed)| Reply::Row(row, handed));
            }
            op::NEXT => {
                return self
                    .next(argument)
                    .map(|(answer, handed)| Reply::Encoded(answer, handed.map(|h| (h, "rows"))));
            }
            op::PAGE => {
                return self
                    .page(argument)
                    .map(|(answer, handed)| Reply::Encoded(answer, handed.map(|h| (h, "page"))));
            }
            op::UNNEST => {
                return self
                    .unnest(document)
                    .map(|()| Reply::Encoded(document.to_vec(), None));
            }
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
            op::REWIND => self.rewind()?,
            op::LOG => {
                self.state.logs += 1;
                Value::Null
            }
            op::BUILT => self.built(argument)?,
            op::DISCLOSE => self.disclose(argument),
            op::REVISION => self.revision(argument)?,
            op::FILE_STORE => self.file_store(argument)?,
            op::FILE_GET => self.file_get(argument)?,
            op::FILE_CHUNK => self.file_chunk(argument)?,
            op::KEYS => self.keys(argument)?,
            op::OPEN => self.open(argument)?,
            op::OPENED => self.opened(argument)?,
            op::SIGN_JWT => return Err(self.sign_jwt()),
            // docs/spec/mutations/replay.yaml, Deployment
            op::HANDLE => {
                return Err(
                    self.deployment("createFunctionHandle(), a function the deployment holds")
                );
            }
            // docs/spec/mutations/replay.yaml, Deployment
            op::AUDIT => return Err(self.deployment("log.audit(), the deployment's audit log")),
            _ => {
                return Err(fault(
                    "EMBEDDED_INVARIANT",
                    &format!("no port operation {op}"),
                ));
            }
        }))
    }

    /// docs/spec/runtime/dispatch.yaml, Reached
    pub(super) fn root(&self) -> bool {
        self.state
            .top()
            .is_none_or(|frame| frame.scope == Scope::Root)
    }

    /// docs/spec/runtime/dispatch.yaml, Reached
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
        // docs/spec/sync/pages.yaml, Unreturned
        let reply = if op == op::RETURNED {
            Ok(Reply::Value(self.returned(args)))
        } else {
            let (argument, document) = Self::argument(op, args, self.env.names);
            self.op(op, &argument, document)
        };
        match reply {
            Ok(Reply::Value(value)) => {
                self.answer = value.encode();
                Ok(Answered {
                    value: &self.answer,
                    row: None,
                    handed: None,
                })
            }
            Ok(Reply::Encoded(answer, handed)) => {
                self.answer = answer;
                self.handed = handed;
                Ok(Answered {
                    value: &self.answer,
                    row: None,
                    handed: self.handed.as_ref().map(|(handed, under)| (handed, *under)),
                })
            }
            Ok(Reply::Row(row, handed)) => {
                self.answer = Value::Object(Object::new()).encode();
                self.row = row;
                self.handed = handed.map(|handed| (handed, "row"));
                Ok(Answered {
                    value: &self.answer,
                    row: Some(&self.row),
                    handed: self.handed.as_ref().map(|(handed, under)| (handed, *under)),
                })
            }
            Err(failure) => Err(rejected(self.failure.insert(failure))),
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Port
    fn argument<'b>(op: u32, args: &'b [u8], names: &mut value::Names) -> (Value, &'b [u8]) {
        let held = match op {
            op::INSERT | op::PATCH | op::REPLACE => "value",
            op::UNNEST => "result",
            _ => return (Value::decode_with(args, names).unwrap_or(Value::Null), &[]),
        };
        let mut input = Reader::new(args);
        let mut argument = Object::new();
        let mut document: &[u8] = &[];
        let mut read = || -> Result<(), value::Refusal> {
            if input.byte()? != Tag::OBJECT {
                return Err(input.refusal_at(0, "an object"));
            }
            for _ in 0..input.count()? {
                let name = input.text()?;
                if name == held {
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

    /// docs/spec/runtime/dispatch.yaml, Handed
    #[inline(never)]
    fn got(&mut self, argument: &Value) -> Result<(Vec<u8>, Option<Handed>), Fault> {
        #[cfg(feature = "counters")]
        let _phase = storage::Phase::enter("get");
        match self.locate(argument)? {
            Located::Row(def, local) => match self.row_of(&def, &local)? {
                Some(row) => {
                    let mut handed = Buffer::default();
                    let end = row.len();
                    handed.replace(row, vec![end]);
                    Self::hand(&def, &mut handed)?;
                    self.place(&def.name, &handed)?;
                    let held = handed.handing();
                    Ok((handed.bytes(), held))
                }
                None => Ok((vec![Tag::NULL], None)),
            },
            Located::Answered(row) => Ok((row, None)),
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Located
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
            None => self.env.store.id().owner(row).map_err(authored)?,
        };
        let table = named.or(minted).or(numbered.as_deref()).unwrap_or("");
        if table.is_empty() {
            // docs/spec/storage/ids.md, Unlanded
            if !self.state.mutation {
                self.state.tracker.unnamed(vec![id.to_owned()]);
                self.state.tracker.paired(id);
            }
            self.state.tracker.read_point(false, None);
            if matches!(row, value::RowId::Hosted { .. }) {
                self.withhold("hosted", id)?;
            }
            return Ok(Located::Answered(vec![Tag::NULL]));
        }
        if system(table) {
            return Err(invalid(
                "System tables can only be accessed with db.system.",
            ));
        }
        let def = self.def(table)?;
        self.view(&def)?;
        self.state.meter.point(&def.name, id).map_err(authored)?;
        let local = if minted.is_none() {
            let Some(local) = self.mapped(&def.name, row)? else {
                self.foreign("get", named, row)?;
                if !self.state.mutation {
                    self.state.tracker.doc(&def.name, id);
                    self.state.tracker.paired(id);
                }
                self.state.tracker.read_point(false, None);
                // docs/spec/mutations/online.yaml, Crossed
                self.state.tracker.unvouched |=
                    def.placement == storage::TablePlacement::Replicated;
                self.unnamed(&def.name, id)?;
                return Ok(Located::Answered(vec![Tag::NULL]));
            };
            local
        } else if Self::belongs(table, row, &def) {
            let filing = self
                .env
                .store
                .id()
                .resolve(minted.unwrap_or_default(), row)
                .map_err(authored)?;
            if matches!(filing, Locus::Unbound { .. }) {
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
            .map_err(authored)
    }

    /// docs/spec/sync/pages.yaml, Unreturned
    fn returned(&mut self, args: &[u8]) -> Value {
        let tracker = &self.state.tracker;
        let mut held = None;
        let mut id = String::new();
        let mut read = || -> Result<rustc_hash::FxHashSet<Arc<str>>, value::Refusal> {
            let mut ids = rustc_hash::FxHashSet::default();
            let Some((_, field)) = value::Entries::new(args)?.find(|(name, _)| *name == "ids")
            else {
                return Ok(ids);
            };
            let mut items = Reader::new(field);
            if items.byte()? != Tag::ARRAY {
                return Ok(ids);
            }
            for _ in 0..items.count()? {
                id.clear();
                match items.clone().byte()? {
                    Tag::ID => {
                        items.byte()?;
                        value::Minted::read(&mut items)?.push(&mut id);
                    }
                    Tag::STRING => {
                        items.byte()?;
                        id.push_str(items.text()?);
                    }
                    _ => {
                        Value::skip(&mut items)?;
                        continue;
                    }
                }
                let held = held.get_or_insert_with(|| tracker.held());
                ids.insert(
                    held.get(id.as_str())
                        .map_or_else(|| Arc::from(id.as_str()), |shared| Arc::clone(shared)),
                );
            }
            Ok(ids)
        };
        let ids = read().unwrap_or_default();
        self.state.tracker.returned = Some(ids);
        Value::Null
    }

    /// docs/spec/runtime/dispatch.yaml, Located; docs/spec/queries/watches.yaml, Named; docs/spec/fields/disclosure.yaml, Withheld; docs/spec/mutations/online.yaml, Unheld
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn withhold(&mut self, table: &str, id: &str) -> Result<(), Fault> {
        self.state.tracker.unreturned = true;
        if !self.state.mutation {
            return Ok(());
        }
        self.state.forwarded = true;
        Err(authored(StorageError::Unheld(format!("{table} row {id}"))))
    }

    /// docs/spec/runtime/dispatch.yaml, Located
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn unwritten(&mut self, write: &RunWrite, failed: StorageError) -> Fault {
        let (RunWrite::Patch { table, id, .. }
        | RunWrite::Replace { table, id, .. }
        | RunWrite::Delete { table, id, .. }) = write
        else {
            return authored(failed);
        };
        match self.unstored(table, id) {
            Ok(true) => self
                .withhold(table, id)
                .map_or_else(|fault| fault, |()| authored(failed)),
            _ => authored(failed),
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Handed
    fn row_of(&mut self, def: &Arc<TableDef>, id: &str) -> Result<Option<Vec<u8>>, Fault> {
        #[cfg(feature = "counters")]
        let _phase = storage::Phase::enter("get row_of");
        self.meet(def, false)?;
        if self.state.mutation || self.state.based {
            if self.state.based {
                let run = self.env.store.run();
                run.unwritten(&def.name, id).map_err(authored)?;
            }
            let read = self.written(def, id)?;
            if read.is_some() {
                self.state.tracker.doc(&def.name, id);
            } else {
                // docs/spec/mutations/online.yaml, Crossed
                self.state.tracker.unvouched |=
                    def.placement == storage::TablePlacement::Replicated;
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
            // docs/spec/mutations/online.yaml, Crossed
            self.state.tracker.unvouched |= def.placement == storage::TablePlacement::Replicated;
            if self.unstored(&def.name, id)? {
                self.withhold(&def.name, id)?;
            }
            return Ok(None);
        };
        let size = storage::DocumentSize::sized(fields, self.hosted(def)?);
        self.state.meter.read(&def.name, size).map_err(authored)?;
        Ok(Some(row))
    }

    /// docs/spec/sync/keys.yaml, Owed
    fn owing(&mut self, table: &str, write: &str) -> Result<(), Fault> {
        self.state.members = true;
        if self.state.forwarded {
            return Err(authored(StorageError::Unheld(format!(
                "{write} {table} while the deployment would decide the call"
            ))));
        }
        if !self.env.sealer.owable(self.env.store).map_err(Box::new)? {
            self.state.waits(super::Unready::Unlanded);
            return Err(authored(StorageError::Unheld(format!(
                "{write} {table} before this device holds its keys"
            ))));
        }
        Ok(())
    }

    /// docs/spec/sync/keys.yaml, Moved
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
            self.env
                .sealer
                .removable(self.env.store, &def.name, &current)
                .map_err(Box::new)?;
            self.state
                .moved
                .push((def.name.clone(), id.to_owned(), current));
        }
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Departed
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
        let Some(audience) = self.env.sealer.audienced(&def.name) else {
            return Ok(());
        };
        let writes = match patched {
            None => true,
            Some((fields, unset)) => {
                fields.fields.iter().any(|(field, _)| *field == audience)
                    || unset.iter().any(|field| field == audience)
            }
        };
        if !writes {
            return Ok(());
        }
        let Some(read) = self.env.store.run().read(&def.name, id).map_err(authored)? else {
            return Ok(());
        };
        let before = Value::decode(&read.row).map_err(|refusal| page_fault(&refusal))?;
        let root = self.root();
        self.state
            .audienced
            .push((def.name.clone(), id.to_owned(), before, root));
        Ok(())
    }

    /// docs/spec/runtime/dispatch.yaml, Handed
    fn written(&mut self, def: &TableDef, id: &str) -> Result<Option<Vec<u8>>, Fault> {
        let Some(read) = self.env.store.run().read(&def.name, id).map_err(authored)? else {
            if self.unstored(&def.name, id)? {
                self.withhold(&def.name, id)?;
            }
            return Ok(None);
        };
        self.state
            .meter
            .rows(&def.name, 1, read.size)
            .map_err(authored)?;
        self.state.meter.held(&def.name, id).map_err(authored)?;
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
            let def = self.def(table)?;
            self.view(&def)?;
            Some(def)
        };
        let name = def.as_ref().map_or(table, |def| def.name.as_str());
        let row = value::RowId::decode(id);
        let Some(row @ value::RowId::Hosted { number: held, .. }) = row else {
            return Ok(match row {
                Some(row @ value::RowId::Minted { table: minted, .. })
                    if minted == table || minted == name =>
                {
                    let filing = self.env.store.id().resolve(minted, row).map_err(authored)?;
                    let replicated = def
                        .as_ref()
                        .is_none_or(|def| def.placement == TablePlacement::Replicated);
                    if !replicated || !matches!(filing, Locus::Unbound { .. }) {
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
                            .map_err(authored)?,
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
        let number = ids.hosted().number(name).map_err(authored)?;
        let owner = match number {
            Some(_) => None,
            None => ids.owner(row).map_err(authored)?,
        };
        if number.is_some_and(|number| number != held) || owner.is_some_and(|owner| owner != name) {
            return Ok(Value::Null);
        }
        Ok(Value::String(
            self.mapped(name, row)?.unwrap_or_else(|| id.to_owned()),
        ))
    }

    /// docs/spec/runtime/dispatch.yaml, Located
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
        match self.env.store.deployment().read().map_err(authored)? {
            Some(held) => Ok(held),
            None => Err(fault(
                "EMBEDDED_OFFLINE",
                "The device has not connected to its deployment yet, so it does not know the deployment's metadata.",
            )),
        }
    }

    /// docs/spec/mutations/commit/timestamps.yaml, Snapshot
    #[inline(never)]
    fn snapshot(&mut self) -> Result<Value, Fault> {
        let at = if let Some(at) = self.state.snapshot {
            at
        } else {
            let at = self.env.store.clock().commit().map_err(authored)?;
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

    /// docs/spec/runtime/dispatch.yaml, Handed; docs/spec/fields/disclosure.yaml, Absent
    pub(crate) fn hand(def: &TableDef, rows: &mut Buffer) -> Result<(), Fault> {
        rows.handed.stands.clear();
        rows.handed.roots.clear();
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
        let mut stands = vec![Stands::Absent; count * width];
        for (index, row) in rows.rows().enumerate() {
            if row.first() != Some(&Tag::OBJECT) {
                continue;
            }
            Self::held_keys(row, &roots, &mut holds[index * width..])
                .map_err(|refusal| page_fault(&refusal))?;
            for (place, (_, _, optional)) in roots.iter().enumerate() {
                stands[index * width + place] = match (holds[index * width + place], optional) {
                    (true, _) => Stands::Held,
                    (false, false) => Stands::Unbuilt,
                    (false, true) => Stands::Absent,
                };
            }
        }
        if stands.contains(&Stands::Unbuilt) {
            // docs/spec/runtime/dispatch.yaml, Handed
            let nulls: usize = stands
                .iter()
                .zip(roots.iter().cycle())
                .filter(|(stands, _)| **stands == Stands::Unbuilt)
                .map(|(_, (root, _, _))| Writer::width(root.len() as u64) + root.len() + 2)
                .sum();
            let held: usize = rows.rows().map(<[u8]>::len).sum();
            let mut bytes = Vec::with_capacity(held + nulls);
            let mut ends = Vec::with_capacity(count);
            for (index, row) in rows.rows().enumerate() {
                let flags: Vec<bool> = stands[index * width..(index + 1) * width]
                    .iter()
                    .map(|stands| *stands == Stands::Unbuilt)
                    .collect();
                if flags.contains(&true) {
                    Self::with_nulls(row, &roots, &flags, &mut bytes)
                        .map_err(|refusal| page_fault(&refusal))?;
                } else {
                    bytes.extend_from_slice(row);
                }
                ends.push(bytes.len());
            }
            rows.replace(bytes, ends);
        }
        rows.handed.table.clone_from(&def.name);
        rows.handed.roots = roots
            .iter()
            .map(|(key, names, _)| runtime::Root {
                key: (*key).to_owned(),
                names: names.iter().map(|name| (*name).to_owned()).collect(),
            })
            .collect();
        rows.handed.stands = stands;
        Ok(())
    }

    /// docs/spec/runtime/dispatch.yaml, Handed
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

    /// docs/spec/runtime/dispatch.yaml, Handed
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

    /// docs/spec/runtime/dispatch.yaml, Handed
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
            .map_err(authored)?;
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
                Built::Unheld => pending.push(Value::Float64(index as f64)),
                Built::Absent => {}
            }
        }
        let mut out = Object::new();
        out.insert("at", Value::Array(at));
        out.insert("values", Value::Array(values));
        out.insert("pending", Value::Array(pending));
        Ok(Value::Object(out))
    }

    /// docs/spec/runtime/dispatch.yaml, Handed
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

    /// docs/spec/runtime/dispatch.yaml, Port, Metered
    fn charged(
        &mut self,
        def: &TableDef,
        write: &RunWrite,
        value: &[u8],
        reads: bool,
        deferred: bool,
    ) -> Result<storage::RunWritten, Fault> {
        let mut cost = vec![(Metric::DocumentsWritten, 1)];
        if reads && !deferred {
            cost.push((Metric::DocumentsRead, 1));
        }
        self.state.meter.reserve(&cost).map_err(authored)?;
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
                    audience: self.env.sealer.audienced(&def.name),
                },
                value,
            )
            .map_err(|failed| self.unwritten(write, failed))?;
        // docs/spec/fields/log.yaml, Snapshot
        if reads && written.read > 0 {
            self.state
                .meter
                .rows(&def.name, 1, written.read)
                .map_err(authored)?;
        }
        Ok(written)
    }

    /// docs/spec/runtime/dispatch.yaml, Port, Metered
    fn stage(
        &mut self,
        def: &TableDef,
        write: &RunWrite,
        value: &[u8],
        reads: bool,
        deferred: bool,
    ) -> Result<(), Fault> {
        // docs/spec/fields/log.yaml, Snapshot
        let credited = match write {
            RunWrite::Patch { id, .. } | RunWrite::Replace { id, .. } if reads => {
                self.state.meter.credit(&def.name, id)
            }
            _ => false,
        };
        let written = match (self.charged(def, write, value, reads, deferred), credited) {
            (Ok(written), true) if written.read == 0 => {
                self.state.meter.debit();
                written
            }
            (Ok(written), _) => written,
            (Err(failed), credited) => {
                if credited {
                    self.state.meter.debit();
                }
                return Err(failed);
            }
        };
        self.state.meter.write(written.written).map_err(authored)?;
        let named = match write {
            RunWrite::Insert { .. } => self.env.store.named(&def.name).map_err(authored)?,
            _ => false,
        };
        let audience = self.env.sealer.audience(&def.name);
        let seat = match write {
            RunWrite::Insert { id, .. } => self.env.sealer.seat((&def.name, id), value),
            _ => None,
        };
        let meter = &mut self.state.meter;
        match write {
            RunWrite::Insert { id, .. } => {
                meter
                    .inserted(&def.name, id, written.written, named)
                    .map_err(authored)?;
                if let Some(seat) = seat {
                    meter.seated(seat);
                }
                meter.merged(&def.name, id, written.written, &written.merged, false)
            }
            RunWrite::Delete { id, .. } => {
                meter.deleted(&def.name, id, def.merge_fields.len(), audience)
            }
            RunWrite::Patch { id, .. } | RunWrite::Replace { id, .. } => meter.rewritten(
                &def.name,
                id,
                written.written,
                &written.merged,
                deferred && !written.presence,
                !def.merge_fields.is_empty(),
            ),
        }
        .map_err(authored)
    }

    #[inline(never)]
    fn insert(&mut self, argument: &Value, document: &[u8]) -> Result<Value, Fault> {
        let table = text(argument, "table").unwrap_or("");
        if system(table) {
            return Err(invalid("System tables (prefixed with `_`) are read-only."));
        }
        let document = self.reached(table, document)?;
        let mut fields = Document::object("insert", &document)?;
        let def = self.def(table)?;
        self.view(&def)?;
        if self.state.device && def.placement == TablePlacement::Replicated {
            return Err(unsupported(&format!(
                "Local functions cannot insert replicated table {table}."
            )));
        }
        if self.state.mutation && self.env.sealer.membership(&def.name) {
            self.owing(table, "an insert into")?;
        }
        let id = self
            .env
            .ids
            .fresh(self.env.store, table)
            .map_err(authored)?;
        Self::own(&mut fields, &id)?;
        self.sealed_writes(&def.name, &id, &fields)?;
        let write = RunWrite::Insert {
            table: def.name.clone(),
            id: id.clone(),
            root: self.root(),
        };
        self.stage(&def, &write, &fields.encode(), false, false)?;
        Ok(Value::String(id))
    }

    /// docs/spec/runtime/dispatch.yaml, Located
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
                    .map_err(authored)?
                    .into_id(),
            )),
            Some(row) => self.mapped(&def.name, row),
            None => Ok(Some(id.to_owned())),
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Located; docs/spec/queries/watches.yaml, Named
    fn unnamed(&mut self, table: &str, id: &str) -> Result<(), Fault> {
        if matches!(value::RowId::decode(id), Some(value::RowId::Hosted { .. })) {
            self.withhold(table, id)?;
        }
        Ok(())
    }

    /// docs/spec/runtime/dispatch.yaml, Located
    fn named<'v>(&mut self, method: &str, argument: &'v Value) -> Result<(String, &'v str), Fault> {
        let id = text(argument, "id").ok_or_else(|| invalid("a write names an id"))?;
        let Some(row) = value::RowId::decode(id) else {
            return Err(undecodable(method, id));
        };
        let table = match given(argument, "table")
            .and_then(Value::as_str)
            .or_else(|| row.table())
        {
            Some(table) => table.to_owned(),
            None => match self.env.store.id().owner(row).map_err(authored)? {
                Some(table) => table,
                None => return Err(self.deployment(&format!("non-replicated row {id}"))),
            },
        };
        Ok((table, id))
    }

    /// docs/spec/runtime/dispatch.yaml, Located
    fn foreign(
        &self,
        method: &str,
        named: Option<&str>,
        row: value::RowId<'_>,
    ) -> Result<(), Fault> {
        let Some(named) = named else {
            return Ok(());
        };
        match self.env.store.id().owner(row).map_err(authored)? {
            Some(actual) if actual != named => Err(mismatch(method, named, &actual)),
            _ => Ok(()),
        }
    }

    /// docs/spec/storage/ids.md, Reached
    fn reached<'d>(&self, table: &str, document: &'d [u8]) -> Result<Cow<'d, [u8]>, Fault> {
        if document.first() != Some(&Tag::OBJECT) {
            return Ok(Cow::Borrowed(document));
        }
        let Some(walk) = self.table_walk(table)? else {
            return Ok(Cow::Borrowed(document));
        };
        Ok(walk
            .rewrite_encoded(document, &mut |tables, id| {
                super::ids::reached(self.env.store, tables, id)
            })
            .map_err(authored)?
            .map_or(Cow::Borrowed(document), Cow::Owned))
    }

    /// docs/spec/runtime/dispatch.yaml, Located
    fn own(fields: &mut Document<'_>, id: &str) -> Result<(), Fault> {
        let Some(named) = fields.remove("_id") else {
            return Ok(());
        };
        let named = Value::decode(named).map_err(|_| super::unread())?;
        if named.as_str() == Some(id) {
            return Ok(());
        }
        Err(invalid(&format!(
            "Provided document ID \"{id}\" doesn't match '_id' field {named}"
        )))
    }

    #[inline(never)]
    fn patch(&mut self, argument: &Value, document: &[u8]) -> Result<Value, Fault> {
        let (table, named) = self.named("patch", argument)?;
        if system(&table) {
            return Err(invalid(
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
            return Err(invalid(&format!(
                "Update on nonexistent document ID {named}"
            )));
        };
        if let Some(row) = row.filter(|row| !Self::belongs(&table, *row, &def)) {
            return Err(mismatch("patch", &table, row.table().unwrap_or_default()));
        }
        let document = self.reached(&table, document)?;
        let mut fields = Document::object("patch", &document)?;
        Self::own(&mut fields, &id)?;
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
        self.state.meter.point(&def.name, &id).map_err(authored)?;
        self.moving(&def, &id, &fields, Some(&unset))?;
        self.audienced(&def, &id, Some((&fields, &unset)))?;
        self.sealed_writes(&def.name, &id, &fields)?;
        let deferred = fields
            .fields
            .iter()
            .map(|(name, _)| *name)
            .chain(unset.iter().map(String::as_str))
            .filter(|name| *name != "_creationTime")
            .all(|name| def.merge_fields.iter().any(|merged| merged.field == name));
        let write = RunWrite::Patch {
            table: def.name.clone(),
            id,
            unset,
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
            return Err(invalid(&format!(
                "Replace on nonexistent document ID {named}"
            )));
        };
        if let Some(row) = row.filter(|row| !Self::belongs(&table, *row, &def)) {
            return Err(mismatch("replace", &table, row.table().unwrap_or_default()));
        }
        let document = self.reached(&table, document)?;
        let mut fields = Document::object("replace", &document)?;
        Self::own(&mut fields, &id)?;
        if self.state.device && def.placement == TablePlacement::Replicated {
            return Err(unsupported(&format!(
                "Local functions cannot replace replicated table {table}."
            )));
        }
        self.state.meter.point(&def.name, &id).map_err(authored)?;
        self.moving(&def, &id, &fields, None)?;
        self.audienced(&def, &id, None)?;
        self.sealed_writes(&def.name, &id, &fields)?;
        let write = RunWrite::Replace {
            table: def.name.clone(),
            id,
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
            return Err(invalid(&format!(
                "Delete on nonexistent document ID {named}"
            )));
        };
        if self.state.device && def.placement == TablePlacement::Replicated {
            return Err(unsupported(&format!(
                "Local functions cannot delete replicated table {table}."
            )));
        }
        if let Some(row) = row.filter(|row| !Self::belongs(&table, *row, &def)) {
            return Err(mismatch("delete", &table, row.table().unwrap_or_default()));
        }
        self.state.meter.point(&def.name, &id).map_err(authored)?;
        if self.state.mutation && self.env.sealer.membership(&def.name) {
            self.owing(&table, "a delete from")?;
            let moved = self
                .state
                .moved
                .iter()
                .position(|(moved, row, _)| *moved == def.name && *row == id)
                .map(|at| self.state.moved.swap_remove(at).2);
            let unmoved = moved.is_none();
            let before = match moved {
                Some(before) => Some(before),
                None => self
                    .written(&def, &id)?
                    .map(|before| Value::decode(&before))
                    .transpose()
                    .map_err(|refusal| page_fault(&refusal))?,
            };
            if let Some(before) = before {
                if unmoved {
                    self.env
                        .sealer
                        .removable(self.env.store, &def.name, &before)
                        .map_err(Box::new)?;
                }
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

    /// docs/spec/mutations/scheduler.yaml, Named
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
        // docs/spec/mutations/nested.yaml, Staged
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
        #[expect(clippy::cast_possible_truncation, reason = "a time in milliseconds")]
        let due = (ts * 1000.0).trunc() as i64;
        let job = ScheduledJob::pending(
            (self.env.ids)
                .fresh(self.env.store, "_scheduled_functions")
                .map_err(authored)?,
            (kind, name),
            args,
            (due, now),
        );
        let caller = self.state.frames.last().map_or(name, |frame| &frame.name);
        self.state
            .meter
            .schedule(caller, canonical(name), &job.job_id, &job.args)
            .map_err(authored)?;
        let id = job.job_id.clone();
        self.state.effects.schedules.push(&id, job);
        Ok(Value::String(id))
    }

    /// docs/spec/mutations/scheduler.yaml, Cancel
    #[inline(never)]
    fn cancel(&mut self, argument: &Value) -> Result<Value, Fault> {
        let id = text(argument, "id").ok_or_else(|| invalid("cancel names a job"))?;
        let Some(row) = value::RowId::decode(id) else {
            return Err(undecodable("cancel_job", id));
        };
        if self.state.mutation && self.state.job.as_deref() == Some(id) {
            return Err(invalid("A mutation cannot cancel itself"));
        }
        let job = self.env.store.id().resolve(JOBS, row).map_err(authored)?;
        self.state.meter.point(JOBS, job.id()).map_err(authored)?;
        self.state.effects.cancels.push(
            id,
            JobCompletion {
                job_id: id.to_owned(),
                now_ms: self.env.now.now_ms(),
            },
        );
        Ok(Value::Null)
    }

    /// docs/spec/runtime/dispatch.yaml, Located, Fetched
    fn local_file<'s>(&self, row: Option<value::RowId<'s>>) -> Result<Option<Locus<'s>>, Fault> {
        row.map(|id| self.env.store.id().resolve("_storage", id))
            .transpose()
            .map_err(authored)
    }

    fn file_metadata_of(
        &mut self,
        storage_id: &str,
    ) -> Result<Option<storage::FileMetadata>, Fault> {
        if let Some((metadata, _)) = self.state.effects.files.get(storage_id) {
            self.state
                .meter
                .point(FILES, storage_id)
                .map_err(authored)?;
            return Ok((!self.state.effects.deletes.contains(storage_id)).then(|| metadata.clone()));
        }
        let row = value::RowId::decode(storage_id);
        let filing = self.local_file(row)?;
        let local = filing.as_ref().map_or(storage_id, Locus::id);
        self.state.meter.point(FILES, local).map_err(authored)?;
        if !self.state.mutation {
            self.state.tracker.doc("_storage", local);
            if local != storage_id {
                self.state.tracker.doc("_storage", storage_id);
            }
        }
        if self.state.effects.deletes.contains(local) {
            return Ok(None);
        }
        let metadata = self.env.store.file().read(local).map_err(authored)?;
        if metadata.is_none() {
            self.unheld(local, storage_id)?;
        }
        Ok(metadata)
    }

    /// docs/spec/runtime/dispatch.yaml, Located, Fetched
    pub(super) fn unheld(&mut self, local: &str, storage_id: &str) -> Result<(), Fault> {
        if self
            .env
            .store
            .download()
            .read(local)
            .map_err(authored)?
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
        if !metadata.sealed {
            return self.opened_url(storage_id, &metadata);
        }
        if let Some(answered) = self.env.served.get(&metadata.storage_id) {
            return answered.clone();
        }
        let answered = self.opened_url(storage_id, &metadata);
        self.env
            .served
            .insert(metadata.storage_id, answered.clone());
        answered
    }

    /// docs/spec/fields/sealed.yaml, Served
    fn opened_url(
        &mut self,
        storage_id: &str,
        metadata: &storage::FileMetadata,
    ) -> Result<Value, Fault> {
        let asked = &mut self.state.tracker.asked;
        let opened = self
            .env
            .sealer
            .opening(self.env.store, metadata, &mut |table, row| {
                asked.row(table, row, std::iter::empty());
            });
        let opening = match opened {
            Ok(opening) => opening,
            Err(Unread::Unloaded) => {
                self.state.tracker.waiting = true;
                return Err(pending_file(storage_id));
            }
            Err(Unread::Refused(failure)) => {
                let tracker = &mut self.state.tracker;
                tracker.opened.refuse(metadata.url.as_deref());
                tracker.refusals.push(failure.clone());
                return Err(Box::new(failure));
            }
        };
        let sealed = opening.is_some();
        let url = match self.env.urls.directory() {
            Some(directory) => exported(self.env.store, directory, metadata, opening)?,
            None => Value::String(format!(
                "http://convex-embedded.local/__convex_embedded/file/{}",
                metadata.storage_id
            )),
        };
        if sealed {
            self.state
                .tracker
                .opened
                .open(metadata.url.as_deref(), &url);
        }
        Ok(url)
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

    /// docs/spec/files/storage.yaml, Delete
    #[inline(never)]
    fn file_delete(&mut self, argument: &Value) -> Result<Value, Fault> {
        let storage_id = text(argument, "storageId").unwrap_or("");
        if self.state.effects.files.contains(storage_id) {
            self.state
                .meter
                .point(FILES, storage_id)
                .map_err(authored)?;
            if self.state.effects.deletes.contains(storage_id) {
                return Err(invalid(&format!("File {storage_id} not found")));
            }
            self.state
                .effects
                .deletes
                .push(storage_id, storage_id.to_owned());
            return Ok(Value::Null);
        }
        let row = value::RowId::decode(storage_id);
        if row.is_none() && !uuid(storage_id) {
            return Err(invalid(&format!(
                "Invalid argument `storageId` for `storage.delete`: Invalid storage ID: \"{storage_id}\". Storage ID should be an\n                    Id of '_storage' table, or a UUID string."
            )));
        }
        let local = self
            .local_file(row)?
            .map_or_else(|| storage_id.to_owned(), Locus::into_id);
        self.state.meter.point(FILES, &local).map_err(authored)?;
        let gone = self.state.effects.deletes.contains(&local)
            || self
                .env
                .store
                .file()
                .read(&local)
                .map_err(authored)?
                .is_none();
        if gone {
            return Err(invalid(&format!("File {storage_id} not found")));
        }
        self.state.effects.deletes.push(&local, local.clone());
        Ok(Value::Null)
    }

    /// docs/spec/runtime/dispatch.yaml, Fetched; docs/spec/files/storage.yaml, Stored
    #[inline(never)]
    fn file_store(&mut self, argument: &Value) -> Result<Value, Fault> {
        let Some(Value::Bytes(bytes)) = argument.get("bytes") else {
            return Err(invalid("store() expects a Blob."));
        };
        let mut hasher = value::Hasher::new(value::Domain::FILE);
        hasher.fixed(bytes);
        let sha256 = hasher.finish();
        if let Some(expected) = text(argument, "sha256") {
            let actual = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, sha256);
            if expected != actual {
                return Err(invalid(&format!(
                    "Sha256 mismatch. Expected: {expected} Actual: {actual}"
                )));
            }
        }
        self.state.meter.stored(bytes.len()).map_err(authored)?;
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
            url: None,
            created_time: now,
            updated_time: now,
            sealed: false,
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

    /// docs/spec/runtime/dispatch.yaml, Fetched
    #[inline(never)]
    fn file_get(&mut self, argument: &Value) -> Result<Value, Fault> {
        let storage_id = text(argument, "storageId").unwrap_or("");
        if let Some((metadata, bytes)) = self.state.effects.files.get(storage_id) {
            if self.state.effects.deletes.contains(storage_id) {
                return Ok(Value::Null);
            }
            return Ok(blob(bytes.len() as u64, metadata.content_type.clone()));
        }
        let Some(metadata) = self.file_metadata_of(storage_id)? else {
            return Ok(Value::Null);
        };
        if !self.state.fetched.contains(&metadata.storage_id) {
            let size = usize::try_from(metadata.size).unwrap_or(usize::MAX);
            self.state.meter.fetched(size).map_err(authored)?;
            self.state.fetched.insert(metadata.storage_id.clone());
        }
        file_blob(self.env.store, &metadata)
    }

    /// docs/spec/runtime/dispatch.yaml, Fetched
    #[inline(never)]
    fn file_chunk(&mut self, argument: &Value) -> Result<Value, Fault> {
        let storage_id = text(argument, "storageId").unwrap_or("");
        let index = chunk_index(argument)?;
        if let Some((_, bytes)) = self.state.effects.files.get(storage_id) {
            let from = index.saturating_mul(storage::CHUNK_BYTES);
            return Ok(bytes.get(from..).map_or(Value::Null, |rest| {
                Value::Bytes(rest[..rest.len().min(storage::CHUNK_BYTES)].to_vec())
            }));
        }
        let local = self
            .local_file(value::RowId::decode(storage_id))?
            .map_or_else(|| storage_id.to_owned(), Locus::into_id);
        match self.env.store.file().read(&local).map_err(authored)? {
            Some(metadata) => file_chunk(self.env.store, &metadata, index),
            None => Ok(Value::Null),
        }
    }

    /// docs/spec/files/storage.yaml, Url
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
            Outcome::Nested => {
                let name = self
                    .state
                    .frames
                    .first()
                    .map_or_default(|frame| frame.name.as_str());
                Finished::Exceeded(super::unbounded_text(
                    name,
                    &format!("invalid: {}", value::Large::nested()),
                ))
            }
        });
    }
}

/// docs/spec/runtime/dispatch.yaml, Fetched
fn blob(size: u64, content_type: Option<String>) -> Value {
    let mut out = Object::new();
    out.insert("size", Value::Float64(size as f64));
    out.insert("chunk", Value::Float64(storage::CHUNK_BYTES as f64));
    out.insert(
        "contentType",
        content_type.map_or(Value::Null, Value::String),
    );
    Value::Object(out)
}

/// docs/spec/runtime/dispatch.yaml, Fetched
pub(crate) fn file_blob(
    store: &storage::Step<'_>,
    metadata: &storage::FileMetadata,
) -> Result<Value, Fault> {
    Ok(
        match store.file().body(&metadata.sha256).map_err(authored)? {
            Some(body) => blob(body.size, metadata.content_type.clone()),
            None => Value::Null,
        },
    )
}

/// docs/spec/runtime/dispatch.yaml, Fetched
pub(crate) fn file_chunk(
    store: &storage::Step<'_>,
    metadata: &storage::FileMetadata,
    index: usize,
) -> Result<Value, Fault> {
    let Some(body) = store.file().body(&metadata.sha256).map_err(authored)? else {
        return Ok(Value::Null);
    };
    let Ok(index) = u32::try_from(index) else {
        return Ok(Value::Null);
    };
    let mut bytes = Vec::with_capacity(body.chunk);
    Ok(
        if store
            .file()
            .read_chunk(body.content, index, &mut bytes, &mut |_, _| {})
            .map_err(authored)?
        {
            Value::Bytes(bytes)
        } else {
            Value::Null
        },
    )
}

/// docs/spec/runtime/dispatch.yaml, Fetched
pub(crate) fn chunk_index(argument: &Value) -> Result<usize, Fault> {
    match argument.get("index") {
        Some(Value::Float64(index)) if index.fract() == 0.0 && *index >= 0.0 => Ok(*index as usize),
        _ => Err(fault(
            "EMBEDDED_INVARIANT",
            "a file chunk read names no chunk",
        )),
    }
}

/// docs/spec/runtime/dispatch.yaml, Fetched; docs/spec/files/reads.yaml, Local
fn exported(
    store: &storage::Step<'_>,
    directory: &str,
    metadata: &storage::FileMetadata,
    opening: Option<crate::sealer::Plain>,
) -> Result<Value, Fault> {
    let path = std::path::Path::new(directory).join(&metadata.sha256);
    if !path.exists() {
        let Some(body) = store.file().body(&metadata.sha256).map_err(authored)? else {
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

/// docs/spec/runtime/dispatch.yaml, Fetched
type Chunks<'a> = dyn FnMut(u32, &mut Vec<u8>) -> Result<bool, StorageError> + 'a;

/// docs/spec/runtime/dispatch.yaml, Fetched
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
        if !read(index, &mut out).map_err(authored)? {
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

/// docs/spec/runtime/dispatch.yaml, Thrown
fn rejected(failure: &Failure) -> Rejected<'_> {
    Rejected {
        name: thrown_name(failure),
        code: failure.code.as_deref(),
        refusal: failure.refusal.as_deref(),
        message: &failure.message,
        data: None,
    }
}

/// docs/spec/runtime/dispatch.yaml, Thrown; docs/spec/errors/names.yaml, Embedded
pub(crate) fn thrown_name(failure: &Failure) -> Option<&str> {
    const EMBEDDED: &str = "ConvexEmbeddedError";
    failure
        .name
        .as_deref()
        .or_else(|| failure.code.as_ref().map(|_| EMBEDDED))
}

/// docs/spec/runtime/dispatch.yaml, Thrown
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
