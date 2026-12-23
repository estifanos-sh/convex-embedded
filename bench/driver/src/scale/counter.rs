//! `counter [dir]`: a partition whose replica stands `n` and `10n` records short of 2^53 − 1
//! (docs/spec/runtime/limits/fields.yaml, Counter), the records' counter in one store and the
//! clock they mint from in another: every record short of the bound lands, the next is refused
//! `limitExceeded`, and the refused one writes nothing: no record queued, no counter or clock moved.
//! Each record edits the list of a row the device inserted first, whose insert lays its fields on
//! their seed and mints nothing (docs/spec/fields/log.yaml, Born).

use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;

use sequence::SAFE;
use storage::{
    EmbeddedStore, MergeFieldDef, MergeFieldKind, Refusal, RunEffects, RunFinish, RunPush, RunRoom,
    RunStart, RunWrite, StorageError, StoreSchema, TableDef, TablePlacement,
};
use value::{Object, Value};

use super::driver::{prepare, store};

const TABLE: &str = "notes";
const FIELD: &str = "items";

/// A list whose items hold a nested list, which the field log keeps: a list of plain values, or of
/// maps of texts and entries, is held, and a held record mints no clock.
fn list() -> Value {
    let kind = |kind: &str| Object::from([("kind".to_owned(), Value::String(kind.to_owned()))]);
    let mut item = kind("map");
    item.insert(
        "keys",
        Value::Object(Object::from([(
            "title".to_owned(),
            Value::Object(kind("list")),
        )])),
    );
    let mut shape = kind("list");
    shape.insert("item", Value::Object(item));
    Value::Object(shape)
}

/// The harness's one table with a list field, whose first write mints its items' ids.
pub(super) fn schema() -> StoreSchema {
    StoreSchema {
        hash: "0".repeat(64),
        tables: vec![Arc::new(TableDef {
            name: TABLE.to_owned(),
            placement: TablePlacement::Replicated,
            columns: Vec::new(),
            merge_fields: vec![MergeFieldDef {
                field: FIELD.to_owned(),
                kind: MergeFieldKind::List,
                optional: false,
                validator: None,
                shape: Some(value::Encoded::from(&list())),
                member: None,
            }],
            document: None,
            indexes: Vec::new(),
            search_indexes: Vec::new(),
            vector_indexes: Vec::new(),
            staged_vectors: Vec::new(),
            scope: None,
        })],
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "a `map_err` hands each error over by value"
)]
fn failed(error: impl ToString) -> String {
    error.to_string()
}

/// One pushed record: the first inserts the row with a one-item list, each later one patches the
/// item's title to another one-char list, which mints the same clocks every time.
fn record(store: &EmbeddedStore, at: usize) -> Result<(), StorageError> {
    store.run().start(RunStart {
        device: false,
        args: Some(Value::Object(Object::new())),
        call: None,
        push: Some(RunPush {
            mutation_id: format!("m{at}"),
            function: "notes:add".to_owned(),
            id_paths: Vec::new(),
            schema_hash: "0".repeat(64),
            module_graph_hash: "0".repeat(64),
            handed: storage::Handed::Unnamed,
            declared: Vec::new(),
            parked: false,
        }),
    })?;
    let mut row = Object::new();
    let mut item = Object::new();
    let title = if at % 2 == 0 { "x" } else { "y" };
    item.insert("title", Value::Array(vec![Value::String(title.to_owned())]));
    row.insert(FIELD, Value::Array(vec![Value::Object(item)]));
    let (table, id) = (TABLE.to_owned(), crate::fixture::minted(TABLE, 0));
    let write = if at == 0 {
        RunWrite::Insert {
            table,
            id,
            root: true,
        }
    } else {
        RunWrite::Patch {
            table,
            id,
            unset: Vec::new(),
            root: true,
        }
    };
    store.run().write(
        &write,
        RunRoom {
            read: usize::MAX,
            written: usize::MAX,
            audience: None,
        },
        &Value::Object(row).encode(),
    )?;
    store.run().finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects::default(),
        changes: false,
    })?;
    Ok(())
}

