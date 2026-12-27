//! docs/spec/search/vector.yaml, Exact

use std::collections::BTreeMap;
use std::path::Path;

use storage::landing::{ReadAnswer, Reply, RowAt};
use storage::page::Request;
use storage::{
    Answered, EmbeddedStore, RunEffects, RunFinish, RunPush, RunRoom, RunStart, RunWrite,
    StorageError, StoreSchema, TableDef, TablePlacement, VectorIndexDef, VectorSpec,
};
use value::{Object, QueryKey, Time, Value, Version};

const ROWS: &str = "vectors";
const INDEX: &str = "by_embedding";
/// Most seeds keep a palette small enough to tie; every fourth crosses the wide kernels' 128-byte
/// step and leaves a tail (docs/spec/search/vector.yaml, Bound).
const fn dimensions(seed: u32) -> usize {
    if seed % 4 == 0 { 260 } else { 4 }
}
const ROOM: RunRoom = RunRoom {
    read: usize::MAX,
    written: usize::MAX,
    audience: None,
};
/// docs/spec/storage/layout.md, Tagged
const NAN: u32 = 0x7fc0_0000;

fn schema(placement: TablePlacement, dimensions: usize) -> StoreSchema {
    StoreSchema {
        hash: "0".repeat(64),
        tables: vec![std::sync::Arc::new(TableDef {
            name: ROWS.to_owned(),
            placement,
            merge_fields: Vec::new(),
            document: None,
            indexes: Vec::new(),
            search_indexes: Vec::new(),
            vector_indexes: vec![VectorIndexDef {
                name: INDEX.to_owned(),
                field: "embedding".to_owned(),
                dimensions,
                filters: vec!["tag".to_owned(), "kind".to_owned()],
            }],
            staged_vectors: Vec::new(),
            scope: None,
        })],
    }
}

struct Draw {
    state: u64,
    dimensions: usize,
}

impl Draw {
    fn next(&mut self) -> u64 {
        self.state ^= self.state << 13;
        self.state ^= self.state >> 7;
        self.state ^= self.state << 17;
        self.state
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }

    /// docs/spec/search/vector.yaml, Indexed, Order
    fn embedding(&mut self) -> Value {
        let length = if self.chance(4) {
            self.dimensions + 1
        } else {
            self.dimensions
        };
        let zero = self.chance(4);
        let wide = self.chance(4);
        Value::Array(
            (0..length)
                .map(|at| {
                    #[expect(clippy::cast_precision_loss, reason = "a small palette")]
                    let element = self.below(5) as f64 - 2.0;
                    Value::Float64(match (zero, wide && at == 0) {
                        (true, _) => 0.0,
                        (false, true) => 1e300,
                        (false, false) => element,
                    })
                })
                .collect(),
        )
    }

    fn tag(&mut self) -> Option<Value> {
        match self.below(4) {
            0 => None,
            at => Some(Value::String(
                ["a", "b", "c"][usize::try_from(at - 1).unwrap_or(0)].to_owned(),
            )),
        }
    }

    fn kind(&mut self) -> Value {
        #[expect(clippy::cast_precision_loss, reason = "a small palette")]
        Value::Float64(self.below(2) as f64 + 1.0)
    }
}

#[derive(Clone, Debug)]
struct Row {
    embedding: Value,
    tag: Option<Value>,
    kind: Value,
}

impl Row {
    fn object(&self) -> Object {
        let mut row = Object::new();
        row.insert("embedding", self.embedding.clone());
        if let Some(tag) = &self.tag {
            row.insert("tag", tag.clone());
        }
        row.insert("kind", self.kind.clone());
        row
    }
}

/// docs/spec/search/vector.yaml, Score
fn normalized(value: &Value, dimensions: usize) -> Option<Vec<f32>> {
    let items = value.as_array()?;
    if items.len() != dimensions {
        return None;
    }
    let mut vector = Vec::with_capacity(dimensions);
    for item in items {
        #[expect(clippy::cast_possible_truncation, reason = "Convex narrows to f32")]
        match item {
            Value::Float64(element) => vector.push(*element as f32),
            _ => return None,
        }
    }
    let mut squares = 0f64;
    for element in &vector {
        squares += f64::from(*element) * f64::from(*element);
    }
    #[expect(clippy::cast_possible_truncation, reason = "rounded to f32")]
    let length = squares as f32;
    if length >= f32::EPSILON {
        let root = length.sqrt();
        for element in &mut vector {
            *element /= root;
        }
    }
    Some(vector)
}

