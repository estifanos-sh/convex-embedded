//! `order`: the device's index order held to Convex's over drawn values of every type, nested
//! (convex-backend `value/src/sorting.rs`: `impl Ord for ConvexValue`, transcribed here as the
//! reference [`convex`]: a missing value first, then each type by its tag, integers, floats by
//! IEEE total order, strings and bytes bytewise, arrays element by element and objects field by
//! field, each a shorter prefix first). Every count of disagreements must be none:
//!
//! - `pairs`: for every pair of the first values, [`ColValue::compare`] and `memcmp` over the two
//!   columns' keys against the reference, and each key read back to its value;
//! - `staged`, `stored`: one row a value, indexed by it, read whole in both orders while the run
//!   that wrote them is open and after it commits, against the values sorted by the reference;
//! - `paged`: the stored rows read seven a page, each page resuming past the last one's key;
//! - `bounds`: an equality and each range (`gt`, `gte`, `lt`, `lte`) at drawn pivots, the rows
//!   each admits against the reference's count, staged and stored;
//! - `measured`: rows naming other tables by minted references, read whole and cut by bytes.

#![expect(
    clippy::use_debug,
    reason = "a harness: a value apart is reported as Debug writes it"
)]

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use storage::{
    Bound, Budget, ColValue, ColumnDef, EmbeddedStore, IndexDef, Order, PageLimits, Plan,
    PlanAnswer, RunEffects, RunFinish, RunRoom, RunStart, RunWrite, StorageError, StoreSchema,
    TableDef, TablePlacement, Value,
};
use value::Object;

use crate::fixture::{Random, fresh};

const TABLE: &str = "ordered";
const FIELD: &str = "v";
const INDEX: &str = "by_v";
const VALUES: usize = 2000;
const PAIRED: usize = 500;
const PIVOTS: usize = 64;
const PAGE: usize = 7;

const ROOM: RunRoom = RunRoom {
    read: usize::MAX,
    written: usize::MAX,
    audience: None,
};

pub fn run(dir: &Path) -> Result<bool, StorageError> {
    let mut random = Random(0x9e37_79b9_7f4a_7c15);
    let values: Vec<Option<Value>> = (0..VALUES).map(|_| top(&mut random)).collect();
    let pivots: Vec<Option<Value>> = (0..PIVOTS).map(|_| top(&mut random)).collect();
    let mut sorted: Vec<usize> = (0..VALUES).collect();
    sorted.sort_by(|&a, &b| convex(values[a].as_ref(), values[b].as_ref()));

    let mut pass = pairs(&values);

    let path = fresh(dir, "scale-order");
    let inputs = crate::fixture::inputs::Inputs::open(&path)?;
    let store = EmbeddedStore::open(
        &path,
        "selector",
        "identity",
        inputs.entropy,
        crate::KEY,
        inputs.now,
    )?;
    store.migration().prepare(&schema())?;
    store.run().start(RunStart {
        device: true,
        args: None,
        call: None,
        push: None,
    })?;
    for (at, value) in values.iter().enumerate() {
        let mut row = Object::new();
        if let Some(value) = value {
            row.insert(FIELD, value.clone());
        }
        let write = RunWrite::Insert {
            table: TABLE.to_owned(),
            id: crate::fixture::minted(TABLE, at),
            root: true,
        };
        store
            .run()
            .write(&write, ROOM, &Value::Object(row).encode())?;
    }
    let places: HashMap<String, usize> = (0..VALUES)
        .map(|at| (crate::fixture::minted(TABLE, at), at))
        .collect();
    let read = Read {
        store: &store,
        values: &values,
        sorted: &sorted,
        places: &places,
    };
    pass &= read.whole("staged")?;
    pass &= read.bounds(&pivots, "staged")?;
    store.run().finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects::default(),
        changes: false,
    })?;
    pass &= read.whole("stored")?;
    pass &= read.paged()?;
    pass &= read.bounds(&pivots, "stored")?;
    pass &= measured(dir)?;
    pass &= bench_trace::flat(
        "order",
        "a page read of one row a wide key orders, by page size",
        "peak bytes",
        WIDE_PAGE,
        widened(dir, WIDE_PAGE)?,
        widened(dir, 10 * WIDE_PAGE)?,
    );
    Ok(pass)
}

