//! A search costs what it matches and returns, never the table: its work is the postings of its
//! terms, the index's totals and the rows it returns, so a table larger in rows that hold none of
//! its terms answers at the same work; and a row's write keeps its postings in work bounded by its
//! own terms. Both are counted in engine keys (`store.work()`) on drawn rows.

#![expect(
    clippy::cast_precision_loss,
    reason = "creation times of a few thousand drawn rows"
)]

use crate::support;

use hegel::generators as gs;
use hegel::{Hegel, TestCase};
use storage::{
    DocWrite, EmbeddedStore, IndexDef, SearchSpec, StoreSchema, TableDef, TablePlacement,
};
use support::{device_options, doc_writes};
use testkit::{Dimension, Scaling, Shape, Work};

const MATCHED: [&str; 4] = ["river", "rivet", "stone", "field"];
const FILLER: [&str; 6] = ["cloud", "north", "amber", "quiet", "lemon", "pixel"];

fn schema() -> StoreSchema {
    StoreSchema {
        hash: "6".repeat(64),
        tables: vec![TableDef {
            search_indexes: vec![IndexDef {
                name: "search_body".to_owned(),
                fields: vec!["body".to_owned()],
                columns: None,
            }],
            name: "notes".to_owned(),
            placement: TablePlacement::Device,
            columns: Vec::new(),
            merge_fields: Vec::new(),
            document: None,
            indexes: Vec::new(),
        }],
    }
}

fn body(tc: &TestCase, words: &[&str]) -> String {
    let count = tc.draw(gs::integers::<usize>().min_value(1).max_value(6));
    (0..count)
        .map(|_| words[tc.draw(gs::integers::<usize>().max_value(words.len() - 1))])
        .collect::<Vec<_>>()
        .join(" ")
}

fn write(id: String, body: &str, created: f64) -> DocWrite {
    DocWrite {
        table: "notes".to_owned(),
        id,
        data: storage::testkit::data(&serde_json::json!({ "body": body }).to_string()),
        cols: Vec::new(),
        creation_time: created,
    }
}

/// A store holding `matched` and `filler` rows of drawn filler text, checkpointed into segments.
fn seeded(name: &str, matched: &[String], filler: &[String], scale: usize) -> EmbeddedStore {
    let path = storage::testkit::Scratch::path(name);
    let store = EmbeddedStore::open(path.to_str().expect("path"), "", "").expect("open");
    store.setup(&schema()).expect("setup");
    let mut rows: Vec<DocWrite> = matched
        .iter()
        .enumerate()
        .map(|(at, body)| write(format!("m{at}"), body, 1.0 + at as f64))
        .collect();
    for copy in 0..scale {
        for (at, body) in filler.iter().enumerate() {
            rows.push(write(
                format!("f{copy}_{at}"),
                body,
                10_000.0 + (copy * filler.len() + at) as f64,
            ));
        }
    }
    for chunk in rows.chunks(1_000) {
        store
            .doc()
            .commit(doc_writes(chunk.to_vec()), &device_options())
            .expect("seed");
    }
    store.maintenance().drain().expect("drain");
    store
}

/// The work of reading every result of `query`, and of writing one more row.
fn steps(store: &EmbeddedStore, query: &str, extra: &str) -> (u64, u64, usize) {
    let before = store.work();
    let read = store
        .doc()
        .search()
        .read(&SearchSpec {
            table: "notes".to_owned(),
            index: "search_body".to_owned(),
            query: query.to_owned(),
            limit: 64,
            ..SearchSpec::default()
        })
        .expect("search");
    let search = store.work() - before;
    let before = store.work();
    store
        .doc()
        .commit(
            doc_writes(vec![write("extra".to_owned(), extra, 99_999_999.0)]),
            &device_options(),
        )
        .expect("write");
    (search, store.work() - before, read.scores.len())
}

/// The drawn rows: matching bodies, cycled to the shape's `matched` rows, the filler copied
/// `copies` times, the query, and one more matching row to write.
struct Drawn {
    matched: Vec<String>,
    filler: Vec<String>,
    query: String,
    extra: String,
}

fn searched(shape: &Shape, drawn: &Drawn) -> Work {
    let matched: Vec<String> = drawn
        .matched
        .iter()
        .cycle()
        .take(shape.count("matched"))
        .cloned()
        .collect();
    let store = seeded("search", &matched, &drawn.filler, shape.count("copies"));
    let prefix = &drawn.query[..drawn.query.len().min(3)];
    let (search, write, _) = steps(&store, &drawn.query, &drawn.extra);
    let (prefixed, _, _) = steps(&store, prefix, &drawn.extra);
    Work::new()
        .with("search", search)
        .with("prefix", prefixed)
        .with("write", write)
}

#[test]
fn a_search_costs_its_matches_and_a_write_its_terms_not_the_table_as_it_scales() {
    let scaling = Scaling::new(&[
        Dimension::flat("copies", 1, 10),
        Dimension::linear("matched", 1, 40),
    ])
    .slack("search", 16)
    .slack("prefix", 16)
    .slack("write", 16);
    Hegel::new(|tc: TestCase| {
        let drawn = Drawn {
            matched: (0..tc.draw(gs::integers::<usize>().min_value(1).max_value(8)))
                .map(|_| body(&tc, &MATCHED))
                .collect(),
            filler: (0..50).map(|_| body(&tc, &FILLER)).collect(),
            query: body(&tc, &MATCHED),
            extra: body(&tc, &MATCHED),
        };
        scaling.check(&tc, &mut |shape| searched(shape, &drawn));
    })
    .settings(support::settings(5))
    .run();
}

