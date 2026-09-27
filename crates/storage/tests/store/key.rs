//! key — the laws of the order-key and keyset-cursor layer over drawn histories of inserts,
//! updates and deletes of rows whose indexed value spans the whole Convex value order (a missing
//! field or undefined < null < int64 < float64 < bool < string), with reopens between them:
//!
//! - Order: an index read is the rows in Convex order of their value, ties in creation order, and
//!   the descending read is exactly its reverse.
//! - Agreement: the index, the primary read, a point read and an exact count hold the same live
//!   rows, each at its latest write.
//! - Bounds: a bounded read is exactly the rows whose value the bound admits, and its count
//!   agrees.
//! - Paging: the keyset-cursor chain at any page size reproduces the single page, each row once.
//! - Reopen: a closed store reopens to the same reads.
//!
//! Run with `--features testkit`.

use std::cmp::Ordering;

use crate::support;
use hegel::generators as gs;
use hegel::{Hegel, TestCase};
use storage::{Bound, ColValue, CountSpec, EmbeddedStore, Order, ReadSpec};
use support::rows::{commit, convex, open, ordered, read, spec, value, Model, Row};
use support::{paged_ids, parse_docs};

fn count(store: &EmbeddedStore, bounds: Option<Vec<Bound>>) -> Option<i64> {
    store
        .doc()
        .count()
        .read(&CountSpec {
            table: "vals".into(),
            index: Some("by_v".into()),
            bounds,
        })
        .expect("count")
}

/// A value near the rows: one a row holds, or a fresh draw.
fn near(tc: &TestCase, model: &Model) -> ColValue {
    let values: Vec<ColValue> = model.values().map(|row| row.value.clone()).collect();
    if !values.is_empty() && tc.draw(gs::booleans()) {
        values[tc.draw(gs::integers::<usize>().max_value(values.len() - 1))].clone()
    } else {
        value(tc).unwrap_or(ColValue::Undefined)
    }
}

/// Whether `bound` admits `value`, by the Convex order.
fn admits(bound: &Bound, value: &ColValue) -> bool {
    match bound {
        Bound::Eq { value: at } => convex(value, at) == Ordering::Equal,
        Bound::Range {
            lower,
            lower_inclusive,
            upper,
            upper_inclusive,
        } => {
            let above = lower
                .as_ref()
                .is_none_or(|lower| match convex(value, lower) {
                    Ordering::Greater => true,
                    Ordering::Equal => *lower_inclusive,
                    Ordering::Less => false,
                });
            let below = upper
                .as_ref()
                .is_none_or(|upper| match convex(value, upper) {
                    Ordering::Less => true,
                    Ordering::Equal => *upper_inclusive,
                    Ordering::Greater => false,
                });
            above && below
        }
    }
}

fn bound(tc: &TestCase, model: &Model) -> Bound {
    if tc.draw(gs::booleans()) {
        return Bound::Eq {
            value: near(tc, model),
        };
    }
    Bound::Range {
        lower: tc.draw(gs::booleans()).then(|| near(tc, model)),
        lower_inclusive: tc.draw(gs::booleans()),
        upper: tc.draw(gs::booleans()).then(|| near(tc, model)),
        upper_inclusive: tc.draw(gs::booleans()),
    }
}

/// Order and agreement against `model`.
fn agree(store: &EmbeddedStore, model: &Model) {
    let expected = ordered(model);
    let ascending = read(store, &spec(None, Order::Asc), model.len());
    assert_eq!(ascending, expected, "the index read is not in Convex order");
    let mut descending = read(store, &spec(None, Order::Desc), model.len());
    descending.reverse();
    assert_eq!(
        descending, expected,
        "the descending read is not the reverse"
    );
    let primary = store
        .doc()
        .page()
        .read(&ReadSpec {
            table: "vals".into(),
            page_size: Some(model.len() + 5),
            ..ReadSpec::default()
        })
        .expect("primary read");
    let mut created: Vec<(&String, &Row)> = model.iter().collect();
    created.sort_by(|(_, a), (_, b)| a.created.total_cmp(&b.created));
    assert_eq!(
        parse_docs(&primary)
            .iter()
            .map(|doc| (
                doc["_id"].as_str().expect("id").to_owned(),
                doc["write"].as_f64()
            ))
            .collect::<Vec<_>>(),
        created
            .iter()
            .map(|(id, row)| ((*id).clone(), Some(f64::from(row.write))))
            .collect::<Vec<_>>(),
        "the primary read disagrees with the latest writes"
    );
    assert!(store.doc().read("vals", "never").expect("read").is_none());
    for (id, row) in model {
        let held = support::read_doc(store, "vals", id).expect("a live row reads");
        assert_eq!(held["write"].as_f64(), Some(f64::from(row.write)), "{id}");
    }
    assert_eq!(
        count(store, None),
        Some(i64::try_from(model.len()).expect("rows"))
    );
}