/// The page sizes `widened` reads at, `n` and `10n`, the larger within the read cap.
const WIDE_PAGE: u64 = 3_276;

/// The peak bytes one page read of `page` rows holds over a table of one row whose indexed value
/// is 4 KiB: a read pays for the rows it reached, not the page it may reach
/// (docs/spec/queries/pagination.yaml, Budget; Principle 7).
fn widened(dir: &Path, page: u64) -> Result<u64, StorageError> {
    let path = fresh(dir, "scale-order-wide");
    let inputs = crate::fixture::inputs::Inputs::open(&path)?;
    let store = EmbeddedStore::open(
        &path,
        "selector",
        "identity",
        inputs.entropy,
        crate::KEY,
        inputs.now,
    )?;
    store.migration().prepare(&schema())?;
    store.run().start(RunStart {
        device: true,
        args: None,
        call: None,
        push: None,
    })?;
    let mut row = Object::new();
    row.insert(FIELD, Value::String("w".repeat(4096)));
    let write = RunWrite::Insert {
        table: TABLE.to_owned(),
        id: crate::fixture::minted(TABLE, 0),
        root: true,
    };
    store
        .run()
        .write(&write, ROOM, &Value::Object(row).encode())?;
    store.run().finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects::default(),
        changes: false,
    })?;
    let spec = storage::ReadSpec {
        table: TABLE.to_owned(),
        index: Some(INDEX.to_owned()),
        bounds: None,
        order: Order::Asc,
        page_size: usize::try_from(page).ok(),
        resume_after_key: None,
    };
    let (usage, read) =
        crate::HEAP.measure(|| store.step(&mut |_| store.doc().page().read(&spec).map(drop)));
    read?;
    Ok(usage.peak)
}

/// Rows of [`MEASURED`], each naming one of [`TABLES`] tables by a minted reference.
const MEASURED_ROWS: usize = 100;
const TABLES: usize = 10;
const MEASURED: &str = "measured";
/// Rows [`mixed`] stages, each naming its own one of the first of [`TABLES`] tables.
const STAGED: usize = TABLES / 2;

/// A scan's bodies and a page's cut over rows whose references the store measures at their hosted
/// length (docs/spec/runtime/limits/documents.yaml, Measured): one plan read of [`MEASURED_ROWS`]
/// rows whose references meet [`TABLES`] tables fetches each row's body once (Principle 7), and a
/// page cut at the bytes of half the rows, each charged with its hosted id, hands half the rows,
/// as the deployment's page of the same rows does (docs/spec/queries/pagination.yaml, Grown).
fn measured(dir: &Path) -> Result<bool, StorageError> {
    let path = fresh(dir, "scale-order-measured");
    let inputs = crate::fixture::inputs::Inputs::open(&path)?;
    let store = EmbeddedStore::open(
        &path,
        "selector",
        "identity",
        inputs.entropy,
        crate::KEY,
        inputs.now,
    )?;
    store.migration().prepare(&measured_schema(TABLES))?;
    store.run().start(RunStart {
        device: true,
        args: None,
        call: None,
        push: None,
    })?;
    for at in 0..MEASURED_ROWS {
        let mut row = Object::new();
        row.insert(
            format!("to{}", at % TABLES),
            Value::String(crate::fixture::minted(&format!("t{}", at % TABLES), at)),
        );
        let write = RunWrite::Insert {
            table: MEASURED.to_owned(),
            id: crate::fixture::minted(MEASURED, at),
            root: true,
        };
        store
            .run()
            .write(&write, ROOM, &Value::Object(row).encode())?;
    }
    store.run().finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects::default(),
        changes: false,
    })?;
    let read = |page: Option<PageLimits>| {
        store.doc().plan().read(&Plan {
            table: MEASURED.to_owned(),
            index: None,
            bounds: None,
            order: Order::Asc,
            after: None,
            filters: Vec::new(),
            declared: Vec::new(),
            run: None,
            take: MEASURED_ROWS + 1,
            page,
            end: None,
            budget: Budget::default(),
            hosted: value::Limits::SHORTEST_ID,
        })
    };
    let fetched = storage::FETCHED.load(std::sync::atomic::Ordering::Relaxed);
    let whole = read(None)?;
    let fetched = storage::FETCHED.load(std::sync::atomic::Ordering::Relaxed) - fetched;
    let half = whole.bytes / 2;
    let paged = read(Some(PageLimits {
        rows: None,
        bytes: Some(half),
        pinned: false,
    }))?;
    println!(
        "order measured: {} rows read, {fetched} bodies fetched; a page cut at {half} of {} bytes handed {} rows",
        whole.rows.len(),
        whole.bytes,
        paged.rows.len()
    );
    let mixed = mixed(&store)? & pended(dir)?;
    Ok(mixed
        & bench_trace::exact(
            "",
            "bodies a plan read of rows whose references meet ten tables fetches, by its rows",
            "bodies",
            fetched,
            MEASURED_ROWS as u64,
        )
        & bench_trace::exact(
            "",
            "rows a page cut at half its rows' bytes, each charged at its hosted id, hands",
            "rows",
            paged.rows.len() as u64,
            (MEASURED_ROWS / 2) as u64,
        ))
}

