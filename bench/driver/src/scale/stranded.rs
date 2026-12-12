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

use super::behind::{chunk_reads, followed, router, typed, written};
use super::driver::TRACE;
use super::driver::{base64, timestamp, watching};

const FIRST: u64 = 1_762_000_000_000_000_000 / 1024 * 1024;

/// The least clock the deployment lets the writer's next record mint from, past every id the copy
/// minted.
const CLOCK: u64 = 1 << 20;

/// The row's follow answered with a started chunk answer naming the device's own router and no
/// chunk, the copy's rows folded (docs/spec/sync/driver.yaml, Follow).
fn started(router: &Router, seed: u128, copied: u64) -> String {
    let mut bytes = Bytes::new();
    router.write(&mut bytes);
    let own = if copied > 0 { r#","own":1"# } else { "" };
    followed(&format!(
        r#"{{"kind":"started","control":{{"counter":1,"nonce":"{:016x}"}},"seed":"{seed:032x}","row":{{"digest":"{seed:032x}"}},"router":{{"$bytes":"{}"}},"nested":[],"chunks":[],"maps":[],"status":null{own}}}"#,
        1,
        base64(&bytes.finish())
    ))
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
    /// The pushes the driver sent, and of those the ones sent while the writer's markers read
    /// stood failed.
    went: usize,
    failing: usize,
    /// The chunk answers held back, and those still held back once the pushes were answered.
    deferred: (u64, usize),
    rotated: bool,
    /// The clock the replica's next record mints from once the copy's answer was taken up.
    clock: u64,
}

/// A copy that pushed `copied` pushes; where `recovered`, the first chunk answer arrives beside a
/// failed markers read, which the next transition answers.
fn copied(dir: &Path, copied: u64, recovered: bool) -> Result<Strand, String> {
    let recovering = if recovered { "-recovered" } else { "" };
    let mut deployment = watching(dir, &format!("stranded-{copied}{recovering}"), 1, None)?;
    deployment.markers = deployment.markers.filter(|_| !recovered);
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
        .map(|(query, _)| (*query, admitted(copied)))
        .collect::<Vec<_>>();
    let answer = (asked, started(&router, seed, copied));
    at += 1;
    let failing = if recovered {
        recover(&mut deployment, &answer, &marked, at)? - sent
    } else {
        let answers = std::iter::once(answer).chain(marked).collect::<Vec<_>>();
        deployment.transition_to(deployment.version.0, &answers, at);
        deployment.drain()?;
        0
    };
    at += u64::from(recovered);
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
                r#"{{"type":"MutationResponse","requestId":{id},"success":true,"result":{{"answers":[{answers}],"room":8192,{TRACE}}},"ts":"{}"}}"#,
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
        failing,
        deferred: deployment.deferred(),
        rotated: deployment.store.replica_held() != replica,
        clock,
    })
}

/// The chunk answer `answer` given beside the failed `marked` reads, which recover at the next
/// transition, the chunk answer unchanged (docs/spec/sync/driver.yaml, Follow), at deployment
/// times `at` and the one after; the pushes the driver had sent while they stood failed.
fn recover(
    deployment: &mut super::driver::Deployment,
    answer: &(u64, String),
    marked: &[(u64, String)],
    at: u64,
) -> Result<usize, String> {
    if marked.is_empty() {
        return Err("the writer's markers read was not opened".to_owned());
    }
    let (query_set, ts) = deployment.version;
    let failed = marked.iter().map(|(query, _)| {
        format!(
            r#"{{"type":"QueryFailed","queryId":{query},"errorMessage":"markers failed","logLines":[]}}"#
        )
    });
    let modifications = std::iter::once(format!(
        r#"{{"type":"QueryUpdated","queryId":{},"value":{},"logLines":[]}}"#,
        answer.0, answer.1
    ))
    .chain(failed)
    .collect::<Vec<_>>()
    .join(",");
    deployment.feed(&format!(
        r#"{{"type":"Transition","startVersion":{{"querySet":{query_set},"identity":0,"ts":"{}"}},"endVersion":{{"querySet":{query_set},"identity":0,"ts":"{}"}},"modifications":[{modifications}]}}"#,
        timestamp(ts),
        timestamp(at)
    ));
    deployment.version = (query_set, at);
    deployment.drain()?;
    let failing = deployment.requests.len();
    deployment.transition_to(query_set, marked, at + 1);
    deployment.drain()?;
    Ok(failing)
}

