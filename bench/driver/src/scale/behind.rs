//! A chunk answer older than its page (docs/spec/fields/merge.yaml, Behind): `n` watched rows,
//! each with its held body written, its first chunk read answered so its record keys
//! (docs/spec/fields/log.yaml, Unlanded), pushed and folded, each row's follow standing current
//! (docs/spec/sync/driver.yaml, Follow); then one page answer moves the first row's version entry
//! and value. The driver asks that row's follow again at the version its last answer named, keeps
//! one follow a held row once the answer agrees with the page, and asks nothing of a later answer
//! that keeps the pair. Counted at `n` and `10n`: the reads it opens, those left open, and the
//! pairs it takes, one an answer of a held row; and the
//! allocations and engine operations of the turn that takes the moving answer up, once the
//! settled rows the pushes left are released.

use std::path::Path;

use remote::{Command, Input};
use sequence::chunk::router::Router;
use storage::held::Field;
use storage::{RunEffects, RunFinish, RunPush, RunRoom, RunStart, RunWrite};
use value::{Domain, Hasher, Object, Value, Writer as Bytes};

use super::driver::TRACE;
use super::driver::{Deployment, base64, report, timestamp, watching};

pub(super) const FIRST: u64 = 1_762_000_000_000_000_000 / 1024 * 1024;

fn digest(body: &str) -> u128 {
    let mut hasher = Hasher::new(Domain::PLAIN);
    hasher.value(&Value::String(body.to_owned()));
    u128::from_be_bytes(hasher.finish().first_chunk().copied().unwrap_or_default())
}

