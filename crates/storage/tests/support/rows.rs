//! Drawn rows for the storage laws: inserts, updates and deletes of `vals` rows whose indexed
//! value spans the whole Convex value order, each document holding the value its index reads, and
//! the model of the live rows the laws read against.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use hegel::generators as gs;
use hegel::TestCase;
use storage::{Bound, ColValue, DeleteIn, DocWrite, EmbeddedStore, Order, ReadSpec, Value};

pub(crate) fn rank(value: &ColValue) -> u8 {
    match value {
        ColValue::Undefined | ColValue::PendingCommitTs => 0,
        ColValue::Null => 1,
        ColValue::Integer(_) => 2,
        ColValue::Real(_) => 3,
        ColValue::Bool(_) => 4,
        ColValue::Text(_) => 5,
    }
}

/// Convex's order over index values; a missing field reads as `Undefined`. Floats compare by
/// their total order, so -0.0 sorts before 0.0 and NaN, which the store holds as one value,
/// after infinity.
pub(crate) fn convex(left: &ColValue, right: &ColValue) -> Ordering {
    match (left, right) {
        (ColValue::Integer(a), ColValue::Integer(b)) => a.cmp(b),
        (ColValue::Real(a), ColValue::Real(b)) => a.total_cmp(b),
        (ColValue::Bool(a), ColValue::Bool(b)) => a.cmp(b),
        (ColValue::Text(a), ColValue::Text(b)) => a.cmp(b),
        _ => rank(left).cmp(&rank(right)),
    }
}

/// A drawn index value; `None` is a row whose document has no `v`.
pub(crate) fn value(tc: &TestCase) -> Option<ColValue> {
    match tc.draw(gs::integers::<u8>().max_value(6)) {
        0 => None,
        1 => Some(ColValue::Undefined),
        2 => Some(ColValue::Null),
        3 => Some(ColValue::Bool(tc.draw(gs::booleans()))),
        4 => Some(ColValue::Integer(tc.draw(gs::integers::<i64>()))),
        5 => {
            let drawn = tc.draw(gs::floats::<f64>());
            Some(ColValue::Real(if drawn.is_nan() {
                f64::NAN
            } else {
                drawn
            }))
        }
        _ => Some(ColValue::Text(
            tc.draw(
                gs::vecs(gs::sampled_from(vec!['a', 'b', 'z', '0', ' ', '_', '|'])).max_size(6),
            )
            .into_iter()
            .collect(),
        )),
    }
}

/// A row's document: the field its index reads, from which the store derives the entries an
/// update or delete replaces, and the write that set it.
pub(crate) fn document(value: Option<&ColValue>, write: u32) -> Vec<u8> {
    let mut fields = BTreeMap::from([("write".to_owned(), Value::Float64(f64::from(write)))]);
    let field = match value {
        None | Some(ColValue::Undefined | ColValue::PendingCommitTs) => None,
        Some(ColValue::Null) => Some(Value::Null),
        Some(ColValue::Bool(value)) => Some(Value::Boolean(*value)),
        Some(ColValue::Integer(value)) => Some(Value::Int64(*value)),
        Some(ColValue::Real(value)) => Some(Value::Float64(*value)),
        Some(ColValue::Text(value)) => Some(Value::String(value.clone())),
    };
    if let Some(field) = field {
        fields.insert("v".to_owned(), field);
    }
    Value::Object(fields).encode()
}

/// A live row: its value, creation time, and the write that last set it.
#[derive(Clone, Debug)]
pub(crate) struct Row {
    pub(crate) value: ColValue,
    pub(crate) created: f64,
    pub(crate) write: u32,
}

pub(crate) type Model = BTreeMap<String, Row>;

pub(crate) fn spec(bounds: Option<Vec<Bound>>, order: Order) -> ReadSpec {
    ReadSpec {
        table: "vals".into(),
        index: Some("by_v".into()),
        bounds,
        order,
        ..ReadSpec::default()
    }
}

pub(crate) fn open(path: &str) -> EmbeddedStore {
    let store = EmbeddedStore::open(path, "", "").expect("open");
    store.setup(&super::vals_schema()).expect("setup");
    store
}

/// Commits one drawn batch of inserts, updates and deletes, each row touched at most once.
pub(crate) fn commit(tc: &TestCase, store: &EmbeddedStore, model: &mut Model, next: &mut u32) {
    let mut writes = Vec::new();
    let mut deletes = Vec::new();
    let mut touched = Vec::new();
    for _ in 0..tc.draw(gs::integers::<usize>().min_value(1).max_value(6)) {
        let pick = tc.draw(gs::integers::<usize>().max_value(model.len()));
        let id = match model.keys().nth(pick).cloned() {
            Some(id) if touched.contains(&id) => continue,
            Some(id) if tc.draw(gs::booleans()) => {
                touched.push(id.clone());
                deletes.push(DeleteIn {
                    table: "vals".into(),
                    id: id.clone(),
                });
                model.remove(&id);
                continue;
            }
            Some(id) => id,
            None => format!("r{next}"),
        };
        touched.push(id.clone());
        *next += 1;
        let drawn = value(tc);
        let created = match model.get(&id) {
            Some(row) => row.created,
            None => store.clock().read().expect("clock"),
        };
        writes.push(DocWrite {
            table: "vals".into(),
            id: id.clone(),
            data: document(drawn.as_ref(), *next),
            cols: drawn
                .clone()
                .map(|value| vec![("v".to_owned(), value)])
                .unwrap_or_default(),
            creation_time: created,
        });
        model.insert(
            id,
            Row {
                value: drawn.unwrap_or(ColValue::Undefined),
                created,
                write: *next,
            },
        );
    }
    let mut batch = super::doc_writes(writes);
    batch.deletes = deletes;
    super::commit(store, batch);
}

/// The model's rows in Convex order, ties in creation order.
pub(crate) fn ordered(model: &Model) -> Vec<String> {
    let mut rows: Vec<(&String, &Row)> = model.iter().collect();
    rows.sort_by(|(_, a), (_, b)| convex(&a.value, &b.value).then(a.created.total_cmp(&b.created)));
    rows.into_iter().map(|(id, _)| id.clone()).collect()
}

pub(crate) fn read(store: &EmbeddedStore, spec: &ReadSpec, rows: usize) -> Vec<String> {
    super::doc_ids(
        &store
            .doc()
            .page()
            .read(&ReadSpec {
                page_size: Some(rows + 5),
                ..spec.clone()
            })
            .expect("read"),
    )
}
