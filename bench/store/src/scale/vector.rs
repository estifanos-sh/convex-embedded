//! docs/spec/search/cost.yaml, Search, Write, Scale

use std::path::Path;
use std::sync::atomic::Ordering;

use storage::{
    EmbeddedStore, RunEffects, RunFinish, RunRoom, RunStart, RunWrite, StorageError, StoreSchema,
    TableDef, TablePlacement, Value, VectorIndexDef, VectorSpec,
};
use value::Object;

use crate::fixture::fresh;

const ROWS: &str = "embeddings";
const INDEX: &str = "by_embedding";
const ROOM: RunRoom = RunRoom {
    read: usize::MAX,
    written: usize::MAX,
    audience: None,
};

fn schema(dimensions: usize) -> StoreSchema {
    StoreSchema {
        hash: "0".repeat(64),
        tables: vec![std::sync::Arc::new(TableDef {
            name: ROWS.to_owned(),
            placement: TablePlacement::Device,
            columns: Vec::new(),
            merge_fields: Vec::new(),
            document: None,
            indexes: Vec::new(),
            search_indexes: Vec::new(),
            vector_indexes: vec![VectorIndexDef {
                name: INDEX.to_owned(),
                field: "embedding".to_owned(),
                dimensions,
                filters: vec!["space".to_owned()],
            }],
            staged_vectors: Vec::new(),
            scope: None,
        })],
    }
}

fn open(dir: &Path, label: &str, dimensions: usize) -> Result<EmbeddedStore, StorageError> {
    let path = fresh(dir, label);
    let inputs = crate::fixture::inputs::Inputs::open(&path)?;
    let store = EmbeddedStore::open(
        &path,
        "selector",
        "identity",
        inputs.entropy,
        crate::KEY,
        inputs.now,
    )?;
    store.migration().prepare(&schema(dimensions))?;
    Ok(store)
}

fn embedding(at: usize, dimensions: usize) -> Vec<f64> {
    let mut state = (at as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    (0..dimensions)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            #[expect(clippy::cast_precision_loss, reason = "a draw below 2^16")]
            let unit = (state % 65_536) as f64 / 32_768.0 - 1.0;
            unit
        })
        .collect()
}

fn row(at: usize, dimensions: usize, space: &str) -> Vec<u8> {
    let mut row = Object::new();
    row.insert(
        "embedding",
        Value::Array(
            embedding(at, dimensions)
                .into_iter()
                .map(Value::Float64)
                .collect(),
        ),
    );
    row.insert("space", Value::String(space.to_owned()));
    Value::Object(row).encode()
}

fn fill(
    store: &EmbeddedStore,
    (from, to): (usize, usize),
    dimensions: usize,
    space: &dyn Fn(usize) -> &'static str,
) -> Result<(), StorageError> {
    let batch = 256;
    let mut at = from;
    while at < to {
        store.run().start(RunStart {
            device: true,
            args: None,
            call: None,
            push: None,
        })?;
        for at in at..(at + batch).min(to) {
            let write = RunWrite::Insert {
                table: ROWS.to_owned(),
                id: crate::fixture::minted(ROWS, at),
                root: true,
            };
            store
                .run()
                .write(&write, ROOM, &row(at, dimensions, space(at)))?;
        }
        store.run().finish(RunFinish::Returned {
            result: None,
            commit_ts: false,
            effects: RunEffects::default(),
            changes: false,
        })?;
        store.wal().fence_write()?;
        let due = store.maintenance().due();
        if due > 0 {
            store.maintenance().step(due)?;
        }
        at += batch;
    }
    Ok(())
}

fn work(store: &EmbeddedStore) -> u64 {
    let counters = store.maintenance().counters();
    counters.operations + counters.steps
}

fn rewrite(store: &EmbeddedStore, at: usize, dimensions: usize) -> Result<u64, StorageError> {
    let before = work(store);
    store.run().start(RunStart {
        device: true,
        args: None,
        call: None,
        push: None,
    })?;
    let write = RunWrite::Replace {
        table: ROWS.to_owned(),
        id: crate::fixture::minted(ROWS, at),
        root: true,
    };
    store
        .run()
        .write(&write, ROOM, &row(at + 1, dimensions, "a"))?;
    store.run().finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects::default(),
        changes: false,
    })?;
    Ok(work(store) - before)
}

fn search(
    store: &EmbeddedStore,
    dimensions: usize,
    space: Option<&str>,
) -> Result<Vec<storage::VectorHit>, StorageError> {
    queried(store, usize::MAX / 3, dimensions, space)
}

fn narrowed(at: usize, dimensions: usize) -> Vec<f32> {
    #[expect(clippy::cast_possible_truncation, reason = "Convex narrows to f32")]
    embedding(at, dimensions)
        .into_iter()
        .map(|element| element as f32)
        .collect()
}

fn queried(
    store: &EmbeddedStore,
    query: usize,
    dimensions: usize,
    space: Option<&str>,
) -> Result<Vec<storage::VectorHit>, StorageError> {
    let vector = narrowed(query, dimensions);
    store.doc().vector().search(&VectorSpec {
        table: ROWS.to_owned(),
        index: INDEX.to_owned(),
        vector,
        limit: 10,
        filter: space.map_or_default(|space| {
            vec![(
                "space".to_owned(),
                Some(Value::String(space.to_owned()).encode()),
            )]
        }),
    })
}