/// One descending plan read inside a run that staged [`STAGED`] rows, each naming its own table, which
/// sort before every stored row, whose references meet the other tables after them: it fetches each
/// stored row's body once, its scan resuming on the body it holds while it resolves each staged
/// row's table and then its own (docs/spec/runtime/limits/documents.yaml, Measured; Principle 7).
fn mixed(store: &EmbeddedStore) -> Result<bool, StorageError> {
    let (rows, fetched, ..) = behind(store, STAGED, MEASURED_ROWS)?;
    println!("order measured mixed: {rows} rows read, {fetched} stored bodies fetched");
    Ok(bench_trace::exact(
        "",
        "rows a plan read of stored rows behind five staged rows naming five of its ten tables hands",
        "rows",
        rows as u64,
        (MEASURED_ROWS + STAGED) as u64,
    ) & bench_trace::exact(
        "",
        "bodies a plan read of stored rows behind five staged rows naming five of its ten tables fetches, by its stored rows",
        "bodies",
        fetched,
        MEASURED_ROWS as u64,
    ))
}

/// The rows, stored bodies fetched, pending body bytes kept and keys encoded of one descending plan read of
/// `stored` stored rows inside a run that stages `staged` rows after them, the row at `at` naming
/// table `t{at}`.
fn behind(
    store: &EmbeddedStore,
    staged: usize,
    stored: usize,
) -> Result<(usize, u64, u64, u64), StorageError> {
    store.run().start(RunStart {
        device: true,
        args: None,
        call: None,
        push: None,
    })?;
    for at in 0..staged {
        let mut row = Object::new();
        row.insert(
            format!("to{at}"),
            Value::String(crate::fixture::minted(&format!("t{at}"), stored + at)),
        );
        let write = RunWrite::Insert {
            table: MEASURED.to_owned(),
            id: crate::fixture::minted(MEASURED, stored + at),
            root: true,
        };
        store
            .run()
            .write(&write, ROOM, &Value::Object(row).encode())?;
    }
    let counted = || {
        (
            storage::FETCHED.load(std::sync::atomic::Ordering::Relaxed),
            storage::PENDED.load(std::sync::atomic::Ordering::Relaxed),
            storage::KEYED.load(std::sync::atomic::Ordering::Relaxed),
        )
    };
    let before = counted();
    let answer = store.doc().plan().read(&Plan {
        table: MEASURED.to_owned(),
        index: None,
        bounds: None,
        order: Order::Desc,
        after: None,
        filters: Vec::new(),
        declared: Vec::new(),
        run: Some(vec!["_creationTime".to_owned(), "_id".to_owned()]),
        take: stored + staged + 1,
        page: None,
        end: None,
        budget: Budget::default(),
        hosted: value::Limits::SHORTEST_ID,
    })?;
    let after = counted();
    store.run().finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects::default(),
        changes: false,
    })?;
    Ok((
        answer.rows.len(),
        after.0 - before.0,
        after.1 - before.1,
        after.2 - before.2,
    ))
}

/// Bytes of a pad a stored row of [`pended`] holds for each table its read resolves.
const PAD: usize = 1_000;