/// Bounds and paging against `model`, with a drawn bound, order and page size.
fn page(tc: &TestCase, store: &EmbeddedStore, model: &Model) {
    let drawn = bound(tc, model);
    let order = if tc.draw(gs::booleans()) {
        Order::Desc
    } else {
        Order::Asc
    };
    let bounded = spec(Some(vec![drawn.clone()]), order);
    let mut within: Vec<String> = ordered(model)
        .into_iter()
        .filter(|id| admits(&drawn, &model[id].value))
        .collect();
    if order == Order::Desc {
        within.reverse();
    }
    assert_eq!(
        read(store, &bounded, model.len()),
        within,
        "{drawn:?} {order:?}"
    );
    if let Some(counted) = count(store, Some(vec![drawn.clone()])) {
        assert_eq!(
            counted,
            i64::try_from(within.len()).expect("rows"),
            "{drawn:?}"
        );
    }
    let size = tc.draw(gs::integers::<usize>().min_value(1).max_value(8));
    assert_eq!(
        paged_ids(store, &bounded, size),
        within,
        "page size {size} {drawn:?} {order:?}"
    );
}

#[test]
fn every_index_read_keeps_the_laws_across_drawn_writes_and_reopens() {
    Hegel::new(|tc: TestCase| {
        let path = storage::testkit::Scratch::path("key.db");
        let path = path.to_str().expect("path");
        let mut store = open(path);
        let mut model = Model::new();
        let mut next = 0;
        for _ in 0..tc.draw(gs::integers::<usize>().min_value(1).max_value(8)) {
            if !model.is_empty() && tc.draw(gs::integers::<u8>().max_value(5)) == 0 {
                store.close().expect("close");
                drop(store);
                store = open(path);
            } else {
                commit(&tc, &store, &mut model, &mut next);
            }
            agree(&store, &model);
            page(&tc, &store, &model);
        }
    })
    .settings(support::settings(300))
    .run();
}

/// Ids around the store's two id encodings: ids minted for `vals` (sixteen bytes), and named ids
/// that sort before, among and after them as text.
fn drawn_id(tc: &TestCase) -> String {
    let minted = |digits: &str| format!("vals|{digits:0<32}");
    match tc.draw(gs::integers::<u8>().max_value(9)) {
        0 => minted(""),
        1 => minted("8"),
        2 => minted("80000000000000000000000000000001"),
        3 => "vals|ffffffffffffffffffffffffffffffff".to_owned(),
        4 => "vals|".to_owned(),
        5 => "vals|8".to_owned(),
        6 => format!("{}x", minted("8")),
        7 => "vals|g".to_owned(),
        8 => "a".to_owned(),
        _ => "z".to_owned(),
    }
}

/// Law: a default-order read bounded by `_id` holds exactly the rows whose id the bound admits as
/// text, in creation order (reversed when descending), whichever encoding their ids take; its
/// keyset-cursor chain reproduces it at any page size, and its count agrees.
#[test]
fn a_default_order_read_bounded_by_id_is_the_rows_the_bound_admits() {
    Hegel::new(|tc: TestCase| {
        let path = storage::testkit::Scratch::path("key_id.db");
        let store = open(path.to_str().expect("path"));
        let mut created: Vec<(String, f64)> = Vec::new();
        for _ in 0..tc.draw(gs::integers::<usize>().min_value(1).max_value(10)) {
            let id = drawn_id(&tc);
            if created.iter().any(|(held, _)| *held == id) {
                continue;
            }
            let time = store.clock().read().expect("clock");
            support::commit(
                &store,
                support::doc_writes(vec![storage::DocWrite {
                    table: "vals".into(),
                    id: id.clone(),
                    data: support::rows::document(None, 0),
                    cols: Vec::new(),
                    creation_time: time,
                }]),
            );
            created.push((id, time));
        }
        let text = |tc: &TestCase| ColValue::Text(drawn_id(tc));
        let drawn = if tc.draw(gs::booleans()) {
            Bound::Eq { value: text(&tc) }
        } else {
            Bound::Range {
                lower: tc.draw(gs::booleans()).then(|| text(&tc)),
                lower_inclusive: tc.draw(gs::booleans()),
                upper: tc.draw(gs::booleans()).then(|| text(&tc)),
                upper_inclusive: tc.draw(gs::booleans()),
            }
        };
        let order = if tc.draw(gs::booleans()) {
            Order::Desc
        } else {
            Order::Asc
        };
        created.sort_by(|a, b| a.1.total_cmp(&b.1));
        let mut within: Vec<String> = created
            .iter()
            .filter(|(id, _)| admits(&drawn, &ColValue::Text(id.clone())))
            .map(|(id, _)| id.clone())
            .collect();
        if order == Order::Desc {
            within.reverse();
        }
        let bounded = ReadSpec {
            table: "vals".into(),
            bounds: Some(vec![drawn.clone()]),
            order,
            ..ReadSpec::default()
        };
        assert_eq!(
            read(&store, &bounded, created.len()),
            within,
            "{drawn:?} {order:?}"
        );
        let size = tc.draw(gs::integers::<usize>().min_value(1).max_value(4));
        assert_eq!(
            paged_ids(&store, &bounded, size),
            within,
            "page size {size} {drawn:?} {order:?}"
        );
        let counted = store
            .doc()
            .count()
            .read(&CountSpec {
                table: "vals".into(),
                index: None,
                bounds: Some(vec![drawn.clone()]),
            })
            .expect("count");
        assert_eq!(
            counted,
            Some(i64::try_from(within.len()).expect("rows")),
            "{drawn:?}"
        );
    })
    .settings(support::settings(300))
    .run();
}
