//! A pushed held record its settle has not folded (docs/spec/fields/sequencer.yaml, Lag): `n`
//! watched rows, each with its held body written, its chunk read answered so its record keys, and
//! every record pushed in one call, the call answered
//! applied and each field's follow read then answered with a status showing every record
//! unfolded, as the deployment answers before the settle renders the rows; then each field's
//! follow read answered with every record folded. Counted at `n` and `10n`: the settlements the driver reports owed once the push
//! answered, and once the folds landed; once the push answered, every row deleted on the
//! device, the settlements left owed; and each delete's push then refused, putting every row
//! back, the settlements owed until the folds land and once they did. More runs have the fold refuse every record with a marker
//! (docs/spec/fields/log.yaml, Flipped): one whose marker lands while no status has shown it
//! folded; one whose marker lands before the push's answer, the fold's chunks after; and three
//! whose marker lands before the answer and whose driver's hold of it is then lost: the driver
//! replaced over the same store, as a clear's ended session or an ended client's successor opens
//! one; the store closed without a close and read from disk again; and the push answered running
//! none of its records, then the driver replaced. A driver opened again sends the records again
//! and reads the marker again before their answer. Each counts the settlements left owed, the
//! `rejected` revisions kept, and the markers the next write's call forgets.

use std::path::Path;
use std::sync::Arc;

use remote::{Command, Input};
use storage::{EmbeddedStore, RunEffects, RunFinish, RunPush, RunRoom, RunStart, RunWrite};
use value::{Object, Value};

use super::behind::{FIRST, answered, chunk_reads, followed, router, started, typed, written};
use super::driver::TRACE;
use super::driver::{Deployment, SIGNED_OUT, entered, report, timestamp, watching};

/// What happens between the push and its fold.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Case {
    /// The fold folds every record.
    Folded,
    /// The fold's marker refusing every record lands after the push answered, no status having
    /// shown the records folded.
    After,
    /// The marker lands before the push's answer, the fold's chunks after it.
    Before,
    /// As `Before`, the driver replaced over the same store before the answer.
    Replaced,
    /// As `Before`, the store closed without a close before the answer and read from disk again.
    Crashed,
    /// As `Before`, the push answered running none of its records, then the driver replaced.
    NotRun,
    /// The push answered unfolded, then every row deleted on the device.
    Deleted,
    /// As `Deleted`, each delete's push then refused, so every row stands again.
    Undeleted,
}

impl Case {
    const fn name(self) -> &'static str {
        match self {
            Self::Folded => "lagged",
            Self::After => "lagged-after",
            Self::Before => "lagged-before",
            Self::Replaced => "lagged-replaced",
            Self::Crashed => "lagged-crashed",
            Self::NotRun => "lagged-notrun",
            Self::Deleted => "lagged-deleted",
            Self::Undeleted => "lagged-undeleted",
        }
    }

    /// Whether the marker lands before the push's answer.
    const fn early(self) -> bool {
        matches!(
            self,
            Self::Before | Self::Replaced | Self::Crashed | Self::NotRun
        )
    }
}

/// What one run counted.
struct Lagged {
    /// The settlements owed once the push answered, once each delete's push was refused, and at
    /// the end.
    owed: usize,
    restored: usize,
    left: usize,
    /// The `rejected` revisions kept.
    revisions: usize,
    /// The markers the call after the last fold names forgotten.
    forgotten: usize,
}

