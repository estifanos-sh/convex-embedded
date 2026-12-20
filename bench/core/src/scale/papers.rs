//! `papers <pack> <socket> [seeds | from-to | grow <seed>] [inserts] [dir]`: the `inserts`
//! product check (`packages/embedded/bench/inserts.ts`) in process, over the deployment's own
//! code (`heavy.rs`, `packages/embedded/bench/oracle/socket.ts`). The deployment creates a paper,
//! whose body is a list of block ids nested in an object; online, the device watches its outline
//! and inserts `inserts` blocks one after another, each after the last (`papers:insert`), its
//! pushes answered every `every` inserts, a seed's draw. A Convex id is long enough that the list
//! passes a chunk's bound at about 130 blocks, so the deployment's folds re-key the nested list as
//! the device's records land (docs/spec/fields/log.yaml, Repointed). Judged: the deployment holds
//! every block in the device's order, the device's watch is handed the deployment's outline, and
//! the replication driver never ends (principles.NoLoss), no push fails `EMBEDDED_INVARIANT` (a
//! deployment fault the device would hide by halving its calls; the pushes and the records they
//! carried are reported), and the deployment runs fewer settle jobs
//! than blocks inserted, for a field a push starts and folds itself is not woken
//! (docs/spec/fields/log.yaml, Settled; the `inserts` check's settle jobs). `grow` runs one seed at
//! `inserts` and ten times as many, its pulls' documents read per run within 1.5x of each other,
//! the `inserts` check's `pullReadPerCall`.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreEffect, CoreInput};
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

/// The ratio of the pulls' documents read per run at 10N over N past which they grow with the
/// list (`packages/embedded/bench/inserts.ts`, `LINEAR`).
const LINEAR: f64 = 1.5;

/// The batching a seed draws: its pushes answered every so many inserts, 0 once after the last.
const EVERY: [usize; 7] = [1, 3, 8, 20, 40, 100, 0];

fn object(entries: &[(&str, Value)]) -> Value {
    let mut object = Object::new();
    for (key, value) in entries {
        object.insert(*key, value.clone());
    }
    Value::Object(object)
}

/// The block ids an outline answered.
fn ids(answer: &Value) -> Result<Vec<String>, String> {
    let Value::Array(items) = answer else {
        return Err(format!("papers:outline answered {answer:?}"));
    };
    items
        .iter()
        .map(|item| match item {
            Value::String(id) => Ok(id.clone()),
            other => Err(format!("a block id that is not a string: {other:?}")),
        })
        .collect()
}

/// The outline the deployment holds of `paper`, read over a connection of its own.
fn deployed(socket: &mut Socket, paper: &str) -> Result<Vec<String>, String> {
    let frame = serde_json::json!({
        "type": "ModifyQuerySet",
        "baseVersion": 0,
        "newVersion": 1,
        "modifications": [{ "type": "Add", "queryId": 0, "udfPath": "papers:outline", "args": [{ "paper": paper }] }],
    });
    let answered = socket.read(&frame.to_string())?;
    let transition: serde_json::Value = answered
        .first()
        .and_then(|text| serde_json::from_str(text).ok())
        .ok_or("the deployment answered no transition")?;
    transition["modifications"][0]["value"]
        .as_array()
        .ok_or_else(|| format!("papers:outline answered {transition}"))?
        .iter()
        .map(|id| {
            id.as_str()
                .map(str::to_owned)
                .ok_or_else(|| format!("a deployed block id {id}"))
        })
        .collect()
}

/// The deployment's settle functions, as its scheduler names their jobs.
const SETTLE: &str = "_embedded/transport/_settle:";

/// The settle jobs `ran` holds past `before`, by function.
fn settles(ran: &BTreeMap<String, u64>, before: &BTreeMap<String, u64>) -> BTreeMap<String, u64> {
    ran.iter()
        .filter(|(name, _)| name.starts_with(SETTLE))
        .map(|(name, runs)| {
            let past = before.get(name).copied().unwrap_or(0);
            (name.clone(), runs.saturating_sub(past))
        })
        .filter(|(_, runs)| *runs > 0)
        .collect()
}

struct Papers {
    /// The pushes the device sent while it inserted, and the records they carried.
    pushes: u64,
    records: u64,
    /// The code and message of each push the deployment failed.
    failed: Vec<String>,
    every: usize,
    settles: BTreeMap<String, u64>,
    /// The core's subscription runs while it inserted and the documents they read, by kind.
    pulls: BTreeMap<String, (u64, u64)>,
    deployed: usize,
    watched: Option<usize>,
    ordered: bool,
    failures: Vec<String>,
}