/// docs/spec/search/vector.yaml, Score
fn cosine(query: &[f32], row: &[f32]) -> f32 {
    let mut sum = 0f64;
    for (q, v) in query.iter().zip(row) {
        sum += f64::from(*q) * f64::from(*v);
    }
    #[expect(clippy::cast_possible_truncation, reason = "rounded once to f32")]
    let score = sum as f32;
    if score.is_nan() {
        f32::from_bits(NAN)
    } else {
        score
    }
}

/// docs/spec/search/vector.yaml, Filter
fn admits(row: &Row, filter: &[(String, Option<Value>)]) -> bool {
    filter.is_empty()
        || filter.iter().any(|(field, value)| match field.as_str() {
            "tag" => row.tag == *value,
            _ => Some(&row.kind) == value.as_ref(),
        })
}

/// docs/spec/search/vector.yaml, Exact, Order
fn expected(
    rows: &BTreeMap<String, Row>,
    query: &Value,
    limit: usize,
    filter: &[(String, Option<Value>)],
    dimensions: usize,
) -> Vec<(String, u32)> {
    let Some(query) = normalized(query, dimensions) else {
        return Vec::new();
    };
    let mut scored: Vec<(String, f32)> = rows
        .iter()
        .filter(|(_, row)| admits(row, filter))
        .filter_map(|(id, row)| {
            Some((
                id.clone(),
                cosine(&query, &normalized(&row.embedding, dimensions)?),
            ))
        })
        .collect();
    scored.sort_by(|left, right| {
        right
            .1
            .total_cmp(&left.1)
            .then_with(|| right.0.cmp(&left.0))
    });
    scored
        .into_iter()
        .take(limit)
        .map(|(id, score)| (id, score.to_bits()))
        .collect()
}

fn run(
    store: &EmbeddedStore,
    push: Option<&str>,
    write: &RunWrite,
    row: &[u8],
) -> Result<(), StorageError> {
    store.writes().run().start(RunStart {
        device: push.is_none(),
        args: push.map(|_| Value::Object(Object::new())),
        call: None,
        push: push.map(|mutation| RunPush {
            mutation_id: mutation.to_owned(),
            function: "vectors:put".to_owned(),
            id_paths: Vec::new(),
            schema_hash: "0".repeat(64),
            module_graph_hash: "0".repeat(64),
            handed: storage::Handed::Unnamed,
            declared: Vec::new(),
            parked: false,
        }),
    })?;
    store.writes().run().write(write, ROOM, row)?;
    store.writes().run().finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects::default(),
        changes: false,
    })?;
    Ok(())
}

fn searched(
    store: &EmbeddedStore,
    query: &Value,
    limit: usize,
    filter: &[(String, Option<Value>)],
) -> Result<Vec<(String, u32)>, StorageError> {
    let vector = query
        .as_array()
        .unwrap_or(&[])
        .iter()
        .map(|item| match item {
            #[expect(clippy::cast_possible_truncation, reason = "Convex narrows to f32")]
            Value::Float64(element) => *element as f32,
            _ => f32::NAN,
        })
        .collect();
    let hits = store.documents().vector(&VectorSpec {
        table: ROWS.to_owned(),
        index: INDEX.to_owned(),
        vector,
        limit,
        filter: filter
            .iter()
            .map(|(field, value)| (field.clone(), value.as_ref().map(Value::encode)))
            .collect(),
    })?;
    Ok(hits
        .into_iter()
        .map(|hit| (hit.id, hit.score.to_bits()))
        .collect())
}

fn filter(draw: &mut Draw) -> Vec<(String, Option<Value>)> {
    (0..draw.below(4))
        .map(|_| {
            if draw.chance(60) {
                ("tag".to_owned(), draw.tag())
            } else {
                ("kind".to_owned(), Some(draw.kind()))
            }
        })
        .collect()
}

