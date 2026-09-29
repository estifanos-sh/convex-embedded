//! No write is lost on the device, whatever the deployment answers: a device queues drawn writes
//! to two rows, each setting a plain field and some also editing the row's collaborative text,
//! while other writers move the rows on the deployment, and the deployment settles each replay
//! with a drawn verdict. Every field a write set is then applied on the deployment, or kept in a
//! revision of its row on the device, and every group a write authored stays held on the device:
//! accepted once applied, and rejected with its bytes otherwise.
//!
//! The lane pass is derandomized; `HEGEL_SOAK` draws from `HEGEL_SEED` with `HEGEL_CASES` cases.

use std::env;

use base64::Engine as _;
use hegel::generators as gs;
use remote::RemoteMutationOutcome;

use super::*;

const ROWS: [&str; 2] = ["srv1", "srv2"];

/// The documents store with the component's revisions table, as a runtime sets it up.
fn listed_store(path: &std::path::Path) -> Arc<storage::EmbeddedStore> {
    let store = Arc::new(storage::EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap());
    let mut schema = documents_merge_schema();
    schema.tables.push(storage::TableDef {
        name: "__e_revisions".to_owned(),
        placement: storage::TablePlacement::Replicated,
        local_fields: Vec::new(),
        columns: Vec::new(),
        merge_fields: Vec::new(),
        document: None,
        indexes: Vec::new(),
    });
    store.setup(&schema).unwrap();
    store
}
const FIELDS: [&str; 2] = ["a", "b"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, hegel::PrettyPrintable)]
enum Verdict {
    Applied,
    Conflict,
    Rejected,
}

#[derive(Clone, Copy, Debug, hegel::PrettyPrintable)]
enum Step {
    Write,
    Concurrent,
    Settle,
}

struct Written {
    mutation_id: String,
    row: usize,
    field: &'static str,
    value: i64,
    verdict: Verdict,
    /// The collaborative group the write authored, with its bytes.
    group: Option<(String, Vec<u8>)>,
}

struct World {
    store: Arc<storage::EmbeddedStore>,
    driver: RemoteDriver,
    locals: Vec<String>,
    /// Each row's plain fields as the deployment holds them.
    server: Vec<serde_json::Map<String, serde_json::Value>>,
    written: Vec<Written>,
    retained: Vec<storage::RetainedRevision>,
    settled: BTreeMap<String, RemoteMutationOutcome>,
    revisions: usize,
}

impl World {
    fn new() -> Self {
        let path = storage::testkit::Scratch::path("loss.db");
        let store = listed_store(&path);
        let (mut page, _) = documents_page_at(ROWS[0], "p1");
        for row in &ROWS[1..] {
            let other = documents_page_write(row);
            page.members.extend(other.members);
            page.projections.extend(other.projections);
        }
        let receipt = WriteQueue::receipt(&page).unwrap();
        let remote = store.remote();
        remote
            .page()
            .attempt()
            .write(&page.subscription, &receipt.page_id)
            .unwrap();
        remote
            .held()
            .write(&page, &receipt, &held_record(&page.subscription))
            .unwrap();
        store.close().unwrap();
        drop(store);
        let store = listed_store(&path);
        let locals = ROWS
            .iter()
            .map(|row| store.id().local().read("documents", row).unwrap().unwrap())
            .collect();
        let driver = test_driver(
            Arc::clone(&store),
            TraceTransport {
                trace: Arc::new(Mutex::new(TransportTrace::default())),
            },
        );
        Self {
            store,
            driver,
            locals,
            server: vec![serde_json::Map::new(); ROWS.len()],
            written: Vec::new(),
            retained: Vec::new(),
            settled: BTreeMap::new(),
            revisions: 0,
        }
    }

    /// The row's plain fields as the device renders them now.
    fn local(&self, row: usize) -> serde_json::Map<String, serde_json::Value> {
        let found = self
            .store
            .doc()
            .read("documents", &self.locals[row])
            .unwrap()
            .unwrap();
        let json = storage::testkit::text(&found.document().unwrap());
        let serde_json::Value::Object(mut fields) = serde_json::from_str(&json).unwrap() else {
            panic!("a row is an object");
        };
        for system in ["_id", "_creationTime", "body"] {
            fields.remove(system);
        }
        fields
    }