impl Papers {
    fn pass(&self, inserts: usize) -> bool {
        self.deployed == inserts
            && self.watched == Some(inserts)
            && self.ordered
            && self.failures.is_empty()
            && !self
                .failed
                .iter()
                .any(|failed| failed.starts_with("EMBEDDED_INVARIANT"))
            && usize::try_from(self.settles.values().sum::<u64>())
                .is_ok_and(|settles| settles < inserts)
    }
}

fn papers(
    pack: &str,
    program: &str,
    dir: &Path,
    seed: u64,
    inserts: usize,
) -> Result<Papers, String> {
    let every = EVERY[usize::try_from(seed).unwrap_or(0) % EVERY.len()];
    let path = dir.join(format!("papers-{seed}"));
    let mut socket = Socket::open(program)?;
    // Created before the device's session opens: another client's mutation on the socket the
    // session shares would move the versions its transitions start from.
    let paper = socket.write(
        "papers:create",
        &serde_json::json!({ "run": format!("r:papers:{seed}") }),
    )?;
    let paper = paper
        .as_str()
        .ok_or_else(|| format!("papers:create answered {paper}"))?
        .to_owned();
    let mut driven = Driven::opened(pack, &path, true, &|_| Ok(()))?;
    driven.heard = Some(Vec::new());
    let ran = (|| -> Result<Papers, String> {
        socket.answer(&mut driven)?;
        let args = object(&[("paper", Value::String(paper.clone()))]);
        driven.published = Some(Vec::new());
        driven.drive(vec![
            CoreInput::Watch {
                watch: 1,
                provider: 0,
                request: request(CallKind::Query, "papers:outline", &args),
                hosted: true,
            },
            CoreInput::Watch {
                watch: 2,
                provider: 0,
                request: request(CallKind::Query, "papers:get", &args),
                hosted: true,
            },
        ])?;
        socket.answer(&mut driven)?;
        let before = socket.ran()?;
        let pulled = socket.pulls()?;
        let sent = |socket: &Socket, kind: &str| socket.sent.get(kind).copied().unwrap_or(0);
        let (pushes, records) = (sent(&socket, "Mutation"), sent(&socket, "pushed records"));
        let mut after = Value::Null;
        for index in 0..inserts {
            let id = driven
                .call(
                    CallKind::Mutation,
                    "papers:insert",
                    &object(&[
                        ("paper", Value::String(paper.clone())),
                        ("after", after),
                        ("text", Value::String(index.to_string())),
                    ]),
                )?
                .ok_or("papers:insert did not settle")?;
            after = id;
            if every != 0 && (index + 1) % every == 0 {
                socket.answer(&mut driven)?;
            }
        }
        socket.answer(&mut driven)?;
        let settled = settles(&socket.ran()?, &before);
        let pulls = socket
            .pulls()?
            .into_iter()
            .map(|(kind, (runs, read))| {
                let (was, had) = pulled.get(&kind).copied().unwrap_or((0, 0));
                (kind, (runs.saturating_sub(was), read.saturating_sub(had)))
            })
            .filter(|(_, (runs, _))| *runs > 0)
            .collect();
        let watched = driven
            .shown(1)
            .map(|bytes| Value::decode(bytes).map_err(|_| "an undecodable outline".to_owned()))
            .transpose()?
            .map(|value| ids(&value))
            .transpose()?;
        let deployed = deployed(&mut socket, &paper)?;
        let failures = driven
            .heard
            .take()
            .into_iter()
            .flatten()
            .filter_map(|effect| match effect {
                CoreEffect::Status { status } => status.failure.map(|failure| failure.message),
                _ => None,
            })
            .collect::<Vec<_>>();
        Ok(Papers {
            pushes: sent(&socket, "Mutation") - pushes,
            records: sent(&socket, "pushed records") - records,
            failed: std::mem::take(&mut socket.failed),
            every,
            settles: settled,
            pulls,
            deployed: deployed.len(),
            ordered: watched.as_ref() == Some(&deployed),
            watched: watched.map(|watched| watched.len()),
            failures,
        })
    })();
    socket.close();
    drop(driven);
    ran
}

/// The documents the core's `embedded:pull` runs read per run while it inserted.
#[expect(
    clippy::cast_precision_loss,
    reason = "a run's pulls and their documents stay far below 2^52, where an f64 is exact"
)]
fn per_pull(papers: &Papers) -> f64 {
    let (runs, read) = papers
        .pulls
        .iter()
        .filter(|(kind, _)| !kind.contains(':'))
        .fold((0, 0), |(runs, read), (_, (more, past))| {
            (runs + more, read + past)
        });
    read as f64 / runs.max(1) as f64
}

