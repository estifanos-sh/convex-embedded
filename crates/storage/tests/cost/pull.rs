//! A pull imports a page of merge effects at a cost that does not grow with the field's history.
//! The gates count this thread's allocations.

use crate::support;

use ::testkit::{Dimension, Scaling, Shape, Work};
use storage::*;
use support::*;

const SERVER_ID: &str = "j575pnjjhzf95ze91djp5v26b188xreb";
const EFFECTS: usize = 64;
/// The lineage a page discloses for a row this store first pulls with no history.
const PULLED: [u8; 32] = [0x1c; 32];

use crate::HEAP;

fn allocations() -> u64 {
    HEAP.thread().blocks
}

fn schema() -> StoreSchema {
    StoreSchema {
        hash: "0".repeat(64),
        tables: vec![TableDef {
            search_indexes: Vec::new(),
            name: "issues".into(),
            placement: TablePlacement::Replicated,
            columns: vec![],
            merge_fields: vec![MergeFieldDef {
                field: "body".into(),
                kind: MergeFieldKind::Text,
                optional: false,
                projection: None,
                member: None,
                shape: None,
            }],
            document: None,
            indexes: vec![],
        }],
    }
}

fn open(name: &str) -> EmbeddedStore {
    opened(name, name)
}

/// A store under `identity`; an authoring source is signed out, so its insert needs no persisted
/// identity provenance.
fn opened(name: &str, identity: &str) -> EmbeddedStore {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path(name)
            .to_str()
            .expect("utf-8 path"),
        "",
        identity,
    )
    .expect("open");
    store.setup(&schema()).expect("setup");
    store
}