/// docs/spec/search/cost.yaml, Write
fn wrote(
    store: &EmbeddedStore,
    draw: &mut Draw,
    rows: &mut BTreeMap<String, Row>,
    minted: &mut usize,
    pick: Option<String>,
) -> Result<(), StorageError> {
    match (draw.below(10), pick) {
        (0..=3, _) | (_, None) => {
            let id = crate::fixture::minted(ROWS, *minted);
            *minted += 1;
            let row = Row {
                embedding: draw.embedding(),
                tag: draw.tag(),
                kind: draw.kind(),
            };
            let write = RunWrite::Insert {
                table: ROWS.to_owned(),
                id: id.clone(),
                root: true,
            };
            run(store, None, &write, &Value::Object(row.object()).encode())?;
            rows.insert(id, row);
        }
        (4..=5, Some(id)) => {
            let Some(row) = rows.get_mut(&id) else {
                return Ok(());
            };
            let mut patch = Object::new();
            let mut unset = Vec::new();
            if draw.chance(50) {
                row.embedding = draw.embedding();
                patch.insert("embedding", row.embedding.clone());
            } else {
                row.tag = draw.tag();
                match &row.tag {
                    Some(tag) => {
                        patch.insert("tag", tag.clone());
                    }
                    None => unset.push("tag".to_owned()),
                }
            }
            let write = RunWrite::Patch {
                table: ROWS.to_owned(),
                id,
                unset,
                root: true,
            };
            run(store, None, &write, &Value::Object(patch).encode())?;
        }
        (6..=7, Some(id)) => {
            let row = Row {
                embedding: draw.embedding(),
                tag: draw.tag(),
                kind: draw.kind(),
            };
            let write = RunWrite::Replace {
                table: ROWS.to_owned(),
                id: id.clone(),
                root: true,
            };
            run(store, None, &write, &Value::Object(row.object()).encode())?;
            rows.insert(id, row);
        }
        (_, Some(id)) => {
            let write = RunWrite::Delete {
                table: ROWS.to_owned(),
                id: id.clone(),
                root: true,
            };
            run(store, None, &write, &[])?;
            rows.remove(&id);
        }
    }
    Ok(())
}

/// docs/spec/search/vector.yaml, Exact
fn history(dir: &Path, seed: u32) -> Result<Option<String>, StorageError> {
    let store = super::open_with(
        dir,
        &format!("twin-vectors-{seed}"),
        &schema(TablePlacement::Device, dimensions(seed)),
    )?;
    let mut draw = Draw {
        state: u64::from(seed).wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1,
        dimensions: dimensions(seed),
    };
    let mut rows: BTreeMap<String, Row> = BTreeMap::new();
    let mut minted = 0;
    for step in 0..(40 + draw.below(80)) {
        let held: Vec<String> = rows.keys().cloned().collect();
        let pick = (!held.is_empty())
            .then(|| held[usize::try_from(draw.below(held.len() as u64)).unwrap_or(0)].clone());
        wrote(&store, &mut draw, &mut rows, &mut minted, pick)?;
        for _ in 0..2 {
            let query = loop {
                let query = draw.embedding();
                if query
                    .as_array()
                    .is_some_and(|items| items.len() == draw.dimensions)
                {
                    break query;
                }
            };
            let limit = [0, 1, 3, 10, 256][usize::try_from(draw.below(5)).unwrap_or(0)];
            let filter = filter(&mut draw);
            let held = searched(&store, &query, limit, &filter)?;
            let want = expected(&rows, &query, limit, &filter, draw.dimensions);
            if held != want {
                return Ok(Some(format!(
                    "step {step}: a search of limit {limit} filtered {filter:?} answered {held:?}, \
                     the reference {want:?}"
                )));
            }
        }
    }
    Ok(None)
}

