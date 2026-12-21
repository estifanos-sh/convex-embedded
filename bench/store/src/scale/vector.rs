//! docs/spec/search/cost.yaml, Search, Write, Scale

use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::Instant;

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
};

fn schema(dimensions: usize) -> StoreSchema {
    indexed(dimensions, true)
}

fn indexed(dimensions: usize, index: bool) -> StoreSchema {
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
            vector_indexes: if index {
                vec![VectorIndexDef {
                    name: INDEX.to_owned(),
                    field: "embedding".to_owned(),
                    dimensions,
                    filters: vec!["space".to_owned()],
                }]
            } else {
                Vec::new()
            },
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

/// The rows' documents alone, the same fill without the vector index, which the index's build
/// time is measured against.
fn unindexed(dir: &Path, rows: usize, dimensions: usize) -> Result<(f64, u64), StorageError> {
    let label = format!("scale-vector-unindexed-{rows}-{dimensions}");
    let path = fresh(dir, &label);
    let inputs = crate::fixture::inputs::Inputs::open(&path)?;
    let store = EmbeddedStore::open(
        &path,
        "selector",
        "identity",
        inputs.entropy,
        crate::KEY,
        inputs.now,
    )?;
    store.migration().prepare(&indexed(dimensions, false))?;
    let began = Instant::now();
    fill(&store, (0, rows), dimensions, &|_| "a")?;
    let filled = began.elapsed().as_secs_f64();
    drop(store);
    let disk = stored(&dir.join(&label));
    std::fs::remove_dir_all(dir.join(&label))
        .map_err(|error| StorageError::Invariant(error.to_string()))?;
    Ok((filled, disk))
}

/// Real embeddings for the measure, a float32 `.npy` of rows by dimensions: row `at` is its row
/// `at`, and a query (`usize::MAX / 3` down) is one of its last rows, which the fill never reaches.
struct Real {
    file: std::fs::File,
    offset: u64,
    rows: usize,
    dimensions: usize,
}

static REAL: std::sync::OnceLock<Real> = std::sync::OnceLock::new();

impl Real {
    fn open(path: &Path) -> Result<Self, StorageError> {
        use std::io::Read;
        let fail = |what: &str| StorageError::Invariant(format!("{}: {what}", path.display()));
        let mut file = std::fs::File::open(path).map_err(|error| fail(&error.to_string()))?;
        let mut head = [0u8; 12];
        file.read_exact(&mut head)
            .map_err(|error| fail(&error.to_string()))?;
        let (length, start) = match head[6] {
            1 => (usize::from(u16::from_le_bytes([head[8], head[9]])), 10),
            _ => (
                u32::from_le_bytes([head[8], head[9], head[10], head[11]]) as usize,
                12,
            ),
        };
        let mut header = vec![0u8; start + length];
        std::os::unix::fs::FileExt::read_exact_at(&file, &mut header, 0)
            .map_err(|error| fail(&error.to_string()))?;
        let header = String::from_utf8_lossy(&header[start..]).into_owned();
        if !header.contains("'<f4'") || header.contains("'fortran_order': True") {
            return Err(fail("not a C-ordered float32 array"));
        }
        let shape = header
            .split("'shape': (")
            .nth(1)
            .and_then(|rest| rest.split(')').next())
            .ok_or_else(|| fail("no shape"))?;
        let mut sizes = shape.split(',').filter_map(|n| n.trim().parse().ok());
        let (Some(rows), Some(dimensions)) = (sizes.next(), sizes.next()) else {
            return Err(fail("not two dimensions"));
        };
        let offset = (start + length) as u64;
        let size = file
            .metadata()
            .map_err(|error| fail(&error.to_string()))?
            .len();
        let declared = (rows as u64)
            .checked_mul(dimensions as u64)
            .and_then(|count| count.checked_mul(4))
            .and_then(|payload| payload.checked_add(offset));
        if declared != Some(size) {
            return Err(fail(&format!(
                "declares {rows} rows of {dimensions} float32s after {offset} header bytes, but holds {size} bytes"
            )));
        }
        Ok(Self {
            file,
            offset,
            rows,
            dimensions,
        })
    }

    fn row(&self, at: usize) -> Result<Vec<f64>, StorageError> {
        let at = if at > usize::MAX / 4 {
            self.rows - 1 - (usize::MAX / 3 - at)
        } else {
            at
        };
        let mut bytes = vec![0u8; 4 * self.dimensions];
        std::os::unix::fs::FileExt::read_exact_at(
            &self.file,
            &mut bytes,
            self.offset + (at * 4 * self.dimensions) as u64,
        )
        .map_err(|error| StorageError::Invariant(format!("embeddings row {at}: {error}")))?;
        Ok(bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f64::from(f32::from_le_bytes(*b)))
            .collect())
    }
}

