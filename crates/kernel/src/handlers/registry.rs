//! The application's functions as its pack registers them (`__script.describe`): each one's kind,
//! visibility, placement and compiled validators, looked up by the path Convex names it by.

use runtime::Kind;
use rustc_hash::FxHashMap;
use storage::StorageError;
use value::{Validator, Value};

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

pub(crate) struct Function {
    pub(crate) kind: Kind,
    pub(crate) internal: bool,
    pub(crate) placement: Placement,
    /// The declared arguments' validator, and the JSON it compiles from.
    pub(crate) args: Option<(Validator, Value)>,
    pub(crate) returns: Option<(Validator, Value)>,
    /// Where the declared arguments carry ids.
    pub(crate) walk: Option<storage::walk::Walk>,
    /// Where the declared return value carries ids.
    pub(crate) returns_walk: Option<storage::walk::Walk>,
}

pub(crate) struct Registry {
    functions: FxHashMap<String, Function>,
    /// The function descriptions as the pack answered them, which hosts read.
    described: Value,
}

#[cold]
#[inline(never)]
fn malformed() -> StorageError {
    StorageError::Invariant(
        "the pack described its functions in a shape the core does not read".to_owned(),
    )
}

fn validator(declared: Option<&Value>) -> Option<(Validator, Value)> {
    match declared {
        Some(json @ Value::Object(_)) => Some((Validator::compile(json, &[]), json.clone())),
        _ => None,
    }
}

impl Registry {
    /// The registry the pack's `describe` answer, a value's encoding, holds.
    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let described = Value::decode(bytes).map_err(|_| malformed())?;
        let Value::Array(items) = &described else {
            return Err(malformed());
        };
        let mut functions = FxHashMap::default();
        for item in items {
            let name = item
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(malformed)?;
            let kind = match item.get("kind").and_then(Value::as_str) {
                Some("query") => Kind::Query,
                Some("mutation") => Kind::Mutation,
                Some("action") => Kind::Action,
                _ => return Err(malformed()),
            };
            let placement = match item.get("placement").and_then(Value::as_str) {
                Some("local") => Placement::Local,
                _ => Placement::Replicated,
            };
            functions.insert(
                name.to_owned(),
                Function {
                    kind,
                    internal: item.get("internal").and_then(Value::as_bool) == Some(true),
                    placement,
                    walk: item.get("args").and_then(storage::walk::Walk::compile),
                    returns_walk: item.get("returns").and_then(storage::walk::Walk::compile),
                    args: validator(item.get("args")),
                    returns: validator(item.get("returns")),
                },
            );
        }
        Ok(Self {
            functions,
            described,
        })
    }

    pub(crate) fn get(&self, name: &str) -> Option<&Function> {
        self.functions.get(name)
    }

    pub(crate) const fn described(&self) -> &Value {
        &self.described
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
    name.strip_suffix(":default").unwrap_or(name)
}