/// Lands the one page listing exactly `rows`, at version `through`.
fn landed(store: &EmbeddedStore, rows: &[(usize, Row)], through: i64) -> Result<(), StorageError> {
    let listed = rows
        .iter()
        .map(|(at, row)| {
            let mut object = row.object();
            object.insert("_creationTime", Value::Float64(1.0));
            object.insert("_id", Value::String(crate::fixture::convex_id(*at)));
            Value::Object(object)
        })
        .collect();
    let request = Request {
        path: "vectors:list".into(),
        args: Value::Object(Object::new()),
        paged: None,
    };
    store.pages().land(
        &[Reply {
            query: QueryKey::of(&request.path, &request.args, None),
            request: &request,
            answer: ReadAnswer::Result {
                text: storage::json::text(&Value::Array(listed)).into(),
                withheld: None,
                rows: (0..rows.len())
                    .map(|at| RowAt {
                        path: format!("/{at}").into(),
                        table: ROWS,
                        keys: None,
                        embedded: None,
                        units: None,
                        refs: None,
                        lineage: None,
                    })
                    .collect(),
                files: Vec::new(),
                texts: Vec::new(),
                stand: Vec::new(),
            },
        }],
        &Answered {
            through: Version::new(through),
            live: &|_| true,
            refused: &|_| false,
            switches: &|_| false,
        },
        Time::ZERO,
    )?;
    Ok(())
}

/// docs/spec/search/consistency.yaml, Committed
fn scoped(dir: &Path, seed: u32) -> Result<Option<String>, StorageError> {
    let store = super::open_with(
        dir,
        &format!("twin-vectors-scoped-{seed}"),
        &schema(TablePlacement::Replicated, dimensions(seed)),
    )?;
    let mut draw = Draw {
        state: u64::from(seed).wrapping_mul(0xD1B5_4A32_D192_ED03) | 1,
        dimensions: dimensions(seed),
    };
    let distinct = |draw: &mut Draw| Row {
        embedding: Value::Array(
            (0..draw.dimensions)
                .map(|_| {
                    #[expect(clippy::cast_precision_loss, reason = "a draw below 2^20")]
                    Value::Float64(draw.below(1 << 20) as f64 / 1024.0 - 512.0)
                })
                .collect(),
        ),
        tag: draw.tag(),
        kind: draw.kind(),
    };
    let landing: Vec<(usize, Row)> = (1..=12).map(|at| (at, distinct(&mut draw))).collect();
    landed(&store, &landing, 1)?;
    let mut rows: BTreeMap<String, Row> = landing
        .iter()
        .map(|(at, row)| (format!("landed {at}"), row.clone()))
        .collect();
    for at in 0..4 {
        let row = distinct(&mut draw);
        let write = RunWrite::Insert {
            table: ROWS.to_owned(),
            id: crate::fixture::minted(ROWS, at),
            root: true,
        };
        run(
            &store,
            Some(&format!("m{at}")),
            &write,
            &Value::Object(row.object()).encode(),
        )?;
        rows.insert(format!("pending {at}"), row);
    }
    let kept: Vec<(usize, Row)> = landing
        .iter()
        .filter(|_| draw.chance(60))
        .cloned()
        .collect();
    for (at, _) in &landing {
        if !kept.iter().any(|(held, _)| held == at) {
            rows.remove(&format!("landed {at}"));
        }
    }
    landed(&store, &kept, 2)?;
    for _ in 0..8 {
        let query = distinct(&mut draw).embedding;
        let filter = filter(&mut draw);
        let held: Vec<u32> = searched(&store, &query, 256, &filter)?
            .into_iter()
            .map(|(_, score)| score)
            .collect();
        let want: Vec<u32> = expected(&rows, &query, 256, &filter, draw.dimensions)
            .into_iter()
            .map(|(_, score)| score)
            .collect();
        if held != want {
            return Ok(Some(format!(
                "a search filtered {filter:?} over landed, pending and left rows scored {held:?}, \
                 the reference {want:?}"
            )));
        }
    }
    Ok(None)
}

/// docs/spec/search/vector.yaml, Exact
pub(super) fn seeded(seed: u32) -> Option<String> {
    let dir = std::env::temp_dir().join("device-harness/twin/vectors");
    let run = || -> Result<Option<String>, StorageError> {
        Ok(history(&dir, seed)?.or(scoped(&dir, seed)?))
    };
    run().unwrap_or_else(|error| Some(format!("the store failed: {error}")))
}