/// `grow`: one seed at `inserts` and ten times as many, its `embedded:pull` runs' documents read
/// per run within [`LINEAR`] of each other, as the `inserts` check's `pullReadPerCall`: every pull
/// a push's records make the device send reads what those records touched, never the list's
/// length.
fn grow(pack: &str, program: &str, dir: &Path, seed: u64, inserts: usize) -> ExitCode {
    let mut red = Vec::new();
    let mut per = Vec::new();
    for n in [inserts, 10 * inserts] {
        match papers(pack, program, dir, seed, n) {
            Ok(papers) => {
                let each = per_pull(&papers);
                println!(
                    "papers grow {}",
                    serde_json::json!({
                        "seed": seed,
                        "inserts": n,
                        "every": papers.every,
                        "pushes": papers.pushes,
                        "records": papers.records,
                        "pulls": papers.pulls,
                        "perPull": each,
                        "pass": papers.pass(n),
                    })
                );
                if !papers.pass(n) {
                    red.push(format!("{n} inserts failed the papers check"));
                }
                per.push(each);
            }
            Err(error) => red.push(format!("{n} inserts: {error}")),
        }
    }
    std::fs::remove_dir_all(dir).ok();
    if let [small, large] = per[..] {
        let ratio = large / small.max(f64::MIN_POSITIVE);
        if ratio > LINEAR {
            red.push(format!(
                "pull documents read per run {small:.2} at {inserts}, {large:.2} at {}: {ratio:.2}x, past {LINEAR}x",
                10 * inserts
            ));
        }
    }
    println!(
        "gate {}",
        serde_json::json!({
            "gate": format!("{inserts} and {} blocks inserted into a paper's nested list: the pulls read no more per run at 10x than {LINEAR}x", 10 * inserts),
            "red": red,
            "pass": red.is_empty(),
        })
    );
    if red.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!(
            "usage: bench-core scale papers <pack> <socket.mjs> [seeds | from-to | grow <seed>] [inserts] [dir]"
        );
        return ExitCode::FAILURE;
    };
    if args.get(2).map(String::as_str) == Some("grow") {
        let seed = args.get(3).and_then(|seed| seed.parse().ok()).unwrap_or(4);
        let inserts = args
            .get(4)
            .and_then(|inserts| inserts.parse::<usize>().ok())
            .unwrap_or(200);
        let dir = args.get(5).map_or_else(
            || std::env::temp_dir().join("device-harness/papers-grow"),
            std::path::PathBuf::from,
        );
        return grow(pack, program, &dir, seed, inserts);
    }
    let seeds = args
        .get(2)
        .map_or(1..=7, |seeds| match seeds.split_once('-') {
            Some((from, to)) => from.parse().unwrap_or(1)..=to.parse().unwrap_or(7),
            None => 1..=seeds.parse().unwrap_or(7),
        });
    let inserts = args
        .get(3)
        .and_then(|inserts| inserts.parse::<usize>().ok())
        .unwrap_or(200);
    let dir = args.get(4).map_or_else(
        || std::env::temp_dir().join("device-harness/papers"),
        std::path::PathBuf::from,
    );
    let mut red = Vec::new();
    for seed in seeds {
        match papers(pack, program, &dir, seed, inserts) {
            Ok(papers) => {
                let pass = papers.pass(inserts);
                println!(
                    "papers {}",
                    serde_json::json!({
                        "seed": seed,
                        "every": papers.every,
                        "deployed": papers.deployed,
                        "watched": papers.watched,
                        "ordered": papers.ordered,
                        "settles": papers.settles,
                        "pulls": papers.pulls,
                        "pushes": papers.pushes,
                        "records": papers.records,
                        "failed": papers.failed,
                        "failures": papers.failures,
                    })
                );
                if !pass {
                    red.push(seed);
                }
            }
            Err(error) => {
                eprintln!("papers {seed}: {error}");
                red.push(seed);
            }
        }
    }
    std::fs::remove_dir_all(&dir).ok();
    println!(
        "gate {}",
        serde_json::json!({
            "gate": format!("{inserts} blocks inserted online one after another into a paper's nested list all land, the driver never ending, no push failing EMBEDDED_INVARIANT, with fewer settle jobs than blocks"),
            "red": red,
            "pass": red.is_empty(),
        })
    );
    if red.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
