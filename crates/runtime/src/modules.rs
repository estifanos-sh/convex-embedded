use ::pack::{Digest, Lease, Name, Pack};
use value::Value;

use crate::ScriptError;
use crate::contract::CURRENT_RUNTIME_CONTRACT_ID;

/// docs/spec/runtime/engine.yaml, Sections
pub const APP: &str = "app";

/// docs/spec/runtime/engine.yaml, Sections
pub const SHIM: &str = "shim";

/// docs/spec/runtime/engine.yaml, Sections; docs/spec/runtime/pack/manifest.yaml, Engine
pub const ENGINE: Digest = Digest::spelled(CURRENT_RUNTIME_CONTRACT_ID.as_bytes().split_at(7).1);

const ENTRY: &str = "entry";

/// docs/spec/runtime/engine.yaml, Compiled; docs/spec/runtime/modules.yaml, Bodies
pub(crate) const ATOMS: &str = "atoms";

/// docs/spec/runtime/engine.yaml, Registered
const FUNCTIONS: &str = "functions";

/// docs/spec/runtime/engine.yaml, Sections
fn item(name: &str) -> Option<Name> {
    if name
        .strip_prefix(SHIM)
        .is_some_and(|rest| rest.starts_with('/'))
    {
        return Name::decode(name);
    }
    Name::decode(&format!("{APP}/{name}"))
}

/// docs/spec/runtime/engine.yaml, Sections
pub(crate) fn entry(pack: &mut dyn Pack) -> Result<String, ScriptError> {
    let not = || ScriptError::pack("bytes that are not a pack");
    let lease = pack
        .read(&item(ENTRY).ok_or_else(not)?)
        .map_err(|_| not())?;
    std::str::from_utf8(&lease)
        .map(str::to_owned)
        .map_err(|_| not())
}

/// docs/spec/runtime/engine.yaml, Registered
pub fn functions(pack: &mut dyn Pack) -> Result<Lease, ScriptError> {
    item(FUNCTIONS)
        .and_then(|name| pack.read(&name).ok())
        .ok_or_else(|| ScriptError::pack("a pack that records no functions"))
}

/// docs/spec/runtime/engine.yaml, Registered
pub fn validator(function: &str, export: &str, text: &str) -> Result<Value, ScriptError> {
    Value::parse(text).map_err(|error| {
        ScriptError::load(format!(
            "Invalid JSON returned from {function}.{export}(): {error}"
        ))
    })
}

/// docs/spec/runtime/modules.yaml, Bodies
pub(crate) fn atoms(pack: &mut dyn Pack) -> Option<Lease> {
    pack.read(&item(ATOMS)?).ok()
}

/// docs/spec/runtime/modules.yaml, Lazy
pub(crate) fn module(pack: &mut dyn Pack, name: &str) -> Option<Lease> {
    pack.read(&item(name)?).ok()
}

/// docs/spec/runtime/engine.yaml, Sections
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