/// The bodies a plan read takes of one stored row, a pad of `n` times [`PAD`] bytes, behind `n`
/// staged rows each naming its own of `n` tables, at ten and a hundred, fetched or kept: two, the
/// one it fetches and the one copy it keeps while it resolves each staged row's table (docs/spec/runtime/limits/documents.yaml,
/// Measured; Principle 7).
fn pended(dir: &Path) -> Result<bool, StorageError> {
    let mut pass = true;
    for n in [10, 100] {
        let path = fresh(dir, &format!("scale-order-pended-{n}"));
        let inputs = crate::fixture::inputs::Inputs::open(&path)?;
        let store = EmbeddedStore::open(
            &path,
            "selector",
            "identity",
            inputs.entropy,
            crate::KEY,
            inputs.now,
        )?;
        store.migration().prepare(&measured_schema(n))?;
        store.run().start(RunStart {
            device: true,
            args: None,
            call: None,
            push: None,
        })?;
        let mut row = Object::new();
        row.insert("pad", Value::String("p".repeat(n * PAD)));
        let write = RunWrite::Insert {
            table: MEASURED.to_owned(),
            id: crate::fixture::minted(MEASURED, 0),
            root: true,
        };
        store
            .run()
            .write(&write, ROOM, &Value::Object(row).encode())?;
        store.run().finish(RunFinish::Returned {
            result: None,
            commit_ts: false,
            effects: RunEffects::default(),
            changes: false,
        })?;
        let (rows, fetched, pended, keyed) = behind(&store, n, 1)?;
        let taken = fetched + pended / (n * PAD) as u64;
        println!(
            "order measured pended {n}: {rows} rows read, {fetched} stored bodies fetched, {pended} body bytes kept, {keyed} keys encoded"
        );
        pass &= bench_trace::exact(
            "",
            &format!(
                "order keys a plan read encodes of a stored row behind {n} staged rows naming {n} tables"
            ),
            "keys",
            keyed,
            1,
        );
        pass &= bench_trace::exact(
            "",
            &format!(
                "bodies a plan read takes of a stored row of {n} KB behind {n} staged rows naming {n} tables, fetched or kept"
            ),
            "bodies",
            taken,
            2,
        );
    }
    Ok(pass)
}

fn measured_schema(tables: usize) -> StoreSchema {
    let fields = (0..tables)
        .map(|at| {
            format!(
                r#""to{at}":{{"fieldType":{{"type":"id","tableName":"t{at}"}},"optional":true}}"#
            )
        })
        .chain(std::iter::once(
            r#""pad":{"fieldType":{"type":"string"},"optional":true}"#.to_owned(),
        ))
        .collect::<Vec<_>>()
        .join(",");
    let table = |name: String, document: Option<String>| {
        std::sync::Arc::new(TableDef {
            name,
            placement: TablePlacement::Device,
            columns: Vec::new(),
            merge_fields: Vec::new(),
            document,
            indexes: Vec::new(),
            search_indexes: Vec::new(),
            vector_indexes: Vec::new(),
            staged_vectors: Vec::new(),
            scope: None,
        })
    };
    StoreSchema {
        hash: "0".repeat(64),
        tables: std::iter::once(table(
            MEASURED.to_owned(),
            Some(format!(r#"{{"type":"object","value":{{{fields}}}}}"#)),
        ))
        .chain((0..tables).map(|at| table(format!("t{at}"), None)))
        .collect(),
    }
}

/// The written rows and what the reference holds of them.
struct Read<'a> {
    store: &'a EmbeddedStore,
    values: &'a [Option<Value>],
    sorted: &'a [usize],
    places: &'a HashMap<String, usize>,
}

fn schema() -> StoreSchema {
    StoreSchema {
        hash: "0".repeat(64),
        tables: vec![std::sync::Arc::new(TableDef {
            name: TABLE.to_owned(),
            placement: TablePlacement::Device,
            columns: vec![ColumnDef {
                name: FIELD.to_owned(),
                field: Some(FIELD.to_owned()),
            }],
            merge_fields: Vec::new(),
            document: None,
            indexes: vec![IndexDef {
                name: INDEX.to_owned(),
                fields: vec![FIELD.to_owned()],
                columns: None,
            }],
            search_indexes: Vec::new(),
            vector_indexes: Vec::new(),
            staged_vectors: Vec::new(),
            scope: None,
        })],
    }
}

/// convex-backend's `Ord for ConvexValue`, `None` the missing value that sorts first.
fn convex(left: Option<&Value>, right: Option<&Value>) -> Ordering {
    fn tag(value: &Value) -> usize {
        match value {
            Value::Null => 1,
            Value::Int64(..) | Value::CommitTs => 2,
            Value::Float64(..) => 3,
            Value::Boolean(..) => 4,
            Value::String(..) => 5,
            Value::Bytes(..) => 6,
            Value::Array(..) => 7,
            Value::Object(..) => 10,
        }
    }
    fn fields(object: &Object) -> BTreeMap<&str, &Value> {
        object.iter().collect()
    }
    let (left, right) = match (left, right) {
        (None, None) => return Ordering::Equal,
        (None, Some(_)) => return Ordering::Less,
        (Some(_), None) => return Ordering::Greater,
        (Some(left), Some(right)) => (left, right),
    };
    let tags = tag(left).cmp(&tag(right));
    if tags.is_ne() {
        return tags;
    }
    match (left, right) {
        (Value::Int64(left), Value::Int64(right)) => left.cmp(right),
        (Value::Float64(left), Value::Float64(right)) => left.total_cmp(right),
        (Value::Boolean(left), Value::Boolean(right)) => left.cmp(right),
        (Value::String(left), Value::String(right)) => left.cmp(right),
        (Value::Bytes(left), Value::Bytes(right)) => left.cmp(right),
        (Value::Array(left), Value::Array(right)) => {
            sequence(left.iter(), right.iter(), &|left, right| {
                convex(Some(left), Some(right))
            })
        }
        (Value::Object(left), Value::Object(right)) => sequence(
            fields(left).into_iter(),
            fields(right).into_iter(),
            &|(left_name, left), (right_name, right)| {
                left_name
                    .cmp(right_name)
                    .then_with(|| convex(Some(left), Some(right)))
            },
        ),
        _ => Ordering::Equal,
    }
}

/// Two sequences in order element by element, a shorter prefix first, as a slice's and a
/// `BTreeMap`'s `Ord` compare them.
fn sequence<T>(
    mut left: impl Iterator<Item = T>,
    mut right: impl Iterator<Item = T>,
    order: &dyn Fn(T, T) -> Ordering,
) -> Ordering {
    loop {
        match (left.next(), right.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(left), Some(right)) => {
                let ordered = order(left, right);
                if ordered.is_ne() {
                    return ordered;
                }
            }
        }
    }
}

