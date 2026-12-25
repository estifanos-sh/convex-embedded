//! The device store's fixtures the outbox, cipher and corrupt gates and the core's gates stand on: its table, schema and mutations' writes.

use storage::{EmbeddedStore, RunRoom, RunStart, RunWrite, StorageError, Value};
use value::Object;

mod cleaned;
mod corrupt;
mod cut;
mod damage;
mod kept;
pub(crate) mod notes;
mod removed;
#[cfg(feature = "device")]
pub use bench_trace::fixture::numbered_id;
pub use cleaned::cleaned;
pub use corrupt::{Flaw, Recovery, close_held, corrupt, undecodable};
pub use cut::{
    Crashed, First, Upgrade, cut_held, cut_sent, downgraded, edged, foreign, partly, resumed,
};
pub use damage::{
    Ended, Unpaid, carry_failing, cleared, cut, expired, expired_rot, image, overtaken, parked,
    put, reforwarded, regated, replicas, retimed, rotated, runtimes, scheduled, sealed, stranded,
    uncarried, unheaded, unpaid, wiped,
};
use damage::{applied, io, local, newer, reopen, requeued, unanswered};
pub use kept::{
    Carry, Emptied, Fault, KEPT_FILE, Laid, Unwritten, amid, changed, doubled, doubled_full,
    elsewhere, emptied, faulted, filed, forgotten, relocated, retyping, revived, rotted, unkept,
    unwritten,
};
use kept::{DRAFTS, keeper, keeping};
use notes::upload;
pub(crate) use notes::{NOTES, mutate, note, open_with, settle};
pub use notes::{Wrote, convex_id, filed_once, files, held, notes, relaid};
pub use removed::removed;

const ROOM: RunRoom = RunRoom {
    read: usize::MAX,
    written: usize::MAX,
    audience: None,
};

fn number(at: usize) -> Value {
    Value::Float64(f64::from(u32::try_from(at).unwrap_or(u32::MAX)))
}

fn stage(
    store: &EmbeddedStore,
    write: &RunWrite,
    field: &str,
    at: usize,
) -> Result<(), StorageError> {
    let mut row = Object::new();
    row.insert(field, number(at));
    store
        .run()
        .write(write, ROOM, &Value::Object(row).encode())?;
    Ok(())
}

fn start(store: &EmbeddedStore) -> Result<(), StorageError> {
    store.run().start(RunStart {
        device: true,
        args: None,
        call: None,
        push: None,
    })?;
    Ok(())
}
