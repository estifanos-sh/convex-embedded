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
use storage::held::Field;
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
    let (carried, foreign) = rotated(dir)?;
    let named = carried > 0 && foreign == 0;
    held &= named;
    println!(
        "stranded: a rotation the held state took over from the store: {carried} pushes carried a \
         held member, {foreign} of them naming a writer other than their replica's (want 0)"
    );
    println!(
        "{}",
        super::gate(
            "Owners",
            "held: a rotation taken over from the store, the held record queued",
            "pushes whose held writer is not their replica's",
            (1, 1),
            (foreign, foreign),
            "= 0, at least one held push",
            named
        )
    );
    Ok(held)
}

/// docs/spec/sync/reclaim.yaml, Rotate, Owners: the store rotates while its held record is queued
/// unsent, the driver's held state taking the fresh writer over only from the store, as a driver
/// that ended between the rotation and its takeover finds it. Every push carrying a held member
/// names the writer of the replica it pushes as, which the deployment checks; counted: the pushes
/// that carried one, and those naming another writer.
fn rotated(dir: &Path) -> Result<(usize, usize), String> {
    let mut deployment = watching(dir, "stranded-rotated", 1, None)?;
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
    deployment
        .store
        .replica()
        .rotate()
        .map_err(|error| error.to_string())?;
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
    let held: Vec<&serde_json::Value> = deployment.requests[sent..]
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
    Ok((held.len(), foreign))
}