fn pairs(values: &[Option<Value>]) -> bool {
    let paired = values.get(..PAIRED).unwrap_or(values);
    let columns: Vec<ColValue> = paired
        .iter()
        .map(|value| ColValue::of(value.as_ref()))
        .collect();
    let keys: Vec<Vec<u8>> = columns.iter().map(ColValue::encode_key).collect();
    let (mut checked, mut compared, mut keyed, mut read) = (0u64, 0u64, 0u64, 0u64);
    let mut first = None;
    for (at, value) in paired.iter().enumerate() {
        let back = ColValue::decode_key(&keys[at]).map(|column| column.value());
        if back.is_none_or(|back| convex(back.as_ref(), value.as_ref()).is_ne()) {
            read += 1;
            first.get_or_insert_with(|| format!("read back: {value:?}"));
        }
        for other in at..paired.len() {
            checked += 1;
            let expected = convex(value.as_ref(), paired[other].as_ref());
            if columns[at].compare(&columns[other]) != expected {
                compared += 1;
                first.get_or_insert_with(|| format!("compare: {value:?} {:?}", paired[other]));
            }
            if keys[at].cmp(&keys[other]) != expected {
                keyed += 1;
                first.get_or_insert_with(|| format!("keys: {value:?} {:?}", paired[other]));
            }
        }
    }
    let (compound, key_bytes, encoded_bytes) = paired
        .iter()
        .zip(&keys)
        .filter_map(|(value, key)| match value {
            Some(value @ (Value::Bytes(_) | Value::Array(_) | Value::Object(_))) => {
                Some((key.len(), value.encode().len()))
            }
            _ => None,
        })
        .fold((0usize, 0usize, 0usize), |(n, k, e), (key, encoded)| {
            (n + 1, k + key, e + encoded)
        });
    if let Some(first) = &first {
        eprintln!("order pairs: {first}");
    }
    println!(
        "order pairs: {checked} pairs of {} values, {compared} compare apart, {keyed} keys apart, \
         {read} read back apart; {compound} compound keys {key_bytes} bytes against {encoded_bytes} \
         encoded",
        paired.len()
    );
    held(
        "pairs compare",
        "pairs apart from Convex",
        checked,
        compared,
    ) & held("pairs keys", "key memcmp apart from Convex", checked, keyed)
        & held(
            "pairs read back",
            "keys read back apart",
            paired.len() as u64,
            read,
        )
}