/// A search ranks at most 1024 rows, as Convex's `MAX_CANDIDATE_REVISIONS`: a read from the
/// start that holds all 1024 says so (`capped`), since Convex fails the read that asks past the
/// 1024th whether or not more rows match, and no page reaches past them.
#[test]
fn a_search_ranks_at_most_1024_rows() {
    Hegel::new(|tc: TestCase| {
        let matched = 1_024 + tc.draw(gs::integers::<usize>().max_value(4)) - 2;
        let bodies: Vec<String> = (0..matched).map(|_| body(&tc, &MATCHED)).collect();
        let store = seeded("search_cap.db", &[], &[], 0);
        let rows: Vec<DocWrite> = bodies
            .iter()
            .enumerate()
            .map(|(at, body)| write(format!("c{at}"), &format!("{body} river"), at as f64))
            .collect();
        store
            .doc()
            .commit(doc_writes(rows), &device_options())
            .expect("seed");
        let read = store
            .doc()
            .search()
            .read(&SearchSpec {
                table: "notes".to_owned(),
                index: "search_body".to_owned(),
                query: "river".to_owned(),
                limit: usize::MAX,
                ..SearchSpec::default()
            })
            .expect("search");
        assert_eq!(read.scores.len(), matched.min(1_024));
        assert_eq!(read.capped, matched >= 1_024, "{matched} rows match");
        assert!(!read.more);
    })
    .settings(support::settings(5))
    .run();
}

fn text_schema() -> StoreSchema {
    StoreSchema {
        hash: "7".repeat(64),
        tables: vec![TableDef {
            search_indexes: vec![IndexDef {
                name: "search_body".to_owned(),
                fields: vec!["body".to_owned()],
                columns: None,
            }],
            name: "texts".to_owned(),
            placement: TablePlacement::Replicated,
            columns: Vec::new(),
            merge_fields: ["body", "note"]
                .into_iter()
                .map(|field| storage::MergeFieldDef {
                    field: field.into(),
                    kind: storage::MergeFieldKind::Text,
                    optional: false,
                    projection: None,
                    member: None,
                    shape: None,
                })
                .collect(),
            document: None,
            indexes: Vec::new(),
        }],
    }
}

/// Commits one splice of `field` of the row `t` and answers the engine keys its search indexing
/// cost.
fn splice_work(
    store: &EmbeddedStore,
    field: &str,
    index: usize,
    delete: usize,
    insert: &str,
) -> u64 {
    let at = storage::FieldAt::new("texts", "t", field);
    let operation = support::splice(store, &at, index, delete, insert);
    let before = storage::testkit::TEXT_INDEX_WORK.with(std::cell::Cell::get);
    store
        .doc()
        .commit(
            storage::WriteBatch {
                merge_ops: vec![storage::MergeOp {
                    row: storage::RowKey {
                        table: "texts".into(),
                        document_id: "t".into(),
                    },
                    field: field.into(),
                    seed: None,
                    operation,
                }],
                ..storage::WriteBatch::default()
            },
            &storage::CommitOptions::default(),
        )
        .expect("splice");
    storage::testkit::TEXT_INDEX_WORK.with(std::cell::Cell::get) - before
}

/// A store whose row `t` holds `text` in both its searched `body` and its unsearched `note`.
fn texts(name: &str, text: &str) -> EmbeddedStore {
    let path = storage::testkit::Scratch::path(name);
    let store = EmbeddedStore::open(path.to_str().expect("path"), "", "").expect("open");
    store.setup(&text_schema()).expect("setup");
    store
        .doc()
        .commit(
            storage::WriteBatch {
                doc_writes: vec![DocWrite {
                    table: "texts".into(),
                    id: "t".into(),
                    data: storage::testkit::data("{}"),
                    cols: Vec::new(),
                    creation_time: 1.0,
                }],
                fresh_ids: vec![storage::RowKey {
                    table: "texts".into(),
                    document_id: "t".into(),
                }],
                ..storage::WriteBatch::default()
            },
            &support::inserting("insert-t"),
        )
        .expect("insert");
    for field in ["body", "note"] {
        splice_work(&store, field, 0, 0, text);
    }
    store.maintenance().drain().expect("drain");
    store
}

/// Indexing an edit of a searched collaborative text costs the edit, not the text: the engine keys
/// its indexing spends stay level however many distinct words follow the edit.
#[test]
fn an_edit_of_a_searched_text_is_indexed_at_the_cost_of_the_edit_as_it_scales() {
    let scaling = Scaling::new(&[Dimension::constant("filler", 1, 3)]);
    Hegel::new(|tc: TestCase| {
        let words: Vec<&str> = (0..tc.draw(gs::integers::<usize>().min_value(20).max_value(60)))
            .map(|_| MATCHED[tc.draw(gs::integers::<usize>().max_value(MATCHED.len() - 1))])
            .collect();
        let head = words.join(" ");
        let word = tc.draw(gs::integers::<usize>().max_value(words.len() - 2));
        let at: usize = words[..word].iter().map(|word| word.len() + 1).sum();
        let (delete, insert) = if tc.draw(gs::booleans()) {
            (words[word].len() + 1, String::new())
        } else {
            (0, format!("{} ", FILLER[0]))
        };
        scaling.check(&tc, &mut |shape| {
            // Distinct words, so a longer text holds as many more terms.
            let filler: Vec<String> = (0..words.len() * shape.count("filler"))
                .map(|at| format!("{}{at}", FILLER[at % FILLER.len()]))
                .collect();
            let store = texts("search_edit", &format!("{head} {}", filler.join(" ")));
            assert_eq!(splice_work(&store, "note", at, delete, &insert), 0);
            let indexed = splice_work(&store, "body", at, delete, &insert);
            assert!(indexed > 0, "an edit of a searched text moves its index");
            Work::new().with("index", indexed)
        });
    })
    .settings(support::settings(5))
    .run();
}
