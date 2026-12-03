//! A copied store's held field (docs/spec/sync/reclaim.yaml, Wait, Ahead): the device writes a
//! held body, its push 0 unsent until the field's first chunk answer lands; a copy of the store
//! pushed `0`, `1` or `3` pushes under the same writer, so that answer names the copy's admission.
//! Past every push the device holds an answer for, the answer waits while the record is
//! unanswered; the record's push is at or below that admission, so it goes as it stands, its
//! answer (`reclaimed` where the copy pushed, applied where it did not) lands the answer held back,
//! and the store rotates. Counted per copy: the pushes the record's write sent, the answers held
//! back and those still held at the end, whether the store rotated, and the clock the replica's
//! next record mints from once `Ahead` moved it.

use std::path::Path;

use remote::{Command, Input};
use sequence::Writer;
use sequence::chunk::router::Router;
use storage::held::{Field, Phase};
use value::Writer as Bytes;

use super::behind::{chunk_reads, router, typed};
use super::driver::{base64, timestamp, watching};

const FIRST: u64 = 1_762_000_000_000_000_000 / 1024 * 1024;

/// The least clock the deployment lets the writer's next record mint from, past every id the copy
/// minted.
const CLOCK: u64 = 1 << 20;

/// A started chunk answer naming the device's own router and no chunk, the copy's rows folded.
fn started(router: &Router, seed: u128, copied: u64) -> String {
    let mut bytes = Bytes::new();
    router.write(&mut bytes);
    let own = if copied > 0 { r#","own":1"# } else { "" };
    format!(
        r#"{{"kind":"started","control":{{"counter":1,"nonce":"{:016x}"}},"seed":"{seed:032x}","row":{{"digest":"{seed:032x}"}},"router":{{"$bytes":"{}"}},"nested":[],"chunks":[],"maps":[],"status":null{own}}}"#,
        1,
        base64(&bytes.finish())
    )
}

/// The writer's markers answer beside it: `copied` pushes admitted, none named where the copy
/// pushed none.
fn admitted(copied: u64) -> String {
    copied.checked_sub(1).map_or_else(
        || r#"{"markers":[]}"#.to_owned(),
        |ready| format!(r#"{{"markers":[],"ready":{ready},"clock":{CLOCK}}}"#),
    )
}

fn seed(deployment: &super::driver::Deployment, field: &str) -> Result<u128, String> {
    let (seed, _) = deployment
        .store
        .fields()
        .held(&[], |holds| {
            Ok(holds.fields.get(field).and_then(Field::origin))
        })
        .map_err(|error| error.to_string())?;
    Ok(seed.unwrap_or_default())
}

struct Strand {
    /// The pushes the driver sent.
    went: usize,
    /// The chunk answers held back, and those still held back once the pushes were answered.
    deferred: (u64, usize),
    rotated: bool,
    /// The clock the replica's next record mints from once the copy's answer was taken up.
    clock: u64,
}

fn copied(dir: &Path, copied: u64) -> Result<Strand, String> {
    let mut deployment = watching(dir, &format!("stranded-{copied}"), 1, None)?;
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
    typed(&deployment, 0)?;
    let replica = deployment.store.replica_held();
    deployment.input(Input::Call {
        call: 3,
        command: Command::Pull {
            local_progress: true,
        },
    });
    deployment.drain()?;
    let field = storage::reference("notes", "r0", "body");
    let asked = chunk_reads(&deployment)
        .into_iter()
        .find(|(_, read, _)| *read == field)
        .map(|(query, _, _)| query)
        .ok_or("the record's field asks no chunks")?;
    let sent = deployment.requests.len();
    let (router, seed) = (router(&deployment, &field)?, seed(&deployment, &field)?);
    let marked = deployment
        .held
        .iter()
        .filter(|(_, read)| read["kind"] == "markers")
        .map(|(query, _)| (*query, admitted(copied)));
    let answers = std::iter::once((asked, started(&router, seed, copied)))
        .chain(marked)
        .collect::<Vec<_>>();
    at += 1;
    deployment.transition_to(deployment.version.0, &answers, at);
    deployment.drain()?;
    let went = deployment.requests.len() - sent;
    let (_, clock) = deployment
        .store
        .fields()
        .counters()
        .map_err(|error| error.to_string())?;
    for _ in 0..4 {
        let ids = std::mem::take(&mut deployment.pushes);
        if ids.is_empty() {
            break;
        }
        let request = deployment.requests.last().cloned().unwrap_or_default();
        let answers = request["records"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|record| match copied.checked_sub(1) {
                Some(ready) => format!(
                    r#"{{"outcome":"reclaimed","readyThrough":{ready},"rows":[],"effects":{{"inserts":[],"schedules":[],"uploads":[],"revisions":[]}}}}"#
                ),
                None => format!(
                    r#"{{"outcome":"none","readyThrough":{},"rows":[],"effects":{{"inserts":[],"schedules":[],"uploads":[],"revisions":[]}}}}"#,
                    record["c"].as_i64().unwrap_or(0)
                ),
            })
            .collect::<Vec<_>>()
            .join(",");
        at += 1;
        for id in ids {
            deployment.feed(&format!(
                r#"{{"type":"MutationResponse","requestId":{id},"success":true,"result":{{"answers":[{answers}],"room":8192}},"ts":"{}"}}"#,
                timestamp(at)
            ));
        }
        deployment.drain()?;
        deployment.input(Input::Call {
            call: 4,
            command: Command::Pull {
                local_progress: true,
            },
        });
        deployment.drain()?;
    }
    Ok(Strand {
        went,
        deferred: deployment.deferred(),
        rotated: deployment.store.replica_held() != replica,
        clock,
    })
}

pub fn run(dir: &Path) -> Result<bool, String> {
    let mut held = true;
    for pushed in [0, 1, 3] {
        let strand = copied(dir, pushed)?;
        let waits = u64::from(pushed > 0);
        let clocked = pushed < 3 || strand.clock >= CLOCK;
        let ends = strand.went == 1
            && strand.deferred == (waits, 0)
            && strand.rotated == (pushed > 0)
            && clocked;
        held &= ends;
        println!(
            "stranded: a copy that pushed {pushed} pushes: {} push sent on the copy's chunk answer \
             (want 1), {} answer held back and {} still held at the end (want {waits} and 0), \
             rotated {} (want {}), next clock {} (want >= {})",
            strand.went,
            strand.deferred.0,
            strand.deferred.1,
            strand.rotated,
            pushed > 0,
            strand.clock,
            if pushed < 3 { 0 } else { CLOCK },
        );
        println!(
            "{}",
            super::gate(
                "L2",
                &format!(
                    "held: a copy that pushed {pushed} pushes, the device's held record unsent"
                ),
                "pushes sent on the copy's chunk answer, then answers still held",
                (pushed, pushed),
                (strand.went, strand.deferred.1),
                &format!(
                    "1, then 0; {waits} held back, rotated once pushed, clock past the copy's"
                ),
                ends
            )
        );
    }
    let rotation = taken(dir, "stranded-rotated", &|deployment| {
        deployment
            .store
            .replica()
            .rotate()
            .map(drop)
            .map_err(|error| error.to_string())
    })?;
    let named = rotation.carried > 0 && rotation.foreign == 0;
    held &= named;
    println!(
        "stranded: a rotation the held state took over from the store: {} pushes carried a held \
         member, {} of them naming a writer other than their replica's (want 0)",
        rotation.carried, rotation.foreign
    );
    println!(
        "{}",
        super::gate(
            "Owners",
            "held: a rotation taken over from the store, the held record queued",
            "pushes whose held writer is not their replica's",
            (1, 1),
            (rotation.foreign, rotation.foreign),
            "= 0, at least one held push",
            named
        )
    );
    held &= refused(dir)?;
    held &= retaken(dir)?;
    held &= unqueued(dir)?;
    Ok(held)
}

/// What a store's driver did once `setup` moved its store, its held record queued: the pushes
/// that carried a held member and those naming another writer than their replica's, the pushes
/// sent, the driver's ends, whether the replica rotated, the revisions the store kept and the held
/// records its field holds no answer reached and no queued push carries.
struct Taken {
    carried: usize,
    foreign: usize,
    pushed: usize,
    ended: usize,
    rotated: bool,
    revisions: usize,
    pending: usize,
}

/// docs/spec/sync/reclaim.yaml, Rotate, Owners: the device writes a held record, `setup` moves the
/// store (a rotation while the record is queued unsent), and the driver runs four rounds, its held
/// state taking the fresh writer over only from the store, as a driver that ended between the
/// rotation and its takeover finds it. Every push carrying a held member names the writer of the
/// replica it pushes as, which the deployment checks.
fn taken(
    dir: &Path,
    name: &str,
    setup: &dyn Fn(&super::driver::Deployment) -> Result<(), String>,
) -> Result<Taken, String> {
    let mut deployment = watching(dir, name, 1, None)?;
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
    typed(&deployment, 0)?;
    let replica = deployment.store.replica_held();
    let revisions = deployment.revisions;
    setup(&deployment)?;
    let sent = deployment.requests.len();
    for round in 0..4 {
        deployment.input(Input::Call {
            call: 3 + round,
            command: Command::Pull {
                local_progress: true,
            },
        });
        deployment.drain()?;
        let field = storage::reference("notes", "r0", "body");
        let answers = chunk_reads(&deployment)
            .into_iter()
            .filter(|(_, read, _)| *read == field)
            .map(|(query, _, _)| {
                Ok((
                    query,
                    started(&router(&deployment, &field)?, seed(&deployment, &field)?, 0),
                ))
            })
            .chain(
                deployment
                    .held
                    .iter()
                    .filter(|(_, read)| read["kind"] == "markers")
                    .map(|(query, _)| Ok((*query, admitted(0)))),
            )
            .collect::<Result<Vec<_>, String>>()?;
        at += 1;
        deployment.transition_to(deployment.version.0, &answers, at);
        deployment.drain()?;
        let ids = std::mem::take(&mut deployment.pushes);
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
        at += 1;
        for id in ids {
            deployment.feed(&format!(
                r#"{{"type":"MutationResponse","requestId":{id},"success":true,"result":{{"answers":[{answers}],"room":8192}},"ts":"{}"}}"#,
                timestamp(at)
            ));
        }
        deployment.drain()?;
        if round == 0 {
            typed(&deployment, 0)?;
        }
    }
    counted(&deployment, sent, replica, revisions)
}

/// [`Taken`] as `deployment` stands, the pushes counted from request `sent`, the replica and the
/// revisions counted before its setup.
fn counted(
    deployment: &super::driver::Deployment,
    sent: usize,
    replica: Option<[u8; 16]>,
    revisions: usize,
) -> Result<Taken, String> {
    let pushes: Vec<&serde_json::Value> = deployment.requests[sent..]
        .iter()
        .filter(|request| request["records"].is_array())
        .collect();
    let held: Vec<&&serde_json::Value> = pushes
        .iter()
        .filter(|request| request["held"].is_object())
        .collect();
    let foreign = held
        .iter()
        .filter(|request| {
            let replica = request["replicaId"].as_str().unwrap_or_default();
            request["held"]["writer"].as_str()
                != Some(value::Hex::encode(&Writer::replica(replica).0).as_str())
        })
        .count();
    let field = storage::reference("notes", "r0", "body");
    let queue = deployment.store.remote().envelope();
    let mut queued = std::collections::BTreeSet::new();
    let mut next = queue.after(None).map_err(|error| error.to_string())?;
    while let Some(item) = next {
        queued.extend(
            item.push
                .held
                .iter()
                .filter(|row| row.field == field)
                .map(|row| row.counter),
        );
        next = queue
            .after(Some((item.push.commit_seq, item.push.mutation_id.as_str())))
            .map_err(|error| error.to_string())?;
    }
    let (pending, _) = deployment
        .store
        .fields()
        .held(&[], |holds| {
            Ok(holds.fields.get(&field).map_or(0, |field| {
                field
                    .recorded()
                    .filter(|record| {
                        record.phase != Phase::Sent
                            && !record.answered
                            && !queued.contains(&record.counter)
                    })
                    .count()
            }))
        })
        .map_err(|error| error.to_string())?;
    Ok(Taken {
        carried: held.len(),
        foreign,
        pushed: pushes.len(),
        ended: deployment.ended,
        rotated: deployment.store.replica_held() != replica,
        revisions: deployment.revisions - revisions,
        pending,
    })
}

/// docs/spec/sync/reclaim.yaml, Rotate: a rotation whose held field's take-over refuses, as one
/// no index is left to retire its writer under does, commits: the record it was to move leaves
/// the field refused, kept as a `rejected` revision, its push goes as its stub, and the queue
/// moves on. Counted: whether the rotation committed, the driver's ends, the pushes sent, the
/// revisions kept.
fn refused(dir: &Path) -> Result<bool, String> {
    let mut committed = true;
    let taken = taken(dir, "stranded-refused", &|deployment| {
        storage::REFUSE.store(true, std::sync::atomic::Ordering::Relaxed);
        if let Err(error) = deployment.store.replica().rotate() {
            println!("stranded: the refused take-over's rotation failed: {error}");
        }
        Ok(())
    })?;
    committed &= taken.rotated;
    let ends = committed && taken.ended == 0 && taken.pushed > 0 && taken.foreign == 0;
    println!(
        "stranded: a rotation whose held field's take-over refused: rotated {} (want true), {} \
         driver ends (want 0), {} pushes sent (want > 0), {} naming another writer (want 0), {} \
         revisions kept, {} held records left",
        taken.rotated, taken.ended, taken.pushed, taken.foreign, taken.revisions, taken.pending
    );
    println!(
        "{}",
        super::gate(
            "Refused",
            "held: a rotation whose field's take-over refuses, the held record queued",
            "driver ends, then pushes sent",
            (1, 1),
            (taken.ended, taken.pushed),
            "rotated; 0 ends, at least one push, none foreign",
            ends
        )
    );
    Ok(ends)
}

/// docs/spec/sync/reclaim.yaml, Rotate: a store whose rotation left its held field under the
/// writer it retired, which a later open then succeeded with the fresh writer (`write_as`, as the
/// store before its rotation took its fields over did), its queued record retired with the
/// writer whose replica the deployment reclaimed. The driver's start takes the record over to the
/// fresh writer, and its push goes. Counted: the driver's ends, the pushes carrying a held member
/// and those naming another writer than their replica's.
fn retaken(dir: &Path) -> Result<bool, String> {
    let taken = taken(dir, "stranded-retaken", &|deployment| {
        storage::UNTAKEN.store(true, std::sync::atomic::Ordering::Relaxed);
        let rotated = deployment
            .store
            .replica()
            .rotate()
            .map_err(|error| error.to_string())?;
        let fresh = Writer::replica(&value::Hex::encode(&rotated.id));
        let field = storage::reference("notes", "r0", "body");
        deployment
            .store
            .fields()
            .held(std::slice::from_ref(&field), |holds| {
                if let Some(held) = holds.fields.get_mut(&field) {
                    held.write_as(fresh)?;
                }
                Ok(())
            })
            .map(drop)
            .map_err(|error| error.to_string())
    })?;
    let ends = taken.ended == 0 && taken.carried > 0 && taken.foreign == 0;
    println!(
        "stranded: a record a fresh writer retired after its rotation: {} driver ends (want 0), \
         {} pushes carried a held member (want > 0), {} naming another writer (want 0)",
        taken.ended, taken.carried, taken.foreign
    );
    println!(
        "{}",
        super::gate(
            "Retaken",
            "held: a record retired with the writer its rotation reclaimed, queued",
            "driver ends, then held pushes",
            (1, 1),
            (taken.ended, taken.carried),
            "0 ends, at least one held push, none foreign",
            ends
        )
    );
    Ok(ends)
}

/// docs/spec/sync/reclaim.yaml, Rotate: a held record whose push the store settled without its
/// field hearing (the settlement's own write, no verdicts, as an asked carrier's push settles),
/// then a rotation. The record is answered, awaiting its status under the writer it was written
/// under, never moved to the fresh writer with no push to carry it. Counted: the held records the
/// field holds no answer reached and no queued push carries, and the revisions kept.
fn unqueued(dir: &Path) -> Result<bool, String> {
    let taken = taken(dir, "stranded-unqueued", &|deployment| {
        let store = &deployment.store;
        let front = store
            .remote()
            .envelope()
            .after(None)
            .map_err(|error| error.to_string())?
            .ok_or("the record's push is not queued")?;
        store
            .remote()
            .settlement()
            .write(&storage::RemoteSettlementWrite {
                mutation_id: front.push.mutation_id.clone(),
                expected_commit_seq: front.push.commit_seq,
                now_ms: 0,
                outcome: storage::RemoteSettlementOutcome::Rejected {
                    rejection: storage::Rejection::Rejected,
                    schedules: Vec::new(),
                    targets: Vec::new(),
                    projections: Vec::new(),
                },
                rows: Some(storage::SettledRows::Refused {
                    data: None,
                    reclaimed: false,
                }),
                observed: None,
            })
            .map_err(|error| error.to_string())?;
        store
            .replica()
            .rotate()
            .map(drop)
            .map_err(|error| error.to_string())
    })?;
    let ends = taken.ended == 0 && taken.pending == 0;
    println!(
        "stranded: a held record whose push settled unheard, then a rotation: {} driver ends \
         (want 0), {} held records no queued push carries (want 0), {} revisions kept",
        taken.ended, taken.pending, taken.revisions
    );
    println!(
        "{}",
        super::gate(
            "Unqueued",
            "held: a record whose push settled unheard, then a rotation",
            "driver ends, then unanswered held records no push carries",
            (1, 1),
            (taken.ended, taken.pending),
            "0 ends, 0 records",
            ends
        )
    );
    Ok(ends)
}