/// A parity gate at its one size, held to none apart. Prints its line.
fn held(name: &str, unit: &str, size: u64, apart: u64) -> bool {
    let pass = apart == 0;
    println!(
        "{}",
        super::gate("order", name, unit, (size, size), (apart, apart), "0", pass)
    );
    pass
}

fn plan(
    bounds: Option<Vec<Bound>>,
    order: Order,
    after: Option<Vec<ColValue>>,
    take: usize,
    staged: bool,
) -> Plan {
    Plan {
        table: TABLE.to_owned(),
        index: Some(INDEX.to_owned()),
        bounds,
        order,
        after,
        filters: Vec::new(),
        declared: Vec::new(),
        run: staged.then(|| {
            vec![
                FIELD.to_owned(),
                "_creationTime".to_owned(),
                "_id".to_owned(),
            ]
        }),
        take,
        page: None,
        end: None,
        budget: Budget::default(),
        hosted: 0,
    }
}

impl Read<'_> {
    /// The place each row of `answer` was drawn at.
    fn places(&self, answer: &PlanAnswer, out: &mut Vec<usize>) -> Result<(), StorageError> {
        let mut id = String::new();
        for document in answer.rows.iter() {
            let id = document
                .id(&mut id)
                .map_err(|refusal| StorageError::Invariant(refusal.to_string()))?;
            let at = self
                .places
                .get(id)
                .ok_or_else(|| StorageError::Invariant(format!("an unknown row {id}")))?;
            out.push(*at);
        }
        Ok(())
    }

    /// How many places of `read` hold a value the reference does not sort at that place.
    fn apart(&self, expected: &[usize], read: &[usize]) -> u64 {
        let values = self.values;
        let unequal = expected
            .iter()
            .zip(read)
            .filter(|&(&expected, &read)| {
                convex(values[expected].as_ref(), values[read].as_ref()).is_ne()
            })
            .count();
        (unequal + expected.len().abs_diff(read.len())) as u64
    }

    fn whole(&self, label: &str) -> Result<bool, StorageError> {
        let (store, values, sorted) = (self.store, self.values, self.sorted);
        let mut pass = true;
        for order in [Order::Asc, Order::Desc] {
            let answer =
                store
                    .doc()
                    .plan()
                    .read(&plan(None, order, None, VALUES + 1, label == "staged"))?;
            let mut read = Vec::with_capacity(VALUES);
            self.places(&answer, &mut read)?;
            let expected: Vec<usize> = match order {
                Order::Asc => sorted.to_vec(),
                Order::Desc => sorted.iter().rev().copied().collect(),
            };
            let apart = self.apart(&expected, &read);
            let direction = match order {
                Order::Asc => "asc",
                Order::Desc => "desc",
            };
            println!(
                "order {label} {direction}: {} rows of {}, {apart} apart",
                read.len(),
                values.len()
            );
            pass &= held(
                &format!("{label} {direction}"),
                "rows apart from Convex",
                values.len() as u64,
                apart,
            );
        }
        Ok(pass)
    }

    fn paged(&self) -> Result<bool, StorageError> {
        let (store, values, sorted) = (self.store, self.values, self.sorted);
        let (mut read, mut after, mut pages) = (Vec::with_capacity(VALUES), None, 0u64);
        loop {
            let answer = store
                .doc()
                .plan()
                .read(&plan(None, Order::Asc, after, PAGE, false))?;
            pages += 1;
            self.places(&answer, &mut read)?;
            if answer.exhausted || answer.rows.is_empty() {
                break;
            }
            after = answer.after;
        }
        let apart = self.apart(sorted, &read);
        println!(
            "order paged: {pages} pages of {PAGE}, {} rows of {}, {apart} apart",
            read.len(),
            values.len()
        );
        Ok(held(
            "paged",
            "rows apart from Convex",
            values.len() as u64,
            apart,
        ))
    }

    fn bounds(&self, pivots: &[Option<Value>], label: &str) -> Result<bool, StorageError> {
        type Admits = fn(Ordering) -> bool;
        let (store, values) = (self.store, self.values);
        let shapes: [(&str, Admits); 5] = [
            ("eq", Ordering::is_eq),
            ("gt", Ordering::is_gt),
            ("gte", Ordering::is_ge),
            ("lt", Ordering::is_lt),
            ("lte", Ordering::is_le),
        ];
        let (mut reads, mut rows, mut apart) = (0u64, 0u64, 0u64);
        for pivot in pivots {
            let column = ColValue::of(pivot.as_ref());
            for (name, admits) in shapes {
                let bound = match name {
                    "eq" => Bound::Eq {
                        value: column.clone(),
                    },
                    "gt" | "gte" => Bound::Range {
                        lower: Some(column.clone()),
                        lower_inclusive: name == "gte",
                        upper: None,
                        upper_inclusive: false,
                    },
                    _ => Bound::Range {
                        lower: None,
                        lower_inclusive: false,
                        upper: Some(column.clone()),
                        upper_inclusive: name == "lte",
                    },
                };
                let answer = store.doc().plan().read(&plan(
                    Some(vec![bound]),
                    Order::Asc,
                    None,
                    VALUES + 1,
                    label == "staged",
                ))?;
                let expected = values
                    .iter()
                    .filter(|value| admits(convex(value.as_ref(), pivot.as_ref())))
                    .count();
                reads += 1;
                rows += answer.rows.len() as u64;
                if answer.rows.len() != expected {
                    apart += 1;
                    eprintln!(
                        "order {label} bounds: {name} {pivot:?} read {} rows, Convex admits {expected}",
                        answer.rows.len()
                    );
                }
            }
        }
        println!(
            "order {label} bounds: {reads} reads at {} pivots, {rows} rows, {apart} apart",
            pivots.len()
        );
        Ok(held(
            &format!("{label} bounds"),
            "bounded reads apart from Convex",
            reads,
            apart,
        ))
    }
}