fn splice(store: &EmbeddedStore, index: usize) -> MergeWireOp {
    store
        .doc()
        .commit(
            WriteBatch {
                doc_writes: if index == 0 {
                    vec![DocWrite {
                        table: "issues".into(),
                        id: "source".into(),
                        data: storage::testkit::data(r#"{"title":"source"}"#),
                        cols: vec![],
                        creation_time: store.clock().read().expect("clock"),
                    }]
                } else {
                    Vec::new()
                },
                merge_ops: vec![MergeOp {
                    row: RowKey {
                        table: "issues".into(),
                        document_id: "source".into(),
                    },
                    field: "body".into(),
                    seed: None,
                    operation: support::splice(
                        store,
                        &storage::FieldAt::new("issues", "source", "body"),
                        index,
                        0,
                        "x",
                    ),
                }],
                fresh_ids: if index == 0 {
                    vec![RowKey {
                        table: "issues".into(),
                        document_id: "source".into(),
                    }]
                } else {
                    Vec::new()
                },
                ..WriteBatch::default()
            },
            // The insert discloses the row's lineage, so its body can be authored into.
            &if index == 0 {
                support::inserting("source")
            } else {
                CommitOptions::default()
            },
        )
        .expect("splice")
        .merge_ops
        .into_iter()
        .next()
        .expect("one merge op")
}

/// The field's lineage, its first `history` groups as the deployment's log pages them, and the
/// next `EFFECTS` groups as effects.
fn history(history: usize) -> ([u8; 32], Vec<RemoteMergeEffect>, Vec<RemoteMergeEffect>) {
    let source = opened(&format!("pull-merge-source-{history}.db"), "");
    for index in 0..history {
        splice(&source, index);
    }
    let materialized = storage::testkit::export(&source, "issues", "source", &[])
        .expect("materialization")
        .into_iter()
        .find(|value| value.field == "body")
        .expect("body");
    let update = merge::Update::decode(&materialized.bytes).expect("the field's frames");
    let lineage = merge::decode_group(update.frames()[0])
        .expect("a frame")
        .lineage;
    let logged = support::logged(&materialized.bytes, lineage);
    let effects = (0..EFFECTS)
        .map(|offset| {
            let effect = splice(&source, history + offset);
            RemoteMergeEffect {
                learned: None,
                effect_id: effect.effect_id,
                cursor: format!("cursor:{offset:08}"),
                payload: effect.payload,
                hash: effect.hash,
            }
        })
        .collect();
    (lineage, logged, effects)
}

fn page(lineage: [u8; 32], effects: Vec<RemoteMergeEffect>) -> RemotePageWrite {
    RemotePageWrite {
        subscription: "issues:merge:{}".into(),
        members: vec![RemoteMember {
            table: "issues".into(),
            server_document_id: SERVER_ID.into(),
        }],
        projections: vec![AuthoritativeRow {
            table: "issues".into(),
            local_document_id: None,
            server_document_id: SERVER_ID.into(),
            plain_hash: "plain".into(),
            projection_hash: "projection".into(),
            current_root_id: None,
            current_node_id: None,
            row: Some(
                storage::json::parse(&format!(
                    r#"{{"_id":"{SERVER_ID}","_creationTime":1,"title":"remote","body":""}}"#
                ))
                .unwrap(),
            ),
            logical_clock: Some(1.0),
            received_time: 10,
        }],
        merge: vec![RemoteMergeChange {
            table: "issues".into(),
            document_id: SERVER_ID.into(),
            field: "body".into(),
            kind: MergeFieldKind::Text,
            lineage,
            checkpoint: None,
            effects,
            accepted_cursor: None,
            lazy: false,
        }],
        files: Vec::new(),
        received_time: 10,
        result: None,
    }
}

/// Allocations per imported effect on a field already holding `history` groups.
fn import(shape: &Shape) -> Work {
    let size = shape.count("history");
    let (lineage, logged, effects) = history(size);
    let store = open(&format!("pull-merge-target-{size}.db"));
    store
        .remote()
        .page()
        .write(page(lineage, logged))
        .expect("history page");
    let started = allocations();
    store
        .remote()
        .page()
        .write(page(lineage, effects))
        .expect("effect page");
    let per_effect = (allocations() - started) / EFFECTS as u64;
    println!("cost matrix: pull import effect history={size} allocations_per_effect={per_effect}");
    Work::new().with("allocations", per_effect)
}

/// Importing a page renders the field's text into its row once, whatever the history: the
/// per-effect cost is flat.
#[test]
#[cfg_attr(debug_assertions, ignore = "release-only cost gate")]
fn a_pull_imports_merge_effects_at_a_cost_independent_of_history_as_it_scales() {
    Scaling::new(&[Dimension::flat("history", 100, 1_000)]).run(support::settings(3), import);
}

/// Allocations and projection pages touched (read and written) per local keystroke on a pulled
/// field whose history holds `history` groups.
fn keystroke(shape: &Shape) -> Work {
    let size = shape.count("history");
    let (lineage, logged, _) = history(size);
    let store = open(&format!("pull-merge-keystroke-{size}.db"));
    store
        .remote()
        .page()
        .write(page(lineage, logged))
        .expect("history page");
    let rows = parse_docs(
        &store
            .doc()
            .page()
            .read(&ReadSpec {
                table: "issues".into(),
                ..ReadSpec::default()
            })
            .expect("rows"),
    );
    let local_id = rows[0]["_id"].as_str().expect("the pulled row").to_owned();
    let commit = |index: i64| {
        store
            .doc()
            .commit(
                WriteBatch {
                    merge_ops: vec![MergeOp {
                        row: RowKey {
                            table: "issues".into(),
                            document_id: local_id.clone(),
                        },
                        field: "body".into(),
                        seed: None,
                        operation: support::splice(
                            &store,
                            &storage::FieldAt::new("issues", &local_id, "body"),
                            index,
                            0,
                            "y",
                        ),
                    }],
                    ..WriteBatch::default()
                },
                &CommitOptions::default(),
            )
            .expect("keystroke");
    };
    commit(0);
    let touched = || {
        storage::testkit::PAGE_READS.with(std::cell::Cell::get)
            + storage::testkit::PAGE_WRITES.with(std::cell::Cell::get)
    };
    let started = allocations();
    let pages = touched();
    for index in 1..=EFFECTS {
        commit(i64::try_from(index).expect("index"));
    }
    let per_keystroke = (allocations() - started) / EFFECTS as u64;
    let pages = (touched() - pages) / EFFECTS;
    println!(
        "cost matrix: pulled keystroke history={size} allocations_per_keystroke={per_keystroke} \
         pages_per_keystroke={pages}"
    );
    Work::new()
        .with("allocations", per_keystroke)
        .with("pages", u64::try_from(pages).expect("pages"))
}

/// The projection rewrites the path of the chunk a keystroke wrote, never the text's other chunks:
/// a typing session costs each keystroke the same, not the text so far.
#[test]
#[cfg_attr(debug_assertions, ignore = "release-only cost gate")]
fn a_keystroke_on_a_pulled_field_costs_the_same_whatever_history_it_holds_as_it_scales() {
    Scaling::new(&[Dimension::flat("history", 100, 1_000)]).run(support::settings(3), keystroke);
}

/// `count` groups authored on the pulled row of a store that pulled it with no history.
fn pulled_history(count: usize) -> Vec<RemoteMergeEffect> {
    let source = open(&format!("pull-merge-pending-source-{count}.db"));
    source
        .remote()
        .page()
        .write(page(PULLED, Vec::new()))
        .expect("the row");
    let local_id = source
        .id()
        .local()
        .read("issues", SERVER_ID)
        .expect("mapping")
        .expect("the pulled row");
    (0..count)
        .map(|index| {
            let effect = keystroke_on(&source, &local_id, index);
            RemoteMergeEffect {
                learned: None,
                effect_id: format!("pulled:{}", effect.hash),
                cursor: format!("cursor:{index:08}"),
                payload: effect.payload,
                hash: effect.hash,
            }
        })
        .collect()
}

fn keystroke_on(store: &EmbeddedStore, local_id: &str, index: usize) -> MergeWireOp {
    store
        .doc()
        .commit(
            WriteBatch {
                merge_ops: vec![MergeOp {
                    row: RowKey {
                        table: "issues".into(),
                        document_id: local_id.to_owned(),
                    },
                    field: "body".into(),
                    seed: None,
                    operation: support::splice(
                        store,
                        &storage::FieldAt::new("issues", local_id, "body"),
                        index,
                        0,
                        "y",
                    ),
                }],
                ..WriteBatch::default()
            },
            &CommitOptions::default(),
        )
        .expect("keystroke")
        .merge_ops
        .into_iter()
        .next()
        .expect("one merge op")
}

/// Engine work of asking whether a pulled field holding `history` groups has pending work, and the
/// engine work and allocations of pulling one more group onto it beside a keystroke of its own
/// still pending.
fn pending(shape: &Shape) -> Work {
    let size = shape.count("history");
    let mut effects = pulled_history(size + 1);
    let last = effects.pop().expect("one more group");
    let store = open(&format!("pull-merge-pending-{size}.db"));
    store
        .remote()
        .page()
        .write(page(PULLED, Vec::new()))
        .expect("the row");
    for chunk in effects.chunks(100) {
        store
            .remote()
            .page()
            .write(page(PULLED, chunk.to_vec()))
            .expect("effect page");
    }
    let local_id = store
        .id()
        .local()
        .read("issues", SERVER_ID)
        .expect("mapping")
        .expect("the pulled row");
    let before = store.work();
    assert!(!store
        .merge()
        .field(FieldAt::new("issues", &local_id, "body"))
        .has_pending()
        .expect("has pending"));
    let asked = store.work() - before;
    keystroke_on(&store, &local_id, 0);
    let before = store.work();
    let started = allocations();
    store
        .remote()
        .page()
        .write(page(PULLED, vec![last]))
        .expect("one more group");
    Work::new()
        .with("asked", asked)
        .with("pulled", store.work() - before)
        .with("pulled blocks", allocations() - started)
}

/// Law: a field's pending groups are found without reading its accepted ones: asking whether it
/// has any costs the same whatever the accepted history, and pulling a group onto it beside a
/// pending keystroke reads and allocates for none of that history. The page renders the field's text into its row, which grows with the text by a
/// key per chunk; reading the pending groups through the whole history grew it by a key per group.
/// Every 64th group pulled also spends a pass over at most the last 1,024 groups (1,356 keys at
/// most, measured), whatever the history, so a pull may spend that window beside its own work.
#[test]
fn a_field_s_pending_groups_cost_what_is_pending_not_its_history_as_it_scales() {
    Scaling::new(&[Dimension::flat("history", 200, 2_000)])
        .steady("asked")
        .slack("asked", 4)
        .slack("pulled", 1_100)
        .slack("blocks", 512)
        .run(support::settings(3), pending);
}

/// A page disclosing one revision of a row, `revision` numbering it among the ones held.
fn disclosed(revision: usize) -> RemotePageWrite {
    let server_id = format!("k57revision{revision:021}");
    let row = serde_json::json!({
        "_id": server_id,
        "_creationTime": 1,
        "revId": format!("rev:{revision}"),
        "groupId": format!("group:{revision}"),
        "table": "issues",
        "rowId": SERVER_ID,
        "origin": "conflict",
        "status": "retained",
        "deleted": false,
        "value": { "title": "kept" },
        "fingerprint": "f",
        "createdAt": revision,
        "groups": [],
    });
    let at = i64::try_from(revision).unwrap_or(i64::MAX);
    RemotePageWrite {
        subscription: format!("rev:list:{revision}"),
        members: vec![RemoteMember {
            table: "__e_revisions".into(),
            server_document_id: server_id.clone(),
        }],
        projections: vec![AuthoritativeRow {
            table: "__e_revisions".into(),
            local_document_id: None,
            server_document_id: server_id,
            plain_hash: format!("plain:{revision}"),
            projection_hash: format!("projection:{revision}"),
            current_root_id: None,
            current_node_id: None,
            row: Some(storage::json::parse(&row.to_string()).unwrap()),
            logical_clock: Some(1.0),
            received_time: at,
        }],
        merge: Vec::new(),
        files: Vec::new(),
        received_time: at,
        result: None,
    }
}

/// Allocations of landing one disclosed revision on a replica already holding `held` of them.
fn disclose(shape: &Shape) -> Work {
    let held = shape.count("held");
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path(&format!("pull-revision-{held}.db"))
            .to_str()
            .expect("utf-8 path"),
        "",
        "",
    )
    .expect("open");
    let mut revisions = schema();
    revisions.tables.push(TableDef {
        search_indexes: Vec::new(),
        name: "__e_revisions".into(),
        placement: TablePlacement::Replicated,
        columns: vec![ColumnDef {
            name: "revId".into(),
            field: None,
        }],
        merge_fields: vec![],
        document: None,
        indexes: vec![IndexDef {
            name: "by_revid".into(),
            fields: vec!["revId".into()],
            columns: None,
        }],
    });
    store.setup(&revisions).expect("setup");
    for revision in 0..held {
        store
            .remote()
            .page()
            .write(disclosed(revision))
            .expect("held revision");
    }
    let started = allocations();
    store
        .remote()
        .page()
        .write(disclosed(held))
        .expect("disclosed revision");
    Work::new().with("allocations", allocations() - started)
}