fn embedding(at: usize, dimensions: usize) -> Result<Vec<f64>, StorageError> {
    if let Some(real) = REAL.get() {
        return real.row(at);
    }
    let mut state = (at as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    Ok((0..dimensions)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            #[expect(clippy::cast_precision_loss, reason = "a draw below 2^16")]
            let unit = (state % 65_536) as f64 / 32_768.0 - 1.0;
            unit
        })
        .collect())
}

fn row(at: usize, dimensions: usize, space: &str) -> Result<Vec<u8>, StorageError> {
    let mut row = Object::new();
    row.insert(
        "embedding",
        Value::Array(
            embedding(at, dimensions)?
                .into_iter()
                .map(Value::Float64)
                .collect(),
        ),
    );
    row.insert("space", Value::String(space.to_owned()));
    Ok(Value::Object(row).encode())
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
                .write(&write, ROOM, &row(at, dimensions, space(at))?)?;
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
        time: None,
        root: true,
    };
    store
        .run()
        .write(&write, ROOM, &row(at + 1, dimensions, "a")?)?;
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

fn narrowed(at: usize, dimensions: usize) -> Result<Vec<f32>, StorageError> {
    #[expect(clippy::cast_possible_truncation, reason = "Convex narrows to f32")]
    Ok(embedding(at, dimensions)?
        .into_iter()
        .map(|element| element as f32)
        .collect())
}

fn queried(
    store: &EmbeddedStore,
    query: usize,
    dimensions: usize,
    space: Option<&str>,
) -> Result<Vec<storage::VectorHit>, StorageError> {
    let vector = narrowed(query, dimensions)?;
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
            row(0, dimensions, "a")?.len(),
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

fn percentile(times: &mut [f64], at: f64) -> f64 {
    times.sort_by(f64::total_cmp);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "an index into a short list"
    )]
    let index = ((times.len() as f64 - 1.0) * at).round() as usize;
    times.get(index).copied().unwrap_or_default()
}

/// The store's memory by class, the heap's live bytes and the process's resident set, read by
/// `ps` so the same line runs on Linux and macOS.
fn held(store: &EmbeddedStore, when: &str) -> Result<(), StorageError> {
    let [memtables, cached, tables, ..] = store.maintenance().memory()?;
    let live = crate::HEAP.process().live;
    let rss = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .map_or_default(|out| String::from_utf8_lossy(&out.stdout).trim().to_owned());
    println!(
        "vector memory {when}: {memtables} B of memtables, {cached} B cached, {tables} B of \
         segment tables, {} B resident \
         codes, heap live {live} B, VmRSS {rss} KB",
        store.resident_vectors()
    );
    Ok(())
}

/// The free pages the core hands back on its events (docs/spec/runtime/kernel.yaml, Trimmed),
/// which a bench that drives the store alone never reaches.
fn trimmed() {
    #[cfg(target_vendor = "apple")]
    {
        unsafe extern "C" {
            fn malloc_zone_pressure_relief(zone: *mut std::ffi::c_void, goal: usize) -> usize;
        }
        // SAFETY: docs/spec/runtime/kernel.yaml, Trimmed
        unsafe { malloc_zone_pressure_relief(std::ptr::null_mut(), 0) };
    }
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        unsafe extern "C" {
            fn malloc_trim(pad: usize) -> i32;
        }
        // SAFETY: docs/spec/runtime/kernel.yaml, Trimmed
        unsafe { malloc_trim(0) };
    }
}

/// docs/spec/search/vector.yaml, Exact: the share of the true top 10 that each of `queries`
/// searches returns, the truth a cosine over the f32 vectors summed in f64 here, apart from the
/// store, in one pass over the rows.
fn recall(
    store: &EmbeddedStore,
    rows: usize,
    dimensions: usize,
    queries: usize,
) -> Result<f64, StorageError> {
    let norm = |vector: &[f32]| {
        vector
            .iter()
            .map(|&x| f64::from(x) * f64::from(x))
            .sum::<f64>()
            .sqrt()
    };
    let probes: Vec<(usize, Vec<f32>)> = (0..queries)
        .map(|query| usize::MAX / 3 - query)
        .map(|at| Ok((at, narrowed(at, dimensions)?)))
        .collect::<Result<_, StorageError>>()?;
    let lengths: Vec<f64> = probes.iter().map(|(_, probe)| norm(probe)).collect();
    let mut best: Vec<Vec<(f64, usize)>> = vec![Vec::with_capacity(11); queries];
    for row in 0..rows {
        let vector = narrowed(row, dimensions)?;
        let length = norm(&vector);
        for (((_, probe), probe_length), best) in probes.iter().zip(&lengths).zip(&mut best) {
            let dot: f64 = vector
                .iter()
                .zip(probe)
                .map(|(&x, &y)| f64::from(x) * f64::from(y))
                .sum();
            best.push((dot / (length * probe_length), row));
            best.sort_by(|a, b| b.0.total_cmp(&a.0));
            best.truncate(10);
        }
    }
    let (mut found, mut wanted) = (0usize, 0usize);
    for ((at, _), best) in probes.iter().zip(&best) {
        let truth: std::collections::BTreeSet<String> = best
            .iter()
            .map(|&(_, row)| crate::fixture::minted(ROWS, row))
            .collect();
        let hits = queried(store, *at, dimensions, Some("a"))?;
        found += hits.iter().filter(|hit| truth.contains(&hit.id)).count();
        wanted += truth.len();
    }
    #[expect(clippy::cast_precision_loss, reason = "a report's ratio")]
    Ok(found as f64 / wanted.max(1) as f64)
}