/// A drawn row's value: missing one time in sixteen, else a drawn value.
fn top(random: &mut Random) -> Option<Value> {
    (random.next() % 16 != 0).then(|| draw(random, 0))
}

fn draw(random: &mut Random, depth: u32) -> Value {
    let kinds = if depth >= 3 { 6 } else { 8 };
    match random.next() % kinds {
        0 => Value::Null,
        1 => Value::Int64(int(random)),
        2 => Value::Float64(float(random)),
        3 => Value::Boolean(random.next() & 1 == 1),
        4 => Value::String(text(random)),
        5 => Value::Bytes(bytes(random)),
        6 => Value::Array(
            (0..random.next() % 4)
                .map(|_| draw(random, depth + 1))
                .collect(),
        ),
        _ => Value::Object(
            (0..random.next() % 3)
                .map(|_| (name(random), draw(random, depth + 1)))
                .collect(),
        ),
    }
}

fn pick<T: Copy>(random: &mut Random, from: &[T]) -> T {
    let at = usize::try_from(random.next() % from.len() as u64).unwrap_or_default();
    from[at]
}

/// Every width an integer's key takes, at both its ends, and small values that tie often.
fn int(random: &mut Random) -> i64 {
    pick(
        random,
        &[
            0,
            1,
            -1,
            2,
            127,
            128,
            -128,
            -129,
            32_767,
            32_768,
            -32_768,
            -32_769,
            2_147_483_647,
            2_147_483_648,
            -2_147_483_648,
            -2_147_483_649,
            i64::MAX,
            i64::MIN,
        ],
    )
}

fn float(random: &mut Random) -> f64 {
    pick(
        random,
        &[
            0.0,
            -0.0,
            1.0,
            -1.0,
            0.5,
            -0.5,
            f64::MIN_POSITIVE,
            f64::MAX,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NAN,
            1e300,
        ],
    )
}

fn text(random: &mut Random) -> String {
    (0..random.next() % 3)
        .map(|_| pick(random, &["a", "b", "\0", "é", "\u{ffff}", "~"]))
        .collect()
}

fn bytes(random: &mut Random) -> Vec<u8> {
    (0..random.next() % 3)
        .map(|_| pick(random, &[0x00, 0x01, 0x61, 0xFE, 0xFF]))
        .collect()
}

fn name(random: &mut Random) -> String {
    pick(random, &["a", "b", "ab", "kind", "z"]).to_owned()
}