/// The open markers read answered with one marker a field the push carried, flipping its record.
fn flipped(deployment: &Deployment) -> Vec<(u64, String)> {
    let request = deployment.requests.last().cloned().unwrap_or_default();
    let mut markers = Vec::new();
    for record in request["records"].as_array().into_iter().flatten() {
        for held in record["h"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|page| page.as_array().into_iter().flatten())
        {
            let (Some(field), Some(counter)) = (held["field"].as_str(), held["counter"].as_f64())
            else {
                continue;
            };
            markers.push(format!(
                r#"{{"id":"m{}","field":"{field}","flipped":[{{"counter":{counter},"code":"EMBEDDED_REJECTED"}}]}}"#,
                markers.len()
            ));
        }
    }
    deployment
        .held
        .iter()
        .filter(|(_, read)| read["kind"] == "markers")
        .map(|(query, _)| (*query, format!(r#"{{"markers":[{}]}}"#, markers.join(","))))
        .collect()
}

/// The driver's settlements owed, as its last tick reported them.
fn settlements(deployment: &Deployment) -> usize {
    deployment
        .pending
        .as_ref()
        .map_or(0, |pending| pending.settlements)
}

/// Answers the push on the wire, each record applied, then each field it carried's follow read
/// with the device's own chunks and its writer's records from the call's first counter unfolded:
/// a push answers no started chunks (docs/spec/fields/merge.yaml, Holds).
fn unfolded(deployment: &mut Deployment, at: &mut u64) -> Result<(), String> {
    let ids = std::mem::take(&mut deployment.pushes);
    if ids.is_empty() {
        return Err("no push went out once the chunk reads answered".to_owned());
    }
    let request = deployment.requests.last().cloned().unwrap_or_default();
    let carried = request.to_string();
    let records = request["records"].as_array().cloned().unwrap_or_default();
    let first = records
        .iter()
        .filter_map(|record| record["c"].as_i64())
        .min()
        .unwrap_or(0);
    let answers = records
        .iter()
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
    let mut follows = Vec::new();
    for (query, field, _) in chunk_reads(deployment) {
        if carried.contains(&field) {
            let router = router(deployment, &field)?;
            follows.push((
                query,
                followed(&started(&router, 1, None, "x").replace(
                    r#""status":null"#,
                    &format!(r#""status":{{"counter":{first}}}"#),
                )),
            ));
        }
    }
    *at += 1;
    deployment.transition_to(deployment.version.0, &follows, *at);
    deployment.drain()
}

/// Answers the push on the wire running none of its records, as a call whose transaction ran
/// none of them does.
fn unrun(deployment: &mut Deployment, at: &mut u64) -> Result<(), String> {
    let ids = std::mem::take(&mut deployment.pushes);
    if ids.is_empty() {
        return Err("no push went out once the chunk reads answered".to_owned());
    }
    *at += 1;
    for id in ids {
        deployment.feed(&format!(
            r#"{{"type":"MutationResponse","requestId":{id},"success":true,"result":{{"answers":[],"room":8192,{TRACE},"chunks":[]}},"ts":"{}"}}"#,
            timestamp(*at)
        ));
    }
    deployment.drain()
}

/// Answers each push on the wire refusing every record it carried.
fn refused(deployment: &mut Deployment, at: &mut u64) -> Result<(), String> {
    let ids = std::mem::take(&mut deployment.pushes);
    if ids.is_empty() {
        return Err("no delete's push went out".to_owned());
    }
    let requests = deployment.requests.len();
    let sent = deployment
        .requests
        .get(requests.saturating_sub(ids.len())..)
        .unwrap_or_default()
        .to_vec();
    *at += 1;
    for (id, request) in ids.into_iter().zip(sent) {
        let answers = request["records"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|record| {
                format!(
                    r#"{{"outcome":"rejected","readyThrough":{},"rows":[],"error":{{"code":"EMBEDDED_REJECTED","reason":"refused"}}}}"#,
                    record["c"].as_i64().unwrap_or(0)
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        deployment.feed(&format!(
            r#"{{"type":"MutationResponse","requestId":{id},"success":true,"result":{{"answers":[{answers}],"room":8192,{TRACE},"chunks":[]}},"ts":"{}"}}"#,
            timestamp(*at)
        ));
    }
    deployment.drain()
}

fn pull(deployment: &mut Deployment) -> Result<(), String> {
    deployment.input(Input::Call {
        call: 3,
        command: Command::Pull {
            local_progress: true,
        },
    });
    deployment.drain()
}

/// The deployment answering a driver opened again on `deployment`'s store as it reads now: the
/// same store where `disk` is not, else the store read from disk again, closed without a close,
/// and laid out for its schema as a host opening it does. The opened driver sends again the
/// records its store holds queued.
#[expect(
    clippy::arc_with_non_send_sync,
    reason = "the store's held fields share their runs by `Rc`; a gate reaches its store on one thread"
)]
pub(super) fn reopened(
    deployment: Deployment,
    dir: &Path,
    name: &str,
    n: usize,
    disk: bool,
) -> Result<Deployment, String> {
    let revisions = deployment.revisions;
    let (store, pages) = deployment.close();
    let store = if disk {
        drop(store);
        let path = dir.join(name).join("store").to_string_lossy().into_owned();
        let inputs =
            crate::fixture::inputs::Inputs::open(&path).map_err(|error| error.to_string())?;
        let store = EmbeddedStore::open(
            &path,
            "",
            SIGNED_OUT,
            value::Entropy::new(inputs.entropy).read(),
            crate::KEY,
            value::Time::ZERO,
        )
        .map_err(|error| error.to_string())?;
        store
            .migration()
            .prepare(&crate::fixture::device::schema())
            .map_err(|error| error.to_string())?;
        Arc::new(store)
    } else {
        store
    };
    let mut deployment = entered(store, value::Entropy::new([9; 32]), n)?.holding(pages);
    deployment.revisions = revisions;
    deployment.drain()?;
    pull(&mut deployment)?;
    if deployment.pushes.is_empty() {
        return Err(format!(
            "the store opened again sent no record again: {}",
            deployment.stall()
        ));
    }
    Ok(deployment)
}

/// Every row `n` deleted on the device, each by its own replicated mutation.
fn deleted(deployment: &Deployment, n: usize) -> Result<(), String> {
    let run = deployment.store.run();
    for row in 0..n {
        (|| {
            run.start(RunStart {
                device: false,
                args: Some(Value::Object(Object::new())),
                call: None,
                push: Some(RunPush {
                    mutation_id: format!("deleted-{row}"),
                    function: "notes:remove".to_owned(),
                    id_paths: Vec::new(),
                    schema_hash: "0".repeat(64),
                    module_graph_hash: "0".repeat(64),
                    handed: None,
                    declared: Vec::new(),
                }),
            })?;
            run.write(
                &RunWrite::Delete {
                    table: "notes".to_owned(),
                    id: format!("r{row}"),
                    root: true,
                },
                RunRoom {
                    read: usize::MAX,
                    written: usize::MAX,
                },
                &[],
            )?;
            run.finish(RunFinish::Returned {
                result: None,
                commit_ts: false,
                effects: RunEffects::default(),
                changes: false,
            })
        })()
        .map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// The markers the call carrying the next write names forgotten: a write of the first row, whose
/// record the call mints, fencing it.
fn forgotten(deployment: &mut Deployment, at: &mut u64) -> Result<usize, String> {
    // docs/spec/sync/reclaim.yaml, Sealed: a store read from disk again seals its retired
    // replica first, a call of no records, answered before the next write's call goes.
    if !deployment.pushes.is_empty() {
        unrun(deployment, at)?;
    }
    written(deployment, 0, "xyz", "forget")?;
    pull(deployment)?;
    if deployment.pushes.is_empty() {
        return Ok(0);
    }
    let request = deployment.requests.last().cloned().unwrap_or_default();
    Ok(request["held"]["forget"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|id| id.as_str().is_some_and(|id| id.starts_with('m')))
        .count())
}

fn lagged(dir: &Path, n: usize, case: Case) -> Result<Lagged, String> {
    let name = format!("{}-{n}", case.name());
    let mut deployment = watching(dir, &name, n, None)?;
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
    pull(&mut deployment)?;
    at += 1;
    let firsts = answered(&deployment, 1)?;
    deployment.transition_to(deployment.version.0, &firsts, at);
    deployment.drain()?;
    if case.early() {
        let markers = flipped(&deployment);
        at += 1;
        deployment.transition_to(deployment.version.0, &markers, at);
        deployment.drain()?;
    }
    if case == Case::NotRun {
        unrun(&mut deployment, &mut at)?;
    }
    if matches!(case, Case::Replaced | Case::Crashed | Case::NotRun) {
        deployment = reopened(deployment, dir, &name, n, case == Case::Crashed)?;
        let markers = flipped(&deployment);
        at = at.max(deployment.version.1) + 1;
        deployment.transition_to(deployment.version.0, &markers, at);
        deployment.drain()?;
    }
    unfolded(&mut deployment, &mut at)?;
    let owed = settlements(&deployment);
    match case {
        Case::Deleted => {
            deleted(&deployment, n)?;
            pull(&mut deployment)?;
            return Ok(Lagged {
                owed,
                restored: 0,
                left: settlements(&deployment),
                revisions: deployment.revisions,
                forgotten: 0,
            });
        }
        Case::Undeleted => {
            deleted(&deployment, n)?;
            pull(&mut deployment)?;
            refused(&mut deployment, &mut at)?;
            pull(&mut deployment)?;
            let restored = settlements(&deployment);
            let folds = answered(&deployment, 2)?;
            at += 1;
            deployment.transition_to(deployment.version.0, &folds, at);
            deployment.drain()?;
            return Ok(Lagged {
                owed,
                restored,
                left: settlements(&deployment),
                revisions: deployment.revisions,
                forgotten: 0,
            });
        }
        Case::After => {
            let markers = flipped(&deployment);
            at += 1;
            deployment.transition_to(deployment.version.0, &markers, at);
            deployment.drain()?;
        }
        Case::Folded | Case::Before | Case::Replaced | Case::Crashed | Case::NotRun => {
            let folds = answered(&deployment, 2)?;
            at += 1;
            deployment.transition_to(deployment.version.0, &folds, at);
            deployment.drain()?;
        }
    }
    let (left, revisions) = (settlements(&deployment), deployment.revisions);
    let forgotten = if case == Case::Folded {
        0
    } else {
        forgotten(&mut deployment, &mut at)?
    };
    Ok(Lagged {
        owed,
        restored: 0,
        left,
        revisions,
        forgotten,
    })
}

/// The settlements owed once every row of a pushed record its settle has not folded was deleted
/// on the device, and once each delete's push was then refused.
fn gone(dir: &Path, n: usize) -> Result<bool, String> {
    let (gone_small, gone_large) = (
        lagged(dir, n, Case::Deleted)?,
        lagged(dir, 10 * n, Case::Deleted)?,
    );
    let mut held = report(
        "held: a pushed record its settle has not folded, its row deleted on the device",
        "settlements owed",
        n,
        count(gone_small.left),
        count(gone_large.left),
        "0",
        gone_small.owed == n
            && gone_large.owed == 10 * n
            && gone_small.left == 0
            && gone_large.left == 0,
    );
    let (back_small, back_large) = (
        lagged(dir, n, Case::Undeleted)?,
        lagged(dir, 10 * n, Case::Undeleted)?,
    );
    held &= report(
        "held: a pushed record its settle has not folded, its row's delete refused",
        "settlements owed",
        n,
        count(back_small.restored),
        count(back_large.restored),
        "one a row",
        back_small.restored == n && back_large.restored == 10 * n,
    );
    held &= report(
        "held: a pushed record its row's delete refused, once its fold landed",
        "settlements owed",
        n,
        count(back_small.left),
        count(back_large.left),
        "0",
        back_small.left == 0 && back_large.left == 0,
    );
    Ok(held)
}

pub fn run(dir: &Path) -> Result<bool, String> {
    // docs/spec/sync/push.yaml, Carried: `10n` records go in one call.
    let n = (1 + value::Limits::PUSH_CONTEXTS - value::Limits::SETTLE_CONTEXTS) / 10;
    let (small, large) = (
        lagged(dir, n, Case::Folded)?,
        lagged(dir, 10 * n, Case::Folded)?,
    );
    let mut held = report(
        "held: a pushed record its settle has not folded",
        "settlements owed",
        n,
        count(small.owed),
        count(large.owed),
        "one a row",
        small.owed == n && large.owed == 10 * n,
    );
    held &= report(
        "held: a pushed record once its fold landed",
        "settlements owed",
        n,
        count(small.left),
        count(large.left),
        "0",
        small.left == 0 && large.left == 0,
    );
    held &= gone(dir, n)?;
    // The revisions a push keeps of its own commits stand in every run alike: a refusal's are the
    // ones past them.
    for (case, name) in [
        (
            Case::After,
            "held: a pushed record the fold refused, no status showing it folded",
        ),
        (
            Case::Before,
            "held: a pushed record the fold refused, its marker before its answer",
        ),
        (
            Case::Replaced,
            "held: a pushed record the fold refused, its marker before its answer, the driver replaced",
        ),
        (
            Case::Crashed,
            "held: a pushed record the fold refused, its marker before its answer, the store crashed",
        ),
        (
            Case::NotRun,
            "held: a pushed record the fold refused, its marker before an answer running none, the driver replaced",
        ),
    ] {
        let (refused_small, refused_large) = (lagged(dir, n, case)?, lagged(dir, 10 * n, case)?);
        let (small_kept, large_kept) = (
            refused_small.revisions.saturating_sub(small.revisions),
            refused_large.revisions.saturating_sub(large.revisions),
        );
        held &= report(
            name,
            "settlements owed",
            n,
            count(refused_small.left),
            count(refused_large.left),
            "0",
            refused_small.left == 0 && refused_large.left == 0,
        );
        held &= report(
            name,
            "rejected revisions past an unrefused push's",
            n,
            count(small_kept),
            count(large_kept),
            "one a row",
            small_kept == n && large_kept == 10 * n,
        );
        held &= report(
            name,
            "markers the next call forgets",
            n,
            count(refused_small.forgotten),
            count(refused_large.forgotten),
            "one a row",
            refused_small.forgotten == n && refused_large.forgotten == 10 * n,
        );
    }
    Ok(held)
}

fn count(value: usize) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}