fn split(path: &Path) -> String {
    let (mut outbox, mut other) = (0u64, 0u64);
    for entry in std::fs::read_dir(path).into_iter().flatten().flatten() {
        let size = entry.metadata().map_or(0, |meta| meta.len());
        if entry.file_name().to_string_lossy().contains("outbox") {
            outbox += size;
        } else {
            other += size;
        }
    }
    format!("outbox files {outbox} B, segments and manifest {other} B")
}

fn stored(path: &Path) -> u64 {
    std::fs::read_dir(path).map_or(0, |entries| {
        entries
            .flatten()
            .map(|entry| match entry.metadata() {
                Ok(meta) if meta.is_dir() => stored(&entry.path()),
                Ok(meta) => meta.len(),
                Err(_) => 0,
            })
            .sum()
    })
}

/// Segment reads and bytes, blocks opened, and blocks unpacked with their packed and entries' bytes.
fn read_work() -> [u64; 6] {
    let segment = storage::FILES.read()[lsm::counted::Class::Segment as usize];
    let [blocks, packed, size] = lsm::counted::UNPACKED
        .each_ref()
        .map(|count| count.load(Ordering::Relaxed));
    [
        segment.reads,
        segment.fetched,
        lsm::counted::AEAD.read().1,
        blocks,
        packed,
        size,
    ]
}

/// docs/spec/search/vector.yaml, Resident, Pressure: `rounds` searches each after the host's
/// pressure, so each reads every code of its group back from the store; their median and the
/// store work each one counts.
fn pressed(
    store: &EmbeddedStore,
    dimensions: usize,
    rounds: usize,
) -> Result<String, StorageError> {
    let before = read_work();
    let mut times = Vec::with_capacity(rounds);
    for _ in 0..rounds {
        store.pressed();
        let began = Instant::now();
        search(store, dimensions, Some("a"))?;
        times.push(began.elapsed().as_secs_f64() * 1e3);
    }
    let after = read_work();
    let rounds64 = rounds.max(1) as u64;
    let [reads, fetched, opened, blocks, packed, size] =
        std::array::from_fn(|at| (after[at] - before[at]) / rounds64);
    Ok(format!(
        "vector pressed: {rounds} searches each after pressure, p50 {:.2} ms p90 {:.2} ms; each \
         {reads} segment reads of {fetched} B, {opened} units opened, {blocks} blocks unpacked \
         from {packed} B to {size} B",
        percentile(&mut times.clone(), 0.5),
        percentile(&mut times, 0.9),
    ))
}

/// docs/spec/storage/lsm.yaml, Sealed: one sealed unit of a 1536-dimension group's chunk (sixteen
/// entries) opened `rounds` times from its sealed copy, the AEAD a search after pressure pays per
/// chunk; the bytes it opens a second.
#[must_use]
pub fn aead(rounds: usize) -> String {
    let cipher = lsm::Cipher::new(&lsm::bench_key());
    let aad = lsm::Data::new(lsm::Kind::Block, cipher.store(), &[&7u64.to_le_bytes()]);
    let nonce = cipher.nonce();
    let mut sealed: Vec<u8> = (0..16 * (1536 + 28usize))
        .map(|at| u8::try_from(at * 131 % 251).unwrap_or_default())
        .collect();
    let tag = cipher.seal(&aad, &nonce, &mut sealed);
    let mut unit = sealed.clone();
    let mut held = true;
    let began = Instant::now();
    for _ in 0..rounds {
        unit.copy_from_slice(&sealed);
        held &= cipher.open(&aad, &nonce, &mut unit, &tag);
    }
    let seconds = began.elapsed().as_secs_f64();
    #[expect(clippy::cast_precision_loss, reason = "a report's rate")]
    let (rate, each) = (
        (rounds * sealed.len()) as f64 / seconds / 1e9,
        seconds * 1e6 / rounds.max(1) as f64,
    );
    format!(
        "vector aead: {rounds} opens of a {} B unit, {rate:.2} GB/s, {each:.2} us each, tags held {held}",
        sealed.len(),
    )
}

