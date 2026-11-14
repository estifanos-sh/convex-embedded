//! docs/spec/queries/watches.yaml, `OwnWrites`; docs/spec/principles.yaml, Cost

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreEffect, CoreInput};
use value::{Object, Value};

use super::device::{request, watch_args, Driven};
use crate::HEAP;

const RUN: &str = "slid";
const CONTROL: &str = "slid:ctl";

struct Deployment {
    socket: u32,
    version: u64,
    set: u64,
    rows: usize,
}

impl Deployment {
    fn row(at: usize) -> String {
        super::store::convex_id(at + 1)
    }

    fn page(&self) -> String {
        let field = |id: &str, run: &str, n: usize, body: &str| {
            format!(
                r#"{{"table":"watch","rowId":"{id}","fields":{{"_creationTime":{n},"run":"{run}","n":{n},"body":"{body}"}}}}"#
            )
        };
        let control = super::store::convex_id(0);
        let mut members = vec![format!(r#"{{"table":"watch","rowId":"{control}"}}"#)];
        let mut changes = vec![field(&control, CONTROL, 0, "0:c")];
        for at in 0..self.rows {
            let id = Self::row(at);
            members.push(format!(r#"{{"table":"watch","rowId":"{id}"}}"#));
            changes.push(field(&id, RUN, at, &format!("{at}:x")));
        }
        format!(
            r#"{{"members":[{}],"changes":[{}],"files":[],"result":1,"resultRows":[],"resultHash":"p"}}"#,
            members.join(","),
            changes.join(",")
        )
    }

    fn reply(&mut self, message: &str) -> Result<Vec<String>, String> {
        let frame: serde_json::Value =
            serde_json::from_str(message).map_err(|error| error.to_string())?;
        match frame["type"].as_str() {
            Some("ModifyQuerySet") => {
                let mut updates = Vec::new();
                for add in frame["modifications"].as_array().into_iter().flatten() {
                    if add["type"] != "Add" {
                        continue;
                    }
                    let query = add["queryId"].as_u64().unwrap_or(0);
                    let request = &add["args"][0]["request"];
                    let value = match request["kind"].as_str() {
                        Some("open" | "rerun") => {
                            format!(r#"{{"pages":[{}],"spans":[{{"at":0}}]}}"#, self.page())
                        }
                        Some("rows") => {
                            let page = serde_json::from_str(&self.page())
                                .map_err(|error| error.to_string())?;
                            super::driver::fetched(&page, request)?
                        }
                        Some("identity") => super::driver::signed_out(),
                        _ => continue,
                    };
                    updates.push(format!(
                        r#"{{"type":"QueryUpdated","queryId":{query},"value":{value},"logLines":[]}}"#
                    ));
                }
                let text = format!(
                    r#"{{"type":"Transition","startVersion":{{"querySet":{},"identity":0,"ts":"{}"}},"endVersion":{{"querySet":{},"identity":0,"ts":"{}"}},"modifications":[{}]}}"#,
                    frame["baseVersion"].as_u64().unwrap_or(0),
                    super::driver::timestamp(self.version),
                    frame["newVersion"].as_u64().unwrap_or(0),
                    super::driver::timestamp(self.version + 1),
                    updates.join(",")
                );
                self.version += 1;
                self.set = frame["newVersion"].as_u64().unwrap_or(0);
                Ok(vec![text])
            }
            Some("Mutation") => {
                let answers = frame["args"][0]["request"]["records"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|record| {
                        format!(
                            r#"{{"outcome":"none","readyThrough":{},"rows":[],"effects":{{"inserts":[],"schedules":[],"uploads":[],"revisions":[]}}}}"#,
                            record["counter"].as_i64().unwrap_or(-1)
                        )
                    })
                    .collect::<Vec<_>>();
                self.version += 1;
                Ok(vec![
                    format!(
                        r#"{{"type":"MutationResponse","requestId":{},"success":true,"result":{{"answers":[{}],"room":8192}},"ts":"{}"}}"#,
                        frame["requestId"].as_u64().unwrap_or(0),
                        answers.join(","),
                        super::driver::timestamp(self.version)
                    ),
                    format!(
                        r#"{{"type":"Transition","startVersion":{{"querySet":{set},"identity":0,"ts":"{}"}},"endVersion":{{"querySet":{set},"identity":0,"ts":"{}"}},"modifications":[]}}"#,
                        super::driver::timestamp(self.version - 1),
                        super::driver::timestamp(self.version),
                        set = self.set
                    ),
                ])
            }
            _ => Ok(Vec::new()),
        }
    }

    fn answer(&mut self, driven: &mut Driven) -> Result<(), String> {
        for _ in 0..1_000 {
            let mut replies = Vec::new();
            for effect in std::mem::take(&mut driven.wire) {
                match effect {
                    CoreEffect::Connect { socket, .. } => {
                        self.socket = socket;
                        replies.push(CoreInput::Connected {
                            socket,
                            failure: None,
                        });
                    }
                    CoreEffect::Send { message, .. } => {
                        for text in self.reply(&message)? {
                            replies.push(CoreInput::Frame {
                                socket: self.socket,
                                text: text.into(),
                            });
                        }
                    }
                    _ => {}
                }
            }
            if replies.is_empty() {
                return Ok(());
            }
            driven.drive(replies)?;
        }
        Err("the deployment never quieted".to_owned())
    }
}

fn bump(
    driven: &mut Driven,
    deployment: &mut Deployment,
    (run, n, body): (&str, usize, &str),
) -> Result<(), String> {
    let mut args = Object::new();
    args.insert("run", Value::String(run.to_owned()));
    args.insert(
        "n",
        Value::Float64(f64::from(u32::try_from(n).unwrap_or(u32::MAX))),
    );
    args.insert("body", Value::String(body.to_owned()));
    driven.call(CallKind::Mutation, "watch:bump", &Value::Object(args))?;
    deployment.answer(driven)
}

fn step(driven: &mut Driven, deployment: &mut Deployment, at: usize) -> Result<(), String> {
    bump(driven, deployment, (RUN, at, &format!("{at}:w")))?;
    bump(driven, deployment, (CONTROL, 0, &format!("{at}:c")))
}

struct Slid {
    operations: u64,
    blocks: u64,
    runs: u64,
    held: u64,
}

fn slid(pack: &str, dir: &Path, written: usize) -> Result<Slid, String> {
    let mut driven = Driven::opened(
        pack,
        &dir.join(format!("slid-{written}")),
        true,
        &|_| Ok(()),
    )?;
    let mut deployment = Deployment {
        socket: 0,
        version: 0,
        set: 0,
        rows: written + 1,
    };
    driven.drive(vec![CoreInput::Watch {
        watch: 1,
        provider: 0,
        request: request(
            CallKind::Query,
            "watch:points",
            &watch_args(RUN, &[("count", 1.0)]),
        ),
        hosted: true,
    }])?;
    deployment.answer(&mut driven)?;
    for at in 0..written {
        step(&mut driven, &mut deployment, at)?;
    }
    let (operations, runs) = (driven.core.store_operations(), driven.core.watch_runs());
    let (usage, stepped) = HEAP.measure(|| step(&mut driven, &mut deployment, written));
    stepped?;
    Ok(Slid {
        operations: driven.core.store_operations() - operations,
        blocks: usage.blocks,
        runs: driven.core.watch_runs() - runs,
        held: driven.core.watch_held(),
    })
}

fn gates(pack: &str, dir: &Path) -> Result<bool, String> {
    const M: usize = 40;
    let small = slid(pack, dir, M)?;
    let large = slid(pack, dir, 10 * M)?;
    println!(
        "slid: last step {} and {} watch runs; {} and {} store operations; {} and {} blocks; {} and {} rows held",
        small.runs,
        large.runs,
        small.operations,
        large.operations,
        small.blocks,
        large.blocks,
        small.held,
        large.held
    );
    let m = M as u64;
    let mut pass = super::flat(
        "D23",
        "a watch sliding over rows the device wrote",
        "store operations of one step past the rows it read once",
        m,
        small.operations,
        large.operations,
    );
    pass &= super::flat(
        "D23",
        "a watch sliding over rows the device wrote",
        "allocations of one step past the rows it read once",
        m,
        small.blocks,
        large.blocks,
    );
    pass &= super::flat(
        "D24",
        "rows a sliding watch keeps asking of",
        "rows held after its own commits answered every run",
        m,
        small.held,
        large.held,
    );
    Ok(pass)
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let Some(pack) = args.first() else {
        eprintln!("usage: bench scale slid <pack> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(1).map_or_else(
        || std::env::temp_dir().join("slid-harness"),
        std::path::PathBuf::from,
    );
    let gated = gates(pack, &dir);
    std::fs::remove_dir_all(&dir).ok();
    match gated {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
