//! docs/spec/runtime/dispatch.yaml, Port

mod effects;
mod read;
mod write;

use std::collections::BTreeMap;
use std::sync::Arc;

use binding::Failure;
use runtime::{Answer, Answered, Effect, Handed, Outcome, Port, Rejected, RunId, Thrown};
use storage::{StorageError, TableDef, TablePlacement};
use value::{Entropy, Limits, Object, Reader, Tag, Time, Value};

use crate::files::Urls;

use super::ids::Ids;
use super::registry::{EMBEDDED_PREFIX, Registry, Scope, canonical};
use super::state::{Body, Decision, Effects, Finished, Mode, Mutation, State};

pub(crate) use self::effects::{
    chunk_index, device_url, file_blob, file_chunk, gone, pending_file,
};
pub(super) use self::write::Document;
use self::write::{Change, Rewrite};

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
    reply: Result<Replied, Fault>,
    /// docs/spec/mutations/nested.yaml, Serial
    pub(super) frame: usize,
}

/// docs/spec/runtime/dispatch.yaml, Port
#[derive(Default)]
struct Replied {
    value: Vec<u8>,
    row: Option<Vec<u8>>,
    /// docs/spec/fields/disclosure.yaml, Accessors
    handed: Option<(Handed, &'static str)>,
}

impl Replied {
    fn encoded(value: Vec<u8>, handed: Option<Handed>, under: &'static str) -> Self {
        Self {
            value,
            row: None,
            handed: handed.map(|handed| (handed, under)),
        }
    }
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

#[cold]
#[optimize(size)]
#[inline(never)]
pub(crate) fn authored(error: StorageError) -> Fault {
    Box::new(error.into())
}

#[cold]
#[optimize(size)]
#[inline(never)]
pub(crate) fn invalid(message: &str) -> Fault {
    authored(StorageError::Convex(message.to_owned()))
}

#[cold]
#[optimize(size)]
#[inline(never)]
pub(crate) fn unsupported(message: &str) -> Fault {
    fault("EMBEDDED_UNSUPPORTED", message)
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

#[cold]
#[optimize(size)]
#[inline(never)]
fn system_only() -> Fault {
    invalid("System tables can only be accessed with db.system.")
}

/// docs/spec/runtime/dispatch.yaml, Reached
pub(crate) fn system(table: &str) -> bool {
    table.starts_with('_') && !table.starts_with(EMBEDDED_PREFIX)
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

/// docs/spec/runtime/dispatch.yaml, Port
fn strings(argument: &Value, name: &str) -> Vec<String> {
    argument
        .get(name)
        .and_then(Value::as_array)
        .map_or_else(Vec::new, |items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_owned))
                .collect()
        })
}

impl<'a, 'e> Session<'a, 'e> {
    pub(crate) fn new(env: &'a mut Env<'e>, state: &'a mut State) -> Self {
        Self {
            env,
            state,
            requests: Vec::new(),
            reply: Ok(Replied::default()),
            frame: 0,
        }
    }

    /// docs/spec/runtime/meta.yaml, Stale
    pub(super) fn writing(&self) -> bool {
        self.state.writing(self.frame)
    }

    fn writer(&mut self) -> Option<&mut Mutation> {
        let writing = self.writing();
        self.state.mutation_mut().filter(|_| writing)
    }

    /// docs/spec/runtime/dispatch.yaml, Run
    fn effects(&self) -> Option<&Effects> {
        self.state
            .mutation()
            .map(|mutation| &mutation.staged.effects)
    }

    fn effects_mut(&mut self) -> Option<&mut Effects> {
        self.state
            .mutation_mut()
            .map(|mutation| &mut mutation.staged.effects)
    }

