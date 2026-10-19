//! The core's half of the handler port, for one run: every read the handler makes answered from
//! the store and what the run staged, every write staged or refused, every effect it awaits
//! recorded for the core to perform (`packages/embedded/src/device/context/port.ts`).

use std::sync::Arc;

use binding::Failure;
use script::{Answer, Effect, Outcome, Port, RunId};
use storage::{
    EmbeddedStore, IdMappingContent, JobCompletion, Page, RunWrite, ScheduledFunctionKind,
    ScheduledJob, StorageError, TableDef, TablePlacement,
};
use value::{Entropy, Limits, Object, Time, Value};

use crate::files::Urls;

use super::ids::{self, Ids};
use super::meter::{Metric, Room};
use super::registry::{canonical, Placement, Registry, Scope, EMBEDDED_PREFIX};
use super::rows;
use super::state::{Finished, State};

/// What a run reaches of the core beyond its own state.
pub(crate) struct Env<'a> {
    pub(crate) store: &'a EmbeddedStore,
    pub(crate) registry: &'a Registry,
    pub(crate) ids: &'a mut Ids,
    pub(crate) urls: &'a mut Urls,
    pub(crate) entropy: &'a mut Entropy,
    pub(crate) now: Time,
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
    failure: String,
}

/// The port's operations (`device/context/port.ts`, `Op`).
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
    pub(crate) const HELD: u32 = 29;
    pub(crate) const BUILT: u32 = 30;
    pub(crate) const DISCLOSE: u32 = 31;
    pub(crate) const REVISION: u32 = 32;
}

/// A refusal in the lexicon's words: the code, then the message.
#[cold]
#[inline(never)]
pub(crate) fn fault(code: &str, message: &str) -> String {
    format!("[convex-embedded:{code}] {message}")
}

/// Whether `table` is one of Convex's system tables, which `db.system` reads alone: the embedded
/// component's tables, prefixed with `_` as the store holds them, are not.
pub(crate) fn system(table: &str) -> bool {
    table.starts_with('_') && !table.starts_with(EMBEDDED_PREFIX)
}

#[cold]
#[inline(never)]
pub(crate) fn invalid(message: &str) -> String {
    Failure::from(StorageError::Convex(message.to_owned())).0
}

#[cold]
#[inline(never)]
pub(crate) fn unsupported(message: &str) -> String {
    fault("EMBEDDED_UNSUPPORTED", message)
}

