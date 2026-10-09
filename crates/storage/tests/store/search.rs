//! A search index answers as Convex's text search (convex-backend `crates/search`) reads its
//! rows. A field's tokens are its runs of alphanumeric characters shorter than 32 UTF-8 bytes, each
//! character lowercased alone. A query keeps its first 16 tokens: each scores the term it spells at
//! full weight, and the last also scores, at half weight, the smallest terms in byte order it
//! prefixes, until the exact, filter and prefixed terms number 64. A row matches when it holds a
//! scored term and every equality filter holds; the matches rank by Tantivy's `f32` BM25 (k1 1.2,
//! b 0.75, the length a one-byte field norm keeps) over the index's rows, summed over the terms in
//! byte order, then the newer row, then the greater internal id. Rows are drawn as word lists
//! rendered with drawn case and separators; the index is kept by every write, delete and reopen, a
//! mutation's staged rows read as they would once committed, and pages chained past each last key
//! tile the answer.

#![expect(
    clippy::cast_precision_loss,
    reason = "the model converts counts to f32 as Tantivy does"
)]

use std::collections::{BTreeMap, BTreeSet};

use crate::support;

use hegel::generators as gs;
use hegel::{Hegel, TestCase};
use storage::{
    DeleteIn, DocWrite, EmbeddedStore, IndexDef, SearchKey, SearchRow, SearchSpec, StoreSchema,
    TableDef, TablePlacement,
};
use support::{device_options, doc_writes};

const VOCABULARY: [&str; 15] = [
    "ant",
    "anchor",
    "and",
    "bee",
    "beetle",
    "cat",
    "category",
    "do",
    "dog",
    "émile",
    "λόγος",
    "straße",
    "x9",
    "abcdefghijabcdefghijabcdefghija",
    "abcdefghijabcdefghijabcdefghijab",
];
const SEPARATORS: [&str; 7] = [" ", ", ", "-", ".", "  ", "/", "_"];
const TEAMS: [&str; 2] = ["red", "blue"];
const ALPHABET: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";

fn schema() -> StoreSchema {
    StoreSchema {
        hash: "5".repeat(64),
        tables: vec![TableDef {
            search_indexes: vec![
                IndexDef {
                    name: "search_body".to_owned(),
                    fields: vec!["body".to_owned(), "team".to_owned()],
                    columns: None,
                },
                IndexDef {
                    name: "search_team".to_owned(),
                    fields: vec!["team".to_owned()],
                    columns: None,
                },
            ],
            name: "notes".to_owned(),
            placement: TablePlacement::Device,
            columns: Vec::new(),
            merge_fields: Vec::new(),
            document: None,
            indexes: Vec::new(),
        }],
    }
}

/// A token as the analyzer keeps it: `None` at 32 bytes or more, else each character lowercased.
fn term(rendered: &str) -> Option<String> {
    (rendered.len() < 32).then(|| rendered.chars().flat_map(char::to_lowercase).collect())
}

#[derive(Clone, Debug)]
struct Row {
    /// Each word as the field renders it.
    words: Vec<String>,
    team: Option<&'static str>,
    created: f64,
}

impl Row {
    fn terms(&self) -> Vec<String> {
        self.words.iter().filter_map(|word| term(word)).collect()
    }
}

type Model = BTreeMap<String, Row>;

/// A drawn change to one row: its id, the row written (`None` once deleted), and its data.
type Change = (String, Option<Row>, storage::Value);

fn cased(tc: &TestCase, word: &str) -> String {
    match tc.draw(gs::integers::<u8>().max_value(2)) {
        0 => word.to_owned(),
        1 => word.to_uppercase(),
        _ => {
            let mut chars = word.chars();
            chars.next().map_or_else(String::new, |first| {
                first.to_uppercase().chain(chars).collect()
            })
        }
    }
}

fn render(tc: &TestCase, words: &[String]) -> String {
    let mut text = String::new();
    if tc.draw(gs::booleans()) {
        text.push_str(SEPARATORS[tc.draw(gs::integers::<usize>().max_value(SEPARATORS.len() - 1))]);
    }
    for (at, word) in words.iter().enumerate() {
        if at > 0 {
            text.push_str(
                SEPARATORS[tc.draw(gs::integers::<usize>().max_value(SEPARATORS.len() - 1))],
            );
        }
        text.push_str(word);
    }
    text
}

fn word(tc: &TestCase) -> String {
    if tc.draw(gs::integers::<u8>().max_value(3)) == 0 {
        // A family of terms sharing the prefix `q`, enough to reach the 64-term cap.
        return format!("q{}", tc.draw(gs::integers::<u8>().max_value(90)));
    }
    cased(
        tc,
        VOCABULARY[tc.draw(gs::integers::<usize>().max_value(VOCABULARY.len() - 1))],
    )
}

fn team(tc: &TestCase) -> Option<&'static str> {
    match tc.draw(gs::integers::<u8>().max_value(2)) {
        0 => None,
        at => Some(TEAMS[usize::from(at - 1)]),
    }
}

fn row(tc: &TestCase, created: f64) -> Row {
    let count = tc.draw(gs::integers::<usize>().max_value(6));
    Row {
        words: (0..count).map(|_| word(tc)).collect(),
        team: team(tc),
        created,
    }
}

fn data(tc: &TestCase, row: &Row) -> storage::Value {
    let mut object = serde_json::Map::new();
    object.insert(
        "body".to_owned(),
        serde_json::Value::String(render(tc, &row.words)),
    );
    if let Some(team) = row.team {
        object.insert(
            "team".to_owned(),
            serde_json::Value::String(team.to_owned()),
        );
    }
    storage::testkit::data(&serde_json::Value::Object(object).to_string())
}