/// A started chunk answer naming the device's own router and no chunk: its control `control`,
/// the row's version entry `row` and its body `body`, every record of the asking writer folded,
/// the field born from `x`, the body each watched row first holds.
pub(super) fn started(router: &Router, control: u64, row: Option<u64>, body: &str) -> String {
    let mut bytes = Bytes::new();
    router.write(&mut bytes);
    let entry = row.map_or_else(String::new, |row| {
        format!(r#""version":{{"counter":{row},"nonce":"{row:016x}"}},"#)
    });
    format!(
        r#"{{"kind":"started","control":{{"counter":{control},"nonce":"{control:016x}"}},"seed":"{:032x}","row":{{{entry}"digest":"{:032x}"}},"router":{{"$bytes":"{}"}},"nested":[],"chunks":[],"maps":[],"status":null}}"#,
        digest("x"),
        digest(body),
        base64(&bytes.finish())
    )
}

pub(super) fn router(deployment: &Deployment, field: &str) -> Result<Router, String> {
    let (router, _) = deployment
        .store
        .fields()
        .held(&[], |holds| {
            Ok(holds
                .fields
                .get(field)
                .and_then(Field::chars)
                .map(|chars| chars.view.router.clone()))
        })
        .map_err(|error| error.to_string())?;
    router.ok_or_else(|| format!("{field} is not held"))
}

/// The chunk reads open, each by its row's `follow` query, the field it reads and the version it
/// asks at (docs/spec/sync/driver.yaml, Follow).
pub(super) fn chunk_reads(deployment: &Deployment) -> Vec<(u64, String, serde_json::Value)> {
    deployment
        .held
        .iter()
        .filter(|(_, read)| read["kind"] == "follow")
        .flat_map(|(query, read)| {
            read["fields"]
                .as_array()
                .into_iter()
                .flatten()
                .map(move |asked| {
                    (
                        *query,
                        asked["field"].as_str().unwrap_or_default().to_owned(),
                        asked["version"].clone(),
                    )
                })
        })
        .collect()
}

/// docs/spec/sync/driver.yaml, Follow: the answer of a `follow` read of a row holding one held
/// field, `answer` that field's chunks answer.
pub(super) fn followed(answer: &str) -> String {
    format!(r#"{{"follow":[{answer}]}}"#)
}

/// Each open chunk read answered at control `control`, every record of the asking writer folded.
pub(super) fn answered(
    deployment: &Deployment,
    control: u64,
) -> Result<Vec<(u64, String)>, String> {
    chunk_reads(deployment)
        .into_iter()
        .map(|(query, field, _)| {
            Ok((
                query,
                followed(&started(&router(deployment, &field)?, control, None, "x")),
            ))
        })
        .collect()
}

/// The row's capability is handed first, as a page answering it hands it, so its held body's
/// read is asked rather than waiting ungranted (docs/spec/fields/feeds.yaml, Reasked).
pub(super) fn typed(deployment: &Deployment, row: usize) -> Result<(), String> {
    deployment
        .store
        .fields()
        .grant_all(&[(
            "notes".to_owned(),
            format!("r{row}"),
            "body".to_owned(),
            "cap".to_owned(),
            0,
        )])
        .map_err(|error| error.to_string())?;
    written(deployment, row, "xy", &format!("behind-{row}"))
}

/// The row `row`'s held body written `body` by the replicated mutation `mutation`.
pub(super) fn written(
    deployment: &Deployment,
    row: usize,
    body: &str,
    mutation: &str,
) -> Result<(), String> {
    let run = deployment.store.run();
    (|| {
        run.start(RunStart {
            device: false,
            args: Some(Value::Object(Object::new())),
            call: None,
            push: Some(RunPush {
                mutation_id: mutation.to_owned(),
                function: "notes:put".to_owned(),
                id_paths: Vec::new(),
                schema_hash: "0".repeat(64),
                module_graph_hash: "0".repeat(64),
                handed: None,
                declared: Vec::new(),
            }),
        })?;
        let mut fields = Object::new();
        fields.insert("body", Value::String(body.to_owned()));
        run.write(
            &RunWrite::Patch {
                table: "notes".to_owned(),
                id: format!("r{row}"),
                unset: Vec::new(),
                time: None,
                root: true,
            },
            RunRoom {
                read: usize::MAX,
                written: usize::MAX,
            },
            &Value::Object(fields).encode(),
        )?;
        run.finish(RunFinish::Returned {
            result: None,
            commit_ts: false,
            effects: RunEffects::default(),
            changes: false,
        })
    })()
    .map(|_| ())
    .map_err(|error| error.to_string())
}

/// Answers every push until none is on the wire: each record applied, and each field the call
/// carries folded in its write, its chunks the device's own with every record folded.
fn folded(deployment: &mut Deployment, at: &mut u64, n: usize) -> Result<(), String> {
    for _ in 0..=n {
        let ids = std::mem::take(&mut deployment.pushes);
        if ids.is_empty() {
            return Ok(());
        }
        let request = deployment.requests.last().cloned().unwrap_or_default();
        let answers = request["records"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|record| {
                format!(
                    r#"{{"outcome":"none","readyThrough":{},"rows":[],"effects":{{"inserts":[],"schedules":[],"uploads":[],"revisions":[]}}}}"#,
                    record["c"].as_i64().unwrap_or(0)
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        *at += 1;
        for id in ids {
            deployment.feed(&format!(
                r#"{{"type":"MutationResponse","requestId":{id},"success":true,"result":{{"answers":[{answers}],"room":8192,{TRACE},"chunks":[]}},"ts":"{}"}}"#,
                timestamp(*at)
            ));
        }
        deployment.drain()?;
        let reads = answered(deployment, 1)?;
        if !reads.is_empty() {
            *at += 1;
            deployment.transition_to(deployment.version.0, &reads, *at);
            deployment.drain()?;
        }
    }
    Err(format!("{n} held fields: the pushes did not end"))
}

/// What a moved page asked and cost.
struct Moved {
    /// The chunk reads of the moved field opened, and the version each asked at.
    reopened: Vec<serde_json::Value>,
    /// The chunk reads still open once the reopened read's answer agrees with the page, and once
    /// a later answer of the row keeps its pair.
    lingering: usize,
    kept: usize,
    /// The pairs the two page answers named, and the moving turn's allocations and engine
    /// operations.
    paged: u64,
    blocks: u64,
    operations: u64,
}

struct Asked {
    deployment: Deployment,
    at: u64,
    firsts: Vec<(u64, String)>,
    quiet: Vec<(u64, String)>,
}

fn asking(dir: &Path, name: &str, n: usize) -> Result<Asked, String> {
    let mut deployment = watching(dir, name, n, None)?;
    let mut at = deployment.version.1.max(FIRST) + 1;
    let quiet = deployment
        .watching
        .iter()
        .map(|(query, id)| {
            (
                *query,
                format!(r#"{{"pageId":"{id}","removed":[],"changes":[],"files":[]}}"#),
            )
        })
        .collect::<Vec<_>>();
    deployment.transition_to(deployment.version.0, &quiet, at);
    deployment.drain()?;
    for row in 0..n {
        typed(&deployment, row)?;
    }
    deployment.input(Input::Call {
        call: 3,
        command: Command::Pull {
            local_progress: true,
        },
    });
    deployment.drain()?;
    at += 1;
    let firsts = answered(&deployment, 1)?;
    Ok(Asked {
        deployment,
        at,
        firsts,
        quiet,
    })
}

/// docs/spec/sync/remote.yaml, Transited. Fail each transaction of the first chunk answer
/// once. No second frame comes to key the record.
pub fn unread(dir: &Path) -> Result<bool, String> {
    use std::sync::atomic::Ordering::Relaxed;
    let mut transitions = Vec::new();
    let mut pushes = Vec::new();
    let mut skip = 0;
    loop {
        let Asked {
            mut deployment,
            at,
            firsts,
            ..
        } = asking(dir, &format!("unread-{skip}"), 1)?;
        if firsts.len() != 1 {
            return Err("expected one chunk subscription".to_owned());
        }
        let before = deployment.driver.transitions();
        let began = storage::TRANSACTIONS.load(Relaxed);
        *storage::UNREAD
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((skip, 1));
        deployment.transition_to(deployment.version.0, &firsts, at);
        let taken = storage::UNREAD
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
            .is_none();
        if taken && deployment.driver.unread().is_some() {
            deployment.driver.resume(value::Time::ZERO);
        }
        deployment.drain()?;
        if deployment.driver.transitions() != before + 1 {
            transitions.push(skip.to_string());
        }
        if deployment.pushes.len() != 1 {
            pushes.push(skip.to_string());
        }
        if !taken {
            println!(
                "held: {skip} injected reads, {} transactions through drain on control",
                storage::TRANSACTIONS.load(Relaxed) - began
            );
            for (gate, failed) in [("one held transition", &transitions), ("one push", &pushes)] {
                println!("{gate}: failed positions [{}]", failed.join(", "));
            }
            return Ok(skip > 0 && transitions.is_empty() && pushes.is_empty());
        }
        skip += 1;
    }
}

fn moved(dir: &Path, n: usize) -> Result<Moved, String> {
    let Asked {
        mut deployment,
        mut at,
        firsts,
        quiet,
    } = asking(dir, &format!("behind-{n}"), n)?;
    deployment.transition_to(deployment.version.0, &firsts, at);
    deployment.drain()?;
    folded(&mut deployment, &mut at, n)?;
    // docs/spec/sync/driver.yaml, Follow: a held row's follow stays current while the row is
    // held, so each row keeps its one read once its fold landed.
    let open = chunk_reads(&deployment).len();
    if open != n {
        return Err(format!(
            "{n} held fields: {open} follow reads open after their folds landed, want one a row"
        ));
    }
    released(&mut deployment, &quiet, &mut at, n)?;
    let field = storage::reference("notes", "r0", "body");
    let query = deployment.watch("pg0").ok_or("pg0 is not watched")?;
    let (blocks, operations, paged) = (
        deployment.blocks,
        deployment.store.maintenance().counters().operations,
        deployment.paged(),
    );
    at += 1;
    deployment.transition_to(deployment.version.0, &[(query, row("xyz", "x"))], at);
    deployment.drain()?;
    let blocks = deployment.blocks - blocks;
    let operations = deployment.store.maintenance().counters().operations - operations;
    let reads = chunk_reads(&deployment);
    let reopened: Vec<serde_json::Value> = reads
        .iter()
        .filter(|(_, read, _)| *read == field)
        .map(|(_, _, version)| version.clone())
        .collect();
    if let Some((asked, _, _)) = reads.iter().find(|(_, read, _)| *read == field) {
        let router = router(&deployment, &field)?;
        at += 1;
        deployment.transition_to(
            deployment.version.0,
            &[(*asked, followed(&started(&router, 2, Some(2), "xyz")))],
            at,
        );
        deployment.drain()?;
    }
    let lingering = chunk_reads(&deployment).len();
    let query = deployment.watch("pg0").ok_or("pg0 is not watched")?;
    at += 1;
    deployment.transition_to(deployment.version.0, &[(query, row("xyz", "moved"))], at);
    deployment.drain()?;
    Ok(Moved {
        reopened,
        lingering,
        kept: chunk_reads(&deployment).len(),
        paged: deployment.paged() - paged,
        blocks,
        operations,
    })
}

/// Quiet answers until a turn releases no settled row: a turn releases a bounded batch of the
/// rows the pushes settled, so the turn measured after it holds the moving answer's work alone.
fn released(
    deployment: &mut Deployment,
    quiet: &[(u64, String)],
    at: &mut u64,
    n: usize,
) -> Result<(), String> {
    for _ in 0..=n {
        let applied = deployment.applied;
        *at += 1;
        deployment.transition_to(deployment.version.0, quiet, *at);
        deployment.drain()?;
        if deployment.applied == applied {
            return Ok(());
        }
    }
    Err(format!(
        "{n} held fields: the settled rows were not released"
    ))
}

/// `pg0`'s answer carrying `r0` at version 2 with `body` and `title`.
fn row(body: &str, title: &str) -> String {
    format!(
        r#"{{"pageId":"pg0","removed":[],"changes":[[{{"table":"notes","rowId":"r0","fields":{{"body":"{body}","title":"{title}"}},"embedded":{{"body":{{"counter":2,"nonce":"0000000000000002"}}}}}}]],"files":[]}}"#
    )
}

pub fn run(dir: &Path) -> Result<bool, String> {
    let n = 100;
    let (small, large) = (moved(dir, n)?, moved(dir, 10 * n)?);
    let asked = serde_json::json!({"counter": 1, "nonce": format!("{:016x}", 1)});
    let reasked =
        |moved: &Moved| moved.reopened.len() == 1 && moved.reopened.first() == Some(&asked);
    let mut held = report(
        "held: a page past its field's chunk answer",
        "chunk reads asked again",
        n,
        count(small.reopened.len()),
        count(large.reopened.len()),
        "1, at the answer's version",
        reasked(&small) && reasked(&large),
    );
    held &= report(
        "held: a page past its field's chunk answer",
        "follow reads open once it agrees",
        n,
        count(small.lingering),
        count(large.lingering),
        "one a held row",
        small.lingering == n && large.lingering == 10 * n,
    );
    held &= report(
        "held: a page that keeps its field's pair",
        "follow reads open",
        n,
        count(small.kept),
        count(large.kept),
        "one a held row",
        small.kept == n && large.kept == 10 * n,
    );
    held &= report(
        "held: a page answer of a held row",
        "pairs taken",
        n,
        i64::try_from(small.paged).unwrap_or(i64::MAX),
        i64::try_from(large.paged).unwrap_or(i64::MAX),
        "one an answer",
        small.paged == 2 && large.paged == 2,
    );
    held &= report(
        "held: a page past its field's chunk answer, the turn",
        "allocations",
        n,
        i64::try_from(small.blocks).unwrap_or(i64::MAX),
        i64::try_from(large.blocks).unwrap_or(i64::MAX),
        "<= 2x",
        large.blocks <= 2 * small.blocks,
    );
    held &= report(
        "held: a page past its field's chunk answer, the turn",
        "engine operations",
        n,
        i64::try_from(small.operations).unwrap_or(i64::MAX),
        i64::try_from(large.operations).unwrap_or(i64::MAX),
        "<= 2x",
        large.operations <= 2 * small.operations,
    );
    Ok(held)
}

fn count(value: usize) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}