/// Landing a revision seeks its own copy by id and maps its row by id: a point read each,
/// whatever the replica holds.
#[test]
#[cfg_attr(debug_assertions, ignore = "release-only cost gate")]
fn a_disclosed_revision_lands_at_a_cost_independent_of_the_revisions_held_as_it_scales() {
    Scaling::new(&[Dimension::flat("held", 20, 200)]).run(support::settings(3), disclose);
}

/// Payload digests and group-frame decodes `run` spends on this thread.
fn checked<R>(run: impl FnOnce() -> R) -> (usize, usize, R) {
    let digests = storage::testkit::PAYLOAD_DIGESTS.with(std::cell::Cell::get);
    let decodes = merge::testkit::decodes();
    let out = run();
    (
        storage::testkit::PAYLOAD_DIGESTS.with(std::cell::Cell::get) - digests,
        merge::testkit::decodes() - decodes,
        out,
    )
}

/// Law: a pulled effect is checked once. Its payload is digested once against the hash it carries
/// and its group decoded once, and what both found is carried to where the effect is written and
/// admitted, whatever the field already holds.
#[test]
fn a_pulled_effect_is_digested_and_decoded_once() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let size = tc.draw(
            hegel::generators::integers::<usize>()
                .min_value(1)
                .max_value(40),
        );
        let count = tc.draw(
            hegel::generators::integers::<usize>()
                .min_value(1)
                .max_value(EFFECTS),
        );
        let (lineage, logged, effects) = history(size);
        let store = open(&format!("pull-merge-checked-{size}-{count}.db"));
        store
            .remote()
            .page()
            .write(page(lineage, logged))
            .expect("history page");
        let (digests, decodes, ()) = checked(|| {
            store
                .remote()
                .page()
                .write(page(lineage, effects[..count].to_vec()))
                .expect("effect page");
        });
        assert_eq!(
            (digests, decodes),
            (count, count),
            "digests and decodes of {count} effects"
        );
    })
    .settings(support::settings(8))
    .run();
}
