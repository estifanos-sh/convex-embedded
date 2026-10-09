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
    // Actors drawn from one seed and maps hashed under the fixed key lay every store's chunks and
    // stretches out alike, so a gate counts the same on every run.
    merge::hash::fix(true);
    storage::testkit::actors(Some(1));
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

/// Commits one group of `field` of the row `t` inserting each `(index, text)` at its place in the
/// text as it stands, and answers the engine keys its search indexing cost.
fn inserts_work(store: &EmbeddedStore, field: &str, inserts: &[(usize, &str)]) -> u64 {
    let at = storage::FieldAt::new("texts", "t", field);
    let commands: Vec<serde_json::Value> = inserts
        .iter()
        .enumerate()
        .map(|(slot, (index, text))| {
            let read = store
                .merge()
                .materialized()
                .read(
                    &at,
                    storage::testkit::read_request(
                        &serde_json::json!({
                            "address": {"kind": "text", "ref": null},
                            "method": "locate",
                            "args": {"index": (index - 1).to_string()},
                        })
                        .to_string(),
                    )
                    .expect("a locate request"),
                )
                .expect("locate a scalar");
            let scalar: serde_json::Value =
                serde_json::from_str(&storage::testkit::read_json(&read)).expect("json");
            let id = &scalar["id"];
            serde_json::json!({
                "type": "textInsert", "slot": slot, "target": {"type": "root"},
                "anchor": {"type": "after", "ref": {"type": "externalScalar", "selector": {
                    "operationId": id["operationId"], "scalarOffset": id["scalarOffset"],
                }}},
                "text": text,
            })
        })
        .collect();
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
                    operation: storage::MergeOperation::Plan {
                        plan: storage::testkit::plan(
                            &serde_json::json!({"commands": commands, "result": {"type": "null"}})
                                .to_string(),
                        )
                        .expect("plan"),
                        group: None,
                    },
                }],
                ..storage::WriteBatch::default()
            },
            &storage::CommitOptions::default(),
        )
        .expect("inserts");
    storage::testkit::TEXT_INDEX_WORK.with(std::cell::Cell::get) - before
}

/// The letters of one piece of a long word, appended alone: as many as one text chunk weighs.
const PIECE: usize = 4_096;

/// Pieces of the long word: enough chunks that the projection groups them in several stretches.
const PIECES: usize = 100;

/// One edit at two places in one long word, far enough apart that the update regroups two
/// stretches of the text with only the word's letters between them, is indexed at the cost of the
/// edit: the stretches' contexts join across the word, and the work stays level however many
/// distinct words the rest of the text holds.
#[test]
fn an_edit_at_two_places_in_one_word_is_indexed_at_the_cost_of_the_edit_as_it_scales() {
    let scaling = Scaling::new(&[Dimension::constant("filler", 1, 3)]);
    Hegel::new(|tc: TestCase| {
        let first = tc.draw(gs::integers::<usize>().max_value(4 * PIECE));
        let last = tc.draw(
            gs::integers::<usize>()
                .min_value((PIECES - 4) * PIECE)
                .max_value(PIECES * PIECE - 1),
        );
        scaling.check(&tc, &mut |shape| {
            let filler: Vec<String> = (0..40 * shape.count("filler"))
                .map(|at| format!("{}{at}", FILLER[at % FILLER.len()]))
                .collect();
            let head = format!("{} ", filler.join(" "));
            let start = head.chars().count();
            let store = texts("search_word", &head);
            for piece in 0..PIECES {
                splice_work(&store, "body", start + piece * PIECE, 0, &"a".repeat(PIECE));
            }
            let places = [(start + first + 1, "z"), (start + last + 1, "z")];
            Work::new().with("index", inserts_work(&store, "body", &places))
        });
    })
    .settings(support::settings(2))
    .run();
}

/// An edit either side of a long word reads the text at its places, never the word between them:
/// past a term's bytes of letters no token spanning the word is indexed, so the scalars the update
/// and its indexing read stay level however long the word grows.
#[test]
fn an_edit_either_side_of_a_long_word_reads_none_of_it_as_it_scales() {
    let scaling = Scaling::new(&[Dimension::constant("word", 1, 1)]).slack("scalars", 512);
    Hegel::new(|tc: TestCase| {
        let first = tc.draw(gs::integers::<usize>().min_value(1).max_value(4));
        scaling.check(&tc, &mut |shape| {
            let store = texts("search_long", "start ");
            for piece in 0..10 * shape.count("word") {
                splice_work(&store, "body", 6 + piece * PIECE, 0, &"a".repeat(PIECE));
            }
            let end = 6 + 10 * shape.count("word") * PIECE;
            splice_work(&store, "body", end, 0, " end");
            let before = storage::testkit::TEXT_SCALARS.with(std::cell::Cell::get);
            inserts_work(&store, "body", &[(first, "x"), (end + 3, "y")]);
            let scalars = storage::testkit::TEXT_SCALARS.with(std::cell::Cell::get) - before;
            Work::new().with("scalars", u64::try_from(scalars).expect("scalars"))
        });
    })
    .settings(support::settings(1))
    .run();
}

