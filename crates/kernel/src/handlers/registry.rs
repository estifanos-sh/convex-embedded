//! docs/spec/runtime/dispatch.yaml, Registered

use runtime::Kind;
use std::borrow::Cow;
use std::cell::OnceCell;

use rustc_hash::FxHashMap;
use storage::{FileSeal, FileState, StorageError, TableDef, TablePlacement};
use value::{Validator, Value};

use super::meter::Bounds;
use super::session::{Fault, unsupported};

/// docs/spec/runtime/dispatch.yaml, Registered
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Placement {
    /// docs/spec/runtime/dispatch.yaml, Registered
    Replicated,
    /// docs/spec/runtime/dispatch.yaml, Registered
    Local,
}

impl Placement {
    /// docs/spec/runtime/dispatch.yaml, Reached
    pub(crate) const fn rules(self) -> &'static Rules {
        match self {
            Self::Replicated => &REPLICATED,
            Self::Local => &LOCAL,
        }
    }
}

/// docs/spec/runtime/dispatch.yaml, Reached
#[derive(Clone, Copy)]
pub(crate) enum Reach<'a> {
    Read,
    Write(&'a dyn Fn() -> String),
}

/// docs/spec/runtime/dispatch.yaml, Reached; docs/spec/runtime/dispatch.yaml, Metered; docs/spec/files/storage.yaml, Local; docs/spec/mutations/nested.yaml, Staged
pub(crate) struct Rules {
    pub(crate) bounds: &'static Bounds,
    pub(crate) table: fn(Reach<'_>, &TableDef) -> Result<(), Fault>,
    pub(crate) calls: Placement,
    pub(crate) file: FileState,
    pub(crate) foreign: fn(&str) -> String,
    pub(crate) unscheduled: &'static str,
}

static REPLICATED: Rules = Rules {
    bounds: &Bounds::CONVEX,
    table: replicated_table,
    calls: Placement::Replicated,
    file: FileState::Own {
        seal: FileSeal::Plain,
    },
    foreign: |name| value::Reach::called(&format!("local function {name}")),
    unscheduled: "is a local function and cannot be scheduled.",
};

static LOCAL: Rules = Rules {
    bounds: &Bounds::DEVICE,
    table: local_table,
    calls: Placement::Local,
    file: FileState::Local,
    foreign: |name| format!("Embedded local functions cannot call replicated function {name}."),
    unscheduled: "is not a local function: a local function schedules local functions.",
};

/// docs/spec/runtime/dispatch.yaml, Reached
fn replicated_table(_: Reach<'_>, def: &TableDef) -> Result<(), Fault> {
    if def.placement != TablePlacement::Replicated {
        return Err(unsupported(&value::Reach::replicated(
            &value::Reach::table(&def.name),
        )));
    }
    Ok(())
}

/// docs/spec/runtime/dispatch.yaml, Reached
fn local_table(reach: Reach<'_>, def: &TableDef) -> Result<(), Fault> {
    if let Reach::Write(refused) = reach
        && def.placement == TablePlacement::Replicated
    {
        return Err(unsupported(&refused()));
    }
    Ok(())
}

/// docs/spec/runtime/dispatch.yaml, Registered
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Scope {
    Root,
    Embedded,
}

impl Scope {
    /// docs/spec/runtime/dispatch.yaml, Reached
    pub(crate) fn table(self, name: &str) -> Cow<'_, str> {
        match self {
            Self::Root => Cow::Borrowed(name),
            Self::Embedded => Cow::Owned([EMBEDDED_PREFIX, name].concat()),
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Reached
    pub(crate) fn system(self, table: &str) -> bool {
        let component = self == Self::Embedded && table.starts_with(EMBEDDED_PREFIX);
        table.starts_with('_') && !component
    }
}

/// docs/spec/runtime/dispatch.yaml, Registered
pub(crate) const EMBEDDED_PREFIX: &str = "__e_";

/// docs/spec/runtime/dispatch.yaml, Registered
const COMPONENT: &str = "_component/embedded/";

/// docs/spec/runtime/dispatch.yaml, Registered
const FIELDS: &str = "_component/embedded/fields";
/// docs/spec/runtime/dispatch.yaml, Registered
const CHUNKS: &str = "_component/embedded/chunks";
/// docs/spec/runtime/dispatch.yaml, Registered
const SETTLE: &str = "_settle";
/// docs/spec/sync/keys.yaml, Paged; docs/spec/runtime/bundler.yaml, Counted
const KEYRINGS: [&str; 2] = ["_embedded/keyrings", "_component/embedded/keyrings"];

pub(crate) struct Function {
    pub(crate) kind: Kind,
    pub(crate) internal: bool,
    pub(crate) placement: Placement,
    /// docs/spec/runtime/dispatch.yaml, Registered, Foreseen; docs/spec/runtime/limits/transactions.yaml, Guarded
    pub(crate) context: usize,
    /// docs/spec/runtime/meta.yaml, Load
    pub(crate) load: usize,
    /// docs/spec/runtime/dispatch.yaml, Registered
    at: usize,
    declared: OnceCell<Declared>,
}

/// docs/spec/runtime/dispatch.yaml, Registered
pub(crate) struct Declared {
    pub(crate) args: Option<Validator>,
    /// docs/spec/runtime/dispatch.yaml, Registered
    pub(crate) merged: Vec<(String, String)>,
    pub(crate) returns: Option<Validator>,
    pub(crate) walk: Option<storage::walk::Walk>,
    /// docs/spec/fields/sealed.yaml, Call
    pub(crate) sealed: Vec<SealedArg>,
}

/// docs/spec/runtime/dispatch.yaml, Registered
pub(crate) struct SealedArg {
    pub(crate) name: String,
    pub(crate) audience: String,
    pub(crate) veil: Veil,
}

/// docs/spec/fields/sealed.yaml, Call, Bound
pub(crate) enum Veil {
    /// docs/spec/fields/sealed.yaml, Bound
    Field(String, String),
    /// docs/spec/fields/sealed.yaml, Call, Bound
    Argument {
        table: Option<String>,
        validator: Validator,
        place: (String, String),
    },
}

pub(crate) struct Registry {
    functions: FxHashMap<String, Function>,
    /// docs/spec/runtime/dispatch.yaml, Registered
    hosted: FxHashMap<String, Kind>,
    /// docs/spec/runtime/dispatch.yaml, Registered, Foreseen
    contexts: [usize; 4],
    /// docs/spec/sync/keys.yaml, Paged
    pub(super) keyrings: usize,
    /// docs/spec/runtime/dispatch.yaml, Registered
    described: Vec<Value>,
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn malformed() -> StorageError {
    StorageError::Invariant(
        "the pack described its functions in a shape the core does not read".to_owned(),
    )
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn uncounted(module: &str) -> StorageError {
    StorageError::Invariant(format!(
        "the pack counted no context of {module}, which the device's calls are counted by"
    ))
}

/// docs/spec/runtime/dispatch.yaml, Registered
fn counted(item: &Value, field: &str) -> Result<usize, StorageError> {
    match item.get(field) {
        Some(Value::Float64(count)) if *count >= 0.0 && count.fract() == 0.0 => Ok(*count as usize),
        _ => Err(malformed()),
    }
}

/// docs/spec/runtime/dispatch.yaml, Registered
fn declared(
    item: &Value,
    name: &str,
    field: &str,
    export: &str,
) -> Result<(Option<Validator>, Option<storage::walk::Walk>), StorageError> {
    let Some(text) = item.get(field).and_then(Value::as_str) else {
        return Ok((None, None));
    };
    let json = runtime::validator(name, export, text).map_err(|_| malformed())?;
    if !matches!(json, Value::Object(_)) {
        return Ok((None, None));
    }
    Ok((
        Some(Validator::compile(&json, &[])),
        storage::walk::Walk::compile(&json, None),
    ))
}

impl Registry {
    /// docs/spec/runtime/dispatch.yaml, Registered
    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let Value::Array(items) = Value::decode(bytes).map_err(|_| malformed())? else {
            return Err(malformed());
        };
        let mut functions = FxHashMap::default();
        let mut hosted = FxHashMap::default();
        let mut contexts = FxHashMap::default();
        let mut replicated = false;
        let mut held = Vec::with_capacity(items.len());
        for item in items {
            let name = item
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(malformed)?;
            let hosts = item.get("placement").and_then(Value::as_str) == Some("hosted");
            let kind = match item.get("kind").and_then(Value::as_str) {
                Some("context") => {
                    contexts.insert(name.to_owned(), counted(&item, "context")?);
                    continue;
                }
                Some("query") => Kind::Query,
                Some("mutation") => Kind::Mutation,
                Some("action") => Kind::Action,
                _ => return Err(malformed()),
            };
            if hosts {
                hosted.insert(name.to_owned(), kind);
                continue;
            }
            let (placement, context, load) = match item.get("placement").and_then(Value::as_str) {
                Some("local") => (Placement::Local, 0, 1),
                _ => (
                    Placement::Replicated,
                    counted(&item, "context")?,
                    counted(&item, "load")?,
                ),
            };
            replicated |= placement == Placement::Replicated && kind == Kind::Mutation;
            functions.insert(
                name.to_owned(),
                Function {
                    kind,
                    internal: item.get("internal").and_then(Value::as_bool) == Some(true),
                    placement,
                    context,
                    load,
                    at: held.len(),
                    declared: OnceCell::new(),
                },
            );
            held.push(item);
        }
        // docs/spec/runtime/dispatch.yaml, Registered
        let needed = |module: &str| match contexts.get(module) {
            Some(&context) => Ok(context),
            None if replicated => Err(uncounted(module)),
            None => Ok(0),
        };
        let contexts = [
            needed(FIELDS)?,
            needed(storage::WIRE_ENDPOINT_PUSH)?,
            needed(CHUNKS)?,
            needed(SETTLE)?,
        ];
        let [transport, component] = KEYRINGS;
        let keyrings = needed(transport)? + needed(component)?;
        Ok(Self {
            functions,
            hosted,
            contexts,
            keyrings,
            described: held,
        })
    }

    pub(crate) fn get(&self, name: &str) -> Option<&Function> {
        self.functions.get(name)
    }

    /// docs/spec/runtime/dispatch.yaml, Registered
    pub(crate) fn declared<'r>(
        &self,
        function: &'r Function,
    ) -> Result<&'r Declared, StorageError> {
        if let Some(declared) = function.declared.get() {
            return Ok(declared);
        }
        let item = self.described.get(function.at).ok_or_else(malformed)?;
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(malformed)?;
        let (args, walk) = declared(item, name, "args", "exportArgs")?;
        let (returns, _) = declared(item, name, "returns", "exportReturns")?;
        let merged = match item.get("declared") {
            Some(Value::Object(declared)) => declared
                .iter()
                .filter_map(|(arg, kind)| Some((arg.to_owned(), kind.as_str()?.to_owned())))
                .collect(),
            _ => Vec::new(),
        };
        // docs/spec/fields/sealed.yaml, Call
        let sealed = match item.get("sealed") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Object(sealed)) => sealed
                .iter()
                .map(|(arg, described)| {
                    let text = |key: &str| described.get(key).and_then(Value::as_str);
                    let audience = text("audience").ok_or_else(malformed)?.to_owned();
                    let veil = match (text("table"), text("field")) {
                        (Some(table), Some(field)) => {
                            Veil::Field(table.to_owned(), field.to_owned())
                        }
                        _ => Veil::Argument {
                            table: text("audienceTable").map(ToOwned::to_owned),
                            validator: Validator::compile(
                                &Value::parse(text("validator").ok_or_else(malformed)?)
                                    .map_err(|_| malformed())?,
                                &[],
                            ),
                            // docs/spec/fields/sealed.yaml, Bound
                            place: (
                                if name.contains(':') {
                                    name.to_owned()
                                } else {
                                    format!("{name}:default")
                                },
                                arg.to_owned(),
                            ),
                        },
                    };
                    Ok(SealedArg {
                        name: arg.to_owned(),
                        audience,
                        veil,
                    })
                })
                .collect::<Result<_, StorageError>>()?,
            Some(_) => return Err(malformed()),
        };
        Ok(function.declared.get_or_init(|| Declared {
            args,
            merged,
            returns,
            walk,
            sealed,
        }))
    }

    /// docs/spec/runtime/dispatch.yaml, Registered, Foreseen; docs/spec/runtime/limits/transactions.yaml, Guarded, Replay
    pub(crate) const fn replayed(&self, context: usize) -> [usize; 5] {
        let [fields, push, chunks, settle] = self.contexts;
        [context, fields, push, chunks, settle]
    }

    /// docs/spec/runtime/dispatch.yaml, Registered
    pub(crate) fn hosted(&self, name: &str) -> Option<Kind> {
        self.hosted.get(name).copied()
    }

    /// docs/spec/fields/sealed.yaml, Recorded
    pub(crate) fn placed(&self) -> Value {
        let placed = |item: &Value| {
            Value::Object(
                ["name", "kind", "placement", "sealed"]
                    .into_iter()
                    .filter_map(|field| Some((field.to_owned(), item.get(field)?.clone())))
                    .collect(),
            )
        };
        Value::Array(self.described.iter().map(placed).collect())
    }
}

/// docs/spec/runtime/dispatch.yaml, Registered
pub(crate) fn scope_of(name: &str) -> Scope {
    if name.starts_with(COMPONENT) {
        Scope::Embedded
    } else {
        Scope::Root
    }
}

/// docs/spec/runtime/dispatch.yaml, Registered
pub(crate) fn component(reference: &str) -> Option<String> {
    let path = reference.strip_prefix("_reference/childComponent/embedded/")?;
    let (module, function) = path.rsplit_once('/')?;
    Some(format!("{COMPONENT}{module}:{function}"))
}

/// docs/spec/queries.yaml, System
pub(crate) use storage::function_path as path;

/// docs/spec/runtime/dispatch.yaml, Registered
pub(crate) fn canonical(name: &str) -> &str {
    name.trim_suffix(":default")
}