    fn write(&mut self, row: usize, field: &'static str, value: i64, verdict: Verdict, text: bool) {
        let mutation_id = format!("m{}", self.written.len());
        // A group standing on an unsettled group of its field that will not apply cannot apply
        // either: the deployment never holds its predecessor.
        let verdict = if text
            && self.written.iter().any(|earlier| {
                earlier.row == row
                    && earlier.group.is_some()
                    && earlier.verdict != Verdict::Applied
                    && !self.settled.contains_key(&earlier.mutation_id)
            }) {
            Verdict::Rejected
        } else {
            verdict
        };
        let merge_ops = if text { self.edit(row) } else { Vec::new() };
        let mut fields = self.local(row);
        fields.insert(field.to_owned(), value.into());
        let data = serde_json::Value::Object(fields.clone()).to_string();
        self.store
            .doc()
            .commit(
                storage::WriteBatch {
                    doc_writes: vec![storage::DocWrite {
                        table: "documents".to_owned(),
                        id: self.locals[row].clone(),
                        data: storage::testkit::data(&data),
                        cols: Vec::new(),
                        creation_time: 1.0,
                    }],
                    merge_ops,
                    ..storage::WriteBatch::default()
                },
                &storage::CommitOptions::decode(
                    None,
                    Some(mutation_id.clone()),
                    Some("documents:write".to_owned()),
                    Some("{}".to_owned()),
                    Some("null".to_owned()),
                    Some(envelope(&mutation_id, &self.locals[row], &fields).to_string()),
                    Some(1),
                    true,
                    false,
                )
                .unwrap(),
            )
            .unwrap();
        let group = text.then(|| self.group(&mutation_id));
        self.written.push(Written {
            mutation_id,
            row,
            field,
            value,
            verdict,
            group,
        });
    }

    /// One collaborative edit of the row's text, authored through its field's writer.
    fn edit(&self, row: usize) -> Vec<storage::MergeOp> {
        let executed = self
            .store
            .merge()
            .author()
            .execute(
                storage::MergeFieldAuthorRequest {
                    table: "documents".to_owned(),
                    row_id: self.locals[row].clone(),
                    field: "body".to_owned(),
                    kind: storage::MergeFieldKind::Text,
                },
                storage::MergeAuthorPlan::from_json(
                    r#"{"commands":[{"type":"textInsert","slot":0,"target":{"type":"root"},"anchor":{"type":"start"},"text":"x"}],"result":{"type":"null"}}"#,
                )
                .unwrap(),
            )
            .unwrap();
        vec![storage::MergeOp {
            row: storage::RowKey {
                table: "documents".to_owned(),
                document_id: self.locals[row].clone(),
            },
            field: "body".to_owned(),
            seed: None,
            operation: storage::MergeOperation::FieldMerge {
                update: executed.update,
            },
        }]
    }

    /// The group the queued push `mutation_id` carries, with its bytes.
    fn group(&self, mutation_id: &str) -> (String, Vec<u8>) {
        let queued = self
            .store
            .remote()
            .envelope()
            .list(64)
            .unwrap()
            .iter()
            .map(|json| PushEnvelope::decode(json).unwrap())
            .find(|envelope| envelope.mutation_id == mutation_id)
            .unwrap();
        let [effect] = queued.merge.as_slice() else {
            panic!("one edit authors one group");
        };
        (effect.effect_id.clone(), effect.payload.clone())
    }

    /// The row as the deployment answers it: its plain fields beside its identity.
    fn authoritative(&self, row: usize) -> serde_json::Value {
        let mut fields = self.server[row].clone();
        fields.insert("_id".to_owned(), ROWS[row].into());
        fields.insert("_creationTime".to_owned(), 1.into());
        let plain_hash = format!("plain:{}", serde_json::Value::Object(fields.clone()));
        serde_json::json!([{
            "op": "put",
            "table": "documents",
            "rowId": ROWS[row],
            "fields": fields,
            "plainHash": plain_hash,
        }])
    }