    /// docs/spec/mutations/replay.yaml, Deployment
    fn querying(&self) -> bool {
        match self.state.body {
            Body::Query { .. } => true,
            Body::Action { .. } => false,
            Body::Mutation(_) => self
                .state
                .frames
                .get(self.frame)
                .is_some_and(|frame| !matches!(frame.mode, Mode::Mutation(_))),
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Reached
    pub(crate) fn def(&mut self, table: &str) -> Result<Arc<TableDef>, Fault> {
        match self.env.store.embedded().table(table) {
            Ok(def) => Ok(def),
            Err(_) => Err(self.deployment(&value::Reach::table(table))),
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Reached; docs/spec/mutations/replay.yaml, Deployment
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(super) fn deployment(&mut self, what: &str) -> Fault {
        if self.state.device() {
            return unsupported(&value::Reach::local(what));
        }
        let querying = self.querying();
        match self.writer() {
            Some(mutation) if !querying => {
                mutation.standing = Decision::Forwarded;
                authored(StorageError::Unheld(format!(
                    "{what}, which the deployment holds"
                )))
            }
            _ => unsupported(&value::Reach::replicated(what)),
        }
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

    /// docs/spec/runtime/dispatch.yaml, Reached
    pub(crate) fn view(&self, def: &TableDef) -> Result<(), Fault> {
        if !self.state.device() && def.placement != TablePlacement::Replicated {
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
        if let Some(&length) = self.state.reads.hosted.get(&def.name) {
            return Ok(length);
        }
        let length = self
            .env
            .store
            .id()
            .hosted()
            .length(&def.name)
            .map_err(authored)?;
        self.state.reads.hosted.insert(def.name.clone(), length);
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
                storage::Locus::Unbound { .. } => None,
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
            self.state.reads.tracker.table(&def.name);
            for field in &def.merge_fields {
                self.state.reads.tracker.read(&def.name, &field.field);
            }
        }
        authored(error)
    }

    fn op(&mut self, op: u32, argument: &Value, document: &[u8]) -> Result<Replied, Fault> {
        let top = self.state.frames.len().saturating_sub(1);
        self.frame = count(argument.get("frame")).map_or(top, |at| at.min(top));
        let scoped;
        let embedded = self
            .state
            .frames
            .get(self.frame)
            .is_some_and(|frame| frame.scope == Scope::Embedded);
        let argument = if embedded {
            scoped = Self::prefixed(op, argument);
            &scoped
        } else {
            argument
        };
        let value = match op {
            op::GET => return self.got(argument),
            op::NEXT => {
                let (answer, handed) = self.next(argument)?;
                return Ok(Replied::encoded(answer, handed, "rows"));
            }
            op::PAGE => {
                let (answer, handed) = self.page(argument)?;
                return Ok(Replied::encoded(answer, handed, "page"));
            }
            op::UNNEST => {
                self.unnest(document)?;
                return Ok(Replied::encoded(document.to_vec(), None, "rows"));
            }
            op::STREAM => self.stream(argument)?,
            op::CLEANUP => self.cleanup(argument)?,
            op::COUNT => self.count_rows(argument)?,
            op::NORMALIZE => self.normalize(argument)?,
            op::IDENTITY => self.state.caller.identity.clone().unwrap_or(Value::Null),
            op::FILE_URL => self.file_url(argument)?,
            op::FILE_METADATA => self.file_metadata(argument)?,
            op::FUNCTION_METADATA => self.function_metadata(),
            op::TRANSACTION_METRICS => self.state.meter.metrics(),
            op::DEPLOYMENT_METADATA => self.deployment_metadata()?,
            op::SNAPSHOT => self.snapshot()?,
            op::REQUEST_METADATA => self.request_metadata(),
            op::INSERT => self.insert(argument, document)?,
            op::PATCH => {
                let unset = strings(argument, "unset");
                let patch = Rewrite::Patch { unset };
                self.change(Change::Rewrite(document, patch), argument)?
            }
            op::REPLACE => self.change(Change::Rewrite(document, Rewrite::Replace), argument)?,
            op::DELETE => self.change(Change::Delete, argument)?,
            op::SCHEDULE => self.schedule(argument)?,
            op::CANCEL => self.cancel(argument)?,
            op::FILE_DELETE => self.file_delete(argument)?,
            op::UPLOAD_URL => self.upload_url(),
            op::NEST => self.nest(argument)?,
            op::REWIND => self.rewind()?,
            op::LOG => Value::Null,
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
        };
        Ok(Replied {
            value: value.encode(),
            ..Replied::default()
        })
    }

    /// docs/spec/runtime/dispatch.yaml, Reached
    #[inline(never)]
    fn prefixed(op: u32, argument: &Value) -> Value {
        let paths: &[&[&str]] = match op {
            op::GET
            | op::COUNT
            | op::NORMALIZE
            | op::INSERT
            | op::PATCH
            | op::REPLACE
            | op::DELETE => &[&["table"]],
            op::STREAM | op::PAGE => &[
                &["query", "source", "tableName"],
                &["query", "source", "indexName"],
            ],
            _ => &[],
        };
        let mut argument = argument.clone();
        for path in paths {
            let named = path
                .iter()
                .try_fold(&mut argument, |held, name| held.get_mut(name));
            if let Some(Value::String(named)) = named {
                named.insert_str(0, EMBEDDED_PREFIX);
            }
        }
        argument
    }

    fn answer_with(&mut self, op: u32, args: &[u8]) -> Answer<'_> {
        let (argument, document) = Self::argument(op, args, self.env.names);
        self.reply = self.op(op, &argument, document);
        match &self.reply {
            Ok(replied) => Ok(Answered {
                value: &replied.value,
                row: replied.row.as_deref(),
                handed: replied
                    .handed
                    .as_ref()
                    .map(|(handed, under)| (handed, *under)),
            }),
            Err(failure) => Err(rejected(failure)),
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

    fn function_metadata(&self) -> Value {
        let frame = self
            .state
            .frames
            .last()
            .map_or_default(|frame| frame.name.as_str());
        let mut name = canonical(frame).to_owned();
        // docs/spec/sync/pages.yaml, Transport
        if !name.contains(':') {
            name.push_str(":default");
        }
        Value::Object(Object::from([
            ("name", Value::String(name)),
            ("componentPath", Value::String(String::new())),
        ]))
    }

    #[inline(never)]
    fn deployment_metadata(&self) -> Result<Value, Fault> {
        let held = self.env.store.deployment().read().map_err(authored)?;
        held.ok_or_else(|| {
            fault(
                "EMBEDDED_OFFLINE",
                "The device has not connected to its deployment yet, so it does not know the deployment's metadata.",
            )
        })
    }

    /// docs/spec/mutations/commit/timestamps.yaml, Snapshot
    #[inline(never)]
    fn snapshot(&mut self) -> Result<Value, Fault> {
        let at = if let Some(at) = self.state.reads.snapshot {
            at
        } else {
            let at = self.env.store.clock().commit().map_err(authored)?;
            self.state.reads.snapshot = Some(at);
            at
        };
        Ok(Value::Int64(at))
    }

    fn request_metadata(&self) -> Value {
        let job = match &self.state.body {
            Body::Mutation(mutation) => mutation.job.as_ref(),
            Body::Action { job } => job.as_ref(),
            Body::Query { .. } => None,
        };
        let held = |held: Option<&String>| held.cloned().map_or(Value::Null, Value::String);
        Value::Object(Object::from([
            ("ip", Value::Null),
            ("userAgent", Value::Null),
            ("requestId", Value::String(self.state.request_id.clone())),
            ("scheduledFunctionId", held(job)),
            ("authToken", held(self.state.caller.token.as_ref())),
        ]))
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
        let exceeded = match outcome {
            Outcome::Returned(bytes) => {
                return self.state.finish(Finished::Returned(bytes.to_vec()));
            }
            Outcome::Threw(thrown) => {
                let failure = Box::new(thrown_failure(&thrown));
                return self.state.finish(Finished::Threw(failure));
            }
            Outcome::Exceeded(message) => message.to_owned(),
            Outcome::Nested => {
                let name = self
                    .state
                    .frames
                    .first()
                    .map_or_default(|frame| frame.name.as_str());
                super::unbounded_text(name, &format!("invalid: {}", value::Large::nested()))
            }
        };
        self.state.exceed(exceeded);
    }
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
    let failure = thrown.code.map_or_else(
        || Failure::plain(thrown.message),
        |code| Failure {
            refusal: thrown.refusal.map(str::to_owned),
            ..Failure::coded(code, thrown.message)
        },
    );
    let name = if thrown.name.is_empty() {
        "Error"
    } else {
        thrown.name
    };
    Failure {
        name: Some(name.to_owned()),
        ..failure
    }
}
