use ::pack::{Digest, Lease, Name, Pack};
use value::Value;

use crate::contract::CURRENT_RUNTIME_CONTRACT_ID;
use crate::ScriptError;

/// The pack section an application's modules are: `app/<module name>` is a module's bytecode,
/// beside `app/entry`, the entry module's name, and `app/functions`, what the pack registers.
pub const APP: &str = "app";

/// The pack section the shim's modules are, compiled without their source: the module
/// `shim/<item>` is the entry `shim/<item>`, as V8 answers `[native code]` for its own globals.
pub const SHIM: &str = "shim";

/// The engine a manifest names: this crate's `runtime` contract, which the bytecode's format and
/// the port's surface derive (`tools/contract/surfaces.ts`). QuickJS reads bytecode unchecked, so
/// a pack of any other engine is refused before any of it is read.
pub const ENGINE: Digest = Digest::spelled(CURRENT_RUNTIME_CONTRACT_ID.as_bytes().split_at(7).1);

const ENTRY: &str = "entry";

/// The item of the [`APP`] section the pack compiler records the registered functions as: the
/// value encoding of what `__script.describe` answers once the modules have evaluated.
const FUNCTIONS: &str = "functions";

/// The pack entry the module `name` is: a shim module is its own entry, any other the
/// application's.
fn item(name: &str) -> Option<Name> {
    if name
        .strip_prefix(SHIM)
        .is_some_and(|rest| rest.starts_with('/'))
    {
        return Name::decode(name);
    }
    Name::decode(&format!("{APP}/{name}"))
}

/// The name of the entry module of the application `pack` holds.
pub(crate) fn entry(pack: &mut dyn Pack) -> Result<String, ScriptError> {
    let not = || ScriptError::pack("bytes that are not a pack");
    let lease = pack
        .read(&item(ENTRY).ok_or_else(not)?)
        .map_err(|_| not())?;
    std::str::from_utf8(&lease)
        .map(str::to_owned)
        .map_err(|_| not())
}

/// The registered functions the application `pack` holds, as the pack compiler recorded them:
/// each one's path, kind, visibility, placement and validators, as a value's encoding.
///
/// # Errors
/// [`ScriptError`] for a pack that records none.
pub fn functions(pack: &mut dyn Pack) -> Result<Lease, ScriptError> {
    item(FUNCTIONS)
        .and_then(|name| pack.read(&name).ok())
        .ok_or_else(|| ScriptError::pack("a pack that records no functions"))
}

/// The validator `text` spells, the JSON a registration's `export` (`exportArgs` or
/// `exportReturns`) printed for `function`: read as a deployment reads it, by `serde_json` at its
/// default nesting bound and no other, so a validator Convex deploys is one a pack holds however
/// deep its value would nest, and one it refuses is refused in its words
/// (`convex-backend` `crates/isolate/src/environment/analyze.rs`, `parse_args_validator`).
///
/// # Errors
/// [`ScriptError`] for text that is not JSON, or nests past that bound.
pub fn validator(function: &str, export: &str, text: &str) -> Result<Value, ScriptError> {
    serde_json::from_str(text).map(plain).map_err(|error| {
        ScriptError::load(format!(
            "Invalid JSON returned from {function}.{export}(): {error}"
        ))
    })
}

fn plain(json: serde_json::Value) -> Value {
    match json {
        serde_json::Value::Null => Value::Null,
        serde_json::Value::Bool(value) => Value::Boolean(value),
        serde_json::Value::Number(number) => Value::Float64(number.as_f64().unwrap_or(f64::NAN)),
        serde_json::Value::String(text) => Value::String(text),
        serde_json::Value::Array(items) => Value::Array(items.into_iter().map(plain).collect()),
        serde_json::Value::Object(fields) => Value::Object(
            fields
                .into_iter()
                .map(|(name, field)| (name, plain(field)))
                .collect(),
        ),
    }
}

/// The bytecode of the module named `name`, read when something first imports it.
pub(crate) fn module(pack: &mut dyn Pack, name: &str) -> Option<Lease> {
    pack.read(&item(name)?).ok()
}

/// The sections of `modules`, each a name and its bytecode, entered at `entry`, with the
/// application's further `items` (its encoded schema): the `app` section, then the `shim`
/// section of every module under `shim/`.
#[cfg(feature = "compile")]
pub(crate) fn encode(
    entry: &str,
    modules: Vec<(String, Vec<u8>)>,
    items: Vec<(String, Vec<u8>)>,
    functions: Option<Vec<u8>>,
) -> Result<[(&'static str, Vec<u8>); 2], ScriptError> {
    let mut app = items;
    if let Some(functions) = functions {
        app.push((FUNCTIONS.to_owned(), functions));
    }
    let mut shim = Vec::new();
    for (name, code) in modules {
        match name
            .strip_prefix(SHIM)
            .and_then(|rest| rest.strip_prefix('/'))
        {
            Some(rest) => shim.push((rest.to_owned(), code)),
            None => app.push((name, code)),
        }
    }
    app.push((ENTRY.to_owned(), entry.into()));
    let encode = |section, items| {
        ::pack::encode(section, items).map_err(|error| ScriptError::load(error.to_string()))
    };
    Ok([(APP, encode(APP, app)?), (SHIM, encode(SHIM, shim)?)])
}