/// docs/spec/search/cost.yaml, Scale
pub fn measure(
    dir: &Path,
    rows: usize,
    dimensions: usize,
    rounds: usize,
    embeddings: Option<&Path>,
) -> Result<(), StorageError> {
    if let Some(path) = embeddings {
        let opened = Real::open(path)?;
        if opened.dimensions != dimensions || opened.rows < rows + 10 {
            return Err(StorageError::Invariant(format!(
                "{} holds {} rows of {} dimensions",
                path.display(),
                opened.rows,
                opened.dimensions
            )));
        }
        REAL.set(opened).ok();
        println!("vector measure: real embeddings from {}", path.display());
    }
    let (alone, alone_disk) = unindexed(dir, rows, dimensions)?;
    let store = open(
        dir,
        &format!("scale-vector-measure-{rows}-{dimensions}"),
        dimensions,
    )?;
    let began = Instant::now();
    fill(&store, (0, rows), dimensions, &|_| "a")?;
    let filled = began.elapsed().as_secs_f64();
    held(&store, "after the fill")?;
    let label = format!("scale-vector-measure-{rows}-{dimensions}");
    let disk = stored(&dir.join(&label));
    println!("vector disk split: {}", split(&dir.join(&label)));
    println!(
        "vector disk: {disk} B on disk after the fill, {} B a row, of which the documents alone \
         {} B a row; a row's document {} B, its raw f32 vector {} B; the documents alone fill in \
         {alone:.1} s, so the index builds in {:.1} s",
        disk / rows.max(1) as u64,
        alone_disk / rows.max(1) as u64,
        row(0, dimensions, "a")?.len(),
        4 * dimensions,
        filled - alone,
    );
    let mut times = Vec::with_capacity(rounds);
    let (read, scored) = (
        storage::VECTORED[0].load(Ordering::Relaxed),
        storage::VECTORED[1].load(Ordering::Relaxed),
    );
    for _ in 0..rounds {
        let began = Instant::now();
        search(&store, dimensions, Some("a"))?;
        times.push(began.elapsed().as_secs_f64() * 1e3);
    }
    let rounds64 = rounds.max(1) as u64;
    let codes = (storage::VECTORED[0].load(Ordering::Relaxed) - read) / rounds64;
    let kept = (storage::VECTORED[1].load(Ordering::Relaxed) - scored) / rounds64;
    let resident = store.resident_vectors();
    held(&store, "after the warm searches")?;
    trimmed();
    held(&store, "after the core's release")?;
    store.pressed();
    let began = Instant::now();
    search(&store, dimensions, Some("a"))?;
    let streamed = began.elapsed().as_secs_f64() * 1e3;
    let recalled = recall(&store, rows, dimensions, 10)?;
    println!("vector recall: {recalled:.4} of the true top 10 over 10 queries");
    let pressed = pressed(&store, dimensions, rounds)?;
    println!("{pressed}");
    let mut writes = Vec::new();
    let mut work_done = 0;
    for at in 0..32 {
        let began = Instant::now();
        work_done += rewrite(&store, at * (rows / 32), dimensions)?;
        writes.push(began.elapsed().as_secs_f64() * 1e3);
    }
    let first = times.first().copied().unwrap_or_default();
    let warm = times.get_mut(1..).unwrap_or_default();
    let (p50, p99) = (percentile(warm, 0.5), percentile(warm, 0.99));
    let groups = 2;
    #[expect(clippy::cast_precision_loss, reason = "a report's megabytes")]
    let megabytes = codes as f64 * (dimensions + 28) as f64 / 1e6;
    let [memtables, cached, tables, ..] = store.maintenance().memory()?;
    println!(
        "vector measure: {rows} rows of {dimensions} dimensions, one filter field: codes \
         {} B a row in {groups} groups; filled in {filled:.1} s; a search of one filter value \
         (limit 10) reads {codes} codes ({:.1} MB) and scores {kept} rows, cold {first:.2} ms, \
         warm p50 {p50:.2} ms p99 {p99:.2} ms (p99/p50 {:.2}), {resident} B resident, the first \
         after pressure {streamed:.2} ms; a vector rewrite {} engine \
         operations and steps, p50 {:.2} ms; the store holds {memtables} B of memtables, {cached} B \
         cached and {tables} B of segment tables",
        groups * (dimensions + 28),
        megabytes,
        p99 / p50.max(f64::MIN_POSITIVE),
        work_done / 32,
        percentile(&mut writes, 0.5),
    );
    Ok(())
}