fn written(dir: &Path, n: usize) -> Result<u64, StorageError> {
    let store = open(dir, &format!("scale-vector-write-{n}"), 64)?;
    fill(&store, (0, n), 64, &|_| "a")?;
    rewrite(&store, n / 2, 64)
}

fn filtered(dir: &Path, n: usize) -> Result<(u64, u64), StorageError> {
    let store = open(dir, &format!("scale-vector-filter-{n}"), 64)?;
    fill(&store, (0, n + 64), 64, &|at| {
        if at % (n / 64 + 1) == 0 { "a" } else { "b" }
    })?;
    let admitted = (0..n + 64).filter(|at| at % (n / 64 + 1) == 0).count() as u64;
    let (read, scored) = (
        storage::VECTORED[0].load(Ordering::Relaxed),
        storage::VECTORED[1].load(Ordering::Relaxed),
    );
    search(&store, 64, Some("a"))?;
    Ok((
        (storage::VECTORED[0].load(Ordering::Relaxed) - read) * 1000 / admitted,
        storage::VECTORED[1].load(Ordering::Relaxed) - scored,
    ))
}

/// docs/spec/search/vector.yaml, Resident
fn emptied(dir: &Path, n: usize) -> Result<u64, StorageError> {
    let store = open(dir, &format!("scale-vector-emptied-{n}"), 64)?;
    fill(&store, (0, n), 64, &|_| "a")?;
    search(&store, 64, None)?;
    store.run().start(RunStart {
        device: true,
        args: None,
        call: None,
        push: None,
    })?;
    for at in 0..32 {
        let write = RunWrite::Delete {
            table: ROWS.to_owned(),
            id: crate::fixture::minted(ROWS, at),
            root: true,
        };
        store.run().write(&write, ROOM, &[])?;
    }
    store.run().finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects::default(),
        changes: false,
    })?;
    let before = work(&store);
    search(&store, 64, None)?;
    Ok(work(&store) - before)
}

/// docs/spec/search/cost.yaml, Write: what one commit inserting a batch of rows stages, a row.
fn staged(dir: &Path, dimensions: usize) -> Result<u64, StorageError> {
    let store = open(
        dir,
        &format!("scale-vector-staged-{dimensions}"),
        dimensions,
    )?;
    let before = storage::STAGED.load(Ordering::Relaxed);
    fill(&store, (0, 256), dimensions, &|_| "a")?;
    Ok((storage::STAGED.load(Ordering::Relaxed) - before) / 256)
}

/// docs/spec/search/vector.yaml, Bound: the dot products the processor's instructions took apart
/// from the scalar one, over `rounds` seeded rounds of every length to 300 and of 1536 and 4096,
/// queries in the codes' range and codes over every byte, both drawn or pinned to their extremes.
fn disagreed(rounds: u64) -> u64 {
    let mut state = 0x2545_F491_4F6C_DD1D_u64;
    let mut draw = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let mut wrong = 0;
    for round in 0..rounds {
        for len in (0..=300).chain([1536, 4096]) {
            let extreme = round % 4;
            let query: Vec<i8> = (0..len)
                .map(|_| match extreme {
                    0 => 127,
                    1 => -127,
                    #[expect(
                        clippy::cast_possible_truncation,
                        reason = "a draw in the codes' range"
                    )]
                    _ => ((draw() % 255) as i16 - 127) as i8,
                })
                .collect();
            let code: Vec<u8> = (0..len)
                .map(|_| match extreme {
                    0 => 0x80,
                    1 => 0x81,
                    #[expect(clippy::cast_possible_truncation, reason = "a draw of a byte")]
                    _ => draw() as u8,
                })
                .collect();
            let [wide, scalar] = storage::dotted(&query, &code);
            wrong += u64::from(wide != scalar);
        }
    }
    wrong
}

pub fn run(dir: &Path) -> Result<(), StorageError> {
    let n = 1_000;
    for dimensions in [64, 1536] {
        println!(
            "vector staged: a commit inserting 256 rows of {dimensions} dimensions under one \
             filter value stages {} B a row; a row's value is {} B and its codes {} B in 2 groups",
            staged(dir, dimensions)?,
            row(0, dimensions, "a").len(),
            2 * (dimensions + 28),
        );
    }
    let write = super::flat(
        "S18",
        "vector write",
        "engine work a rewrite",
        n as u64,
        written(dir, n)?,
        written(dir, 10 * n)?,
    );
    let (small, large) = (filtered(dir, n)?, filtered(dir, 10 * n)?);
    let read = super::flat(
        "S19",
        "vector filter",
        "codes read an admitted row, thousandths",
        n as u64,
        small.0,
        large.0,
    );
    let scored = super::flat(
        "S19",
        "vector filter",
        "rows scored a search",
        n as u64,
        small.1,
        large.1,
    );
    let emptied = super::flat(
        "S19",
        "vector filter",
        "engine work a search after a commit empties two chunks",
        n as u64,
        emptied(dir, n)?,
        emptied(dir, 10 * n)?,
    );
    let rounds = 8;
    let (small, large) = (disagreed(rounds), disagreed(10 * rounds));
    let kernel = small == 0 && large == 0;
    println!(
        "{}",
        bench_trace::gate(
            "S19",
            "vector kernel",
            "dot products apart from the scalar one",
            (rounds, 10 * rounds),
            (small, large),
            "= 0",
            kernel,
        )
    );
    if write && read && scored && emptied && kernel {
        Ok(())
    } else {
        Err(StorageError::Invariant(
            "a vector scale gate is not flat".to_owned(),
        ))
    }
}
