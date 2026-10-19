use ::pack::{Digest, Lease, Name, Pack};

use crate::contract::CURRENT_SCRIPT_CONTRACT_ID;
use crate::ScriptError;

/// The pack section an application's modules are: `app/<module name>` is a module's bytecode,
/// beside `app/entry`, the entry module's name.
pub const APP: &str = "app";

/// The pack section the shim's modules are, compiled without their source: the module
/// `shim/<item>` is the entry `shim/<item>`, as V8 answers `[native code]` for its own globals.
pub const SHIM: &str = "shim";

/// The engine a manifest names: this crate's `script` contract, which the bytecode's format and
/// the port's surface derive (`scripts/contract/surfaces.ts`). QuickJS reads bytecode unchecked, so
/// a pack of any other engine is refused before any of it is read.
pub const ENGINE: Digest = Digest::spelled(CURRENT_SCRIPT_CONTRACT_ID.as_bytes().split_at(7).1);

const ENTRY: &str = "entry";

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
) -> Result<[(&'static str, Vec<u8>); 2], ScriptError> {
    let mut app = items;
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
