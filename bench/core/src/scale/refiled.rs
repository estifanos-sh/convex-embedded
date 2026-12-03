//! `refiled <pack> <socket> [dir]`: the `stored` product check's held page stage
//! (`packages/embedded/bench/stored.ts`) over the real kernel and driver and the bench
//! application's deployment in process (`heavy.rs`, `packages/embedded/bench/oracle/socket.ts`).
//! A device watching a paper's outline, its page of blocks and the paper itself splits a block
//! the deployment's replay refuses, one it leaves unwritten, and `AFTER` more, each after the last
//! one's block refiled or left, the deployment's scheduled jobs run inline or after each answer: every block a split created leaves the outline by the id the
//! device minted once its push is answered, and the outline and the page end holding the
//! deployment's blocks (docs/spec/fields/lineage.yaml, Respelled; docs/spec/storage/ids.md,
//! Settled).

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreEffect, CoreInput};
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

const AFTER: u32 = 20;

fn object(entries: &[(&str, Value)]) -> Value {
    let mut object = Object::new();
    for (key, value) in entries {
        object.insert(*key, value.clone());
    }
    Value::Object(object)
}

fn ids(answer: &Value) -> Vec<String> {
    let Value::Array(items) = answer else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| match item {
            Value::String(id) => Some(id.clone()),
            _ => None,
        })
        .collect()
}

fn shown(driven: &Driven, watch: u32) -> Option<Value> {
    driven
        .shown(watch)
        .and_then(|bytes| Value::decode(bytes).ok())
}

#[derive(Default)]
struct Refiled {
    /// Each split whose block the outline still named by the id the device minted once its push
    /// was answered: its write and the outline.
    unrefiled: Vec<(String, Vec<String>)>,
    /// Each split the device's own run threw, as a client's promise rejects.
    thrown: Vec<(String, String)>,
    outline: usize,
    page: usize,
    deployed: usize,
    failures: Vec<String>,
}

impl Refiled {
    fn pass(&self) -> bool {
        self.unrefiled.is_empty()
            && self.failures.is_empty()
            && [self.outline, self.page, self.deployed]
                .iter()
                .all(|blocks| *blocks == AFTER as usize + 1)
    }
}

/// The paper the deployment creates, its control rows gating the first two splits, and its one
/// block: the paper's id and the block's.
fn papered(socket: &mut Socket) -> Result<(String, String), String> {
    let paper = socket.write("papers:create", &serde_json::json!({ "run": "r:refiled" }))?;
    let paper = paper
        .as_str()
        .ok_or_else(|| format!("papers:create answered {paper}"))?
        .to_owned();
    let control = format!("{paper}:ctl");
    socket.write(
        "watch:seed",
        &serde_json::json!({ "run": control, "count": 2, "bytes": 16 }),
    )?;
    socket.write(
        "watch:bump",
        &serde_json::json!({ "run": control, "n": 0, "body": "refuse" }),
    )?;
    socket.write(
        "watch:bump",
        &serde_json::json!({ "run": control, "n": 1, "body": "skip" }),
    )?;
    let first = socket.write(
        "papers:seed",
        &serde_json::json!({ "paper": paper, "texts": ["ab"] }),
    )?;
    let first = first[0]
        .as_str()
        .ok_or_else(|| format!("papers:seed answered {first}"))?
        .to_owned();
    socket.write(
        "papers:order",
        &serde_json::json!({ "paper": paper, "ids": [first] }),
    )?;
    Ok((paper, first))
}

/// The device's watches of the paper's outline, its page of blocks and the paper itself.
fn watched(driven: &mut Driven, paper: &str) -> Result<(), String> {
    let args = object(&[("paper", Value::String(paper.to_owned()))]);
    let mut paging = Object::new();
    paging.insert("numItems", Value::Float64(f64::from(4 * AFTER)));
    paging.insert("cursor", Value::Null);
    let paged = object(&[
        ("paper", Value::String(paper.to_owned())),
        ("paginationOpts", Value::Object(paging)),
    ]);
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
            request: request(CallKind::Query, "papers:page", &paged),
            hosted: true,
        },
        CoreInput::Watch {
            watch: 3,
            provider: 0,
            request: request(CallKind::Query, "papers:get", &args),
            hosted: true,
        },
    ])
}