    /// The deployment settles the replay at the queue front with its drawn verdict.
    fn settle(&mut self) -> bool {
        let Some(front) = self.store.remote().envelope().list(1).unwrap().pop() else {
            return false;
        };
        let envelope = PushEnvelope::decode(&front).unwrap();
        let Some(written) = self
            .written
            .iter()
            .find(|written| written.mutation_id == envelope.mutation_id)
        else {
            panic!("the queue holds only drawn writes");
        };
        let (row, field, value, verdict) =
            (written.row, written.field, written.value, written.verdict);
        let response = match verdict {
            Verdict::Applied => {
                self.server[row].insert(field.to_owned(), value.into());
                let merge = envelope
                    .merge
                    .iter()
                    .map(|effect| {
                        self.revisions += 1;
                        serde_json::json!({
                            "table": "documents", "rowId": effect.row_id, "field": effect.field,
                            "kind": "text", "effectId": effect.effect_id,
                            "cursor": format!("cursor-{:06}", self.revisions), "hash": effect.hash,
                        })
                    })
                    .collect::<Vec<_>>();
                serde_json::json!({
                    "mutationId": envelope.mutation_id, "outcome": "applied", "result": null,
                    "inserts": [], "schedules": [], "uploads": [], "revisions": [], "merge": merge,
                    "authoritative": self.authoritative(row),
                })
            }
            Verdict::Conflict => {
                self.revisions += 1;
                serde_json::json!({
                    "mutationId": envelope.mutation_id, "outcome": "conflict",
                    "error": { "code": "EMBEDDED_CONFLICT" },
                    "inserts": [], "schedules": [], "uploads": [], "merge": [],
                    "revisions": [{
                        "table": "documents", "rowId": ROWS[row],
                        "revId": format!("rev:{}", self.revisions),
                    }],
                    "authoritative": self.authoritative(row),
                })
            }
            Verdict::Rejected => {
                // The deployment keeps every version a rejection refused, and names it.
                self.revisions += 1;
                serde_json::json!({
                    "mutationId": envelope.mutation_id, "outcome": "rejected",
                    "error": { "code": "EMBEDDED_REJECTED" },
                    "inserts": [], "schedules": [], "uploads": [], "merge": [],
                    "revisions": [{
                        "table": "documents", "rowId": ROWS[row],
                        "revId": format!("rev:{}", self.revisions),
                    }],
                    "authoritative": [],
                })
            }
        };
        let (send, result) = oneshot::channel();
        self.driver.pushes.inflight.push_back(InflightPush {
            request_id: 0,
            envelope: Box::new(envelope),
            direct: false,
            result,
            sent_at: 0,
            consumed_seq: 0,
        });
        send.send(FunctionResult::Value(Value::try_from(response).unwrap()))
            .unwrap();
        let tick = self.driver.settle().unwrap();
        for settlement in tick.settlements {
            self.retained.extend(settlement.retained_revisions);
            self.settled
                .insert(settlement.mutation_id, settlement.outcome);
        }
        true
    }

    /// Whether the device lists, among `row`'s revisions, the version a refused write kept: its
    /// field at `value`, and the bytes of the group it authored, when it authored one.
    fn listed(&self, row: usize, field: &str, value: i64, group: Option<&[u8]>) -> bool {
        let page = self
            .store
            .doc()
            .page()
            .read(&storage::ReadSpec {
                table: "__e_revisions".into(),
                ..storage::ReadSpec::default()
            })
            .unwrap();
        storage::testkit::parse_docs(&page).iter().any(|listed| {
            let retained = self.retained.iter().any(|revision| {
                listed["revId"]
                    == revision
                        .server_rev_id
                        .as_deref()
                        .unwrap_or(&revision.archived_rev_id)
            });
            let groups = listed["groups"].as_array().cloned().unwrap_or_default();
            retained
                && listed["rowId"] == self.locals[row].as_str()
                && listed["origin"] != "savepoint"
                && listed["value"][field] == value
                && group.is_none_or(|bytes| {
                    groups.iter().any(|held| {
                        held["field"] == "body"
                            && held["bytes"]["$bytes"]
                                == base64::engine::general_purpose::STANDARD.encode(bytes)
                    })
                })
        })
    }

    /// Whether a revision the device retained of `row` holds `field` at `value`.
    fn kept(&self, row: usize, field: &str, value: i64) -> bool {
        self.retained.iter().any(|revision| {
            revision.table == "documents"
                && revision.local_document_id == self.locals[row]
                && self
                    .store
                    .rev_snapshot("documents", &self.locals[row], &revision.archived_rev_id)
                    .unwrap()
                    .is_some_and(|snapshot| snapshot["fields"][field] == value)
        })
    }
}