/// Appends `count` words to `field` of the row `t`, each its own insertion, a group of up to 256
/// at a time: a text of many short runs, which the projection chunks finely.
fn words(store: &EmbeddedStore, field: &str, count: usize) {
    for group in (0..count).step_by(256) {
        let commands: Vec<serde_json::Value> = (group..count.min(group + 256))
            .map(|at| {
                serde_json::json!({
                    "type": "textInsert", "slot": at - group, "target": {"type": "root"},
                    "anchor": {"type": "end"}, "text": format!(" {}{at}", FILLER[at % FILLER.len()]),
                })
            })
            .collect();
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
                        operation: storage::MergeOperation::Plan {
                            plan: storage::testkit::plan(&serde_json::json!({"commands": commands, "result": {"type": "null"}})
                                .to_string()).expect("plan"),
                            group: None,
                        },
                    }],
                    ..storage::WriteBatch::default()
                },
                &storage::CommitOptions::default(),
            )
            .expect("words");
    }
}

/// One edit at two places with words between them reads the text at them, never what lies
/// between: the scalars the update and its indexing read stay level however many words separate
/// the places. Each case edits at places a drawn stride apart through the text's first stretches,
/// so one of its edits lands where a stretch the update regroups ends.
#[test]
fn an_edit_at_two_places_reads_the_text_at_them_not_between_them_as_it_scales() {
    // The slack covers a chunk of short runs either side, which the two places can land in or
    // beside depending on where the chunking cuts.
    let scaling = Scaling::new(&[Dimension::constant("between", 1, 1)]).slack("scalars", 512);
    Hegel::new(|tc: TestCase| {
        let stride = tc.draw(gs::integers::<usize>().min_value(97).max_value(160));
        scaling.check(&tc, &mut |shape| {
            let store = texts("search_apart", "start");
            words(&store, "body", 6_000 * shape.count("between"));
            let length = || {
                let row = store
                    .doc()
                    .read_fields("texts", "t", Some(&["body".to_owned()]))
                    .expect("read")
                    .expect("row");
                storage::json::encode(&row.document().expect("row"))["body"]
                    .as_str()
                    .expect("text")
                    .chars()
                    .count()
            };
            let mut widest = 0;
            let mut edits = 0_usize;
            for first in (1..6_000).step_by(stride) {
                edits += 1;
                let end = length();
                let before = storage::testkit::TEXT_SCALARS.with(std::cell::Cell::get);
                inserts_work(&store, "body", &[(first, "x"), (end - 2, " y")]);
                let scalars = storage::testkit::TEXT_SCALARS.with(std::cell::Cell::get) - before;
                assert!(scalars > 0, "the update reads the text at its places");
                widest = widest.max(scalars);
            }
            // The first edit landed in the opening word, and each edit split the closing word before
            // its last two letters: the words they leave are indexed as they read now.
            let last = 6_000 * shape.count("between") - 1;
            let tail = format!("{}{last}", FILLER[last % FILLER.len()]);
            let (lead, _) = tail.split_at(tail.len() - 2);
            assert!(edits > 1, "a case edits at several places");
            for word in ["sxtart".to_owned(), lead.to_owned(), "y99".to_owned()] {
                assert!(holds(&store, &word), "{word} is indexed");
            }
            Work::new().with("scalars", u64::try_from(widest).expect("scalars"))
        });
    })
    .settings(support::settings(1))
    .run();
}

/// Whether a search of the body for `word` finds the row.
fn holds(store: &EmbeddedStore, word: &str) -> bool {
    !store
        .doc()
        .search()
        .read(&SearchSpec {
            table: "texts".to_owned(),
            index: "search_body".to_owned(),
            query: word.to_owned(),
            limit: 1,
            ..SearchSpec::default()
        })
        .expect("search")
        .ids
        .is_empty()
}

static PULLED_CASE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// The hosted id of the row a pulled text belongs to.
const PULLED_ROW: &str = "j575pnjjhzf95ze91djp5v26b188xreb";
/// The lineage the pulled text's frames name.
const PULLED_LINEAGE: [u8; 32] = [0x1c; 32];

/// A page of the texts table holding the pulled row, carrying `effects` of its body.
fn pulled(effects: Vec<storage::RemoteMergeEffect>) -> storage::RemotePageWrite {
    storage::RemotePageWrite {
        subscription: "texts:pulled".into(),
        members: vec![storage::RemoteMember {
            table: "texts".into(),
            server_document_id: PULLED_ROW.into(),
        }],
        projections: vec![storage::AuthoritativeRow {
            table: "texts".into(),
            local_document_id: None,
            server_document_id: PULLED_ROW.into(),
            plain_hash: "plain".into(),
            projection_hash: "projection".into(),
            current_root_id: None,
            current_node_id: None,
            row: Some(format!(
                r#"{{"_id":"{PULLED_ROW}","_creationTime":1,"body":"","note":""}}"#
            )),
            logical_clock: Some(1.0),
            received_time: 10,
        }],
        merge: vec![storage::RemoteMergeChange {
            table: "texts".into(),
            document_id: PULLED_ROW.into(),
            field: "body".into(),
            kind: storage::MergeFieldKind::Text,
            lineage: PULLED_LINEAGE,
            checkpoint: None,
            effects,
            accepted_cursor: None,
            lazy: false,
        }],
        blobs: Vec::new(),
        received_time: 10,
        result: None,
    }
}