fn refiled(pack: &str, program: &str, dir: &Path, scheduled: bool) -> Result<Refiled, String> {
    let mut socket = Socket::open(program)?;
    let (paper, first) = papered(&mut socket)?;
    let mut driven = Driven::opened(
        pack,
        &dir.join(if scheduled { "scheduled" } else { "inline" }),
        true,
        &|_| Ok(()),
    )?;
    driven.heard = Some(Vec::new());
    let ran = (|| -> Result<Refiled, String> {
        socket.answer(&mut driven)?;
        watched(&mut driven, &paper)?;
        socket.answer(&mut driven)?;
        if scheduled {
            socket.hold()?;
        }
        let mut out = Refiled::default();
        let mut last = first;
        let writes = [("refused", 0), ("unwritten", 1)]
            .into_iter()
            .chain(std::iter::repeat_n(("after", 2), AFTER as usize));
        for (write, gate) in writes {
            let created = driven.call(
                CallKind::Mutation,
                "papers:split",
                &object(&[
                    ("id", Value::String(last.clone())),
                    ("at", Value::Float64(1.0)),
                    ("base", Value::String("ab".to_owned())),
                    ("gate", Value::Float64(f64::from(gate))),
                ]),
            );
            socket.answer(&mut driven)?;
            if scheduled {
                socket.release(&mut driven)?;
            }
            let created = match created {
                Ok(Some(Value::String(created))) => created,
                Ok(_) => continue,
                Err(error) => {
                    out.thrown.push((write.to_owned(), error));
                    continue;
                }
            };
            let outline = shown(&driven, 1).map_or_default(|value| ids(&value));
            if outline.contains(&created) {
                out.unrefiled.push((write.to_owned(), outline));
            }
            if gate == 2 {
                last = created;
            }
        }
        out.outline = shown(&driven, 1).map_or_default(|value| ids(&value).len());
        out.page = match shown(&driven, 2) {
            Some(Value::Object(page)) => match page.get("page") {
                Some(Value::Array(items)) => items.len(),
                _ => 0,
            },
            _ => 0,
        };
        out.deployed = deployed(&mut socket, &paper)?;
        out.failures = driven
            .heard
            .take()
            .into_iter()
            .flatten()
            .filter_map(|effect| match effect {
                CoreEffect::Status { status } => status.failure.map(|failure| failure.message),
                _ => None,
            })
            .collect();
        Ok(out)
    })();
    socket.close();
    drop(driven);
    ran
}

fn deployed(socket: &mut Socket, paper: &str) -> Result<usize, String> {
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
        .map(Vec::len)
        .ok_or_else(|| format!("papers:outline answered {transition}"))
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale refiled <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/refiled"),
        std::path::PathBuf::from,
    );
    let mut red = Vec::new();
    for (case, scheduled) in [("inline", false), ("scheduled", true)] {
        let pass = match refiled(pack, program, &dir, scheduled) {
            Ok(refiled) => {
                println!(
                    "refiled {}",
                    serde_json::json!({
                        "case": case,
                        "unrefiled": refiled.unrefiled,
                        "thrown": refiled.thrown,
                        "outline": refiled.outline,
                        "page": refiled.page,
                        "deployed": refiled.deployed,
                        "failures": refiled.failures,
                    })
                );
                refiled.pass()
            }
            Err(error) => {
                eprintln!("refiled {case}: {error}");
                false
            }
        };
        if !pass {
            red.push(case);
        }
    }
    let pass = red.is_empty();
    std::fs::remove_dir_all(&dir).ok();
    println!(
        "gate {}",
        serde_json::json!({
            "gate": "every block a split created leaves a held outline by its minted id once its push is answered, and the outline and page end holding the deployment's blocks",
            "red": red,
            "pass": pass,
        })
    );
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
