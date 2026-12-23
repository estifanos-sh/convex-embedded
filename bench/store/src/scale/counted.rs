//! `scale counted`: the longest text a device's insert and its patch write into a row beside the
//! row's audience, by the bytes the audience's pair takes from it (docs/spec/fields/lineage.yaml,
//! Counted). The deployment stores that pair once, 51 bytes in a table numbered past 127 (`pairs`
//! 9, `vaults` 7, its number 2, its count 1, the pair 32), whether the audience's lineage is an id
//! a device minted or, for a row the deployment inserted, its own hosted id. The device counts the
//! 51 before any vault has landed where the id holds the number, and 49 for a vault a device made,
//! whose table's number it has not learnt: one byte less for the number, and one for the id itself,
//! which it measures at the shortest a hosted id takes (docs/spec/runtime/limits/documents.yaml,
//! Learned).

use std::path::Path;
use std::process::ExitCode;

use storage::{
    AuthoritativeRow, EmbeddedStore, Membership, RemotePageWrite, RunFinish, RunRoom, RunStart,
    RunWrite, StorageError, StoreSchema, TableDef, TablePlacement,
};
use value::{Limits, Object, Value};

use super::store::notes::{convex_id, open_with};
use crate::fixture::minted;

const VAULTS: &str = "vaults";
const MEMOS: &str = "memos";
const PAIR: usize = 51;
const UNLEARNT: usize = PAIR - 2;

/// The bytes the audience takes from the longest text, by insert and by patch, of a vault a device
/// made and of one the deployment made.
type Taken = [[usize; 2]; 2];

fn table(name: &str, document: Option<&str>) -> std::sync::Arc<TableDef> {
    std::sync::Arc::new(TableDef {
        name: name.to_owned(),
        placement: TablePlacement::Replicated,
        columns: Vec::new(),
        merge_fields: Vec::new(),
        document: document.map(str::to_owned),
        indexes: Vec::new(),
        search_indexes: Vec::new(),
        vector_indexes: Vec::new(),
        staged_vectors: Vec::new(),
        scope: None,
    })
}

fn schema() -> StoreSchema {
    StoreSchema {
        hash: "0".repeat(64),
        tables: vec![
            table(
                MEMOS,
                Some(
                    r#"{"type":"object","value":{"text":{"fieldType":{"type":"string"},"optional":false},"vault":{"fieldType":{"type":"id","tableName":"vaults"},"optional":true}}}"#,
                ),
            ),
            table(VAULTS, None),
        ],
    }
}

/// A vault the deployment inserted, landed, which teaches the store the number of its table.
fn landed(store: &EmbeddedStore) -> Result<(), StorageError> {
    let mut row = Object::new();
    row.insert("_creationTime", Value::Float64(1.0));
    store.remote().page().write(RemotePageWrite {
        subscription: "page:counted".to_owned(),
        members: Membership::whole(Some((VAULTS, &*convex_id(0), "h1"))),
        projections: vec![AuthoritativeRow {
            pairs: storage::Packed::default(),
            table: VAULTS.to_owned(),
            local_document_id: None,
            server_document_id: convex_id(0),
            plain_hash: "h1".to_owned(),
            row: Some(value::Shared::from(&Value::Object(row))),
            logical_clock: Some(1),
            received_time: 1,
        }],
        holdings: Vec::new(),
        files: Vec::new(),
        received_time: 1,
        results: Vec::new(),
        kept: false,
        stands: false,
        observed: None,
        read_at: None,
        tails: Vec::new(),
        landed: Vec::new(),
        carried: Vec::new(),
    })?;
    Ok(())
}

/// Whether the store writes the memo `at` beside a text of `length`: inserted whole, or patched
/// into a memo inserted empty.
fn writes(
    store: &EmbeddedStore,
    (at, patched): (usize, bool),
    (vault, audience): (&str, Option<&str>),
    length: usize,
) -> Result<bool, StorageError> {
    let (table, id, root) = (MEMOS.to_owned(), minted(MEMOS, at), true);
    let limits = RunRoom {
        read: usize::MAX,
        written: usize::MAX,
        audience,
    };
    let mut fields = Object::new();
    let insert = RunWrite::Insert {
        table: table.clone(),
        id: id.clone(),
        root,
    };
    let write = if patched {
        fields.insert("text", Value::String(String::new()));
        let empty = Value::Object(fields.clone()).encode();
        store.run().write(&insert, limits, &empty)?;
        RunWrite::Patch {
            table,
            id,
            unset: Vec::new(),
            root,
        }
    } else {
        insert
    };
    fields.insert("text", Value::String("p".repeat(length)));
    fields.insert("vault", Value::String(vault.to_owned()));
    match store
        .run()
        .write(&write, limits, &Value::Object(fields).encode())
    {
        Ok(_) => Ok(true),
        Err(refused) if refused.to_string().contains("too large") => Ok(false),
        Err(other) => Err(other),
    }
}

/// The longest text written beside `vault`, `next` numbering each memo.
fn longest(
    store: &EmbeddedStore,
    next: &mut usize,
    patched: bool,
    vault: (&str, Option<&str>),
) -> Result<usize, StorageError> {
    let (mut low, mut high) = (Limits::DOCUMENT_BYTES - 1_024, Limits::DOCUMENT_BYTES);
    while high - low > 1 {
        let mid = low + (high - low) / 2;
        *next += 1;
        if writes(store, (*next, patched), vault, mid)? {
            low = mid;
        } else {
            high = mid;
        }
    }
    Ok(low)
}

fn taken(store: &EmbeddedStore, next: &mut usize) -> Result<Taken, StorageError> {
    store.run().start(RunStart {
        device: true,
        args: None,
        call: None,
        push: None,
    })?;
    let (own, made) = (convex_id(0), minted(VAULTS, 1));
    let mut taken = [[0; 2]; 2];
    for (patched, taken) in [false, true].into_iter().zip(&mut taken) {
        let plain = longest(store, next, patched, (&own, None))?;
        for (vault, taken) in [&made, &own].into_iter().zip(taken) {
            *taken = plain - longest(store, next, patched, (vault, Some("vault")))?;
        }
    }
    store.run().finish(RunFinish::Threw)?;
    Ok(taken)
}

/// What the audience takes before the store has landed a vault, and once it has.
fn measured(dir: &Path) -> Result<[Taken; 2], StorageError> {
    let store = open_with(dir, "scale-counted", &schema())?;
    let mut next = 0;
    let unlearnt = taken(&store, &mut next)?;
    landed(&store)?;
    Ok([unlearnt, taken(&store, &mut next)?])
}

pub fn run(dir: &Path) -> ExitCode {
    let [unlearnt, learnt] = match measured(dir) {
        Ok(measured) => measured,
        Err(error) => {
            eprintln!("counted: {error}");
            return ExitCode::FAILURE;
        }
    };
    let mut pass = true;
    for (when, taken, made) in [
        ("before any vault landed", unlearnt, UNLEARNT),
        ("once a vault landed", learnt, PAIR),
    ] {
        for (write, [device, own]) in ["an insert", "a patch"].into_iter().zip(taken) {
            for (vault, taken, bound) in [
                ("a vault a device made", device, made),
                ("a vault that is its own lineage", own, PAIR),
            ] {
                let held = taken == bound;
                pass &= held;
                println!(
                    "{}",
                    super::gate(
                        "",
                        &format!(
                            "bytes the document limit counts for the audience of {write} into {vault}, {when}"
                        ),
                        "bytes",
                        (1, 1),
                        (taken, taken),
                        &format!("= {bound}"),
                        held
                    )
                );
            }
        }
    }
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
