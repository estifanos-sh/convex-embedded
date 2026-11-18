//! build5.md §9.3: a collaborative field's write from a local run. The handler runs on the
//! argument its client sent against the base it was handed at `version`; when landings other
//! than the client's own passed since (the window), its writes are dropped and it runs again on
//! the argument rebased onto the head, so what it writes is decided on what the field holds.
//! Nothing in the product reaches it yet: the cutover runs mutations through it.

use storage::StorageError;
use storage::held::{Field, Mutation};
use value::Value;

/// What a local run wrote.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ran {
    /// The record of the field's edit, none when the handler wrote the base.
    pub record: Option<i64>,
    /// The handler's runs: 1, or 2 when the window was not empty.
    pub runs: u32,
}

/// Runs `handler` on `argument`, the value `client` sent against its base at `version`, and
/// writes what it returns as `mutation`'s record.
pub fn run<E: From<StorageError>>(
    field: &mut Field,
    argument: &Value,
    version: u64,
    client: u32,
    mutation: &Mutation,
    handler: &mut dyn FnMut(&Value) -> Result<Value, E>,
) -> Result<Ran, E> {
    let written = handler(argument)?;
    if field.window(version, client) == 0 {
        let record = field.write(&written, version, client, mutation.clone())?;
        return Ok(Ran { record, runs: 1 });
    }
    let rebased = field.rebase(argument, version, client)?;
    let written = handler(&rebased)?;
    let sequence = field.sequence();
    let record = field.write(&written, sequence, client, mutation.clone())?;
    Ok(Ran { record, runs: 2 })
}
