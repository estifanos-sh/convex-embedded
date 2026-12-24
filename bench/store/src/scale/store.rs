//! The device store's fixtures the outbox, cipher and corrupt gates and the core's gates stand on: its table, schema and mutations' writes.

use storage::{
    ColumnDef, EmbeddedStore, IndexDef, RunRoom, RunStart, RunWrite, StorageError, StoreSchema,
    TableDef, TablePlacement, Value,
};
use value::Object;

mod cleaned;
mod corrupt;
mod cut;
mod damage;
mod idled;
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
pub use idled::run as idle;
pub use kept::{
    Carry, Emptied, Fault, KEPT_FILE, Laid, Unwritten, amid, changed, doubled, doubled_full,
    elsewhere, emptied, faulted, filed, forgotten, relocated, retyping, revived, rotted, unkept,
    unwritten,
};
use kept::{DRAFTS, keeper, keeping};
use notes::upload;
pub(crate) use notes::{NOTES, mutate, note, open_with, settle};
pub use notes::{Wrote, convex_id, filed_once, files, held, notes, relaid};
pub use removed::{Removed, removed};

const ITEMS: &str = "items";

const ROOM: RunRoom = RunRoom {
    read: usize::MAX,
    written: usize::MAX,
    audience: None,
};

/// A device table of rows each holding a `rank`, which `by_rank` orders.
fn items() -> StoreSchema {
    StoreSchema {
        hash: "0".repeat(64),
        tables: vec![std::sync::Arc::new(TableDef {
            name: ITEMS.to_owned(),
            placement: TablePlacement::Device,
            columns: vec![ColumnDef {
                name: "rank".to_owned(),
                field: Some("rank".to_owned()),
            }],
            merge_fields: Vec::new(),
            document: None,
            indexes: vec![IndexDef {
                name: "by_rank".to_owned(),
                fields: vec!["rank".to_owned()],
                columns: None,
            }],
            search_indexes: Vec::new(),
            vector_indexes: Vec::new(),
            staged_vectors: Vec::new(),
            scope: None,
        })],
    }
}

fn item(at: usize) -> String {
    crate::fixture::minted(ITEMS, at)
}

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

fn insert(store: &EmbeddedStore, at: usize) -> Result<(), StorageError> {
    let write = RunWrite::Insert {
        table: ITEMS.to_owned(),
        id: item(at),
        root: true,
    };
    stage(store, &write, "rank", at)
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