pub fn run(dir: &Path) -> Result<bool, String> {
    let mut held = true;
    held &= recovered(dir)?;
    for pushed in [0, 1, 3] {
        let strand = copied(dir, pushed, false)?;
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
    held &= retaken(dir, false)?;
    held &= retaken(dir, true)?;
    held &= owners(dir)?;
    held &= unqueued(dir)?;
    held &= remint(dir)?;
    Ok(held)
}

/// docs/spec/sync/driver.yaml, Follow; docs/spec/sync/remote.yaml, Transited: the device's held
/// record waits on its field's first chunk answer, which arrives beside a failed markers read of
/// its writer; the answer waits for the writer's admission, and the push goes once the markers
/// read recovers, the chunk answer never sent again. Counted: the pushes sent while the markers
/// read stood failed, and once it recovered.
fn recovered(dir: &Path) -> Result<bool, String> {
    let strand = copied(dir, 0, true)?;
    let ends = strand.failing == 0 && strand.went == 1 && strand.deferred.1 == 0;
    println!(
        "stranded: a first chunk answer beside a failed markers read: {} pushes sent while it \
         failed (want 0), {} once it recovered (want 1), {} answers still held (want 0)",
        strand.failing, strand.went, strand.deferred.1
    );
    println!(
        "{}",
        super::gate(
            "Follow",
            "held: a first chunk answer beside a failed markers read, then its recovery",
            "pushes sent while the markers read failed, then once it recovered",
            (1, 1),
            (strand.failing, strand.went),
            "0, then 1",
            ends
        )
    );
    Ok(ends)
}

/// docs/spec/sync/reclaim.yaml, Taken, Rotate: the device's held record queued, its push answered
/// `taken`, a later record queued meanwhile; the driver rotates at its next due, every queued
/// record moved to the fresh writer, and goes on. Counted: whether the store rotated, the driver's
/// ends, the pushes sent and those carrying a held member, those naming another writer than their
/// replica's, and the held records no answer reached and no queued push carries, read by a walk
/// of the whole queue.
fn remint(dir: &Path) -> Result<bool, String> {
    let taken = answered(dir, "stranded-taken", &|_| Ok(()), "taken")?;
    let ends = taken.rotated
        && taken.ended == 0
        && taken.carried > 0
        && taken.foreign == 0
        && taken.pending == 0;
    println!(
        "stranded: a held push answered taken, a later record queued: rotated {} (want true), {} \
         driver ends (want 0), {} pushes sent, {} carried a held member (want > 0), {} naming \
         another writer (want 0), {} held records no queued push carries (want 0), {} revisions \
         kept",
        taken.rotated,
        taken.ended,
        taken.pushed,
        taken.carried,
        taken.foreign,
        taken.pending,
        taken.revisions
    );
    println!(
        "{}",
        super::gate(
            "Taken",
            "held: a push answered taken, a later record queued",
            "driver ends, then held records no queued push carries",
            (1, 1),
            (taken.ended, taken.pending),
            "rotated; 0 ends, 0 records, a held push, none foreign",
            ends
        )
    );
    Ok(ends)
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
    /// The revisions those events named, each counted once.
    archived: usize,
    /// The revision events reported beside a change of their row.
    rendered: usize,
    /// The revision events, and those beside a change of their row, reported before the deployment
    /// answered any push: in the turn the take-over ran.
    early: (usize, usize),
    /// Each revision event by the round it was reported in and its revision, the revisions
    /// numbered in the order they were first named.
    order: String,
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
    answered(dir, name, setup, "none")
}

/// [`taken`], the first push of the first round answered `first`; the record written after that
/// round's answers is another mutation's, as every queued push's id is its own.
fn answered(
    dir: &Path,
    name: &str,
    setup: &dyn Fn(&super::driver::Deployment) -> Result<(), String>,
    first: &str,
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
    let revisions = (
        deployment.revisions,
        deployment.revised.len(),
        deployment.rendered,
    );
    setup(&deployment)?;
    let sent = deployment.requests.len();
    let mut early = (0, 0);
    let mut rounds = Vec::new();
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
            .chain(
                deployment
                    .held
                    .iter()
                    .filter(|(_, read)| read["kind"] == "status")
                    .map(|(query, _)| Ok((*query, r#"{"status":null}"#.to_owned()))),
            )
            .collect::<Result<Vec<_>, String>>()?;
        at += 1;
        deployment.transition_to(deployment.version.0, &answers, at);
        deployment.drain()?;
        if round == 0 {
            early = (
                deployment.revised.len() - revisions.1,
                deployment.rendered - revisions.2,
            );
        }
        let ids = std::mem::take(&mut deployment.pushes);
        let request = deployment.requests.last().cloned().unwrap_or_default();
        let answers = request["records"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(at, record)| {
                format!(
                    r#"{{"outcome":"{}","readyThrough":{},"rows":[],"effects":{{"inserts":[],"schedules":[],"uploads":[],"revisions":[]}}}}"#,
                    if round == 0 && at == 0 { first } else { "none" },
                    record["c"].as_i64().unwrap_or(0)
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        at += 1;
        for id in ids {
            deployment.feed(&format!(
                r#"{{"type":"MutationResponse","requestId":{id},"success":true,"result":{{"answers":[{answers}],"room":8192,{TRACE}}},"ts":"{}"}}"#,
                timestamp(at)
            ));
        }
        deployment.drain()?;
        rounds.push(deployment.revised.len());
        if round == 0 {
            written(&deployment, 0, "xy", "behind-0-later")?;
        }
    }
    let mut taken = counted(&deployment, sent, replica, revisions)?;
    taken.early = early;
    taken.order = order(&deployment.revised[revisions.1..], revisions.1, &rounds);
    Ok(taken)
}

/// [`Taken::order`] of the revision events `revised`, the first of them the harness's event
/// `base`, each round's last event before `rounds` of it.
fn order(revised: &[String], base: usize, rounds: &[usize]) -> String {
    let mut named: Vec<&String> = Vec::new();
    revised
        .iter()
        .enumerate()
        .map(|(at, revision)| {
            let round = rounds
                .iter()
                .position(|through| base + at < *through)
                .unwrap_or(rounds.len());
            let letter = named
                .iter()
                .position(|seen| *seen == revision)
                .unwrap_or_else(|| {
                    named.push(revision);
                    named.len() - 1
                });
            format!("round {round}: revision {}", letter + 1)
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// [`Taken`] as `deployment` stands, the pushes counted from request `sent`, the replica and the
/// revisions counted before its setup.
fn counted(
    deployment: &super::driver::Deployment,
    sent: usize,
    replica: Option<[u8; 16]>,
    (revisions, revised, rendered): (usize, usize, usize),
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
                    .filter(|record| !record.stage.landed() && !queued.contains(&record.counter))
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
        archived: deployment.revised[revised..]
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        rendered: deployment.rendered - rendered,
        early: (0, 0),
        order: String::new(),
        pending,
    })
}

/// docs/spec/sync/reclaim.yaml, Rotate: a rotation that left its held field under the writer it
/// retired ([`storage::UNTAKEN`]), whose take-over by the driver's start refuses, as one no index is
/// left to retire its writer under does: the record it was to move leaves the field refused, kept
/// as a `rejected` revision, its push goes as its stub, and the queue moves on. The driver reports
/// the revision with the row it rendered (docs/spec/principles.yaml, `NoLoss`). Counted: whether the
/// store rotated, the driver's ends, the pushes sent, the revision events, the revisions they name
/// and those reported beside their row.
fn refused(dir: &Path) -> Result<bool, String> {
    let taken = taken(dir, "stranded-refused", &|deployment| {
        storage::UNTAKEN.store(true, std::sync::atomic::Ordering::Relaxed);
        deployment
            .store
            .replica()
            .rotate()
            .map_err(|error| error.to_string())?;
        storage::REFUSE.store(true, std::sync::atomic::Ordering::Relaxed);
        Ok(())
    })?;
    // docs/spec/mutations/revisions.yaml, Archive: the refused record's revision, and the later
    // record's, which writes back what the refusal took out of the view and settles `none`.
    let kept = taken.early == (1, 1) && taken.archived == 2;
    let ends = taken.rotated && taken.ended == 0 && taken.pushed > 0 && taken.foreign == 0;
    println!(
        "stranded: a rotation whose held field's take-over refused: rotated {} (want true), {} \
         driver ends (want 0), {} pushes sent (want > 0), {} naming another writer (want 0), {} \
         revision events in the take-over's turn, {} beside their row (want 1, 1), {} in all \
         naming {} revisions (want 2), {} beside their row, {} held records left",
        taken.rotated,
        taken.ended,
        taken.pushed,
        taken.foreign,
        taken.early.0,
        taken.early.1,
        taken.revisions,
        taken.archived,
        taken.rendered,
        taken.pending
    );
    println!(
        "stranded: the refused take-over's revision events: {}",
        taken.order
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
    println!(
        "{}",
        super::gate(
            "Refused",
            "held: a rotation whose field's take-over refuses, the held record queued",
            "revision events in the take-over's turn, then those beside their rendered row",
            (1, 1),
            taken.early,
            "1 revision of the 1 refused record, reported with its row; 2 revisions in all",
            kept
        )
    );
    Ok(ends && kept)
}

/// docs/spec/sync/reclaim.yaml, Rotate: a store whose rotation left its held field under the
/// writer it retired, which a later open then succeeded with the fresh writer (`write_as`, as the
/// store before its rotation took its fields over did), its queued record retired with the
/// writer whose replica the deployment reclaimed. The driver's start takes the record over to the
/// fresh writer, and its push goes; where the take-over `refuses`, the record leaves the field
/// refused and the driver reports its revision with the row it rendered. Counted: the driver's
/// ends, the pushes carrying a held member and those naming another writer than their replica's,
/// the revision events and those beside their row.
fn retaken(dir: &Path, refuses: bool) -> Result<bool, String> {
    let name = if refuses {
        "stranded-retaken-refused"
    } else {
        "stranded-retaken"
    };
    let taken = taken(dir, name, &|deployment| {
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
            .map_err(|error| error.to_string())?;
        storage::REFUSE.store(refuses, std::sync::atomic::Ordering::Relaxed);
        Ok(())
    })?;
    let want = usize::from(refuses);
    // docs/spec/mutations/revisions.yaml, Archive: the later record writes the value the moved
    // record shows, naming no held change, and keeps none; where the take-over refused, it writes
    // back what the refusal took out of the view and keeps its own.
    let kept = taken.early == (want, want) && taken.archived == 1 + want;
    let ends = taken.ended == 0 && taken.foreign == 0 && (refuses || taken.carried > 0);
    println!(
        "stranded: a record a fresh writer retired after its rotation{}: {} driver ends (want 0), \
         {} pushes carried a held member, {} naming another writer (want 0), {} revision events in \
         the take-over's turn, {} beside their row (want {want} each), {} in all naming {} \
         revisions (want {}), {} beside their row",
        if refuses {
            ", its take-over refused"
        } else {
            ""
        },
        taken.ended,
        taken.carried,
        taken.foreign,
        taken.early.0,
        taken.early.1,
        taken.revisions,
        taken.archived,
        1 + want,
        taken.rendered
    );
    println!(
        "stranded: the retaken record's revision events{}: {}",
        if refuses {
            ", its take-over refused"
        } else {
            ""
        },
        taken.order
    );
    let held = if refuses {
        "held: a record retired with the writer its rotation reclaimed, its take-over refused"
    } else {
        "held: a record retired with the writer its rotation reclaimed, queued"
    };
    println!(
        "{}",
        super::gate(
            "Retaken",
            held,
            "driver ends, then held pushes",
            (1, 1),
            (taken.ended, taken.carried),
            "0 ends, none foreign, a held push where it moved",
            ends
        )
    );
    println!(
        "{}",
        super::gate(
            "Retaken",
            held,
            "revision events in the take-over's turn, then those beside their rendered row",
            (1, 1),
            taken.early,
            &format!("{want}, each with its row; {} revisions in all", 1 + want),
            kept
        )
    );
    Ok(ends && kept)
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
                mutation_id: &front.push.mutation_id,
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

/// The take-over [`owners`] counted at one count of retired writers: the records its field held,
/// the records and retired writers the take-over walked, the records it released.
struct Swept {
    records: usize,
    walked: u64,
    released: usize,
    /// The records no answer reached under a retired writer, then under the current one, and of
    /// those the minted ones (sent once, so a take-over releases them to be minted again): before
    /// the take-over, then after.
    standing: [(usize, usize, usize); 2],
}

/// [`Swept::standing`] as the field `field` stands.
fn standing(
    deployment: &super::driver::Deployment,
    field: &str,
) -> Result<(usize, usize, usize), String> {
    let (standing, _) = deployment
        .store
        .fields()
        .held(&[], |holds| {
            Ok(holds.fields.get(field).map_or((0, 0, 0), |held| {
                held.recorded()
                    .filter(|record| !record.stage.landed())
                    .fold((0, 0, 0), |(retired, current, minted), record| {
                        let under = held.owners().of(record.counter).is_some();
                        (
                            retired + usize::from(under),
                            current + usize::from(!under),
                            minted + usize::from(record.stage.phase() == Phase::Minted),
                        )
                    })
            }))
        })
        .map_err(|error| error.to_string())?;
    Ok(standing)
}

/// A held field writing two records under each of `retired` writers, each retired by a rotation
/// that left the field under it ([`storage::UNTAKEN`]) and succeeded at the field by the fresh one
/// (`write_as`, as [`retaken`] does), every record but the last writer's answered; then the
/// store's take-over of its current writer (`retake`).
fn swept(dir: &Path, retired: usize) -> Result<Swept, String> {
    use std::sync::atomic::Ordering::Relaxed;
    let deployment = watching(dir, &format!("stranded-owners-{retired}"), 1, None)?;
    let field = storage::reference("notes", "r0", "body");
    for writer in 0..retired {
        for record in 0..2 {
            written(
                &deployment,
                0,
                &format!("w{writer}r{record}"),
                &format!("owners-{writer}-{record}"),
            )?;
        }
        storage::UNTAKEN.store(true, Relaxed);
        let rotated = deployment
            .store
            .replica()
            .rotate()
            .map_err(|error| error.to_string())?;
        let fresh = Writer::replica(&value::Hex::encode(&rotated.id));
        let last = writer + 1 == retired;
        deployment
            .store
            .fields()
            .held(std::slice::from_ref(&field), |holds| {
                if let Some(held) = holds.fields.get_mut(&field) {
                    if !last {
                        let counters: Vec<i64> =
                            held.recorded().map(|record| record.counter).collect();
                        for counter in counters {
                            held.answered(counter);
                        }
                    }
                    held.write_as(fresh)?;
                }
                Ok(())
            })
            .map_err(|error| error.to_string())?;
    }
    let (records, _) = deployment
        .store
        .fields()
        .held(&[], |holds| {
            Ok(holds
                .fields
                .get(&field)
                .map_or(0, |held| held.recorded().count()))
        })
        .map_err(|error| error.to_string())?;
    let before = standing(&deployment, &field)?;
    storage::STRANDED.store(0, Relaxed);
    let released = deployment
        .store
        .replica()
        .retake()
        .map_err(|error| error.to_string())?;
    let walked = storage::STRANDED.load(Relaxed);
    Ok(Swept {
        records,
        walked,
        released: released.0.len(),
        standing: [before, standing(&deployment, &field)?],
    })
}

/// docs/spec/sync/reclaim.yaml, Rotate, Owners; docs/spec/principles.yaml, Cost: the store's
/// take-over walks each held record once beside the retired writers, whatever their count.
/// Counted at 4 and 40 retired writers: the walk's steps per record the field holds (x100), which
/// may grow at most twofold, and the records released.
fn owners(dir: &Path) -> Result<bool, String> {
    let small = swept(dir, 4)?;
    let large = swept(dir, 40)?;
    let per = |swept: &Swept| swept.walked * 100 / (swept.records.max(1) as u64);
    println!(
        "stranded: a take-over over 4 and 40 retired writers: {} and {} records held, {} and {} \
         walk steps ({} and {} per 100 records), {} and {} released",
        small.records,
        large.records,
        small.walked,
        large.walked,
        per(&small),
        per(&large),
        small.released,
        large.released
    );
    for (retired, swept) in [(4, &small), (40, &large)] {
        let [
            (retired_before, current_before, minted_before),
            (retired_after, current_after, minted_after),
        ] = swept.standing;
        println!(
            "stranded: the take-over over {retired} retired writers: unanswered records under a \
             retired writer {retired_before} -> {retired_after}, under the current one \
             {current_before} -> {current_after}, minted {minted_before} -> {minted_after}"
        );
    }
    Ok(super::flat(
        "Owners",
        "held: a take-over over retired writers, the last one's records unanswered",
        "walk steps per 100 held records",
        4,
        per(&small),
        per(&large),
    ))
}