/// A deployment id: base32 of a table number, sixteen internal id bytes and a two-byte footer.
fn hosted(internal: [u8; 16]) -> String {
    let mut bytes = vec![7u8];
    bytes.extend_from_slice(&internal);
    bytes.extend_from_slice(&[0x5a, 0xa5]);
    let (mut out, mut acc, mut bits) = (String::new(), 0u32, 0u32);
    for byte in bytes {
        acc = (acc << 8) | u32::from(byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(char::from(ALPHABET[((acc >> bits) & 31) as usize]));
        }
    }
    if bits > 0 {
        out.push(char::from(ALPHABET[((acc << (5 - bits)) & 31) as usize]));
    }
    out
}

/// A drawn id and its tiebreak key: a deployment id by its internal id, any other after none.
fn id(tc: &TestCase, next: &mut u32, keys: &mut BTreeMap<String, Tiebreak>) -> String {
    *next += 1;
    let (id, key) = match tc.draw(gs::integers::<u8>().max_value(2)) {
        0 => {
            let id = format!("notes|{:032x}", u64::from(*next).wrapping_mul(0x9e37_79b9));
            (id.clone(), Tiebreak::Local(id))
        }
        1 => {
            let id = format!("n{next}");
            (id.clone(), Tiebreak::Local(id))
        }
        _ => {
            let mut internal = [0u8; 16];
            internal[0] = tc.draw(gs::integers::<u8>().max_value(3));
            internal[1..5].copy_from_slice(&next.to_be_bytes());
            (hosted(internal), Tiebreak::Hosted(internal))
        }
    };
    keys.insert(id.clone(), key);
    id
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Tiebreak {
    Local(String),
    Hosted([u8; 16]),
}

/// A query's equality filter on `team`: none, or the team a row holds (`None` for none).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Filter {
    Any,
    Team(Option<&'static str>),
}

/// A drawn query: its rendered text, the words it renders, and its filter.
struct Query {
    text: String,
    words: Vec<String>,
    team: Filter,
}

fn query(tc: &TestCase) -> Query {
    let count = tc.draw(gs::integers::<usize>().min_value(1).max_value(18));
    let mut words: Vec<String> = (0..count).map(|_| word(tc)).collect();
    if tc.draw(gs::booleans()) {
        if let Some(last) = words.last_mut() {
            let keep = tc.draw(
                gs::integers::<usize>()
                    .min_value(1)
                    .max_value(last.chars().count()),
            );
            *last = last.chars().take(keep).collect();
        }
    }
    Query {
        text: render(tc, &words),
        words,
        team: if tc.draw(gs::booleans()) {
            Filter::Team(team(tc))
        } else {
            Filter::Any
        },
    }
}

/// The length a one-byte field norm keeps of `length` tokens (Tantivy `fieldnorm/code.rs`).
fn fieldnorm(length: usize) -> f32 {
    let decode = |id: u32| {
        if id < 24 {
            return id;
        }
        let (bits, shift) = ((id - 24) & 7, (id - 24) >> 3);
        24 + if shift == 0 {
            bits
        } else {
            (bits | 8) << (shift - 1)
        }
    };
    let length = u32::try_from(length).expect("length");
    (0..256)
        .map(decode)
        .filter(|norm| *norm <= length)
        .max()
        .expect("norm") as f32
}

/// The ranked answer the laws give `query` over `model`: ids with scores.
fn expected(model: &Model, keys: &BTreeMap<String, Tiebreak>, query: &Query) -> Vec<(String, f32)> {
    let tokens: Vec<String> = query
        .words
        .iter()
        .filter_map(|word| term(word))
        .take(16)
        .collect();
    let Some(prefix) = tokens.last().cloned() else {
        return Vec::new();
    };
    let rows: Vec<(&String, &Row, Vec<String>)> = model
        .iter()
        .map(|(id, row)| (id, row, row.terms()))
        .collect();
    let live: BTreeSet<&String> = rows.iter().flat_map(|(_, _, terms)| terms).collect();
    let exact: BTreeSet<&String> = tokens.iter().filter(|token| live.contains(token)).collect();
    let filters = usize::from(query.team != Filter::Any);
    let mut scored: BTreeMap<&String, bool> = exact.iter().map(|term| (*term, true)).collect();
    for term in live
        .iter()
        .filter(|term| {
            term.len() > prefix.len() && term.starts_with(&prefix) && !tokens.contains(term)
        })
        .take(64 - exact.len() - filters)
    {
        scored.insert(term, false);
    }
    let count = rows.len() as f32;
    let average = rows.iter().map(|(_, _, terms)| terms.len()).sum::<usize>() as f32 / count;
    let mut ranked: Vec<(String, f32, f64)> = rows
        .iter()
        .filter(|(_, row, _)| match query.team {
            Filter::Any => true,
            Filter::Team(team) => team == row.team,
        })
        .filter_map(|(id, row, terms)| {
            let mut score = 0.0f32;
            let mut matched = false;
            for (term, exact) in &scored {
                let tf = terms.iter().filter(|held| held == term).count() as f32;
                if tf == 0.0 {
                    continue;
                }
                matched = true;
                let held = rows
                    .iter()
                    .filter(|(_, _, other)| other.contains(term))
                    .count() as f32;
                let idf = (1.0 + (count - held + 0.5) / (held + 0.5)).ln();
                let weight = idf * (1.0 + 1.2) * if *exact { 1.0 } else { 0.5 };
                let norm = 1.2 * (1.0 - 0.75 + 0.75 * fieldnorm(terms.len()) / average);
                score += weight * (tf / (tf + norm));
            }
            matched.then(|| ((*id).clone(), score, row.created))
        })
        .collect();
    ranked.sort_by(|left, right| {
        right
            .1
            .total_cmp(&left.1)
            .then_with(|| right.2.total_cmp(&left.2))
            .then_with(|| keys[&right.0].cmp(&keys[&left.0]))
    });
    ranked
        .into_iter()
        .take(1024)
        .map(|(id, score, _)| (id, score))
        .collect()
}

fn spec(
    query: &Query,
    after: Option<SearchKey>,
    limit: usize,
    staged: (Vec<SearchRow>, Vec<String>),
) -> SearchSpec {
    SearchSpec {
        table: "notes".to_owned(),
        index: "search_body".to_owned(),
        query: query.text.clone(),
        filters: match query.team {
            Filter::Any => Vec::new(),
            Filter::Team(_) => vec!["team".to_owned()],
        },
        filter_values: match query.team {
            Filter::Team(Some(team)) => Some(storage::testkit::data(
                &serde_json::json!({ "f0": team }).to_string(),
            )),
            _ => None,
        },
        after,
        limit,
        merge: None,
        staged: staged.0,
        deleted: staged.1,
    }
}

/// The ranked ids with their scores and, for a stored row, its creation time (a staged row's is
/// its caller's, read as NaN here).
fn answer(store: &EmbeddedStore, spec: &SearchSpec) -> (Vec<(String, f64, f64)>, bool) {
    let read = store.doc().search().read(spec).expect("search");
    let docs = support::parse_docs(&read.page);
    assert_eq!(read.ids.len(), read.scores.len());
    let created: BTreeMap<&str, f64> = docs
        .iter()
        .map(|doc| {
            (
                doc["_id"].as_str().expect("id"),
                doc["_creationTime"].as_f64().expect("creation time"),
            )
        })
        .collect();
    let staged: Vec<&str> = spec.staged.iter().map(|row| row.id.as_str()).collect();
    let stored: Vec<&str> = read
        .ids
        .iter()
        .map(String::as_str)
        .filter(|id| !staged.contains(id))
        .collect();
    assert_eq!(
        docs.iter()
            .map(|doc| doc["_id"].as_str().expect("id"))
            .collect::<Vec<_>>(),
        stored,
        "the page holds the stored rows among the ids, in their order"
    );
    (
        read.ids
            .iter()
            .zip(&read.scores)
            .map(|(id, score)| {
                (
                    id.clone(),
                    *score,
                    created.get(id.as_str()).copied().unwrap_or(f64::NAN),
                )
            })
            .collect(),
        read.more,
    )
}

fn agree(found: &[(String, f64, f64)], expected: &[(String, f32)], context: &str) {
    assert_eq!(
        found
            .iter()
            .map(|(id, _, _)| id.as_str())
            .collect::<Vec<_>>(),
        expected
            .iter()
            .map(|(id, _)| id.as_str())
            .collect::<Vec<_>>(),
        "{context}"
    );
    for ((id, score, _), (_, want)) in found.iter().zip(expected) {
        assert_eq!(
            score.to_bits(),
            f64::from(*want).to_bits(),
            "{id}: score {score} but the law gives {want} ({context})"
        );
    }
}

/// Every page chained past the last key of the one before, at a drawn size.
fn paged(store: &EmbeddedStore, query: &Query, size: usize) -> Vec<(String, f64, f64)> {
    let mut out = Vec::new();
    let mut after = None;
    loop {
        let (page, more) = answer(
            store,
            &spec(query, after.clone(), size, (Vec::new(), Vec::new())),
        );
        assert!(page.len() <= size);
        let last = page.last().cloned();
        out.extend(page);
        match (more, last) {
            (true, Some((last_id, last_score, last_created))) => {
                after = Some(SearchKey {
                    score: last_score,
                    creation_time: last_created,
                    id: last_id,
                });
            }
            (false, _) => return out,
            (true, None) => panic!("a page promised more but held nothing"),
        }
    }
}

fn open(path: &str) -> EmbeddedStore {
    let store = EmbeddedStore::open(path, "", "").expect("open");
    store.setup(&schema()).expect("setup");
    store
}

/// Draws a batch of writes and deletes over `model`, applied to `next` as the laws say.
fn batch(
    tc: &TestCase,
    model: &Model,
    keys: &mut BTreeMap<String, Tiebreak>,
    counter: &mut u32,
    clock: &mut f64,
) -> (Vec<Change>, Model) {
    let mut next = model.clone();
    let mut changes = Vec::new();
    for _ in 0..tc.draw(gs::integers::<usize>().min_value(1).max_value(4)) {
        let held: Vec<String> = next.keys().cloned().collect();
        let choice = tc.draw(gs::integers::<u8>().max_value(3));
        if held.is_empty() || choice < 2 {
            *clock += 1.0;
            let row = row(tc, *clock);
            let bytes = data(tc, &row);
            let id = id(tc, counter, keys);
            next.insert(id.clone(), row.clone());
            changes.push((id, Some(row), bytes));
            continue;
        }
        let id = held[tc.draw(gs::integers::<usize>().max_value(held.len() - 1))].clone();
        if choice == 2 {
            // A row created offline takes the deployment's creation time once its push applies,
            // its data unchanged; any other update keeps the creation time.
            let row = if tc.draw(gs::booleans()) {
                *clock += 1.0;
                Row {
                    created: *clock,
                    ..next[&id].clone()
                }
            } else {
                row(tc, next[&id].created)
            };
            let bytes = data(tc, &row);
            next.insert(id.clone(), row.clone());
            changes.push((id, Some(row), bytes));
        } else {
            next.remove(&id);
            changes.push((id, None, storage::Value::Null));
        }
    }
    (changes, next)
}

fn commit(store: &EmbeddedStore, changes: &[Change]) {
    let mut last: BTreeMap<&str, (Option<&Row>, &storage::Value)> = BTreeMap::new();
    for (id, row, bytes) in changes {
        last.insert(id, (row.as_ref(), bytes));
    }
    let mut writes = doc_writes(Vec::new());
    for (id, (row, bytes)) in last {
        match row {
            Some(row) => writes.doc_writes.push(DocWrite {
                table: "notes".to_owned(),
                id: id.to_owned(),
                data: bytes.clone(),
                cols: Vec::new(),
                creation_time: row.created,
            }),
            None => writes.deletes.push(DeleteIn {
                table: "notes".to_owned(),
                id: id.to_owned(),
            }),
        }
    }
    store
        .doc()
        .commit(writes, &device_options())
        .expect("commit");
}

fn staged(changes: &[Change]) -> (Vec<SearchRow>, Vec<String>) {
    let mut last: BTreeMap<&str, (Option<&Row>, &storage::Value)> = BTreeMap::new();
    for (id, row, bytes) in changes {
        last.insert(id, (row.as_ref(), bytes));
    }
    let (mut rows, mut deleted) = (Vec::new(), Vec::new());
    for (id, (row, bytes)) in last {
        match row {
            Some(row) => rows.push(SearchRow {
                id: id.to_owned(),
                creation_time: row.created,
                fields: bytes.clone(),
            }),
            None => deleted.push(id.to_owned()),
        }
    }
    (rows, deleted)
}

#[test]
fn a_search_answers_as_the_laws_rank_the_rows_across_drawn_writes_and_reopens() {
    Hegel::new(|tc: TestCase| {
        let path = storage::testkit::Scratch::path("search.db");
        let path = path.to_str().expect("path");
        let mut store = open(path);
        let mut model = Model::new();
        let (mut counter, mut clock) = (0u32, 1_000.0);
        let mut keys = BTreeMap::new();
        for _ in 0..tc.draw(gs::integers::<usize>().min_value(1).max_value(6)) {
            match tc.draw(gs::integers::<u8>().max_value(7)) {
                0 => {
                    store.close().expect("close");
                    drop(store);
                    store = open(path);
                }
                1 => {
                    store.maintenance().drain().expect("drain");
                }
                2 => {
                    let (changes, next) = batch(&tc, &model, &mut keys, &mut counter, &mut clock);
                    let query = query(&tc);
                    let (overlaid, _) =
                        answer(&store, &spec(&query, None, usize::MAX, staged(&changes)));
                    commit(&store, &changes);
                    model = next;
                    agree(
                        &overlaid,
                        &expected(&model, &keys, &query),
                        "staged rows read as committed",
                    );
                }
                _ => {
                    let (changes, next) = batch(&tc, &model, &mut keys, &mut counter, &mut clock);
                    commit(&store, &changes);
                    model = next;
                }
            }
            let query = query(&tc);
            let want = expected(&model, &keys, &query);
            let (found, more) = answer(
                &store,
                &spec(&query, None, usize::MAX, (Vec::new(), Vec::new())),
            );
            assert!(!more);
            agree(&found, &want, &query.text);
            for (id, _, created) in &found {
                assert_eq!(
                    created.to_bits(),
                    model[id].created.to_bits(),
                    "{id} reads its current creation time"
                );
            }
            // A second index of the table keeps its own postings and totals.
            let team = TEAMS[tc.draw(gs::integers::<usize>().max_value(TEAMS.len() - 1))];
            let (teamed, _) = answer(
                &store,
                &SearchSpec {
                    index: "search_team".to_owned(),
                    query: team.to_owned(),
                    filters: Vec::new(),
                    ..spec(&query, None, usize::MAX, (Vec::new(), Vec::new()))
                },
            );
            let mut teamed: Vec<String> = teamed.into_iter().map(|(id, _, _)| id).collect();
            teamed.sort_unstable();
            let held: Vec<&String> = model
                .iter()
                .filter(|(_, row)| row.team == Some(team))
                .map(|(id, _)| id)
                .collect();
            assert_eq!(
                teamed.iter().collect::<Vec<_>>(),
                held,
                "search_team {team}"
            );
            let size = tc.draw(gs::integers::<usize>().min_value(1).max_value(4));
            agree(
                &paged(&store, &query, size),
                &want,
                "pages chained past each last key",
            );
        }
    })
    .settings(support::settings(300))
    .run();
}

// Shrunk from the parity property against a private backend: `ant` is spelled by a token, so it
// scores once at full weight though the prefix `a` covers it, and `anchor`, rarer, only at half.
#[test]
fn a_spelled_term_scores_once_and_a_prefixed_one_at_half_weight() {
    let path = storage::testkit::Scratch::path("search_pinned.db");
    let store = open(path.to_str().expect("path"));
    let rows = ["anchor", "ant ant", "ant"];
    let writes = rows
        .iter()
        .enumerate()
        .map(|(at, body)| DocWrite {
            table: "notes".to_owned(),
            id: format!("n{at}"),
            data: storage::testkit::data(&serde_json::json!({ "body": body }).to_string()),
            cols: Vec::new(),
            creation_time: 1.0 + at as f64,
        })
        .collect();
    store
        .doc()
        .commit(doc_writes(writes), &device_options())
        .expect("commit");
    let query = Query {
        text: "ant a".to_owned(),
        words: vec!["ant".to_owned(), "a".to_owned()],
        team: Filter::Any,
    };
    let (found, _) = answer(
        &store,
        &spec(&query, None, usize::MAX, (Vec::new(), Vec::new())),
    );
    assert_eq!(
        found
            .iter()
            .map(|(id, _, _)| id.as_str())
            .collect::<Vec<_>>(),
        ["n1", "n0", "n2"]
    );
}

/// With more terms under the last token than the cap leaves room for, the smallest in byte order
/// are scored, after the spelled and filter terms, and a row holding only later ones never
/// matches.
#[test]
fn a_prefix_scores_the_smallest_terms_up_to_the_cap() {
    Hegel::new(|tc: TestCase| {
        let path = storage::testkit::Scratch::path("search_cap_terms.db");
        let store = open(path.to_str().expect("path"));
        let mut keys = BTreeMap::new();
        let mut model = Model::new();
        let mut counter = 0u32;
        let terms = tc.draw(gs::integers::<u8>().min_value(40).max_value(90));
        let mut changes = Vec::new();
        for at in 0..terms {
            let mut words = vec![format!("q{at}")];
            words.extend((0..tc.draw(gs::integers::<usize>().max_value(2))).map(|_| word(&tc)));
            let row = Row {
                words,
                team: team(&tc),
                created: f64::from(at),
            };
            let bytes = data(&tc, &row);
            let id = id(&tc, &mut counter, &mut keys);
            model.insert(id.clone(), row.clone());
            changes.push((id, Some(row), bytes));
        }
        commit(&store, &changes);
        let mut words: Vec<String> = (0..tc.draw(gs::integers::<usize>().max_value(3)))
            .map(|_| word(&tc))
            .collect();
        words.push(if tc.draw(gs::booleans()) { "q" } else { "Q" }.to_owned());
        let query = Query {
            text: render(&tc, &words),
            words,
            team: if tc.draw(gs::booleans()) {
                Filter::Team(team(&tc))
            } else {
                Filter::Any
            },
        };
        let (found, _) = answer(
            &store,
            &spec(&query, None, usize::MAX, (Vec::new(), Vec::new())),
        );
        agree(&found, &expected(&model, &keys, &query), &query.text);
    })
    .settings(support::settings(100))
    .run();
}

fn text_schema() -> StoreSchema {
    StoreSchema {
        hash: "6".repeat(64),
        tables: vec![TableDef {
            search_indexes: vec![
                IndexDef {
                    name: "search_body".to_owned(),
                    fields: vec!["body".to_owned(), "team".to_owned()],
                    columns: None,
                },
                IndexDef {
                    name: "search_team".to_owned(),
                    fields: vec!["team".to_owned()],
                    columns: None,
                },
                IndexDef {
                    name: "search_title".to_owned(),
                    fields: vec!["title".to_owned()],
                    columns: None,
                },
            ],
            name: "notes".to_owned(),
            placement: TablePlacement::Replicated,
            columns: Vec::new(),
            merge_fields: ["body", "title"]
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

fn row_key(id: &str) -> storage::RowKey {
    storage::RowKey {
        table: "notes".into(),
        document_id: id.into(),
    }
}

fn team_data(team: Option<&str>) -> storage::Value {
    storage::testkit::data(
        &team.map_or_else(|| "{}".to_owned(), |team| format!(r#"{{"team":"{team}"}}"#)),
    )
}

/// A splice of the collaborative body of `id`, committed alone.
fn splice_body(store: &EmbeddedStore, id: &str, index: usize, delete: usize, insert: &str) {
    let at = storage::FieldAt::new("notes", id, "body");
    let operation = support::splice(store, &at, index, delete, insert);
    store
        .doc()
        .commit(
            storage::WriteBatch {
                merge_ops: vec![storage::MergeOp {
                    row: row_key(id),
                    field: "body".into(),
                    seed: None,
                    operation,
                }],
                ..storage::WriteBatch::default()
            },
            &storage::CommitOptions::default(),
        )
        .expect("splice");
}

/// Inserts or retracts one drawn word of the body of `id`, as a splice at its scalar offset.
fn edit_words(tc: &TestCase, store: &EmbeddedStore, id: &str, words: &mut Vec<String>) {
    let offset = |words: &[String], at: usize| -> usize {
        words[..at]
            .iter()
            .map(|word| word.chars().count() + 1)
            .sum()
    };
    if !words.is_empty() && tc.draw(gs::booleans()) {
        let at = tc.draw(gs::integers::<usize>().max_value(words.len() - 1));
        let width = words[at].chars().count();
        let (index, delete) = match (words.len(), at + 1 == words.len()) {
            (1, _) => (0, width),
            (_, true) => (offset(words, at) - 1, width + 1),
            _ => (offset(words, at), width + 1),
        };
        words.remove(at);
        splice_body(store, id, index, delete, "");
    } else {
        let word =
            VOCABULARY[tc.draw(gs::integers::<usize>().max_value(VOCABULARY.len() - 1))].to_owned();
        let at = tc.draw(gs::integers::<usize>().max_value(words.len()));
        let (index, text) = match (words.is_empty(), at == words.len()) {
            (true, _) => (0, word.clone()),
            (false, true) => (offset(words, at) - 1, format!(" {word}")),
            _ => (offset(words, at), format!("{word} ")),
        };
        words.insert(at, word);
        splice_body(store, id, index, 0, &text);
    }
}

/// A search index over a collaborative text answers by its rendered text: each drawn edit
/// (a word inserted or retracted at a drawn place) is indexed in the commit that lands it, a
/// write of the row's other fields keeps the text's terms and moves its filter values, and a
/// reopened store answers the same.
#[test]
fn a_search_over_a_collaborative_text_answers_by_its_rendered_text() {
    Hegel::new(|tc: TestCase| {
        let path = storage::testkit::Scratch::path("search_text.db");
        let path = path.to_str().expect("path");
        let open_text = || {
            let store = EmbeddedStore::open(path, "", "").expect("open");
            store.setup(&text_schema()).expect("setup");
            store
        };
        let mut store = open_text();
        let mut model = Model::new();
        let mut keys = BTreeMap::new();
        let mut clock = 1_000.0;
        for step in 0..tc.draw(gs::integers::<usize>().min_value(1).max_value(10)) {
            let held: Vec<String> = model.keys().cloned().collect();
            match tc.draw(gs::integers::<u8>().max_value(5)) {
                0 => {
                    store.close().expect("close");
                    drop(store);
                    store = open_text();
                }
                1 => {
                    clock += 1.0;
                    let id = format!("t{step}");
                    let row = Row {
                        words: Vec::new(),
                        team: team(&tc),
                        created: clock,
                    };
                    store
                        .doc()
                        .commit(
                            storage::WriteBatch {
                                doc_writes: vec![DocWrite {
                                    table: "notes".into(),
                                    id: id.clone(),
                                    data: team_data(row.team),
                                    cols: Vec::new(),
                                    creation_time: clock,
                                }],
                                fresh_ids: vec![row_key(&id)],
                                ..storage::WriteBatch::default()
                            },
                            &support::inserting(format!("insert-{id}")),
                        )
                        .expect("insert");
                    keys.insert(id.clone(), Tiebreak::Local(id.clone()));
                    model.insert(id, row);
                }
                2 if !held.is_empty() => {
                    let id = &held[tc.draw(gs::integers::<usize>().max_value(held.len() - 1))];
                    let team = team(&tc);
                    let row = model.get_mut(id).expect("row");
                    row.team = team;
                    store
                        .doc()
                        .commit(
                            doc_writes(vec![DocWrite {
                                table: "notes".into(),
                                id: id.clone(),
                                data: team_data(team),
                                cols: Vec::new(),
                                creation_time: row.created,
                            }]),
                            &support::inserting(format!("write-{id}-{step}")),
                        )
                        .expect("write the row");
                }
                _ if !held.is_empty() => {
                    let id = &held[tc.draw(gs::integers::<usize>().max_value(held.len() - 1))];
                    edit_words(&tc, &store, id, &mut model.get_mut(id).expect("row").words);
                }
                _ => {}
            }
            let query = query(&tc);
            let (found, _) = answer(
                &store,
                &spec(&query, None, usize::MAX, (Vec::new(), Vec::new())),
            );
            agree(&found, &expected(&model, &keys, &query), &query.text);
            // An index over another field of the same rows, plain or a never-edited collaborative
            // text, holds none of the body's terms.
            for other in ["search_team", "search_title"] {
                let (held, _) = answer(
                    &store,
                    &SearchSpec {
                        index: other.to_owned(),
                        filters: Vec::new(),
                        ..spec(&query, None, usize::MAX, (Vec::new(), Vec::new()))
                    },
                );
                assert!(held.is_empty(), "{other} {}: {held:?}", query.text);
            }
        }
    })
    .settings(support::settings(100))
    .run();
}

/// Rows longer than the field norm's exact range rank by the length it keeps: a drawn field of up
/// to 400 tokens scores at its token count rounded down to what one byte encodes.
#[test]
fn a_long_field_scores_at_the_length_its_field_norm_keeps() {
    Hegel::new(|tc: TestCase| {
        let path = storage::testkit::Scratch::path("search_long.db");
        let store = open(path.to_str().expect("path"));
        let mut keys = BTreeMap::new();
        let mut model = Model::new();
        let mut counter = 0u32;
        let mut changes = Vec::new();
        for at in 0..tc.draw(gs::integers::<u32>().min_value(2).max_value(6)) {
            let count = tc.draw(gs::integers::<usize>().min_value(1).max_value(400));
            let row = Row {
                words: (0..count).map(|_| word(&tc)).collect(),
                team: team(&tc),
                created: f64::from(at),
            };
            let bytes = data(&tc, &row);
            let id = id(&tc, &mut counter, &mut keys);
            model.insert(id.clone(), row.clone());
            changes.push((id, Some(row), bytes));
        }
        commit(&store, &changes);
        let query = query(&tc);
        let (found, _) = answer(
            &store,
            &spec(&query, None, usize::MAX, (Vec::new(), Vec::new())),
        );
        agree(&found, &expected(&model, &keys, &query), &query.text);
    })
    .settings(support::settings(100))
    .run();
}

/// Indexing a collaborative text edit by edit agrees with its whole rendered text: drawn splices
/// of drawn characters (letters, separators, a two-byte letter) anywhere in a text of runs enough
/// to span several order chunks — many cutting and joining words at chunk edges, some deleting
/// whole chunks, some in a text with no separator at all — leave the index answering as the
/// text's own words rank.
#[test]
fn edits_anywhere_in_a_long_text_index_as_its_rendered_words() {
    const LETTERS: [char; 7] = ['a', 'b', 'q', ' ', '.', 'é', '9'];
    Hegel::new(|tc: TestCase| {
        let path = storage::testkit::Scratch::path("search_splices.db");
        let path = path.to_str().expect("path");
        let store = EmbeddedStore::open(path, "", "").expect("open");
        store.setup(&text_schema()).expect("setup");
        store
            .doc()
            .commit(
                storage::WriteBatch {
                    doc_writes: vec![DocWrite {
                        table: "notes".into(),
                        id: "t0".into(),
                        data: team_data(None),
                        cols: Vec::new(),
                        creation_time: 1.0,
                    }],
                    fresh_ids: vec![row_key("t0")],
                    ..storage::WriteBatch::default()
                },
                &support::inserting("insert-t0"),
            )
            .expect("insert");
        // A dense text has no separators, so its words run across chunk edges and whole chunks.
        let dense = tc.draw(gs::booleans());
        let draw = |tc: &TestCase, most: usize| -> String {
            (0..tc.draw(gs::integers::<usize>().max_value(most)))
                .map(|_| {
                    let letter =
                        LETTERS[tc.draw(gs::integers::<usize>().max_value(LETTERS.len() - 1))];
                    if dense && !letter.is_alphanumeric() {
                        'a'
                    } else {
                        letter
                    }
                })
                .collect()
        };
        // Written as 130 separate insertions, so the text holds runs past the order's 64-run
        // chunks; `edges` are where each piece starts.
        let mut text: Vec<char> = Vec::new();
        let mut edges = Vec::new();
        for _ in 0..130 {
            let piece: Vec<char> = draw(&tc, 12).chars().chain(['x']).collect();
            edges.push(text.len());
            splice_body(
                &store,
                "t0",
                text.len(),
                0,
                &piece.iter().collect::<String>(),
            );
            text.extend(piece);
        }
        let mut keys = BTreeMap::new();
        keys.insert("t0".to_owned(), Tiebreak::Local("t0".to_owned()));
        for _ in 0..tc.draw(gs::integers::<usize>().min_value(1).max_value(8)) {
            // Half the edits land within two scalars of a piece's start near a chunk edge.
            let at = if tc.draw(gs::booleans()) {
                let piece = [60, 62, 63, 64, 65, 66, 126, 127, 128, 129]
                    [tc.draw(gs::integers::<usize>().max_value(9))];
                (edges[piece] + tc.draw(gs::integers::<usize>().max_value(4)))
                    .saturating_sub(2)
                    .min(text.len())
            } else {
                tc.draw(gs::integers::<usize>().max_value(text.len()))
            };
            // Some deletions take whole pieces, dropping every run of a chunk.
            let most = if tc.draw(gs::booleans()) { 900 } else { 40 };
            let delete = tc.draw(gs::integers::<usize>().max_value(most));
            let delete = delete.min(text.len() - at);
            let insert = draw(&tc, 12);
            if delete == 0 && insert.is_empty() {
                continue;
            }
            splice_body(&store, "t0", at, delete, &insert);
            text.splice(at..at + delete, insert.chars());
            let rendered: String = text.iter().collect();
            let row = Row {
                words: rendered
                    .split(|c: char| !c.is_alphanumeric())
                    .filter(|word| !word.is_empty())
                    .map(str::to_owned)
                    .collect(),
                team: None,
                created: 1.0,
            };
            let model: Model = [("t0".to_owned(), row)].into_iter().collect();
            // Each letter's query scores every term it starts, so the index's whole term set and
            // length are read back.
            for letter in ["a", "b", "q", "é", "9"] {
                let query = Query {
                    text: letter.to_owned(),
                    words: vec![letter.to_owned()],
                    team: Filter::Any,
                };
                let (found, _) = answer(
                    &store,
                    &spec(&query, None, usize::MAX, (Vec::new(), Vec::new())),
                );
                agree(&found, &expected(&model, &keys, &query), &query.text);
            }
        }
    })
    .settings(support::settings(40))
    .run();
}

/// The ids a search for `text` over the body ranks, with no filter.
fn found(store: &EmbeddedStore, text: &str) -> Vec<String> {
    let query = Query {
        text: text.to_owned(),
        words: vec![text.to_owned()],
        team: Filter::Any,
    };
    answer(
        store,
        &spec(&query, None, usize::MAX, (Vec::new(), Vec::new())),
    )
    .0
    .into_iter()
    .map(|(id, _, _)| id)
    .collect()
}

static REJECTED_CASE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// A settlement that rejects a write takes the words its group wrote out of the text's search
/// index in the transaction that settles it: the field renders without them, and so does every
/// search over it, while the words the field kept stay found.
#[test]
fn a_rejected_write_leaves_no_word_it_wrote_in_the_search_index() {
    Hegel::new(|tc: TestCase| {
        let kept = VOCABULARY[tc.draw(gs::integers::<usize>().max_value(VOCABULARY.len() - 2))];
        let refused = VOCABULARY[tc.draw(gs::integers::<usize>().max_value(VOCABULARY.len() - 2))];
        tc.assume(!kept.starts_with(refused) && !refused.starts_with(kept));
        let case = REJECTED_CASE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = storage::testkit::Scratch::path(&format!("search_rejected_{case}.db"));
        let store = EmbeddedStore::open(path.to_str().expect("path"), "", "").expect("open");
        store.setup(&text_schema()).expect("setup");
        store
            .doc()
            .commit(
                storage::WriteBatch {
                    doc_writes: vec![DocWrite {
                        table: "notes".into(),
                        id: "t1".into(),
                        data: team_data(None),
                        cols: Vec::new(),
                        creation_time: 1_000.0,
                    }],
                    fresh_ids: vec![row_key("t1")],
                    ..storage::WriteBatch::default()
                },
                &support::inserting("insert-t1".to_owned()),
            )
            .expect("insert");
        splice_body(&store, "t1", 0, 0, kept);
        let at = storage::FieldAt::new("notes", "t1", "body");
        let operation =
            support::splice(&store, &at, kept.chars().count(), 0, &format!(" {refused}"));
        let committed = store
            .doc()
            .commit(
                storage::WriteBatch {
                    merge_ops: vec![storage::MergeOp {
                        row: row_key("t1"),
                        field: "body".into(),
                        seed: None,
                        operation,
                    }],
                    ..storage::WriteBatch::default()
                },
                &support::terminal_options(
                    storage::MutationCall {
                        args: storage::json::parse("{}").unwrap(),
                        mutation_id: "refused".into(),
                        name: "notes:edit".into(),
                    },
                    "null",
                    false,
                    Some((
                        r#"{"mutationId":"refused","commitSeq":0,"merge":[]}"#.into(),
                        1,
                    )),
                ),
            )
            .expect("refused splice");
        assert_eq!(found(&store, refused), vec!["t1".to_owned()]);
        store
            .remote()
            .settlement()
            .write(&storage::RemoteSettlementWrite {
                mutation_id: "refused".into(),
                expected_commit_seq: committed.commit_seq,
                now_ms: 2,
                outcome: storage::RemoteSettlementOutcome::Rejected {
                    rejection: storage::Rejection::Rejected,
                    schedules: Vec::new(),
                    targets: Vec::new(),
                    projections: Vec::new(),
                },
            })
            .expect("reject");
        assert_eq!(
            found(&store, refused),
            Vec::<String>::new(),
            "{refused} after the rejection"
        );
        assert_eq!(
            found(&store, kept),
            vec!["t1".to_owned()],
            "{kept} after the rejection"
        );
    })
    .settings(support::settings(20))
    .run();
}

/// Appends `letters` to the body of `id`, each its own insertion, in one group.
fn letters_body(store: &EmbeddedStore, id: &str, letters: &[char]) {
    let commands: Vec<serde_json::Value> = letters
        .iter()
        .enumerate()
        .map(|(slot, letter)| {
            serde_json::json!({
                "type": "textInsert", "slot": slot, "target": {"type": "root"},
                "anchor": {"type": "end"}, "text": letter.to_string(),
            })
        })
        .collect();
    store
        .doc()
        .commit(
            storage::WriteBatch {
                merge_ops: vec![storage::MergeOp {
                    row: row_key(id),
                    field: "body".into(),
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
        .expect("letters");
}

static SPLICED_CASE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// The words a search can find in `text`: its runs of alphanumeric characters, lowercased, each
/// under 32 bytes.
fn terms(text: &str) -> BTreeSet<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .filter(|word| word.len() < 32)
        .collect()
}

/// Letters spliced into a collaborative text of many short runs at drawn places, inside a word,
/// at its edge or between words, and drawn spans retracted, are indexed as the words the text then
/// holds, however the projection's chunks cut the words: every
/// word it holds is found, and a word it held before and holds no longer, nor any word it holds
/// begins with, is not.
#[test]
fn letters_spliced_into_a_word_index_the_word_it_becomes() {
    Hegel::new(|tc: TestCase| {
        let case = SPLICED_CASE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = storage::testkit::Scratch::path(&format!("search_spliced_{case}.db"));
        let store = EmbeddedStore::open(path.to_str().expect("path"), "", "").expect("open");
        store.setup(&text_schema()).expect("setup");
        store
            .doc()
            .commit(
                storage::WriteBatch {
                    doc_writes: vec![DocWrite {
                        table: "notes".into(),
                        id: "t1".into(),
                        data: team_data(None),
                        cols: Vec::new(),
                        creation_time: 1_000.0,
                    }],
                    fresh_ids: vec![row_key("t1")],
                    ..storage::WriteBatch::default()
                },
                &support::inserting("insert-t1".to_owned()),
            )
            .expect("insert");
        // Each letter is inserted alone, so a word spans many runs and the projection's chunk
        // edges fall inside words.
        let mut text: Vec<char> = Vec::new();
        for word in 0..tc.draw(gs::integers::<usize>().min_value(8).max_value(24)) {
            let letters = tc.draw(gs::integers::<usize>().min_value(10).max_value(40));
            let piece: Vec<char> = (0..letters)
                .map(|at| char::from(b'a' + u8::try_from((word * 7 + at) % 26).expect("letter")))
                .chain([' '])
                .collect();
            letters_body(&store, "t1", &piece);
            text.extend(piece);
        }
        let mut held = terms(&text.iter().collect::<String>());
        for _ in 0..tc.draw(gs::integers::<usize>().min_value(1).max_value(4)) {
            let at = tc.draw(gs::integers::<usize>().max_value(text.len()));
            let delete = if at < text.len() && tc.draw(gs::booleans()) {
                tc.draw(
                    gs::integers::<usize>()
                        .min_value(1)
                        .max_value((text.len() - at).min(4)),
                )
            } else {
                0
            };
            let insert = ["q", "zz", "9", " ", "-x"][tc.draw(gs::integers::<usize>().max_value(4))];
            splice_body(&store, "t1", at, delete, insert);
            text.splice(at..at + delete, insert.chars());
            let now = terms(&text.iter().collect::<String>());
            for word in &now {
                assert_eq!(
                    found(&store, word),
                    vec!["t1".to_owned()],
                    "{word} in {text:?}"
                );
            }
            for word in held.difference(&now) {
                if !now.iter().any(|kept| kept.starts_with(word.as_str())) {
                    assert!(found(&store, word).is_empty(), "{word} left {text:?}");
                }
            }
            held = now;
        }
    })
    .settings(support::settings(60))
    .run();
}
