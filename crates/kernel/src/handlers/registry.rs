//! docs/spec/runtime/dispatch.yaml, Registered

use runtime::Kind;
use std::cell::OnceCell;

use rustc_hash::{FxHashMap, FxHashSet};
use storage::StorageError;
use value::{Object, Validator, Value};

/// docs/spec/runtime/dispatch.yaml, Registered
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Placement {
    /// docs/spec/runtime/dispatch.yaml, Registered
    Replicated,
    /// docs/spec/runtime/dispatch.yaml, Registered
    Local,
}

/// docs/spec/runtime/dispatch.yaml, Registered
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Scope {
    Root,
    Embedded,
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

pub(crate) struct Function {
    pub(crate) kind: Kind,
    pub(crate) internal: bool,
    pub(crate) placement: Placement,
    /// docs/spec/runtime/dispatch.yaml, Registered, Foreseen; docs/spec/runtime/limits/transactions.yaml, Guarded
    pub(crate) context: usize,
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
    pub(crate) returns_walk: Option<storage::walk::Walk>,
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
    /// docs/spec/runtime/dispatch.yaml, Registered
    tables: FxHashSet<String>,
    /// docs/spec/runtime/dispatch.yaml, Registered
    described: Value,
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
        "the pack counted no context of {module}, which a replay of its mutations predicts"
    ))
}

/// docs/spec/runtime/dispatch.yaml, Registered
fn counted(item: &Value) -> Result<usize, StorageError> {
    match item.get("context") {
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
        let mut tables = FxHashSet::default();
        let mut held = Vec::with_capacity(items.len());
        for item in items {
            let name = item
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(malformed)?;
            let hosts = item.get("placement").and_then(Value::as_str) == Some("hosted");
            let kind = match item.get("kind").and_then(Value::as_str) {
                Some("table") if hosts => {
                    tables.insert(name.to_owned());
                    continue;
                }
                Some("context") => {
                    contexts.insert(name.to_owned(), counted(&item)?);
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
            let placement = match item.get("placement").and_then(Value::as_str) {
                Some("local") => Placement::Local,
                _ => Placement::Replicated,
            };
            let context = match placement {
                Placement::Local => 0,
                Placement::Replicated => counted(&item)?,
            };
            replicated |= placement == Placement::Replicated && kind == Kind::Mutation;
            functions.insert(
                name.to_owned(),
                Function {
                    kind,
                    internal: item.get("internal").and_then(Value::as_bool) == Some(true),
                    placement,
                    context,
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
        Ok(Self {
            functions,
            hosted,
            contexts,
            tables,
            described: Value::Array(held),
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
        let Value::Array(items) = &self.described else {
            return Err(malformed());
        };
        let item = items.get(function.at).ok_or_else(malformed)?;
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(malformed)?;
        let (args, walk) = declared(item, name, "args", "exportArgs")?;
        let (returns, returns_walk) = declared(item, name, "returns", "exportReturns")?;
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
            returns_walk,
            sealed,
        }))
    }

    /// docs/spec/runtime/dispatch.yaml, Registered
    pub(crate) fn hosts(&self, table: &str) -> bool {
        self.tables.contains(table)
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
        let Value::Array(items) = &self.described else {
            return Value::Array(Vec::new());
        };
        Value::Array(
            items
                .iter()
                .map(|item| {
                    let mut placed = Object::with_capacity(4);
                    for field in ["name", "kind", "placement", "sealed"] {
                        if let Some(value) = item.get(field) {
                            placed.insert(field, value.clone());
                        }
                    }
                    Value::Object(placed)
                })
                .collect(),
        )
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

/// docs/spec/runtime/dispatch.yaml, Systems
pub(crate) fn path(name: &str) -> [&str; 4] {
    let (module, export) = name.split_once(':').unwrap_or((name, "default"));
    let file = module.rsplit('/').next().unwrap_or(module);
    let suffix = if file.rfind('.').is_some_and(|at| at > 0) {
        ""
    } else {
        ".js"
    };
    [module, suffix, ":", export]
}

/// docs/spec/runtime/dispatch.yaml, Registered
pub(crate) fn canonical(name: &str) -> &str {
    name.trim_suffix(":default")
}
