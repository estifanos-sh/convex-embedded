use ::pack::{Lease, Name, Pack};

use crate::contract::CURRENT_SCRIPT_CONTRACT_ID;
use crate::ScriptError;

/// The pack section an application's modules are: `app/<module name>` is a module's bytecode,
/// beside `app/contract` and `app/entry`.
pub const APP: &str = "app";

const CONTRACT: &str = "contract";
const ENTRY: &str = "entry";

fn item(name: &str) -> Option<Name> {
    Name::decode(&format!("{APP}/{name}"))
}

fn text(pack: &mut dyn Pack, name: &str) -> Result<String, ScriptError> {
    let not = || ScriptError::pack("bytes that are not a pack");
    let lease = pack.read(&item(name).ok_or_else(not)?).map_err(|_| not())?;
    std::str::from_utf8(&lease)
        .map(str::to_owned)
        .map_err(|_| not())
}

/// The name of the entry module of the application `pack` holds.
///
/// QuickJS reads bytecode unchecked, so a pack compiled under any other `script` contract (another
/// QuickJS-ng, another port surface) is refused before any of it is read.
pub(crate) fn entry(pack: &mut dyn Pack) -> Result<String, ScriptError> {
    if text(pack, CONTRACT)? != CURRENT_SCRIPT_CONTRACT_ID {
        return Err(ScriptError::pack(
            "a pack compiled under another script contract",
        ));
    }
    text(pack, ENTRY)
}

/// The bytecode of the module named `name`, read when something first imports it.
pub(crate) fn module(pack: &mut dyn Pack, name: &str) -> Option<Lease> {
    pack.read(&item(name)?).ok()
}

/// The pack of `modules`, each a name and its bytecode, entered at `entry`.
#[cfg(feature = "compile")]
pub(crate) fn encode(
    entry: &str,
    mut modules: Vec<(String, Vec<u8>)>,
) -> Result<Vec<u8>, ScriptError> {
    modules.push((CONTRACT.to_owned(), CURRENT_SCRIPT_CONTRACT_ID.into()));
    modules.push((ENTRY.to_owned(), entry.into()));
    ::pack::encode(APP, modules).map_err(|error| ScriptError::load(error.to_string()))
}