/// The push a device queues for one write of `row`, leaving it as `fields`.
fn envelope(
    mutation_id: &str,
    row: &str,
    fields: &serde_json::Map<String, serde_json::Value>,
) -> serde_json::Value {
    serde_json::json!({
        "mutationId": mutation_id,
        "commitSeq": 0,
        "clientRuntime": {
            "schemaHash": "local",
            "moduleGraphHash": "local",
            "contractId": storage::CURRENT_WIRE_CONTRACT_ID,
        },
        "functionName": "documents:write",
        "args": {},
        "resultHash": "result",
        "idPaths": [],
        "mutationTime": 1,
        "randomSeed": "seed",
        "localInserts": [],
        "localSchedules": [],
        "inserts": [],
        "reads": [],
        "schedules": [],
        "uploads": [],
        "afterImages": [{
            "content": "value",
            "table": "documents",
            "rowId": row,
            "value": fields,
            "creationTime": 1,
        }],
        "merge": [],
        "revisionCheckpoints": [],
    })
}

fn settings() -> hegel::Settings {
    let setting = |name: &str, default: u64| {
        env::var(name)
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(default)
    };
    let settings = hegel::Settings::new().suppress_health_check([
        hegel::HealthCheck::FilterTooMuch,
        hegel::HealthCheck::TooSlow,
        hegel::HealthCheck::TestCasesTooLarge,
    ]);
    if env::var_os("HEGEL_SOAK").is_some() {
        settings
            .test_cases(setting("HEGEL_CASES", 10_000))
            .seed(
                env::var("HEGEL_SEED")
                    .ok()
                    .and_then(|seed| seed.parse().ok()),
            )
            .derandomize(false)
    } else {
        settings.test_cases(200).derandomize(true)
    }
}

#[test]
fn every_device_write_is_applied_or_kept_in_a_revision_on_its_device() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let mut world = World::new();
        let steps = tc.draw(gs::integers::<usize>().min_value(1).max_value(16));
        for _ in 0..steps {
            match tc.draw(gs::sampled_from(vec![
                Step::Write,
                Step::Write,
                Step::Concurrent,
                Step::Settle,
            ])) {
                Step::Write => {
                    let row = tc.draw(gs::integers::<usize>().max_value(ROWS.len() - 1));
                    let field = tc.draw(gs::sampled_from(FIELDS.to_vec()));
                    let value = i64::try_from(world.written.len() + 1).unwrap();
                    let verdict = tc.draw(gs::sampled_from(vec![
                        Verdict::Applied,
                        Verdict::Conflict,
                        Verdict::Rejected,
                    ]));
                    let text = tc.draw(gs::booleans());
                    world.write(row, field, value, verdict, text);
                }
                Step::Concurrent => {
                    let row = tc.draw(gs::integers::<usize>().max_value(ROWS.len() - 1));
                    let field = tc.draw(gs::sampled_from(FIELDS.to_vec()));
                    world.server[row].insert(field.to_owned(), (-1_i64).into());
                }
                Step::Settle => {
                    world.settle();
                }
            }
        }
        while world.settle() {}
        for written in &world.written {
            let outcome = world.settled[&written.mutation_id];
            if let Some((effect_id, payload)) = &written.group {
                let held = world
                    .store
                    .merge()
                    .effect()
                    .read(
                        &storage::FieldAt::new("documents", &world.locals[written.row], "body"),
                        effect_id,
                    )
                    .unwrap()
                    .unwrap_or_else(|| panic!("{}'s group is no longer held", written.mutation_id));
                assert_eq!(
                    &held.payload, payload,
                    "{}'s group bytes",
                    written.mutation_id
                );
                assert_eq!(
                    held.status == storage::MergeEffectStatus::Rejected,
                    outcome != RemoteMutationOutcome::Applied,
                    "{}'s group settled {:?} under {}",
                    written.mutation_id,
                    held.status,
                    outcome.as_str(),
                );
            }
            if outcome == RemoteMutationOutcome::Applied {
                continue;
            }
            assert!(
                world.listed(
                    written.row,
                    written.field,
                    written.value,
                    written.group.as_ref().map(|(_, bytes)| bytes.as_slice()),
                ),
                "{} settled {} and its device lists no revision holding it",
                written.mutation_id,
                outcome.as_str(),
            );
            assert!(
                world.kept(written.row, written.field, written.value),
                "{} set {}.{} = {} and settled {}, and no revision on its device holds it",
                written.mutation_id,
                ROWS[written.row],
                written.field,
                written.value,
                outcome.as_str(),
            );
        }
    })
    .settings(settings())
    .run();
}
