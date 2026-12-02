//! `ceiling <pack> [dir]`: the `ceiling` product check's nested stage on one device
//! (`packages/embedded/bench/ceiling.ts`, `nested device`) against a deployment the gate plays:
//! `ceilings:saves` dry over `calls` of the run's rows, each written by a nested call and
//! checkpointed. A dry run throws on the device, so the deployment decides it as a hosted run
//! (docs/spec/mutations/online.yaml, Deployment): the played deployment answers each forwarded
//! call with the throw the application's run would, and every such call must reach it.

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput};
use value::Value;

use super::device::{Driven, request};
use super::scheduled::{Played, args};

const SEEDED: u32 = 20;

fn text(held: &str) -> Value {
    Value::String(held.to_owned())
}

fn number(n: u32) -> Value {
    Value::Float64(f64::from(n))
}

#[derive(Default)]
struct Deployment {
    played: Played,
    /// The `calls` argument of each forwarded call it answered.
    forwarded: Vec<f64>,
}

impl Deployment {
    fn exchange(&mut self, driven: &mut Driven) -> Result<(), String> {
        loop {
            let mut replies = Vec::new();
            for effect in std::mem::take(&mut driven.wire) {
                match effect {
                    CoreEffect::Connect { socket, .. } => {
                        self.played.connected(socket);
                        replies.push(CoreInput::Connected {
                            socket,
                            failure: None,
                        });
                    }
                    CoreEffect::Send { message, .. } => {
                        for text in self.reply(&message)? {
                            replies.push(CoreInput::Frame {
                                socket: self.played.socket,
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
    }

    fn reply(&mut self, message: &str) -> Result<Vec<String>, String> {
        let frame: serde_json::Value =
            serde_json::from_str(message).map_err(|error| error.to_string())?;
        let request = &frame["args"][0]["request"];
        if frame["type"] != "Mutation" || request["kind"] != "forward" {
            return self.played.reply(message);
        }
        let calls = request["args"]["calls"].as_f64().unwrap_or(-1.0);
        self.forwarded.push(calls);
        let data = if calls >= 160.0 {
            r#"{"code":"EMBEDDED_INADMISSIBLE","refusal":"limitExceeded","message":"Too many reads in a single function execution (limit: 4096)."}"#.to_owned()
        } else {
            format!(r#""fits {calls} {{}}""#)
        };
        Ok(vec![format!(
            r#"{{"type":"MutationResponse","requestId":{},"success":false,"result":"Server Error","errorData":{data},"logLines":[]}}"#,
            frame["requestId"].as_u64().unwrap_or(0),
        )])
    }

    /// Calls `name` with `args` as a mutation, answering every frame until the core idles: what
    /// the call settled with, or none while it waits.
    fn call(
        &mut self,
        driven: &mut Driven,
        name: &str,
        args: &Value,
    ) -> Result<Option<CoreAnswer>, String> {
        let call = driven.next_call();
        driven.drive(vec![CoreInput::Call {
            call,
            request: request(CallKind::Mutation, name, args),
        }])?;
        for _ in 0..4 {
            self.exchange(driven)?;
            driven.step += 1_000;
            driven.drive(Vec::new())?;
        }
        self.exchange(driven)?;
        Ok(driven.settled(call))
    }
}

fn dry(pack: &str, dir: &Path, rows: u32, calls: &[u32]) -> Result<bool, String> {
    let mut driven = Driven::opened(
        pack,
        &dir.join(format!("ceiling-{rows}")),
        true,
        &|_| Ok(()),
    )?;
    let mut deployment = Deployment::default();
    deployment.exchange(&mut driven)?;
    let run = "held";
    for from in (0..rows).step_by(SEEDED as usize) {
        for name in ["nests:seed", "ceilings:own"] {
            let mut fields = vec![
                ("run", text(run)),
                ("from", number(from)),
                ("count", number(SEEDED)),
            ];
            if name == "nests:seed" {
                fields.push(("body", text("a")));
            }
            deployment.call(&mut driven, name, &args(&fields))?;
        }
    }
    let mut reached = true;
    for &count in calls {
        let before = deployment.forwarded.len();
        let answer = deployment.call(
            &mut driven,
            "ceilings:saves",
            &args(&[
                ("run", text(run)),
                ("calls", number(count)),
                ("checkpoints", Value::Boolean(true)),
                ("dry", Value::Boolean(true)),
            ]),
        )?;
        let sent = deployment.forwarded.len() - before;
        let answered = match answer {
            Some(CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure }) => failure.message,
            Some(_) => "answered".to_owned(),
            None => "unanswered".to_owned(),
        };
        reached &= sent == 1;
        println!(
            "ceiling dry {count} calls over {rows} rows: forwarded {sent}, the call {}",
            answered.chars().take(120).collect::<String>(),
        );
    }
    Ok(reached)
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let Some(pack) = args.first() else {
        eprintln!("usage: bench-core scale ceiling <pack> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(1).map_or_else(
        || std::env::temp_dir().join("device-harness/ceiling"),
        std::path::PathBuf::from,
    );
    match dry(pack, &dir, 160, &[160, 80, 120, 100]) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => {
            println!("ceiling: a dry run never reached the deployment");
            ExitCode::FAILURE
        }
        Err(error) => {
            eprintln!("ceiling: {error}");
            ExitCode::FAILURE
        }
    }
}