/// What records a replica `margin` records short of the bound came to.
struct Probed {
    landed: u64,
    refused: bool,
    /// What the refused record wrote: the records queued past those that landed, and whether the
    /// counter or the clock moved.
    written: u64,
}

/// The counter and clock a probe seeds its replica at, from where its first record left them and
/// the clocks that record minted.
type Seed = dyn Fn((u64, u64), u64) -> (u64, u64);

/// Records until one is refused, on a store whose replica is seeded by `seed`.
fn probe(dir: &Path, name: &str, margin: u64, seed: &Seed) -> Result<Probed, String> {
    let (store, _) = store(dir, name)?;
    prepare(&store, &schema()).map_err(failed)?;
    record(&store, 0).map_err(failed)?;
    let (_, before) = store.fields().counters().map_err(failed)?;
    record(&store, 1).map_err(failed)?;
    let stood = store.fields().counters().map_err(failed)?;
    let minted = stood.1 - before;
    if minted == 0 {
        return Err("the probe's record minted no clock".to_owned());
    }
    let (next, clock) = seed(stood, minted);
    store.fields().seed(next, clock).map_err(failed)?;
    let queued = || -> Result<u64, String> {
        let pending = store.remote().pending().read().map_err(failed)?;
        Ok(u64::try_from(pending.mutations).unwrap_or(u64::MAX))
    };
    let start = queued()?;
    let mut landed = 0;
    for at in 2..=margin + 2 {
        let stood = store.fields().counters().map_err(failed)?;
        match record(&store, usize::try_from(at).unwrap_or(usize::MAX)) {
            Ok(()) => landed += 1,
            Err(StorageError::Inadmissible(Refusal::LimitExceeded, _)) => {
                let moved = store.fields().counters().map_err(failed)? != stood;
                return Ok(Probed {
                    landed,
                    refused: true,
                    written: queued()? - start - landed + u64::from(moved),
                });
            }
            Err(error) => return Err(format!("{name}, record {at}: {error}")),
        }
    }
    Ok(Probed {
        landed,
        refused: false,
        written: 0,
    })
}

fn gates(dir: &Path, n: u64) -> Result<bool, String> {
    let mut pass = true;
    let counter = |margin: u64| move |(_, clock): (u64, u64), _: u64| (SAFE - margin, clock);
    let clock =
        |margin: u64| move |(next, _): (u64, u64), minted: u64| (next, SAFE + 1 - margin * minted);
    for (venue, small, large) in [
        (
            "the counter",
            probe(dir, "counter-n", n, &counter(n))?,
            probe(dir, "counter-10n", 10 * n, &counter(10 * n))?,
        ),
        (
            "the clock",
            probe(dir, "clock-n", n, &clock(n))?,
            probe(dir, "clock-10n", 10 * n, &clock(10 * n))?,
        ),
    ] {
        let landed = (small.landed, large.landed) == (n, 10 * n);
        println!(
            "{}",
            super::gate(
                "Counter",
                &format!("records landed short of 2^53 - 1, {venue}"),
                "records",
                (n, 10 * n),
                (small.landed, large.landed),
                &format!("= {} and {}", n, 10 * n),
                landed,
            )
        );
        pass &= landed;
        pass &= super::none(
            "Counter",
            &format!("records past 2^53 - 1 not refused limitExceeded, {venue}"),
            "records",
            n,
            u64::from(!small.refused),
            u64::from(!large.refused),
        );
        pass &= super::none(
            "Counter",
            &format!("writes of the refused record, {venue}"),
            "writes",
            n,
            small.written,
            large.written,
        );
    }
    Ok(pass)
}

pub fn run(args: &[String]) -> ExitCode {
    let dir = args.first().map_or_else(
        || std::env::temp_dir().join("counter-harness"),
        std::path::PathBuf::from,
    );
    let gated = gates(&dir, 1);
    std::fs::remove_dir_all(&dir).ok();
    match gated {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