#[cold]
#[inline(never)]
pub(crate) fn typed(error: StorageError) -> String {
    Failure::from(error).0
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
            failure: String::new(),
        }
    }

    /// The definition of `table`.
    pub(crate) fn def(&self, table: &str) -> Result<Arc<TableDef>, String> {
        self.env.store.table(table).map_err(|_| {
            fault(
                "EMBEDDED_INVALID_ARGUMENT",
                &format!("unknown table: {table}"),
            )
        })
    }

    /// Refuses a table the function's placement may not reach.
    pub(crate) fn view(&self, def: &TableDef) -> Result<(), String> {
        if !self.state.device && def.placement != TablePlacement::Replicated {
            return Err(unsupported(&format!(
                "Replicated functions cannot access device table {}.",
                def.name
            )));
        }
        Ok(())
    }

    /// The length of the hosted ids a table's rows hold, which a document is measured with.
    pub(crate) fn hosted(&self, def: &TableDef) -> Result<usize, String> {
        if def.placement != TablePlacement::Replicated {
            return Ok(Limits::SHORTEST_ID);
        }
        self.env
            .store
            .id()
            .hosted()
            .length(&def.name)
            .map_err(typed)
    }

    /// The local id hosted `convex_id` of `table` maps to.
    pub(crate) fn mapped(&self, table: &str, convex_id: &str) -> Result<Option<String>, String> {
        Ok(self
            .env
            .store
            .id()
            .hosted()
            .read(table, convex_id)
            .map_err(typed)?
            .map(|mapping| mapping.local_id))
    }

    /// The documents a page holds, as the handler receives them.
    pub(crate) fn documents(&self, page: &Page) -> Result<Vec<Object>, String> {
        let names = self.env.store.doc().names(page.shape).map_err(typed)?;
        rows::documents(&names, page).map_err(|refusal| {
            fault(
                "EMBEDDED_INVARIANT",
                &format!(
                    "the store answered a page that is not its rows: {}",
                    refusal.expected
                ),
            )
        })
    }

    /// A document's size as Convex counts it, its `_id` the hosted id its table's rows hold.
    pub(crate) fn measure(&self, def: &TableDef, document: &Object) -> Result<usize, String> {
        let hosted = self.hosted(def)?;
        let id_length = document
            .get("_id")
            .and_then(Value::as_str)
            .map_or(hosted, str::len);
        Ok((document.size() + hosted).saturating_sub(id_length))
    }

    /// The stored row `id` of `def`, with no collaborative field built.
    pub(crate) fn stored(&self, def: &TableDef, id: &str) -> Result<Option<Object>, String> {
        let page = self
            .env
            .store
            .doc()
            .read(&def.name, &[id.to_owned()], Some(&[]), false)
            .map_err(typed)?;
        Ok(self.documents(&page)?.into_iter().next())
    }

    fn belongs(table: &str, minted: Option<&str>, def: &TableDef) -> bool {
        minted.is_some_and(|minted| minted == table || minted == def.name)
    }

    fn row(&self, row: &storage::Row) -> Result<Option<Object>, String> {
        let page = Page {
            shape: row.shape,
            rows: row.row.clone(),
            ..Page::default()
        };
        Ok(self.documents(&page)?.into_iter().next())
    }

    fn op(&mut self, op: u32, argument: &Value) -> Result<Value, String> {
        let embedded = self
            .state
            .top()
            .is_some_and(|frame| frame.scope == Scope::Embedded);
        let scoped;
        let argument = if embedded {
            scoped = Self::prefixed(op, argument);
            &scoped
        } else {
            argument
        };
        Ok(match op {
            op::GET => self.get(argument)?,
            op::STREAM => self.stream(argument)?,
            op::NEXT => self.next(argument)?,
            op::CLEANUP => self.cleanup(argument)?,
            op::PAGE => self.page(argument)?,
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
            op::INSERT => self.insert(argument)?,
            op::PATCH => self.patch(argument)?,
            op::REPLACE => self.replace(argument)?,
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
            op::HELD => self.held(argument)?,
            op::BUILT => self.built(argument)?,
            op::DISCLOSE => self.disclose(argument),
            op::REVISION => self.revision(argument)?,
            _ => {
                return Err(fault(
                    "EMBEDDED_INVARIANT",
                    &format!("no port operation {op}"),
                ))
            }
        })
    }

    /// Whether the running function is the application's, whose rows a push names; the embedded
    /// component's are the device's alone.
    fn root(&self) -> bool {
        self.state
            .top()
            .is_none_or(|frame| frame.scope == Scope::Root)
    }

    /// The argument of a port operation as the store names its tables: an embedded component
    /// function addresses its own tables by their names, and the store holds them under a prefix.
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
            | op::DELETE => {
                if let Some(table) = text(argument, "table") {
                    fields.insert("table", Value::String(prefix(table)));
                }
            }
            op::STREAM | op::PAGE => {
                if let Some(Value::Object(query)) = argument.get("query") {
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
            }
            _ => {}
        }
        Value::Object(fields)
    }

    fn answer_with(&mut self, op: u32, args: &[u8]) -> Answer<'_> {
        let argument = Value::decode(args).unwrap_or(Value::Null);
        match self.op(op, &argument) {
            Ok(value) => {
                self.answer = value.encode();
                Ok(&self.answer)
            }
            Err(message) => {
                self.failure = message;
                Err(&self.failure)
            }
        }
    }

    pub(super) fn get(&mut self, argument: &Value) -> Result<Value, String> {
        let id = text(argument, "id").ok_or_else(|| invalid("get names an id"))?;
        let given_system = argument.get("system").and_then(Value::as_bool) == Some(true);
        let minted = ids::owner(id);
        if minted.is_none() && ids::hosted(id).is_none() {
            return Err(fault(
                "EMBEDDED_INVALID_ARGUMENT",
                &format!(
                    "Invalid argument `id` for `db.{}get`: {id} is not a valid Convex ID",
                    if given_system { "system." } else { "" }
                ),
            ));
        }
        let named = given(argument, "table").and_then(Value::as_str);
        if given_system {
            return self.system_get(named, id);
        }
        let table = named.or(minted).unwrap_or("");
        if table.is_empty() {
            self.state.tracker.read_point(false, None);
            return Ok(Value::Null);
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
            let Some(local) = self.mapped(&def.name, id)? else {
                self.state.tracker.table(&def.name);
                self.state.tracker.read_point(false, None);
                return Ok(Value::Null);
            };
            local
        } else if Self::belongs(table, minted, &def) {
            id.to_owned()
        } else {
            return Err(fault(
                "EMBEDDED_INVALID_ARGUMENT",
                &format!("get: id does not belong to table {table}"),
            ));
        };
        self.row_of(&def, &local)
    }

    /// The row `id` of `def` as this run reads it, charged: a mutation reads through what it
    /// staged, with every collaborative field built.
    fn row_of(&mut self, def: &Arc<TableDef>, id: &str) -> Result<Value, String> {
        if self.state.mutation {
            let root = self.root();
            let Some(read) = self
                .env
                .store
                .run()
                .read(&def.name, id, root)
                .map_err(typed)?
            else {
                return Ok(Value::Null);
            };
            let size = read.size;
            let Some(document) = self.row(&read.row)? else {
                return Ok(Value::Null);
            };
            self.state.meter.rows(&def.name, 1, size).map_err(typed)?;
            return Ok(Value::Object(document));
        }
        self.state.tracker.doc(&def.name, id);
        let stored = self.stored(def, id)?;
        self.state.tracker.read_point(stored.is_some(), Some(id));
        let Some(document) = stored else {
            return Ok(Value::Null);
        };
        let size = self.measure(def, &document)?;
        self.state.meter.read(&def.name, size).map_err(typed)?;
        Ok(Value::Object(document))
    }

    fn normalize(&mut self, argument: &Value) -> Result<Value, String> {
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
        let minted = ids::owner(id);
        if minted.is_some() || ids::hosted(id).is_none() {
            return Ok(match minted {
                Some(minted) if minted == table || minted == name => Value::String(id.to_owned()),
                _ => Value::Null,
            });
        }
        let mapping = self.env.store.id().hosted().read(name, id).map_err(typed)?;
        if let Some(mapping) = mapping {
            return Ok(Value::String(mapping.local_id));
        }
        let held = self.env.store.id().hosted().any(name).map_err(typed)?;
        if let Some(held) = held {
            if ids::hosted(&held) != ids::hosted(id) {
                return Ok(Value::Null);
            }
        }
        let local = storage::remote_doc_id_encode(name, id);
        if self.state.mutation && !is_system {
            self.env
                .store
                .run()
                .alias(name, &local, id)
                .map_err(typed)?;
        }
        Ok(Value::String(local))
    }

    fn function_metadata(&self) -> Value {
        let name = self.state.top().map_or("", |frame| frame.name.as_str());
        let mut out = Object::new();
        out.insert("name", Value::String(canonical(name).to_owned()));
        out.insert("componentPath", Value::String(String::new()));
        Value::Object(out)
    }

    fn deployment_metadata(&self) -> Result<Value, String> {
        match self.env.store.deployment().read().map_err(typed)? {
            Some(held) => Ok(held),
            None => Err(fault(
                "EMBEDDED_OFFLINE",
                "The device has not connected to its deployment yet, so it does not know the deployment's metadata.",
            )),
        }
    }

    fn snapshot(&mut self) -> Result<Value, String> {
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

    /// Whether the store holds each of `fields` of each row `ids` names, row by row.
    fn held(&self, argument: &Value) -> Result<Value, String> {
        let table = text(argument, "table").unwrap_or("");
        let strings = |name: &str| -> Vec<String> {
            argument
                .get(name)
                .and_then(Value::as_array)
                .map_or_else(Vec::new, |items| {
                    items
                        .iter()
                        .filter_map(|item| item.as_str().map(str::to_owned))
                        .collect()
                })
        };
        let flags = self
            .env
            .store
            .doc()
            .held(table, &strings("ids"), &strings("fields"))
            .map_err(typed)?;
        Ok(Value::Array(
            flags.into_iter().map(Value::Boolean).collect(),
        ))
    }

    /// The rows `at` names with `fields` built, a row gone since left out.
    fn built(&self, argument: &Value) -> Result<Value, String> {
        let table = text(argument, "table").unwrap_or("");
        let at: Vec<(String, f64)> =
            argument
                .get("at")
                .and_then(Value::as_array)
                .map_or_else(Vec::new, |items| {
                    items
                        .iter()
                        .filter_map(|item| {
                            let id = text(item, "id")?.to_owned();
                            let time = match item.get("time")? {
                                Value::Float64(time) => *time,
                                _ => return None,
                            };
                            Some((id, time))
                        })
                        .collect()
                });
        let fields: Vec<String> = argument
            .get("fields")
            .and_then(Value::as_array)
            .map_or_else(Vec::new, |items| {
                items
                    .iter()
                    .filter_map(|item| item.as_str().map(str::to_owned))
                    .collect()
            });
        let page = self
            .env
            .store
            .doc()
            .rows(table, &at, &fields)
            .map_err(typed)?;
        Ok(Value::Array(
            self.documents(&page)?
                .into_iter()
                .map(Value::Object)
                .collect(),
        ))
    }

    /// Records that the handler read collaborative `field` of `table`.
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
    ) -> Result<(), String> {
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
            .map_err(typed)?;
        if reads {
            self.state
                .meter
                .rows(&def.name, 1, written.read)
                .map_err(typed)?;
        }
        self.state.meter.write(written.written).map_err(typed)
    }

    /// The document a write carries, refused as Convex refuses a non-object.
    fn fields(argument: &Value, name: &str) -> Object {
        match argument.get(name) {
            Some(Value::Object(fields)) => fields.clone(),
            _ => Object::new(),
        }
    }

    fn insert(&mut self, argument: &Value) -> Result<Value, String> {
        let table = text(argument, "table").unwrap_or("");
        if system(table) {
            return Err(fault(
                "EMBEDDED_INVALID_ARGUMENT",
                "System tables (prefixed with `_`) are read-only.",
            ));
        }
        let def = self.def(table)?;
        self.view(&def)?;
        let fields = Self::fields(argument, "value");
        if fields.contains_key("_id") {
            return Err(fault(
                "EMBEDDED_INVALID_ARGUMENT",
                "insert: document must not contain the system field \"_id\"",
            ));
        }
        if fields.contains_key("_creationTime") {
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
        let id = self.env.ids.fresh(table);
        let write = RunWrite::Insert {
            table: def.name.clone(),
            id: id.clone(),
            root: self.root(),
        };
        self.stage(&def, &write, &Value::Object(fields).encode(), false)?;
        Ok(Value::String(id))
    }

    /// The device's id for the row a write names, or `None` when no mapping knows it.
    fn target(&self, def: &TableDef, id: &str) -> Result<Option<String>, String> {
        if ids::owner(id).is_some() || ids::hosted(id).is_none() {
            return Ok(Some(id.to_owned()));
        }
        self.mapped(&def.name, id)
    }

    /// The table and id a write names: `table` when the call named it, else the id's own.
    fn named(argument: &Value) -> Result<(&str, &str), String> {
        let id = text(argument, "id").ok_or_else(|| invalid("a write names an id"))?;
        let table = given(argument, "table")
            .and_then(Value::as_str)
            .or_else(|| ids::owner(id))
            .unwrap_or("");
        Ok((table, id))
    }

    /// A write's fields without the system fields, which name the row it writes: `_id` here,
    /// `_creationTime` as the time it must match.
    fn system(method: &str, mut fields: Object, id: &str) -> Result<(Object, Option<f64>), String> {
        if let Some(named) = fields.remove("_id") {
            if named.as_str() != Some(id) {
                let shown = named.as_str().unwrap_or("");
                return Err(fault(
                    "EMBEDDED_INVALID_ARGUMENT",
                    &format!("{method}: \"_id\" ({shown}) does not match the document id {id}"),
                ));
            }
        }
        let time = match fields.remove("_creationTime") {
            None => None,
            Some(Value::Float64(time)) => Some(time),
            Some(_) => {
                return Err(fault(
                    "EMBEDDED_INVALID_ARGUMENT",
                    &format!("{method}: \"_creationTime\" does not match the stored document"),
                ))
            }
        };
        Ok((fields, time))
    }

    fn patch(&mut self, argument: &Value) -> Result<Value, String> {
        let (table, named) = Self::named(argument)?;
        let table = table.to_owned();
        if system(&table) {
            return Err(fault(
                "EMBEDDED_INVALID_ARGUMENT",
                "System tables can only be accessed with db.system.",
            ));
        }
        let def = self.def(&table)?;
        self.view(&def)?;
        let Some(id) = self.target(&def, named)? else {
            return Err(fault(
                "EMBEDDED_INVALID_ARGUMENT",
                &format!("Update on nonexistent document ID {named}"),
            ));
        };
        if !Self::belongs(&table, ids::owner(&id), &def) {
            return Err(fault(
                "EMBEDDED_INVALID_ARGUMENT",
                &format!("patch: id does not belong to table {table}"),
            ));
        }
        let (fields, time) = Self::system("patch", Self::fields(argument, "value"), &id)?;
        if self.state.device && def.placement == TablePlacement::Replicated {
            let field = fields.keys().next().unwrap_or("");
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
        let write = RunWrite::Patch {
            table: def.name.clone(),
            id,
            unset,
            time,
            root: self.root(),
        };
        self.stage(&def, &write, &Value::Object(fields).encode(), true)?;
        Ok(Value::Null)
    }

    fn replace(&mut self, argument: &Value) -> Result<Value, String> {
        let (table, named) = Self::named(argument)?;
        let table = table.to_owned();
        let def = self.def(&table)?;
        self.view(&def)?;
        let Some(id) = self.target(&def, named)? else {
            return Err(fault(
                "EMBEDDED_INVALID_ARGUMENT",
                &format!("Replace on nonexistent document ID {named}"),
            ));
        };
        if !Self::belongs(&table, ids::owner(&id), &def) {
            return Err(fault(
                "EMBEDDED_INVALID_ARGUMENT",
                &format!("replace: id does not belong to table {table}"),
            ));
        }
        let (fields, time) = Self::system("replace", Self::fields(argument, "value"), &id)?;
        if self.state.device && def.placement == TablePlacement::Replicated {
            return Err(unsupported(&format!(
                "Local functions cannot replace replicated table {table}."
            )));
        }
        self.state.meter.point(&def.name, &id).map_err(typed)?;
        let write = RunWrite::Replace {
            table: def.name.clone(),
            id,
            time,
            root: self.root(),
        };
        self.stage(&def, &write, &Value::Object(fields).encode(), true)?;
        Ok(Value::Null)
    }

    fn delete(&mut self, argument: &Value) -> Result<Value, String> {
        let (table, named) = Self::named(argument)?;
        let table = table.to_owned();
        let def = self.def(&table)?;
        let Some(id) = self.target(&def, named)? else {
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
        if !Self::belongs(&table, ids::owner(&id), &def) {
            return Err(fault(
                "EMBEDDED_INVALID_ARGUMENT",
                &format!("delete: id does not belong to table {table}"),
            ));
        }
        self.state.meter.point(&def.name, &id).map_err(typed)?;
        let write = RunWrite::Delete {
            table: def.name.clone(),
            id,
            root: self.root(),
        };
        self.stage(&def, &write, &[], true)?;
        Ok(Value::Null)
    }

    /// What a `schedule` of `name` is, refused where a function may not schedule it.
    fn kind_of(&self, name: &str) -> Result<ScheduledFunctionKind, String> {
        let function = self.env.registry.get(canonical(name)).ok_or_else(|| {
            fault(
                "EMBEDDED_INVALID_ARGUMENT",
                &format!("not a registered function: {name}"),
            )
        })?;
        let caller = self.state.top().map(|frame| frame.placement);
        if caller != Some(Placement::Local) && function.placement == Placement::Local {
            return Err(fault(
                "EMBEDDED_INVALID_ARGUMENT",
                &format!("{name} is a local function and cannot be scheduled."),
            ));
        }
        let kind = match function.kind {
            script::Kind::Mutation => ScheduledFunctionKind::Mutation,
            script::Kind::Action => ScheduledFunctionKind::Action,
            script::Kind::Query => {
                return Err(fault(
                    "EMBEDDED_INVALID_ARGUMENT",
                    &format!("{name} cannot be scheduled locally."),
                ))
            }
        };
        if caller == Some(Placement::Local) && function.placement != Placement::Local {
            return Err(fault(
                "EMBEDDED_INVALID_ARGUMENT",
                &format!(
                    "{name} is not a local function: a local function schedules local functions."
                ),
            ));
        }
        Ok(kind)
    }

    fn schedule(&mut self, argument: &Value) -> Result<Value, String> {
        let name = text(argument, "name")
            .ok_or_else(|| unsupported("A scheduled function is named by its path."))?;
        let kind = self.kind_of(name)?;
        let ts = match argument.get("ts") {
            Some(Value::Float64(ts)) => *ts,
            _ => {
                return Err(invalid(
                    "The invoke time must be a Date or a finite timestamp",
                ))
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
        self.state.effects.schedules.push(job);
        Ok(Value::String(id))
    }

    fn cancel(&mut self, argument: &Value) -> Result<Value, String> {
        let id = text(argument, "id").ok_or_else(|| invalid("cancel names a job"))?;
        self.state.effects.cancels.push(JobCompletion {
            job_id: id.to_owned(),
            now_ms: self.env.now.now_ms(),
        });
        Ok(Value::Null)
    }

    /// The device's id for a file `storage_id` names, by the id this device minted or the hosted
    /// id it maps to.
    fn local_file(&self, storage_id: &str) -> Result<String, String> {
        if ids::owner(storage_id).is_some() {
            return Ok(storage_id.to_owned());
        }
        Ok(self
            .env
            .store
            .id()
            .hosted()
            .read("_storage", storage_id)
            .map_err(typed)?
            .map_or_else(|| storage_id.to_owned(), |mapping| mapping.local_id))
    }

    fn file_metadata_of(
        &mut self,
        storage_id: &str,
    ) -> Result<Option<storage::FileMetadata>, String> {
        self.state.tracker.table("_storage");
        let local = self.local_file(storage_id)?;
        if self.state.effects.deletes.contains(&local) {
            return Ok(None);
        }
        let metadata = self.env.store.file().read(&local).map_err(typed)?;
        if metadata.is_none() {
            let mapping = self
                .env
                .store
                .id()
                .read("_storage", &local)
                .map_err(typed)?;
            if mapping
                .is_some_and(|mapping| matches!(mapping.mapping, IdMappingContent::Mapped { .. }))
            {
                self.state.tracker.waiting = true;
            }
        }
        Ok(metadata)
    }

    fn file_url(&mut self, argument: &Value) -> Result<Value, String> {
        let storage_id = text(argument, "storageId").unwrap_or("");
        Ok(match self.file_metadata_of(storage_id)? {
            None => Value::Null,
            Some(metadata) => Value::String(format!(
                "http://convex-embedded.local/__convex_embedded/file/{}",
                metadata.storage_id
            )),
        })
    }

    fn file_metadata(&mut self, argument: &Value) -> Result<Value, String> {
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

    fn file_delete(&mut self, argument: &Value) -> Result<Value, String> {
        let storage_id = text(argument, "storageId").unwrap_or("");
        let local = self.local_file(storage_id)?;
        let gone = self.state.effects.deletes.contains(&local)
            || self.env.store.file().read(&local).map_err(typed)?.is_none();
        if gone {
            return Err(fault(
                "EMBEDDED_INVALID_ARGUMENT",
                &format!("File {storage_id} not found"),
            ));
        }
        self.state.effects.deletes.push(local);
        Ok(Value::Null)
    }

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

    fn effect(&mut self, op: u32, args: &[u8], effect: Effect) -> Result<(), &str> {
        let argument = Value::decode(args).unwrap_or(Value::Null);
        self.requests.push(Requested {
            effect,
            op,
            argument,
        });
        Ok(())
    }

    fn finish(&mut self, _run: RunId, outcome: Outcome<'_>) {
        self.state.finished = Some(match outcome {
            Outcome::Returned(bytes) => Finished::Returned(bytes.to_vec()),
            Outcome::Threw(thrown) => Finished::Threw {
                name: thrown.name.to_owned(),
                message: thrown.message.to_owned(),
                data: thrown.data.map(<[u8]>::to_vec),
            },
            Outcome::Exceeded(message) => Finished::Exceeded(message.to_owned()),
        });
    }
}