/// A text written by several actors, a word a group, and the effects that carry each group.
struct Written {
    engine: merge::Engine,
    counters: Vec<u64>,
    last: Option<[u8; 28]>,
    effects: usize,
}

impl Written {
    fn new() -> Self {
        Self {
            engine: merge::Engine::new(&[merge::protocol::Container {
                id: String::new(),
                kind: merge::protocol::ContainerKind::Text,
            }])
            .scoped(PULLED_LINEAGE),
            counters: Vec::new(),
            last: None,
            effects: 0,
        }
    }

    /// The effect of a group `writer` authors appending `word`.
    fn append(&mut self, writer: usize, word: &str) -> storage::RemoteMergeEffect {
        use sha2::Digest as _;
        if self.counters.len() <= writer {
            self.counters.resize(writer + 1, 0);
        }
        let actor = [u8::try_from(writer + 1).expect("writer"); 16];
        let frame = merge::encode_group(
            &merge::GroupHeader {
                lineage: PULLED_LINEAGE,
                actor,
                counter: self.counters[writer],
                context_root: self.engine.context_root(),
                witness: self.engine.context_witness(&actor),
            },
            &[merge::AuthoredOperation::TextInsert {
                container: None,
                after: self.last,
                text: word.to_owned(),
            }],
        )
        .expect("frame");
        self.counters[writer] += 1;
        let group = merge::decode_group(&frame).expect("group");
        self.engine.deliver(&group);
        let mut scalar = [0; 28];
        scalar[..24].copy_from_slice(&frame[4..28]);
        scalar[26..].copy_from_slice(
            &u16::try_from(word.chars().count() - 1)
                .expect("an offset")
                .to_be_bytes(),
        );
        self.last = Some(scalar);
        let hash = merge::bytes::hex(&sha2::Sha256::digest(&frame));
        self.effects += 1;
        storage::RemoteMergeEffect {
            learned: None,
            effect_id: format!("pulled:{hash}"),
            cursor: format!("0:{:08}", self.effects),
            payload: frame,
            hash,
        }
    }
}

/// A pulled group of a searched text is indexed at the cost of the words it writes, and a search
/// of the text costs its terms, however long the text's history and however many actors wrote it.
#[test]
fn a_pulled_group_of_a_searched_text_is_indexed_at_its_own_cost_as_it_scales() {
    let scaling = Scaling::new(&[
        Dimension::constant("writers", 2, 4),
        Dimension::constant("history", 4, 12),
    ])
    .slack("search", 8);
    Hegel::new(|tc: TestCase| {
        let word = tc.draw(gs::integers::<usize>().max_value(MATCHED.len() - 1));
        scaling.check(&tc, &mut |shape| {
            let case = PULLED_CASE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let store = EmbeddedStore::open(
                storage::testkit::Scratch::path(&format!("search_pulled_{case}"))
                    .to_str()
                    .expect("path"),
                "",
                "",
            )
            .expect("open");
            store.setup(&text_schema()).expect("setup");
            let mut text = Written::new();
            let writers = shape.count("writers");
            let effects: Vec<_> = (0..writers * shape.count("history"))
                .map(|at| text.append(at % writers, &format!(" {}{at}", FILLER[at % FILLER.len()])))
                .collect();
            store
                .remote()
                .page()
                .write(&pulled(effects))
                .expect("history");
            let before = storage::testkit::TEXT_INDEX_WORK.with(std::cell::Cell::get);
            let last = text.append(0, &format!(" {}", MATCHED[word]));
            store
                .remote()
                .page()
                .write(&pulled(vec![last]))
                .expect("a group");
            let indexed = storage::testkit::TEXT_INDEX_WORK.with(std::cell::Cell::get) - before;
            assert!(indexed > 0, "the group moves the index");
            let before = store.work();
            let found = store
                .doc()
                .search()
                .read(&SearchSpec {
                    table: "texts".to_owned(),
                    index: "search_body".to_owned(),
                    query: MATCHED[word].to_owned(),
                    limit: 8,
                    ..SearchSpec::default()
                })
                .expect("search");
            assert_eq!(found.ids.len(), 1, "the pulled word is found");
            let search = store.work() - before;
            eprintln!(
                "GATE writers={writers} history={} index={indexed} search={search}",
                shape.count("history")
            );
            Work::new().with("index", indexed).with("search", search)
        });
    })
    .settings(support::settings(6))
    .run();
}
