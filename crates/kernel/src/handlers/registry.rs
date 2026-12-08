//! The application's functions as its pack registers them (`__script.describe`): each one's kind,
//! visibility, placement and compiled validators, looked up by the path Convex names it by; and
//! the deployment's own functions and tables the pack names, which the device never runs or holds.

use runtime::Kind;
use std::cell::OnceCell;

use rustc_hash::{FxHashMap, FxHashSet};
use storage::StorageError;
use value::{Object, Validator, Value};

/// Where a function runs.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Placement {
    /// On the device and, with a deployment, on it too.
    Replicated,
    /// On the device alone.
    Local,
}

/// The tables a function addresses: the application's, or the embedded component's, which the
/// store holds under the prefix [`EMBEDDED_PREFIX`].
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Scope {
    Root,
    Embedded,
}

/// What the store prefixes the embedded component's tables with, so they share the application's
/// layout.
pub(crate) const EMBEDDED_PREFIX: &str = "__e_";

/// The pack's module id prefix of the embedded component's functions.
const COMPONENT: &str = "_component/embedded/";

/// The component module of the lookups and the collection pass a replay predicts.
const FIELDS: &str = "_component/embedded/fields";
/// The component module of a held field's check, trial, log and hold.
const CHUNKS: &str = "_component/embedded/chunks";
/// The push's settle module, whose `checking` reads a held field's check.
const SETTLE: &str = "_settle";

pub(crate) struct Function {
    pub(crate) kind: Kind,
    pub(crate) internal: bool,
    pub(crate) placement: Placement,
    /// The index ranges its module's reused context adds to a deployment's transaction at each
    /// call, which the build counted from the bundle Convex deploys
    /// (docs/spec/runtime/limits/transactions.yaml, Guarded).
    pub(crate) context: usize,
    /// Where its description lies among the registry's.
    at: usize,
    declared: OnceCell<Declared>,
}

/// A function's declared validators, compiled, and where each types ids.
pub(crate) struct Declared {
    pub(crate) args: Option<Validator>,
    /// Each argument the function declared a collaborative whole value (`e.text()`,
    /// `e.rich()`), by name, with its merge kind.
    pub(crate) merged: Vec<(String, String)>,
    pub(crate) returns: Option<Validator>,
    pub(crate) walk: Option<storage::walk::Walk>,
    pub(crate) returns_walk: Option<storage::walk::Walk>,
    /// docs/spec/fields/sealed.yaml, Call: each sealed argument, its audience argument, and the
    /// table field its validator sits at.
    pub(crate) sealed: Vec<SealedArg>,
}

/// A sealed argument: its name, its audience argument's, and the table field its validator sits
/// at, once the schema placed it.
pub(crate) struct SealedArg {
    pub(crate) name: String,
    pub(crate) audience: String,
    pub(crate) placed: Option<(String, String)>,
}

pub(crate) struct Registry {
    functions: FxHashMap<String, Function>,
    /// The deployment's own functions by path, which the pack names but never holds: a replicated
    /// mutation may schedule one, and the device runs none.
    hosted: FxHashMap<String, Kind>,
    /// The counted contexts of the deployment's modules a replay predicts and the device holds no
    /// function of: the component's `fields` module, the push endpoint's, the component's `chunks`
    /// module and the push's settle module ([`Self::replayed`]).
    contexts: [usize; 4],
    /// The deployment's own tables, which the schema names and the device never holds.
    tables: FxHashSet<String>,
    /// The descriptions of the pack's own functions as it answered them, which hosts read.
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

/// The context an item names, a whole count.
fn counted(item: &Value) -> Result<usize, StorageError> {
    match item.get("context") {
        Some(Value::Float64(count)) if *count >= 0.0 && count.fract() == 0.0 => Ok(*count as usize),
        _ => Err(malformed()),
    }
}

/// The validator `item` declares as `field`, the JSON text its registration's `export` printed,
/// and where it types ids: carried as text, as a deployment carries it, so it nests as deep as
/// JSON admits rather than as a value does.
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
    /// The registry the pack's `describe` answer, a value's encoding, holds.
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
        // Principle 9: a pack whose build counted no context a replay predicts is not a build of
        // this core's, so it is refused rather than predicted as free.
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

    /// The validators `function` declares, compiled by the first call that reads them: the
    /// packer refused a pack whose validators a deployment would refuse, so an install compiles
    /// none of a function no call reaches.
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
        let sealed = match item.get("sealed") {
            Some(Value::Object(sealed)) => sealed
                .iter()
                .filter_map(|(arg, described)| {
                    let audience = described.get("audience")?.as_str()?.to_owned();
                    let placed = described
                        .get("table")
                        .and_then(Value::as_str)
                        .zip(described.get("field").and_then(Value::as_str))
                        .map(|(table, field)| (table.to_owned(), field.to_owned()));
                    Some(SealedArg {
                        name: arg.to_owned(),
                        audience,
                        placed,
                    })
                })
                .collect(),
            _ => Vec::new(),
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

    /// Whether `table` is the deployment's own, which no device function reads.
    pub(crate) fn hosts(&self, table: &str) -> bool {
        self.tables.contains(table)
    }

    /// The counted contexts a replay of a record whose own module counted `context` predicts, as
    /// the build counted them, none where it counted none: `context`; the index ranges the reused
    /// context of the component's `fields` module, whose lookups and collection passes a replay
    /// predicts, adds at each call (docs/spec/runtime/limits/transactions.yaml, Guarded); those
    /// the push endpoint's module adds to every replay's transaction as the push starts
    /// (docs/spec/runtime/limits/transactions.yaml, Replay); and those the component's `chunks`
    /// module and the push's settle module add at each call of a held field's check and trial.
    pub(crate) const fn replayed(&self, context: usize) -> [usize; 5] {
        let [fields, push, chunks, settle] = self.contexts;
        [context, fields, push, chunks, settle]
    }

    /// The kind of the deployment's function at `name`, which the device never runs.
    pub(crate) fn hosted(&self, name: &str) -> Option<Kind> {
        self.hosted.get(name).copied()
    }

    /// What a host routes a call by, and the arguments its trace shows only as `sealed`
    /// (docs/spec/fields/sealed.yaml, Recorded); a function's validators are the core's alone to
    /// check.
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

/// The scope the function registered as `name` runs in.
pub(crate) fn scope_of(name: &str) -> Scope {
    if name.starts_with(COMPONENT) {
        Scope::Embedded
    } else {
        Scope::Root
    }
}

/// The registered name of a component function a reference path names, when it names the embedded
/// component's: `_reference/childComponent/embedded/<module>/<function>`.
pub(crate) fn component(reference: &str) -> Option<String> {
    let path = reference.strip_prefix("_reference/childComponent/embedded/")?;
    let (module, function) = path.rsplit_once('/')?;
    Some(format!("{COMPONENT}{module}:{function}"))
}

/// The path Convex names a function by: a default export by its module alone.
pub(crate) fn canonical(name: &str) -> &str {
    name.trim_suffix(":default")
}
