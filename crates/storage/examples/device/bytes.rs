//! `bytes`: where a synced row's bytes go. A store holding 1,000 synced rows in pages of 100 (their
//! members, projections and the query's retained result), closed so its log is folded, reported
//! as its files' bytes against the rows' own Convex size, and its entries tallied by keyspace and
//! table, keys against values. `tally <store>` tallies a store another program left the same
//! way.

use std::path::Path;

use storage::{DocumentSize, StorageError, Value};

use super::cut::Cut;
use super::fresh;
use super::migrate::{note, open, schema, synced, NUMBER};
use super::ties::hosted;

const ROWS: usize = 1_000;

pub(crate) fn run(dir: &Path) -> Result<(), StorageError> {
    let cut = Cut::default();
    let path = fresh(dir, "bytes");
    let store = open(&path, &cut)?;
    store.setup(&schema(false))?;
    synced(&store, ROWS)?;
    store.close()?;
    let store = open(&path, &cut)?;
    store.setup(&schema(false))?;
    let tally = store.maintenance().tally()?;
    store.close()?;
    print(&tally, ROWS);
    let convex: usize = (0..ROWS)
        .map(|at| {
            let id = hosted(NUMBER, super::migrate::internal(at));
            match note(&id, at) {
                Value::Object(mut fields) => {
                    fields.remove("_id");
                    fields.remove("_creationTime");
                    DocumentSize::fields(&fields, id.len())
                }
                _ => 0,
            }
        })
        .sum();
    println!(
        "bytes: {ROWS} synced rows hold {} bytes of files, {} a row; their Convex size is {convex} ({} a row)",
        cut.bytes(),
        cut.bytes() / ROWS,
        convex / ROWS
    );
    Ok(())
}

/// The tally, each keyspace's bytes and their share of each of `rows` rows.
fn print(tally: &[(String, u64, u64, u64)], rows: usize) {
    println!(
        "{:<28} {:>8} {:>10} {:>10} {:>10}",
        "keyspace", "entries", "keys", "values", "a row"
    );
    let (mut keys, mut values) = (0, 0);
    for (label, entries, key, value) in tally {
        keys += key;
        values += value;
        println!(
            "{label:<28} {entries:>8} {key:>10} {value:>10} {:>10}",
            (key + value) / rows as u64
        );
    }
    println!(
        "{:<28} {:>8} {keys:>10} {values:>10} {:>10}",
        "all",
        "",
        (keys + values) / rows as u64
    );
}

/// The tally of the store at `path`, as `rows` rows' share.
pub(crate) fn tally(path: &str, rows: usize) -> Result<(), StorageError> {
    let inputs = crate::inputs::Inputs::open()?;
    let store =
        storage::EmbeddedStore::open(path, "selector", "identity", inputs.entropy, inputs.now)?;
    let tally = store.maintenance().tally()?;
    store.close()?;
    print(&tally, rows);
    Ok(())
}
